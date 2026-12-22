//! HAP preflight (P4-A): read the compiled `module.json` / `config.json`
//! metadata, validate it with [`hapsim_plan::hap_meta`], and stop.
//!
//! P4-A does **not** install, unpack, sign-check or run anything.  It exists
//! so `hapsim <hap>` and `run <bundle> --hap FILE` can fail closed on a bad
//! archive or unsafe metadata before any write or exec.
//!
//! ZIP parsing and DEFLATE are delegated to the [`zip`] crate (which uses
//! `flate2`).  This crate keeps only the policy around it: limits, name
//! rules, symlink refusal, encryption refusal and a minimal EOCD pre-scan
//! for the central-directory limits the crate does not expose.
//!
//! Limits (all enforced in [`preflight`], documented in README/DESIGN):
//!
//! * HAP file: at most 64 MiB;
//! * central directory: at most 4096 entries and 4 MiB;
//! * `module.json` / `config.json`: at most 1 MiB uncompressed each; reads
//!   stop the moment the output exceeds the declared size or that cap;
//! * the sum of declared uncompressed sizes: at most 64 MiB.
//!
//! ZIP constraints: ZIP64, multi-disk and encrypted entries are refused with
//! `hap-zip-unsupported`; other compression methods are refused by the crate
//! and mapped the same way.  Entry names must be relative, use `/`, contain
//! no NUL, `\`, `.`/`..` component or drive letter; symbolic-link entries are
//! refused.  All of these are `hap-zip-unsafe`.  Malformed structures and bad
//! CRC-32 are `hap-zip-invalid`; a file without an EOCD is `hap-not-zip`.
//!
//! `module.json5` is the source form; a built HAP carries the compiled
//! `module.json`, which is what P4-A reads.

mod eocd;

use std::io::{Cursor, Read};
use std::path::Path;

use hapsim_dscore::{reason, Error, Result};
use hapsim_plan::hap_meta::{self, HapMetadata};
use hapsim_profile::json::{self, Json};
use zip::result::ZipError;
use zip::ZipArchive;

/// Largest accepted HAP file.
pub const MAX_HAP_BYTES: u64 = 64 * 1024 * 1024;
/// Largest accepted number of central-directory entries.
pub const MAX_ENTRIES: usize = 4096;
/// Largest accepted central directory.
pub const MAX_CENTRAL_DIR_BYTES: u64 = 4 * 1024 * 1024;
/// Largest accepted uncompressed metadata entry (`module.json`/`config.json`).
pub const MAX_METADATA_ENTRY_BYTES: usize = 1024 * 1024;
/// Largest accepted sum of declared uncompressed sizes across all entries.
pub const MAX_TOTAL_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// The archive borrows the preflight buffer so the central-directory walk can
/// read the same bytes after the crate has located the directory.
type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

/// Which metadata file supplied the preflight result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HapEntry {
    ModuleJson,
    ConfigJson,
}

impl HapEntry {
    pub fn as_str(self) -> &'static str {
        match self {
            HapEntry::ModuleJson => "module.json",
            HapEntry::ConfigJson => "config.json",
        }
    }
}

/// Validated HAP identity.  `ability` is `mainElement` (stage model) or
/// `mainAbility` (FA model), when the file names one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HapPreflight {
    pub bundle_name: String,
    pub module_name: String,
    pub ability: Option<String>,
    pub module_type: String,
    pub entry: HapEntry,
}

fn hap_error(path: &Path, reason: &'static str, detail: impl Into<String>) -> Error {
    Error::hap(path.to_path_buf(), reason, detail)
}

fn scan_error(path: &Path, err: eocd::ScanError) -> Error {
    let token = match err.problem {
        eocd::Problem::NotZip => reason::HAP_NOT_ZIP,
        eocd::Problem::Unsupported => reason::HAP_ZIP_UNSUPPORTED,
        eocd::Problem::Invalid => reason::HAP_ZIP_INVALID,
        eocd::Problem::TooLarge => reason::HAP_ENTRY_TOO_LARGE,
    };
    hap_error(path, token, err.detail)
}

/// Reject a metadata entry whose declared uncompressed size exceeds the
/// 1 MiB cap.  Split out so the predicate is directly testable: the read
/// path has a second, shadowing cap (see [`read_text`]).
fn check_declared_metadata_size(path: &Path, name: &str, size: u64) -> Result<()> {
    if size > MAX_METADATA_ENTRY_BYTES as u64 {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_TOO_LARGE,
            format!("entry {name:?} declares {size} bytes, over the 1 MiB metadata limit"),
        ));
    }
    Ok(())
}

