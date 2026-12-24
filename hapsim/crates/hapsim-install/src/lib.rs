//! Atomic HAP bundle installation (P4-B, DESIGN §5 Step 1).
//!
//! Layout: `<data-root>/data/bundles/<bundleName>/<versionName>/` holds every
//! HAP entry at the version root, plus `bundle.json` (metadata, 0600) and
//! `base.hap` (the original archive, 0600).  Nothing under `data/app`,
//! `data/storage` or `data/param` is written.
//!
//! The tree is built in a sibling `.tmp-<version>-<pid>-<n>` directory (same
//! filesystem) and renamed into place; an existing version is first renamed
//! to `.old-<version>-<pid>-<n>` and deleted after the new tree is active.
//! Any failure removes the temporary tree, and a failed activation restores
//! the previous version, so a refusal never leaves a half-installed bundle.
//!
//! Locking and data-root validation belong to the caller (`hapsim-run`): the
//! installer is invoked only while the instance lock is held.  It does
//! re-validate `app.versionName` and re-read the HAP once through
//! [`hapsim_hap::HapPackage`], so extraction, `base.hap` and `hapSha256` all
//! come from the bytes that were just verified.

pub mod sha256;

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hapsim_dscore::{reason, Error, Result};
use hapsim_hap::{HapPackage, HapPreflight};
use hapsim_plan::hap_meta;
use hapsim_profile::json;

/// `bundle.json` schema version written by this installer.
pub const SCHEMA_VERSION: u64 = 1;

/// Result of a successful install.  `path` is the active version directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub bundle: String,
    pub version: String,
    pub path: PathBuf,
    pub entry_count: usize,
    pub hap_sha256: String,
}

/// The active directory for one bundle version.
pub fn version_dir(data_root: &Path, bundle: &str, version: &str) -> PathBuf {
    data_root
        .join("data")
        .join("bundles")
        .join(bundle)
        .join(version)
}

/// Install `hap` into `<data_root>/data/bundles/<bundleName>/<versionName>/`.
///
/// The caller must already hold the instance lock and have validated the data
/// root.  Existing versions are replaced atomically; other versions of the
/// same bundle are untouched.
pub fn install(data_root: &Path, hap: &Path) -> Result<InstallOutcome> {
    // One read: metadata, sha256, base.hap and the extracted tree all use the
    // bytes accepted here.
    let (package, meta) = HapPackage::open(hap)?;
    let version = resolve_version(hap, &meta)?;
    let bundle = meta.bundle_name.clone();
    hap_meta::validate_bundle_name(&bundle).map_err(|err| {
        Error::install(
            hap,
            reason::INSTALL_IO,
            format!("HAP app.bundleName is not a safe path component: {err}"),
        )
    })?;

    let bundle_dir = ensure_bundle_dir(data_root, &bundle)?;
    let temp = create_temp_dir(&bundle_dir, &version)?;

    let built = build_tree(&temp, &package, &meta, &version);
    let (entry_count, hap_sha256) = match built {
        Ok(built) => built,
        Err(err) => {
            let _ = fs::remove_dir_all(&temp);
            return Err(err);
        }
    };

    match activate(&bundle_dir, &temp, &version) {
        Ok(()) => Ok(InstallOutcome {
            path: version_dir(data_root, &bundle, &version),
            bundle,
            version,
            entry_count,
            hap_sha256,
        }),
        Err(err) => {
            // `activate` restores or names any directory it could not clean.
            let _ = fs::remove_dir_all(&temp);
            Err(err)
        }
    }
}

/// Resolve `app.versionName`: absent is `install-version-missing`, unusable
/// as one path component is `install-version-invalid`.  No write happens
/// before this check.
fn resolve_version(hap: &Path, meta: &HapPreflight) -> Result<String> {
    let version = meta.version_name.clone().ok_or_else(|| {
        Error::install(
            hap,
            reason::INSTALL_VERSION_MISSING,
            "app.versionName is missing, so no install directory can be named",
        )
    })?;
    hap_meta::validate_version_name(&version).map_err(|err| {
        Error::install(hap, reason::INSTALL_VERSION_INVALID, err.to_string())
    })?;
    Ok(version)
}

