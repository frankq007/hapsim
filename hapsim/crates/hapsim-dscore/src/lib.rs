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
    pub dir: PathBuf,
    /// Stable reason token (`world-writable`, `uid-unknown`).
    pub reason: &'static str,
}

/// Result of a pack-source search: at most one accepted root plus every
/// candidate that carried markers but was refused because of where it lives.
#[derive(Debug, Default)]
pub struct SourceSearch {
    pub root: Option<PathBuf>,
    pub skipped: Vec<SkippedSource>,
}

/// Why a candidate is not a trusted source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    /// `mode & S_IWOTH`; any world-writable directory, regardless of owner.
    WorldWritable,
    /// The effective uid could not be determined, so the rule cannot be
    /// evaluated; fail closed (U3).
    UidUnknown,
}

impl Untrusted {
    pub fn reason(self) -> &'static str {
        match self {
            Untrusted::WorldWritable => "world-writable",
            Untrusted::UidUnknown => "uid-unknown",
        }
    }
}

/// Repository root during development, located at run time by walking up from
/// the executable until a directory carries the checkout markers (see
/// [`is_dev_tree`]).  Returns `None` for installed binaries.  Never uses the
/// compile-time manifest directory.
pub fn dev_repo_root() -> Option<PathBuf> {
    dev_repo_root_search(&exe_ancestors(8)).root
}

/// [`dev_repo_root`] plus the marked ancestors that were refused because they
/// are world-writable (or the uid is unknown).  Longest-prefix order preserved.
pub fn dev_repo_root_reporting() -> SourceSearch {
    dev_repo_root_search(&exe_ancestors(8))
}

fn dev_repo_root_search(ancestors: &[PathBuf]) -> SourceSearch {
    let mut search = SourceSearch::default();
    for dir in ancestors {
        match untrusted_source(dir) {
            Some(untrusted) => {
                if is_dev_tree(dir) {
                    push_skipped(&mut search.skipped, dir, untrusted.reason());
                }
            }
            None if is_dev_tree(dir) => {
                search.root = Some(dir.clone());
                break;
            }
            None => {}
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

/// [`installed_pack_root`] plus the pack roots that were refused because they
/// (or the resolved layer) are world-writable.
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
        if let Some(untrusted) = untrusted_source(&pack) {
            push_skipped(&mut search.skipped, &pack, untrusted.reason());
            continue;
        }
        if layer != pack {
            if let Some(untrusted) = untrusted_source(&layer) {
                push_skipped(&mut search.skipped, &layer, untrusted.reason());
                continue;
            }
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
            if let Some(untrusted) = untrusted_source(&dir) {
                refused = Some((dir, untrusted.reason()));
                break;
            }
        }
        if let Some((dir, reason)) = refused {
            push_skipped(&mut search.skipped, &dir, reason);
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

/// Trust verdict for a candidate source directory (S1-R, U2, U3).
///
/// On unix a directory with `mode & S_IWOTH` is refused **regardless of its
/// owner** (owner 2026-12-22 decision): a self-owned 0777 tree is just as
/// replaceable by another local user as a foreign one, and `mktemp -d`
/// yields 0700 so ordinary fixtures are unaffected.  If the effective uid
/// cannot be read the verdict is [`Untrusted::UidUnknown`] (fail closed)
/// rather than trusting the path; the executable's owner is never used as a
/// stand-in, because that inverts the meaning when root installs the binary.
///
/// The check is unix-only: on other platforms the mode bits are unavailable
/// and the rule is not enforced (this code base only targets unix hosts).
pub fn untrusted_source(path: &Path) -> Option<Untrusted> {
    #[cfg(unix)]
    {
        untrusted_source_with_uid(path, effective_uid())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

#[cfg(unix)]
fn untrusted_source_with_uid(path: &Path, euid: Option<u32>) -> Option<Untrusted> {
    use std::os::unix::fs::MetadataExt;
    // A path that does not exist is not a source at all; there is nothing to
    // refuse and no reason token to print.
    let Ok(meta) = std::fs::metadata(path) else {
        return None;
    };
    if euid.is_none() {
        return Some(Untrusted::UidUnknown);
    }
    if meta.mode() & 0o002 != 0 {
        return Some(Untrusted::WorldWritable);
    }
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
            untrusted_source(&dir),
            Some(Untrusted::WorldWritable),
            "a self-owned 0777 directory must still be refused"
        );
        // 0755 is what `mkdir -p` produces and stays trusted.
        let plain = temp_dir("plain-755");
        assert_eq!(untrusted_source(&plain), None);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&plain);
    }

    /// U3: when the effective uid cannot be determined the verdict is
    /// `uid-unknown` (fail closed), for every existing directory, not just
    /// world-writable ones.  The executable owner is not consulted.
    #[test]
    fn unknown_uid_is_refused_fail_closed() {
        let dir = temp_dir("uid-unknown");
        assert_eq!(
            untrusted_source_with_uid(&dir, None),
            Some(Untrusted::UidUnknown)
        );
        assert_eq!(untrusted_source_with_uid(&dir, Some(0)), None);
        // The reason token is part of the WARN contract.
        assert_eq!(Untrusted::UidUnknown.reason(), "uid-unknown");
        assert_eq!(Untrusted::WorldWritable.reason(), "world-writable");
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(
            untrusted_source(Path::new("/tmp")),
            Some(Untrusted::WorldWritable)
        );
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