fn archive_error(path: &Path, err: ZipError) -> Error {
    let token = match &err {
        ZipError::UnsupportedArchive(_) => reason::HAP_ZIP_UNSUPPORTED,
        _ => reason::HAP_ZIP_INVALID,
    };
    hap_error(path, token, err.to_string())
}

/// Read and validate one HAP's metadata.  No file is created or modified.
pub fn preflight(path: &Path) -> Result<HapPreflight> {
    let data = read_hap(path)?;
    // Limits that the crate does not enforce (ZIP64, multi-disk, entry count,
    // declared central-directory size) must be refused before construction.
    let limits = eocd::scan_limits(&data).map_err(|err| scan_error(path, err))?;
    let mut archive =
        ZipArchive::new(Cursor::new(data.as_slice())).map_err(|err| archive_error(path, err))?;
    // Walk the central directory only after the crate has located it: the
    // start is the crate's rebased directory position (prepended bytes move
    // it), the end is the real EOCD record.  Using the EOCD's own
    // `cd_size` as the end would let an archive hide trailing records by
    // shrinking that field.  A mismatch in either direction is refused.
    let real_entries = eocd::walk_central_directory(
        &data,
        archive.central_directory_start(),
        limits.eocd,
        limits.declared_entries,
    )
    .map_err(|err| scan_error(path, err))?;
    // Redundant defense: the zip crate derives its count from the same EOCD
    // field that walk_central_directory() has just cross-checked against the
    // walked directory.  Kept fail-closed; no test distinguishes this branch
    // (code review only).
    if archive.len() != real_entries {
        return Err(hap_error(
            path,
            reason::HAP_ZIP_INVALID,
            format!(
                "central directory has {} entries but the verified count is {real_entries}",
                archive.len()
            ),
        ));
    }

    let mut module_index: Option<usize> = None;
    let mut config_index: Option<usize> = None;
    let mut total_uncompressed: u64 = 0;

    #[derive(Clone, Copy)]
    enum Target {
        Module,
        Config,
    }

    for index in 0..archive.len() {
        let target = {
            let file = archive
                .by_index(index)
                .map_err(|err| archive_error(path, err))?;
            let name = file.name().to_string();
            validate_name(path, &name)?;
            if file.enclosed_name().is_none() {
                return Err(hap_error(
                    path,
                    reason::HAP_ZIP_UNSAFE,
                    format!("entry name {name:?} is unsafe: escapes the archive root"),
                ));
            }
            if file.is_symlink() {
                return Err(hap_error(
                    path,
                    reason::HAP_ZIP_UNSAFE,
                    format!("entry {name:?} is a symbolic link"),
                ));
            }
            if file.is_dir() {
                continue;
            }
            let size = file.size();
            total_uncompressed = total_uncompressed
                .checked_add(size)
                .ok_or_else(|| {
                    hap_error(
                        path,
                        reason::HAP_ENTRY_TOO_LARGE,
                        "declared uncompressed sizes overflow",
                    )
                })?;
            if total_uncompressed > MAX_TOTAL_UNCOMPRESSED_BYTES {
                return Err(hap_error(
                    path,
                    reason::HAP_ENTRY_TOO_LARGE,
                    "declared uncompressed total exceeds the 64 MiB limit",
                ));
            }
            let target = match name.as_str() {
                "module.json" => Some(Target::Module),
                "config.json" => Some(Target::Config),
                _ => None,
            };
            if target.is_some() {
                check_declared_metadata_size(path, &name, size)?;
            }
            target
        };

        match target {
            Some(Target::Module) => {
                if module_index.replace(index).is_some() {
                    return Err(hap_error(
                        path,
                        reason::HAP_ZIP_INVALID,
                        "duplicate module.json entry",
                    ));
                }
            }
            Some(Target::Config) => {
                if config_index.replace(index).is_some() {
                    return Err(hap_error(
                        path,
                        reason::HAP_ZIP_INVALID,
                        "duplicate config.json entry",
                    ));
                }
            }
            None => {}
        }
    }

    if module_index.is_none() && config_index.is_none() {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_MISSING,
            "neither module.json nor config.json is present",
        ));
    }

    let module_text = match module_index {
        Some(index) => Some(read_text(path, &mut archive, index, "module.json")?),
        None => None,
    };
    let config_text = match config_index {
        Some(index) => Some(read_text(path, &mut archive, index, "config.json")?),
        None => None,
    };

    match (module_text, config_text) {
        (Some(module_text), config) => {
            let stage = parse_module_json(path, &module_text)?;
            // Both files present: module.json wins.  A differing config.json
            // bundleName is a contradiction, not something to ignore.
            if let Some(config_text) = config {
                let bundle = parse_config_bundle(path, &config_text)?;
                if bundle != stage.bundle_name {
                    return Err(hap_error(
                        path,
                        reason::HAP_METADATA_MISMATCH,
                        format!(
                            "module.json bundleName '{}' differs from config.json bundleName '{bundle}'",
                            stage.bundle_name
                        ),
                    ));
                }
            }
            Ok(stage.into_preflight(HapEntry::ModuleJson))
        }
        (None, Some(config_text)) => {
            let fa = parse_config_json(path, &config_text)?;
            Ok(fa.into_preflight(HapEntry::ConfigJson))
        }
        (None, None) => unreachable!("guarded by the entry check above"),
    }
}

