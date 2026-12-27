//! `launcher.conf` generation.
//!
//! Format (DESIGN §5 Step 3):
//!
//! ```text
//! var.H       = /path/to/host
//! var.SYSROOT = /path/to/sysroot
//! ark_lib     = ${H}/lib64/platformsdk/libark_jsruntime.so
//! ability_lib = ${H}/lib64/platformsdk/libruntime.z.so
//!               ${H}/lib64/platformsdk/libappkit_native.z.so
//! env         = KEY=VALUE
//! param       = KEY=VALUE
//! ```
//!
//! Rules: `#` comments, `key = value`, and an indented line continues the
//! previous key (used for library lists).  A key may repeat (`env`, `param`,
//! `param_file`); the engine preserves line order.  `${H}` and `${SYSROOT}`
//! are substituted by the engine after all `var.*` lines are read.

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hapsim_dscore::{Error, Result};
use hapsim_plan::{Plan, Renderer};

pub const DEFAULT_API_VERSION: &str = "26";

/// Device library search order, copied verbatim from the image's
/// `/etc/ld-musl-namespace-x86_64.ini` (docs/RUNTIME-FROM-IMAGE.md §2.1).
/// `ndk` is deliberately absent: mixing the NDK tree into this order loads the
/// wrong ABI.  The order is load-bearing (see the doc's `libutils.z.so`
/// example), so keep it in one place and let the test compare it to the doc.
pub const DEVICE_LIB_PATH: &[&str] = &[
    "/system/lib64",
    "/vendor/lib64",
    "/vendor/lib64/chipsetsdk",
    "/vendor/lib64/chipset-sdk",
    "/system/lib64/chipset-pub-sdk",
    "/system/lib64/chipset-sdk",
    "/system/lib64/platformsdk",
    "/system/lib64/priv-platformsdk",
    "/system/lib64/priv-module",
    "/system/lib64/module",
    "/system/lib64/module/data",
    "/system/lib64/module/multimedia",
    "/system/lib64/module/security",
    "/lib64",
    "/system/lib64/llndk",
    "/system/lib64/chipset-sdk-sp",
    "/vendor/lib64/chipset-sdk-sp",
    "/system/lib64/module/ani",
];

/// The documented device order mapped onto the host pack: `var.H` is the
/// pack root (the image's `/system`), so siblings live under `${H}/..`.
pub fn library_search_path() -> String {
    DEVICE_LIB_PATH
        .iter()
        .map(|device| match device.strip_prefix("/system") {
            Some(rest) => format!("${{H}}{rest}"),
            None => format!("${{H}}/..{device}"),
        })
        .collect::<Vec<_>>()
        .join(":")
}

/// The same order with `${H}` expanded, used as the child's base
/// `LD_LIBRARY_PATH` when the caller supplied none and shim injection is
/// active.  `var.SYSROOT` does not appear in the image order (§2.1), so it is
/// not an input here.
///
/// Returns `OsString`, not `String`: a host path is arbitrary bytes on Linux
/// and `display()`/`to_string_lossy()` would replace a non-UTF-8 component
/// with U+FFFD, silently redirecting the loader.  The conf renderer keeps its
/// own UTF-8 `String` form (`library_search_path`) because the conf grammar is
/// text.
pub fn expand_library_search_path(host: &Path) -> OsString {
    let mut out = OsString::new();
    for (index, device) in DEVICE_LIB_PATH.iter().enumerate() {
        if index > 0 {
            out.push(":");
        }
        let mut part = host.as_os_str().to_os_string();
        match device.strip_prefix("/system") {
            Some(rest) => part.push(rest),
            None => {
                part.push("/..");
                part.push(device);
            }
        }
        out.push(part);
    }
    out
}

/// P5 shim injection switch (DESIGN §7.3.2 / §18.1 item 10).
///
/// `prepend` is the default; `off` makes `hapsim-launch` inject nothing and
/// remove the shim variables from the engine environment, so a run is
/// byte-identical to pre-P5.  Any other value is a configuration error rather
/// than a silently ignored typo.
pub const SHIM_MODE_ENV: &str = "HAPSIM_SHIM_MODE";
pub const SHIM_DIR_ENV: &str = "HAPSIM_SHIM_DIR";
pub const SHIM_LOG_ENV: &str = "HAPSIM_SHIM_LOG";
/// Per-instance file the shim writes only when a forwarded entry cannot reach
/// the real library.  The engine maps it to `symbols`/exit 3 (DESIGN §7.3.2
/// acceptance 3), so a broken pack is never a legitimate zero result.
pub const SHIM_STATUS_ENV: &str = "HAPSIM_SHIM_STATUS";

/// Basename of the status file inside the instance directory.  The launcher
/// removes it before every launch so a previous run's failure cannot be read
/// as this run's.
pub const SHIM_STATUS_FILE: &str = "hapsim-shim-status";

/// The per-instance status path (same file whether or not shims are injected).
pub fn status_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join(SHIM_STATUS_FILE)
}

/// Reset the status channel before a launch, while the caller still holds the
/// instance lock.
///
/// A stale file is removed unconditionally (off mode must not leave a failure
/// visible either).  When shims are injected, an empty 0600 file is then
/// created and checked writable: the engine treats "present but unreadable or
/// not regular" as a failure, so the channel must be known-good before the
/// shim can use it.  A path that cannot be reset is a configuration error
/// rather than a silently skipped check.
pub fn prepare_shim_status(instance_dir: &Path, inject: bool) -> Result<()> {
    let path = status_path(instance_dir);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_dir() {
                return Err(Error::config(format!(
                    "shim status path {} is a directory",
                    path.display()
                )));
            }
            std::fs::remove_file(&path).map_err(|e| Error::io(&path, e))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(&path, e)),
    }
    if !inject {
        return Ok(());
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| Error::io(&path, e))?;
    // The umask can only remove bits; make the documented 0600 exact.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|e| Error::io(&path, e))?;
    file.sync_all().map_err(|e| Error::io(&path, e))?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShimMode {
    Prepend,
    Off,
}

impl ShimMode {
    pub fn parse(value: Option<&str>) -> Result<Self> {
        match value {
            None | Some("") | Some("prepend") => Ok(ShimMode::Prepend),
            Some("off") => Ok(ShimMode::Off),
            Some(other) => Err(Error::config(format!(
                "{SHIM_MODE_ENV}='{other}' is not one of: prepend, off"
            ))),
        }
    }

