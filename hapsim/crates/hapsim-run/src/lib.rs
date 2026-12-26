//! Run orchestration.
//!
//! `--config-only` and `--dry-run` stop after writing launcher.conf.  A real
//! run writes the conf, then execs `hapsim_engine` with the plan argv and
//! waits for it, enforcing `--timeout` (exit 124) and forwarding its exit
//! code unchanged.

use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use hapsim_dscore::{reason, Error, Result};
use hapsim_launch::{self, LaunchPaths};
use hapsim_plan::Plan;

/// The private terminal-status channel: the CLI writes nothing to it and the
/// engine writes exactly one line before exiting.  fd 3 is never used by the
/// engine's own I/O, and FD_CLOEXEC keeps grandchildren out.
const STATUS_FD: RawFd = 3;

/// One event line is capped at 64 KiB and the whole captured engine stdout at
/// 8 MiB.  Hitting a cap truncates visibly and emits one truncation event
/// instead of growing memory without bound.
const MAX_EVENT_LINE: usize = 64 * 1024;
const MAX_ENGINE_STDOUT: usize = 8 * 1024 * 1024;

/// `hapsim run --via-emulator`: the separate, default-off execution path that
/// installs/launches a HAP on a running emulator over `hdc` and collects
/// evidence.  It never launches the engine (DESIGN §19).
pub mod emulator;

/// O5 recording (P7-A): a real-device capture layered on the emulator path.
pub mod o5record;

mod sys {
    //! The few libc calls std does not wrap: `pipe` for the status channel and
    //! `dup2` (in `pre_exec`) to move its write end to fd 3.

    use std::io;
    use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};

    use super::STATUS_FD;

    extern "C" {
        fn pipe(fds: *mut i32) -> i32;
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        fn dup2(oldfd: i32, newfd: i32) -> i32;
        fn flock(fd: i32, operation: i32) -> i32;
        fn kill(pid: i32, sig: i32) -> i32;
    }

    const F_SETFD: i32 = 2;
    const FD_CLOEXEC: i32 = 1;
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    pub const SIGTERM: i32 = 15;
    pub const SIGKILL: i32 = 9;

    fn set_cloexec(fd: RawFd, on: bool) -> io::Result<()> {
        let flags = if on { FD_CLOEXEC } else { 0 };
        if unsafe { fcntl(fd, F_SETFD, flags) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Both ends start close-on-exec in the CLI.  The child clears the flag on
    /// fd 3 with `dup2`, and the engine sets it again for its grandchildren.
    pub fn status_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0i32; 2];
        if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let read = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        set_cloexec(read.as_raw_fd(), true)?;
        set_cloexec(write.as_raw_fd(), true)?;
        Ok((read, write))
    }

    /// Runs after fork and before exec.  `dup2` drops FD_CLOEXEC on the new
    /// descriptor, so the engine inherits the write end as fd 3.
    pub fn route_status_fd(fd: RawFd) -> io::Result<()> {
        if fd == STATUS_FD {
            return set_cloexec(fd, false);
        }
        if unsafe { dup2(fd, STATUS_FD) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Try to take an exclusive flock without blocking.  `Ok(false)` means a
    /// live owner holds it; any other failure is an error (never "not live").
    pub fn try_lock_exclusive(fd: RawFd) -> io::Result<bool> {
        if unsafe { flock(fd, LOCK_EX | LOCK_NB) } == 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            Ok(false)
        } else {
            Err(err)
        }
    }

    /// Signal a whole process group (a negative pid).  Used for `--timeout` so
    /// grandchildren do not survive the engine.
    pub fn signal_group(pgid: i32, sig: i32) {
        unsafe {
            kill(-pgid, sig);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Write launcher.conf and print it.
    ConfigOnly,
    /// Write launcher.conf and print the resolved plan.
    DryRun,
    /// Exec the engine.
    Launch,
}

/// Where engine event lines are teed while the engine runs.  `--json` sends
/// them to stderr so stdout carries only the final JSON document.
#[derive(Debug, Clone)]
pub enum EventStream {
    Off,
    Stdout,
    Stderr,
    /// Test sink: captures exactly what the tee would have written.
    #[cfg(test)]
    Capture(Arc<Mutex<Vec<u8>>>),
}

impl EventStream {
    /// Emit one decoded engine line, terminating it when the engine did not
    /// end it with a newline so the next event (e.g. `HAPSIM-RUN exit`) never
    /// glues onto it.
    fn emit_line(&self, text: &str, terminated: bool) {
        if matches!(self, EventStream::Off) {
            return;
        }
        let mut line = Vec::with_capacity(text.len() + 1);
        line.extend_from_slice(text.as_bytes());
        if !terminated {
            line.push(b'\n');
        }
        match self {
            EventStream::Off => {}
            EventStream::Stdout => {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(&line);
                let _ = out.flush();
            }
            EventStream::Stderr => {
                let mut err = std::io::stderr().lock();
                let _ = err.write_all(&line);
                let _ = err.flush();
            }
            #[cfg(test)]
            EventStream::Capture(buf) => {
                if let Ok(mut out) = buf.lock() {
                    out.extend_from_slice(&line);
                }
            }
        }
    }
}

#[derive(Debug)]
pub struct Outcome {
    pub mode: Mode,
    pub plan: Plan,
    pub conf_text: String,
    /// Path actually written, or `None` when a live instance was left alone
    /// and the conf was only printed (config-only/dry-run).
    pub conf_written: Option<std::path::PathBuf>,
    /// True when a live engine/lock was found for this instance.
    pub instance_running: bool,
    /// Engine stdout (events), tee'd live and kept whole for the caller.
    pub engine_stdout: String,
    /// Engine exit status (0 for config-only/dry-run).
    pub exit_code: i32,
    /// Which runtime the engine reported (`stub`, `arkvm`, or `none`).
    pub runtime: String,
    /// True only when the engine reported that it actually started the app.
    pub app_started: bool,
    /// True when the engine actually ran the bootstrap (P1-P3; appStarted=false).
    pub bootstrap_only: bool,
    /// Engine failure token (`abc-missing`, `config-error`, ...), if any.
    pub failure_reason: Option<String>,
    /// `--fresh` subtrees the engine verifiably deleted, in engine order.
    /// Empty unless a reset failed and reported its per-subtree result.
    pub fresh_deleted: Vec<String>,
    /// `--fresh` subtrees that were not fully removed (a partial delete is
    /// still `remaining`, never `deleted`).
    pub fresh_remaining: Vec<String>,
    /// `(subtree, errno-token)` for each remaining subtree, e.g.
    /// `("cache", "permission-denied")`.  The token is diagnostic only; the
    /// engine writes the full path and strerror text to stderr.
    pub fresh_detail: Vec<(String, String)>,
}

/// The subtrees `--fresh` may name.  The set is closed so a spoofed status
/// line cannot inject arbitrary strings into the `--json` error document.
const FRESH_SUBTREES: [&str; 3] = ["data/app", "data/storage", "cache"];

/// Per-subtree `--fresh` result carried as optional keys on the fd 3 status
/// line (DESIGN §7.13).  Kept out of `Status`'s required fields so an engine
/// that does not emit them (or an old consumer) is unaffected.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FreshReport {
    deleted: Vec<String>,
    remaining: Vec<String>,
    detail: Vec<(String, String)>,
}

/// Terminal status the engine wrote to fd 3 (preferred) or that was recovered
/// from its `HAPSIM-ENGINE-` event lines.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Status {
    runtime: String,
    app_started: bool,
    bootstrap_only: bool,
    reason: Option<String>,
    fresh: Option<FreshReport>,
}

/// What the private fd 3 channel told us.  The three cases are deliberately
/// distinct: an empty channel may fall back to the engine's event lines, but a
/// channel that carried an unparseable line is `Invalid` and yields `unknown`
/// — it must never fall back to stdout, which an app controls.
#[derive(Debug)]
enum StatusChannel {
    Absent,
    Invalid,
    Valid(Status),
}

fn unknown_status() -> Status {
    Status {
        runtime: "unknown".to_string(),
        app_started: false,
        bootstrap_only: false,
        reason: None,
        fresh: None,
    }
}

