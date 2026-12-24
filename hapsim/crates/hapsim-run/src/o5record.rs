//! O5 recording: a real-device capture on top of the emulator path (P7-A).
//!
//! This module reuses the `--via-emulator` hdc/uitest/screenshot/hilog helpers.
//! It never launches the engine, never executes recorded material, and writes
//! only into a new 0700 output directory with 0600 files.  The recording is
//! self-checked by running the host replay over the freshly written fixture
//! before it is reported as done.
//!
//! The built-in step scripts are fixed (DESIGN §P7-A §8 / §P7-B §1): the
//! default chain is `01-home-initial` -> click `p6_item_0` -> `02-detail` ->
//! back -> `03-home-back` -> click `p6_home_settings` -> `04-settings` ->
//! click `p6_settings_toggle` -> `05-settings-toggle` -> swipe the settings
//! list -> `06-settings-scrolled`; `short` keeps the P7-A two-frame script and
//! `none` records a single frame.  The app whitelist is
//! `com.hapsim.p6complex`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hapsim_install::sha256::sha256_hex;
use hapsim_o5::canon::{app_window_bounds, canonical_capped, find_node, parse_bounds};
use hapsim_o5::manifest::{
    to_bytes, Environment, Event, FrameRef, ImageRef, InputEvents, Manifest, Step, TreeRef,
    LOG_MAX_BYTES, LOG_MAX_LINES,
};
use hapsim_o5::png::{decode_guest_png, encode_d1_png, Frame};
use hapsim_o5::{
    O5Error, RECORD_APP_NOT_ALLOWED, RECORD_EXPECT_FAILED, RECORD_OUT_EXISTS,
    RECORD_SELFCHECK_FAILED, RECORD_UNSTABLE,
};
use hapsim_profile::json::{self, Json};

use crate::emulator::{
    hdc_recv, hdc_shell, install, launch, resolve_hdc, run_command, select_device, settle,
    wait_for_app, EmulatorPackage, InstallOutcome,
};

const ALLOWED_BUNDLE: &str = "com.hapsim.p6complex";
const SHORT_SCRIPT_ID: &str = "builtin:complex-two-step-v1";
const SHORT_SCRIPT_BODY: &str =
    "capture:01-home-initial;click:p6_home_tap;capture:02-home-tap";
const CHAIN_SCRIPT_ID: &str = "builtin:complex-chain-v1";
const CHAIN_SCRIPT_BODY: &str = "capture:01-home-initial;click:p6_item_0;capture:02-detail;\
key:Back;capture:03-home-back;click:p6_home_settings;capture:04-settings;\
click:p6_settings_toggle;capture:05-settings-toggle;swipe:p6_settings_rows;\
capture:06-settings-scrolled";
const NONE_SCRIPT_ID: &str = "builtin:complex-capture-only-v1";
const NONE_SCRIPT_BODY: &str = "capture:01-initial";
/// Fixed guest paths (never user text).
const GUEST_PNG: &str = "/data/local/tmp/hapsim-o5.png";
const GUEST_TREE: &str = "/data/local/tmp/hapsim-o5.json";
/// Status-bar mask height on the validated phone7 image; harmless when the
/// app window does not reach it (the intersection is empty).
const STATUS_BAR_H: i64 = 136;
const STABLE_WINDOW_MS: u64 = 5_000;
const POLL_MS: u64 = 250;
const CLICK_SETTLE_MS: u64 = 2_000;
const SWIPE_SETTLE_MS: u64 = 3_000;
const O_NOFOLLOW: i32 = 0o400000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordSteps {
    /// The P7-B chain: home -> detail -> back -> settings -> toggle -> scroll.
    Default,
    /// The P7-A two-frame script: `01-home-initial` -> tap -> `02-home-tap`.
    Short,
    /// One capture only (`01-initial`), no injected input.
    None,
}

#[derive(Debug, Clone)]
pub struct RecordRequest {
    pub packages: Vec<EmulatorPackage>,
    pub entry: usize,
    pub bundle: String,
    pub module: String,
    pub ability: String,
    pub device_id: Option<String>,
    pub emulator_dir: PathBuf,
    pub hdc: Option<PathBuf>,
    pub hilog_tag: String,
    pub out: PathBuf,
    pub profile: String,
    pub timeout_ms: Option<u64>,
    pub steps: RecordSteps,
}

/// The one stdout document and the process exit code.
#[derive(Debug, Clone)]
pub struct RecordResult {
    pub document: Json,
    pub exit: u8,
}

/// Record-time expectation for one captured step.  These are assertions made
/// against the live UITree; they are not stored in the manifest.
struct Expect {
    /// Exact canonical lines (`id|type|text`) that must be present.
    lines: &'static [&'static str],
    /// The typed root's `pagePath` must equal this value.
    page_path: Option<&'static str>,
    /// The canonical text must differ from the previous capture.
    changed: bool,
}

const fn expect(lines: &'static [&'static str], page_path: Option<&'static str>) -> Expect {
    Expect {
        lines,
        page_path,
        changed: false,
    }
}

const HOME_INITIAL: Expect = expect(
    &[
        "p6_home_title|Text|P6 COMPLEX HOME",
        "p6_home_count|Text|P6-COUNT: 0",
        "p6_item_0|Button|OPEN alpha",
    ],
    Some("pages/Index"),
);
const DETAIL: Expect = expect(
    &[
        "p6_detail_title|Text|P6 DETAIL",
        "p6_detail_item|Text|P6-DETAIL-ITEM: alpha",
        "p6_detail_field|Text|P6-DETAIL-FIELD: region=east",
    ],
    Some("pages/Detail"),
);
/// Back from Detail: the app returns to Index and the counter is untouched
/// (this chain never taps `p6_home_tap`).
const HOME_BACK: Expect = expect(
    &[
        "p6_home_title|Text|P6 COMPLEX HOME",
        "p6_home_count|Text|P6-COUNT: 0",
        "p6_home_settings|Button|SETTINGS",
    ],
    Some("pages/Index"),
);
const SETTINGS: Expect = expect(
    &[
        "p6_settings_title|Text|P6 SETTINGS",
        "p6_settings_state|Text|P6-SETTINGS-STATE: off",
    ],
    Some("pages/Settings"),
);
const SETTINGS_TOGGLE: Expect = expect(
    &["p6_settings_state|Text|P6-SETTINGS-STATE: on"],
    Some("pages/Settings"),
);
const SETTINGS_SCROLLED: Expect = Expect {
    lines: &[
        "p6_settings_state|Text|P6-SETTINGS-STATE: on",
        "p6_settings_tail|Text|P6-SETTINGS-TAIL",
    ],
    page_path: Some("pages/Settings"),
    changed: true,
};
const NO_EXPECT: Expect = expect(&[], None);