/// Read the HAP with a hard size cap.  A symlink to a regular file is the
/// caller's explicit intent; a directory, FIFO or device is not a HAP and is
/// refused before any read (a FIFO would block forever).
fn read_hap(path: &Path) -> Result<Vec<u8>> {
    let metadata = std::fs::metadata(path).map_err(|err| {
        hap_error(
            path,
            reason::HAP_MISSING,
            format!("cannot read HAP: {err}"),
        )
    })?;
    if !metadata.is_file() {
        return Err(hap_error(
            path,
            reason::HAP_MISSING,
            "not a regular file",
        ));
    }
    if metadata.len() > MAX_HAP_BYTES {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_TOO_LARGE,
            format!(
                "HAP is {} bytes, over the {}-byte limit",
                metadata.len(),
                MAX_HAP_BYTES
            ),
        ));
    }
    let mut file = std::fs::File::open(path).map_err(|err| {
        hap_error(
            path,
            reason::HAP_MISSING,
            format!("cannot open HAP: {err}"),
        )
    })?;
    let mut data = Vec::new();
    file.by_ref()
        .take(MAX_HAP_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|err| {
            hap_error(
                path,
                reason::HAP_MISSING,
                format!("cannot read HAP: {err}"),
            )
        })?;
    if data.len() as u64 > MAX_HAP_BYTES {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_TOO_LARGE,
            format!("HAP exceeds the {MAX_HAP_BYTES}-byte limit"),
        ));
    }
    Ok(data)
}

/// Read one metadata entry, capped by both its declared size and the 1 MiB
/// metadata limit.  Reading one byte past the declaration turns a lying
/// "small" entry into `hap-entry-too-large` instead of unbounded output.
fn read_text(path: &Path, archive: &mut Archive<'_>, index: usize, name: &str) -> Result<String> {
    let mut file = archive
        .by_index(index)
        .map_err(|err| archive_error(path, err))?;
    let declared = file.size();
    let mut bytes = Vec::with_capacity(declared.min(MAX_METADATA_ENTRY_BYTES as u64) as usize);
    file.by_ref()
        .take(declared.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| {
            hap_error(
                path,
                reason::HAP_ZIP_INVALID,
                format!("{name}: {err}"),
            )
        })?;
    if bytes.len() as u64 > declared {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_TOO_LARGE,
            format!("entry {name:?} inflates past its declared size"),
        ));
    }
    // Defense in depth: an undersized output is normally rejected by the
    // crate's CRC/EOF handling first; no current fixture distinguishes this.
    if bytes.len() as u64 != declared {
        return Err(hap_error(
            path,
            reason::HAP_ZIP_INVALID,
            format!(
                "entry {name:?} produced {} bytes but declares {declared}",
                bytes.len()
            ),
        ));
    }
    // Redundant: `declared` is already <= 1 MiB (checked during the walk) and
    // the produced size must equal it above, so this is fail-closed depth
    // that no test can reach independently.
    if bytes.len() > MAX_METADATA_ENTRY_BYTES {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_TOO_LARGE,
            format!("entry {name:?} exceeds the 1 MiB metadata limit"),
        ));
    }
    String::from_utf8(bytes).map_err(|_| {
        hap_error(
            path,
            reason::HAP_JSON_INVALID,
            format!("{name}: not valid UTF-8"),
        )
    })
}

