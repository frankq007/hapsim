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
//! CRC-32 are `hap-zip-invalid`; a file without an EOCD is `hap-not-zip`; a
//! non-empty EOCD archive comment is `hap-zip-comment` (the device refuses
//! any non-empty comment, and preflight predicts installability).
//!
//! `module.json5` is the source form; a built HAP carries the compiled
//! `module.json`, which is what P4-A reads.

mod eocd;

use std::fs::OpenOptions;
use std::io::{Cursor, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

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
///
/// The version fields and the full ability list are carried for P4-B's
/// installer and `bundle.json`; the P4-A text/JSON contract prints neither, so
/// adding them does not change any existing output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HapPreflight {
    pub bundle_name: String,
    pub module_name: String,
    pub ability: Option<String>,
    pub module_type: String,
    pub entry: HapEntry,
    /// `app.versionName`, when present and a string.  Absent is not a
    /// preflight error: installation reports `install-version-missing`.
    pub version_name: Option<String>,
    /// `app.versionCode`, when present and an integer.
    pub version_code: Option<u64>,
    /// Every `module.abilities[].name`, in archive order (validated).
    pub abilities: Vec<String>,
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
        eocd::Problem::Comment => reason::HAP_ZIP_COMMENT,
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

/// Read the archive and verify the structural limits the crate does not
/// enforce.  Returns the raw bytes (the caller keeps them so installation can
/// hash, copy and extract exactly one read) and the verified entry count.
fn read_and_verify(path: &Path) -> Result<(Vec<u8>, usize)> {
    let data = read_hap(path)?;
    // Limits that the crate does not enforce (ZIP64, multi-disk, entry count,
    // declared central-directory size) must be refused before construction.
    let limits = eocd::scan_limits(&data).map_err(|err| scan_error(path, err))?;
    let archive =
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
    Ok((data, real_entries))
}

/// Which call site is preflighting the archive.  The ZIP, resource and name
/// validation is identical; only the two P6-2B "one installable HAP" refusals
/// depend on the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreflightMode {
    /// A single HAP that hapsim itself will install or launch: `hapsim <hap>`,
    /// the engine path and the P4-B installer.  A shared module (HSP) and a
    /// non-empty `module.dependencies` are refused.
    SingleHap,
    /// One package of `run --via-emulator`'s repeated `--hap` list.  Shared
    /// modules are the normal HSP input and dependency declarations are
    /// tolerated: the caller supplies the packages in install order and the
    /// device is the authority on whether they match.  The CLI still requires
    /// exactly one non-shared package and one bundle for the whole list.
    EmulatorPackage,
}

/// Read and validate one HAP's metadata.  No file is created or modified.
/// Equivalent to [`preflight_with`] in [`PreflightMode::SingleHap`].
pub fn preflight(path: &Path) -> Result<HapPreflight> {
    preflight_with(path, PreflightMode::SingleHap)
}

/// Read and validate one package for the given call site.  No file is created
/// or modified.
pub fn preflight_with(path: &Path, mode: PreflightMode) -> Result<HapPreflight> {
    let (data, _verified_entries) = read_and_verify(path)?;
    preflight_bytes(path, &data, mode)
}

