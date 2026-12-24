//! `hapsim run --via-emulator`: install, launch and collect evidence on a
//! running HarmonyOS emulator through `hdc` (DESIGN §19).
//!
//! This is a separate, default-off execution path.  The engine is never
//! launched: `hdc` drives the real device (preflight -> device select ->
//! install -> launch -> settle -> app-window readiness -> screenshot/UITree/
//! hilog).  The caller (the CLI) has already run [`hapsim_hap::preflight`] and
//! resolved the instance directory; this module owns everything that touches
//! the device.
//!
//! Security invariants (all enforced here, not by convention):
//! * every child process is an argv array (`std::process::Command`), never a
//!   host shell string;
//! * the one hdc remote-shell argument is built only from fixed constants and
//!   tokens that matched [`is_app_token`] (`[A-Za-z0-9_.]+`); the hilog tag is
//!   checked with [`is_hilog_tag`] (same alphabet, plus a no-leading-`-` rule)
//!   by the CLI before it enters [`EmulatorRequest`], so no user text can
//!   reach the guest shell;
//! * evidence files are `O_CREAT|O_EXCL|O_WRONLY|O_NOFOLLOW`, mode 0600, in a
//!   directory that must stay inside the instance root, owned by us, and not
//!   group/other writable;
//! * event values are sanitized with the same predicate as the engine
//!   (`native/engine/event_sanitize.c`, DESIGN §7.13).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hapsim_dscore::effective_uid;
use hapsim_install::sha256::sha256_hex;
use hapsim_profile::json::{self, Json};

use crate::{ensure_dedicated_data_root, ensure_private_dir};

/// Typed failure reasons.  The strings are the event/JSON contract.
pub const HDC_MISSING: &str = "hdc-missing";
pub const EMULATOR_NOT_RUNNING: &str = "emulator-not-running";
pub const DEVICE_AMBIGUOUS: &str = "device-ambiguous";
pub const INSTALL_FAILED: &str = "install-failed";
pub const LAUNCH_FAILED: &str = "launch-failed";
pub const COLLECT_FAILED: &str = "collect-failed";
pub const EVIDENCE_DIR_INVALID: &str = "evidence-dir-invalid";
pub const CONFIG: &str = "config";

const EXIT_CONFIG: u8 = 2;
const EXIT_RUN: u8 = 1;

/// Fixed guest paths: no user text ever appears in a remote-shell argument.
const GUEST_PNG: &str = "/data/local/tmp/hapsim-emu.png";
const GUEST_UITREE: &str = "/data/local/tmp/hapsim-emu.json";
/// Probe file for the post-launch readiness wait; never evidence.
const GUEST_READY: &str = "/data/local/tmp/hapsim-emu-ready.json";
const EVIDENCE_SCREENSHOT: &str = "screenshot.png";
const EVIDENCE_UITREE: &str = "uitree.json";
const EVIDENCE_HILOG: &str = "hilog.txt";

/// Default hilog tag: the O4 demo's tag, kept for compatibility.  `--hilog-tag`
/// overrides it for apps that log under their own tag.
pub const DEFAULT_HILOG_TAG: &str = "HAPSIM_O4";

/// Per-command bound when `--timeout` is absent.  Matches the O4 scripts'
/// `O4_HDC_TIMEOUT`.
const DEFAULT_HDC_TIMEOUT_MS: u64 = 120_000;
/// Fixed settle after a successful launch before the first collection.
/// Overridable with `HAPSIM_EMU_SETTLE_MS` (bounded by `--timeout`), so the
/// fake-hdc gate does not pay three seconds per case.
const DEFAULT_SETTLE_MS: u64 = 3_000;
/// Upper bound on the readiness wait after launch.  Evidence is only taken
/// once `uitest dumpLayout` reports the target bundle, so a slow second start
/// cannot silently capture the launcher.  Overridable with
/// `HAPSIM_EMU_READY_MS` for the fake-hdc gate.
const DEFAULT_READY_MS: u64 = 15_000;
const READY_POLL_MS: u64 = 500;
/// `aa start` can exit 0 without starting the ability when it races the
/// asynchronous force-stop right after boot.  Retry that symptom at most
/// three times; a non-zero exit is never retried.
const LAUNCH_ATTEMPTS: u32 = 3;
const LAUNCH_RETRY_MS: u64 = 500;

/// Linux `O_NOFOLLOW`; `O_EXCL` already refuses to follow a symlink at the
/// final component, and this makes the intent explicit.
#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(not(target_os = "linux"))]
const O_NOFOLLOW: i32 = 0;

/// Everything the emulator path needs, already validated by the CLI.
#[derive(Debug, Clone)]
pub struct EmulatorRequest {
    pub hap: PathBuf,
    pub bundle: String,
    pub module: String,
    pub ability: String,
    pub device_id: Option<String>,
    pub emulator_dir: PathBuf,
    pub hdc: Option<PathBuf>,
    /// Validated by the CLI with [`is_hilog_tag`] before it enters this
    /// request; the only user token in the hilog remote-shell argument.
    pub hilog_tag: String,
    pub evidence_dir: Option<PathBuf>,
    pub data_root: PathBuf,
    pub instance_dir: PathBuf,
    pub timeout_ms: Option<u64>,
}