/// Reject names that could escape the extraction root or alias a parent.
/// The `zip` crate's [`enclosed_name`](zip::read::ZipFile::enclosed_name) is
/// checked as well, but this stricter policy is what the reason token and
/// tests describe.
fn validate_name(path: &Path, name: &str) -> Result<()> {
    let unsafe_name = |why: &str| {
        hap_error(
            path,
            reason::HAP_ZIP_UNSAFE,
            format!("entry name {name:?} is unsafe: {why}"),
        )
    };
    if name.is_empty() {
        return Err(unsafe_name("empty name"));
    }
    if name.bytes().any(|byte| byte == 0) {
        return Err(unsafe_name("contains NUL"));
    }
    if name.starts_with('/') {
        return Err(unsafe_name("absolute path"));
    }
    if name.contains('\\') {
        return Err(unsafe_name("backslash separator"));
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(unsafe_name("drive-letter path"));
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    for component in trimmed.split('/') {
        if component.is_empty() {
            return Err(unsafe_name("empty path component"));
        }
        if component == "." || component == ".." {
            return Err(unsafe_name("'.' or '..' component"));
        }
    }
    Ok(())
}

struct ParsedMeta {
    bundle_name: String,
    module_name: String,
    ability: Option<String>,
    module_type: String,
}

impl ParsedMeta {
    fn into_preflight(self, entry: HapEntry) -> HapPreflight {
        HapPreflight {
            bundle_name: self.bundle_name,
            module_name: self.module_name,
            ability: self.ability,
            module_type: self.module_type,
            entry,
        }
    }
}

fn metadata_invalid(path: &Path, entry: &str, detail: impl Into<String>) -> Error {
    hap_error(
        path,
        reason::HAP_METADATA_INVALID,
        format!("{entry}: {}", detail.into()),
    )
}

fn parse_document(path: &Path, entry: &str, text: &str) -> Result<Json> {
    json::parse(text).map_err(|detail| {
        hap_error(path, reason::HAP_JSON_INVALID, format!("{entry}: {detail}"))
    })
}

fn object<'a>(path: &Path, entry: &str, value: &'a Json, at: &str) -> Result<&'a Json> {
    match value.get(at) {
        Some(value @ Json::Obj(_)) => Ok(value),
        _ => Err(metadata_invalid(
            path,
            entry,
            format!("{at} is missing or not an object"),
        )),
    }
}

fn string_field(
    path: &Path,
    entry: &str,
    object: &Json,
    key: &str,
    label: &str,
) -> Result<String> {
    match object.get(key) {
        Some(Json::Str(value)) => Ok(value.clone()),
        _ => Err(metadata_invalid(
            path,
            entry,
            format!("{label} is missing or not a string"),
        )),
    }
}

fn optional_string(
    path: &Path,
    entry: &str,
    object: &Json,
    key: &str,
    label: &str,
) -> Result<Option<String>> {
    match object.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Str(value)) => Ok(Some(value.clone())),
        Some(_) => Err(metadata_invalid(
            path,
            entry,
            format!("{label} is not a string"),
        )),
    }
}

fn ability_names(path: &Path, entry: &str, module: &Json) -> Result<Vec<String>> {
    let items = match module.get("abilities") {
        None | Some(Json::Null) => return Ok(Vec::new()),
        Some(Json::Arr(items)) => items,
        Some(_) => {
            return Err(metadata_invalid(
                path,
                entry,
                "module.abilities is not an array",
            ))
        }
    };
    let mut names = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        if !matches!(item, Json::Obj(_)) {
            return Err(metadata_invalid(
                path,
                entry,
                format!("module.abilities[{index}] is not an object"),
            ));
        }
        let label = format!("module.abilities[{index}].name");
        names.push(string_field(path, entry, item, "name", &label)?);
    }
    Ok(names)
}

