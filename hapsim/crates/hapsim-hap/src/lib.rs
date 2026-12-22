//! HAP preflight (P4-A): read the compiled `module.json` / `config.json`
//! metadata, validate it with [`hapsim_plan::hap_meta`], and stop.
//!
//! P4-A does **not** install, unpack, sign-check or run anything.  It exists
//! so `hapsim <hap>` and `run <bundle> --hap FILE` can fail closed on a bad
//! archive or unsafe metadata before any write or exec.
//!
//! Limits (all enforced in [`preflight`], documented in README/DESIGN):
//!
//! * HAP file: at most 64 MiB;
//! * central directory: at most 4096 entries and 4 MiB;
//! * `module.json` / `config.json`: at most 1 MiB uncompressed each; inflate
//!   stops the moment the output exceeds the declared size or that cap;
//! * the sum of declared uncompressed sizes: at most 64 MiB.
//!
//! ZIP constraints: stored (0) and deflate (8) only; ZIP64, multi-disk,
//! encrypted entries and any other compression method are refused with
//! `hap-zip-unsupported`.  Entry names must be relative, use `/`, contain no
//! NUL, `\`, `.`/`..` component or drive letter; symbolic-link entries are
//! refused.  All of these are `hap-zip-unsafe`.  Malformed structures and bad
//! CRC-32 are `hap-zip-invalid`; a file without an EOCD is `hap-not-zip`.
//!
//! `module.json5` is the source form; a built HAP carries the compiled
//! `module.json`, which is what P4-A reads.

mod inflate;
mod zip;

use std::path::Path;

use hapsim_dscore::{reason, Error, Result};
use hapsim_plan::hap_meta::{self, HapMetadata};
use hapsim_profile::json::{self, Json};

pub use zip::{
    MAX_CENTRAL_DIR_BYTES, MAX_ENTRIES, MAX_HAP_BYTES, MAX_METADATA_ENTRY_BYTES,
    MAX_TOTAL_UNCOMPRESSED_BYTES,
};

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

fn zip_error(path: &Path, err: zip::ZipError) -> Error {
    let token = match err.problem {
        zip::Problem::NotZip => reason::HAP_NOT_ZIP,
        zip::Problem::Unsupported => reason::HAP_ZIP_UNSUPPORTED,
        zip::Problem::Unsafe => reason::HAP_ZIP_UNSAFE,
        zip::Problem::Invalid => reason::HAP_ZIP_INVALID,
        zip::Problem::TooLarge => reason::HAP_ENTRY_TOO_LARGE,
    };
    hap_error(path, token, err.detail)
}