enum PlanStep {
    Capture {
        id: &'static str,
        expect: &'static Expect,
    },
    Click(&'static str),
    /// A named key event (only `Back` today), sent with `uitest uiInput keyEvent`.
    Key(&'static str),
    /// A vertical swipe inside a node, from 95% to 5% of its height.
    Swipe {
        id: &'static str,
        /// uitest uiInput swipe's velocity (200..=40000).
        velocity: u64,
    },
}

fn plan_for(steps: RecordSteps) -> &'static [PlanStep] {
    const CHAIN: &[PlanStep] = &[
        PlanStep::Capture {
            id: "01-home-initial",
            expect: &HOME_INITIAL,
        },
        PlanStep::Click("p6_item_0"),
        PlanStep::Capture {
            id: "02-detail",
            expect: &DETAIL,
        },
        PlanStep::Key("Back"),
        PlanStep::Capture {
            id: "03-home-back",
            expect: &HOME_BACK,
        },
        PlanStep::Click("p6_home_settings"),
        PlanStep::Capture {
            id: "04-settings",
            expect: &SETTINGS,
        },
        PlanStep::Click("p6_settings_toggle"),
        PlanStep::Capture {
            id: "05-settings-toggle",
            expect: &SETTINGS_TOGGLE,
        },
        PlanStep::Swipe {
            id: "p6_settings_rows",
            velocity: 20_000,
        },
        PlanStep::Capture {
            id: "06-settings-scrolled",
            expect: &SETTINGS_SCROLLED,
        },
    ];
    const SHORT: &[PlanStep] = &[
        PlanStep::Capture {
            id: "01-home-initial",
            expect: &HOME_INITIAL,
        },
        PlanStep::Click("p6_home_tap"),
        PlanStep::Capture {
            id: "02-home-tap",
            expect: &NO_EXPECT,
        },
    ];
    const NONE: &[PlanStep] = &[PlanStep::Capture {
        id: "01-initial",
        expect: &NO_EXPECT,
    }];
    match steps {
        RecordSteps::Default => CHAIN,
        RecordSteps::Short => SHORT,
        RecordSteps::None => NONE,
    }
}

fn script_for(steps: RecordSteps) -> (&'static str, &'static str) {
    match steps {
        RecordSteps::Default => (CHAIN_SCRIPT_ID, CHAIN_SCRIPT_BODY),
        RecordSteps::Short => (SHORT_SCRIPT_ID, SHORT_SCRIPT_BODY),
        RecordSteps::None => (NONE_SCRIPT_ID, NONE_SCRIPT_BODY),
    }
}

struct Session {
    hdc: PathBuf,
    device: String,
    timeout: Duration,
    events: Vec<String>,
    work: PathBuf,
    out: PathBuf,
}

struct Captured {
    step: Step,
    tree: Json,
    canon: String,
    raw_tree_bytes: Vec<u8>,
    log_bytes: Vec<u8>,
    full_png: Vec<u8>,
    capture_ms: u64,
    tree_polls: u32,
}

pub fn record(request: &RecordRequest) -> RecordResult {
    let start = Instant::now();
    match record_inner(request, start) {
        Ok((steps, manifest_sha, document)) => {
            eprintln!(
                "HAPSIM-RECORD-DONE steps={steps} frames={steps} out={} manifest_sha256={manifest_sha}",
                hapsim_o5::sanitize_event_value(&request.out.display().to_string())
            );
            RecordResult { document, exit: 0 }
        }
        Err(error) => {
            eprintln!(
                "HAPSIM-RECORD-FAIL reason={} detail={}",
                error.reason,
                hapsim_o5::sanitize_event_value(&error.detail)
            );
            let mut root = BTreeMap::new();
            root.insert("schemaVersion".to_string(), Json::Num(1.0));
            root.insert("kind".to_string(), Json::Str("hapsim-o5-record".to_string()));
            root.insert("bundle".to_string(), Json::Str(request.bundle.clone()));
            root.insert(
                "out".to_string(),
                Json::Str(request.out.display().to_string()),
            );
            root.insert("exitCode".to_string(), Json::Num(error.exit as f64));
            root.insert(
                "failureReason".to_string(),
                Json::Str(error.reason.to_string()),
            );
            root.insert(
                "failureDetail".to_string(),
                Json::Str(error.detail.clone()),
            );
            RecordResult {
                document: Json::Obj(root),
                exit: error.exit,
            }
        }
    }
}

fn invalid(reason: &'static str, detail: impl Into<String>) -> O5Error {
    O5Error::invalid(reason, detail)
}

/// Every device-collection failure is exit 1 (DESIGN §19: `collect-failed`),
/// whether it is a bad hdc rc, a missing node, a decode problem or a limit.
fn collect_failed(detail: impl Into<String>) -> O5Error {
    O5Error::new("collect-failed", detail, 1)
}

fn config_failure(failure: crate::emulator::Failure) -> O5Error {
    // hdc-missing / emulator-not-running / device-ambiguous / config are
    // environment problems: exit 2 under the approved O5 contract.
    O5Error::invalid(failure.reason, failure.detail)
}

fn device_failure(failure: crate::emulator::Failure) -> O5Error {
    // install/launch/collect failures are device failures: exit 1.
    O5Error::new(failure.reason, failure.detail, 1)
}

fn record_inner(
    request: &RecordRequest,
    start: Instant,
) -> Result<(usize, String, Json), O5Error> {
    if request.bundle != ALLOWED_BUNDLE {
        return Err(invalid(
            RECORD_APP_NOT_ALLOWED,
            format!(
                "bundle '{}' is not in the O5 recording whitelist (only {ALLOWED_BUNDLE})",
                request.bundle
            ),
        ));
    }
    let plan = plan_for(request.steps);
    let (script_id, script_body) = script_for(request.steps);

    // A new output directory, atomically created.  A partial run removes
    // exactly this directory; nothing else is ever deleted.
    match fs::symlink_metadata(&request.out) {
        Ok(_) => {
            return Err(invalid(
                RECORD_OUT_EXISTS,
                format!(
                    "{} already exists (record never overwrites)",
                    request.out.display()
                ),
            ))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        // Only "already there" is an out-exists refusal; a stat that cannot
        // be performed (e.g. an unreadable parent) is a configuration
        // problem, the same class as the create failure just below.
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(invalid(
                RECORD_OUT_EXISTS,
                format!("{}: {err}", request.out.display()),
            ))
        }
        Err(err) => {
            return Err(invalid(
                "config",
                format!("cannot stat {}: {err}", request.out.display()),
            ))
        }
    }
    fs::DirBuilder::new().mode(0o700).create(&request.out).map_err(|err| {
        invalid(
            "config",
            format!("cannot create {}: {err}", request.out.display()),
        )
    })?;
    let mut cleanup = OutCleanup {
        path: request.out.clone(),
        armed: true,
    };
    for dir in [
        "frames",
        "uitree",
        "logs",
        "input",
        "emulator",
        "emulator/evidence",
    ] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(request.out.join(dir))
            .map_err(|err| invalid("config", format!("cannot create {dir}: {err}")))?;
    }

