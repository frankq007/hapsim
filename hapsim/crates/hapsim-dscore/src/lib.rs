//! Shared error, path and formatting helpers for hapsim.
//!
//! Kept dependency-free: P1 must build offline with a minimal toolchain.

use std::env;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Usage(String),
    Io { path: PathBuf, source: io::Error },
    Profile(String),
    /// No device profile data exists at any searched location: an incomplete
    /// installation, not an empty (but healthy) profile set.
    ProfilesMissing(String),
    /// A profile directory or file exists but cannot be read or parsed: a
    /// broken installation must not degrade to an empty profile list.
    ProfilesUnreadable(String),
    Config(String),
    Unsupported(String),
    /// `--data-root` is not a dedicated hapsim directory.  Fail closed before
    /// any mkdir, chmod or file write: the directory belongs to the user (or
    /// someone else) and must never be tightened or populated.
    DataRootNotDedicated { path: PathBuf, detail: String },
    /// `--fresh` could not fully clear its subtrees.  The reset is not atomic:
    /// the engine reports what is verifiably gone and what remains, and
    /// refuses to start the bootstrap.  `exit_code` is the engine's own.
    FreshPartial {
        exit_code: i32,
        message: String,
        deleted: Vec<String>,
        remaining: Vec<String>,
    },
    /// The fallback-derived engine target (`<host>/bin/hapsim_engine`) cannot
    /// be exec'd safely.  Only that one file is checked, and only when the
    /// path was derived from the host layer: an explicit `--engine` or
    /// `$HAPSIM_ENGINE` is user intent and is exempt.  The reason is one of
    /// the file-level tokens in [`reason`].
    EngineTargetRefused {
        path: PathBuf,
        reason: &'static str,
        detail: String,
    },
    /// HAP preflight refused the archive (P4-A).  `reason` is one of the
    /// `hap-*` tokens in [`reason`]; it is also the JSON `code`, matching the
    /// engine-target refusal.  Preflight never writes, so there is no partial
    /// state to describe.
    Hap {
        path: PathBuf,
        reason: &'static str,
        detail: String,
    },
    /// Bundle installation (P4-B) refused.  `reason` is one of the
    /// `install-*` tokens in [`reason`]; it is also the JSON `code`, the same
    /// contract as HAP refusals.  Installation is atomic, so a refusal leaves
    /// no half-installed bundle.
    Install {
        path: PathBuf,
        reason: &'static str,
        detail: String,
    },
}

impl Error {
    pub fn usage(msg: impl Into<String>) -> Self {
        Error::Usage(msg.into())
    }

    pub fn profile(msg: impl Into<String>) -> Self {
        Error::Profile(msg.into())
    }

    pub fn profiles_missing(msg: impl Into<String>) -> Self {
        Error::ProfilesMissing(msg.into())
    }

    pub fn profiles_unreadable(msg: impl Into<String>) -> Self {
        Error::ProfilesUnreadable(msg.into())
    }

    pub fn config(msg: impl Into<String>) -> Self {
        Error::Config(msg.into())
    }

    pub fn unsupported(msg: impl Into<String>) -> Self {
        Error::Unsupported(msg.into())
    }

    pub fn data_root_not_dedicated(path: impl Into<PathBuf>, detail: impl Into<String>) -> Self {
        Error::DataRootNotDedicated {
            path: path.into(),
            detail: detail.into(),
        }
    }

    pub fn fresh_partial(
        exit_code: i32,
        message: impl Into<String>,
        deleted: Vec<String>,
        remaining: Vec<String>,
    ) -> Self {
        Error::FreshPartial {
            exit_code,
            message: message.into(),
            deleted,
            remaining,
        }
    }

    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }

    pub fn engine_target_refused(
        path: impl Into<PathBuf>,
        reason: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Error::EngineTargetRefused {
            path: path.into(),
            reason,
            detail: detail.into(),
        }
    }

    pub fn hap(path: impl Into<PathBuf>, reason: &'static str, detail: impl Into<String>) -> Self {
        Error::Hap {
            path: path.into(),
            reason,
            detail: detail.into(),
        }
    }

    pub fn install(
        path: impl Into<PathBuf>,
        reason: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Error::Install {
            path: path.into(),
            reason,
            detail: detail.into(),
        }
    }

    /// Stable machine-readable class for the `--json` error document.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Usage(_) => "usage",
            Error::Io { .. } => "io",
            Error::Profile(_) => "profile",
            Error::ProfilesMissing(_) => "profiles-missing",
            Error::ProfilesUnreadable(_) => "profiles-unreadable",
            Error::Config(_) => "config",
            Error::Unsupported(_) => "unsupported",
            Error::DataRootNotDedicated { .. } => "data-root-not-dedicated",
            Error::FreshPartial { .. } => "fresh-partial",
            // The engine-target refusal is machine-readable by its reason
            // token, exactly like the data-root rejection.
            Error::EngineTargetRefused { reason, .. } => reason,
            // A HAP refusal is machine-readable by its `hap-*` token, the
            // same contract as the engine-target refusal.
            Error::Hap { reason, .. } => reason,
            // An install refusal is machine-readable by its `install-*` token.
            Error::Install { reason, .. } => reason,
        }
    }

    /// Process exit code documented in DESIGN §7.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Usage(_) => 2,
            Error::Io { .. } | Error::Profile(_) | Error::Config(_) => 2,
            Error::ProfilesMissing(_) | Error::ProfilesUnreadable(_) => 2,
            Error::Unsupported(_) => 2,
            Error::DataRootNotDedicated { .. } => 2,
            Error::EngineTargetRefused { .. } => 2,
            Error::Hap { .. } => 2,
            Error::Install { .. } => 2,
            // The engine's own code is forwarded unchanged (DESIGN §7.13);
            // a failed --fresh exits 2.
            Error::FreshPartial { exit_code, .. } => *exit_code,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Usage(msg) => write!(f, "{msg}"),
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Profile(msg) => write!(f, "profile: {msg}"),
            Error::ProfilesMissing(msg) => write!(f, "profiles: {msg}"),
            Error::ProfilesUnreadable(msg) => write!(f, "profiles: {msg}"),
            Error::Config(msg) => write!(f, "config: {msg}"),
            Error::Unsupported(msg) => write!(f, "{msg}"),
            Error::DataRootNotDedicated { path, detail } => write!(
                f,
                "data root {} is not a dedicated hapsim directory: {detail}",
                path.display()
            ),
            Error::FreshPartial { message, .. } => write!(f, "{message}"),
            Error::EngineTargetRefused {
                path,
                reason,
                detail,
            } => write!(
                f,
                "engine target {} cannot be executed: {detail} (reason={reason})",
                path.display()
            ),
            Error::Hap {
                path,
                reason,
                detail,
            } => write!(
                f,
                "hap {}: {detail} (reason={reason})",
                path.display()
            ),
            Error::Install {
                path,
                reason,
                detail,
            } => write!(
                f,
                "install {}: {detail} (reason={reason})",
                path.display()
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// `$HAPSIM_HOME` or `$HOME/.hapsim`.
pub fn data_root() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("HAPSIM_HOME") {
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir));
        }
    }
    match env::var_os("HOME") {
        Some(home) if !home.is_empty() => Ok(PathBuf::from(home).join(".hapsim")),
        _ => Err(Error::usage(
            "cannot determine home directory: set HAPSIM_HOME or HOME",
        )),
    }
}