/// Evidence files in `screenshot,uitree,hilog` order.
type EvidenceSet = Vec<(&'static str, EvidenceFile)>;

/// One collected evidence file.  `path` is absolute.
#[derive(Debug, Clone)]
pub struct EvidenceFile {
    pub path: PathBuf,
    pub sha256: String,
}

/// The single stdout document and the process exit code.
#[derive(Debug, Clone)]
pub struct EmulatorReport {
    pub hap: PathBuf,
    pub hap_sha256: String,
    pub bundle: String,
    pub module: String,
    pub ability: String,
    pub device: Option<String>,
    pub evidence_dir: PathBuf,
    /// In `files=screenshot,uitree,hilog` order on success; empty otherwise.
    pub evidence: EvidenceSet,
    pub hilog_lines: usize,
    /// The tag used for the hilog capture (`HAPSIM_O4` unless overridden), so
    /// the default and an explicit value are distinguishable in the document.
    /// Kept even when collection fails.
    pub hilog_tag: String,
    pub app_started: bool,
    pub exit_code: u8,
    pub failure_reason: Option<&'static str>,
    pub failure_detail: String,
}

impl EmulatorReport {
    pub fn to_json(&self) -> Json {
        let mut root = BTreeMap::new();
        root.insert("schemaVersion".to_string(), Json::Num(1.0));
        root.insert("viaEmulator".to_string(), Json::Bool(true));
        root.insert("bundle".to_string(), Json::Str(self.bundle.clone()));
        root.insert("module".to_string(), Json::Str(self.module.clone()));
        root.insert("ability".to_string(), Json::Str(self.ability.clone()));
        root.insert("hap".to_string(), Json::Str(self.hap.display().to_string()));
        root.insert("hapSha256".to_string(), Json::Str(self.hap_sha256.clone()));
        root.insert(
            "device".to_string(),
            self.device.clone().map(Json::Str).unwrap_or(Json::Null),
        );
        root.insert(
            "evidenceDir".to_string(),
            Json::Str(self.evidence_dir.display().to_string()),
        );
        let mut evidence = BTreeMap::new();
        for (name, file) in &self.evidence {
            let mut entry = BTreeMap::new();
            entry.insert(
                "path".to_string(),
                Json::Str(file.path.display().to_string()),
            );
            entry.insert("sha256".to_string(), Json::Str(file.sha256.clone()));
            evidence.insert(name.to_string(), Json::Obj(entry));
        }
        root.insert("evidence".to_string(), Json::Obj(evidence));
        root.insert("hilogLines".to_string(), Json::Num(self.hilog_lines as f64));
        root.insert("hilogTag".to_string(), Json::Str(self.hilog_tag.clone()));
        root.insert("appStarted".to_string(), Json::Bool(self.app_started));
        root.insert("exitCode".to_string(), Json::Num(self.exit_code as f64));
        if let Some(reason) = self.failure_reason {
            root.insert("failureReason".to_string(), Json::Str(reason.to_string()));
            root.insert(
                "failureDetail".to_string(),
                Json::Str(self.failure_detail.clone()),
            );
        }
        Json::Obj(root)
    }
}

#[derive(Debug)]
struct Failure {
    reason: &'static str,
    detail: String,
    exit: u8,
}

impl Failure {
    fn config(reason: &'static str, detail: impl Into<String>) -> Failure {
        Failure {
            reason,
            detail: detail.into(),
            exit: EXIT_CONFIG,
        }
    }

    fn run(reason: &'static str, detail: impl Into<String>) -> Failure {
        Failure {
            reason,
            detail: detail.into(),
            exit: EXIT_RUN,
        }
    }
}

/// Run the whole emulator path.  Events go to stderr as they happen; the
/// returned report is the only thing the caller prints to stdout.
pub fn run(request: &EmulatorRequest) -> EmulatorReport {
    let hap = absolutize(&request.hap);
    let mut report = EmulatorReport {
        hap,
        hap_sha256: String::new(),
        bundle: request.bundle.clone(),
        module: request.module.clone(),
        ability: request.ability.clone(),
        device: None,
        evidence_dir: PathBuf::new(),
        evidence: Vec::new(),
        hilog_lines: 0,
        hilog_tag: request.hilog_tag.clone(),
        app_started: false,
        exit_code: 0,
        failure_reason: None,
        failure_detail: String::new(),
    };
    match run_inner(request, &mut report) {
        Ok(()) => {
            report.app_started = true;
            report.exit_code = 0;
        }
        Err(failure) => {
            eprintln!(
                "HAPSIM-EMU-FAIL reason={} detail={}",
                failure.reason,
                sanitize_event_value(&failure.detail)
            );
            report.failure_reason = Some(failure.reason);
            report.failure_detail = failure.detail;
            report.exit_code = failure.exit;
            report.app_started = false;
            report.evidence.clear();
            report.hilog_lines = 0;
        }
    }
    report
}

fn run_inner(request: &EmulatorRequest, report: &mut EmulatorReport) -> Result<(), Failure> {
    // Hash the HAP first: preflight already accepted it, and every document
    // we emit on a later failure then still identifies exactly what was run.
    let hap_bytes = fs::read(&report.hap)
        .map_err(|err| Failure::config(CONFIG, format!("cannot read HAP: {err}")))?;
    report.hap_sha256 = sha256_hex(&hap_bytes);

    // The data root/instance contract is the same one `run` enforces; nothing
    // is written before it passes.
    ensure_dedicated_data_root(&request.data_root)
        .map_err(|err| Failure::config(CONFIG, format!("data root: {err}")))?;
    ensure_private_dir(&request.instance_dir)
        .map_err(|err| Failure::config(CONFIG, format!("instance dir: {err}")))?;

    let evidence_dir =
        resolve_evidence_dir(&request.instance_dir, request.evidence_dir.as_deref())?;
    prepare_evidence_dir(&request.instance_dir, &evidence_dir)?;
    report.evidence_dir = evidence_dir.clone();

    let hdc = resolve_hdc(request.hdc.as_deref(), &request.emulator_dir)?;
    let timeout = command_timeout(request.timeout_ms);

    let device = select_device(&hdc, request.device_id.as_deref(), timeout)?;
    eprintln!(
        "HAPSIM-EMU-START hap={} device={}",
        sanitize_event_value(&report.hap.display().to_string()),
        sanitize_event_value(&device)
    );
    report.device = Some(device.clone());

    install(&hdc, &device, &report.hap, timeout)?;
    eprintln!(
        "HAPSIM-EMU-INSTALL ok device={}",
        sanitize_event_value(&device)
    );

    launch(&hdc, &device, &request.bundle, &request.ability, timeout)?;
    eprintln!(
        "HAPSIM-EMU-LAUNCH ok device={} bundle={} ability={}",
        sanitize_event_value(&device),
        sanitize_event_value(&request.bundle),
        sanitize_event_value(&request.ability)
    );

    settle(request.timeout_ms);
    wait_for_app(&hdc, &device, &request.bundle, timeout, request.timeout_ms)?;

    let (evidence, hilog_lines) = collect(
        &hdc,
        &device,
        &request.bundle,
        &request.hilog_tag,
        &evidence_dir,
        timeout,
    )?;
    report.evidence = evidence;
    report.hilog_lines = hilog_lines;
    eprintln!(
        "HAPSIM-EMU-COLLECT ok dir={} files=screenshot,uitree,hilog",
        sanitize_event_value(&evidence_dir.display().to_string())
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// hdc resolution

/// `--hdc`, then `$HAPSIM_HDC`, then the SDK path under `--emulator-dir`,
/// then `hdc` on PATH.  A set-but-unusable source fails closed; it never
/// silently falls through to the next one.
fn resolve_hdc(explicit: Option<&Path>, emulator_dir: &Path) -> Result<PathBuf, Failure> {
    if let Some(path) = explicit {
        return executable_path(path).ok_or_else(|| {
            Failure::config(
                HDC_MISSING,
                format!("--hdc {} is not an executable regular file", path.display()),
            )
        });
    }
    if let Some(value) = env::var_os("HAPSIM_HDC") {
        if !value.is_empty() {
            let path = PathBuf::from(value);
            return executable_path(&path).ok_or_else(|| {
                Failure::config(
                    HDC_MISSING,
                    format!(
                        "HAPSIM_HDC {} is not an executable regular file",
                        path.display()
                    ),
                )
            });
        }
    }
    let derived = emulator_dir
        .join("..")
        .join("command-line-tools")
        .join("sdk")
        .join("default")
        .join("openharmony")
        .join("toolchains")
        .join("hdc");
    if let Some(path) = executable_path(&derived) {
        return Ok(path);
    }
    if let Some(path) = path_lookup("hdc") {
        return Ok(path);
    }
    Err(Failure::config(
        HDC_MISSING,
        "no executable hdc (pass --hdc or set HAPSIM_HDC)",
    ))
}

/// Absolute, executable, regular file.  Relative paths resolve against the
/// current directory, as any CLI path does.
fn executable_path(path: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return None;
    }
    Some(absolutize(path))
}

fn path_lookup(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if let Some(found) = executable_path(&candidate) {
            return Some(found);
        }
    }
    None
}

fn command_timeout(timeout_ms: Option<u64>) -> Duration {
    Duration::from_millis(timeout_ms.unwrap_or(DEFAULT_HDC_TIMEOUT_MS).max(1))
}

fn settle(timeout_ms: Option<u64>) {
    let mut ms = env::var("HAPSIM_EMU_SETTLE_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_SETTLE_MS);
    if let Some(limit) = timeout_ms {
        ms = ms.min(limit);
    }
    if ms == 0 {
        return;
    }
    // Sleep in short slices so a signal-heavy environment still observes it.
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

/// Wait (bounded) until the target app owns a window before collecting
/// evidence.  `aa start` can return before the window is mapped — most often
/// on a re-install, where the package manager is still tearing down the old
/// process — and dumping too early records the launcher instead of the app.
///
/// The probe is one remote-shell call built only from fixed constants and the
/// already-validated bundle token; it writes a fixed guest path and echoes it
/// back, so no evidence file is created and nothing user-controlled reaches
/// the guest shell.
fn wait_for_app(
    hdc: &Path,
    device: &str,
    bundle: &str,
    timeout: Duration,
    timeout_ms: Option<u64>,
) -> Result<(), Failure> {
    let mut ms = env::var("HAPSIM_EMU_READY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_READY_MS);
    if let Some(limit) = timeout_ms {
        ms = ms.min(limit);
    }
    let deadline = Instant::now() + Duration::from_millis(ms);
    // Drop any stale probe file from an earlier run first: `cat` must never
    // report readiness from a tree that predates this launch.
    let _ = hdc_shell(hdc, device, &format!("rm -f {GUEST_READY}"), timeout);
    let result = loop {
        let command = ready_command(bundle);
        let out = hdc_shell(hdc, device, &command, timeout);
        if out.spawn_error.is_some() {
            break Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
        }
        let text = out.text();
        if !out.timed_out
            && out.ok
            && text.contains("DumpLayout saved to")
            && ready_dump_is_populated(&text)
        {
            break Ok(());
        }
        if Instant::now() >= deadline {
            break Err(Failure::run(
                COLLECT_FAILED,
                format!("app window for {bundle} not ready after {ms} ms"),
            ));
        }
        std::thread::sleep(Duration::from_millis(READY_POLL_MS));
    };
    let _ = hdc_shell(hdc, device, &format!("rm -f {GUEST_READY}"), timeout);
    result
}

// ---------------------------------------------------------------------------
// device selection

/// Parse `hdc list targets` output exactly as O4's `o4_hdc_target` does:
/// drop empty lines, `[Empty]`, and every bracketed banner.  Nothing else is
/// normalized, and an unknown line is a target (never silently dropped).
pub fn parse_targets(text: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("[Empty]") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            continue;
        }
        targets.push(line.to_string());
    }
    targets
}

fn select_device(hdc: &Path, wanted: Option<&str>, timeout: Duration) -> Result<String, Failure> {
    let out = run_command(hdc, &["list".to_string(), "targets".to_string()], timeout);
    if let Some(err) = out.spawn_error {
        return Err(Failure::config(
            HDC_MISSING,
            format!("cannot execute hdc: {err}"),
        ));
    }
    let text = out.text();
    let targets = parse_targets(&text);
    match wanted {
        Some(id) => {
            if targets.is_empty() {
                Err(Failure::run(
                    EMULATOR_NOT_RUNNING,
                    "hdc has no connected target",
                ))
            } else if targets.iter().any(|target| target == id) {
                Ok(id.to_string())
            } else {
                Err(Failure::run(
                    DEVICE_AMBIGUOUS,
                    format!("--device-id '{id}' is not one of the connected targets"),
                ))
            }
        }
        None => match targets.len() {
            0 => Err(Failure::run(
                EMULATOR_NOT_RUNNING,
                "hdc has no connected target",
            )),
            1 => Ok(targets.into_iter().next().unwrap()),
            n => Err(Failure::run(
                DEVICE_AMBIGUOUS,
                format!("hdc has {n} targets; pass --device-id"),
            )),
        },
    }
}

// ---------------------------------------------------------------------------
// install / launch

fn install(hdc: &Path, device: &str, hap: &Path, timeout: Duration) -> Result<(), Failure> {
    let args = vec![
        "-t".to_string(),
        device.to_string(),
        "install".to_string(),
        "-r".to_string(),
        hap.display().to_string(),
    ];
    let out = run_command(hdc, &args, timeout);
    if out.spawn_error.is_some() {
        return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
    }
    let text = out.text().to_lowercase();
    if out.timed_out || !out.ok || !text.contains("install bundle successfully") {
        return Err(Failure::run(
            INSTALL_FAILED,
            format!(
                "hdc install rc={}{}",
                out.exit_label(),
                if out.timed_out { " (timeout)" } else { "" }
            ),
        ));
    }
    Ok(())
}

fn launch(
    hdc: &Path,
    device: &str,
    bundle: &str,
    ability: &str,
    timeout: Duration,
) -> Result<(), Failure> {
    // Cold start: `install -r` may still be tearing down a running instance
    // when `aa start` arrives, which can lose the start request and leave no
    // window.  Stop the target first (best effort; a missing app or an older
    // `aa` is not a launch failure) so the start below always creates a fresh
    // window.
    let _ = hdc_shell(hdc, device, &force_stop_command(bundle), timeout);
    // The single remote-shell argument is built only from validated tokens.
    let command = start_command(ability, bundle);
    let mut attempt = 0;
    loop {
        attempt += 1;
        let out = hdc_shell(hdc, device, &command, timeout);
        if out.spawn_error.is_some() {
            return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
        }
        let text = out.text().to_lowercase();
        if !out.timed_out && out.ok && text.contains("start ability successfully") {
            return Ok(());
        }
        // A non-zero exit or a timeout is a hard failure.  rc=0 *without* the
        // success marker is `aa`'s asynchronous stop/start race right after
        // boot (the request is dropped but the command still exits 0), so
        // retry that symptom briefly before declaring launch-failed.
        if out.timed_out || !out.ok || attempt >= LAUNCH_ATTEMPTS {
            return Err(Failure::run(
                LAUNCH_FAILED,
                format!(
                    "aa start rc={}{} attempts={attempt}",
                    out.exit_label(),
                    if out.timed_out { " (timeout)" } else { "" }
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(LAUNCH_RETRY_MS));
    }
}

// Remote-shell arguments: fixed constants plus already-validated tokens only.
fn force_stop_command(bundle: &str) -> String {
    format!("aa force-stop {bundle}")
}

fn start_command(ability: &str, bundle: &str) -> String {
    format!("aa start -a {ability} -b {bundle}")
}

fn ready_command(bundle: &str) -> String {
    format!("uitest dumpLayout -p {GUEST_READY} -b {bundle} -m false; cat {GUEST_READY}")
}

/// Decide whether a readiness probe's output describes a real app window.
///
/// The probe prints `DumpLayout saved to:...` and then the JSON file.  The
/// shape `uitest` actually emits is a hollow top-level node
/// (`attributes.type == ""`) whose first child is the typed `root`; a window
/// that exists therefore has at least one node with a non-empty
/// `attributes.type` *anywhere* in the tree, while no matching window yields
/// only the hollow shell.  We deliberately do **not** look for the bundle
/// string: `uitest dumpLayout -b` happens to echo it in
/// `attributes.bundleName`, but that is a framework implementation detail, so
/// the predicate keys off "the window is populated" instead.
///
/// The slice runs to the last `}` because [`CmdOutput::text`] appends stderr
/// after stdout: a trailing warning line must not turn a good dump into "not
/// ready" (which would only cost the 15 s timeout).
fn ready_dump_is_populated(text: &str) -> bool {
    let Some(saved) = text.find("DumpLayout saved to") else {
        return false;
    };
    let rest = &text[saved..];
    let (Some(start), Some(end)) = (rest.find('{'), rest.rfind('}')) else {
        return false;
    };
    if end < start {
        return false;
    }
    match json::parse(&rest[start..=end]) {
        Ok(tree) => tree_has_typed_node(&tree),
        Err(_) => false,
    }
}

fn tree_has_typed_node(node: &Json) -> bool {
    let typed = node
        .get("attributes")
        .and_then(|attributes| attributes.get("type"))
        .and_then(Json::as_str)
        .is_some_and(|kind| !kind.is_empty());
    if typed {
        return true;
    }
    if let Some(Json::Arr(children)) = node.get("children") {
        return children.iter().any(tree_has_typed_node);
    }
    false
}

// ---------------------------------------------------------------------------
// evidence

fn collect(
    hdc: &Path,
    device: &str,
    bundle: &str,
    hilog_tag: &str,
    evidence_dir: &Path,
    timeout: Duration,
) -> Result<(EvidenceSet, usize), Failure> {
    let mut created: Vec<PathBuf> = Vec::new();
    let result = collect_files(
        hdc,
        device,
        bundle,
        hilog_tag,
        evidence_dir,
        timeout,
        &mut created,
    );
    // Best-effort guest cleanup in both branches.
    let _ = hdc_shell(
        hdc,
        device,
        &format!("rm -f {GUEST_PNG} {GUEST_UITREE}"),
        timeout,
    );
    match result {
        Ok(value) => Ok(value),
        Err(failure) => {
            // All-or-nothing: a failed run leaves no claimed-good file.
            for path in created {
                let _ = fs::remove_file(path);
            }
            Err(failure)
        }
    }
}

fn collect_files(
    hdc: &Path,
    device: &str,
    bundle: &str,
    hilog_tag: &str,
    evidence_dir: &Path,
    timeout: Duration,
    created: &mut Vec<PathBuf>,
) -> Result<(EvidenceSet, usize), Failure> {
    // 1) screenshot
    let shot_path = reserve_file(evidence_dir, EVIDENCE_SCREENSHOT)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("screenshot: {err}")))?;
    created.push(shot_path.clone());
    let shot = hdc_shell(
        hdc,
        device,
        &format!("snapshot_display -i 0 -f {GUEST_PNG} -t png"),
        timeout,
    );
    if shot.spawn_error.is_some() {
        return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
    }
    if shot.timed_out
        || !shot.ok
        || !shot
            .text()
            .to_lowercase()
            .contains("success: snapshot display")
    {
        return Err(Failure::run(
            COLLECT_FAILED,
            format!("snapshot_display rc={}", shot.exit_label()),
        ));
    }
    let recv = hdc_recv(hdc, device, GUEST_PNG, &shot_path, timeout);
    if recv.spawn_error.is_some() {
        return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
    }
    if recv.timed_out || !recv.ok {
        return Err(Failure::run(
            COLLECT_FAILED,
            format!("file recv screenshot rc={}", recv.exit_label()),
        ));
    }
    let shot_bytes = read_evidence(&shot_path)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("screenshot: {err}")))?;
    if !shot_bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(Failure::run(
            COLLECT_FAILED,
            "screenshot is not a PNG".to_string(),
        ));
    }
    let shot_file = EvidenceFile {
        path: shot_path,
        sha256: sha256_hex(&shot_bytes),
    };

    // 2) UITree
    let tree_path = reserve_file(evidence_dir, EVIDENCE_UITREE)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("uitree: {err}")))?;
    created.push(tree_path.clone());
    let dump = hdc_shell(
        hdc,
        device,
        &format!("uitest dumpLayout -p {GUEST_UITREE} -b {bundle} -m false"),
        timeout,
    );
    if dump.spawn_error.is_some() {
        return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
    }
    if dump.timed_out || !dump.ok || !dump.text().contains("DumpLayout saved to") {
        return Err(Failure::run(
            COLLECT_FAILED,
            format!("uitest dumpLayout rc={}", dump.exit_label()),
        ));
    }
    let recv = hdc_recv(hdc, device, GUEST_UITREE, &tree_path, timeout);
    if recv.spawn_error.is_some() {
        return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
    }
    if recv.timed_out || !recv.ok {
        return Err(Failure::run(
            COLLECT_FAILED,
            format!("file recv uitree rc={}", recv.exit_label()),
        ));
    }
    let tree_bytes = read_evidence(&tree_path)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("uitree: {err}")))?;
    let tree_text = std::str::from_utf8(&tree_bytes)
        .map_err(|_| Failure::run(COLLECT_FAILED, "uitree is not UTF-8".to_string()))?;
    json::parse(tree_text)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("uitree JSON invalid: {err}")))?;
    let tree_file = EvidenceFile {
        path: tree_path,
        sha256: sha256_hex(&tree_bytes),
    };

    // 3) hilog (empty is allowed and recorded)
    let log = hdc_shell(hdc, device, &hilog_command(hilog_tag), timeout);
    if log.spawn_error.is_some() {
        return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
    }
    if log.timed_out || !log.ok {
        return Err(Failure::run(
            COLLECT_FAILED,
            format!("hilog rc={}", log.exit_label()),
        ));
    }
    let mut log_bytes = log.stdout.clone();
    if !log.stderr.is_empty() {
        log_bytes.extend_from_slice(&log.stderr);
    }
    let log_path = reserve_file(evidence_dir, EVIDENCE_HILOG)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("hilog: {err}")))?;
    created.push(log_path.clone());
    write_file_no_follow(&log_path, &log_bytes)
        .map_err(|err| Failure::run(COLLECT_FAILED, format!("hilog: {err}")))?;
    let hilog_lines = String::from_utf8_lossy(&log_bytes).lines().count();
    let log_file = EvidenceFile {
        path: log_path,
        sha256: sha256_hex(&log_bytes),
    };

    Ok((
        vec![
            ("screenshot", shot_file),
            ("uitree", tree_file),
            ("hilog", log_file),
        ],
        hilog_lines,
    ))
}