    let work = make_work_dir()?;
    let mut session = Session {
        hdc: resolve_hdc(request.hdc.as_deref(), &request.emulator_dir)
            .map_err(config_failure)?,
        device: String::new(),
        timeout: Duration::from_millis(request.timeout_ms.unwrap_or(120_000).max(1)),
        events: Vec::new(),
        work,
        out: request.out.clone(),
    };
    let device = select_device(&session.hdc, request.device_id.as_deref(), session.timeout)
        .map_err(config_failure)?;
    session.device = device.clone();
    let hap = &request.packages[request.entry];
    let hap_bytes =
        fs::read(&hap.hap).map_err(|err| invalid("config", format!("cannot read HAP: {err}")))?;
    let hap_sha256 = sha256_hex(&hap_bytes);
    event(
        &mut session,
        format!(
            "HAPSIM-RECORD-START bundle={} out={} hap_sha256={} device_sha256={}",
            hapsim_o5::sanitize_event_value(&request.bundle),
            hapsim_o5::sanitize_event_value(&request.out.display().to_string()),
            hap_sha256,
            sha256_hex(device.as_bytes())
        ),
    );

    for package in &request.packages {
        match install(&session.hdc, &session.device, &package.hap, session.timeout) {
            InstallOutcome::Ok => {}
            InstallOutcome::Spawn => {
                return Err(invalid("hdc-missing", "cannot execute hdc"));
            }
            InstallOutcome::Failed {
                exit_label,
                timed_out,
                summary,
            } => {
                return Err(O5Error::new(
                    "install-failed",
                    format!(
                        "hdc install rc={exit_label}{} output: {summary}",
                        if timed_out { " (timeout)" } else { "" }
                    ),
                    1,
                ));
            }
        }
    }
    launch(
        &session.hdc,
        &session.device,
        &request.bundle,
        &request.ability,
        session.timeout,
    )
    .map_err(device_failure)?;
    settle(request.timeout_ms);
    wait_for_app(
        &session.hdc,
        &session.device,
        &request.bundle,
        session.timeout,
        request.timeout_ms,
    )
    .map_err(device_failure)?;

    let environment = gather_environment(&session, request)?;
    let mut device_size: Option<(u32, u32)> = None;
    let mut steps: Vec<Step> = Vec::new();
    let mut input_events: Vec<Event> = Vec::new();
    let mut step_timings = Vec::new();
    let mut event_timings = Vec::new();
    let mut last_captured: Option<(String, String)> = None;
    let mut first_provenance: Option<(Vec<u8>, Vec<u8>, Vec<u8>)> = None;
    let mut step_seq = 0u32;
    let mut event_seq = 0u32;

    for plan_step in plan {
        match plan_step {
            PlanStep::Capture { id, expect } => {
                step_seq += 1;
                let captured =
                    capture_step(&mut session, request, step_seq, id, &mut device_size)?;
                let previous_canon = last_captured.as_ref().map(|(_, sha)| sha.as_str());
                check_expectations(
                    id,
                    expect,
                    &captured.tree,
                    &captured.canon,
                    previous_canon,
                )?;
                if first_provenance.is_none() {
                    first_provenance = Some((
                        captured.full_png.clone(),
                        captured.raw_tree_bytes.clone(),
                        captured.log_bytes.clone(),
                    ));
                }
                last_captured = Some((
                    id.to_string(),
                    captured.step.uitree.canon_sha256.clone(),
                ));
                step_timings.push(step_info(
                    step_seq,
                    id,
                    captured.capture_ms,
                    captured.tree_polls,
                    String::from_utf8_lossy(&captured.log_bytes).lines().count(),
                ));
                steps.push(captured.step);
            }
            PlanStep::Click(node_id) => {
                let (current_id, canon_sha) = last_captured
                    .clone()
                    .ok_or_else(|| invalid("config", "click step before any captured step"))?;
                let (raw, tree, _canon, _polls) =
                    dump_stable_tree(&mut session, request)?;
                let _ = raw;
                let (x, y) = node_center(&tree, node_id, "click")?;
                let out = hdc_shell(
                    &session.hdc,
                    &session.device,
                    &format!("uitest uiInput click {x} {y}"),
                    session.timeout,
                );
                if out.spawn_error.is_some() {
                    return Err(invalid("hdc-missing", "cannot execute hdc"));
                }
                if out.timed_out || !out.ok {
                    return Err(collect_failed(format!("uitest uiInput click rc={}", out.exit_label())));
                }
                event_seq += 1;
                input_events.push(Event {
                    seq: event_seq,
                    kind: "click".into(),
                    id: Some(node_id.to_string()),
                    x,
                    y,
                    x2: None,
                    y2: None,
                    duration_ms: 0,
                    velocity: None,
                    step_id: current_id,
                    canon_sha256: canon_sha,
                });
                if let Some(step) = steps.last_mut() {
                    step.inputs.push(event_seq);
                }
                event_timings.push((event_seq, start.elapsed().as_millis() as u64));
                event(
                    &mut session,
                    format!(
                        "HAPSIM-RECORD-INPUT seq={event_seq} kind=click id={} x={x} y={y} duration_ms=0",
                        hapsim_o5::sanitize_event_value(node_id)
                    ),
                );
                sleep_ms(input_settle_ms(request, CLICK_SETTLE_MS));
            }
            PlanStep::Key(key) => {
                let (current_id, canon_sha) = last_captured
                    .clone()
                    .ok_or_else(|| invalid("config", "key step before any captured step"))?;
                let out = hdc_shell(
                    &session.hdc,
                    &session.device,
                    &format!("uitest uiInput keyEvent {key}"),
                    session.timeout,
                );
                if out.spawn_error.is_some() {
                    return Err(invalid("hdc-missing", "cannot execute hdc"));
                }
                if out.timed_out || !out.ok {
                    return Err(collect_failed(format!(
                        "uitest uiInput keyEvent rc={}",
                        out.exit_label()
                    )));
                }
                event_seq += 1;
                input_events.push(Event {
                    seq: event_seq,
                    kind: "key".into(),
                    id: Some(key.to_string()),
                    x: 0,
                    y: 0,
                    x2: None,
                    y2: None,
                    duration_ms: 0,
                    velocity: None,
                    step_id: current_id,
                    canon_sha256: canon_sha,
                });
                if let Some(step) = steps.last_mut() {
                    step.inputs.push(event_seq);
                }
                event_timings.push((event_seq, start.elapsed().as_millis() as u64));
                event(
                    &mut session,
                    format!(
                        "HAPSIM-RECORD-INPUT seq={event_seq} kind=key id={} duration_ms=0",
                        hapsim_o5::sanitize_event_value(key)
                    ),
                );
                sleep_ms(input_settle_ms(request, CLICK_SETTLE_MS));
            }
            PlanStep::Swipe { id, velocity } => {
                let (current_id, canon_sha) = last_captured
                    .clone()
                    .ok_or_else(|| invalid("config", "swipe step before any captured step"))?;
                let (raw, tree, _canon, _polls) =
                    dump_stable_tree(&mut session, request)?;
                let _ = raw;
                let (x0, y0, x1, y1) = node_bounds(&tree, id, "swipe")?;
                // Vertical swipe inside the node, bottom-to-top: from 95% to
                // 5% of its height, at the horizontal centre.  A high
                // uitest velocity (20000) flings the list into its scroll
                // clamp, so the final offset -- and therefore the frame -- is
                // identical across recordings; a low velocity leaves a
                // mid-list offset that varies by tens of pixels.  Never a
                // hard-coded pixel.
                let cx = (x0 + x1) / 2;
                let from_y = y0 + (y1 - y0) * 19 / 20;
                let to_y = y0 + (y1 - y0) / 20;
                let out = hdc_shell(
                    &session.hdc,
                    &session.device,
                    &format!("uitest uiInput swipe {cx} {from_y} {cx} {to_y} {velocity}"),
                    session.timeout,
                );
                if out.spawn_error.is_some() {
                    return Err(invalid("hdc-missing", "cannot execute hdc"));
                }
                if out.timed_out || !out.ok {
                    return Err(collect_failed(format!(
                        "uitest uiInput swipe rc={}",
                        out.exit_label()
                    )));
                }
                event_seq += 1;
                input_events.push(Event {
                    seq: event_seq,
                    kind: "swipe".into(),
                    id: Some(id.to_string()),
                    x: cx,
                    y: from_y,
                    x2: Some(cx),
                    y2: Some(to_y),
                    duration_ms: 0,
                    velocity: Some(*velocity),
                    step_id: current_id,
                    canon_sha256: canon_sha,
                });
                if let Some(step) = steps.last_mut() {
                    step.inputs.push(event_seq);
                }
                event_timings.push((event_seq, start.elapsed().as_millis() as u64));
                event(
                    &mut session,
                    format!(
                        "HAPSIM-RECORD-INPUT seq={event_seq} kind=swipe id={} x={cx} y={from_y} x2={cx} y2={to_y} velocity={velocity}",
                        hapsim_o5::sanitize_event_value(id)
                    ),
                );
                sleep_ms(input_settle_ms(request, SWIPE_SETTLE_MS));
            }
        }
    }

