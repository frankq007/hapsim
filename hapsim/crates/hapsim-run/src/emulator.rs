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
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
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

/// What one `--hap` package is.  The role comes from `module.type`, never
/// from its position: the caller gives install order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageRole {
    /// The one non-`shared` package: its bundle/ability are launched and its
    /// path/hash are the top-level JSON fields.
    Entry,
    /// A `module.type == "shared"` package (HSP).
    Hsp,
}

impl PackageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            PackageRole::Entry => "entry",
            PackageRole::Hsp => "hsp",
        }
    }
}

/// One package in the request, already preflighted by the CLI.
#[derive(Debug, Clone)]
pub struct EmulatorPackage {
    pub hap: PathBuf,
    pub role: PackageRole,
    /// The package's `module.name`; only tokens reach a remote-shell command
    /// (the rollback), checked by the CLI with [`is_app_token`].
    pub module: String,
}

/// Preflight metadata used to assign roles by content.
#[derive(Debug, Clone)]
pub struct PackageMeta {
    pub hap: PathBuf,
    pub bundle: String,
    pub module: String,
    pub module_type: String,
}

/// Why a package list is not a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageProblem {
    /// Every package is `shared`; there is nothing to launch.
    NoEntry,
    /// More than one non-`shared` package; the caller must give exactly one.
    MultipleEntries { second: usize },
    /// `metas[second].bundle` differs from `metas[first].bundle`.
    BundleMismatch { first: usize, second: usize },
}

/// Assign roles from `module.type`: exactly one non-`shared` package is the
/// entry, every other package must be shared.  Position is not consulted, so
/// an entry placed before its HSPs is a valid (but device-doomed) list; the
/// device fails the install and the rollback runs in reverse order.
pub fn assign_roles(metas: &[PackageMeta]) -> Result<Vec<PackageRole>, PackageProblem> {
    let entry = metas
        .iter()
        .position(|meta| meta.module_type != "shared")
        .ok_or(PackageProblem::NoEntry)?;
    if let Some(second) = metas
        .iter()
        .enumerate()
        .skip(entry + 1)
        .find(|(_, meta)| meta.module_type != "shared")
        .map(|(index, _)| index)
    {
        return Err(PackageProblem::MultipleEntries { second });
    }
    if let Some(second) = (1..metas.len()).find(|&index| metas[index].bundle != metas[0].bundle) {
        return Err(PackageProblem::BundleMismatch { first: 0, second });
    }
    Ok(metas
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index == entry {
                PackageRole::Entry
            } else {
                PackageRole::Hsp
            }
        })
        .collect())
}

/// Rollback order for the first `installed` packages: reverse install order.
pub fn rollback_order(installed: usize) -> Vec<usize> {
    (0..installed).rev().collect()
}

/// One package's progress in the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Ok,
    Failed,
    Skipped,
}

impl StepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            StepStatus::Ok => "ok",
            StepStatus::Failed => "failed",
            StepStatus::Skipped => "skipped",
        }
    }
}

/// The per-package record in the JSON document, in install order.
#[derive(Debug, Clone)]
pub struct PackageReport {
    pub role: PackageRole,
    pub hap: PathBuf,
    pub hap_sha256: String,
    pub module: String,
    pub install: StepStatus,
    /// Set only when a rollback was attempted for this package.
    pub uninstall: Option<StepStatus>,
}