/// Create `<data_root>/data`, `.../bundles` and `.../<bundle>`, each 0700
/// when newly created.  Existing directories keep their mode: a previous
/// install already created them 0700, and an unwritable directory must fail
/// the install rather than be silently repaired.
fn ensure_bundle_dir(data_root: &Path, bundle: &str) -> Result<PathBuf> {
    let mut current = data_root.to_path_buf();
    for component in ["data", "bundles", bundle] {
        current.push(component);
        match fs::create_dir(&current) {
            Ok(()) => set_dir_mode(&current)?,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(install_io(
                    &current,
                    format!("cannot create bundle directory: {err}"),
                ))
            }
        }
    }
    Ok(current)
}

fn set_dir_mode(path: &Path) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|err| install_io(path, format!("cannot set directory mode 0700: {err}")))
}

/// Create a fresh `.tmp-<version>-<pid>-<n>` directory next to the final
/// version directory (same filesystem, so the later rename is atomic).
fn create_temp_dir(bundle_dir: &Path, version: &str) -> Result<PathBuf> {
    for n in 0..1000u32 {
        let candidate = bundle_dir.join(format!(".tmp-{version}-{}-{n}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                set_dir_mode(&candidate)?;
                return Ok(candidate);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(install_io(
                    &candidate,
                    format!("cannot create temporary install directory: {err}"),
                ))
            }
        }
    }
    Err(install_io(
        bundle_dir,
        "cannot create a temporary install directory: 1000 names already exist",
    ))
}

/// Extract the HAP and write `bundle.json`/`base.hap` into `temp`.
/// Returns the extracted file count and the HAP's SHA-256 (hex).
fn build_tree(
    temp: &Path,
    package: &HapPackage,
    meta: &HapPreflight,
    version: &str,
) -> Result<(usize, String)> {
    let hap_sha256 = sha256::sha256_hex(package.bytes());
    let entry_count = package.extract_to(temp)?;
    let manifest = bundle_json(meta, version, &hap_sha256, entry_count);
    write_private(&temp.join("bundle.json"), manifest.as_bytes())?;
    write_private(&temp.join("base.hap"), package.bytes())?;
    Ok((entry_count, hap_sha256))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|err| install_io(path, format!("cannot create file: {err}")))?;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|err| install_io(path, format!("cannot set file mode 0600: {err}")))?;
    file.write_all(bytes)
        .map_err(|err| install_io(path, format!("cannot write file: {err}")))?;
    Ok(())
}

/// Compact, deterministic `bundle.json` (schema version 1).  Strings are
/// quoted by the shared JSON writer; `versionCode` is written as an integer
/// (or null) so large codes lose no precision.
fn bundle_json(
    meta: &HapPreflight,
    version: &str,
    hap_sha256: &str,
    entry_count: usize,
) -> String {
    let abilities = meta
        .abilities
        .iter()
        .map(|ability| json::quote(ability))
        .collect::<Vec<_>>()
        .join(",");
    let main_ability = match &meta.ability {
        Some(ability) => json::quote(ability),
        None => "null".to_string(),
    };
    let version_code = match meta.version_code {
        Some(code) => code.to_string(),
        None => "null".to_string(),
    };
    format!(
        "{{\"schemaVersion\":{SCHEMA_VERSION},\"bundleName\":{},\"versionName\":{},\"versionCode\":{},\"moduleName\":{},\"moduleType\":{},\"abilities\":[{}],\"mainAbility\":{},\"hapSha256\":\"{}\",\"entryCount\":{}}}\n",
        json::quote(&meta.bundle_name),
        json::quote(version),
        version_code,
        json::quote(&meta.module_name),
        json::quote(&meta.module_type),
        abilities,
        main_ability,
        hap_sha256,
        entry_count,
    )
}