    let (width, height) = device_size.unwrap_or((0, 0));
    if width == 0 || height == 0 {
        return Err(collect_failed("no device frame was captured"));
    }
    let mask_rects = vec![[0, 0, width as i64, STATUS_BAR_H.min(height as i64)]];

    let inputs_bytes = to_bytes(
        &InputEvents {
            events: input_events,
        }
        .to_json(),
    );
    write_0600(&request.out.join("input/events.json"), &inputs_bytes)?;

    let last = steps
        .last()
        .ok_or_else(|| invalid("config", "no steps captured"))?;
    let final_canon_sha256 = last.uitree.canon_sha256.clone();
    let final_frame_sha256 = last.frame.sha256.clone();
    let manifest = Manifest {
        bundle: request.bundle.clone(),
        module: request.module.clone(),
        ability: request.ability.clone(),
        hap_sha256: hap_sha256.clone(),
        hap_size: hap_bytes.len() as u64,
        environment,
        record_script_path: script_id.into(),
        record_script_sha256: sha256_hex(script_body.as_bytes()),
        device_size: [width as i64, height as i64],
        mask_rects,
        final_canon_sha256,
        final_frame_sha256,
        steps,
        inputs_path: "input/events.json".into(),
        inputs_sha256: sha256_hex(&inputs_bytes),
    };
    let manifest_bytes = to_bytes(&manifest.to_json());
    write_0600(&request.out.join("manifest.json"), &manifest_bytes)?;

    let info_bytes = record_info(
        start,
        &device,
        &hap.hap,
        &request.profile,
        &manifest,
        &step_timings,
        &event_timings,
    )?;
    write_0600(&request.out.join("record-info.json"), &info_bytes)?;

    if let Some((png, tree, log)) = first_provenance {
        write_0600(&request.out.join("emulator/evidence/screenshot.png"), &png)?;
        write_0600(&request.out.join("emulator/evidence/uitree.json"), &tree)?;
        write_0600(&request.out.join("emulator/evidence/hilog.txt"), &log)?;
        let run_json = provenance_run_json(request, &device, &manifest, &info_bytes);
        write_0600(&request.out.join("emulator/run.json"), &to_bytes(&run_json))?;
    }
    let mut stderr_text = session.events.join("\n");
    stderr_text.push('\n');
    write_0600(
        &request.out.join("emulator/run.stderr"),
        stderr_text.as_bytes(),
    )?;

    let sums = sums_for_tree(&request.out)?;
    write_0600(&request.out.join("SHA256SUMS"), sums.as_bytes())?;

    // Self-check with the host replay before claiming success.
    let verify = session.work.join("selfcheck");
    let replay = hapsim_o5::replay::replay(&hapsim_o5::replay::ReplayRequest {
        bundle: request.bundle.clone(),
        manifest: request.out.join("manifest.json"),
        out: Some(verify.clone()),
        frame_format: hapsim_plan::FrameFormat::Png,
        force: false,
    });
    if replay.exit != 0 {
        return Err(O5Error::new(
            RECORD_SELFCHECK_FAILED,
            format!("self-check replay failed (exit {})", replay.exit),
            1,
        ));
    }
    let _ = fs::remove_dir_all(&verify);
    let _ = fs::remove_dir_all(&session.work);
    cleanup.armed = false;

    let mut root = BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert("kind".to_string(), Json::Str("hapsim-o5-record".to_string()));
    root.insert("bundle".to_string(), Json::Str(request.bundle.clone()));
    root.insert(
        "out".to_string(),
        Json::Str(request.out.display().to_string()),
    );
    root.insert(
        "steps".to_string(),
        Json::Num(manifest.steps.len() as f64),
    );
    root.insert(
        "frames".to_string(),
        Json::Num(manifest.steps.len() as f64),
    );
    root.insert(
        "manifestSha256".to_string(),
        Json::Str(sha256_hex(&manifest_bytes)),
    );
    root.insert("exitCode".to_string(), Json::Num(0.0));
    let _ = cleanup;
    Ok((manifest.steps.len(), sha256_hex(&manifest_bytes), Json::Obj(root)))
}

fn event(session: &mut Session, line: String) {
    eprintln!("{line}");
    session.events.push(line);
}

fn sleep_ms(ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        std::thread::sleep((deadline - Instant::now()).min(Duration::from_millis(100)));
    }
}