/// Everything the emulator path needs, already validated by the CLI.
#[derive(Debug, Clone)]
pub struct EmulatorRequest {
    /// Install order exactly as given by the caller.
    pub packages: Vec<EmulatorPackage>,
    /// Index of the one entry package in `packages`.
    pub entry: usize,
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
    /// The entry package's path (top-level compatibility field).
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
    /// Every `--hap` in install order, with its install/rollback outcome.
    pub packages: Vec<PackageReport>,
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
        let packages = self
            .packages
            .iter()
            .map(|package| {
                let mut entry = BTreeMap::new();
                entry.insert(
                    "role".to_string(),
                    Json::Str(package.role.as_str().to_string()),
                );
                entry.insert("hap".to_string(), Json::Str(package.hap.display().to_string()));
                entry.insert(
                    "hapSha256".to_string(),
                    Json::Str(package.hap_sha256.clone()),
                );
                entry.insert(
                    "module".to_string(),
                    Json::Str(package.module.clone()),
                );
                entry.insert(
                    "install".to_string(),
                    Json::Str(package.install.as_str().to_string()),
                );
                if let Some(uninstall) = package.uninstall {
                    entry.insert(
                        "uninstall".to_string(),
                        Json::Str(uninstall.as_str().to_string()),
                    );
                }
                Json::Obj(entry)
            })
            .collect();
        root.insert("packages".to_string(), Json::Arr(packages));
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
pub(crate) struct Failure {
    pub(crate) reason: &'static str,
    pub(crate) detail: String,
    pub(crate) exit: u8,
}

impl Failure {
    pub(crate) fn config(reason: &'static str, detail: impl Into<String>) -> Failure {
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
    let entry = &request.packages[request.entry];
    let packages = request
        .packages
        .iter()
        .map(|package| PackageReport {
            role: package.role,
            hap: absolutize(&package.hap),
            hap_sha256: String::new(),
            module: package.module.clone(),
            install: StepStatus::Skipped,
            uninstall: None,
        })
        .collect();
    let mut report = EmulatorReport {
        hap: absolutize(&entry.hap),
        hap_sha256: String::new(),
        bundle: request.bundle.clone(),
        module: request.module.clone(),
        ability: request.ability.clone(),
        device: None,
        evidence_dir: PathBuf::new(),
        evidence: Vec::new(),
        hilog_lines: 0,
        hilog_tag: request.hilog_tag.clone(),
        packages,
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
    // Hash every package first: preflight already accepted them, and each
    // document we emit on a later failure then still identifies exactly what
    // was run.  The top-level `hap`/`hapSha256` stay the entry package's.
    for package in &mut report.packages {
        let bytes = fs::read(&package.hap)
            .map_err(|err| Failure::config(CONFIG, format!("cannot read HAP: {err}")))?;
        package.hap_sha256 = sha256_hex(&bytes);
    }
    report.hap_sha256 = report.packages[request.entry].hap_sha256.clone();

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

    // Install in exactly the caller's order.  No dependency is resolved and
    // nothing is reordered: an entry placed before its HSPs fails on device,
    // which is the same fail-closed path as a missing HSP.
    let total = request.packages.len();
    let mut installed = 0usize;
    for (index, package) in request.packages.iter().enumerate() {
        match install(&hdc, &device, &package.hap, timeout) {
            InstallOutcome::Ok => {
                report.packages[index].install = StepStatus::Ok;
                installed += 1;
                if total > 1 {
                    eprintln!(
                        "HAPSIM-EMU-INSTALL pkg={}/{} module={} ok",
                        index + 1,
                        total,
                        sanitize_event_value(&package.module)
                    );
                }
            }
            InstallOutcome::Spawn => {
                report.packages[index].install = StepStatus::Failed;
                return Err(Failure::config(HDC_MISSING, "cannot execute hdc"));
            }
            InstallOutcome::Failed {
                exit_label,
                timed_out,
                summary,
            } => {
                report.packages[index].install = StepStatus::Failed;
                let timeout_note = if timed_out { " (timeout)" } else { "" };
                let mut detail = if total == 1 {
                    format!("hdc install rc={exit_label}{timeout_note}")
                } else {
                    format!(
                        "package {}/{} module={} role={}: hdc install rc={exit_label}{timeout_note}",
                        index + 1,
                        total,
                        package.module,
                        package.role.as_str()
                    )
                };
                if total > 1 && !summary.is_empty() {
                    detail.push_str("; output: ");
                    detail.push_str(&summary);
                }
                let rolled = rollback(
                    &hdc,
                    &device,
                    &request.bundle,
                    &request.packages,
                    &mut report.packages,
                    installed,
                    total,
                    timeout,
                );
                if total > 1 {
                    detail.push_str("; rollback: ");
                    detail.push_str(&rolled);
                }
                return Err(Failure::run(INSTALL_FAILED, detail));
            }
        }
    }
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
pub(crate) fn resolve_hdc(explicit: Option<&Path>, emulator_dir: &Path) -> Result<PathBuf, Failure> {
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
pub(crate) fn executable_path(path: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return None;
    }
    Some(absolutize(path))
}

pub(crate) fn path_lookup(name: &str) -> Option<PathBuf> {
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

pub(crate) fn settle(timeout_ms: Option<u64>) {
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
pub(crate) fn wait_for_app(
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

pub(crate) fn select_device(hdc: &Path, wanted: Option<&str>, timeout: Duration) -> Result<String, Failure> {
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
                    "hdc has no connected target; start the emulator, then check 'hdc list targets'",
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
                "hdc has no connected target; start the emulator, then check 'hdc list targets'",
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

pub(crate) enum InstallOutcome {
    Ok,
    /// The process could not be started at all.
    Spawn,
    /// Ran, but did not print the success marker (or timed out / exited
    /// non-zero).  `summary` is a one-line digest of the device output.
    Failed {
        exit_label: String,
        timed_out: bool,
        summary: String,
    },
}

pub(crate) fn install(hdc: &Path, device: &str, hap: &Path, timeout: Duration) -> InstallOutcome {
    let args = vec![
        "-t".to_string(),
        device.to_string(),
        "install".to_string(),
        "-r".to_string(),
        hap.display().to_string(),
    ];
    let out = run_command(hdc, &args, timeout);
    if out.spawn_error.is_some() {
        return InstallOutcome::Spawn;
    }
    let text = out.text().to_lowercase();
    // hdc exits 0 even when the package manager reports a failed install (the
    // P6-2B evidence: "dependent module does not exist"), so the success
    // marker alone decides.
    if !out.timed_out && out.ok && text.contains("install bundle successfully") {
        return InstallOutcome::Ok;
    }
    InstallOutcome::Failed {
        exit_label: out.exit_label(),
        timed_out: out.timed_out,
        summary: output_summary(&out.text()),
    }
}

/// Best-effort rollback of the packages this run installed, in reverse install
/// order.  The report records one `uninstall` status per attempted package;
/// the returned text names them for the failure detail.
fn rollback(
    hdc: &Path,
    device: &str,
    bundle: &str,
    packages: &[EmulatorPackage],
    reports: &mut [PackageReport],
    installed: usize,
    total: usize,
    timeout: Duration,
) -> String {
    if installed == 0 {
        return "nothing installed".to_string();
    }
    let mut parts = Vec::new();
    for index in rollback_order(installed) {
        let package = &packages[index];
        let status = uninstall(hdc, device, bundle, package, timeout).status;
        reports[index].uninstall = Some(status);
        if total > 1 {
            eprintln!(
                "HAPSIM-EMU-ROLLBACK pkg={}/{} module={} {}",
                index + 1,
                total,
                sanitize_event_value(&package.module),
                status.as_str()
            );
        }
        parts.push(format!(
            "pkg={}/{} module={} {}",
            index + 1,
            total,
            package.module,
            status.as_str()
        ));
    }
    parts.join(", ")
}

/// Result of one module uninstall: the recorded status plus a detail that
/// distinguishes "the command could not be started" from "it ran but did not
/// report success".  Callers that only need the status read [`Self::status`];
/// the cleanup evidence keeps the detail so a spawn failure is never reported
/// with the same sentence as an output mismatch.
pub(crate) struct UninstallResult {
    pub(crate) status: StepStatus,
    pub(crate) failure: Option<String>,
}

impl UninstallResult {
    fn ok() -> UninstallResult {
        UninstallResult {
            status: StepStatus::Ok,
            failure: None,
        }
    }

    fn failed(failure: String) -> UninstallResult {
        UninstallResult {
            status: StepStatus::Failed,
            failure: Some(failure),
        }
    }
}

/// Remove one package installed by this run.  Both roles use the
/// module-scoped form (`bm uninstall -n <bundle> -m <module>`): the image
/// removes exactly that module (P6-2B verified it for the HSP; the P6-2C
/// matrix verified it for the entry), so a reverse rollback removes the entry
/// first and each earlier HSP afterwards without collateral.  The bundle-wide
/// `hdc uninstall <bundle>` was rejected because it would delete every package
/// of the bundle and make the earlier HSP steps report a false failure.
/// The command is argv-only and built from constants and validated tokens.
pub(crate) fn uninstall(
    hdc: &Path,
    device: &str,
    bundle: &str,
    package: &EmulatorPackage,
    timeout: Duration,
) -> UninstallResult {
    let out = hdc_shell(
        hdc,
        device,
        &bm_uninstall_command(bundle, &package.module),
        timeout,
    );
    if let Some(err) = out.spawn_error {
        return UninstallResult::failed(format!(
            "bm uninstall module '{}' could not start: {err}",
            package.module
        ));
    }
    let text = out.text().to_lowercase();
    if !out.timed_out && out.ok && text.contains("uninstall bundle successfully") {
        return UninstallResult::ok();
    }
    UninstallResult::failed(format!(
        "bm uninstall module '{}' did not report success (rc={}{})",
        package.module,
        out.exit_label(),
        if out.timed_out { " (timeout)" } else { "" }
    ))
}

fn bm_uninstall_command(bundle: &str, module: &str) -> String {
    format!("bm uninstall -n {bundle} -m {module}")
}

/// First few non-empty output lines, joined, capped: the failure detail must
/// name the device's own reason without becoming a log dump.
pub(crate) fn output_summary(text: &str) -> String {
    const MAX: usize = 240;
    let joined = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    if joined.len() <= MAX {
        return joined;
    }
    let mut end = MAX;
    while !joined.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &joined[..end])
}

pub(crate) fn launch(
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

pub(crate) fn hdc_shell(hdc: &Path, device: &str, command: &str, timeout: Duration) -> CmdOutput {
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

pub(crate) fn hdc_recv(hdc: &Path, device: &str, guest: &str, local: &Path, timeout: Duration) -> CmdOutput {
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

pub(crate) struct CmdOutput {
    pub(crate) ok: bool,
    pub(crate) timed_out: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) spawn_error: Option<io::Error>,
    pub(crate) code: Option<i32>,
}

impl CmdOutput {
    pub(crate) fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.stdout).into_owned();
        if !self.stderr.is_empty() {
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&self.stderr));
        }
        text
    }

    pub(crate) fn exit_label(&self) -> String {
        match self.code {
            Some(code) => code.to_string(),
            None => "?".to_string(),
        }
    }
}

/// How long the parent waits for a stdout/stderr reader after the direct child
/// exits.  A custom `--emulator-start` may background the emulator without
/// redirecting its stdout, so a pipe write end can stay open long after the
/// script (and even after a timeout kill) is gone; waiting for EOF there would
/// block indefinitely.
///
/// Text consumers split into two classes.  Consumers that require a positive
/// marker fail closed when the tail is missing; consumers that parse text into
/// a count/selection need their own check because a lost tail is not an error
/// there (audited call sites):
/// * `hdc list targets` (`select_device`, `unattended_inner`): this parses text
///   into a count/selection, so truncation can silently change the choice.
///   The unattended prelude samples it twice (`probe_targets_twice`): both
///   probes must agree on a non-empty list, so `2 -> 1` is caught and fails
///   closed as `device-ambiguous`; without `--device-id` the list must also
///   hold exactly one target, while an explicit id must appear exactly once in
///   each probe of the identical list.  Every hdc command after the choice
///   names the target with `-t <id>`.  One probe empty and the other not also
///   fails closed.  Only two empty probes take the start-emulator branch —
///   including the residual case where both probes truncate an actual `1 -> 0`
///   identically.  The recheck can only see a difference between the two
///   outputs, so two identically truncated reads can still slip through; real
///   hdc timing is untested.  Recorded in docs/P7-B-NOTES.md;
/// * `install`, `bm uninstall`, `aa start`, `snapshot_display`,
///   `uitest dumpLayout`: success requires a positive marker, so a truncated
///   read is a failure (`install-failed` / uninstall failure / `launch-failed`
///   / `collect-failed`), never success;
/// * the readiness probe (`uitest dumpLayout; cat`): missing JSON means "not
///   ready", and the wait fails at its deadline;
/// * the `bm dump` absence probe: the registered not-found text is required,
///   so a truncated read is `unproven` (`uninstall-failed`);
/// * `stop_detail`: only the two success subclasses come from text.  A lost
///   "is not running" tail can mislabel `not-running` as `stopped`; both are
///   successful stops and a failed stop is judged by rc/timed_out, never by
///   text, so no failure can be reported as success.  This residual boundary
///   is recorded in docs/P7-B-NOTES.md.
///
/// The recorder never needs the tail of a timed-out start log: its outcome
/// (timeout, rc, stop) comes from the process status, not the text.
const READER_GRACE: Duration = Duration::from_millis(500);

/// Read a pipe into a shared buffer so the parent can take a partial snapshot
/// while the reader is still blocked on a leaked writer.
fn spawn_reader(
    mut pipe: impl io::Read + Send + 'static,
    buf: Arc<Mutex<Vec<u8>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut shared) = buf.lock() {
                        shared.extend_from_slice(&chunk[..n]);
                    }
                }
                Err(_) => break,
            }
        }
    })
}