/// Ancestors of the running executable's directory, nearest first, at most
/// `limit` of them and never the empty path.  Runtime-only: installed
/// binaries carry no build-machine paths.
pub fn exe_ancestors(limit: usize) -> Vec<PathBuf> {
    let Ok(exe) = env::current_exe() else {
        return Vec::new();
    };
    // Canonicalize so `<pack>/bin/hapsim -> ../lib/hapsim/tools/hapsim`
    // resolves to the real layout before walking up.
    let exe = exe.canonicalize().unwrap_or(exe);
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    dir.ancestors()
        .filter(|p| !p.as_os_str().is_empty())
        .take(limit)
        .map(Path::to_path_buf)
        .collect()
}

/// Development-checkout marker: `Cargo.toml` plus `config/profiles`.  A
/// directory without both is never trusted as a profile source, so a planted
/// `config/profiles` next to a copied binary cannot hijack the search path.
pub fn is_dev_tree(dir: &Path) -> bool {
    dir.join("Cargo.toml").is_file() && dir.join("config/profiles").is_dir()
}

/// Pack layer marker: both `host/` and `sysroot/` directly under `dir`.
/// Same trust rule as [`is_dev_tree`]: an unmarked ancestor is not a profile
/// source.
pub fn is_pack_root(dir: &Path) -> bool {
    dir.join("host").is_dir() && dir.join("sysroot").is_dir()
}

/// Pack base layer for an executable-derived pack directory.  DESIGN §6.2
/// nests `host/` and `sysroot/` under `<pack>/lib/hapsim/`, while the earlier
/// flat layout put them directly under `<pack>/`.  Accept both depths and
/// return the layer that actually carries the markers, so callers join
/// `host`, `sysroot` and `bin` onto the right base.  `None` when neither
/// depth (or only one of the two markers) exists.
///
/// When both depths carry the markers the flat layer wins; that is the older,
/// more specific pack root and keeps an attacker from adding a nested pair to
/// shadow an installed flat pack.
pub fn pack_layer(pack: &Path) -> Option<PathBuf> {
    let flat = pack.to_path_buf();
    if is_pack_root(&flat) {
        return Some(flat);
    }
    let nested = pack.join("lib/hapsim");
    if is_pack_root(&nested) {
        return Some(nested);
    }
    None
}

/// A candidate source directory that the trust rule refused.  Callers report
/// these on stderr; the library never prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSource {
    /// Which path this names depends on `reason`: for `world-writable` it is
    /// the offending member of the source itself (the pack root, `host/`,
    /// `host/bin/`, or a candidate profile directory); for
    /// `world-writable-ancestor` it is the offending directory **above** the
    /// source (for example `<home>/packs`); for `unmarked`/`uid-unknown` it
    /// is the candidate source directory.
    pub dir: PathBuf,
    /// One token from [`reason`] (`world-writable`, `world-writable-ancestor`,
    /// `uid-unknown`, `unmarked`).
    pub reason: &'static str,
}

/// Result of a pack-source search: at most one accepted root plus every
/// candidate that carried markers but was refused because of where it lives.
#[derive(Debug, Default)]
pub struct SourceSearch {
    pub root: Option<PathBuf>,
    pub skipped: Vec<SkippedSource>,
}