/// `HAPSIM_O5_CLICK_SETTLE_MS` overrides the per-input settle time (tests use
/// it to shorten runs); `--timeout` can only lower it.
fn input_settle_ms(request: &RecordRequest, default_ms: u64) -> u64 {
    let settle_ms = std::env::var("HAPSIM_O5_CLICK_SETTLE_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(default_ms);
    request
        .timeout_ms
        .map_or(settle_ms, |limit| settle_ms.min(limit))
}

/// Bounds of a named node, or a collect failure naming the action.
fn node_bounds(tree: &Json, node_id: &str, action: &str) -> Result<(i64, i64, i64, i64), O5Error> {
    let node = find_node(tree, node_id).ok_or_else(|| {
        collect_failed(format!("UITree has no node '{node_id}' to {action}"))
    })?;
    node.get("attributes")
        .and_then(|a| a.get("bounds"))
        .and_then(Json::as_str)
        .and_then(parse_bounds)
        .ok_or_else(|| collect_failed(format!("node '{node_id}' has no bounds")))
}

fn node_center(tree: &Json, node_id: &str, action: &str) -> Result<(i64, i64), O5Error> {
    let (x0, y0, x1, y1) = node_bounds(tree, node_id, action)?;
    Ok(((x0 + x1) / 2, (y0 + y1) / 2))
}

/// The typed root's `pagePath` (empty when the dump has none).
fn page_path(tree: &Json) -> Option<&str> {
    fn walk<'a>(node: &'a Json, out: &mut Option<&'a str>) {
        if out.is_some() {
            return;
        }
        if let Some(attrs) = node.get("attributes") {
            if attrs.get("type").and_then(Json::as_str) == Some("root") {
                if let Some(path) = attrs.get("pagePath").and_then(Json::as_str) {
                    *out = Some(path);
                    return;
                }
            }
        }
        if let Some(Json::Arr(children)) = node.get("children") {
            for child in children {
                walk(child, out);
            }
        }
    }
    let mut out = None;
    walk(tree, &mut out);
    out
}

/// Fail-closed record-time assertions over the captured tree.  A mismatch is
/// `record-expect-failed` (exit 1): the device was collected successfully but
/// the recording does not show the state the fixed script promises.
fn check_expectations(
    id: &str,
    expect: &Expect,
    tree: &Json,
    canon: &str,
    previous_canon_sha: Option<&str>,
) -> Result<(), O5Error> {
    let mut problems = Vec::new();
    for line in expect.lines {
        if !canon.lines().any(|have| have == *line) {
            problems.push(format!("canonical line missing: {line}"));
        }
    }
    if let Some(want) = expect.page_path {
        match page_path(tree) {
            Some(have) if have == want => {}
            Some(have) => problems.push(format!("pagePath {have:?} != {want:?}")),
            None => problems.push(format!("pagePath missing (want {want:?})")),
        }
    }
    if expect.changed {
        let current = sha256_hex(canon.as_bytes());
        if previous_canon_sha == Some(current.as_str()) {
            problems.push("canonical text is unchanged from the previous capture".to_string());
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(O5Error::new(
        RECORD_EXPECT_FAILED,
        format!("step {id}: {}", problems.join("; ")),
        1,
    ))
}

fn make_work_dir() -> Result<PathBuf, O5Error> {
    let base = std::env::temp_dir();
    for attempt in 0..1024 {
        let path = base.join(format!(
            "hapsim-o5-record-{}-{}-{attempt}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(invalid("config", format!("work dir: {err}"))),
        }
    }
    Err(invalid("config", "cannot allocate a work dir"))
}

struct OutCleanup {
    path: PathBuf,
    armed: bool,
}

impl Drop for OutCleanup {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn write_0600(path: &Path, bytes: &[u8]) -> Result<(), O5Error> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|err| invalid("config", format!("{}: {err}", path.display())))?;
    file.write_all(bytes)
        .map_err(|err| invalid("config", format!("{}: {err}", path.display())))?;
    let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    Ok(())
}

// ---------------------------------------------------------------------------
// capture

fn dump_once(session: &mut Session, request: &RecordRequest) -> Result<Vec<u8>, O5Error> {
    let local = session.work.join("tree.json");
    let _ = fs::remove_file(&local);
    let out = hdc_shell(
        &session.hdc,
        &session.device,
        &format!("uitest dumpLayout -p {GUEST_TREE} -b {} -m false", request.bundle),
        session.timeout,
    );
    if out.spawn_error.is_some() {
        return Err(invalid("hdc-missing", "cannot execute hdc"));
    }
    if out.timed_out || !out.ok || !out.text().contains("DumpLayout saved to") {
        return Err(collect_failed(format!("uitest dumpLayout rc={}", out.exit_label())));
    }
    let recv = hdc_recv(
        &session.hdc,
        &session.device,
        GUEST_TREE,
        &local,
        session.timeout,
    );
    if recv.spawn_error.is_some() {
        return Err(invalid("hdc-missing", "cannot execute hdc"));
    }
    if recv.timed_out || !recv.ok {
        return Err(collect_failed(format!("file recv uitree rc={}", recv.exit_label())));
    }
    fs::read(&local).map_err(|err| {
        collect_failed(format!("cannot read uitree: {err}"))
    })
}

fn dump_stable_tree(
    session: &mut Session,
    request: &RecordRequest,
) -> Result<(Vec<u8>, Json, String, u32), O5Error> {
    let deadline = Instant::now() + Duration::from_millis(STABLE_WINDOW_MS);
    let mut polls = 0u32;
    loop {
        polls += 1;
        let first = dump_once(session, request)?;
        polls += 1;
        let second = dump_once(session, request)?;
        let parsed_first = parse_tree(&first)?;
        let parsed_second = parse_tree(&second)?;
        let canon_first =
            canonical_capped(&parsed_first).map_err(collect_failed)?;
        let canon_second =
            canonical_capped(&parsed_second).map_err(collect_failed)?;
        if canon_first == canon_second {
            return Ok((second, parsed_second, canon_second, polls));
        }
        if Instant::now() >= deadline {
            return Err(O5Error::new(
                RECORD_UNSTABLE,
                format!(
                    "UITree did not stabilize within {STABLE_WINDOW_MS} ms ({polls} dumps)"
                ),
                1,
            ));
        }
        sleep_ms(POLL_MS);
    }
}

fn parse_tree(bytes: &[u8]) -> Result<Json, O5Error> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| collect_failed("UITree is not UTF-8"))?;
    json::parse(text).map_err(|err| {
        collect_failed(format!("UITree JSON: {err}"))
    })
}

