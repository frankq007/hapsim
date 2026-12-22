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

    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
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
        }
    }

    /// Process exit code documented in DESIGN §7.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Usage(_) => 2,
            Error::Io { .. } | Error::Profile(_) | Error::Config(_) => 2,
            Error::ProfilesMissing(_) | Error::ProfilesUnreadable(_) => 2,
            Error::Unsupported(_) => 2,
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

/// Repository root during development, located at run time by walking up from
/// the executable until a directory carries the checkout markers (see
/// [`is_dev_tree`]).  Returns `None` for installed binaries.  Never uses the
/// compile-time manifest directory.
pub fn dev_repo_root() -> Option<PathBuf> {
    exe_ancestors(8).into_iter().find(|dir| is_dev_tree(dir))
}

/// Installed pack base layer, derived from the executable layout:
/// `<pack>/bin/hapsim` or `<pack>/lib/hapsim/tools/hapsim`.  Both pack depths
/// are accepted (see [`pack_layer`]); the returned path is the layer holding
/// `host/` and `sysroot/`, which is `<pack>` for the flat layout and
/// `<pack>/lib/hapsim` for the DESIGN §6.2 layout.
/// `None` when the executable does not live in a marked pack tree.
pub fn installed_pack_root() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    installed_pack_root_for(&exe)
}

/// Split out so the layout rules are unit-testable without controlling the
/// test binary's own location.
fn installed_pack_root_for(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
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
    candidates.into_iter().find_map(|pack| pack_layer(&pack))
}

/// Effective uid of this process, or `None` when it cannot be determined.
/// Reads `/proc/self/status` so the crate stays dependency-free.
#[cfg(unix)]
fn effective_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    // Uid: real effective saved fs
    line.split_whitespace().nth(2)?.parse().ok()
}

#[cfg(not(unix))]
fn effective_uid() -> Option<u32> {
    None
}

/// True when `path` is world-writable (`mode & S_IWOTH`) and owned by a uid
/// other than the effective uid.  Such an ancestor can be prepared by a
/// different local user and is refused as a profile source (S1-R).  A
/// world-writable directory owned by the current user is not refused, so
/// ordinary `mktemp -d`-style ancestors and self-owned pack trees still work.
pub fn foreign_world_writable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if meta.mode() & 0o002 == 0 {
            return false;
        }
        let euid = effective_uid().or_else(|| {
            env::current_exe()
                .ok()
                .and_then(|exe| std::fs::metadata(exe).ok())
                .map(|exe_meta| exe_meta.uid())
        });
        match euid {
            Some(uid) => meta.uid() != uid,
            None => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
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

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hapsim-dscore-{tag}-{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
                installed_pack_root_for(&exe),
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
                    installed_pack_root_for(&pack.join(exe_dir).join("hapsim")),
                    None,
                    "only {marker}/ is not a pack marker"
                );
            }
        }
        // An executable outside the two known layouts is never a pack.
        let pack = root.join("elsewhere");
        mark_pack_layer(&pack);
        assert_eq!(
            installed_pack_root_for(&pack.join("tools/hapsim")),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn world_writable_owned_by_us_is_not_foreign() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("owned-777");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        // mktemp-style self-owned ancestors must not be refused.
        assert!(!foreign_world_writable(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn world_writable_foreign_ancestor_is_detected() {
        use std::os::unix::fs::MetadataExt;
        // /tmp is the canonical world-writable, root-owned ancestor; skip the
        // assertion when the environment is set up differently (e.g. root).
        let Ok(meta) = std::fs::metadata("/tmp") else {
            return;
        };
        let Some(euid) = effective_uid() else { return };
        if meta.mode() & 0o002 == 0 || meta.uid() == euid {
            return;
        }
        assert!(foreign_world_writable(Path::new("/tmp")));
    }
}