    pub fn from_env() -> Result<Self> {
        match env::var(SHIM_MODE_ENV) {
            Ok(value) => Self::parse(Some(&value)),
            Err(env::VarError::NotPresent) => Ok(ShimMode::Prepend),
            Err(env::VarError::NotUnicode(_)) => Err(Error::config(format!(
                "{SHIM_MODE_ENV} is not valid UTF-8"
            ))),
        }
    }
}

/// One resolved injection: the pack-provided shim directory for this engine's
/// target ABI and the per-instance shim log path.
#[derive(Debug, Clone)]
pub struct ShimPlan {
    pub dir: PathBuf,
    pub log: PathBuf,
    pub status: PathBuf,
}

/// `$H/lib64/hapsim/shims/<arch>/` (DESIGN §6.2, §7.3.2).  `<arch>` is the
/// engine's target ABI, not the build host's: on a multi-arch pack the shim
/// must match the runtime that will load it.
pub fn shim_dir(host: &Path, abi: &str) -> PathBuf {
    host.join("lib64/hapsim/shims").join(abi)
}

/// Target ABI from the engine's ELF header, falling back to the build host's
/// ABI when the target is not an ELF file (tests use shell scripts) or cannot
/// be read.  The same mapping as `host_abi()` keeps OHOS's `arm64` spelling.
pub fn target_abi(engine: &Path) -> String {
    fn elf_machine(path: &Path) -> Option<u16> {
        use std::io::Read;
        let mut header = [0u8; 20];
        let mut file = std::fs::File::open(path).ok()?;
        file.read_exact(&mut header).ok()?;
        if &header[0..4] != b"\x7fELF" || header[5] != 1 {
            return None;
        }
        Some(u16::from_le_bytes([header[18], header[19]]))
    }
    match elf_machine(engine) {
        Some(62) => "x86_64".to_string(),
        Some(183) => "arm64".to_string(),
        Some(3) => "x86".to_string(),
        Some(40) => "arm".to_string(),
        Some(243) => "riscv64".to_string(),
        _ => host_abi().to_string(),
    }
}

/// Resolve the injection for this run.  A missing shim directory is not an
/// error: a P1–P4 pack has none, and injecting a nonexistent path would make
/// every earlier stage carry P5 state.  `off` never injects anything.
pub fn plan_shim(
    mode: ShimMode,
    host: &Path,
    engine: &Path,
    instance_dir: &Path,
) -> Option<ShimPlan> {
    if mode == ShimMode::Off {
        return None;
    }
    let dir = shim_dir(host, &target_abi(engine));
    if !dir.is_dir() {
        return None;
    }
    Some(ShimPlan {
        dir,
        log: instance_dir.join("hapsim-shim.log"),
        status: status_path(instance_dir),
    })
}

/// Put `shim` in front of `base` without reordering anything else.  An empty
/// base yields just the shim directory; an already-prepended base is returned
/// unchanged (idempotent, so a wrapper and the launcher cannot duplicate it).
///
/// Byte-preserving: `base` is an `OsStr` and the result is built with
/// `OsString` concatenation, so a non-UTF-8 `LD_LIBRARY_PATH` component is
/// handed to the child unchanged (only the shim directory is added in front).
pub fn prepend_library_path(shim: &Path, base: &OsStr) -> OsString {
    if base.is_empty() {
        return shim.as_os_str().to_os_string();
    }
    let shim_bytes = shim.as_os_str().as_bytes();
    let base_bytes = base.as_bytes();
    if base_bytes == shim_bytes
        || (base_bytes.starts_with(shim_bytes)
            && base_bytes.get(shim_bytes.len()) == Some(&b':'))
    {
        return base.to_os_string();
    }
    let mut out = shim.as_os_str().to_os_string();
    out.push(":");
    out.push(base);
    out
}

#[derive(Debug, Clone)]
pub struct LaunchPaths {
    /// `var.H`: host pack root (`host/bin/hapsim_engine`, `host/lib64/...`).
    pub host: PathBuf,
    /// `var.SYSROOT`: HarmonyOS image root (`system/framework/...`).
    pub sysroot: PathBuf,
    /// `const.ohos.apiversion`; the image is API 26.
    pub api_version: String,
    /// `--engine`/`$HAPSIM_ENGINE` override, for development and tests.
    pub engine: Option<PathBuf>,
}