/// Parse metadata out of bytes that [`read_and_verify`] has already accepted.
fn preflight_bytes(path: &Path, data: &[u8], mode: PreflightMode) -> Result<HapPreflight> {
    let mut archive =
        ZipArchive::new(Cursor::new(data)).map_err(|err| archive_error(path, err))?;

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
            let stage = parse_module_json(path, &module_text, mode)?;
            // Both files present: module.json wins.  A differing config.json
            // bundleName is a contradiction, not something to ignore.
            if let Some(config_text) = config {
                let bundle = parse_config_bundle(path, &config_text)?;
                // The config-only path validates through `validate`; when
                // module.json wins, config.json is only compared.  Validate
                // it here too, before it can enter the mismatch detail: the
                // detail is printed on one line and a JSON escape such as
                // \u000a would otherwise forge a second event-looking line.
                hap_meta::validate_bundle_name(&bundle).map_err(|err| {
                    metadata_invalid(path, "config.json", format!("app.bundleName: {err}"))
                })?;
                if bundle != stage.bundle_name {
                    return Err(hap_error(
                        path,
                        reason::HAP_METADATA_MISMATCH,
                        format!(
                            "module.json bundleName {:?} differs from config.json bundleName {:?}",
                            stage.bundle_name, bundle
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

/// A HAP read exactly once and already verified by [`read_and_verify`] and
/// [`preflight_bytes`].  Installation keeps the bytes so the SHA-256, the
/// `base.hap` copy and the extracted tree all describe the same file (no
/// second read, no TOCTOU window).
#[derive(Debug)]
pub struct HapPackage {
    path: PathBuf,
    data: Vec<u8>,
}

impl HapPackage {
    /// Read, verify and parse one HAP.  Equivalent to [`preflight`] but the
    /// verified bytes are retained.
    pub fn open(path: &Path) -> Result<(HapPackage, HapPreflight)> {
        let (data, _verified_entries) = read_and_verify(path)?;
        let preflight = preflight_bytes(path, &data, PreflightMode::SingleHap)?;
        Ok((
            HapPackage {
                path: path.to_path_buf(),
                data,
            },
            preflight,
        ))
    }

    /// The verified archive bytes (for `base.hap` and the SHA-256).
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// Extract every file entry below `dest`, which the caller has already
    /// created (0700).  Parent directories are created 0700 and files 0600,
    /// independent of umask.  Directory records are skipped; their contents
    /// create the directories on demand.
    ///
    /// The P4-A limits are re-applied to the same bytes: names and symlinks
    /// are re-checked, each entry is read with `take(declared + 1)` and must
    /// produce exactly its declared size, and the running total may not
    /// exceed the 64 MiB cap.  Returns the number of files written.
    pub fn extract_to(&self, dest: &Path) -> Result<usize> {
        let hap = self.path.as_path();
        let mut archive =
            ZipArchive::new(Cursor::new(self.data.as_slice())).map_err(|err| archive_error(hap, err))?;
        let mut written = 0usize;
        let mut produced_total: u64 = 0;
        for index in 0..archive.len() {
            let (name, relative, declared) = {
                let file = archive
                    .by_index(index)
                    .map_err(|err| archive_error(hap, err))?;
                let name = file.name().to_string();
                validate_name(hap, &name)?;
                if file.is_symlink() {
                    return Err(hap_error(
                        hap,
                        reason::HAP_ZIP_UNSAFE,
                        format!("entry {name:?} is a symbolic link"),
                    ));
                }
                if file.is_dir() {
                    continue;
                }
                let relative = match file.enclosed_name() {
                    Some(relative) => relative.to_path_buf(),
                    None => {
                        return Err(hap_error(
                            hap,
                            reason::HAP_ZIP_UNSAFE,
                            format!("entry name {name:?} is unsafe: escapes the archive root"),
                        ))
                    }
                };
                (name, relative, file.size())
            };
            create_private_parents(dest, &relative)?;
            let target = dest.join(&relative);
            let mut output = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&target)
                .map_err(|err| install_io(&target, format!("cannot create file: {err}")))?;
            output
                .set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|err| install_io(&target, format!("cannot set file mode: {err}")))?;
            let copied = {
                let mut source = archive
                    .by_index(index)
                    .map_err(|err| archive_error(hap, err))?;
                let mut limited = (&mut source).take(declared.saturating_add(1));
                std::io::copy(&mut limited, &mut output)
                    .map_err(|err| install_io(&target, format!("cannot write file: {err}")))?
            };
            if copied != declared {
                // The same check as the metadata read: a short or lying entry
                // is refused instead of leaving a truncated file behind.
                return Err(hap_error(
                    hap,
                    reason::HAP_ZIP_INVALID,
                    format!(
                        "entry {name:?} produced {copied} bytes but declares {declared}"
                    ),
                ));
            }
            produced_total = produced_total.checked_add(copied).ok_or_else(|| {
                hap_error(
                    hap,
                    reason::HAP_ENTRY_TOO_LARGE,
                    "extracted sizes overflow",
                )
            })?;
            if produced_total > MAX_TOTAL_UNCOMPRESSED_BYTES {
                return Err(hap_error(
                    hap,
                    reason::HAP_ENTRY_TOO_LARGE,
                    "extracted total exceeds the 64 MiB limit",
                ));
            }
            written += 1;
        }
        Ok(written)
    }

    /// Extract exactly one member to `dest` (a file path).  The parent
    /// directory is created 0700 and the file 0600, like [`Self::extract_to`].
    ///
    /// `hapsim run --entry-ohm` uses this to materialize the committed HAP's
    /// own `ets/modules.abc` next to the instance, so the engine executes the
    /// record the archive really carries instead of a repacked copy.  A
    /// missing member is `entry-abc-missing`; size/CRC violations reuse the
    /// same limits and reasons as a full extraction.
    pub fn extract_member_to(&self, name: &str, dest: &Path) -> Result<u64> {
        let hap = self.path.as_path();
        validate_name(hap, name)?;
        let mut archive =
            ZipArchive::new(Cursor::new(self.data.as_slice())).map_err(|err| archive_error(hap, err))?;
        let mut source = archive.by_name(name).map_err(|err| match err {
            ZipError::FileNotFound => hap_error(
                hap,
                reason::ENTRY_ABC_MISSING,
                format!("archive has no {name:?}"),
            ),
            other => archive_error(hap, other),
        })?;
        if source.is_symlink() || source.is_dir() {
            return Err(hap_error(
                hap,
                reason::HAP_ZIP_UNSAFE,
                format!("entry {name:?} is not a regular file"),
            ));
        }
        let declared = source.size();
        if declared > MAX_TOTAL_UNCOMPRESSED_BYTES {
            return Err(hap_error(
                hap,
                reason::HAP_ENTRY_TOO_LARGE,
                format!("entry {name:?} declares {declared} bytes"),
            ));
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| install_io(parent, format!("cannot create directory: {err}")))?;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
        // Re-runs replace the previous extraction (the instance may have run
        // before); never follow a symlink planted at the target.
        match std::fs::remove_file(dest) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(install_io(dest, format!("cannot replace file: {err}")));
            }
        }
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dest)
            .map_err(|err| install_io(dest, format!("cannot create file: {err}")))?;
        let copied = {
            let mut limited = (&mut source).take(declared.saturating_add(1));
            std::io::copy(&mut limited, &mut output)
                .map_err(|err| install_io(dest, format!("cannot write file: {err}")))?
        };
        if copied != declared {
            return Err(hap_error(
                hap,
                reason::HAP_ZIP_INVALID,
                format!("entry {name:?} produced {copied} bytes but declares {declared}"),
            ));
        }
        Ok(copied)
    }
}

fn install_io(path: &Path, detail: impl Into<String>) -> Error {
    Error::install(path.to_path_buf(), reason::INSTALL_IO, detail)
}

/// Create `relative`'s parent directories below `dest`, each 0700.  An
/// existing component is left alone: the only writer is this extraction (into
/// a fresh temporary tree), so it was created here with the same mode.
fn create_private_parents(dest: &Path, relative: &Path) -> Result<()> {
    let Some(parent) = relative.parent() else {
        return Ok(());
    };
    let mut current = dest.to_path_buf();
    for component in parent.components() {
        current.push(component);
        match std::fs::create_dir(&current) {
            Ok(()) => {
                std::fs::set_permissions(&current, std::fs::Permissions::from_mode(0o700))
                    .map_err(|err| {
                        install_io(&current, format!("cannot set directory mode: {err}"))
                    })?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(install_io(
                    &current,
                    format!("cannot create directory: {err}"),
                ))
            }
        }
    }
    Ok(())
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
    version_name: Option<String>,
    version_code: Option<u64>,
    abilities: Vec<String>,
}

impl ParsedMeta {
    fn into_preflight(self, entry: HapEntry) -> HapPreflight {
        HapPreflight {
            bundle_name: self.bundle_name,
            module_name: self.module_name,
            ability: self.ability,
            module_type: self.module_type,
            entry,
            version_name: self.version_name,
            version_code: self.version_code,
            abilities: self.abilities,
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

/// `app.versionCode` is optional.  A present but non-integer or negative
/// value is a metadata error: an installer must not silently drop it from
/// `bundle.json`.
fn optional_version_code(
    path: &Path,
    entry: &str,
    app: &Json,
) -> Result<Option<u64>> {
    const LABEL: &str = "app.versionCode";
    match app.get("versionCode") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Num(value))
            if *value >= 0.0 && value.fract() == 0.0 && *value < u64::MAX as f64 =>
        {
            Ok(Some(*value as u64))
        }
        Some(_) => Err(metadata_invalid(
            path,
            entry,
            format!("{LABEL} is not a non-negative integer"),
        )),
    }
}

/// Read `module.dependencies[].moduleName`.  Absent is an empty list; a
/// malformed value is a metadata error.  A non-empty list is handled by the
/// caller (it means the HAP needs an HSP, which hapsim does not support).
fn module_dependencies(path: &Path, entry: &str, module: &Json) -> Result<Vec<String>> {
    let items = match module.get("dependencies") {
        None | Some(Json::Null) => return Ok(Vec::new()),
        Some(Json::Arr(items)) => items,
        Some(_) => {
            return Err(metadata_invalid(
                path,
                entry,
                "module.dependencies is not an array",
            ))
        }
    };
    let mut names = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        if !matches!(item, Json::Obj(_)) {
            return Err(metadata_invalid(
                path,
                entry,
                format!("module.dependencies[{index}] is not an object"),
            ));
        }
        let label = format!("module.dependencies[{index}].moduleName");
        let name = string_field(path, entry, item, "moduleName", &label)?;
        // Same whitelist as module.name: this value reaches the refusal
        // detail (and, on the emulator path, the package planner's error
        // text), which is line-oriented.  A raw newline from a JSON escape
        // must be rejected here, not rendered into an event line.
        hap_meta::validate_module_name(&name)
            .map_err(|err| metadata_invalid(path, entry, format!("{label}: {err}")))?;
        names.push(name);
    }
    Ok(names)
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

fn parse_module_json(path: &Path, text: &str, mode: PreflightMode) -> Result<ParsedMeta> {
    const ENTRY: &str = "module.json";
    let root = parse_document(path, ENTRY, text)?;
    let app = object(path, ENTRY, &root, "app")?;
    let module = object(path, ENTRY, &root, "module")?;
    let bundle_name = string_field(path, ENTRY, app, "bundleName", "app.bundleName")?;
    let version_name = optional_string(path, ENTRY, app, "versionName", "app.versionName")?;
    let version_code = optional_version_code(path, ENTRY, app)?;
    let module_name = string_field(path, ENTRY, module, "name", "module.name")?;
    let module_type = string_field(path, ENTRY, module, "type", "module.type")?;
    // A shared module is an HSP: a library package, not an installable HAP.
    // The single-HAP paths refuse it; `--via-emulator` accepts it as one
    // package of a caller-ordered list (P6-2C).
    if module_type == "shared" && mode == PreflightMode::SingleHap {
        return Err(hap_error(
            path,
            reason::HAP_SHARED_MODULE,
            "module.type is 'shared': an HSP is not an installable HAP",
        ));
    }
    // `module.dependencies` lists external shared modules (HSPs) the built
    // HAP needs; HAR dependencies are compiled into the HAP and are absent
    // here (hvigor documents the field as "moduleName/versionCode of the HSP
    // dependencies").  A single HAP cannot provide them, so it fails closed
    // instead of passing preflight and failing on device.  The emulator path
    // accepts the declaration because the caller supplies the HSP packages;
    // hapsim does not resolve or reorder them (the device is the authority).
    let dependencies = module_dependencies(path, ENTRY, module)?;
    if !dependencies.is_empty() && mode == PreflightMode::SingleHap {
        return Err(hap_error(
            path,
            reason::HAP_MODULE_DEPENDENCY,
            format!(
                "module.dependencies requires external module(s) {}; \
                 HSP dependencies are not supported",
                dependencies.join(",")
            ),
        ));
    }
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
        version_name,
        version_code,
        abilities,
    })
}