pub fn execute(
    plan: Plan,
    paths: &LaunchPaths,
    mode: Mode,
    events: EventStream,
) -> Result<Outcome> {
    // The shim switch is validated before anything is created or written: a
    // typo is a configuration error, not a partial launch.  config-only and
    // dry-run see it too, so they cannot silently accept a bad value.
    let shim_mode = hapsim_launch::ShimMode::from_env()?;
    // The fallback-derived engine target is checked first, before this
    // function creates anything: an unsafe target must leave no data root,
    // run/, instance directory or launcher.conf behind.  Only a real launch
    // execs the engine; --config-only/--dry-run must not fail because of the
    // engine file's mode.
    if mode == Mode::Launch {
        paths.verify_engine_target()?;
    }
    // The data root contract comes next: a non-dedicated directory must be
    // rejected before the liveness probe or the write path can create anything
    // or tighten its mode.  A missing root is created 0700 here.
    ensure_dedicated_data_root(&plan.data_root)?;
    // Create run/ up front: the lock probe below would otherwise create it as
    // a side effect of create_dir_all with the umask default.
    ensure_private_dir(&plan.instance_root)?;
    // Liveness is the instance flock.  Fail closed: an unreadable lock is an
    // error, never "not live" (that would allow a double start).
    let instance_dir = plan.instance_dir();
    let mut instance_running = hapsim_plan::instance_alive(&instance_dir)?;
    if mode == Mode::Launch && instance_running {
        if plan.install.is_some() {
            return Err(install_locked(&plan));
        }
        // Fail fast on an obviously live instance.  The authoritative lock and
        // the --fresh reset both live in the engine, after flock.
        return Err(Error::config(format!(
            "instance '{}' is already running",
            plan.instance
        )));
    }
    // A probe alone has a TOCTOU window: an engine can go live between the
    // probe and the write and have its launcher.conf overwritten.  Hold the
    // instance flock for the whole write path; if it was taken meanwhile,
    // fall back to print-only exactly as if the probe had seen it live.
    let write_lock = if instance_running {
        None
    } else {
        match try_lock_instance(&instance_dir)? {
            Some(lock) => Some(lock),
            None => {
                instance_running = true;
                None
            }
        }
    };
    if mode == Mode::Launch && instance_running {
        if plan.install.is_some() {
            return Err(install_locked(&plan));
        }
        return Err(Error::config(format!(
            "instance '{}' is already running",
            plan.instance
        )));
    }
    // P4-B: install under the same instance lock, before launcher.conf is
    // written.  A real `run --hap` is the only caller that sets `install`;
    // dry-run/config-only stop at preflight in the CLI and never get here.
    if mode == Mode::Launch {
        if let Some(request) = plan.install.as_ref() {
            let installed = hapsim_install::install(&plan.data_root, &request.hap)?;
            events.emit_line(
                &format!(
                    "HAPSIM-BUNDLE-INSTALLED bundle={} version={} path={}",
                    installed.bundle,
                    installed.version,
                    installed.path.display()
                ),
                false,
            );
        }
    }
    // P8-C entry mode: materialize the HAP's own ets/modules.abc under the
    // instance before the conf names it as classpath.  Opening the archive
    // re-runs the P4-A limits/CRC checks; extraction writes one member 0600
    // under a 0700 directory, replacing a previous run's copy.
    if let Some(entry) = &plan.entry {
        let hap = plan.hap.as_ref().ok_or_else(|| {
            Error::config("entry mode requires --hap (the record's archive)")
        })?;
        // A live instance keeps its files: --config-only/--dry-run against it
        // print the conf without touching the instance directory.
        if !instance_running {
            let (package, _preflight) = hapsim_hap::HapPackage::open(hap)?;
            package.extract_member_to("ets/modules.abc", &entry.abc)?;
        }
    }
    // Never overwrite a live instance's launcher.conf: render for stdout and
    // leave the file alone.  The caller states that in its marker/JSON.
    let (conf_text, conf_written) = if instance_running {
        (hapsim_launch::render(&plan, paths), None)
    } else {
        // The data root and run/ were already validated/created above; the
        // instance dir is created by the lock path when missing.  Existing
        // directories keep their modes.
        (
            hapsim_launch::generate(&plan, paths)?,
            Some(plan.launcher_conf.clone()),
        )
    };
    // P1: reset the shim status channel while the instance lock is still held
    // and before the engine is spawned.  A stale `hapsim-shim-status` from an
    // earlier (failed) run must never be read as this run's result.  Removing
    // it unconditionally also covers off mode; when shims are injected the
    // file is re-created empty 0600 and checked writable so the engine can
    // tell "absent" from "unreadable".
    if mode == Mode::Launch {
        let inject = hapsim_launch::plan_shim(
            shim_mode,
            &paths.host,
            &paths.engine_binary(),
            &instance_dir,
        )
        .is_some();
        hapsim_launch::prepare_shim_status(&instance_dir, inject)?;
    }
    drop(write_lock);
    let (exit_code, engine_stdout, status) = match mode {
        Mode::ConfigOnly | Mode::DryRun => (
            0,
            String::new(),
            Status {
                runtime: "none".to_string(),
                app_started: false,
                bootstrap_only: false,
                reason: None,
                fresh: None,
            },
        ),
        Mode::Launch => {
            let run = run_engine(&plan, paths, events, shim_mode)?;
            // An unparseable fd 3 line is a failed engine status, not an
            // invitation to trust stdout; only an absent/empty channel falls
            // back to the HAPSIM-ENGINE- event lines.
            let mut contradictory_status = run.contradictory_status;
            let status = match run.status {
                StatusChannel::Valid(status) => status,
                StatusChannel::Invalid => unknown_status(),
                StatusChannel::Absent => {
                    // No fd 3 line: the event fallback applies the same
                    // normalization, so it must raise the same warning rather
                    // than silently discarding a contradictory engine line.
                    let (status, contradictory) = status_from_events(&run.stdout);
                    contradictory_status |= contradictory;
                    status
                }
            };
            // `appStarted=true bootstrapOnly=true` is a contradiction, so the
            // fields are normalized to unknown/false.  The exit code is still
            // the engine's, forwarded unchanged (DESIGN §7.13); runtime=unknown
            // is what tells the caller the status was discarded.  Make that
            // discard visible on stderr (never on the JSON stdout document).
            // The flag is set by whichever source carried the status, so the
            // warning is emitted exactly once.
            if contradictory_status {
                eprintln!(
                    "HAPSIM-WARN status-contradictory instance={} \
                     (appStarted=true with bootstrapOnly=true; status normalized to \
                     runtime=unknown appStarted=false bootstrapOnly=false)",
                    plan.instance
                );
            }
            (run.code, run.stdout, status)
        }
    };
    let (fresh_deleted, fresh_remaining, fresh_detail) = match status.fresh {
        Some(report) => (report.deleted, report.remaining, report.detail),
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    Ok(Outcome {
        mode,
        plan,
        conf_text,
        conf_written,
        instance_running,
        engine_stdout,
        exit_code,
        runtime: status.runtime,
        app_started: status.app_started,
        bootstrap_only: status.bootstrap_only,
        failure_reason: status.reason,
        fresh_deleted,
        fresh_remaining,
        fresh_detail,
    })
}

/// The only entries a pre-existing data root may contain: `run/` (instances),
/// `packs/` and `profiles/` (the implicit `HAPSIM_HOME` profile sources, see
/// `hapsim-profile`'s `home_profile_dirs`), and `data/` (installed bundles,
/// created by P4-B).  Everything else is foreign.
pub const DATA_ROOT_LAYOUT: [&str; 4] = ["data", "packs", "profiles", "run"];

/// Enforce the `--data-root` contract.  A missing root is created user-only;
/// an existing one must be a real directory (never a symlink) whose entries
/// are all hapsim layout directories.  The rejection path has no side
/// effects: no mkdir, no chmod, no file writes, and no symlink traversal.
fn ensure_dedicated_data_root(dir: &Path) -> Result<()> {
    match std::fs::symlink_metadata(dir) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => create_private_dir(dir),
        Err(err) => Err(Error::io(dir, err)),
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(Error::data_root_not_dedicated(dir, "it is a symbolic link"));
            }
            if !meta.is_dir() {
                return Err(Error::data_root_not_dedicated(dir, "it is not a directory"));
            }
            let entries = std::fs::read_dir(dir).map_err(|e| Error::io(dir, e))?;
            for entry in entries {
                let entry = entry.map_err(|e| Error::io(dir, e))?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    return Err(Error::data_root_not_dedicated(
                        dir,
                        "it contains an entry whose name is not valid UTF-8",
                    ));
                };
                if !DATA_ROOT_LAYOUT.contains(&name) {
                    return Err(Error::data_root_not_dedicated(
                        dir,
                        format!("it contains the unexpected entry '{name}'"),
                    ));
                }
                let file_type = entry.file_type().map_err(|e| Error::io(dir, e))?;
                if file_type.is_symlink() {
                    return Err(Error::data_root_not_dedicated(
                        dir,
                        format!("its layout entry '{name}' is a symbolic link"),
                    ));
                }
                if !file_type.is_dir() {
                    return Err(Error::data_root_not_dedicated(
                        dir,
                        format!("its layout entry '{name}' is not a directory"),
                    ));
                }
            }
            Ok(())
        }
    }
}