/// `hilog -x -T <tag>`: the tag is the only variable token (the CLI checks it
/// with [`is_hilog_tag`]), and the whole string is still one argv element.
fn hilog_command(tag: &str) -> String {
    format!("hilog -x -T {tag}")
}

fn hdc_shell(hdc: &Path, device: &str, command: &str, timeout: Duration) -> CmdOutput {
    run_command(
        hdc,
        &[
            "-t".to_string(),
            device.to_string(),
            "shell".to_string(),
            command.to_string(),
        ],
        timeout,
    )
}

fn hdc_recv(hdc: &Path, device: &str, guest: &str, local: &Path, timeout: Duration) -> CmdOutput {
    run_command(
        hdc,
        &[
            "-t".to_string(),
            device.to_string(),
            "file".to_string(),
            "recv".to_string(),
            guest.to_string(),
            local.display().to_string(),
        ],
        timeout,
    )
}

fn reserve_file(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let path = dir.join(name);
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(&path)?;
    drop(file);
    Ok(path)
}

fn write_file_no_follow(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)?;
    file.write_all(bytes)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// Re-open no-follow, verify it is still our regular file, and read it.
fn read_evidence(path: &Path) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    if let Some(uid) = effective_uid() {
        if meta.uid() != uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "not owned by this user",
            ));
        }
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes.is_empty() {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "empty file"));
    }
    Ok(bytes)
}