impl LaunchPaths {
    /// `--host`/`--sysroot`/`--engine`, then `$HAPSIM_HOST`/`$HAPSIM_SYSROOT`/
    /// `$HAPSIM_ENGINE`, then the installed pack root derived from the running
    /// executable (`<pack>/bin/hapsim` or `<pack>/lib/hapsim/tools/hapsim`),
    /// then a development checkout found at run time.  No compile-time
    /// manifest path is consulted.
    ///
    /// Executable-derived packs are subject to the same trust rule as profile
    /// sources (S1-R/U1): a pack root, nested layer, `host/`, `sysroot/` or
    /// development tree that is world-writable (or whose euid cannot be
    /// determined) is discarded, never used to derive `var.H`, `var.SYSROOT`
    /// or the default engine.  If every candidate is refused this returns the
    /// documented "cannot locate the pack" error, so a planted
    /// `host/bin/hapsim_engine` is never executed.
    ///
    /// Refused candidates are reported here, and only when the fallback is
    /// actually consulted (V5): an explicit `--host`/`--sysroot` (or its
    /// environment variable) names the source on purpose, so a world-writable
    /// pack containing this binary is irrelevant and produces no
    /// `pack-source-skipped`.
    pub fn resolve(
        host: Option<PathBuf>,
        sysroot: Option<PathBuf>,
        engine: Option<PathBuf>,
    ) -> Result<LaunchPaths> {
        let pack = hapsim_dscore::installed_pack_root();
        let repo = hapsim_dscore::dev_repo_root();
        if needs_fallback(host.as_ref(), "HAPSIM_HOST")
            || needs_fallback(sysroot.as_ref(), "HAPSIM_SYSROOT")
        {
            for source in hapsim_dscore::skipped_pack_sources() {
                eprintln!(
                    "HAPSIM-WARN pack-source-skipped dir={} reason={}",
                    hapsim_dscore::json_string(&source.dir.display().to_string()),
                    hapsim_dscore::json_string(source.reason)
                );
            }
        }
        let pick = |given: Option<PathBuf>, var: &str, name: &str| -> Result<PathBuf> {
            if let Some(path) = given {
                return Ok(absolutize(path));
            }
            if let Some(value) = env::var_os(var) {
                if !value.is_empty() {
                    return Ok(absolutize(PathBuf::from(value)));
                }
            }
            match pack.as_ref().or(repo.as_ref()) {
                Some(root) => Ok(root.join(name)),
                None => Err(Error::usage(format!(
                    "cannot locate the {name} pack: pass --{} or set {var}",
                    name
                ))),
            }
        };
        let api_version = env::var("HAPSIM_API_VERSION")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_API_VERSION.to_string());
        let engine = match engine {
            Some(path) => Some(absolutize(path)),
            None => env::var_os("HAPSIM_ENGINE")
                .filter(|v| !v.is_empty())
                .map(|v| absolutize(PathBuf::from(v))),
        };
        Ok(LaunchPaths {
            host: pick(host, "HAPSIM_HOST", "host")?,
            sysroot: pick(sysroot, "HAPSIM_SYSROOT", "sysroot")?,
            api_version,
            engine,
        })
    }

    pub fn engine_binary(&self) -> PathBuf {
        self.engine
            .clone()
            .unwrap_or_else(|| self.host.join("bin/hapsim_engine"))
    }

    /// File-level check of the engine hapsim is about to exec (owner
    /// 2026-12-22, DESIGN §18.1 第 17 项).
    ///
    /// Scope is deliberately narrow: only the **fallback-derived** target
    /// `<host>/bin/hapsim_engine` is inspected, and only that one file.  An
    /// explicit `--engine` or `$HAPSIM_ENGINE` is user intent, trusted the
    /// same way as `--host`/`--sysroot`/`HAPSIM_PROFILES`, so it is exempt.
    /// Dependencies (shared libraries, the sysroot) are not walked.
    ///
    /// Fail closed:
    /// * a symbolic link or non-regular file is refused (`engine-not-regular`);
    /// * `mode & 0o022 != 0` is refused (`world-writable-file`), regardless of
    ///   owner — a group/other writable executable can be replaced by another
    ///   account;
    /// * owner is **not** checked.
    ///
    /// A missing target is *not* handled here: the caller keeps its documented
    /// "engine not found" error, so a not-yet-built development engine still
    /// produces the existing advice.
    pub fn verify_engine_target(&self) -> Result<()> {
        if self.engine.is_some() {
            return Ok(());
        }
        let path = self.engine_binary();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(Error::io(&path, err)),
        };
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            return Err(Error::engine_target_refused(
                &path,
                hapsim_dscore::reason::ENGINE_NOT_REGULAR,
                "it is a symbolic link",
            ));
        }
        if !file_type.is_file() {
            let kind = if file_type.is_dir() {
                "it is a directory"
            } else {
                "it is not a regular file"
            };
            return Err(Error::engine_target_refused(
                &path,
                hapsim_dscore::reason::ENGINE_NOT_REGULAR,
                kind,
            ));
        }
        let mode = meta.permissions().mode() & 0o7777;
        if mode & 0o022 != 0 {
            return Err(Error::engine_target_refused(
                &path,
                hapsim_dscore::reason::WORLD_WRITABLE_FILE,
                format!("mode {mode:04o} is writable by group or other (mode & 0022 != 0)"),
            ));
        }
        Ok(())
    }
}

/// True when the executable-derived fallback must supply this path: no
/// explicit value and no non-empty environment override (V5).
fn needs_fallback(given: Option<&PathBuf>, var: &str) -> bool {
    if given.is_some() {
        return false;
    }
    !env::var_os(var).is_some_and(|value| !value.is_empty())
}

fn absolutize(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    }
}

fn var_line(out: &mut String, key: &str, value: &str) {
    out.push_str(&format!("{key:<13} = {}\n", escape_value(value)));
}

fn cont_line(out: &mut String, value: &str) {
    // Align with the value column of `line()`: 13-char key + " = ".
    out.push_str(&format!("{:16}{value}\n", ""));
}

fn line(out: &mut String, key: &str, value: &str) {
    out.push_str(&format!("{key:<13} = {}\n", escape_value(value)));
}