/// Move `temp` to `<bundle_dir>/<version>`, replacing an existing install.
/// The old tree is deleted only after the new one is active; a failed
/// activation restores it.
fn activate(bundle_dir: &Path, temp: &Path, version: &str) -> Result<()> {
    let final_dir = bundle_dir.join(version);
    if fs::symlink_metadata(&final_dir).is_err() {
        fs::rename(temp, &final_dir).map_err(|err| {
            Error::install(
                &final_dir,
                reason::INSTALL_ATOMIC,
                format!("cannot activate the new install: {err}"),
            )
        })?;
        return Ok(());
    }

    let old = unique_old_dir(bundle_dir, version)?;
    fs::rename(&final_dir, &old).map_err(|err| {
        Error::install(
            &final_dir,
            reason::INSTALL_ATOMIC,
            format!("cannot move the existing install aside: {err}"),
        )
    })?;
    match fs::rename(temp, &final_dir) {
        Ok(()) => {
            if let Err(err) = fs::remove_dir_all(&old) {
                return Err(Error::install(
                    &old,
                    reason::INSTALL_ATOMIC,
                    format!(
                        "new version is active but the previous install could not be removed: {err}"
                    ),
                ));
            }
            Ok(())
        }
        Err(err) => match fs::rename(&old, &final_dir) {
            Ok(()) => Err(Error::install(
                &final_dir,
                reason::INSTALL_ATOMIC,
                format!("cannot activate the new install: {err}; previous install restored"),
            )),
            Err(rollback_err) => Err(Error::install(
                &final_dir,
                reason::INSTALL_ATOMIC,
                format!(
                    "cannot activate the new install: {err}; restoring the previous install also failed: {rollback_err}; it remains at {}",
                    old.display()
                ),
            )),
        },
    }
}

fn unique_old_dir(bundle_dir: &Path, version: &str) -> Result<PathBuf> {
    for n in 0..1000u32 {
        let candidate = bundle_dir.join(format!(".old-{version}-{}-{n}", std::process::id()));
        if fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }
    Err(Error::install(
        bundle_dir,
        reason::INSTALL_ATOMIC,
        "cannot name a directory for the previous install: 1000 names already exist",
    ))
}