fn capture_step(
    session: &mut Session,
    request: &RecordRequest,
    seq: u32,
    id: &str,
    device_size: &mut Option<(u32, u32)>,
) -> Result<Captured, O5Error> {
    let started = Instant::now();
    let (raw, tree, canon, polls) = dump_stable_tree(session, request)?;

    let shot = capture_screenshot(session)?;
    let frame = decode_guest_png(&shot).map_err(|err| {
        collect_failed(format!("screenshot decode: {}", err.detail))
    })?;
    let (width, height) = (frame.width, frame.height);
    match *device_size {
        Some(known) if known != (width, height) => {
            return Err(collect_failed(format!(
                    "device frame changed size from {}x{} to {width}x{height}",
                    known.0, known.1
                )))
        }
        _ => *device_size = Some((width, height)),
    }
    let masks = vec![[0, 0, width as i64, STATUS_BAR_H.min(height as i64)]];
    let app = app_window_bounds(&tree, (0, 0, width as i64, height as i64));
    let (w, h, rgba, crop, applied_masks) = normalize(&frame, app, &masks)?;
    let png = encode_d1_png(w, h, &rgba)?;
    let frame_sha = sha256_hex(&png);

    let frame_rel = format!("frames/{seq:04}-{id}.png");
    write_0600(&session.out.join(&frame_rel), &png)?;
    let raw_rel = format!("uitree/{seq:04}-{id}.json");
    write_0600(&session.out.join(&raw_rel), &raw)?;
    let canon_rel = format!("uitree/{seq:04}-{id}.canon.txt");
    write_0600(&session.out.join(&canon_rel), canon.as_bytes())?;

    let log = capture_log(session, request)?;
    let (log_bytes, log_truncated) = truncate_log(log);
    let log_rel = format!("logs/{seq:04}-{id}.hilog.txt");
    write_0600(&session.out.join(&log_rel), &log_bytes)?;
    event(
        session,
        format!(
            "HAPSIM-RECORD-LOG seq={seq} lines={} truncated={}",
            String::from_utf8_lossy(&log_bytes).lines().count(),
            u8::from(log_truncated)
        ),
    );

    let step = Step {
        seq,
        id: id.to_string(),
        frame: FrameRef {
            path: frame_rel,
            sha256: frame_sha.clone(),
            width: w,
            height: h,
            crop,
            mask_rects: applied_masks,
        },
        uitree: TreeRef {
            raw: raw_rel,
            raw_sha256: None,
            canon: canon_rel,
            canon_sha256: sha256_hex(canon.as_bytes()),
        },
        // Logs are recorded evidence, but they are a `hilog -x` ring snapshot
        // (timestamps plus possible previous-run residue), so they are hashed
        // in SHA256SUMS and not in the deterministic manifest.  A manifest
        // that carried a log sha could never be byte-identical across two
        // runs, while the acceptance contract exempts logs exactly for this
        // reason.  Replay still verifies a log when a manifest references one.
        log: None,
        inputs: Vec::new(),
    };
    event(
        session,
        format!(
            "HAPSIM-RECORD-STEP seq={seq} id={} frame={seq} w={w} h={h} sha256={frame_sha} ui_sha256={}",
            hapsim_o5::sanitize_event_value(id),
            step.uitree.canon_sha256
        ),
    );
    Ok(Captured {
        step,
        tree,
        canon,
        raw_tree_bytes: raw,
        log_bytes,
        full_png: shot,
        capture_ms: started.elapsed().as_millis() as u64,
        tree_polls: polls,
    })
}

fn capture_screenshot(session: &mut Session) -> Result<Vec<u8>, O5Error> {
    let local = session.work.join("shot.png");
    let _ = fs::remove_file(&local);
    let shot = hdc_shell(
        &session.hdc,
        &session.device,
        &format!("snapshot_display -i 0 -f {GUEST_PNG} -t png"),
        session.timeout,
    );
    if shot.spawn_error.is_some() {
        return Err(invalid("hdc-missing", "cannot execute hdc"));
    }
    if shot.timed_out
        || !shot.ok
        || !shot.text().to_lowercase().contains("success: snapshot display")
    {
        return Err(collect_failed(format!("snapshot_display rc={}", shot.exit_label())));
    }
    let recv = hdc_recv(
        &session.hdc,
        &session.device,
        GUEST_PNG,
        &local,
        session.timeout,
    );
    if recv.spawn_error.is_some() {
        return Err(invalid("hdc-missing", "cannot execute hdc"));
    }
    if recv.timed_out || !recv.ok {
        return Err(collect_failed(format!("file recv screenshot rc={}", recv.exit_label())));
    }
    fs::read(&local)
        .map_err(|err| collect_failed(format!("screenshot: {err}")))
}

fn capture_log(session: &mut Session, request: &RecordRequest) -> Result<Vec<u8>, O5Error> {
    let out = hdc_shell(
        &session.hdc,
        &session.device,
        &format!("hilog -x -T {}", request.hilog_tag),
        session.timeout,
    );
    if out.spawn_error.is_some() {
        return Err(invalid("hdc-missing", "cannot execute hdc"));
    }
    if out.timed_out || !out.ok {
        return Err(collect_failed(format!("hilog rc={}", out.exit_label())));
    }
    let mut bytes = out.stdout;
    if !out.stderr.is_empty() {
        bytes.extend_from_slice(&out.stderr);
    }
    Ok(bytes)
}

fn truncate_log(mut bytes: Vec<u8>) -> (Vec<u8>, bool) {
    const MARKER: &[u8] = b"HAPSIM-RECORD-LOG-TRUNCATED\n";
    let mut truncated = false;
    let content_cap = LOG_MAX_BYTES - MARKER.len();
    if bytes.len() > content_cap {
        bytes.truncate(content_cap);
        truncated = true;
    }
    let mut lines = 0usize;
    let mut cut = bytes.len();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            lines += 1;
            if lines == LOG_MAX_LINES {
                cut = index + 1;
                truncated = true;
                break;
            }
        }
    }
    bytes.truncate(cut);
    if truncated {
        bytes.extend_from_slice(MARKER);
    }
    (bytes, truncated)
}