/// Stable reason tokens shared by the trust checks.  The strings are part of
/// the CLI contract (tests and docs match them verbatim); keep them in one
/// place so the profile, launch, development-tree and engine-target paths
/// cannot drift (O3).
pub mod reason {
    /// A directory that is itself a source or a source member is world-writable.
    /// The `dir` reported with this reason is that member (pack root, `host/`,
    /// `host/bin/`, or the candidate profile directory), never an ancestor.
    pub const WORLD_WRITABLE: &str = "world-writable";
    /// An ancestor of the source is world-writable and lacks the sticky bit.
    /// The `dir` reported with this reason is the offending ancestor
    /// (for example `<home>/packs`), not the source it refuses.
    pub const WORLD_WRITABLE_ANCESTOR: &str = "world-writable-ancestor";
    /// The effective uid could not be determined, so the rule fails closed.
    /// The `dir` reported with this reason is the candidate source directory.
    pub const UID_UNKNOWN: &str = "uid-unknown";
    /// A required development-tree or pack marker is missing.
    /// The `dir` reported with this reason is the candidate source directory.
    pub const UNMARKED: &str = "unmarked";
    /// The fallback-derived engine target is writable by group or other
    /// (`mode & 0o022 != 0`).  Unlike [`WORLD_WRITABLE`] this is a file-level
    /// check on the one executable hapsim is about to run, not a directory
    /// trust check.  Sticky does not apply to files; owner is not consulted.
    pub const WORLD_WRITABLE_FILE: &str = "world-writable-file";
    /// The fallback-derived engine target is a symbolic link or not a regular
    /// file (directory, FIFO, socket, device).  Fail closed: only a real file
    /// may be exec'd as the engine.
    pub const ENGINE_NOT_REGULAR: &str = "engine-not-regular";

    // ---- HAP preflight (P4-A) -------------------------------------------
    /// The `--hap` file does not exist, cannot be read, or is not a regular
    /// file.
    pub const HAP_MISSING: &str = "hap-missing";
    /// The file has no end-of-central-directory record: it is not a ZIP at
    /// all.  Malformed ZIP structures and corrupt DEFLATE/CRC-32 are
    /// [`HAP_ZIP_INVALID`] instead.
    pub const HAP_NOT_ZIP: &str = "hap-not-zip";
    /// Neither `module.json` nor `config.json` is present in the archive.
    pub const HAP_ENTRY_MISSING: &str = "hap-entry-missing";
    /// `hapsim run --entry-ohm` extracts the committed HAP's `ets/modules.abc`
    /// to the instance before the engine executes it; the archive carrying no
    /// such member is its own failure, not missing metadata.
    pub const ENTRY_ABC_MISSING: &str = "entry-abc-missing";
    /// A resource limit was exceeded: the HAP file, central directory, entry
    /// count, declared uncompressed total, or an inflate output (the 1 MiB
    /// metadata cap included).
    pub const HAP_ENTRY_TOO_LARGE: &str = "hap-entry-too-large";
    /// An entry name escapes the archive root (absolute path, drive letter,
    /// backslash, `.`/`..`, NUL, empty) or is a symbolic link.
    pub const HAP_ZIP_UNSAFE: &str = "hap-zip-unsafe";
    /// The ZIP uses a feature P4-A refuses: ZIP64, multi-disk, an encrypted
    /// entry, or a compression method other than stored (0)/deflate (8).
    pub const HAP_ZIP_UNSUPPORTED: &str = "hap-zip-unsupported";
    /// The ZIP/DEFLATE structure is malformed (bad signature, truncation,
    /// size mismatch, duplicate metadata entry) or the CRC-32 does not match.
    pub const HAP_ZIP_INVALID: &str = "hap-zip-invalid";
    /// The end-of-central-directory record carries a non-empty comment.  The
    /// device refuses any non-empty EOCD comment, and preflight is an
    /// installability prediction, so hapsim refuses it too.  The comment is
    /// never echoed (no injection surface); the distinction from
    /// [`HAP_ZIP_INVALID`] is comment presence, not structural damage.
    pub const HAP_ZIP_COMMENT: &str = "hap-zip-comment";
    /// `module.json`/`config.json` is not valid JSON or is not valid UTF-8.
    pub const HAP_JSON_INVALID: &str = "hap-json-invalid";
    /// A metadata value failed the `hapsim_plan::hap_meta` whitelist:
    /// empty, too long, control character, bad first character, ...
    pub const HAP_METADATA_INVALID: &str = "hap-metadata-invalid";
    /// Both `module.json` (which wins) and `config.json` exist but name
    /// different bundleNames.
    pub const HAP_METADATA_MISMATCH: &str = "hap-metadata-mismatch";
    /// The `run <bundleName>` positional argument does not match the HAP's
    /// `app.bundleName`.
    pub const HAP_BUNDLE_MISMATCH: &str = "hap-bundle-mismatch";
    /// The HAP's `module.dependencies` is non-empty: it needs an external
    /// module (a shared HSP) that hapsim does not build or install.  hapsim
    /// is single-HAP only, so this fails closed instead of reporting a
    /// preflight `ok` for a bundle that cannot be installed on its own.
    pub const HAP_MODULE_DEPENDENCY: &str = "hap-module-dependency";
    /// The archive's `module.type` is `shared`: it is a shared library (HSP),
    /// not an installable HAP.
    pub const HAP_SHARED_MODULE: &str = "hap-shared-module";
    /// A repeated `--hap` package list does not contain exactly one
    /// non-`shared` package (the entry), or the entry package is not the one
    /// the positional bundle names.  P6-2C: the list is the install order, so
    /// position is not a role; only the count of entry packages matters.
    pub const HAP_PACKAGE_ROLE: &str = "hap-package-role";