/// Bounded reader join: return once the reader finishes or [`READER_GRACE`]
/// elapses.  A still-running reader is detached (it ends when the last writer
/// closes the pipe); it must never hold the caller past the bound.
fn finish_reader(
    handle: Option<std::thread::JoinHandle<()>>,
    buf: &Arc<Mutex<Vec<u8>>>,
) -> Vec<u8> {
    let Some(handle) = handle else {
        return Vec::new();
    };
    let deadline = Instant::now() + READER_GRACE;
    while !handle.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let bytes = buf.lock().map(|shared| shared.clone()).unwrap_or_default();
    if handle.is_finished() {
        let _ = handle.join();
    }
    bytes
}

/// `ETXTBSY` (errno 26, "Text file busy") can surface on `spawn` when another
/// thread of this process forks while a just-written fake script's write
/// descriptor is briefly inherited, or when a harness rewrites a script
/// concurrently.  Retry only that symptom, for both the start/stop scripts and
/// the hdc/probe chain (one shared helper): at most 40 attempts, 5 ms apart
/// (≤200 ms of waiting total, plus the command's own runtime).  Every other
/// error, and the last attempt's error when the budget is exhausted, is
/// returned unchanged: never swallowed, and the exit code/shape of a command
/// that did run is untouched.
const TEXT_BUSY_RETRIES: usize = 40;
const TEXT_BUSY_SLEEP: Duration = Duration::from_millis(5);