fn parse_config_json(path: &Path, text: &str) -> Result<ParsedMeta> {
    const ENTRY: &str = "config.json";
    let root = parse_document(path, ENTRY, text)?;
    let app = object(path, ENTRY, &root, "app")?;
    let module = object(path, ENTRY, &root, "module")?;
    let bundle_name = string_field(path, ENTRY, app, "bundleName", "app.bundleName")?;
    let version_name = optional_string(path, ENTRY, app, "versionName", "app.versionName")?;
    let version_code = optional_version_code(path, ENTRY, app)?;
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
        // FA has no HSP semantics either, so this branch reads neither
        // module.type nor module.dependencies (not a missed check).
        module_type: "fa".to_string(),
        version_name,
        version_code,
        abilities,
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

    /// Fresh unique temp directory for a test that needs a destination tree.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hapsim-hap-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Mark the (single) central-directory record as a Unix symlink:
    /// S_IFLNK in the high 16 bits of the external attributes.  `ZipWriter`
    /// cannot express this (`unix_permissions` masks to `0o777`), so the depth
    /// tests patch the bytes.
    fn mark_symlink(mut bytes: Vec<u8>) -> Vec<u8> {
        let central = central_signature_offset(&bytes);
        bytes[central + 38..central + 42]
            .copy_from_slice(&(0o120777u32 << 16).to_le_bytes());
        bytes
    }

    /// Rewrite the (single) central record's declared uncompressed size.
    fn patch_declared_uncompressed(mut bytes: Vec<u8>, declared: u32) -> Vec<u8> {
        let central = central_signature_offset(&bytes);
        bytes[central + 24..central + 28].copy_from_slice(&declared.to_le_bytes());
        bytes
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
    fn shared_module_type_is_refused_as_hsp() {
        let json = GOOD_MODULE.replace("\"type\": \"entry\"", "\"type\": \"shared\"");
        let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
        with_temp_hap("shared", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_SHARED_MODULE);
            assert!(err.to_string().contains("shared"), "{err}");
        });
    }

    #[test]
    fn external_module_dependencies_are_refused() {
        let json = GOOD_MODULE.replace(
            "\"name\": \"entry\",",
            "\"name\": \"entry\",\n            \
             \"dependencies\": [{\"moduleName\": \"library\", \"versionCode\": 1000000}],",
        );
        let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
        with_temp_hap("dependency", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_MODULE_DEPENDENCY);
            assert!(err.to_string().contains("library"), "{err}");
        });
    }

    #[test]
    fn emulator_packages_accept_shared_and_dependency_declarations() {
        // The single-HAP refusals must not move: the same bytes are refused
        // by `preflight` and accepted as one package of an emulator run.
        let shared = GOOD_MODULE.replace("\"type\": \"entry\"", "\"type\": \"shared\"");
        let dependency = GOOD_MODULE.replace(
            "\"name\": \"entry\",",
            "\"name\": \"entry\",\n            \
             \"dependencies\": [{\"moduleName\": \"library\", \"versionCode\": 1000000}],",
        );
        for (label, json) in [("shared", shared), ("dependency", dependency)] {
            let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
            with_temp_hap(label, &bytes, |path| {
                let accepted = preflight_with(path, PreflightMode::EmulatorPackage).unwrap();
                assert_eq!(accepted.bundle_name, "com.example.app");
                let strict = preflight(path).unwrap_err();
                assert!(
                    matches!(
                        strict.code(),
                        reason::HAP_SHARED_MODULE | reason::HAP_MODULE_DEPENDENCY
                    ),
                    "{label}: {strict}"
                );
            });
        }
    }

    #[test]
    fn dependency_module_name_must_pass_the_name_whitelist() {
        // The JSON escape \u000a decodes to a raw newline.  Without the
        // module-name whitelist that value would be interpolated verbatim
        // into the hap-module-dependency detail and could forge a whole
        // event line.
        let json = GOOD_MODULE.replace(
            "\"name\": \"entry\",",
            "\"name\": \"entry\",\n            \
             \"dependencies\": [{\"moduleName\": \"lib\\u000a-fake\", \"versionCode\": 1}],",
        );
        let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
        with_temp_hap("bad-dependency-name", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_METADATA_INVALID);
            let text = err.to_string();
            assert!(
                text.contains("module.dependencies[0].moduleName"),
                "{text}"
            );
            assert!(!text.contains('\n'), "error is not one line: {text:?}");
        });
    }

    #[test]
    fn empty_module_dependencies_are_allowed() {
        let json = GOOD_MODULE.replace(
            "\"name\": \"entry\",",
            "\"name\": \"entry\",\n            \"dependencies\": [],",
        );
        let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
        with_temp_hap("no-dependency", &bytes, |path| {
            let pf = preflight(path).unwrap();
            assert_eq!(pf.module_type, "entry");
        });
    }

    #[test]
    fn malformed_module_dependencies_are_metadata_invalid() {
        for (label, field) in [
            ("not-array", "\"dependencies\": 1"),
            ("item-not-object", "\"dependencies\": [1]"),
            ("missing-moduleName", "\"dependencies\": [{\"versionCode\": 1}]"),
        ] {
            let json = GOOD_MODULE.replace(
                "\"name\": \"entry\",",
                &format!("\"name\": \"entry\",\n            {field},"),
            );
            let bytes = zip_bytes(&[("module.json", json.as_bytes(), true)]);
            with_temp_hap("bad-dependency", &bytes, |path| {
                let err = preflight(path).unwrap_err();
                assert_eq!(err.code(), reason::HAP_METADATA_INVALID, "{label}");
                assert!(
                    err.to_string().contains("module.dependencies"),
                    "{label}: {err}"
                );
            });
        }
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
    fn config_json_bundle_is_validated_before_the_mismatch_detail() {
        // The JSON is valid; \u000a decodes to a raw newline.  The config-only
        // path runs this value through `validate`, but when module.json wins
        // config.json is only compared.  Validating it first keeps the
        // one-line stderr contract: the mismatch detail must never carry a
        // raw newline that could forge a second event-looking line.
        let config = r#"{"app": {"bundleName": "com.example.app\u000aHAPSIM-FORGED appStarted=true"}}"#;
        let bytes = zip_bytes(&[
            ("module.json", GOOD_MODULE.as_bytes(), true),
            ("config.json", config.as_bytes(), true),
        ]);
        with_temp_hap("config-inject", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_METADATA_INVALID);
            let text = err.to_string();
            assert!(text.contains("config.json"), "{text}");
            assert!(!text.contains('\n'), "error is not one line: {text:?}");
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
    fn nested_or_duplicate_key_metadata_is_json_invalid() {
        // Depth beyond the shared JSON parser limit; the root object plus the
        // unknown field's arrays is one more than MAX_DEPTH.
        let deep = format!(
            r#"{{"app":{{"bundleName":"com.example.app"}},"module":{{"name":"entry","type":"entry"}},"x":{}{}}}"#,
            "[".repeat(json::MAX_DEPTH),
            "]".repeat(json::MAX_DEPTH),
        );
        let dup = r#"{"app":{"bundleName":"com.example.app","bundleName":"com.example.app"},"module":{"name":"entry","type":"entry"}}"#;
        for (label, text) in [("deep", deep.as_str()), ("duplicate", dup)] {
            let bytes = zip_bytes(&[("module.json", text.as_bytes(), true)]);
            with_temp_hap(label, &bytes, |path| {
                let err = preflight(path).unwrap_err();
                assert_eq!(err.code(), reason::HAP_JSON_INVALID, "{label}: {err}");
            });
        }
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

    const VERSIONED_MODULE: &str = r#"{
        "app": {"bundleName": "com.example.app", "versionName": "1.0.0", "versionCode": 42},
        "module": {
            "name": "entry",
            "type": "entry",
            "mainElement": "EntryAbility",
            "abilities": [{"name": "EntryAbility"}, {"name": "Other$Ability"}]
        }
    }"#;

    #[test]
    fn version_fields_and_ability_list_are_extracted() {
        let bytes = zip_bytes(&[("module.json", VERSIONED_MODULE.as_bytes(), true)]);
        with_temp_hap("version", &bytes, |path| {
            let pf = preflight(path).unwrap();
            assert_eq!(pf.version_name.as_deref(), Some("1.0.0"));
            assert_eq!(pf.version_code, Some(42));
            assert_eq!(pf.abilities, vec!["EntryAbility", "Other$Ability"]);
        });
    }

    #[test]
    fn version_fields_are_optional_and_config_json_carries_them_too() {
        let config = r#"{
            "app": {"bundleName": "com.example.fa", "versionName": "2.1", "versionCode": 7},
            "module": {"name": "entry", "mainAbility": "MainAbility",
                       "abilities": [{"name": "MainAbility"}]}
        }"#;
        let bytes = zip_bytes(&[("config.json", config.as_bytes(), false)]);
        with_temp_hap("version-fa", &bytes, |path| {
            let pf = preflight(path).unwrap();
            assert_eq!(pf.version_name.as_deref(), Some("2.1"));
            assert_eq!(pf.version_code, Some(7));
        });
        // GOOD_MODULE has neither key: preflight still succeeds (installation
        // is what reports install-version-missing).
        let bytes = zip_bytes(&[("module.json", GOOD_MODULE.as_bytes(), true)]);
        with_temp_hap("version-absent", &bytes, |path| {
            let pf = preflight(path).unwrap();
            assert_eq!(pf.version_name, None);
            assert_eq!(pf.version_code, None);
        });
    }

    #[test]
    fn a_non_integer_version_code_is_metadata_invalid() {
        let module = r#"{
            "app": {"bundleName": "com.example.app", "versionCode": 1.5},
            "module": {"name": "entry", "type": "entry",
                       "abilities": [{"name": "EntryAbility"}]}
        }"#;
        let bytes = zip_bytes(&[("module.json", module.as_bytes(), true)]);
        with_temp_hap("version-code-float", &bytes, |path| {
            let err = preflight(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_METADATA_INVALID);
        });
    }

    #[test]
    fn package_extracts_every_file_with_private_modes() {
        let payload = b"console.log('hi');";
        let bytes = zip_bytes(&[
            ("module.json", VERSIONED_MODULE.as_bytes(), true),
            ("ets/pages/index.js", payload, true),
            ("resources/base/media/icon.png", b"\x89PNG", false),
        ]);
        with_temp_hap("extract", &bytes, |path| {
            let (package, pf) = HapPackage::open(path).unwrap();
            assert_eq!(pf.version_name.as_deref(), Some("1.0.0"));
            assert_eq!(package.bytes(), bytes.as_slice());
            let dest = path.parent().unwrap().join("tree");
            std::fs::create_dir(&dest).unwrap();
            assert_eq!(package.extract_to(&dest).unwrap(), 3);
            assert_eq!(
                std::fs::read(dest.join("ets/pages/index.js")).unwrap(),
                payload
            );
            use std::os::unix::fs::PermissionsExt;
            let file_mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode(&dest.join("module.json")), 0o600);
            assert_eq!(file_mode(&dest.join("ets")), 0o700);
            assert_eq!(file_mode(&dest.join("ets/pages")), 0o700);
        });
    }

    #[test]
    fn package_extraction_rechecks_unsafe_names() {
        let bytes = zip_bytes(&[
            ("module.json", GOOD_MODULE.as_bytes(), true),
            ("../escape.txt", b"x", false),
        ]);
        with_temp_hap("extract-unsafe", &bytes, |path| {
            // Preflight itself refuses the unsafe name, so open() is enough.
            let err = HapPackage::open(path).unwrap_err();
            assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        });
    }

    // The next tests build `HapPackage` directly: `open()` always preflights
    // first (lib.rs:223/:231), so these exercise the `extract_to` re-checks
    // (lib.rs:388/:389) that the CLI install path can never reach.  They are
    // the depth layer's only guard.

    #[test]
    fn package_extraction_rechecks_symlink_entries() {
        let bytes = mark_symlink(zip_bytes(&[("link", b"/etc/passwd", false)]));
        let dir = temp_dir("extract-depth-symlink");
        let dest = dir.join("tree");
        std::fs::create_dir(&dest).unwrap();
        let package = HapPackage {
            path: dir.join("fixture.hap"),
            data: bytes,
        };
        let err = package.extract_to(&dest).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        assert!(err.to_string().contains("symbolic link"), "{err}");
        // Refused before opening any output file.
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn package_extraction_rechecks_unsafe_names_without_preflight() {
        // Unsafe entry first.  With validate_name removed the curated name
        // still fails the crate's enclosed_name fallback, but only with the
        // generic "escapes the archive root" detail; pinning our specific
        // "'.' or '..'" message is what guards the extract_to validate_name
        // call itself.
        let bytes = zip_bytes(&[("../escape.txt", b"x", false)]);
        let dir = temp_dir("extract-depth-name");
        let dest = dir.join("tree");
        std::fs::create_dir(&dest).unwrap();
        let package = HapPackage {
            path: dir.join("fixture.hap"),
            data: bytes,
        };
        let err = package.extract_to(&dest).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ZIP_UNSAFE);
        assert!(err.to_string().contains("'.' or '..' component"), "{err}");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn package_extraction_rejects_an_over_declared_size() {
        // Stored payload is 4 bytes but the central record claims 5.  The
        // `take(declared + 1)` copy stops at the real EOF and the
        // `copied != declared` check fires *after* the target was
        // truncate-opened and the 4-byte prefix written.  The error leaves
        // dest content undefined (here the copied prefix), so every caller
        // must discard the tree; the installer does with `remove_dir_all`.
        // Assert the current residue so a future change to write-then-check
        // is visible instead of silent.
        let bytes =
            patch_declared_uncompressed(zip_bytes(&[("data.txt", b"abcd", false)]), 5);
        let dir = temp_dir("extract-depth-size");
        let dest = dir.join("tree");
        std::fs::create_dir(&dest).unwrap();
        let package = HapPackage {
            path: dir.join("fixture.hap"),
            data: bytes,
        };
        let err = package.extract_to(&dest).unwrap_err();
        assert_eq!(err.code(), reason::HAP_ZIP_INVALID);
        assert!(err.to_string().contains("produced 4 bytes but declares 5"), "{err}");
        // The residue is the copied prefix, not a zero-length file.
        assert_eq!(std::fs::read(dest.join("data.txt")).unwrap(), b"abcd");
        std::fs::remove_dir_all(&dir).ok();
    }
}