/// Create `dir` and missing parents with mode 0700.  Only used for
/// directories hapsim creates itself.
fn create_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let meta = std::fs::symlink_metadata(dir).map_err(|e| Error::io(dir, e))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(Error::data_root_not_dedicated(dir, "it is not a real directory"));
    }
    let mut perms = meta.permissions();
    perms.set_mode(0o700);
    std::fs::set_permissions(dir, perms).map_err(|e| Error::io(dir, e))
}

/// Create `dir` (and parents) user-only when it is missing.  An existing
/// directory is never chmodded: hapsim only tightens directories it created.
fn ensure_private_dir(dir: &Path) -> Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(Error::io(
            dir,
            io::Error::new(io::ErrorKind::AlreadyExists, "not a real directory"),
        )),
        Err(err) if err.kind() == io::ErrorKind::NotFound => create_private_dir(dir),
        Err(err) => Err(Error::io(dir, err)),
    }
}

/// Refuse an install while another process owns the instance lock.  No
/// bundle directory has been touched at this point.
fn install_locked(plan: &Plan) -> Error {
    Error::install(
        plan.instance_dir(),
        reason::INSTALL_LOCKED,
        format!(
            "instance '{}' holds the lock; refusing to install",
            plan.instance
        ),
    )
}

/// Take the instance flock without blocking.  `Ok(None)` means a live owner
/// holds it; the returned file keeps the lock until dropped.
fn try_lock_instance(dir: &Path) -> Result<Option<File>> {
    ensure_private_dir(dir)?;
    let path = dir.join(".lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| Error::io(&path, e))?;
    match sys::try_lock_exclusive(file.as_raw_fd()) {
        Ok(true) => Ok(Some(file)),
        Ok(false) => Ok(None),
        Err(err) => Err(Error::io(&path, err)),
    }
}

/// Only `true`/`false` are accepted; a missing token defaults to false.
fn parse_bool(token: Option<&str>) -> Option<bool> {
    match token {
        None => Some(false),
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    }
}

/// A failure token is lower-case kebab (e.g. `abc-missing`).  Anything else
/// fails the whole status parse rather than being echoed into JSON.
fn valid_reason(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 64
        && token
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Parse `runtime=`, `appStarted=`, `bootstrapOnly=` and `reason=` tokens.
/// `runtime` must be one the engine contract allows, the booleans must be
/// literal `true`/`false`, and the reason token must be kebab-case; anything
/// else (e.g. app-controlled `runtime=evil`) fails the whole parse and yields
/// an explicit unknown status.  `appStarted=true` with `bootstrapOnly=true` is
/// a contradiction: the CLI normalizes it to unknown/false here.
/// Parse one `freshDeleted=`/`freshRemaining=` value: comma-separated subtree
/// names, or `-` for "none".  Unknown names, duplicates and empty items are a
/// parse failure, never a silently dropped entry.
fn parse_fresh_list(value: &str) -> Option<Vec<String>> {
    if value == "-" {
        return Some(Vec::new());
    }
    let mut out: Vec<String> = Vec::new();
    for item in value.split(',') {
        if !FRESH_SUBTREES.contains(&item) || out.iter().any(|seen| seen == item) {
            return None;
        }
        out.push(item.to_string());
    }
    Some(out)
}

/// `freshDetail=` is `name:token[,name:token...]`, or `-`.  A detail must name
/// a subtree that is also in `remaining`; unknown names or malformed tokens
/// fail the parse.
fn parse_fresh_detail(value: &str, remaining: &[String]) -> Option<Vec<(String, String)>> {
    if value == "-" {
        return Some(Vec::new());
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for item in value.split(',') {
        let (name, token) = item.split_once(':')?;
        if !remaining.iter().any(|seen| seen == name) || !valid_reason(token) {
            return None;
        }
        if out.iter().any(|(seen, _)| seen == name) {
            return None;
        }
        out.push((name.to_string(), token.to_string()));
    }
    Some(out)
}

fn parse_status(text: &str) -> Option<Status> {
    let mut runtime = None;
    let mut app_started = None;
    let mut bootstrap_only = None;
    let mut reason = None;
    let mut fresh_deleted = None;
    let mut fresh_remaining = None;
    let mut fresh_detail = None;
    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("runtime=") {
            runtime = Some(value);
        } else if let Some(value) = token.strip_prefix("appStarted=") {
            app_started = Some(value);
        } else if let Some(value) = token.strip_prefix("bootstrapOnly=") {
            bootstrap_only = Some(value);
        } else if let Some(value) = token.strip_prefix("reason=") {
            reason = Some(value);
        } else if let Some(value) = token.strip_prefix("freshDeleted=") {
            fresh_deleted = Some(value);
        } else if let Some(value) = token.strip_prefix("freshRemaining=") {
            fresh_remaining = Some(value);
        } else if let Some(value) = token.strip_prefix("freshDetail=") {
            fresh_detail = Some(value);
        }
        // Anything else is an unknown key: ignored, so older/newer engines and
        // consumers stay compatible in both directions.
    }
    let runtime = runtime?;
    if !matches!(runtime, "stub" | "arkvm" | "none") {
        return None;
    }
    let app_started = parse_bool(app_started)?;
    let bootstrap_only = parse_bool(bootstrap_only)?;
    if app_started && bootstrap_only {
        return None;
    }
    if let Some(token) = reason {
        if !valid_reason(token) {
            return None;
        }
    }
    // The two lists travel together: a line naming only one cannot describe a
    // reset honestly and is rejected as a whole, like every other bad token.
    let fresh = match (fresh_deleted, fresh_remaining) {
        (None, None) => None,
        (Some(deleted), Some(remaining)) => {
            let deleted = parse_fresh_list(deleted)?;
            let remaining = parse_fresh_list(remaining)?;
            if deleted.iter().any(|name| remaining.contains(name)) {
                return None;
            }
            let detail = match fresh_detail {
                Some(value) => parse_fresh_detail(value, &remaining)?,
                None => Vec::new(),
            };
            Some(FreshReport {
                deleted,
                remaining,
                detail,
            })
        }
        _ => return None,
    };
    Some(Status {
        runtime: runtime.to_string(),
        app_started,
        bootstrap_only,
        reason: reason.map(str::to_string),
        fresh,
    })
}

/// True when a status line claims both `appStarted=true` and
/// `bootstrapOnly=true`.  `parse_status` rejects that as unknown; the caller
/// uses this to emit a `HAPSIM-WARN status-contradictory` note on stderr while
/// still forwarding the engine's exit code unchanged.
fn is_contradictory_status(text: &str) -> bool {
    let mut app_started = false;
    let mut bootstrap_only = false;
    for token in text.split_whitespace() {
        if token == "appStarted=true" {
            app_started = true;
        } else if token == "bootstrapOnly=true" {
            bootstrap_only = true;
        }
    }
    app_started && bootstrap_only
}

/// Fallback used only when no fd-3 line arrived: take the last line whose
/// first token is `HAPSIM-ENGINE-`.  Arbitrary stdout text is never scanned,
/// so an app printing `runtime=evil` cannot change the result.  Also reports
/// whether that same line carried the appStarted+bootstrapOnly contradiction,
/// so the event path can warn like the fd-3 path does.
fn status_from_events(engine_stdout: &str) -> (Status, bool) {
    let mut last = None;
    for line in engine_stdout.lines() {
        let engine_line = line
            .split_whitespace()
            .next()
            .map_or(false, |token| token.starts_with("HAPSIM-ENGINE-"));
        if engine_line {
            last = Some(line);
        }
    }
    match last {
        Some(line) => (
            parse_status(line).unwrap_or_else(unknown_status),
            is_contradictory_status(line),
        ),
        None => (unknown_status(), false),
    }
}

struct EngineRun {
    code: i32,
    stdout: String,
    status: StatusChannel,
    /// The fd 3 line claimed both appStarted and bootstrapOnly.
    contradictory_status: bool,
}

struct BoundedLine {
    bytes: Vec<u8>,
    terminated: bool,
    truncated: bool,
}

/// Read one `\n`-terminated line with at most `cap` bytes retained.  The rest
/// of an over-long line is consumed without being stored, so memory stays
/// bounded even when the engine (or an app) never emits a newline.
fn read_bounded_line<R: BufRead>(reader: &mut R, cap: usize) -> io::Result<Option<BoundedLine>> {
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut saw_any = false;
    loop {
        let (consume_n, seen_newline, eof) = {
            let buf = reader.fill_buf()?;
            if buf.is_empty() {
                (0, false, true)
            } else {
                saw_any = true;
                let newline = buf.iter().position(|&b| b == b'\n');
                let upto = newline.map_or(buf.len(), |pos| pos + 1);
                if !truncated {
                    let room = cap.saturating_sub(bytes.len());
                    let take = upto.min(room);
                    bytes.extend_from_slice(&buf[..take]);
                    if take < upto {
                        truncated = true;
                    }
                }
                (upto, newline.is_some(), false)
            }
        };
        if eof {
            return Ok(if saw_any {
                Some(BoundedLine {
                    bytes,
                    terminated: false,
                    truncated,
                })
            } else {
                None
            });
        }
        reader.consume(consume_n);
        if seen_newline {
            return Ok(Some(BoundedLine {
                bytes,
                terminated: true,
                truncated,
            }));
        }
    }
}

/// Longest prefix of `s` no longer than `max` bytes, on a char boundary.
fn str_prefix(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Run the engine, teeing its stdout lines to `events` as they arrive while
/// mirroring them into a shared buffer.  stderr stays inherited on purpose.
///
/// The engine reports its terminal status on fd 3; the CLI reads that to EOF
/// instead of waiting for stdout EOF, then drains stdout for a short, bounded
/// time.  A grandchild holding stdout can therefore neither add seconds nor
/// blank the fields.
fn run_engine(
    plan: &Plan,
    paths: &LaunchPaths,
    events: EventStream,
    shim_mode: hapsim_launch::ShimMode,
) -> Result<EngineRun> {
    let engine = paths.engine_binary();
    // The file-level check already ran at the execute entry, before any
    // write.  A missing fallback target still produces the documented
    // "engine not found" error below.
    if !engine.is_file() {
        return Err(Error::config(format!(
            "engine not found: {} (build native/engine/build.sh, or pass --engine)",
            engine.display()
        )));
    }
    // A timeout that cannot be represented must fail before spawning, never
    // fall through to an unbounded wait.
    if let Some(ms) = plan.timeout_ms {
        if Instant::now()
            .checked_add(Duration::from_millis(ms.max(1)))
            .is_none()
        {
            return Err(Error::config(format!(
                "timeout {ms} ms is too large to represent"
            )));
        }
    }
    let mut command = Command::new(&engine);
    command.arg(&plan.launcher_conf);
    command.args(plan.engine_args());
    // P5 native shim injection (DESIGN §7.3.2 / §18.1 item 10).  Only the
    // launcher sets this: musl fixes the search path before main, so an
    // in-process setenv in the engine could not work.  `off` and a pack
    // without a shim directory inject nothing and drop any stale shim
    // variables, so the engine environment is exactly the pre-P5 one.
    match hapsim_launch::plan_shim(
        shim_mode,
        &paths.host,
        &engine,
        &plan.instance_dir(),
    ) {
        Some(shim) => {
            // `var_os`, not `var`: LD_LIBRARY_PATH is arbitrary bytes on Linux
            // and `env::var` maps a non-UTF-8 value to NotUnicode (treated as
            // absent), silently replacing the caller's whole search order with
            // the fallback.  OsString keeps every component intact.
            let base = env::var_os("LD_LIBRARY_PATH")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| hapsim_launch::expand_library_search_path(&paths.host));
            command.env(
                "LD_LIBRARY_PATH",
                hapsim_launch::prepend_library_path(&shim.dir, &base),
            );
            command.env(hapsim_launch::SHIM_MODE_ENV, "prepend");
            command.env(hapsim_launch::SHIM_DIR_ENV, &shim.dir);
            command.env(hapsim_launch::SHIM_LOG_ENV, &shim.log);
            command.env(hapsim_launch::SHIM_STATUS_ENV, &shim.status);
        }
        None => {
            command.env_remove(hapsim_launch::SHIM_MODE_ENV);
            command.env_remove(hapsim_launch::SHIM_DIR_ENV);
            command.env_remove(hapsim_launch::SHIM_LOG_ENV);
            command.env_remove(hapsim_launch::SHIM_STATUS_ENV);
        }
    }
    // P5-B SA trace (DESIGN §7.5.3).  The shim reads this; today it records
    // only requests that actually reach shim dispatch, because
    // GetSystemAbilityManager stays NULL.  Off leaves the child env exactly as
    // before (and removes a stale inherited value).
    if plan.trace_sa == "off" {
        command.env_remove("HAPSIM_TRACE_SA");
        command.env_remove("HAPSIM_TRACE_SA_FILE");
    } else {
        command.env("HAPSIM_TRACE_SA", &plan.trace_sa);
        if let Some(file) = &plan.trace_sa_file {
            command.env("HAPSIM_TRACE_SA_FILE", file);
        } else {
            command.env_remove("HAPSIM_TRACE_SA_FILE");
        }
    }
    command.stdout(Stdio::piped());
    if plan.timeout_ms.is_some() {
        // Own process group, so a timeout can take the engine's grandchildren
        // with it instead of leaving them holding stdout (or running) forever.
        command.process_group(0);
    }

    // Private status channel: the write end becomes fd 3 in the engine.
    let (status_read, status_write) = match sys::status_pipe() {
        Ok((read, write)) => (Some(read), Some(write)),
        Err(_) => (None, None),
    };
    if let Some(write) = &status_write {
        let fd = write.as_raw_fd();
        unsafe {
            command.pre_exec(move || sys::route_status_fd(fd));
        }
    }

    let mut child = command.spawn().map_err(|e| Error::io(&engine, e))?;
    // The parent must not hold the write end, or EOF never arrives.
    drop(status_write);

    // Read stdout line-by-line in a thread and mirror it into shared memory:
    // events stream out live, a full pipe can never deadlock the timeout loop,
    // and the captured text does not depend on seeing EOF.
    let captured = Arc::new(Mutex::new(String::new()));
    if let Some(pipe) = child.stdout.take() {
        let capture = Arc::clone(&captured);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(pipe);
            let mut total = 0usize;
            let mut line_cap_noted = false;
            let mut total_cap_noted = false;
            loop {
                // Read bytes, never a String: one invalid byte must not end
                // the stream.  `\n` never appears inside a multibyte UTF-8
                // sequence, so per-line lossy decoding is safe.
                let line = match read_bounded_line(&mut reader, MAX_EVENT_LINE) {
                    Ok(Some(line)) => line,
                    Ok(None) => break,
                    Err(_) => break,
                };
                let mut text = String::from_utf8_lossy(&line.bytes).into_owned();
                if line.truncated {
                    // Keep the marker, but terminate it so the next event does
                    // not glue onto it (in the capture and in the tee).
                    text.push_str(&format!(" [truncated: {MAX_EVENT_LINE} byte line limit]"));
                    text.push('\n');
                }
                let terminated = if line.truncated {
                    true
                } else {
                    line.terminated
                };

                if line.truncated && !line_cap_noted {
                    line_cap_noted = true;
                    let note = format!(
                        "HAPSIM-EVENT-TRUNCATED stream=stdout limit=line cap={MAX_EVENT_LINE}"
                    );
                    if let Ok(mut buf) = capture.lock() {
                        buf.push_str(&note);
                        buf.push('\n');
                    }
                    events.emit_line(&note, false);
                }

                if total >= MAX_ENGINE_STDOUT {
                    // The capture is full.  Keep draining the pipe and keep
                    // teeing every later line (a terminal START-FAILED must
                    // still reach stderr); only stop storing bytes.
                    if !total_cap_noted {
                        total_cap_noted = true;
                        let note = format!(
                            "HAPSIM-EVENT-TRUNCATED stream=stdout limit=total cap={MAX_ENGINE_STDOUT}"
                        );
                        if let Ok(mut buf) = capture.lock() {
                            buf.push_str(&note);
                            buf.push('\n');
                        }
                        events.emit_line(&note, false);
                    }
                    events.emit_line(&text, terminated);
                    continue;
                }

                let room = MAX_ENGINE_STDOUT - total;
                if text.len() <= room {
                    total += text.len();
                    if let Ok(mut buf) = capture.lock() {
                        buf.push_str(&text);
                    }
                    events.emit_line(&text, terminated);
                } else {
                    // Split mid-line but on a UTF-8 boundary; report the total
                    // cap once rather than growing past it.
                    let mut partial = str_prefix(&text, room).to_string();
                    total = MAX_ENGINE_STDOUT;
                    // The split cuts the line short: terminate it so the note
                    // and the next event start on their own lines.
                    partial.push('\n');
                    if let Ok(mut buf) = capture.lock() {
                        buf.push_str(&partial);
                    }
                    events.emit_line(&partial, true);
                    if !total_cap_noted {
                        total_cap_noted = true;
                        let note = format!(
                            "HAPSIM-EVENT-TRUNCATED stream=stdout limit=total cap={MAX_ENGINE_STDOUT}"
                        );
                        if let Ok(mut buf) = capture.lock() {
                            buf.push_str(&note);
                            buf.push('\n');
                        }
                        events.emit_line(&note, false);
                    }
                }
            }
        });
    }

    // Read fd 3 until EOF: the engine writes its one status line and exits.
    let (status_tx, status_rx) = mpsc::channel();
    let has_status = status_read.is_some();
    if let Some(read) = status_read {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(File::from(read));
            let mut text = String::new();
            let mut raw = Vec::new();
            loop {
                raw.clear();
                match reader.read_until(b'\n', &mut raw) {
                    Ok(0) => break,
                    Ok(_) => text.push_str(&String::from_utf8_lossy(&raw)),
                    Err(_) => break,
                }
            }
            let _ = status_tx.send(text);
        });
    }

    let code = match plan.timeout_ms {
        None => {
            let status = child.wait().map_err(|e| Error::io(&engine, e))?;
            exit_code(status)
        }
        // The pre-spawn check above makes the None arm unreachable in
        // practice, but never disable the watchdog if it happens: kill the
        // child and fail instead of waiting forever.
        Some(ms) => match Instant::now().checked_add(Duration::from_millis(ms.max(1))) {
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::config(format!(
                    "timeout {ms} ms is too large to represent"
                )));
            }
            Some(deadline) => loop {
                if let Some(status) = child.try_wait().map_err(|e| Error::io(&engine, e))? {
                    break exit_code(status);
                }
                if Instant::now() >= deadline {
                    terminate_group(&mut child);
                    break 124;
                }
                std::thread::sleep(Duration::from_millis(20));
            },
        },
    };

    // EOF normally follows the engine's exit immediately.  The bound only
    // matters for an engine (or a test double) that leaked fd 3.
    let status_text = if has_status {
        status_rx.recv_timeout(Duration::from_millis(500)).ok()
    } else {
        None
    };
    let mut contradictory_status = false;
    let status = match status_text {
        // No channel, no bytes, or no line before the bound: empty, so the
        // caller may fall back to the event lines.
        None => StatusChannel::Absent,
        Some(text) if text.trim().is_empty() => StatusChannel::Absent,
        Some(text) => match parse_status(&text) {
            Some(status) => StatusChannel::Valid(status),
            // Present but invalid: never a trusted value, and never a reason
            // to fall back to app-controlled stdout.  Remember the specific
            // appStarted+bootstrapOnly contradiction so the caller can warn
            // about the discarded status on stderr.
            None => {
                contradictory_status = is_contradictory_status(&text);
                StatusChannel::Invalid
            }
        },
    };

    // Short bounded drain for the tee; never wait for stdout EOF.
    std::thread::sleep(Duration::from_millis(150));
    let stdout = captured
        .lock()
        .map(|text| text.clone())
        .unwrap_or_default();
    Ok(EngineRun {
        code,
        stdout,
        status,
        contradictory_status,
    })
}