/// The conf grammar has no escape syntax, so a raw CR/LF in a value would
/// start a new `key = value` line (e.g. a hostile bundle name injecting a
/// `param`).  Render control characters visibly instead; the engine does not
/// unescape them, it simply never sees a second line.  `=` is harmless in a
/// value: the engine splits on the first one only.
fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 && c != '\t' => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Render a launcher.conf.  Pure: no filesystem access.
pub fn render(plan: &Plan, paths: &LaunchPaths) -> String {
    let mut out = String::new();
    out.push_str("# hapsim launcher.conf\n");
    out.push_str("# generated by `hapsim run --config-only`; edit the profile, not this file.\n");
    out.push_str(&format!(
        "# bundle={} instance={} profile={}\n\n",
        escape_value(&plan.bundle),
        escape_value(&plan.instance),
        escape_value(&plan.profile.name)
    ));

    var_line(&mut out, "var.H", &paths.host.display().to_string());
    var_line(
        &mut out,
        "var.SYSROOT",
        &paths.sysroot.display().to_string(),
    );
    out.push('\n');

    line(
        &mut out,
        "ark_lib",
        "${H}/lib64/platformsdk/libark_jsruntime.so",
    );
    line(
        &mut out,
        "ui_lib",
        "${H}/lib64/platformsdk/libace_compatible.z.so",
    );
    line(
        &mut out,
        "ability_lib",
        "${H}/lib64/platformsdk/libruntime.z.so",
    );
    cont_line(&mut out, "${H}/lib64/platformsdk/libappkit_native.z.so");
    cont_line(&mut out, "${H}/lib64/platformsdk/libabilityms.z.so");
    line(
        &mut out,
        "bundle_lib",
        "${H}/lib64/platformsdk/libappexecfwk_core.z.so",
    );
    line(&mut out, "window_lib", "${H}/lib64/libwm.z.so");
    cont_line(&mut out, "${H}/lib64/librender_service_client.z.so");
    line(
        &mut out,
        "samgr_lib",
        "${H}/lib64/hapsim/libsamgr_proxy.z.so",
    );
    out.push('\n');

    line(
        &mut out,
        "instance_root",
        &plan.instance_root.display().to_string(),
    );
    line(&mut out, "instance", &plan.instance);
    line(&mut out, "bundle", &plan.bundle);
    line(&mut out, "module", &plan.module);
    if let Some(ability) = &plan.ability {
        line(&mut out, "ability", ability);
    }
    if let Some(hap) = &plan.hap {
        line(&mut out, "hap", &hap.display().to_string());
    }
    out.push('\n');

    line(&mut out, "env", "OHOS_SYSROOT=${SYSROOT}");
    line(
        &mut out,
        "env",
        &format!("LD_LIBRARY_PATH={}", library_search_path()),
    );
    line(&mut out, "env", "HAPSIM_LOG_TAGS=*:w");
    out.push('\n');

    out.push_str("# boot_abc: unset; the image etsstdlib.abc is ArkTS 1.2 and the 1.1\n");
    out.push_str("# runtime rejects it (docs/RUNTIME-FROM-IMAGE.md §4.5).\n");
    /* P8-C entry productization, off by default.  When on, classpath_abc is
     * the HAP's own extracted ets/modules.abc (extracted under the instance
     * by hapsim-run before the conf is generated) and the engine executes
     * entry_ohm directly after the entry_preload_abc script.  The whole
     * bootstrap/page key block is then absent, so the default conf is
     * byte-for-byte unchanged. */
    let entry = plan.entry.as_ref();
    if let Some(entry) = entry {
        line(
            &mut out,
            "classpath_abc",
            &entry.abc.display().to_string(),
        );
        line(&mut out, "entry_ohm", &entry.ohm);
        line(
            &mut out,
            "entry_preload_abc",
            &entry.preload_abc.display().to_string(),
        );
        /* P8-E kit mocks / chain.  Emitted only when requested, so the P8-C
         * entry conf stays byte-for-byte unchanged.  The bundle/module are
         * the ones the runtime uses to build the mock ohm URLs. */
        if let Some(mocks_abc) = &entry.mocks_abc {
            line(
                &mut out,
                "entry_mocks_abc",
                &mocks_abc.display().to_string(),
            );
            line(&mut out, "entry_bundle", &plan.bundle);
            line(&mut out, "entry_module", &plan.module);
        }
        if entry.chain {
            line(&mut out, "entry_chain", "1");
        }
    } else {
        line(
            &mut out,
            "classpath_abc",
            "${SYSROOT}/system/framework/hapsim-bootstrap.abc",
        );
        /* Experimental P5-D switch, off by default so the generated conf is
         * byte-for-byte unchanged unless --with-etsstdlib was passed. */
        if plan.with_etsstdlib {
            line(
                &mut out,
                "etsstdlib_abc",
                "${SYSROOT}/system/etc/etsstdlib.abc",
            );
        }
        /* Experimental P5-D0 page-execution switch, off by default.  When on,
         * the engine executes the minimal page abc after the bootstrap on the
         * same 1.1 runtime (arkts/page/build.sh installs it next to the
         * bootstrap abc). */
        if plan.with_arkui {
            /* One abc per VM: arkts/page/build.sh merges bootstrap.js +
             * hello.js into this record, and the engine executes it as the
             * effective classpath.  classpath_abc above stays the standalone
             * bootstrap for the default path. */
            line(
                &mut out,
                "arkui_page_abc",
                "${SYSROOT}/system/framework/hapsim-arkui.abc",
            );
            /* Build-time LOCAL_EXPORT manifest written next to the abc by
             * arkts/page/build.sh; the engine refuses to execute the page
             * entry without it (fail-closed page-invalid). */
            line(
                &mut out,
                "arkui_page_exports",
                "${SYSROOT}/system/framework/hapsim-arkui.abc.exports",
            );
            line(&mut out, "arkui_page_module", "com.hapsim.Bootstrap");
            line(&mut out, "arkui_page_entry", "arkuiRender");
        }
    }
    /* P5-D1 software frame sink, off by default.  Only --frame-out (which the
     * plan already tied to --with-arkui) writes these five keys, so the
     * default conf stays byte-for-byte unchanged. */
    if let Some(frame_out) = &plan.frame_out {
        line(&mut out, "frame_out", &frame_out.to_string_lossy());
        line(
            &mut out,
            "frame_size",
            &format!("{}x{}", plan.frame_size.0, plan.frame_size.1),
        );
        line(&mut out, "frame_format", plan.frame_format.as_str());
        line(&mut out, "frame_force", if plan.frame_force { "1" } else { "0" });
    }
    /* P5-D2 window facade, off by default.  The plan already ties --with-wm to
     * --frame-out; only the on state writes the key, so the default conf and
     * the D1 conf are byte-for-byte unchanged. */
    if plan.with_wm {
        line(&mut out, "wm_on", "1");
    }
    line(&mut out, "main_module", "com.hapsim.Bootstrap");
    line(&mut out, "main_function", "main");
    out.push('\n');

    line(
        &mut out,
        "native_modules",
        "com.hapsim.HostWindow,com.hapsim.HostIme,com.hapsim.HostAudio,",
    );
    cont_line(
        &mut out,
        "com.hapsim.HostNetwork,com.hapsim.LogBuffer,com.hapsim.ControlServer",
    );
    out.push('\n');

    line(
        &mut out,
        "param_file",
        "${SYSROOT}/system/etc/param/system.para",
    );
    line(&mut out, "param_file", "${SYSROOT}/etc/hapsim.para");

    let effective = effective_renderer(plan.renderer);
    if effective != plan.renderer {
        out.push_str(&format!(
            "# renderer: '{}' resolved to '{}' (P1 CPU Skia presenter)\n",
            plan.renderer.as_str(),
            effective.as_str()
        ));
    }

    let profile = &plan.profile;
    let mut params: Vec<(String, String)> = vec![
        (
            "const.product.devicetype".into(),
            profile.device_type.clone(),
        ),
        ("const.product.model".into(), profile.model.clone()),
        ("const.ohos.apiversion".into(), paths.api_version.clone()),
        ("const.product.cpu.abilist".into(), host_abi().to_string()),
        ("const.hapsim".into(), "1".into()),
        ("const.hapsim.instance".into(), plan.instance.clone()),
        (
            "const.hapsim.display.size".into(),
            format!("{}x{}", profile.width, profile.height),
        ),
        (
            "const.hapsim.display.density".into(),
            profile.density_dpi.to_string(),
        ),
        ("const.hapsim.locale".into(), profile.locale.clone()),
        ("const.hapsim.colorMode".into(), profile.color_mode.clone()),
        (
            "const.hapsim.fontScale".into(),
            format_scale(profile.font_scale),
        ),
        (
            "const.hapsim.refreshRate".into(),
            profile.refresh_rate.to_string(),
        ),
        (
            "const.hapsim.sensors".into(),
            profile.enabled_sensors().join(","),
        ),
        ("const.hapsim.camera".into(), profile.camera.clone()),
        (
            "const.hapsim.systemBars".into(),
            bool_param(plan.system_bars),
        ),
        (
            "const.hapsim.statusBar.height".into(),
            profile.status_bar_height.to_string(),
        ),
        (
            "const.hapsim.navigationBar.height".into(),
            profile.navigation_bar_height.to_string(),
        ),
        ("const.hapsim.round".into(), bool_param(profile.round)),
        (
            "const.hapsim.foldStatus".into(),
            profile.fold_status.clone(),
        ),
        ("const.hapsim.headless".into(), bool_param(plan.headless)),
        (
            "const.hapsim.renderer".into(),
            effective.as_str().to_string(),
        ),
        ("const.hapsim.audio".into(), plan.audio.as_str().to_string()),
    ];
    if let Some(fix) = profile.location_fix() {
        params.push(("const.hapsim.location.fix".into(), fix));
    }
    for (key, value) in params {
        line(&mut out, "param", &format!("{key}={value}"));
    }
    out.push('\n');

    if !plan.want.is_empty() {
        out.push_str("# want parameters are passed as engine argv, listed here for reference\n");
        for want in &plan.want {
            out.push_str(&format!(
                "#   --{} {} {}\n",
                want.value.type_tag(),
                escape_value(&want.key),
                escape_value(&want.value.render())
            ));
        }
        out.push('\n');
    }

    if let Some(timeout) = plan.timeout_ms {
        line(&mut out, "timeout_ms", &timeout.to_string());
    }
    line(&mut out, "jdwp", "off");
    line(&mut out, "trace_sa", &plan.trace_sa);
    if let Some(trace_file) = &plan.trace_sa_file {
        line(&mut out, "trace_sa_file", &trace_file.display().to_string());
    }
    out
}