fn resolve_evidence_dir(instance_dir: &Path, requested: Option<&Path>) -> Result<PathBuf, Failure> {
    let instance_dir = absolutize(instance_dir);
    let raw = match requested {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => instance_dir.join(path),
        None => instance_dir.join("evidence"),
    };
    let normalized = lexical_normalize(&raw);
    if !normalized.starts_with(&instance_dir) {
        return Err(Failure::config(
            EVIDENCE_DIR_INVALID,
            format!(
                "{} is outside the instance root {}",
                normalized.display(),
                instance_dir.display()
            ),
        ));
    }
    Ok(normalized)
}

/// Walk from the instance root to `dir`, creating missing components 0700 and
/// refusing anything that is not a private real directory owned by us.
fn prepare_evidence_dir(instance_dir: &Path, dir: &Path) -> Result<(), Failure> {
    let instance_dir = absolutize(instance_dir);
    let dir = absolutize(dir);
    let relative = dir.strip_prefix(&instance_dir).map_err(|_| {
        Failure::config(
            EVIDENCE_DIR_INVALID,
            format!("{} is outside the instance root", dir.display()),
        )
    })?;
    let mut current = instance_dir;
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(Failure::config(
                EVIDENCE_DIR_INVALID,
                format!("{} is not a normal path", dir.display()),
            ));
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(meta) => check_private_dir(&current, &meta)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let mut builder = fs::DirBuilder::new();
                builder.mode(0o700);
                builder.create(&current).map_err(|err| {
                    Failure::config(
                        EVIDENCE_DIR_INVALID,
                        format!("cannot create {}: {err}", current.display()),
                    )
                })?;
                let meta = fs::symlink_metadata(&current).map_err(|err| {
                    Failure::config(
                        EVIDENCE_DIR_INVALID,
                        format!("cannot stat {}: {err}", current.display()),
                    )
                })?;
                check_private_dir(&current, &meta)?;
            }
            Err(err) => {
                return Err(Failure::config(
                    EVIDENCE_DIR_INVALID,
                    format!("cannot stat {}: {err}", current.display()),
                ))
            }
        }
    }
    // A previous run's files must not be overwritten (O_EXCL) or mistaken for
    // this run's evidence; fail before installing anything.
    for name in [EVIDENCE_SCREENSHOT, EVIDENCE_UITREE, EVIDENCE_HILOG] {
        let path = dir.join(name);
        if fs::symlink_metadata(&path).is_ok() {
            return Err(Failure::config(
                EVIDENCE_DIR_INVALID,
                format!(
                    "{} already exists (use a fresh evidence dir)",
                    path.display()
                ),
            ));
        }
    }
    Ok(())
}