    // ---- bundle installation (P4-B) -------------------------------------
    /// The HAP's metadata has no `app.versionName`, so no install directory
    /// can be named.
    pub const INSTALL_VERSION_MISSING: &str = "install-version-missing";
    /// `app.versionName` is not usable as one path component (empty, over 64
    /// bytes, `.`/`..`, or a character outside `[0-9A-Za-z._-]`).
    pub const INSTALL_VERSION_INVALID: &str = "install-version-invalid";
    /// Copying/extracting into the install tree failed (permissions, short
    /// write, ...).
    pub const INSTALL_IO: &str = "install-io";
    /// Another process holds the instance lock, so the bundle must not be
    /// touched while it is in use.
    pub const INSTALL_LOCKED: &str = "install-locked";
    /// The atomic swap or its rollback failed; the error names the state left
    /// behind.
    pub const INSTALL_ATOMIC: &str = "install-atomic";
}

/// Why a candidate source was refused.  Every variant maps to exactly one
/// token from [`reason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceProblem {
    /// `mode & S_IWOTH` on a directory that is part of the source itself.
    /// Sticky does **not** exempt the source's own directories: a 1777 source
    /// directory is still replaceable by whoever owns it now.
    WorldWritable,
    /// A directory above the source is world-writable and has no sticky bit.
    /// Sticky ancestors (`/tmp`, `/var/tmp`, `/dev/shm`) are exempt because
    /// sticky prevents non-owners from renaming or unlinking our entries.
    WorldWritableAncestor,
    /// The effective uid could not be determined; fail closed (U3).
    UidUnknown,
    /// The source is missing a required marker (`unmarked`).
    Unmarked,
}

impl SourceProblem {
    pub fn reason(self) -> &'static str {
        match self {
            SourceProblem::WorldWritable => reason::WORLD_WRITABLE,
            SourceProblem::WorldWritableAncestor => reason::WORLD_WRITABLE_ANCESTOR,
            SourceProblem::UidUnknown => reason::UID_UNKNOWN,
            SourceProblem::Unmarked => reason::UNMARKED,
        }
    }
}

/// What a directory must contain to be a candidate at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMarker {
    /// Any existing directory is a candidate (profile directories, pack
    /// members such as `host/`).
    None,
    /// Development checkout: `Cargo.toml` plus `config/profiles`.
    DevTree,
    /// Installed pack: `host/` plus `sysroot/`, at the flat depth or under
    /// `lib/hapsim` (whatever [`pack_layer`] resolves).
    Pack,
}

/// A refused candidate: the path that triggered the verdict (the source
/// member for `WorldWritable`, the offending ancestor for
/// `WorldWritableAncestor`, the source root otherwise) and the problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRefusal {
    pub path: PathBuf,
    pub problem: SourceProblem,
}