/// P1 has no GPU presenter yet; `auto` resolves to the CPU Skia path.
fn effective_renderer(renderer: Renderer) -> Renderer {
    match renderer {
        Renderer::Auto | Renderer::Gpu => Renderer::Software,
        Renderer::Software => Renderer::Software,
    }
}

fn bool_param(on: bool) -> String {
    if on { "1" } else { "0" }.to_string()
}

fn format_scale(scale: f64) -> String {
    if scale.fract() == 0.0 {
        format!("{scale:.1}")
    } else {
        format!("{scale}")
    }
}

fn host_abi() -> &'static str {
    match env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// Write `text` to `path` via a sibling temp file and rename, so a reader
/// never sees a half-written config.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::config(format!("{} has no parent directory", path.display())))?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    // The instance sandbox is private to the user, even when the CLI creates
    // it before the engine does.
    let mut dir_perms = std::fs::metadata(dir)
        .map_err(|e| Error::io(dir, e))?
        .permissions();
    dir_perms.set_mode(0o700);
    std::fs::set_permissions(dir, dir_perms).map_err(|e| Error::io(dir, e))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::config(format!("invalid path {}", path.display())))?;
    let tmp = dir.join(format!(".{name}.tmp.{}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::io(path, e));
    }
    Ok(())
}