fn normalize(
    frame: &Frame,
    app: (i64, i64, i64, i64),
    masks: &[[i64; 4]],
) -> Result<(u32, u32, Vec<u8>, [i64; 4], Vec<[i64; 4]>), O5Error> {
    let (img_w, img_h) = (frame.width as i64, frame.height as i64);
    let x0 = app.0.clamp(0, img_w);
    let y0 = app.1.clamp(0, img_h);
    let x1 = app.2.clamp(x0, img_w);
    let y1 = app.3.clamp(y0, img_h);
    if x1 <= x0 || y1 <= y0 {
        return Err(collect_failed("app window bounds are empty"));
    }
    let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut pixels = Vec::with_capacity(cw * ch * 4);
    for y in 0..ch {
        let row = ((y0 as usize + y) * frame.width as usize + x0 as usize) * 4;
        pixels.extend_from_slice(&frame.rgba[row..row + cw * 4]);
    }
    let mut applied = Vec::new();
    for mask in masks {
        let mx0 = mask[0].max(x0);
        let my0 = mask[1].max(y0);
        let mx1 = mask[2].min(x1);
        let my1 = mask[3].min(y1);
        if mx1 <= mx0 || my1 <= my0 {
            continue;
        }
        applied.push(*mask);
        for y in my0..my1 {
            for x in mx0..mx1 {
                let at = (((y - y0) as usize * cw) + (x - x0) as usize) * 4;
                pixels[at..at + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    // The D1 caps are mandatory: a stored-deflate PNG of the full device
    // window exceeds 2 MiB.  Downscale deterministically (nearest neighbour)
    // until the encoded frame fits; `crop` still names the source rectangle.
    let mut scale = 1u32;
    loop {
        let (w, h) = ((cw as u32 / scale).max(1), (ch as u32 / scale).max(1));
        let rgba = if scale == 1 {
            pixels.clone()
        } else {
            downscale(&pixels, cw, scale, w, h)
        };
        match encode_d1_png(w, h, &rgba) {
            Ok(_) => {
                return Ok((w, h, rgba, [x0, y0, x1, y1], applied));
            }
            Err(err) => {
                if scale >= cw.max(ch) as u32 || scale >= 64 {
                    return Err(invalid(
                        hapsim_o5::RECORD_FRAME_TOO_LARGE,
                        format!("frame cannot fit the D1 caps: {}", err.detail),
                    ));
                }
                scale += 1;
            }
        }
    }
}

fn downscale(pixels: &[u8], src_w: usize, scale: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let sy = y * scale as usize;
        for x in 0..w as usize {
            let sx = x * scale as usize;
            let at = (sy * src_w + sx) * 4;
            out.extend_from_slice(&pixels[at..at + 4]);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// environment / record-info

fn hdc_text(session: &Session, command: &str) -> String {
    let out = hdc_shell(&session.hdc, &session.device, command, session.timeout);
    if out.spawn_error.is_some() || out.timed_out || !out.ok {
        return String::new();
    }
    out.text().trim().to_string()
}

/// Roots a `--profile` path identity may be expressed against: the checkout
/// root (or pack root) that the built-in profile search directories live
/// under.  These come from the running executable and the environment, never
/// from the process cwd, so the same profile keeps the same identity when a
/// recording is started somewhere else.  Package/host-local anchors are
/// allowed too; only paths outside every anchor are unexpressible.
fn profile_anchors() -> Vec<PathBuf> {
    let mut anchors: Vec<PathBuf> = Vec::new();
    if let Some(root) = hapsim_dscore::dev_repo_root() {
        anchors.push(root);
    }
    for dir in hapsim_profile::search_dirs() {
        let mut base = dir;
        if base.ends_with("lib/hapsim/config/profiles") {
            for _ in 0..4 {
                base.pop();
            }
        } else if base.ends_with("config/profiles") {
            base.pop();
            base.pop();
        }
        if !anchors.contains(&base) {
            anchors.push(base);
        }
    }
    anchors
}

/// The manifest identity for `--profile`.  A name stays a name and a relative
/// path is stored as written; an absolute path is rewritten relative to the
/// longest matching stable anchor (e.g. `/repo/config/profiles/phone.json` ->
/// `config/profiles/phone.json`).  A path that cannot be expressed against any
/// anchor (for instance one outside the checkout) is not faked: the field
/// becomes empty and the host-local original stays in `record-info.json`.
/// `cwd` is the directory the recorder was started in.  It cannot change the
/// result -- an absolute spec resolves as given and a relative spec is stored
/// verbatim -- and is passed in (not read here) so that property is directly
/// testable: two recordings from different directories must agree.
fn profile_identity(spec: &str, cwd: &Path) -> String {
    if !hapsim_profile::spec_is_path(spec) {
        return spec.to_string();
    }
    let given = Path::new(spec);
    if given.is_relative() {
        return spec.to_string();
    }
    let Ok(real) = fs::canonicalize(cwd.join(given)) else {
        return String::new();
    };
    let mut best: Option<(usize, PathBuf)> = None;
    for anchor in profile_anchors() {
        let Ok(anchor) = fs::canonicalize(&anchor) else {
            continue;
        };
        let Ok(rel) = real.strip_prefix(&anchor) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let depth = anchor.as_os_str().len();
        if best.as_ref().map_or(true, |(seen, _)| depth > *seen) {
            best = Some((depth, rel.to_path_buf()));
        }
    }
    match best {
        Some((_, rel)) => rel.to_string_lossy().replace('\\', "/"),
        None => String::new(),
    }
}

fn gather_environment(
    session: &Session,
    request: &RecordRequest,
) -> Result<Environment, O5Error> {
    let hdc_version = run_command(&session.hdc, &["version".to_string()], session.timeout);
    let hdc_version = if hdc_version.spawn_error.is_some() || !hdc_version.ok {
        String::new()
    } else {
        hdc_version
            .text()
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let software = hdc_text(session, "param get const.product.software.version");
    let api = hdc_text(session, "param get const.ohos.apiversion");
    let abi = hdc_text(session, "param get const.product.cpu.abilist");
    let (profile_path, profile_sha256) = if hapsim_profile::spec_is_path(&request.profile) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let identity = profile_identity(&request.profile, &cwd);
        match fs::read(&request.profile) {
            Ok(bytes) => (identity, sha256_hex(&bytes)),
            Err(_) => (identity, String::new()),
        }
    } else {
        (request.profile.clone(), String::new())
    };
    Ok(Environment {
        emulator: "unknown".into(),
        hdc: hdc_version,
        uitest: "unknown".into(),
        sign_tool: "unknown".into(),
        system_image: ImageRef {
            api_version: api,
            abi,
            version: software,
            sha256: String::new(),
        },
        profile_path,
        profile_sha256,
    })
}

fn step_info(
    seq: u32,
    id: &str,
    capture_ms: u64,
    tree_polls: u32,
    log_lines: usize,
) -> Json {
    let mut obj = BTreeMap::new();
    obj.insert("seq".to_string(), Json::Num(seq as f64));
    obj.insert("id".to_string(), Json::Str(id.to_string()));
    obj.insert("captureMs".to_string(), Json::Num(capture_ms as f64));
    obj.insert("treePolls".to_string(), Json::Num(tree_polls as f64));
    obj.insert("logLines".to_string(), Json::Num(log_lines as f64));
    Json::Obj(obj)
}

fn record_info(
    start: Instant,
    device: &str,
    hap_path: &Path,
    profile_spec: &str,
    manifest: &Manifest,
    steps: &[Json],
    events: &[(u32, u64)],
) -> Result<Vec<u8>, O5Error> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let hostname = fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    let mut root = BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert(
        "kind".to_string(),
        Json::Str("hapsim-o5-record-info".to_string()),
    );
    root.insert("recordedAt".to_string(), Json::Str(iso8601(now)));
    root.insert(
        "durationMs".to_string(),
        Json::Num(start.elapsed().as_millis() as u64 as f64),
    );
    root.insert("hostname".to_string(), Json::Str(hostname));
    root.insert(
        "deviceIdSha256".to_string(),
        Json::Str(sha256_hex(device.as_bytes())),
    );
    root.insert(
        "bundle".to_string(),
        Json::Str(manifest.bundle.clone()),
    );
    // The source HAP and profile specs are host-local and volatile, so they
    // live only in this audit-only file; the deterministic manifest keeps the
    // sha/size and the anchor-relative profile identity.
    root.insert(
        "hapPath".to_string(),
        Json::Str(hap_path.display().to_string()),
    );
    root.insert(
        "profilePath".to_string(),
        Json::Str(profile_spec.to_string()),
    );
    root.insert("steps".to_string(), Json::Arr(steps.to_vec()));
    let events_json = events
        .iter()
        .map(|(seq, t_ms)| {
            let mut obj = BTreeMap::new();
            obj.insert("seq".to_string(), Json::Num(*seq as f64));
            obj.insert("tMs".to_string(), Json::Num(*t_ms as f64));
            Json::Obj(obj)
        })
        .collect();
    root.insert("events".to_string(), Json::Arr(events_json));
    Ok(to_bytes(&Json::Obj(root)))
}

fn iso8601(epoch: u64) -> String {
    let days = (epoch / 86_400) as i64;
    let secs = epoch % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

fn provenance_run_json(
    request: &RecordRequest,
    device: &str,
    manifest: &Manifest,
    info_bytes: &[u8],
) -> Json {
    let mut root = BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert("viaEmulator".to_string(), Json::Bool(true));
    root.insert("bundle".to_string(), Json::Str(request.bundle.clone()));
    root.insert("module".to_string(), Json::Str(request.module.clone()));
    root.insert("ability".to_string(), Json::Str(request.ability.clone()));
    root.insert(
        "hapSha256".to_string(),
        Json::Str(manifest.hap_sha256.clone()),
    );
    root.insert(
        "deviceSha256".to_string(),
        Json::Str(sha256_hex(device.as_bytes())),
    );
    root.insert(
        "evidenceDir".to_string(),
        Json::Str("emulator/evidence".to_string()),
    );
    let mut evidence = BTreeMap::new();
    for (name, rel) in [
        ("screenshot", "emulator/evidence/screenshot.png"),
        ("uitree", "emulator/evidence/uitree.json"),
        ("hilog", "emulator/evidence/hilog.txt"),
    ] {
        let mut entry = BTreeMap::new();
        entry.insert("path".to_string(), Json::Str(rel.to_string()));
        let sha = fs::read(request.out.join(rel))
            .map(|bytes| sha256_hex(&bytes))
            .unwrap_or_default();
        entry.insert("sha256".to_string(), Json::Str(sha));
        evidence.insert(name.to_string(), Json::Obj(entry));
    }
    root.insert("evidence".to_string(), Json::Obj(evidence));
    root.insert(
        "recordInfoSha256".to_string(),
        Json::Str(sha256_hex(info_bytes)),
    );
    root.insert("appStarted".to_string(), Json::Bool(true));
    root.insert("exitCode".to_string(), Json::Num(0.0));
    Json::Obj(root)
}

/// SHA256SUMS over every regular file under `root`, excluding SHA256SUMS.
fn sums_for_tree(root: &Path) -> Result<String, O5Error> {
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    files.sort();
    let mut out = String::new();
    for rel in files {
        if rel == "SHA256SUMS" {
            continue;
        }
        let bytes = fs::read(root.join(&rel))
            .map_err(|err| invalid("config", format!("{rel}: {err}")))?;
        out.push_str(&sha256_hex(&bytes));
        out.push_str("  ");
        out.push_str(&rel);
        out.push('\n');
    }
    Ok(out)
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), O5Error> {
    for entry in
        fs::read_dir(dir).map_err(|err| invalid("config", format!("{}: {err}", dir.display())))?
    {
        let entry =
            entry.map_err(|err| invalid("config", format!("{}: {err}", dir.display())))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|err| invalid("config", format!("{}: {err}", path.display())))?;
        if meta.file_type().is_symlink() {
            return Err(invalid(
                "config",
                format!("refusing to hash symlink {}", path.display()),
            ));
        }
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| invalid("config", "path escaped the output dir"))?
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_truncation_is_visible_and_bounded() {
        let (bytes, truncated) = truncate_log(b"a\nb\nc\n".to_vec());
        assert!(!truncated);
        assert_eq!(bytes, b"a\nb\nc\n");
        let mut big = vec![b'x'; LOG_MAX_BYTES + 10];
        big.push(b'\n');
        let (bytes, truncated) = truncate_log(big);
        assert!(truncated);
        assert!(bytes.len() <= LOG_MAX_BYTES);
        assert!(bytes.ends_with(b"HAPSIM-RECORD-LOG-TRUNCATED\n"));
        let many = "x\n".repeat(LOG_MAX_LINES + 5).into_bytes();
        let (bytes, truncated) = truncate_log(many);
        assert!(truncated);
        assert_eq!(String::from_utf8_lossy(&bytes).lines().count(), LOG_MAX_LINES + 1);
    }

    #[test]
    fn profile_identity_keeps_names_and_relative_specs() {
        // A name is not a path and a relative spec is already host-neutral.
        assert_eq!(profile_identity("phone", Path::new("/tmp")), "phone");
        assert_eq!(
            profile_identity("config/profiles/phone.json", Path::new("/tmp")),
            "config/profiles/phone.json"
        );
    }

    #[test]
    fn profile_identity_rewrites_an_absolute_checkout_path() {
        let root = hapsim_dscore::dev_repo_root().expect("tests run inside the checkout");
        let spec = root.join("config/profiles/phone.json");
        assert_eq!(
            profile_identity(&spec.display().to_string(), Path::new("/")),
            "config/profiles/phone.json"
        );
        // Outside every anchor the identity is not faked: the audit-only
        // record-info.json keeps the host-local original instead.
        let missing = std::env::temp_dir().join(format!(
            "hapsim-profile-{}-never-created.json",
            std::process::id()
        ));
        assert_eq!(
            profile_identity(&missing.display().to_string(), Path::new("/")),
            ""
        );
    }

    #[test]
    fn profile_identity_is_byte_stable_across_working_directories() {
        let root = hapsim_dscore::dev_repo_root().expect("tests run inside the checkout");
        let spec = root.join("config/profiles/phone.json").display().to_string();
        // Two recordings started from different directories must write the
        // same manifest bytes: the identity is anchor-relative, never cwd.
        let from_checkout = profile_identity(&spec, root.as_path());
        let from_elsewhere = profile_identity(&spec, Path::new("/tmp"));
        assert_eq!(from_checkout, from_elsewhere);
        assert_eq!(from_checkout, "config/profiles/phone.json");
    }

    #[test]
    fn iso8601_epoch_zero_and_a_known_date() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn scaling_is_nearest_neighbour_and_shrinks() {
        let px = vec![
            1, 2, 3, 4, 5, 6, 7, 8, //
            9, 10, 11, 12, 13, 14, 15, 16, //
        ];
        let out = downscale(&px, 2, 2, 1, 1);
        assert_eq!(out, vec![1, 2, 3, 4]);
    }
}