/// Terminate the engine's whole process group: SIGTERM first, a short grace,
/// then SIGKILL so grandchildren that ignore SIGTERM cannot survive.
fn terminate_group(child: &mut std::process::Child) {
    let pgid = child.id() as i32;
    sys::signal_group(pgid, sys::SIGTERM);
    let grace = Instant::now() + Duration::from_millis(200);
    while Instant::now() < grace {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    // Even if the engine itself exited, the group may still hold orphans.
    sys::signal_group(pgid, sys::SIGKILL);
    let _ = child.wait();
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hapsim_plan::{AudioBackend, Options, Renderer};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard, OnceLock};

    /// The in-process exec serialization gate (see [`exec`]).
    fn exec_serial() -> &'static Mutex<()> {
        static SERIAL: OnceLock<Mutex<()>> = OnceLock::new();
        SERIAL.get_or_init(|| Mutex::new(()))
    }

    /// Serialize every `execute` call in this module.  `execute` probes the
    /// instance `.lock` with flock and then takes the same file again for the
    /// write path.  A `Command::spawn` in another test thread forks a child
    /// that inherits the probe's open file description; O_CLOEXEC only takes
    /// effect at exec, so until then the child shares the flock.  The second
    /// take then sees a live owner and `fresh_reset_is_left_to_the_engine`
    /// panicked with "instance 'p1-run' is already running".  All forking in
    /// this module happens inside `execute`, so one call at a time has no
    /// window (a real CLI is single-threaded and never hits it).
    ///
    /// Tests that measure `execute` latency must hold [`exec_serial`]
    /// themselves before starting their clock: waiting for the gate is test
    /// scheduling, not CLI time.
    fn exec(plan: Plan, paths: &LaunchPaths, mode: Mode, events: EventStream) -> Result<Outcome> {
        let _guard: MutexGuard<'_, ()> = exec_serial()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        execute(plan, paths, mode, events)
    }

    /// The dedicated data root used by every test.  Fixtures (engine scripts,
    /// pid files) live beside it, never inside it: a foreign entry makes the
    /// root non-dedicated by design.
    fn data_root(root: &Path) -> std::path::PathBuf {
        root.join("data")
    }

    fn plan(root: &std::path::Path) -> Plan {
        Options {
            bundle: "com.example.app".into(),
            module: "entry".into(),
            ability: None,
            profile: hapsim_profile::Profile::default(),
            instance: Some("p1-run".into()),
            hap: None,
            headless: true,
            fresh: false,
            system_bars: false,
            renderer: Renderer::Auto,
            audio: AudioBackend::Null,
            timeout_ms: None,
            data_root: data_root(root),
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
        .plan()
        .unwrap()
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn paths(engine: Option<std::path::PathBuf>) -> LaunchPaths {
        LaunchPaths {
            host: "/h".into(),
            sysroot: "/s".into(),
            api_version: "26".into(),
            engine,
        }
    }

    fn script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    /// Hold the instance lock as an engine would, for the test's lifetime.
    fn hold_lock(dir: &Path) -> std::fs::File {
        std::fs::create_dir_all(dir).unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(dir.join(".lock"))
            .unwrap();
        extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
        }
        assert_eq!(unsafe { flock(file.as_raw_fd(), 2 | 4) }, 0);
        file
    }

    #[test]
    fn config_only_writes_a_readable_conf() {
        let root = std::env::temp_dir().join(format!("hapsim-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(!data_root(&root).exists(), "the data root starts missing");
        let outcome =
            exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off).unwrap();
        assert!(outcome.conf_text.contains("var.H"));
        assert!(outcome.plan.launcher_conf.is_file());
        assert_eq!(outcome.conf_written.as_deref(), Some(outcome.plan.launcher_conf.as_path()));
        assert!(!outcome.instance_running);
        assert_eq!(outcome.exit_code, 0);
        let conf_mode = std::fs::metadata(&outcome.plan.launcher_conf)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let dir_mode = std::fs::metadata(outcome.plan.launcher_conf.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(conf_mode, 0o600, "launcher.conf must be user-only");
        assert_eq!(dir_mode, 0o700, "instance dir must be user-only");
        assert_eq!(
            mode(&data_root(&root)),
            0o700,
            "a data root hapsim created must be user-only"
        );
        assert_eq!(
            mode(&data_root(&root).join("run")),
            0o700,
            "hapsim run/ must be user-only"
        );
        assert_eq!(
            mode(&outcome.plan.instance_dir().join(".lock")),
            0o600,
            ".lock must be user-only"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn set_mode(path: &Path, mode: u32) {
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_mode(mode);
        std::fs::set_permissions(path, perms).unwrap();
    }

    fn entries(path: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(path)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn existing_empty_data_root_is_accepted_and_keeps_its_mode() {
        let root = std::env::temp_dir().join(format!("hapsim-run-empty-{}", std::process::id()));
        let data = data_root(&root);
        std::fs::create_dir_all(&data).unwrap();
        set_mode(&data, 0o755);
        let outcome =
            exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert!(data.join("run/p1-run/launcher.conf").is_file());
        assert_eq!(mode(&data), 0o755, "an existing empty root must not be chmodded");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn existing_layout_is_accepted_and_modes_are_preserved() {
        let root = std::env::temp_dir().join(format!("hapsim-run-layout-{}", std::process::id()));
        let data = data_root(&root);
        exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off).unwrap();
        // `packs/` and `profiles/` are the other hapsim-owned entries.
        std::fs::create_dir_all(data.join("packs")).unwrap();
        std::fs::create_dir_all(data.join("profiles")).unwrap();
        set_mode(&data, 0o751);
        set_mode(&data.join("run"), 0o750);
        let outcome =
            exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert!(outcome.conf_written.is_some());
        assert_eq!(mode(&data), 0o751, "an existing dedicated root must keep its mode");
        assert_eq!(
            mode(&data.join("run")),
            0o750,
            "an existing run/ must keep its mode"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn foreign_entry_rejects_the_data_root_without_side_effects() {
        let root =
            std::env::temp_dir().join(format!("hapsim-run-foreign-{}", std::process::id()));
        let data = data_root(&root);
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("notes.txt"), "user notes\n").unwrap();
        set_mode(&data, 0o751);
        let before_entries = entries(&data);
        let before_mode = mode(&data);
        let before_mtime = std::fs::metadata(&data).unwrap().modified().unwrap();

        let err = exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off)
            .unwrap_err();
        match &err {
            Error::DataRootNotDedicated { path, .. } => assert_eq!(path, &data),
            other => panic!("expected data-root-not-dedicated, got {other:?}"),
        }
        assert_eq!(err.exit_code(), 2);
        assert_eq!(err.code(), "data-root-not-dedicated");
        // Zero side effects: no run/, no chmod, no new entry, no mtime change.
        assert!(!data.join("run").exists(), "the rejection created run/");
        assert_eq!(entries(&data), before_entries, "the rejection added an entry");
        assert_eq!(mode(&data), before_mode, "the rejection chmodded the root");
        assert_eq!(
            std::fs::metadata(&data).unwrap().modified().unwrap(),
            before_mtime,
            "the rejection touched the directory"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn symlinked_data_root_is_rejected_and_the_target_untouched() {
        let root = std::env::temp_dir().join(format!("hapsim-run-link-{}", std::process::id()));
        let target = root.join("target");
        std::fs::create_dir_all(&target).unwrap();
        set_mode(&target, 0o755);
        std::os::unix::fs::symlink(&target, data_root(&root)).unwrap();
        let before_mtime = std::fs::metadata(&target).unwrap().modified().unwrap();

        let err = exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off)
            .unwrap_err();
        assert!(matches!(err, Error::DataRootNotDedicated { .. }));
        assert_eq!(entries(&target), Vec::<String>::new(), "the link was followed");
        assert_eq!(mode(&target), 0o755, "the target was chmodded");
        assert_eq!(
            std::fs::metadata(&target).unwrap().modified().unwrap(),
            before_mtime,
            "the target was touched"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn layout_entries_that_are_symlinks_are_rejected() {
        let root = std::env::temp_dir().join(format!("hapsim-run-linkrun-{}", std::process::id()));
        let data = data_root(&root);
        std::fs::create_dir_all(&data).unwrap();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, data.join("run")).unwrap();
        let err = exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off)
            .unwrap_err();
        assert!(matches!(err, Error::DataRootNotDedicated { .. }));
        assert_eq!(entries(&outside), Vec::<String>::new(), "run/ was followed");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn config_only_on_a_live_instance_prints_without_overwriting() {
        let root = std::env::temp_dir().join(format!("hapsim-run-live-{}", std::process::id()));
        let dir = data_root(&root).join("run/p1-run");
        std::fs::create_dir_all(&dir).unwrap();
        let sentinel = "SENTINEL: the live instance owns this file\n";
        std::fs::write(dir.join("launcher.conf"), sentinel).unwrap();
        let lock = hold_lock(&dir);
        let outcome =
            exec(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0, "config-only on a live instance is not an error");
        assert!(outcome.instance_running);
        assert!(outcome.conf_written.is_none(), "must not write a live conf");
        assert!(outcome.conf_text.contains("var.H"));
        assert_eq!(
            std::fs::read_to_string(dir.join("launcher.conf")).unwrap(),
            sentinel
        );
        drop(lock);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn launch_on_a_live_instance_is_exit_2_and_keeps_the_conf() {
        let root = std::env::temp_dir().join(format!("hapsim-run-live2-{}", std::process::id()));
        let dir = data_root(&root).join("run/p1-run");
        std::fs::create_dir_all(&dir).unwrap();
        let sentinel = "SENTINEL\n";
        std::fs::write(dir.join("launcher.conf"), sentinel).unwrap();
        let lock = hold_lock(&dir);
        let err = exec(plan(&root), &paths(None), Mode::Launch, EventStream::Off).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert_eq!(err.exit_code(), 2);
        assert_eq!(
            std::fs::read_to_string(dir.join("launcher.conf")).unwrap(),
            sentinel
        );
        drop(lock);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_engine_is_a_config_error() {
        let root = std::env::temp_dir().join(format!("hapsim-run2-{}", std::process::id()));
        let err =
            exec(plan(&root), &paths(None), Mode::Launch, EventStream::Off).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert_eq!(err.exit_code(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An unsafe fallback engine is refused at the execute entry, before the
    /// data root or any instance file exists.  The same target is irrelevant
    /// to --config-only, which never execs it.
    #[test]
    fn unsafe_fallback_engine_is_refused_before_writes_and_only_on_launch() {
        let root = std::env::temp_dir().join(format!("hapsim-run-unsafe-{}", std::process::id()));
        let host = root.join("host");
        let engine = host.join("bin/hapsim_engine");
        let marker = root.join("ENGINE-EXECUTED");
        std::fs::create_dir_all(engine.parent().unwrap()).unwrap();
        std::fs::write(
            &engine,
            format!("#!/bin/sh\n: >\"{}\"\nexit 0\n", marker.display()),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&engine).unwrap().permissions();
        perms.set_mode(0o777);
        std::fs::set_permissions(&engine, perms).unwrap();
        let paths = LaunchPaths {
            host,
            sysroot: root.join("sysroot"),
            api_version: "26".into(),
            engine: None,
        };

        let err = exec(plan(&root), &paths, Mode::Launch, EventStream::Off).unwrap_err();
        assert_eq!(err.code(), "world-writable-file");
        assert_eq!(err.exit_code(), 2);
        assert!(
            !data_root(&root).exists(),
            "refusal must happen before the data root is created"
        );
        assert!(!marker.exists(), "the unsafe engine must never be exec'd");

        let outcome = exec(plan(&root), &paths, Mode::ConfigOnly, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert!(
            outcome.plan.launcher_conf.is_file(),
            "config-only still writes the conf"
        );
        assert!(!marker.exists(), "config-only never execs the engine");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn forwards_the_engine_exit_code() {
        let root = std::env::temp_dir().join(format!("hapsim-run3-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(&root, "engine7", "exit 7");
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 7);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn timeout_kills_the_engine() {
        let root = std::env::temp_dir().join(format!("hapsim-run4-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(&root, "engine-sleep", "sleep 5");
        let mut plan = plan(&root);
        plan.timeout_ms = Some(100);
        let outcome =
            exec(plan, &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 124);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keeps_events_after_invalid_utf8() {
        let root = std::env::temp_dir().join(format!("hapsim-run5-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(&root, "engine-utf8", r"printf 'BEFORE\nX\377Y\nAFTER\n'");
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert!(outcome.engine_stdout.contains("BEFORE"));
        assert!(outcome.engine_stdout.contains("AFTER"));
        assert!(outcome.engine_stdout.contains('\u{FFFD}'));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fresh_reset_is_left_to_the_engine() {
        let root = std::env::temp_dir().join(format!("hapsim-run6-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let marker = data_root(&root).join("run/p1-run/data/app/marker");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, "live").unwrap();
        // The engine can still see the marker: the CLI did not delete it
        // before the engine took the instance lock.
        let body = format!("test -e '{}' || exit 9", marker.display());
        let engine = script(&root, "engine-fresh", &body);
        let mut plan = plan(&root);
        plan.fresh = true;
        assert!(plan.engine_args().contains(&"--fresh".to_string()));
        let outcome =
            exec(plan, &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert!(marker.is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fresh_partial_report_is_parsed_from_fd3() {
        let root = std::env::temp_dir().join(format!("hapsim-run-freshpart-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-fresh-partial",
            r"printf 'status runtime=none appStarted=false bootstrapOnly=false reason=fresh-partial freshDeleted=data/app,data/storage freshRemaining=cache freshDetail=cache:permission-denied\n' >&3
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 2, "the engine's code is forwarded");
        assert_eq!(outcome.failure_reason.as_deref(), Some("fresh-partial"));
        assert_eq!(outcome.fresh_deleted, ["data/app", "data/storage"]);
        assert_eq!(outcome.fresh_remaining, ["cache"]);
        assert_eq!(
            outcome.fresh_detail,
            [("cache".to_string(), "permission-denied".to_string())]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fresh_lists_reject_unknown_overlapping_or_lopsided_names() {
        let cases = [
            // A name outside the closed subtree set must not reach JSON.
            "freshDeleted=data/app,../etc freshRemaining=cache",
            // A subtree cannot be both gone and remaining.
            "freshDeleted=cache freshRemaining=cache",
            // One list without the other cannot describe the reset.
            "freshDeleted=data/app",
        ];
        for (i, tokens) in cases.iter().enumerate() {
            let root = std::env::temp_dir().join(format!(
                "hapsim-run-freshbad{i}-{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let engine = script(
                &root,
                &format!("engine-fresh-bad-{i}"),
                &format!(
                    "printf 'status runtime=none appStarted=false bootstrapOnly=false reason=fresh-partial {tokens}\\n' >&3\nexit 2"
                ),
            );
            let outcome =
                exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off)
                    .unwrap();
            assert_eq!(outcome.runtime, "unknown", "case {i} must be invalid");
            assert!(outcome.fresh_deleted.is_empty(), "case {i}");
            assert!(outcome.fresh_remaining.is_empty(), "case {i}");
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn unknown_fd3_keys_stay_ignored() {
        let root = std::env::temp_dir().join(format!("hapsim-run-unknownkey-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // Backward compatibility: a future engine key must not invalidate a
        // status line an older CLI already knows how to read.
        let engine = script(
            &root,
            "engine-unknown-key",
            r"printf 'status runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub futureKey=value\n' >&3
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "stub");
        assert_eq!(outcome.failure_reason.as_deref(), Some("runtime-stub"));
        assert!(outcome.fresh_deleted.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reports_start_failed_from_events_when_fd3_is_silent() {
        let root = std::env::temp_dir().join(format!("hapsim-run7-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-runtime",
            r"printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n'; exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 2);
        assert_eq!(outcome.runtime, "stub");
        assert!(!outcome.app_started);
        assert!(outcome.bootstrap_only);
        assert!(outcome.engine_stdout.contains("HAPSIM-ENGINE-START-FAILED"));
        assert!(!outcome.engine_stdout.contains("HAPSIM-ENGINE-READY"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fd3_status_wins_over_events_and_a_grandchild_on_stdout() {
        let root = std::env::temp_dir().join(format!("hapsim-run8-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // The fd-3 line is authoritative even though the event line (which the
        // fallback would otherwise read) contradicts it.  The background sleep
        // holds stdout open and must not add seconds or blank the fields.
        let engine = script(
            &root,
            "engine-grandchild",
            r"printf 'status runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n' >&3
sleep 2 3>&- &
printf 'HAPSIM-ENGINE-START-FAILED runtime=arkvm appStarted=true bootstrapOnly=false reason=wrong\n'
exit 2",
        );
        // Hold the exec gate across the measurement: waiting behind another
        // test's execute would inflate `elapsed` without the CLI stalling.
        let serial = exec_serial()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let started = Instant::now();
        let outcome =
            execute(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        let elapsed = started.elapsed();
        drop(serial);
        assert_eq!(outcome.exit_code, 2);
        assert_eq!(outcome.runtime, "stub");
        assert!(!outcome.app_started);
        assert!(outcome.bootstrap_only);
        assert!(
            elapsed < Duration::from_millis(1500),
            "a grandchild holding stdout stalled the CLI for {elapsed:?}"
        );
        assert!(outcome.engine_stdout.contains("HAPSIM-ENGINE-START-FAILED"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fd3_bootstrap_only_status_is_reported() {
        let root = std::env::temp_dir().join(format!("hapsim-run9-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-bootstrap",
            r"printf 'status runtime=none appStarted=false bootstrapOnly=true reason=config-check\n' >&3
exit 0",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert_eq!(outcome.runtime, "none");
        assert!(!outcome.app_started);
        assert!(outcome.bootstrap_only);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn spoofed_runtime_tokens_across_stdout_are_ignored() {
        let root = std::env::temp_dir().join(format!("hapsim-run10-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // App output is not an event line, so it is never scanned at all.
        let engine = script(
            &root,
            "engine-spoof",
            r"printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n'
printf 'runtime=evil appStarted=true bootstrapOnly=false\n'
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "stub");
        assert!(!outcome.app_started);
        assert!(outcome.bootstrap_only);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn invalid_runtime_on_the_last_event_line_is_unknown() {
        let root = std::env::temp_dir().join(format!("hapsim-run11-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // Even a line dressed up as an event line cannot invent a runtime:
        // the last HAPSIM-ENGINE- line is used, and its runtime is rejected.
        let engine = script(
            &root,
            "engine-spoof2",
            r"printf 'HAPSIM-ENGINE-READY runtime=stub appStarted=false bootstrapOnly=true\n'
printf 'HAPSIM-ENGINE-NOTE runtime=evil appStarted=true bootstrapOnly=false\n'
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "unknown");
        assert!(!outcome.app_started);
        assert!(!outcome.bootstrap_only);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn invalid_boolean_tokens_make_the_status_unknown() {
        let root = std::env::temp_dir().join(format!("hapsim-run12-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // A malformed boolean on the private channel is not trusted either.
        let engine = script(
            &root,
            "engine-badbool",
            r"printf 'status runtime=stub appStarted=yes bootstrapOnly=true\n' >&3
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "unknown");
        assert!(!outcome.app_started);
        assert!(!outcome.bootstrap_only);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fd3_status_ignores_a_trailing_stdout_spoof() {
        let root = std::env::temp_dir().join(format!("hapsim-run13-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // The private channel already has the terminal status; an app line
        // appended to stdout must not change any field.
        let engine = script(
            &root,
            "engine-fd3-spoof",
            r"printf 'status runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n' >&3
printf 'runtime=evil appStarted=true bootstrapOnly=false\n'
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "stub");
        assert!(!outcome.app_started);
        assert!(outcome.bootstrap_only);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn caps_a_single_event_line() {
        let root = std::env::temp_dir().join(format!("hapsim-run14-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-longline",
            r"dd if=/dev/zero bs=100000 count=1 2>/dev/null | tr '\0' a; echo",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert!(
            outcome.engine_stdout.len() < MAX_EVENT_LINE + 256,
            "a 100 KiB line grew the capture to {} bytes",
            outcome.engine_stdout.len()
        );
        assert!(outcome
            .engine_stdout
            .contains("HAPSIM-EVENT-TRUNCATED stream=stdout limit=line"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parses_failure_reason_from_fd3() {
        let root = std::env::temp_dir().join(format!("hapsim-run16-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-abc-missing",
            r"printf 'status runtime=arkvm appStarted=false bootstrapOnly=false reason=abc-missing\n' >&3
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 2);
        assert_eq!(outcome.runtime, "arkvm");
        assert!(!outcome.app_started);
        assert!(!outcome.bootstrap_only);
        assert_eq!(outcome.failure_reason.as_deref(), Some("abc-missing"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn invalid_fd3_line_is_unknown_not_a_stdout_fallback() {
        let root = std::env::temp_dir().join(format!("hapsim-run17-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // The private channel carried a line, so it is authoritative even
        // though it is invalid: the plausible event line on stdout must not
        // rescue it.
        let engine = script(
            &root,
            "engine-bad-fd3",
            r"printf 'status runtime=evil appStarted=true bootstrapOnly=true reason=spoof\n' >&3
printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n'
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "unknown");
        assert!(!outcome.app_started);
        assert!(!outcome.bootstrap_only);
        assert_eq!(outcome.failure_reason, None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn contradictory_app_started_and_bootstrap_only_is_unknown() {
        let root = std::env::temp_dir().join(format!("hapsim-run18-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-contradiction",
            r"printf 'status runtime=arkvm appStarted=true bootstrapOnly=true reason=ok\n' >&3
exit 0",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "unknown");
        assert!(!outcome.app_started);
        assert!(!outcome.bootstrap_only);
        // The engine's exit code is forwarded unchanged; runtime=unknown marks
        // the discarded status (a HAPSIM-WARN line goes to stderr).
        assert_eq!(outcome.exit_code, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parses_failure_reason_from_events_when_fd3_is_silent() {
        let root = std::env::temp_dir().join(format!("hapsim-run19-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-config-error",
            r"printf 'HAPSIM-ENGINE-START-FAILED runtime=none appStarted=false bootstrapOnly=false reason=config-error\n'
exit 2",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.runtime, "none");
        assert!(!outcome.bootstrap_only);
        assert_eq!(outcome.failure_reason.as_deref(), Some("config-error"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A tee sink that records exactly the bytes the live stream would get.
    fn capture() -> (EventStream, Arc<Mutex<Vec<u8>>>) {
        let buf = Arc::new(Mutex::new(Vec::new()));
        (EventStream::Capture(Arc::clone(&buf)), buf)
    }

    fn captured(buf: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(buf.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn tee_carries_every_event_line() {
        let root = std::env::temp_dir().join(format!("hapsim-run-tee-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(&root, "engine-two-lines", "printf 'FIRST\\nSECOND\\n'");
        let (events, tee) = capture();
        exec(plan(&root), &paths(Some(engine)), Mode::Launch, events).unwrap();
        let tee = captured(&tee);
        let lines: Vec<&str> = tee.lines().collect();
        assert_eq!(lines, ["FIRST", "SECOND"], "tee lost an event line");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tee_continues_after_the_total_cap() {
        let root = std::env::temp_dir().join(format!("hapsim-run-tee-cap-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // Flood past the 8 MiB capture cap, then emit a terminal failure and
        // exit: the terminal event must still reach the live tee even though
        // it is no longer stored in engine_stdout.
        let engine = script(
            &root,
            "engine-flood-terminal",
            r"yes '0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz' | head -n 130000
printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub\n'
exit 2",
        );
        let (events, tee) = capture();
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, events).unwrap();
        assert_eq!(outcome.exit_code, 2);
        let tee = captured(&tee);
        let terminal = tee
            .lines()
            .find(|line| line.starts_with("HAPSIM-ENGINE-START-FAILED"));
        assert!(
            terminal.is_some(),
            "the terminal event after the flood never reached the tee"
        );
        assert!(
            terminal.unwrap().ends_with("reason=runtime-stub"),
            "the terminal event was glued onto another line: {:?}",
            terminal.unwrap()
        );
        // The truncation notes are lines of their own.
        for line in tee.lines() {
            if line.starts_with("HAPSIM-EVENT-TRUNCATED") {
                assert_eq!(
                    line.matches("HAPSIM-").count(),
                    1,
                    "truncation note glued onto the next event: {line:?}"
                );
            }
        }
        assert!(
            !outcome.engine_stdout.contains("HAPSIM-ENGINE-START-FAILED"),
            "the test must prove the terminal event came from the tee, not the capture"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn over_long_line_marker_is_its_own_line() {
        let root = std::env::temp_dir().join(format!("hapsim-run-tee-line-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-longline-after",
            r"dd if=/dev/zero bs=100000 count=1 2>/dev/null | tr '\0' a; echo
printf 'AFTER\n'",
        );
        let (events, tee) = capture();
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, events).unwrap();
        assert_eq!(outcome.exit_code, 0);
        let tee = captured(&tee);
        let lines: Vec<&str> = tee.lines().collect();
        let after = lines
            .iter()
            .position(|line| *line == "AFTER")
            .expect("AFTER is missing from the tee");
        let marker = lines
            .iter()
            .position(|line| line.ends_with("[truncated: 65536 byte line limit]"))
            .expect("the truncated-line marker is missing");
        assert_eq!(
            after,
            marker + 1,
            "the event after an over-long line did not start on its own line"
        );
        assert!(
            outcome.engine_stdout.lines().any(|line| line == "AFTER"),
            "AFTER glued onto the truncated marker in the capture"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn write_path_lock_is_exclusive() {
        let root = std::env::temp_dir().join(format!("hapsim-run-lock-{}", std::process::id()));
        let dir = data_root(&root).join("run/p1-run");
        let lock = hold_lock(&dir);
        assert!(
            try_lock_instance(&dir).unwrap().is_none(),
            "a live lock must be refused on the write path"
        );
        drop(lock);
        // The flock is released with `lock`, but another test in this crate
        // may fork() a child (Command::spawn) at the same moment.  Between
        // fork and exec the child inherits every non-CLOEXEC fd, and std sets
        // O_CLOEXEC only so it takes effect at exec: during that window the
        // .lock open file description is still shared and flock remains held.
        // That is a fork/exec inheritance window, not a product lock semantic,
        // so retry briefly instead of treating the first EWOULDBLOCK as a bug.
        // (The strict check above, while we knowingly hold the lock, is the
        // product assertion and stays non-retrying.)
        let mut held = None;
        for _ in 0..200 {
            match try_lock_instance(&dir).unwrap() {
                Some(file) => {
                    held = Some(file);
                    break;
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        let held = held.expect(
            "an unlocked instance must become writable within 200 x 5 ms \
             (a fork/exec fd-inheritance window should be far shorter)",
        );
        drop(held);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn timeout_kills_the_whole_process_group() {
        let root = std::env::temp_dir().join(format!("hapsim-run-pg-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let pidfile = root.join("grandchild.pid");
        let body = format!(
            "sleep 30 &\necho $! > '{}'\nwait",
            pidfile.display()
        );
        let engine = script(&root, "engine-tree", &body);
        let mut plan = plan(&root);
        plan.timeout_ms = Some(300);
        let outcome =
            exec(plan, &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 124);
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .expect("engine did not report its grandchild pid")
            .trim()
            .parse()
            .expect("grandchild pid is not a number");
        let deadline = Instant::now() + Duration::from_secs(2);
        while process_alive(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!process_alive(pid), "grandchild {pid} survived the timeout");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Alive excludes zombies: a killed grandchild may linger as one briefly.
    fn process_alive(pid: i32) -> bool {
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            if let Some(pos) = stat.rfind(')') {
                let state = stat[pos + 1..].split_whitespace().next();
                return !matches!(state, Some("Z"));
            }
        }
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(pid, 0) == 0 }
    }

    #[test]
    fn caps_total_engine_stdout() {
        let root = std::env::temp_dir().join(format!("hapsim-run15-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-flood",
            r"yes '0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz' | head -n 130000",
        );
        let outcome =
            exec(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert!(
            outcome.engine_stdout.len() <= MAX_ENGINE_STDOUT + 256,
            "capture grew to {} bytes",
            outcome.engine_stdout.len()
        );
        assert!(outcome
            .engine_stdout
            .contains("HAPSIM-EVENT-TRUNCATED stream=stdout limit=total"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