/// Render and write in one step.
pub fn generate(plan: &Plan, paths: &LaunchPaths) -> Result<String> {
    let text = render(plan, paths);
    write_atomic(&plan.launcher_conf, &text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hapsim_plan::{AudioBackend, EntryInput, Options, Renderer};
    use std::os::unix::fs::PermissionsExt;

    fn options(root: &Path) -> Options {
        Options {
            bundle: "com.example.app".into(),
            module: "entry".into(),
            ability: Some("EntryAbility".into()),
            profile: hapsim_profile::Profile::load("phone").unwrap(),
            instance: Some("p1-test".into()),
            hap: None,
            headless: true,
            fresh: false,
            system_bars: false,
            renderer: Renderer::Auto,
            audio: AudioBackend::Null,
            timeout_ms: None,
            data_root: root.to_path_buf(),
            want: Vec::new(),
            install: None,
            trace_sa: None,
            trace_sa_file: None,
            with_etsstdlib: false,
            with_arkui: false,
            frame_out: None,
            frame_size: None,
            frame_format: None,
            frame_force: false,
            with_wm: false,
            entry: None,
        }
    }

    fn plan(root: &Path) -> Plan {
        options(root).plan().unwrap()
    }

    #[test]
    fn renders_required_keys() {
        let root = std::env::temp_dir().join(format!("hapsim-launch-{}", std::process::id()));
        let mut plan_on = plan(&root);
        plan_on.with_etsstdlib = true;
        let plan = plan(&root);
        let paths = LaunchPaths {
            host: PathBuf::from("/opt/hapsim/host"),
            sysroot: PathBuf::from("/opt/hapsim/sysroot"),
            api_version: "26".into(),
            engine: None,
        };
        let text = render(&plan, &paths);
        for key in [
            "var.H",
            "var.SYSROOT",
            "ark_lib",
            "ui_lib",
            "ability_lib",
            "instance",
            "classpath_abc",
            "param_file",
        ] {
            assert!(text.contains(key), "missing {key} in:\n{text}");
        }
        assert!(text.contains("const.hapsim.display.size=1080x2400"));
        assert!(text.contains("const.hapsim.renderer=software"));
        assert!(text.contains("const.ohos.apiversion=26"));
        assert_eq!(
            text.lines()
                .filter(|line| line.trim_start().starts_with("param_file"))
                .count(),
            2
        );
        // Experimental P5-D switch: absent by default, one line when asked.
        assert!(!text.contains("etsstdlib_abc"));
        let text_on = render(&plan_on, &paths);
        assert!(text_on
            .contains("etsstdlib_abc = ${SYSROOT}/system/etc/etsstdlib.abc"));
    }

    /// P8 mainline follow-up: pin the *rendered* entry-chain conf shape that
    /// the engine parses, not just the plan field.  The plan crate cannot
    /// depend on this crate, so the semantic pin lives here: the exact
    /// `line()` formatting (key padded to 13 columns, ` = value`) and the
    /// mocks key must appear; the default conf must have no `entry_chain`.
    #[test]
    fn entry_chain_renders_the_engine_conf_keys() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-launch-entry-chain-{}",
            std::process::id()
        ));
        let paths = LaunchPaths {
            host: PathBuf::from("/opt/hapsim/host"),
            sysroot: PathBuf::from("/opt/hapsim/sysroot"),
            api_version: "26".into(),
            engine: None,
        };

        // Default (no entry): the key must be absent, not empty.
        let text_off = render(&plan(&root), &paths);
        assert!(
            !text_off.contains("entry_chain"),
            "default conf leaked entry_chain:\n{text_off}"
        );

        let mut o = options(&root);
        o.hap = Some(root.join("entry.hap"));
        o.entry = Some(EntryInput {
            ohm: "@bundle:&entry/src/main/ets/pages/Index&".into(),
            preload_abc: root.join("preload.abc"),
            mocks_abc: Some(root.join("mocks.abc")),
            chain: true,
        });
        let plan = o.plan().unwrap();
        let mocks = plan
            .entry
            .as_ref()
            .unwrap()
            .mocks_abc
            .as_ref()
            .unwrap()
            .display()
            .to_string();
        let text = render(&plan, &paths);

        // Build the expected lines with the same formatter the renderer uses.
        let mut want_chain = String::new();
        line(&mut want_chain, "entry_chain", "1");
        // Pin the shape literally too: 11-char key padded to 13, then " = ".
        assert_eq!(want_chain, "entry_chain   = 1\n");
        assert!(
            text.contains(&want_chain),
            "missing rendered {want_chain:?} in:\n{text}"
        );
        assert_eq!(
            text.matches("entry_chain").count(),
            1,
            "entry_chain must appear exactly once:\n{text}"
        );

        let mut want_mocks = String::new();
        line(&mut want_mocks, "entry_mocks_abc", &mocks);
        assert!(
            text.contains(&want_mocks),
            "missing rendered {want_mocks:?} in:\n{text}"
        );
    }

    #[test]
    fn arkui_switch_is_off_by_default_and_writes_page_keys_when_asked() {
        let root = std::env::temp_dir().join(format!("hapsim-launch-arkui-{}", std::process::id()));
        let paths = LaunchPaths {
            host: PathBuf::from("/opt/hapsim/host"),
            sysroot: PathBuf::from("/opt/hapsim/sysroot"),
            api_version: "26".into(),
            engine: None,
        };

        // Default: none of the page keys may appear, so the generated conf is
        // byte-for-byte the pre-P5-D0 output.
        let plan_off = plan(&root);
        let text_off = render(&plan_off, &paths);
        for key in [
            "arkui_page_abc",
            "arkui_page_exports",
            "arkui_page_module",
            "arkui_page_entry",
        ] {
            assert!(!text_off.contains(key), "default conf leaked {key}");
        }

        // On: all four keys appear with the values the engine expects.
        let mut plan_on = plan(&root);
        plan_on.with_arkui = true;
        let text_on = render(&plan_on, &paths);
        assert!(text_on
            .contains("arkui_page_abc = ${SYSROOT}/system/framework/hapsim-arkui.abc"));
        assert!(text_on.contains(
            "arkui_page_exports = ${SYSROOT}/system/framework/hapsim-arkui.abc.exports"
        ));
        assert!(text_on.contains("arkui_page_module = com.hapsim.Bootstrap"));
        assert!(text_on.contains("arkui_page_entry = arkuiRender"));
    }

    #[test]
    fn frame_keys_are_written_only_with_frame_out() {
        let root = std::env::temp_dir().join(format!("hapsim-launch-frame-{}", std::process::id()));
        let paths = LaunchPaths {
            host: PathBuf::from("/opt/hapsim/host"),
            sysroot: PathBuf::from("/opt/hapsim/sysroot"),
            api_version: "26".into(),
            engine: None,
        };

        // Off: no frame key, so the D0 conf is byte-for-byte unchanged.
        let text_off = render(&plan(&root), &paths);
        for key in ["frame_out", "frame_size", "frame_format", "frame_force"] {
            assert!(!text_off.contains(key), "default conf leaked {key}");
        }

        // On: the five engine inputs appear with the values the launcher reads.
        let mut plan_on = plan(&root);
        plan_on.with_arkui = true;
        plan_on.frame_out = Some(PathBuf::from("/data/run/p1-test/frame.png"));
        plan_on.frame_size = (64, 48);
        plan_on.frame_format = hapsim_plan::FrameFormat::Png;
        plan_on.frame_force = true;
        let text_on = render(&plan_on, &paths);
        assert!(text_on.contains("frame_out     = /data/run/p1-test/frame.png"));
        assert!(text_on.contains("frame_size    = 64x48"));
        assert!(text_on.contains("frame_format  = png"));
        assert!(text_on.contains("frame_force   = 1"));
    }

    /// P5-D2: wm_on is written only when the window facade is on.  The default
    /// and D1 conf therefore stay byte-for-byte identical.
    #[test]
    fn wm_key_is_written_only_with_wm_on() {
        let root = std::env::temp_dir().join(format!("hapsim-launch-wm-{}", std::process::id()));
        let paths = LaunchPaths {
            host: PathBuf::from("/opt/hapsim/host"),
            sysroot: PathBuf::from("/opt/hapsim/sysroot"),
            api_version: "26".into(),
            engine: None,
        };

        let mut plan_d1 = plan(&root);
        plan_d1.with_arkui = true;
        plan_d1.frame_out = Some(PathBuf::from("/data/run/p1-test/frame.rgba"));
        let text_d1 = render(&plan_d1, &paths);
        assert!(!text_d1.contains("wm_on"), "D1 conf leaked wm_on");

        let mut plan_wm = plan_d1.clone();
        plan_wm.with_wm = true;
        let text_wm = render(&plan_wm, &paths);
        assert!(text_wm.contains("wm_on         = 1"));
        // The only difference is the one key.
        let expected = text_d1.replace(
            "main_module   = com.hapsim.Bootstrap",
            "wm_on         = 1\nmain_module   = com.hapsim.Bootstrap",
        );
        assert_eq!(text_wm, expected);
    }

    #[test]
    fn writes_atomically() {
        let root = std::env::temp_dir().join(format!("hapsim-launch2-{}", std::process::id()));
        let plan = plan(&root);
        let paths = LaunchPaths {
            host: PathBuf::from("/h"),
            sysroot: PathBuf::from("/s"),
            api_version: "26".into(),
            engine: None,
        };
        let text = generate(&plan, &paths).unwrap();
        let read = std::fs::read_to_string(&plan.launcher_conf).unwrap();
        assert_eq!(read, text);
        use std::os::unix::fs::PermissionsExt;
        let conf_mode = std::fs::metadata(&plan.launcher_conf)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let dir_mode = std::fs::metadata(plan.launcher_conf.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(conf_mode, 0o600, "launcher.conf must be user-only");
        assert_eq!(dir_mode, 0o700, "instance dir must be user-only");
        let leftovers: Vec<_> = std::fs::read_dir(plan.launcher_conf.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn library_order_matches_the_documented_image_order() {
        // Parse the doc section so the constant and the authority cannot drift.
        let doc = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/RUNTIME-FROM-IMAGE.md"),
        )
        .expect("read docs/RUNTIME-FROM-IMAGE.md");
        let mut in_section = false;
        let mut in_block = false;
        let mut documented: Vec<&str> = Vec::new();
        for line in doc.lines() {
            if line.starts_with("### 2.1") {
                in_section = true;
                continue;
            }
            if !in_section {
                continue;
            }
            if line.trim_start().starts_with("```") {
                if in_block {
                    break;
                }
                in_block = true;
                continue;
            }
            if in_block {
                let path = line.split_whitespace().next().unwrap_or("");
                // `/lib64 ...` in the doc is the entry `/lib64`; `ndk` is
                // deliberately not part of the runtime order.
                if path.starts_with('/') && !path.ends_with("/ndk") {
                    documented.push(path);
                }
            }
        }
        assert_eq!(
            documented, DEVICE_LIB_PATH,
            "the conf library order drifted from docs/RUNTIME-FROM-IMAGE.md §2.1"
        );
    }

    #[test]
    fn renders_the_full_library_order() {
        let root = std::env::temp_dir().join(format!("hapsim-launch3-{}", std::process::id()));
        let plan = plan(&root);
        let paths = LaunchPaths {
            host: PathBuf::from("/pack/system"),
            sysroot: PathBuf::from("/img"),
            api_version: "26".into(),
            engine: None,
        };
        let text = render(&plan, &paths);
        let expected = format!("env           = LD_LIBRARY_PATH={}", library_search_path());
        assert!(text.contains(&expected), "missing full order in:\n{text}");
        assert!(text.contains("${H}/../vendor/lib64/chipsetsdk"));
        assert!(text.contains("${H}/lib64/module/ani"));
        assert!(!text.contains("/ndk"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn escapes_values_that_could_inject_conf_lines() {
        let root = std::env::temp_dir().join(format!("hapsim-launch4-{}", std::process::id()));
        let mut plan = plan(&root);
        plan.bundle = "com.example.app\nparam const.hapsim.injected=1".into();
        plan.module = "entry\rparam const.hapsim.injected2=1".into();
        plan.ability = Some("Entry=Ability".into());
        plan.profile.locale = "en-US\nparam const.hapsim.injected3=1".into();
        let paths = LaunchPaths {
            host: PathBuf::from("/h"),
            sysroot: PathBuf::from("/s"),
            api_version: "26".into(),
            engine: None,
        };
        let text = render(&plan, &paths);
        for injected in [
            "param const.hapsim.injected=1",
            "param const.hapsim.injected2=1",
            "param const.hapsim.injected3=1",
        ] {
            assert!(
                !text
                    .lines()
                    .any(|line| line.trim_start().starts_with(injected)),
                "value injected a conf line ({injected}):\n{text}"
            );
        }
        assert!(text.contains("com.example.app\\nparam const.hapsim.injected=1"));
        assert!(text.contains("ability       = Entry=Ability"));
        std::fs::remove_dir_all(&root).ok();
    }

    /// A complete fallback layout: `<root>/host/bin/hapsim_engine` with the
    /// requested mode.  Returns the paths and the engine path.
    fn fallback_engine(root: &Path, mode: u32) -> (LaunchPaths, PathBuf) {
        let host = root.join("host");
        let engine = host.join("bin/hapsim_engine");
        std::fs::create_dir_all(engine.parent().unwrap()).unwrap();
        std::fs::write(&engine, "#!/bin/sh\nexit 0\n").unwrap();
        set_mode(&engine, mode);
        (
            LaunchPaths {
                host,
                sysroot: root.join("sysroot"),
                api_version: "26".into(),
                engine: None,
            },
            engine,
        )
    }

    fn set_mode(path: &Path, mode: u32) {
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_mode(mode);
        std::fs::set_permissions(path, perms).unwrap();
    }

    /// Owner is not consulted: 0777 and 0775 are both refused, 0755 passes.
    #[test]
    fn engine_target_rejects_group_or_other_write_bits() {
        let root =
            std::env::temp_dir().join(format!("hapsim-launch-engine-mode-{}", std::process::id()));
        for (mode, accepted) in [
            (0o755, true),
            (0o775, false),
            (0o757, false),
            (0o777, false),
            (0o702, false),
        ] {
            let _ = std::fs::remove_dir_all(&root);
            let (paths, engine) = fallback_engine(&root, mode);
            let verdict = paths.verify_engine_target();
            assert_eq!(
                verdict.is_ok(),
                accepted,
                "mode {mode:04o} on {}: expected accepted={accepted}, got {verdict:?}",
                engine.display()
            );
            if !accepted {
                let err = verdict.unwrap_err();
                assert_eq!(err.code(), hapsim_dscore::reason::WORLD_WRITABLE_FILE);
                assert_eq!(err.exit_code(), 2);
                assert!(
                    err.to_string().contains(&format!("{mode:04o}")),
                    "refusal must carry the mode as evidence: {err}"
                );
            }
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// A symlink is refused even when it resolves to a regular file, and a
    /// non-regular target (directory) is refused; both fail closed.
    #[test]
    fn engine_target_rejects_symlink_and_non_regular_files() {
        let root =
            std::env::temp_dir().join(format!("hapsim-launch-engine-type-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let (paths, engine) = fallback_engine(&root, 0o755);
        let real = engine.with_file_name("real-engine");
        std::fs::rename(&engine, &real).unwrap();
        std::os::unix::fs::symlink(&real, &engine).unwrap();
        let err = paths.verify_engine_target().unwrap_err();
        assert_eq!(err.code(), hapsim_dscore::reason::ENGINE_NOT_REGULAR);
        assert!(err.to_string().contains("symbolic link"), "{err}");

        std::fs::remove_file(&engine).unwrap();
        std::fs::create_dir(&engine).unwrap();
        let err = paths.verify_engine_target().unwrap_err();
        assert_eq!(err.code(), hapsim_dscore::reason::ENGINE_NOT_REGULAR);
        assert!(err.to_string().contains("directory"), "{err}");

        std::fs::remove_dir_all(&root).ok();
    }

    /// Explicit --engine/$HAPSIM_ENGINE is user intent: the file check is
    /// skipped, matching the documented exemption for --host/--sysroot.
    #[test]
    fn explicit_engine_is_exempt_from_the_file_check() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-launch-engine-explicit-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let (mut paths, engine) = fallback_engine(&root, 0o777);
        paths.engine = Some(engine);
        paths.verify_engine_target().unwrap();
        std::fs::remove_dir_all(&root).ok();
    }

    /// A missing fallback target is left to the caller's "engine not found"
    /// error, so a not-yet-built development engine keeps that message.
    #[test]
    fn missing_engine_target_is_not_a_file_refusal() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-launch-engine-missing-{}",
            std::process::id()
        ));
        let paths = LaunchPaths {
            host: root.join("host"),
            sysroot: root.join("sysroot"),
            api_version: "26".into(),
            engine: None,
        };
        paths.verify_engine_target().unwrap();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn shim_mode_parsing_is_closed() {
        assert_eq!(ShimMode::parse(None).unwrap(), ShimMode::Prepend);
        assert_eq!(ShimMode::parse(Some("")).unwrap(), ShimMode::Prepend);
        assert_eq!(ShimMode::parse(Some("prepend")).unwrap(), ShimMode::Prepend);
        assert_eq!(ShimMode::parse(Some("off")).unwrap(), ShimMode::Off);
        let err = ShimMode::parse(Some("OFF")).unwrap_err();
        assert!(err.to_string().contains("not one of: prepend, off"), "{err}");
    }

    /// The shim directory follows the engine's target ABI, not the host's.
    #[test]
    fn target_abi_comes_from_the_engine_elf_header() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-launch-shim-abi-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut header = vec![0u8; 20];
        header[0..4].copy_from_slice(b"\x7fELF");
        header[4] = 2; // 64-bit
        header[5] = 1; // little endian
        header[18..20].copy_from_slice(&62u16.to_le_bytes());
        let engine = root.join("engine");
        std::fs::write(&engine, &header).unwrap();
        assert_eq!(target_abi(&engine), "x86_64");
        header[18..20].copy_from_slice(&183u16.to_le_bytes());
        std::fs::write(&engine, &header).unwrap();
        assert_eq!(target_abi(&engine), "arm64");
        // A script is not an ELF: fall back to the build host's ABI instead of
        // inventing one.
        std::fs::write(&engine, "#!/bin/sh\n").unwrap();
        assert_eq!(target_abi(&engine), host_abi());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn status_prepare_removes_stale_and_creates_a_0600_file() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-launch-shim-status-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let instance = root.join("run/p5");
        std::fs::create_dir_all(&instance).unwrap();
        let path = status_path(&instance);
        assert_eq!(path, instance.join("hapsim-shim-status"));

        // A stale failure from a previous run must not survive the next launch.
        std::fs::write(&path, "HAPSIM-SHIM-REAL-FAIL stale\n").unwrap();
        prepare_shim_status(&instance, true).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        assert!(meta.is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&path).unwrap().len(), 0);

        // Off mode also clears the residue and creates nothing.
        std::fs::write(&path, "HAPSIM-SHIM-REAL-FAIL stale\n").unwrap();
        prepare_shim_status(&instance, false).unwrap();
        assert!(!path.exists());

        // A directory where the file belongs is refused, not ignored.
        std::fs::remove_file(&path).ok();
        std::fs::create_dir(&path).unwrap();
        let err = prepare_shim_status(&instance, true).unwrap_err();
        assert!(err.to_string().contains("is a directory"), "{err}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn shim_plan_honours_off_and_a_missing_directory() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-launch-shim-plan-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let host = root.join("host");
        let engine = root.join("engine");
        let instance = root.join("run/p5");
        std::fs::write(&engine, "#!/bin/sh\n").unwrap();
        let abi = host_abi();
        let dir = shim_dir(&host, abi);
        assert_eq!(dir, host.join("lib64/hapsim/shims").join(abi));
        // Missing directory: a P1-P4 pack stays exactly as it was.
        assert!(plan_shim(ShimMode::Prepend, &host, &engine, &instance).is_none());
        std::fs::create_dir_all(&dir).unwrap();
        let plan = plan_shim(ShimMode::Prepend, &host, &engine, &instance).unwrap();
        assert_eq!(plan.dir, dir);
        assert_eq!(plan.log, instance.join("hapsim-shim.log"));
        assert_eq!(plan.status, instance.join("hapsim-shim-status"));
        assert!(plan_shim(ShimMode::Off, &host, &engine, &instance).is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn expanded_order_is_the_rendered_order_with_h_expanded() {
        let host = Path::new("/pack/system");
        let expanded = expand_library_search_path(host);
        let rendered = library_search_path().replace("${H}", "/pack/system");
        assert_eq!(expanded, OsString::from(rendered));
        let text = expanded.to_string_lossy();
        assert!(text.starts_with("/pack/system/lib64:"));
        assert!(text.ends_with("/pack/system/lib64/module/ani"));
        assert!(!text.contains("${"));
        assert!(!text.contains("/ndk"));
    }

    #[test]
    fn prepending_keeps_the_rest_of_the_order_and_is_idempotent() {
        let shim = Path::new("/pack/host/lib64/hapsim/shims/x86_64");
        assert_eq!(
            prepend_library_path(shim, OsStr::new("/a:/b")),
            OsString::from("/pack/host/lib64/hapsim/shims/x86_64:/a:/b")
        );
        assert_eq!(
            prepend_library_path(shim, OsStr::new("")),
            OsString::from("/pack/host/lib64/hapsim/shims/x86_64")
        );
        let once = prepend_library_path(shim, OsStr::new("/a:/b"));
        assert_eq!(prepend_library_path(shim, &once), once);
    }

    /// A non-UTF-8 `LD_LIBRARY_PATH` component must reach the child
    /// byte-for-byte; the shim directory is the only thing added.
    #[test]
    fn prepending_preserves_non_utf8_components() {
        let shim = Path::new("/pack/host/lib64/hapsim/shims/x86_64");
        let base = OsStr::from_bytes(b"/tmp/\xff:/sentinel");
        let prepended = prepend_library_path(shim, base);
        assert_eq!(
            prepended.as_bytes(),
            b"/pack/host/lib64/hapsim/shims/x86_64:/tmp/\xff:/sentinel"
        );
        // Idempotent on the raw bytes too.
        assert_eq!(prepend_library_path(shim, &prepended), prepended);
    }

    /// A non-UTF-8 `HAPSIM_HOST` (a valid Linux path) must expand into the
    /// child's base without the U+FFFD substitution `display()` would cause.
    #[test]
    fn expanding_preserves_non_utf8_host_bytes() {
        use std::os::unix::ffi::OsStringExt;
        let host = PathBuf::from(OsString::from_vec(b"/pack/ho\xffst/system".to_vec()));
        let expanded = expand_library_search_path(&host);
        let bytes = expanded.as_bytes();
        assert!(
            bytes.starts_with(b"/pack/ho\xffst/system/lib64:"),
            "expanded order lost the host bytes: {:?}",
            String::from_utf8_lossy(bytes)
        );
        assert!(bytes.ends_with(b"/pack/ho\xffst/system/lib64/module/ani"));
        assert!(
            !bytes.windows(3).any(|w| w == b"\xef\xbf\xbd"),
            "expansion inserted U+FFFD: {:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}