fn parse_module_json(path: &Path, text: &str) -> Result<ParsedMeta> {
    const ENTRY: &str = "module.json";
    let root = parse_document(path, ENTRY, text)?;
    let app = object(path, ENTRY, &root, "app")?;
    let module = object(path, ENTRY, &root, "module")?;
    let bundle_name = string_field(path, ENTRY, app, "bundleName", "app.bundleName")?;
    let module_name = string_field(path, ENTRY, module, "name", "module.name")?;
    let module_type = string_field(path, ENTRY, module, "type", "module.type")?;
    let main_element =
        optional_string(path, ENTRY, module, "mainElement", "module.mainElement")?;
    let abilities = ability_names(path, ENTRY, module)?;
    validate(
        path,
        ENTRY,
        &bundle_name,
        &module_name,
        main_element.as_deref(),
        &abilities,
    )?;
    Ok(ParsedMeta {
        bundle_name,
        module_name,
        ability: main_element,
        module_type,
    })
}

fn parse_config_json(path: &Path, text: &str) -> Result<ParsedMeta> {
    const ENTRY: &str = "config.json";
    let root = parse_document(path, ENTRY, text)?;
    let app = object(path, ENTRY, &root, "app")?;
    let module = object(path, ENTRY, &root, "module")?;
    let bundle_name = string_field(path, ENTRY, app, "bundleName", "app.bundleName")?;
    let module_name = string_field(path, ENTRY, module, "name", "module.name")?;
    let main_ability =
        optional_string(path, ENTRY, module, "mainAbility", "module.mainAbility")?;
    let abilities = ability_names(path, ENTRY, module)?;
    validate(
        path,
        ENTRY,
        &bundle_name,
        &module_name,
        main_ability.as_deref(),
        &abilities,
    )?;
    Ok(ParsedMeta {
        bundle_name,
        module_name,
        ability: main_ability,
        // The FA model has no stage module.type; report the model itself.
        module_type: "fa".to_string(),
    })
}

fn parse_config_bundle(path: &Path, text: &str) -> Result<String> {
    const ENTRY: &str = "config.json";
    let root = parse_document(path, ENTRY, text)?;
    let app = object(path, ENTRY, &root, "app")?;
    string_field(path, ENTRY, app, "bundleName", "app.bundleName")
}

