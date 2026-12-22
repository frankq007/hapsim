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

/// Installed-pack marker: both `host/` and `sysroot/`.  Same trust rule as
/// [`is_dev_tree`]: an unmarked ancestor is not a profile source.
pub fn is_pack_root(dir: &Path) -> bool {
    dir.join("host").is_dir() && dir.join("sysroot").is_dir()
}

/// Repository root during development, located at run time by walking up from
/// the executable until a directory carries the checkout markers (see
/// [`is_dev_tree`]).  Returns `None` for installed binaries.  Never uses the
/// compile-time manifest directory.
pub fn dev_repo_root() -> Option<PathBuf> {
    exe_ancestors(8).into_iter().find(|dir| is_dev_tree(dir))
}

/// Installed pack root (`~/.hapsim/packs/<version>/hapsim`), derived from the
/// executable layout: `<pack>/bin/hapsim` or `<pack>/lib/hapsim/tools/hapsim`.
/// `None` when the executable does not live in a marked pack tree.
pub fn installed_pack_root() -> Option<PathBuf> {
    let Ok(exe) = env::current_exe() else {
        return None;
    };
    let exe = exe.canonicalize().unwrap_or(exe);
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
    candidates.into_iter().find(|pack| is_pack_root(pack))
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

    #[test]
    fn escapes_json() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }

    #[test]
    fn exit_codes_are_stable() {
        assert_eq!(Error::usage("x").exit_code(), 2);
        assert_eq!(Error::unsupported("x").exit_code(), 2);
    }
}