/// Read and validate one HAP's metadata.  No file is created or modified.
pub fn preflight(path: &Path) -> Result<HapPreflight> {
    let data = read_hap(path)?;
    let entries = zip::read_central_directory(&data).map_err(|err| zip_error(path, err))?;

    let module_entry = entries.iter().find(|entry| entry.name == "module.json");
    let config_entry = entries.iter().find(|entry| entry.name == "config.json");
    if module_entry.is_none() && config_entry.is_none() {
        return Err(hap_error(
            path,
            reason::HAP_ENTRY_MISSING,
            "neither module.json nor config.json is present",
        ));
    }

    let module_text = match module_entry {
        Some(entry) => Some(read_text(path, &data, entry)?),
        None => None,
    };
    let config_text = match config_entry {
        Some(entry) => Some(read_text(path, &data, entry)?),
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
    use std::io::Read;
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

fn read_text(
    path: &Path,
    data: &[u8],
    entry: &zip::CentralEntry,
) -> Result<String> {
    let bytes = zip::extract(data, entry).map_err(|err| zip_error(path, err))?;
    String::from_utf8(bytes).map_err(|_| {
        hap_error(
            path,
            reason::HAP_JSON_INVALID,
            format!("{}: not valid UTF-8", entry.name),
        )
    })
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

/// Test-only helpers shared by the unit tests.
#[cfg(test)]
pub(crate) mod tests {
    /// A valid raw DEFLATE stream made of stored blocks.  The unit tests need
    /// to exercise the zip reader without pulling in a compressor; stored
    /// blocks are accepted by the inflater and by every real unzip.
    pub(crate) fn deflate(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if data.is_empty() {
            out.push(0x01);
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&(!0u16).to_le_bytes());
            return out;
        }
        let chunks: Vec<&[u8]> = data.chunks(0xFFFF).collect();
        for (index, chunk) in chunks.iter().enumerate() {
            let last = index + 1 == chunks.len();
            out.push(if last { 0x01 } else { 0x00 });
            out.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            out.extend_from_slice(&(!(chunk.len() as u16)).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out
    }

    use super::*;
    use std::path::PathBuf;

    fn zip_bytes(entries: &[(&str, &[u8], u16, u32)]) -> Vec<u8> {
        let mut body = Vec::new();
        let mut central = Vec::new();
        for (name, data, method, attrs) in entries {
            let offset = body.len() as u32;
            let payload = if *method == zip::METHOD_DEFLATE {
                deflate(data)
            } else {
                data.to_vec()
            };
            let crc = crc32(data);
            let name_bytes = name.as_bytes();
            body.extend_from_slice(&zip::SIG_LOCAL.to_le_bytes());
            body.extend_from_slice(&20u16.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&method.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&crc.to_le_bytes());
            body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(name_bytes);
            body.extend_from_slice(&payload);

            central.extend_from_slice(&zip::SIG_CENTRAL.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&attrs.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = body.len() as u32;
        let cd_size = central.len() as u32;
        let mut out = body;
        out.extend_from_slice(&central);
        out.extend_from_slice(&zip::SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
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

    const GOOD_MODULE: &str = r#"{
        "app": {"bundleName": "com.example.app"},
        "module": {
            "name": "entry",
            "type": "entry",
            "mainElement": "EntryAbility",
            "abilities": [{"name": "EntryAbility"}, {"name": "Other$Ability"}]
        }
    }"#;

    #[test]
    fn preflights_module_json_and_uses_the_declared_ability() {
        let path = temp_hap(
            "good",
            &zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), zip::METHOD_DEFLATE, 0)]),
        );
        let pf = preflight(&path).unwrap();
        assert_eq!(pf.bundle_name, "com.example.app");
        assert_eq!(pf.module_name, "entry");
        assert_eq!(pf.ability.as_deref(), Some("EntryAbility"));
        assert_eq!(pf.module_type, "entry");
        assert_eq!(pf.entry, HapEntry::ModuleJson);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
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
        let path = temp_hap(
            "config",
            &zip_bytes(&[("config.json", config.as_bytes(), zip::METHOD_STORED, 0)]),
        );
        let pf = preflight(&path).unwrap();
        assert_eq!(pf.bundle_name, "com.example.fa");
        assert_eq!(pf.module_type, "fa");
        assert_eq!(pf.ability.as_deref(), Some("MainAbility"));
        assert_eq!(pf.entry, HapEntry::ConfigJson);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn module_json_wins_and_config_bundle_must_match() {
        let config = r#"{"app": {"bundleName": "com.example.other"}}"#;
        let path = temp_hap(
            "mismatch",
            &zip_bytes(&[
                ("module.json", GOOD_MODULE.as_bytes(), zip::METHOD_DEFLATE, 0),
                ("config.json", config.as_bytes(), zip::METHOD_DEFLATE, 0),
            ]),
        );
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_METADATA_MISMATCH);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn missing_both_entries_is_entry_missing() {
        let path = temp_hap(
            "missing",
            &zip_bytes(&[("ets/modules.abc", b"abc", zip::METHOD_DEFLATE, 0)]),
        );
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ENTRY_MISSING);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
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
            let path = temp_hap(
                "bad-meta",
                &zip_bytes(&[("module.json", json.as_bytes(), zip::METHOD_DEFLATE, 0)]),
            );
            let err = preflight(&path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_METADATA_INVALID, "{field}");
            assert!(
                err.to_string().contains(field),
                "{field} not in error: {err}"
            );
            std::fs::remove_dir_all(path.parent().unwrap()).ok();
        }
    }

    #[test]
    fn invalid_json_is_json_invalid() {
        let path = temp_hap(
            "bad-json",
            &zip_bytes(&[("module.json", b"{not json", zip::METHOD_DEFLATE, 0)]),
        );
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_JSON_INVALID);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn hap_file_over_the_size_limit_is_refused() {
        let path = temp_hap("huge-file", b"");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap();
        file.set_len(MAX_HAP_BYTES + 1).unwrap();
        drop(file);
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ENTRY_TOO_LARGE);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn missing_file_is_hap_missing() {
        let err = preflight(Path::new("/nonexistent/definitely-not-a.hap")).unwrap_err();
        assert_eq!(err.code(), reason::HAP_MISSING);
    }

    #[test]
    fn non_zip_file_is_hap_not_zip() {
        let path = temp_hap("not-zip", b"hello, not a zip");
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_NOT_ZIP);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn unsafe_entry_name_is_refused() {
        let path = temp_hap(
            "slip",
            &zip_bytes(&[
                ("module.json", GOOD_MODULE.as_bytes(), zip::METHOD_DEFLATE, 0),
                ("../evil", b"x", zip::METHOD_STORED, 0),
            ]),
        );
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn symlink_entry_is_refused() {
        let path = temp_hap(
            "symlink",
            &zip_bytes(&[
                ("module.json", GOOD_MODULE.as_bytes(), zip::METHOD_DEFLATE, 0),
                ("link", b"/etc/passwd", zip::METHOD_STORED, 0o120777 << 16),
            ]),
        );
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn oversize_metadata_entry_is_too_large_before_inflating() {
        // Declares (and stores) 2 MiB under the target name: the central
        // directory size alone refuses it, before any inflate.
        let big = vec![b'a'; 2 * 1024 * 1024];
        let path = temp_hap(
            "too-large",
            &zip_bytes(&[("module.json", &big, zip::METHOD_DEFLATE, 0)]),
        );
        let err = preflight(&path).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ENTRY_TOO_LARGE);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }
}