/// Run every name through the single metadata whitelist
/// ([`hapsim_plan::hap_meta`]).  Each failure names the field so an agent can
/// point at the offending JSON path.
fn validate(
    path: &Path,
    entry: &str,
    bundle: &str,
    module: &str,
    main_ability: Option<&str>,
    abilities: &[String],
) -> Result<()> {
    hap_meta::validate_bundle_name(bundle)
        .map_err(|err| metadata_invalid(path, entry, format!("app.bundleName: {err}")))?;
    hap_meta::validate_module_name(module)
        .map_err(|err| metadata_invalid(path, entry, format!("module.name: {err}")))?;
    if let Some(ability) = main_ability {
        hap_meta::validate_ability_name(ability).map_err(|err| {
            metadata_invalid(path, entry, format!("entry ability {ability:?}: {err}"))
        })?;
    }
    for (index, ability) in abilities.iter().enumerate() {
        hap_meta::validate_ability_name(ability).map_err(|err| {
            metadata_invalid(
                path,
                entry,
                format!("module.abilities[{index}].name: {err}"),
            )
        })?;
    }
    // The aggregate gate is wired too (DESIGN §5 Step 1 / §12 P4 前置验收):
    // the per-field calls above only exist to report a precise location.
    let meta = HapMetadata {
        bundle_name: bundle.to_string(),
        module_name: module.to_string(),
        ability: main_ability.map(str::to_string).or_else(|| abilities.first().cloned()),
    };
    hap_meta::validate_metadata(&meta)
        .map_err(|err| metadata_invalid(path, entry, format!("metadata: {err}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    const GOOD_MODULE: &str = r#"{
        "app": {"bundleName": "com.example.app"},
        "module": {
            "name": "entry",
            "type": "entry",
            "mainElement": "EntryAbility",
            "abilities": [{"name": "EntryAbility"}, {"name": "Other$Ability"}]
        }
    }"#;

    fn options(deflate: bool) -> SimpleFileOptions {
        SimpleFileOptions::default().compression_method(if deflate {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        })
    }

    fn zip_bytes(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data, deflate) in entries {
            writer.start_file(*name, options(*deflate)).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn temp_hap(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hapsim-hap-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fixture.hap");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn with_temp_hap<T>(name: &str, bytes: &[u8], f: impl FnOnce(&Path) -> T) -> T {
        let path = temp_hap(name, bytes);
        let result = f(&path);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
        result
    }

    fn central_signature_offset(data: &[u8]) -> usize {
        data.windows(4)
            .rposition(|window| window == 0x0201_4b50u32.to_le_bytes())
            .unwrap()
    }

    fn raw_eocd(entries: u16, cd_size: u32, cd_offset: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&eocd::SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&entries.to_le_bytes());
        out.extend_from_slice(&entries.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// Insert a ZIP64 locator record immediately before the EOCD.  The scan
    /// must refuse it before the zip crate is constructed.
    fn with_zip64_locator(mut bytes: Vec<u8>) -> Vec<u8> {
        let pos = bytes
            .windows(4)
            .rposition(|window| window == eocd::SIG_EOCD.to_le_bytes())
            .unwrap();
        let mut locator = Vec::new();
        locator.extend_from_slice(&eocd::SIG_ZIP64_LOCATOR.to_le_bytes());
        locator.extend_from_slice(&[0u8; 16]);
        bytes.splice(pos..pos, locator);
        bytes
    }

    /// Rewrite the compression method in both the local and central headers.
    fn with_method(mut bytes: Vec<u8>, method: u16) -> Vec<u8> {
        bytes[8..10].copy_from_slice(&method.to_le_bytes());
        let central = central_signature_offset(&bytes);
        bytes[central + 10..central + 12].copy_from_slice(&method.to_le_bytes());
        bytes
    }

    #[test]
    fn preflights_module_json_and_uses_the_declared_ability() {
        let bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), true)]);
        with_temp_hap("good", &bytes, |path| {
            let pf = preflight(path).unwrap();
            assert_eq!(pf.bundle_name, "com.example.app");
            assert_eq!(pf.module_name, "entry");
            assert_eq!(pf.ability.as_deref(), Some("EntryAbility"));
            assert_eq!(pf.module_type, "entry");
            assert_eq!(pf.entry, HapEntry::ModuleJson);
        });
    }

    #[test]
    fn preflights_config_json_when_module_json_is_absent() {
        let config = r#"{
            "app": {"bundleName": "com.example.fa"},
            "module": {
                "name": "entry",
                "mainAbility": "MainAbility",
                "abilities": [{"name": "MainAbility"}]
            }
        }"#;
        let bytes = zip_bytes(&[("config.json", config.as_bytes(), false)]);
        with_temp_hap("config", &bytes, |path| {
            let pf = preflight(path).unwrap();
            assert_eq!(pf.bundle_name, "com.example.fa");
            assert_eq!(pf.module_type, "fa");
            assert_eq!(pf.ability.as_deref(), Some("MainAbility"));
            assert_eq!(pf.entry, HapEntry::ConfigJson);
        });
    }

    #[test]
    fn module_json_wins_and_config_bundle_must_match() {
        let config = r#"{"app": {"bundleName": "com.example.other"}}"#;
        let bytes = zip_bytes(&[
            ("module.json", GOOD_MODULE.as_bytes(), true),
            ("config.json", config.as_bytes(), true),
        ]);
        with_temp_hap("mismatch", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_METADATA_MISMATCH);
        });
    }

    #[test]
    fn missing_both_entries_is_entry_missing() {
        let bytes = zip_bytes(&[("ets/modules.abc", b"abc", true)]);
        with_temp_hap("missing", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ENTRY_MISSING);
        });
    }

    #[test]
    fn invalid_metadata_is_named_by_field() {
        for (field, json) in [
            (
                "app.bundleName",
                GOOD_MODULE.replace("com.example.app", "com.example bad"),
            ),
            (
                "module.name",
                GOOD_MODULE.replace("\"name\": \"entry\"", "\"name\": \"entry\\nability x\""),
            ),
            (
                "abilities",
                GOOD_MODULE.replace("Other$Ability", "Other/Ability"),
            ),
        ] {
            let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
            with_temp_hap("bad-meta", &bytes, |path| {
                let err = preflight(path).unwrap_err();
                assert_eq!(err.code(), reason::HAP_METADATA_INVALID, "{field}");
                assert!(
                    err.to_string().contains(field),
                    "{field} not in error: {err}"
                );
            });
        }
    }

    #[test]
    fn invalid_json_is_json_invalid() {
        let bytes = zip_bytes(&[("module.json", b"{not json", true)]);
        with_temp_hap("bad-json", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_JSON_INVALID);
        });
    }

    #[test]
    fn hap_file_over_the_size_limit_is_refused() {
        with_temp_hap("huge-file", b"", |path| {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap();
            file.set_len(MAX_HAP_BYTES + 1).unwrap();
            drop(file);
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ENTRY_TOO_LARGE);
        });
    }

    #[test]
    fn missing_file_is_hap_missing() {
        let err = preflight(Path::new("/nonexistent/definitely-not-a.hap")).unwrap_err();
        assert_eq!(err.code(), reason::HAP_MISSING);
    }

    #[test]
    fn non_zip_file_is_hap_not_zip() {
        with_temp_hap("not-zip", b"hello, not a zip", |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_NOT_ZIP);
        });
    }

    #[test]
    fn unsafe_entry_name_is_refused() {
        let bytes = zip_bytes(&[
            ("module.json", GOOD_MODULE.as_bytes(), true),
            ("../evil", b"x", false),
        ]);
        with_temp_hap("slip", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        });
    }

    #[test]
    fn absolute_entry_name_is_refused() {
        let bytes = zip_bytes(&[
            ("module.json", GOOD_MODULE.as_bytes(), true),
            ("/etc/passwd", b"x", false),
        ]);
        with_temp_hap("absolute", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        });
    }

    #[test]
    fn symlink_entry_is_refused() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file("module.json", options(true)).unwrap();
        writer.write_all(GOOD_MODULE.as_bytes()).unwrap();
        writer
            .add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        with_temp_hap("symlink", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        });
    }

    #[test]
    fn encrypted_entry_is_unsupported() {
        let mut bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), false)]);
        // Set the "encrypted" general-purpose bit in both headers.  The crate
        // refuses the entry before reading any data.
        bytes[6] |= 0x01;
        let central = central_signature_offset(&bytes);
        bytes[central + 8] |= 0x01;
        with_temp_hap("encrypted", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSUPPORTED);
        });
    }

    #[test]
    fn corrupt_central_directory_is_invalid() {
        let mut bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), true)]);
        let central = central_signature_offset(&bytes);
        bytes[central] ^= 0xFF;
        with_temp_hap("corrupt-central", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_INVALID);
        });
    }

    #[test]
    fn corrupt_crc_is_invalid() {
        let mut bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), false)]);
        let data_at = bytes
            .windows(GOOD_MODULE.len())
            .position(|window| window == GOOD_MODULE.as_bytes())
            .unwrap();
        bytes[data_at + 8] ^= 0x01;
        with_temp_hap("corrupt-crc", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_INVALID);
        });
    }

    #[test]
    fn declared_metadata_size_limit_is_checked_directly() {
        let path = Path::new("fixture.hap");
        check_declared_metadata_size(path, "module.json", MAX_METADATA_ENTRY_BYTES as u64)
            .unwrap();
        let err = check_declared_metadata_size(
            path,
            "module.json",
            MAX_METADATA_ENTRY_BYTES as u64 + 1,
        )
        .unwrap_err();
        assert_eq!(err.code(), reason::HAP_ENTRY_TOO_LARGE);
        assert!(err.to_string().contains("1 MiB"), "{err}");
    }

    #[test]
    fn zip64_locator_maps_to_zip_unsupported() {
        let bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), true)]);
        with_temp_hap("zip64-locator", &with_zip64_locator(bytes), |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSUPPORTED);
        });
    }

    #[test]
    fn excess_entry_count_maps_to_entry_too_large() {
        // The scan rejects the declared count before any directory walk, so a
        // bare EOCD is enough; nothing here reaches the zip crate.
        with_temp_hap("too-many", &raw_eocd(5000, 0, 0), |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ENTRY_TOO_LARGE);
        });
    }

    #[test]
    fn unknown_compression_method_maps_to_zip_unsupported() {
        let bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), false)]);
        with_temp_hap("method-12", &with_method(bytes, 12), |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSUPPORTED);
        });
    }

    #[test]
    fn oversize_metadata_entry_is_too_large_before_inflating() {
        // Declares (and stores) 2 MiB under the target name: the declared
        // size alone refuses it, before any inflate.
        let big = vec![b'a'; 2 * 1024 * 1024];
        let bytes = zip_bytes(&[("module.json", &big, true)]);
        with_temp_hap("too-large", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ENTRY_TOO_LARGE);
        });
    }
}