fn check_private_dir(path: &Path, meta: &fs::Metadata) -> Result<(), Failure> {
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(Failure::config(
            EVIDENCE_DIR_INVALID,
            format!("{} is not a real directory", path.display()),
        ));
    }
    let uid = effective_uid().ok_or_else(|| {
        Failure::config(
            EVIDENCE_DIR_INVALID,
            format!("cannot determine the effective uid for {}", path.display()),
        )
    })?;
    if meta.uid() != uid {
        return Err(Failure::config(
            EVIDENCE_DIR_INVALID,
            format!("{} is not owned by this user", path.display()),
        ));
    }
    if meta.permissions().mode() & 0o022 != 0 {
        return Err(Failure::config(
            EVIDENCE_DIR_INVALID,
            format!("{} is group/other writable", path.display()),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// process execution (argv only, bounded)

struct CmdOutput {
    ok: bool,
    timed_out: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    spawn_error: Option<io::Error>,
    code: Option<i32>,
}

impl CmdOutput {
    fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.stdout).into_owned();
        if !self.stderr.is_empty() {
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&self.stderr));
        }
        text
    }

    fn exit_label(&self) -> String {
        match self.code {
            Some(code) => code.to_string(),
            None => "?".to_string(),
        }
    }
}

fn run_command(program: &Path, args: &[String], timeout: Duration) -> CmdOutput {
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            return CmdOutput {
                ok: false,
                timed_out: false,
                stdout: Vec::new(),
                stderr: Vec::new(),
                spawn_error: Some(err),
                code: None,
            }
        }
    };
    let out_reader = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let err_reader = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let status = child.wait().ok();
                    timed_out = true;
                    break status;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let status = child.wait().ok();
                break status;
            }
        }
    };
    let stdout = out_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = err_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let ok = !timed_out && status.is_some_and(|status| status.success());
    CmdOutput {
        ok,
        timed_out,
        stdout,
        stderr,
        spawn_error: None,
        code: status.and_then(|status| status.code()),
    }
}