fn install_io(path: &Path, detail: impl Into<String>) -> Error {
    Error::install(path.to_path_buf(), reason::INSTALL_IO, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hapsim-install-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn hap_bytes(version: Option<&str>, marker: &[u8]) -> Vec<u8> {
        let version_fields = match version {
            Some(version) => format!(",\"versionName\":\"{version}\",\"versionCode\":7"),
            None => String::new(),
        };
        let module = format!(
            "{{\"app\":{{\"bundleName\":\"com.example.app\"{version_fields}}},\
             \"module\":{{\"name\":\"entry\",\"type\":\"entry\",\
             \"mainElement\":\"EntryAbility\",\
             \"abilities\":[{{\"name\":\"EntryAbility\"}},{{\"name\":\"Other$Ability\"}}]}}}}"
        );
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in [
            ("module.json", module.as_bytes()),
            ("ets/pages/index.js", marker),
            ("resources/base/media/icon.png", b"\x89PNG\r\n"),
        ] {
            writer.start_file(name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn write_hap(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn tree(root: &Path) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u32)>) {
            let mut entries = fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap())
                .collect::<Vec<_>>();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
                out.push((
                    path.strip_prefix(root).unwrap().display().to_string(),
                    mode,
                ));
                if path.is_dir() {
                    walk(root, &path, out);
                }
            }
        }
        walk(root, root, &mut out);
        out
    }

    fn contents(root: &Path) -> Vec<(String, Vec<u8>)> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
            let mut entries = fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap())
                .collect::<Vec<_>>();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.push((
                        path.strip_prefix(root).unwrap().display().to_string(),
                        fs::read(&path).unwrap(),
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn install_writes_the_version_tree_and_manifest() {
        let root = temp_root("tree");
        let bytes = hap_bytes(Some("1.0.0"), b"v1 marker");
        let hap = write_hap(&root, "installable-v1.hap", &bytes);
        let outcome = install(&root, &hap).unwrap();
        let version_root = root.join("data/bundles/com.example.app/1.0.0");
        assert_eq!(outcome.path, version_root);
        assert_eq!(outcome.bundle, "com.example.app");
        assert_eq!(outcome.version, "1.0.0");
        assert_eq!(outcome.entry_count, 3);
        assert_eq!(outcome.hap_sha256, sha256::sha256_hex(&bytes));
        assert_eq!(
            fs::read(version_root.join("ets/pages/index.js")).unwrap(),
            b"v1 marker"
        );
        assert_eq!(fs::read(version_root.join("base.hap")).unwrap(), bytes);

        let manifest = fs::read_to_string(version_root.join("bundle.json")).unwrap();
        assert!(manifest.contains("\"schemaVersion\":1"));
        assert!(manifest.contains("\"bundleName\":\"com.example.app\""));
        assert!(manifest.contains("\"versionName\":\"1.0.0\""));
        assert!(manifest.contains("\"versionCode\":7"));
        assert!(manifest.contains("\"moduleName\":\"entry\""));
        assert!(manifest.contains("\"moduleType\":\"entry\""));
        assert!(manifest.contains("\"abilities\":[\"EntryAbility\",\"Other$Ability\"]"));
        assert!(manifest.contains("\"mainAbility\":\"EntryAbility\""));
        assert!(manifest.contains(&format!("\"hapSha256\":\"{}\"", outcome.hap_sha256)));
        assert!(manifest.contains("\"entryCount\":3"));

        for (path, mode) in tree(&version_root) {
            let is_dir = version_root.join(&path).is_dir();
            assert_eq!(mode, if is_dir { 0o700 } else { 0o600 }, "{path}");
        }
        assert_eq!(
            fs::metadata(root.join("data/bundles")).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(root.join("data/bundles/com.example.app"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn same_version_reinstall_is_idempotent_and_leaves_no_residue() {
        let root = temp_root("idempotent");
        let hap = write_hap(&root, "installable-v1.hap", &hap_bytes(Some("1.0.0"), b"v1"));
        install(&root, &hap).unwrap();
        let version_root = root.join("data/bundles/com.example.app/1.0.0");
        let before = tree(&version_root);
        let before_contents = contents(&version_root);
        install(&root, &hap).unwrap();
        assert_eq!(tree(&version_root), before);
        assert_eq!(contents(&version_root), before_contents);
        let names: Vec<String> = fs::read_dir(root.join("data/bundles/com.example.app"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["1.0.0".to_string()], "residue: {names:?}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn different_versions_coexist() {
        let root = temp_root("coexist");
        let v1 = write_hap(&root, "v1.hap", &hap_bytes(Some("1.0.0"), b"v1"));
        let v2 = write_hap(&root, "v2.hap", &hap_bytes(Some("2.0.0"), b"v2"));
        install(&root, &v1).unwrap();
        install(&root, &v2).unwrap();
        assert_eq!(
            fs::read(root.join("data/bundles/com.example.app/1.0.0/ets/pages/index.js"))
                .unwrap(),
            b"v1"
        );
        assert_eq!(
            fs::read(root.join("data/bundles/com.example.app/2.0.0/ets/pages/index.js"))
                .unwrap(),
            b"v2"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_or_invalid_version_fails_before_any_write() {
        let root = temp_root("version");
        let missing = write_hap(&root, "missing.hap", &hap_bytes(None, b"x"));
        let err = install(&root, &missing).unwrap_err();
        assert_eq!(err.code(), reason::INSTALL_VERSION_MISSING);
        let invalid = write_hap(&root, "invalid.hap", &hap_bytes(Some("1.0/beta"), b"x"));
        let err = install(&root, &invalid).unwrap_err();
        assert_eq!(err.code(), reason::INSTALL_VERSION_INVALID);
        assert!(!root.join("data").exists(), "install created data/ before refusing");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_failed_install_leaves_the_previous_version_intact() {
        let root = temp_root("rollback");
        let hap = write_hap(&root, "v1.hap", &hap_bytes(Some("1.0.0"), b"v1"));
        install(&root, &hap).unwrap();
        let version_root = root.join("data/bundles/com.example.app/1.0.0");
        let bundle_dir = root.join("data/bundles/com.example.app");
        // Refuse new temporary directories without running as root; an
        // unwritable bundle directory is the one portable trigger.
        fs::set_permissions(&bundle_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let probe = bundle_dir.join(".probe");
        let writable = fs::write(&probe, b"x").is_ok();
        if !writable {
            let err = install(&root, &hap).unwrap_err();
            assert_eq!(err.code(), reason::INSTALL_IO);
            assert_eq!(
                fs::read(version_root.join("ets/pages/index.js")).unwrap(),
                b"v1"
            );
            let names: Vec<String> = fs::read_dir(&bundle_dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(names, vec!["1.0.0".to_string()], "residue: {names:?}");
        } else {
            fs::remove_file(&probe).ok();
        }
        fs::set_permissions(&bundle_dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&root).ok();
    }
}