fn is_text_busy(err: &io::Error) -> bool {
    err.raw_os_error() == Some(26) || err.to_string().contains("Text file busy")
}

fn retry_text_busy<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempts = 0usize;
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(err) if is_text_busy(&err) && attempts + 1 < TEXT_BUSY_RETRIES => {
                attempts += 1;
                std::thread::sleep(TEXT_BUSY_SLEEP);
            }
            Err(err) => return Err(err),
        }
    }
}

fn spawn_retrying_text_busy(program: &Path, args: &[String]) -> io::Result<Child> {
    retry_text_busy(|| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    })
}

pub(crate) fn run_command(program: &Path, args: &[String], timeout: Duration) -> CmdOutput {
    let mut child = match spawn_retrying_text_busy(program, args) {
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
    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let out_reader = child
        .stdout
        .take()
        .map(|pipe| spawn_reader(pipe, Arc::clone(&stdout_buf)));
    let err_reader = child
        .stderr
        .take()
        .map(|pipe| spawn_reader(pipe, Arc::clone(&stderr_buf)));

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
    // The direct child is gone, but a grandchild may still hold the pipes.
    // Keep the existing timeout shape (timed_out/code/ok) and bound the drain.
    let stdout = finish_reader(out_reader, &stdout_buf);
    let stderr = finish_reader(err_reader, &stderr_buf);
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

    /// A throwaway executable for `run_command` (the o5record tests have their
    /// own copy; this keeps the process-execution semantics tested next to
    /// the implementation).
    fn command_script(tag: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("hapsim-run-cmd-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("script.sh");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    // The ETXTBSY retry used to live here as a test-only wrapper; it is now
    // the shared `spawn_retrying_text_busy` used by `run_command` itself, so
    // these tests exercise the same path production does.

    #[test]
    fn a_timed_out_command_keeps_its_shape() {
        let script = command_script("timeout-shape", "#!/bin/sh\nsleep 30\n");
        let out = run_command(&script, &[], Duration::from_millis(200));
        assert!(
            out.spawn_error.is_none(),
            "spawn failed instead of timing out: {:?}",
            out.spawn_error
        );
        assert!(out.timed_out);
        assert!(!out.ok);
        assert_eq!(out.code, None);
        let _ = fs::remove_dir_all(script.parent().unwrap());
    }

    #[test]
    fn a_timed_out_command_returns_even_when_a_grandchild_holds_the_pipe() {
        // The custom --emulator-start shape: the script leaves a background
        // process alive with inherited stdout/stderr.  Killing the direct
        // child closes nothing, so an unbounded reader join would hang here.
        // The background writer outlives the 3 s bound below by a wide margin,
        // so an unbounded join shows up as a slow red, not a pass at 5 s.
        let script = command_script("timeout-grandchild", "#!/bin/sh\nsleep 10 &\nsleep 30\n");
        let started = Instant::now();
        let out = run_command(&script, &[], Duration::from_millis(200));
        let elapsed = started.elapsed();
        assert!(
            out.spawn_error.is_none(),
            "spawn failed instead of timing out: {:?}",
            out.spawn_error
        );
        assert!(out.timed_out);
        assert!(!out.ok);
        assert!(
            elapsed < Duration::from_secs(3),
            "run_command blocked on a leaked pipe writer for {elapsed:?}"
        );
        let _ = fs::remove_dir_all(script.parent().unwrap());
    }

    #[test]
    fn a_late_grandchild_line_survives_the_bounded_reader_grace() {
        // The direct child exits at once, but its background child keeps the
        // pipe for ~150 ms and then writes one complete line.  The grace must
        // keep draining until that line arrives, while still returning inside
        // the 500 ms bound (a `READER_GRACE=1ms` mutant loses the line).
        let script = command_script(
            "late-line",
            "#!/bin/sh\n( sleep 0.15; echo late-line ) &\nexit 0\n",
        );
        let started = Instant::now();
        let out = run_command(&script, &[], Duration::from_millis(100));
        let elapsed = started.elapsed();
        assert!(
            out.spawn_error.is_none(),
            "spawn failed: {:?}",
            out.spawn_error
        );
        assert!(out.ok);
        assert!(
            elapsed < READER_GRACE,
            "finish_reader held the caller for {elapsed:?}, past the grace"
        );
        assert!(
            out.text().contains("late-line"),
            "the late complete line was lost: {:?}",
            out.text()
        );
        let _ = fs::remove_dir_all(script.parent().unwrap());
    }

    /// The retry helper names the exact bound and returns the last error
    /// unchanged when every attempt reports ETXTBSY.
    #[test]
    fn text_busy_retry_is_bounded_and_returns_the_last_error() {
        let mut attempts = 0usize;
        let started = Instant::now();
        let err = retry_text_busy(|| {
            attempts += 1;
            Err::<(), _>(io::Error::from_raw_os_error(26))
        })
        .expect_err("an always-busy attempt must fail");
        assert_eq!(attempts, TEXT_BUSY_RETRIES, "retry count drifted");
        assert_eq!(err.raw_os_error(), Some(26), "the original error was replaced");
        assert!(err.to_string().contains("Text file busy"), "{err}");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "40 x 5 ms must stay far below a second, was {:?}",
            started.elapsed()
        );
        // A non-ETXTBSY error is returned on the first attempt, not retried.
        let mut attempts = 0usize;
        let err = retry_text_busy(|| {
            attempts += 1;
            Err::<(), _>(io::Error::from_raw_os_error(13))
        })
        .expect_err("EACCES must fail");
        assert_eq!(attempts, 1);
        assert_eq!(err.raw_os_error(), Some(13));
    }

    #[test]
    fn uninstall_distinguishes_a_spawn_failure_from_an_output_mismatch() {
        let package = EmulatorPackage {
            hap: PathBuf::from("/x/app.hap"),
            role: PackageRole::Entry,
            module: "entry".to_string(),
        };
        // Nothing was spawned: the detail names the execution failure.
        let missing = uninstall(
            Path::new("/nonexistent/hdc"),
            "127.0.0.1:5555",
            "com.example.app",
            &package,
            Duration::from_millis(100),
        );
        assert_eq!(missing.status, StepStatus::Failed);
        let detail = missing.failure.expect("a spawn failure keeps its detail");
        assert!(detail.contains("could not start"), "{detail}");
        assert!(!detail.contains("did not report success"), "{detail}");
        // It ran but printed no success marker: a different sentence.
        let script = command_script("uninstall-no-marker", "#!/bin/sh\necho nope\nexit 0\n");
        let bad = uninstall(
            &script,
            "127.0.0.1:5555",
            "com.example.app",
            &package,
            Duration::from_millis(200),
        );
        assert_eq!(bad.status, StepStatus::Failed);
        let detail = bad.failure.expect("an output mismatch keeps its detail");
        assert!(detail.contains("did not report success"), "{detail}");
        assert!(!detail.contains("could not start"), "{detail}");
        let _ = fs::remove_dir_all(script.parent().unwrap());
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
            packages: vec![PackageReport {
                role: PackageRole::Entry,
                hap: PathBuf::from("/x/app.hap"),
                hap_sha256: "abc".to_string(),
                module: "entry".to_string(),
                install: StepStatus::Ok,
                uninstall: None,
            }],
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
        let packages = match document.get("packages").unwrap() {
            Json::Arr(items) => items,
            other => panic!("packages is not an array: {other:?}"),
        };
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].get("role").unwrap().as_str(), Some("entry"));
        assert_eq!(packages[0].get("install").unwrap().as_str(), Some("ok"));
        assert!(packages[0].get("uninstall").is_none());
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
        assert_eq!(
            bm_uninstall_command(bundle, "library"),
            "bm uninstall -n com.example.app -m library"
        );
    }

    fn meta(module: &str, module_type: &str) -> PackageMeta {
        PackageMeta {
            hap: PathBuf::from(format!("/x/{module}.hap")),
            bundle: "com.example.app".to_string(),
            module: module.to_string(),
            module_type: module_type.to_string(),
        }
    }

    #[test]
    fn roles_come_from_module_type_not_position() {
        // HSP first, entry last: the real install order.
        let roles = assign_roles(&[meta("library", "shared"), meta("entry", "entry")]).unwrap();
        assert_eq!(roles, vec![PackageRole::Hsp, PackageRole::Entry]);
        // Entry first is a valid list too: the device decides it is the wrong
        // order; the CLI only warns.
        let roles = assign_roles(&[meta("entry", "entry"), meta("library", "shared")]).unwrap();
        assert_eq!(roles, vec![PackageRole::Entry, PackageRole::Hsp]);
        // A feature module is still the one entry.
        let roles = assign_roles(&[meta("library", "shared"), meta("feature1", "feature")]).unwrap();
        assert_eq!(roles, vec![PackageRole::Hsp, PackageRole::Entry]);
        // Two shared packages have nothing to launch.
        assert_eq!(
            assign_roles(&[meta("library", "shared"), meta("util", "shared")]),
            Err(PackageProblem::NoEntry)
        );
        // Two non-shared packages are ambiguous; the second is named.
        assert_eq!(
            assign_roles(&[
                meta("library", "shared"),
                meta("entry", "entry"),
                meta("feature1", "feature")
            ]),
            Err(PackageProblem::MultipleEntries { second: 2 })
        );
        // One bundle for the whole list.
        let mut other = meta("util", "shared");
        other.bundle = "com.example.other".to_string();
        assert_eq!(
            assign_roles(&[meta("library", "shared"), other, meta("entry", "entry")]),
            Err(PackageProblem::BundleMismatch {
                first: 0,
                second: 1
            })
        );
    }

    #[test]
    fn rollback_runs_in_reverse_install_order() {
        assert!(rollback_order(0).is_empty());
        assert_eq!(rollback_order(1), vec![0]);
        assert_eq!(rollback_order(3), vec![2, 1, 0]);
    }

    #[test]
    fn output_summary_is_one_bounded_line() {
        assert_eq!(
            output_summary("\n msg:error: failed \n\n second line \n"),
            "msg:error: failed | second line"
        );
        let long = "a".repeat(300);
        let summary = output_summary(&long);
        assert!(summary.ends_with("..."));
        assert!(summary.len() <= 243);
    }
}