// ---------------------------------------------------------------------------
// path and token helpers

/// Absolute path without resolving symlinks (`..` is clamped at the root).
pub fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        lexical_normalize(path)
    } else {
        match env::current_dir() {
            Ok(cwd) => lexical_normalize(&cwd.join(path)),
            Err(_) => lexical_normalize(path),
        }
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // Never walk above the root; the containment check then sees
                // the real (clamped) location instead of a `..` escape.
                let _ = out.pop();
            }
            Component::Normal(name) => out.push(name),
        }
    }
    out
}

/// `^[A-Za-z0-9_.]+$`: every token that can appear inside the one remote-shell
/// argument (bundle, module, ability).
pub fn is_app_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

/// `^[A-Za-z0-9_.:-]+$`: an hdc target id.
pub fn is_device_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// `^[A-Za-z0-9_.-]+$` with no leading `-`: a hilog tag.  It travels inside
/// the one remote-shell argument, so it gets its own alphabet (tags commonly
/// contain `-`) and an empty tag is invalid.  A leading `-` is refused because
/// the guest's hilog parses `-r`/`-x`/`--help` as its own options, which would
/// capture the wrong content rather than a log for that tag.
pub fn is_hilog_tag(value: &str) -> bool {
    let Some(first) = value.as_bytes().first() else {
        return false;
    };
    *first != b'-'
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Mirror of `hapsim_sanitize_event_value` (native/engine/event_sanitize.c):
/// drop C0/C1/U+2028/U+2029, replace every code unit outside
/// `[A-Za-z0-9._:@/+\-]` with `_`, and cap at 64 UTF-16 code units plus `...`.
/// The cap counts UTF-16 units, so a non-BMP character is two `_`.
pub fn sanitize_event_value(input: &str) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    let mut truncated = false;
    for c in input.chars() {
        let cp = c as u32;
        if cp <= 0x1f || (0x7f..=0x9f).contains(&cp) || cp == 0x2028 || cp == 0x2029 {
            continue;
        }
        let need = if cp > 0xffff { 2 } else { 1 };
        if units + need > 64 {
            truncated = true;
            break;
        }
        let safe = cp < 0x80
            && (c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '@' | '/' | '+' | '-'));
        if safe {
            out.push(c);
        } else {
            for _ in 0..need {
                out.push('_');
            }
        }
        units += need;
    }
    if truncated {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_removes_injection_material() {
        // A space is unsafe (-> `_`); a newline is a control (dropped).
        assert_eq!(sanitize_event_value("a b\nc"), "a_bc");
        assert_eq!(
            sanitize_event_value("x=1 appStarted=true"),
            "x_1_appStarted_true"
        );
        assert_eq!(sanitize_event_value("$(`id`);rm -rf /"), "___id___rm_-rf_/");
        // CR/LF/ESC/TAB never reach a second line.
        assert_eq!(sanitize_event_value("a\r\n\tb\x1bc"), "abc");
        // Non-BMP is two UTF-16 units and never safe.
        assert_eq!(sanitize_event_value("😀"), "__");
        // 64-unit cap plus the marker.
        let long = "a".repeat(100);
        assert_eq!(
            sanitize_event_value(&long),
            format!("{}...", "a".repeat(64))
        );
    }

    #[test]
    fn sanitized_lines_have_one_value_token() {
        let hostile = "dev 1\nappStarted=true";
        let line = format!(
            "HAPSIM-EMU-INSTALL ok device={}",
            sanitize_event_value(hostile)
        );
        assert!(!line.contains('\n'));
        assert_eq!(line.split(' ').count(), 3);
    }

    #[test]
    fn app_and_device_tokens_are_strict() {
        for good in ["com.example.app", "EntryAbility", "entry_1", "a.b"] {
            assert!(is_app_token(good), "{good}");
        }
        for bad in ["", "com/example", "a b", "a;id", "$(id)", "a-b"] {
            assert!(!is_app_token(bad), "{bad}");
        }
        assert!(is_device_token("127.0.0.1:5555"));
        assert!(is_device_token("emulator-5556"));
        for bad in ["", "a b", "a;b", "$(id)", "a/b"] {
            assert!(!is_device_token(bad), "{bad}");
        }
    }

    #[test]
    fn hilog_tags_are_tokens_and_reach_only_one_argument() {
        for good in ["HAPSIM_O4", "HAPSIM_P6", "a-b.c_1", "A0f001"] {
            assert!(is_hilog_tag(good), "{good}");
        }
        for bad in [
            "", "a b", "a;id", "$(id)", "a\"b", "a'b", "a`id`", "a\nb", "-r", "-x", "--help",
        ] {
            assert!(!is_hilog_tag(bad), "{bad:?}");
        }
        assert_eq!(hilog_command("HAPSIM_O4"), "hilog -x -T HAPSIM_O4");
        assert_eq!(hilog_command("HAPSIM_P6"), "hilog -x -T HAPSIM_P6");
    }

    #[test]
    fn targets_skip_empty_and_banners() {
        let text = "[Empty]\n";
        assert!(parse_targets(text).is_empty());
        let text = "[Info]\r\n127.0.0.1:5555\r\n\r\n";
        assert_eq!(parse_targets(text), vec!["127.0.0.1:5555"]);
        let text = "a\nb\n";
        assert_eq!(parse_targets(text), vec!["a", "b"]);
    }

    #[test]
    fn evidence_dir_must_stay_inside_the_instance_root() {
        let root = Path::new("/tmp/hapsim-emu-root/data/run/inst");
        assert_eq!(
            resolve_evidence_dir(root, None).unwrap(),
            PathBuf::from("/tmp/hapsim-emu-root/data/run/inst/evidence")
        );
        assert_eq!(
            resolve_evidence_dir(root, Some(Path::new("sub/dir"))).unwrap(),
            PathBuf::from("/tmp/hapsim-emu-root/data/run/inst/sub/dir")
        );
        for escape in ["../x", "../../x", "a/../../x", "/tmp/outside"] {
            let err = resolve_evidence_dir(root, Some(Path::new(escape))).unwrap_err();
            assert_eq!(err.reason, EVIDENCE_DIR_INVALID, "{escape}");
            assert_eq!(err.exit, EXIT_CONFIG);
        }
    }

    #[test]
    fn lexical_normalization_clamps_at_the_root() {
        assert_eq!(
            lexical_normalize(Path::new("/a/b/../c/./d")),
            PathBuf::from("/a/c/d")
        );
        assert_eq!(
            lexical_normalize(Path::new("/../../x")),
            PathBuf::from("/x")
        );
    }

    #[test]
    fn report_json_has_the_agent_contract() {
        let report = EmulatorReport {
            hap: PathBuf::from("/x/app.hap"),
            hap_sha256: "abc".to_string(),
            bundle: "com.example.app".to_string(),
            module: "entry".to_string(),
            ability: "EntryAbility".to_string(),
            device: Some("127.0.0.1:5555".to_string()),
            evidence_dir: PathBuf::from("/x/evidence"),
            evidence: vec![(
                "screenshot",
                EvidenceFile {
                    path: PathBuf::from("/x/evidence/screenshot.png"),
                    sha256: "def".to_string(),
                },
            )],
            hilog_lines: 3,
            hilog_tag: "HAPSIM_O4".to_string(),
            app_started: true,
            exit_code: 0,
            failure_reason: None,
            failure_detail: String::new(),
        };
        let document = report.to_json();
        assert_eq!(document.get("schemaVersion").unwrap().as_f64(), Some(1.0));
        assert_eq!(document.get("viaEmulator").unwrap().as_bool(), Some(true));
        assert_eq!(document.get("appStarted").unwrap().as_bool(), Some(true));
        assert_eq!(document.get("exitCode").unwrap().as_f64(), Some(0.0));
        assert_eq!(
            document.get("hilogTag").unwrap().as_str(),
            Some("HAPSIM_O4")
        );
        assert!(document.get("failureReason").is_none());
        assert_eq!(
            document
                .get("evidence")
                .unwrap()
                .get("screenshot")
                .unwrap()
                .get("sha256")
                .unwrap()
                .as_str(),
            Some("def")
        );
        // A failure document names the reason and never claims a start.
        let failed = EmulatorReport {
            app_started: false,
            exit_code: 2,
            failure_reason: Some(HDC_MISSING),
            failure_detail: "none".to_string(),
            device: None,
            evidence: Vec::new(),
            ..report
        };
        let document = failed.to_json();
        assert_eq!(
            document.get("failureReason").unwrap().as_str(),
            Some(HDC_MISSING)
        );
        assert_eq!(document.get("appStarted").unwrap().as_bool(), Some(false));
    }

    #[test]
    fn readiness_needs_a_real_window_not_the_bundle_string() {
        // A real app window: the root and its children carry a type, and the
        // tree does not mention the bundle anywhere.
        let populated = "DumpLayout saved to:/data/local/tmp/x.json\n\
            {\"attributes\":{\"type\":\"root\",\"bounds\":\"[0,0][1256,2760]\"},\
             \"children\":[{\"attributes\":{\"type\":\"Text\",\"text\":\"hi\"},\"children\":[]}]}";
        assert!(ready_dump_is_populated(populated));
        // No matching window: a single hollow root with an empty type.
        let hollow = "DumpLayout saved to:/data/local/tmp/x.json\n\
            {\"attributes\":{\"type\":\"\",\"bounds\":\"[0,0][0,0]\"},\"children\":[]}";
        assert!(!ready_dump_is_populated(hollow));
        // The old content-based probe (a bundle name in the JSON) must not be
        // enough: this is exactly what broke realistic apps.
        let bundle_only = "DumpLayout saved to:/data/local/tmp/x.json\n\
            {\"bundleName\":\"com.example.app\"}";
        assert!(!ready_dump_is_populated(bundle_only));
        // A trailing warning after the JSON (stderr is appended to stdout)
        // must not discard a good dump.
        let trailing = "DumpLayout saved to:/x.json\n\
            {\"attributes\":{\"type\":\"root\"},\"children\":[]}\nwarning: dump truncated\n";
        assert!(ready_dump_is_populated(trailing));
        // No saved marker, or malformed JSON, is never ready.
        assert!(!ready_dump_is_populated("{\"attributes\":{\"type\":\"root\"}}"));
        assert!(!ready_dump_is_populated(
            "DumpLayout saved to:/x.json\n{not json"
        ));
    }

    #[test]
    fn readiness_counts_a_real_nested_window() {
        // The shape uitest actually emits: the top-level node's type is empty
        // and the typed `root` (which also carries `bundleName`) is its first
        // child. The recursion must walk into children, not just the top node.
        let real = "DumpLayout saved to:/data/local/tmp/x.json\n\
            {\"attributes\":{\"type\":\"\",\"bounds\":\"[0,0][1256,2760]\"},\
             \"children\":[{\"attributes\":{\"type\":\"root\",\"bundleName\":\"com.example.app\"},\
             \"children\":[{\"attributes\":{\"type\":\"Text\",\"text\":\"hi\"},\"children\":[]}]}]}";
        assert!(ready_dump_is_populated(real));
        // A hollow outer node with no typed descendant is not a window.
        let hollow = "DumpLayout saved to:/x.json\n\
            {\"attributes\":{\"type\":\"\"},\"children\":[{\"attributes\":{\"type\":\"\"},\"children\":[]}]}";
        assert!(!ready_dump_is_populated(hollow));
    }

    #[test]
    fn successful_remote_shell_argument_is_built_from_tokens() {
        let bundle = "com.example.app";
        let ability = "EntryAbility";
        assert!(is_app_token(bundle) && is_app_token(ability));
        assert_eq!(
            start_command(ability, bundle),
            "aa start -a EntryAbility -b com.example.app"
        );
        assert_eq!(force_stop_command(bundle), "aa force-stop com.example.app");
        assert_eq!(
            ready_command(bundle),
            "uitest dumpLayout -p /data/local/tmp/hapsim-emu-ready.json \
             -b com.example.app -m false; cat /data/local/tmp/hapsim-emu-ready.json"
        );
    }
}