fn marker_present(path: &Path, marker: SourceMarker) -> bool {
    match marker {
        SourceMarker::None => true,
        SourceMarker::DevTree => is_dev_tree(path),
        SourceMarker::Pack => pack_layer(path).is_some(),
    }
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

/// The one trust predicate for **implicit** sources (O3).  The profile
/// search, the launch pack fallback and the development-tree walk all call
/// this; explicit sources (`HAPSIM_PROFILES`, `--host`, `--sysroot`) never do.
///
/// `own` lists the directories that make up the source itself, outermost
/// first (e.g. `[<packs>/<version>, <packs>/<version>/hapsim,
/// <pack>/config/profiles]`).  The rules, in order:
///
/// 1. `own[0]` missing: not a source at all, silently `None`;
/// 2. required marker missing on `own[0]`: [`SourceProblem::Unmarked`];
/// 3. effective uid unreadable: [`SourceProblem::UidUnknown`] (fail closed);
/// 4. any existing `own` directory with `S_IWOTH`: `WorldWritable` (sticky is
///    **not** exempt for the source's own directories);
/// 5. every ancestor of `own[0]` up to the filesystem root: world-writable
///    **and** non-sticky is `WorldWritableAncestor` (sticky ancestors such as
///    `/tmp` are accepted).  Canonicalizing `own[0]` first means a symlinked
///    path is walked in its real location.
///
/// The check is unix-only; other platforms have no mode bits, so only the
/// marker rule applies there.
pub fn source_problem(own: &[&Path], marker: SourceMarker) -> Option<SourceRefusal> {
    #[cfg(unix)]
    {
        source_problem_with_uid(own, marker, effective_uid())
    }
    #[cfg(not(unix))]
    {
        let first = *own.first()?;
        if std::fs::metadata(first).is_err() {
            return None;
        }
        if !marker_present(first, marker) {
            return Some(SourceRefusal {
                path: first.to_path_buf(),
                problem: SourceProblem::Unmarked,
            });
        }
        None
    }
}

#[cfg(unix)]
fn source_problem_with_uid(
    own: &[&Path],
    marker: SourceMarker,
    euid: Option<u32>,
) -> Option<SourceRefusal> {
    use std::os::unix::fs::MetadataExt;
    let first = *own.first()?;
    // A path that does not exist is not a source at all; there is nothing to
    // refuse and no reason token to print.
    if std::fs::metadata(first).is_err() {
        return None;
    }
    if !marker_present(first, marker) {
        return Some(SourceRefusal {
            path: first.to_path_buf(),
            problem: SourceProblem::Unmarked,
        });
    }
    if euid.is_none() {
        return Some(SourceRefusal {
            path: first.to_path_buf(),
            problem: SourceProblem::UidUnknown,
        });
    }
    for path in own {
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        if meta.mode() & 0o002 != 0 {
            return Some(SourceRefusal {
                path: path.to_path_buf(),
                problem: SourceProblem::WorldWritable,
            });
        }
    }
    // Walk the real location of the outermost source directory.  Missing
    // ancestors are skipped; reaching the filesystem root ends the walk.
    let start = std::fs::canonicalize(first).unwrap_or_else(|_| absolute(first));
    let mut current = start.parent();
    while let Some(dir) = current {
        if dir.as_os_str().is_empty() {
            break;
        }
        if let Ok(meta) = std::fs::metadata(dir) {
            let world_writable = meta.mode() & 0o002 != 0;
            let sticky = meta.mode() & 0o1000 != 0;
            if world_writable && !sticky {
                return Some(SourceRefusal {
                    path: dir.to_path_buf(),
                    problem: SourceProblem::WorldWritableAncestor,
                });
            }
        }
        current = dir.parent();
    }
    None
}

/// Repository root during development, located at run time by walking up from
/// the executable until a directory carries the checkout markers (see
/// [`is_dev_tree`]).  Returns `None` for installed binaries.  Never uses the
/// compile-time manifest directory.
pub fn dev_repo_root() -> Option<PathBuf> {
    dev_repo_root_search(&exe_ancestors(8)).root
}

/// [`dev_repo_root`] plus the marked ancestors that were refused because they,
/// their `host/`/`sysroot/`/`host/bin/`, or a non-sticky world-writable
/// ancestor are untrusted.  Longest-prefix order preserved.
pub fn dev_repo_root_reporting() -> SourceSearch {
    dev_repo_root_search(&exe_ancestors(8))
}

fn dev_repo_root_search(ancestors: &[PathBuf]) -> SourceSearch {
    let mut search = SourceSearch::default();
    for dir in ancestors {
        match source_problem(&[dir.as_path()], SourceMarker::DevTree) {
            // An unmarked ancestor is not a candidate, so there is nothing to
            // report (the profile search reports `unmarked` for its own
            // candidate directories instead).
            Some(SourceRefusal {
                problem: SourceProblem::Unmarked,
                ..
            }) => {}
            Some(refusal) => {
                push_skipped(&mut search.skipped, &refusal.path, refusal.problem.reason());
            }
            None => {
                // W-A: the launch fallback would exec `<root>/host/bin/
                // hapsim_engine` and derive var.SYSROOT from `<root>/sysroot`,
                // exactly as for an installed pack.  A marked development tree
                // does not vouch for those directories; refuse the root when
                // any of them is world-writable.
                let mut refused = None;
                for sub in ["host", "sysroot", "host/bin"] {
                    let path = dir.join(sub);
                    if let Some(refusal) = source_problem(&[path.as_path()], SourceMarker::None) {
                        refused = Some(refusal);
                        break;
                    }
                }
                if let Some(refusal) = refused {
                    push_skipped(&mut search.skipped, &refusal.path, refusal.problem.reason());
                    continue;
                }
                search.root = Some(dir.clone());
                break;
            }
        }
    }
    search
}

/// Installed pack base layer, derived from the executable layout:
/// `<pack>/bin/hapsim` or `<pack>/lib/hapsim/tools/hapsim`.  Both pack depths
/// are accepted (see [`pack_layer`]); the returned path is the layer holding
/// `host/` and `sysroot/`, which is `<pack>` for the flat layout and
/// `<pack>/lib/hapsim` for the DESIGN §6.2 layout.
/// `None` when the executable does not live in a marked pack tree.
pub fn installed_pack_root() -> Option<PathBuf> {
    installed_pack_root_reporting().root
}

/// [`installed_pack_root`] plus the pack roots that were refused because they,
/// the resolved layer, `host/`, `sysroot/`, `host/bin/` or a non-sticky
/// world-writable ancestor are untrusted.
pub fn installed_pack_root_reporting() -> SourceSearch {
    let Some(exe) = env::current_exe().ok() else {
        return SourceSearch::default();
    };
    let exe = exe.canonicalize().unwrap_or(exe);
    installed_pack_root_for_reporting(&exe)
}

fn installed_pack_root_for_reporting(exe: &Path) -> SourceSearch {
    let Some(dir) = exe.parent() else {
        return SourceSearch::default();
    };
    let mut candidates = Vec::new();
    if dir.ends_with("lib/hapsim/tools") {
        if let Some(pack) = dir.parent().and_then(Path::parent).and_then(Path::parent) {
            candidates.push(pack.to_path_buf());
        }
    }
    if dir.file_name().and_then(|n| n.to_str()) == Some("bin") {
        if let Some(pack) = dir.parent() {
            candidates.push(pack.to_path_buf());
        }
    }
    let mut search = SourceSearch::default();
    for pack in candidates {
        // Marker checks are pure path tests; only a tree that really is a
        // pack is worth reporting as a refused source.
        let Some(layer) = pack_layer(&pack) else {
            continue;
        };
        // The pack root and the resolved layer are both part of the source:
        // their own mode bits are checked with no sticky exemption, and the
        // ancestors above the pack root are walked too (W-B/W-D).
        let mut own: Vec<&Path> = vec![pack.as_path()];
        if layer != pack {
            own.push(layer.as_path());
        }
        if let Some(refusal) = source_problem(&own, SourceMarker::Pack) {
            push_skipped(&mut search.skipped, &refusal.path, refusal.problem.reason());
            continue;
        }
        // V1: the launch fallback execs `<layer>/host/bin/hapsim_engine` and
        // derives var.SYSROOT from `<layer>/sysroot`, so those directories are
        // part of the trust boundary too.  A world-writable `host/` or
        // `sysroot/` (or `host/bin/`) lets another local user replace the
        // engine or image even when the pack root itself is 0755; refuse the
        // whole candidate rather than deriving paths out of it.
        let mut refused = None;
        for dir in [
            layer.join("host"),
            layer.join("sysroot"),
            layer.join("host/bin"),
        ] {
            if let Some(refusal) = source_problem(&[dir.as_path()], SourceMarker::None) {
                refused = Some(refusal);
                break;
            }
        }
        if let Some(refusal) = refused {
            push_skipped(&mut search.skipped, &refusal.path, refusal.problem.reason());
            continue;
        }
        search.root = Some(layer);
        return search;
    }
    search
}

/// Every candidate the launch fallback would refuse, from both the installed
/// pack layout and the development checkout walk.  Deduplicated so a single
/// directory is reported once.  `LaunchPaths::resolve` emits
/// one `HAPSIM-WARN pack-source-skipped` per entry, but only when the fallback
/// is actually consulted (V5) — an explicit `--host`/`--sysroot` names its
/// source on purpose and reports nothing.
pub fn skipped_pack_sources() -> Vec<SkippedSource> {
    let mut skipped = installed_pack_root_reporting().skipped;
    for source in dev_repo_root_reporting().skipped {
        push_skipped(&mut skipped, &source.dir, source.reason);
    }
    skipped
}

fn push_skipped(list: &mut Vec<SkippedSource>, dir: &Path, reason: &'static str) {
    if !list
        .iter()
        .any(|seen| seen.dir == dir && seen.reason == reason)
    {
        list.push(SkippedSource {
            dir: dir.to_path_buf(),
            reason,
        });
    }
}

/// Effective uid of this process, or `None` when it cannot be determined.
/// Reads `/proc/self/status` so the crate stays dependency-free.
#[cfg(unix)]
pub fn effective_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    // Uid: real effective saved fs
    line.split_whitespace().nth(2)?.parse().ok()
}

#[cfg(not(unix))]
pub fn effective_uid() -> Option<u32> {
    None
}

pub fn read_to_string(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| Error::io(path, e))
}

/// Escape a string for the small JSON documents hapsim emits.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn json_string(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_TMP: AtomicU32 = AtomicU32::new(0);

    /// Self-cleaning fixture directory (W-F): removes itself on drop, so a
    /// failed assertion or a mutation run cannot leave `hapsim-dscore-*`
    /// residue in `/tmp`.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!(
                "hapsim-dscore-{tag}-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl std::ops::Deref for TempDir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TempDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDir {
        TempDir::new(tag)
    }

    fn mark_pack_layer(layer: &Path) {
        std::fs::create_dir_all(layer.join("host")).unwrap();
        std::fs::create_dir_all(layer.join("sysroot")).unwrap();
    }

    #[test]
    fn escapes_json() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }

    #[test]
    fn exit_codes_are_stable() {
        assert_eq!(Error::usage("x").exit_code(), 2);
        assert_eq!(Error::unsupported("x").exit_code(), 2);
        let refused = Error::engine_target_refused(
            "/h/bin/hapsim_engine",
            reason::WORLD_WRITABLE_FILE,
            "mode 0777",
        );
        assert_eq!(refused.exit_code(), 2);
        assert_eq!(refused.code(), "world-writable-file");
        let install = Error::install("/data", reason::INSTALL_LOCKED, "locked");
        assert_eq!(install.exit_code(), 2);
        assert_eq!(install.code(), "install-locked");
    }

    /// N11: both executable layouts (`<pack>/bin` and
    /// `<pack>/lib/hapsim/tools`) must find both pack depths.  The result is
    /// the layer that carries `host/`+`sysroot/`, never always `<pack>`.
    #[test]
    fn installed_pack_accepts_both_depths_and_both_exe_layouts() {
        let root = temp_dir("pack");
        let cases = [
            // (exe path, marker layer relative to the pack root)
            ("bin", ""),
            ("bin", "lib/hapsim"),
            ("lib/hapsim/tools", ""),
            ("lib/hapsim/tools", "lib/hapsim"),
        ];
        for (i, (exe_dir, layer)) in cases.iter().enumerate() {
            let pack = root.join(format!("pack{i}"));
            mark_pack_layer(&pack.join(layer));
            let exe = pack.join(exe_dir).join("hapsim");
            assert_eq!(
                installed_pack_root_for_reporting(&exe).root,
                Some(pack.join(layer)),
                "exe layout {exe_dir} with marker layer {layer:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn installed_pack_needs_both_markers() {
        let root = temp_dir("half");
        for (i, marker) in ["host", "sysroot"].iter().enumerate() {
            let pack = root.join(format!("half{i}"));
            std::fs::create_dir_all(pack.join(marker)).unwrap();
            for exe_dir in ["bin", "lib/hapsim/tools"] {
                assert_eq!(
                    installed_pack_root_for_reporting(&pack.join(exe_dir).join("hapsim")).root,
                    None,
                    "only {marker}/ is not a pack marker"
                );
            }
        }
        // An executable outside the two known layouts is never a pack.
        let pack = root.join("elsewhere");
        mark_pack_layer(&pack);
        assert_eq!(
            installed_pack_root_for_reporting(&pack.join("tools/hapsim")).root,
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// U5: when both depths carry the markers the flat layer wins, so a
    /// planted `lib/hapsim/{host,sysroot}` cannot shadow an installed flat
    /// pack.
    #[test]
    fn pack_layer_prefers_flat_when_both_depths_marked() {
        let root = temp_dir("both-depths");
        let pack = root.join("pack");
        mark_pack_layer(&pack);
        mark_pack_layer(&pack.join("lib/hapsim"));
        assert_eq!(pack_layer(&pack), Some(pack.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// U2: a world-writable directory is refused even when we own it.  The
    /// old rule exempted `owner == euid`; `mktemp -d` is 0700, so nothing
    /// ordinary depends on that exemption.
    #[test]
    fn world_writable_is_refused_regardless_of_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("owned-777");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(
            source_problem(&[dir.as_ref()], SourceMarker::None),
            Some(SourceRefusal {
                path: dir.to_path_buf(),
                problem: SourceProblem::WorldWritable,
            }),
            "a self-owned 0777 directory must still be refused"
        );
        // 0755 is what `mkdir -p` produces and stays trusted.
        let plain = temp_dir("plain-755");
        assert_eq!(source_problem(&[plain.as_ref()], SourceMarker::None), None);
    }

    /// U3: when the effective uid cannot be determined the verdict is
    /// `uid-unknown` (fail closed), for every existing directory, not just
    /// world-writable ones.  The executable owner is not consulted.
    #[test]
    fn unknown_uid_is_refused_fail_closed() {
        let dir = temp_dir("uid-unknown");
        assert_eq!(
            source_problem_with_uid(&[dir.as_ref()], SourceMarker::None, None),
            Some(SourceRefusal {
                path: dir.to_path_buf(),
                problem: SourceProblem::UidUnknown,
            })
        );
        assert_eq!(
            source_problem_with_uid(&[dir.as_ref()], SourceMarker::None, Some(0)).map(|r| r.problem),
            None
        );
        // The reason tokens are part of the WARN contract.
        assert_eq!(SourceProblem::UidUnknown.reason(), "uid-unknown");
        assert_eq!(SourceProblem::WorldWritable.reason(), "world-writable");
        assert_eq!(
            SourceProblem::WorldWritableAncestor.reason(),
            "world-writable-ancestor"
        );
        assert_eq!(SourceProblem::Unmarked.reason(), "unmarked");
    }

    /// U6: the /tmp premise (`exists` and `S_IWOTH`) no longer depends on who
    /// owns it or on our uid.  When the premise does not hold, say why on
    /// stderr instead of returning silently.
    #[test]
    fn tmp_is_world_writable_and_refused() {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata("/tmp") else {
            eprintln!("skipped tmp_is_world_writable_and_refused: /tmp does not exist");
            return;
        };
        if meta.mode() & 0o002 == 0 {
            eprintln!("skipped tmp_is_world_writable_and_refused: /tmp is not world-writable");
            return;
        }
        // The sticky bit does not exempt the source's own directory (O2); it
        // only exempts ancestors.
        assert_eq!(
            source_problem(&[Path::new("/tmp")], SourceMarker::None).map(|r| r.problem),
            Some(SourceProblem::WorldWritable)
        );
    }

    /// O2: ancestors are checked up to the filesystem root.  A sticky
    /// world-writable ancestor (`/tmp`-shaped) is accepted because sticky
    /// blocks non-owners from renaming or unlinking our entries; a plain 0777
    /// ancestor refuses the whole source.
    #[test]
    fn sticky_ancestors_are_exempt_but_plain_world_writable_ones_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("anc");
        let sticky = root.join("sticky");
        std::fs::create_dir_all(&sticky).unwrap();
        std::fs::set_permissions(&sticky, std::fs::Permissions::from_mode(0o1777)).unwrap();
        let inside = sticky.join("source");
        std::fs::create_dir_all(&inside).unwrap();
        assert_eq!(
            source_problem(&[inside.as_path()], SourceMarker::None),
            None,
            "a sticky world-writable ancestor must be accepted"
        );

        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o777)).unwrap();
        let inside = plain.join("source");
        std::fs::create_dir_all(&inside).unwrap();
        assert_eq!(
            source_problem(&[inside.as_path()], SourceMarker::None)
                .map(|r| (r.path, r.problem)),
            Some((plain.clone(), SourceProblem::WorldWritableAncestor)),
            "a non-sticky world-writable ancestor must refuse the source"
        );
    }

    /// W-B/W-D: the chain above an installed pack root is part of the trust
    /// boundary.  A 0755 pack directly inside a 0777 non-sticky parent is
    /// refused; a sticky 1777 parent is accepted.
    #[test]
    fn installed_pack_checks_the_ancestor_chain_with_a_sticky_exemption() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("pack-anc");
        for (name, mode, accepted) in [("plain", 0o777, false), ("sticky", 0o1777, true)] {
            let parent = root.join(name);
            std::fs::create_dir_all(&parent).unwrap();
            std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(mode)).unwrap();
            let pack = parent.join("pack");
            mark_pack_layer(&pack);
            let exe = pack.join("bin/hapsim");
            let search = installed_pack_root_for_reporting(&exe);
            if accepted {
                assert_eq!(search.root, Some(pack), "{name}: sticky parent must be accepted");
                assert!(search.skipped.is_empty(), "{name}: {:?}", search.skipped);
            } else {
                assert_eq!(search.root, None, "{name}: non-sticky 0777 parent must refuse");
                assert!(
                    search
                        .skipped
                        .iter()
                        .any(|s| s.dir == parent && s.reason == "world-writable-ancestor"),
                    "{name}: {:?}",
                    search.skipped
                );
            }
        }
    }

    /// W-A: a marked development tree is not a runtime pack, so its `host/`,
    /// `sysroot/` and `host/bin/` are checked exactly like an installed pack.
    #[test]
    fn dev_tree_walk_refuses_world_writable_host_dir() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("dev-host");
        let dev = root.join("dev");
        std::fs::create_dir_all(dev.join("config/profiles")).unwrap();
        std::fs::create_dir_all(dev.join("sysroot")).unwrap();
        std::fs::create_dir_all(dev.join("host/bin")).unwrap();
        std::fs::write(dev.join("Cargo.toml"), "[workspace]\n").unwrap();
        std::fs::set_permissions(dev.join("host"), std::fs::Permissions::from_mode(0o777)).unwrap();
        let search = dev_repo_root_search(&[dev.clone()]);
        assert_eq!(search.root, None);
        assert_eq!(
            search.skipped,
            vec![SkippedSource {
                dir: dev.join("host"),
                reason: "world-writable"
            }]
        );
    }

    /// W-A/F2: every runtime subdirectory of a marked development tree is
    /// checked independently, not just `host/`.  Dropping `sysroot` or
    /// `host/bin` from the list leaves one of these shapes accepted and turns
    /// this test red.
    #[test]
    fn dev_tree_walk_refuses_each_world_writable_runtime_dir() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("dev-runtime");
        for (i, bad_sub) in ["host", "sysroot", "host/bin"].iter().enumerate() {
            let dev = root.join(format!("dev{i}"));
            std::fs::create_dir_all(dev.join("config/profiles")).unwrap();
            std::fs::write(dev.join("Cargo.toml"), "[workspace]\n").unwrap();
            for sub in ["host", "sysroot", "host/bin"] {
                std::fs::create_dir_all(dev.join(sub)).unwrap();
            }
            let bad = dev.join(bad_sub);
            std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o777)).unwrap();
            let search = dev_repo_root_search(&[dev.clone()]);
            assert_eq!(
                search.root, None,
                "{bad_sub}/ 0777 must refuse the development tree"
            );
            assert_eq!(
                search.skipped,
                vec![SkippedSource {
                    dir: bad.clone(),
                    reason: "world-writable"
                }],
                "{bad_sub}: {:?}",
                search.skipped
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// U1: a pack whose root is world-writable is refused even with both
    /// markers; the search reports it instead of returning the layer.
    #[test]
    fn installed_pack_rejects_world_writable_root() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("ww-pack");
        let pack = root.join("pack");
        mark_pack_layer(&pack);
        std::fs::set_permissions(&pack, std::fs::Permissions::from_mode(0o777)).unwrap();
        let exe = pack.join("bin/hapsim");
        let search = installed_pack_root_for_reporting(&exe);
        assert_eq!(search.root, None);
        assert!(
            search
                .skipped
                .iter()
                .any(|s| s.dir == pack && s.reason == "world-writable"),
            "the refused pack root must be reported: {:?}",
            search.skipped
        );
        assert_eq!(installed_pack_root_for_reporting(&exe).root, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// V2: the nested layer (`<pack>/lib/hapsim`) is checked independently of
    /// the pack root.  A 0755 pack with a 0777 nested layer is refused and the
    /// layer is reported, so the old `if layer != pack` branch is covered.
    #[test]
    fn installed_pack_rejects_world_writable_nested_layer() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("ww-nested");
        let pack = root.join("pack");
        let layer = pack.join("lib/hapsim");
        mark_pack_layer(&layer);
        std::fs::set_permissions(&pack, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&layer, std::fs::Permissions::from_mode(0o777)).unwrap();
        let exe = pack.join("lib/hapsim/tools/hapsim");
        let search = installed_pack_root_for_reporting(&exe);
        assert_eq!(search.root, None);
        assert!(
            search
                .skipped
                .iter()
                .any(|s| s.dir == layer && s.reason == "world-writable"),
            "the refused nested layer must be reported: {:?}",
            search.skipped
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// V1: a trusted pack root does not vouch for `host/`, `sysroot/` or
    /// `host/bin/`; all hold paths the fallback will exec or bind in.
    #[test]
    fn installed_pack_rejects_world_writable_host_and_sysroot() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("ww-runtime");
        for (i, sub) in ["host", "sysroot", "host/bin"].iter().enumerate() {
            let pack = root.join(format!("pack{i}"));
            mark_pack_layer(&pack);
            std::fs::set_permissions(&pack, std::fs::Permissions::from_mode(0o755)).unwrap();
            let bad = pack.join(sub);
            std::fs::create_dir_all(&bad).unwrap();
            std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o777)).unwrap();
            let exe = pack.join("bin/hapsim");
            let search = installed_pack_root_for_reporting(&exe);
            assert_eq!(search.root, None, "{sub}/ 0777 must refuse the pack");
            assert!(
                search
                    .skipped
                    .iter()
                    .any(|s| s.dir == bad && s.reason == "world-writable"),
                "the refused {sub}/ must be reported: {:?}",
                search.skipped
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// U1: the development-tree walk also refuses a marked world-writable
    /// ancestor and keeps looking; an unmarked world-writable ancestor is not
    /// reported (there is no source there to refuse).
    #[test]
    fn dev_tree_walk_refuses_world_writable_marked_ancestor() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("ww-devtree");
        let bad = root.join("bad");
        std::fs::create_dir_all(bad.join("config/profiles")).unwrap();
        std::fs::write(bad.join("Cargo.toml"), "[workspace]\n").unwrap();
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o777)).unwrap();
        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let search = dev_repo_root_search(&[bad.clone(), plain.clone()]);
        assert_eq!(search.root, None);
        assert_eq!(
            search.skipped,
            vec![SkippedSource {
                dir: bad,
                reason: "world-writable"
            }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
