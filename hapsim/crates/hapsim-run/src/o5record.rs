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
use std::ffi::{OsStr, OsString};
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
    O5Error, EMULATOR_START_FAILED, EMULATOR_STOP_FAILED, O5_SKIP_MISSING_DISPLAY,
    O5_SKIP_MISSING_EMULATOR, O5_SKIP_MISSING_INSTANCE, O5_SKIP_MISSING_KVM, O5_SKIP_MISSING_TOOLS,
    RECORD_APP_NOT_ALLOWED, RECORD_EXPECT_FAILED, RECORD_OUT_EXISTS, RECORD_SELFCHECK_FAILED,
    RECORD_STEPS_INVALID, RECORD_TIMEOUT, RECORD_UNSTABLE, UNINSTALL_FAILED,
};
use hapsim_profile::json::{self, Json};

use crate::emulator::{
    executable_path, hdc_recv, hdc_shell, install, launch, output_summary, parse_targets,
    path_lookup, resolve_hdc, run_command, select_device, settle, uninstall, wait_for_app,
    EmulatorPackage, Failure, InstallOutcome, HDC_MISSING,
};

/// The app whose fixed built-in step scripts remain available without a file.
const COMPLEX_BUNDLE: &str = "com.hapsim.p6complex";
/// Unattended step-script limits (P7-B ③).
const STEPS_MAX_BYTES: u64 = 1024 * 1024;
const STEPS_MAX_LINES: usize = 4096;
const STEPS_MAX_ACTIONS: usize = 64;
const STEP_TOKEN_MAX: usize = 64;
const CANON_LINE_MAX: usize = 512;
const PAGE_PATH_MAX: usize = 128;
const VELOCITY_MIN: u64 = 200;
const VELOCITY_MAX: u64 = 40_000;
/// Default whole-run cap for `--unattended` (seconds).
pub const DEFAULT_MAX_RUNTIME_SECS: u64 = 900;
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
    /// `None` means "not given": complex uses `Default`, any other app must
    /// find an `o5-steps.txt` next to its entry HAP.
    pub steps: Option<RecordSteps>,
    /// P7-B ③: explicit step-script file (mutually exclusive with `steps`).
    pub steps_file: Option<PathBuf>,
    /// P7-B ③: start/stop the emulator, install, record, uninstall and prove
    /// absence in one command.
    pub unattended: bool,
    /// Override for `tools/emulator/start.sh`.
    pub emulator_start: Option<PathBuf>,
    /// Whole-run cap for `--unattended` (per device command stays `timeout_ms`).
    pub max_runtime_ms: Option<u64>,
}

/// How far the unattended driver has to roll back, and which packages to
/// probe: install is strictly in order, so a prefix of `packages` was
/// installed.
#[derive(Debug, Default)]
struct RecordProgress {
    installed: usize,
}

/// The one stdout document and the process exit code.
#[derive(Debug, Clone)]
pub struct RecordResult {
    pub document: Json,
    pub exit: u8,
}

/// Record-time expectation for one captured step.  These are assertions made
/// against the live UITree; they are not stored in the manifest.
#[derive(Debug, Clone, Default)]
struct Expect {
    /// Exact canonical lines (`id|type|text`) that must be present.
    lines: Vec<String>,
    /// The typed root's `pagePath` must equal this value.
    page_path: Option<String>,
    /// The canonical text must differ from the previous capture.
    changed: bool,
}

impl Expect {
    fn new(lines: &[&str], page_path: Option<&str>) -> Expect {
        Expect {
            lines: lines.iter().map(|line| (*line).to_string()).collect(),
            page_path: page_path.map(str::to_string),
            changed: false,
        }
    }
}

#[derive(Debug, Clone)]
enum PlanStep {
    Capture { id: String, expect: Expect },
    Click(String),
    /// A named key event (only `Back` today), sent with `uitest uiInput keyEvent`.
    Key(String),
    /// A vertical swipe inside a node, from 95% to 5% of its height.
    Swipe {
        id: String,
        /// uitest uiInput swipe's velocity (200..=40000).
        velocity: u64,
    },
}

impl PlanStep {
    fn capture(id: &str) -> PlanStep {
        PlanStep::Capture {
            id: id.to_string(),
            expect: Expect::default(),
        }
    }

    fn capture_with(id: &str, expect: Expect) -> PlanStep {
        PlanStep::Capture {
            id: id.to_string(),
            expect,
        }
    }
}

/// The resolved step script: what to run plus the identity stored in the
/// manifest (`recordScript.path/sha256`).
#[derive(Debug)]
struct Script {
    plan: Vec<PlanStep>,
    path: String,
    sha256: String,
}

/// The home page as it must look before any input.
///
/// Shared on purpose: the six-step chain uses it to prove the recording starts
/// on the Index page, and `short` uses it because P7-A's two-frame replay
/// starts from the same state.  The sharing is not accidental -- a divergence
/// between the two scripts here would silently change what "P7-A replays
/// byte-for-byte" means -- so `short_plan_pins_the_p7a_assertion_combo` fails
/// if the plan shape changes.
fn home_initial() -> Expect {
    Expect::new(
        &[
            "p6_home_title|Text|P6 COMPLEX HOME",
            "p6_home_count|Text|P6-COUNT: 0",
            "p6_item_0|Button|OPEN alpha",
        ],
        Some("pages/Index"),
    )
}

/// Back from Detail: the app returns to Index and the counter is untouched
/// (this chain never taps `p6_home_tap`).
fn home_back() -> Expect {
    Expect::new(
        &[
            "p6_home_title|Text|P6 COMPLEX HOME",
            "p6_home_count|Text|P6-COUNT: 0",
            "p6_home_settings|Button|SETTINGS",
        ],
        Some("pages/Index"),
    )
}

fn builtin_plan(steps: RecordSteps) -> Vec<PlanStep> {
    match steps {
        RecordSteps::Default => vec![
            PlanStep::capture_with("01-home-initial", home_initial()),
            PlanStep::Click("p6_item_0".into()),
            PlanStep::capture_with(
                "02-detail",
                Expect::new(
                    &[
                        "p6_detail_title|Text|P6 DETAIL",
                        "p6_detail_item|Text|P6-DETAIL-ITEM: alpha",
                        "p6_detail_field|Text|P6-DETAIL-FIELD: region=east",
                    ],
                    Some("pages/Detail"),
                ),
            ),
            PlanStep::Key("Back".into()),
            PlanStep::capture_with("03-home-back", home_back()),
            PlanStep::Click("p6_home_settings".into()),
            PlanStep::capture_with(
                "04-settings",
                Expect::new(
                    &[
                        "p6_settings_title|Text|P6 SETTINGS",
                        "p6_settings_state|Text|P6-SETTINGS-STATE: off",
                    ],
                    Some("pages/Settings"),
                ),
            ),
            PlanStep::Click("p6_settings_toggle".into()),
            PlanStep::capture_with(
                "05-settings-toggle",
                Expect::new(
                    &["p6_settings_state|Text|P6-SETTINGS-STATE: on"],
                    Some("pages/Settings"),
                ),
            ),
            PlanStep::Swipe {
                id: "p6_settings_rows".into(),
                velocity: 20_000,
            },
            PlanStep::capture_with(
                "06-settings-scrolled",
                Expect {
                    lines: vec![
                        "p6_settings_state|Text|P6-SETTINGS-STATE: on".into(),
                        "p6_settings_tail|Text|P6-SETTINGS-TAIL".into(),
                    ],
                    page_path: Some("pages/Settings".into()),
                    changed: true,
                },
            ),
        ],
        RecordSteps::Short => vec![
            PlanStep::capture_with("01-home-initial", home_initial()),
            PlanStep::Click("p6_home_tap".into()),
            PlanStep::capture("02-home-tap"),
        ],
        RecordSteps::None => vec![PlanStep::capture("01-initial")],
    }
}

fn script_for(steps: RecordSteps) -> (&'static str, &'static str) {
    match steps {
        RecordSteps::Default => (CHAIN_SCRIPT_ID, CHAIN_SCRIPT_BODY),
        RecordSteps::Short => (SHORT_SCRIPT_ID, SHORT_SCRIPT_BODY),
        RecordSteps::None => (NONE_SCRIPT_ID, NONE_SCRIPT_BODY),
    }
}

fn builtin_script(steps: RecordSteps) -> Script {
    let (id, body) = script_for(steps);
    Script {
        plan: builtin_plan(steps),
        path: id.to_string(),
        sha256: sha256_hex(body.as_bytes()),
    }
}

// ---------------------------------------------------------------------------
// step-script file parsing (untrusted input)

fn steps_invalid(line: Option<usize>, detail: impl Into<String>) -> O5Error {
    let detail = detail.into();
    match line {
        Some(number) => invalid(RECORD_STEPS_INVALID, format!("line {number}: {detail}")),
        None => invalid(RECORD_STEPS_INVALID, detail),
    }
}

fn valid_step_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= STEP_TOKEN_MAX
        && value
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn valid_page_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= PAGE_PATH_MAX
        && !value.starts_with('/')
        && !value.split('/').any(|part| part.is_empty() || part == "." || part == "..")
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'))
}

fn valid_canon_line(value: &str) -> bool {
    if value.is_empty() || value.len() > CANON_LINE_MAX {
        return false;
    }
    if value
        .chars()
        .any(|c| (c as u32) < 0x20 || (c as u32) == 0x7f)
    {
        return false;
    }
    let mut fields = value.splitn(3, '|');
    let (Some(id), Some(kind), Some(_text)) = (fields.next(), fields.next(), fields.next()) else {
        return false;
    };
    if !valid_step_token(id) || id.len() > STEP_TOKEN_MAX {
        return false;
    }
    !kind.is_empty()
        && kind.len() <= 32
        && kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Split `s` at the first whitespace run: `(first, rest-without-leading-ws)`.
fn split_first(s: &str) -> Option<(&str, &str)> {
    let at = s.find(char::is_whitespace)?;
    let (first, rest) = s.split_at(at);
    Some((first, rest.trim_start()))
}

/// Parse the text step format.  Actions and assertions are validated against
/// the documented whitelists; every failure is `record-steps-invalid` naming
/// the 1-based line.  Assertions may appear before or after their capture.
fn parse_steps_text(text: &str) -> Result<Vec<PlanStep>, O5Error> {
    enum Raw {
        Capture(String),
        Click(String),
        Key(String),
        Swipe(String, u64),
    }
    let mut actions: Vec<(usize, Raw)> = Vec::new();
    let mut expects: Vec<(usize, String, String)> = Vec::new();
    let mut pages: Vec<(usize, String, String)> = Vec::new();
    // `lines()` ignores a trailing newline, so a file with exactly
    // STEPS_MAX_LINES lines is accepted.
    if text.lines().count() > STEPS_MAX_LINES {
        return Err(steps_invalid(None, format!("more than {STEPS_MAX_LINES} lines")));
    }
    for (index, raw_line) in text.split('\n').enumerate() {
        let number = index + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line
            .chars()
            .any(|c| ((c as u32) < 0x20 && c != '\t') || (c as u32) == 0x7f)
        {
            return Err(steps_invalid(Some(number), "control character"));
        }
        let (verb, rest) = match split_first(line) {
            Some(parts) => parts,
            None => return Err(steps_invalid(Some(number), "missing action argument")),
        };
        match verb {
            "capture" => {
                if !valid_step_token(rest) || rest.contains(char::is_whitespace) {
                    return Err(steps_invalid(Some(number), "capture needs one valid step id"));
                }
                actions.push((number, Raw::Capture(rest.to_string())));
            }
            "click" => {
                if !valid_step_token(rest) || rest.contains(char::is_whitespace) {
                    return Err(steps_invalid(Some(number), "click needs one valid node id"));
                }
                actions.push((number, Raw::Click(rest.to_string())));
            }
            "key" => {
                if !valid_step_token(rest) || rest.contains(char::is_whitespace) {
                    return Err(steps_invalid(Some(number), "key needs one valid key name"));
                }
                actions.push((number, Raw::Key(rest.to_string())));
            }
            "swipe" => {
                let (id, tail) = split_first(rest)
                    .ok_or_else(|| steps_invalid(Some(number), "swipe needs <node-id> <velocity>"))?;
                if !valid_step_token(id) || tail.contains(char::is_whitespace) {
                    return Err(steps_invalid(
                        Some(number),
                        "swipe needs <node-id> <velocity>",
                    ));
                }
                let velocity = tail.parse::<u64>().map_err(|_| {
                    steps_invalid(Some(number), "swipe velocity is not a number")
                })?;
                if !(VELOCITY_MIN..=VELOCITY_MAX).contains(&velocity) {
                    return Err(steps_invalid(
                        Some(number),
                        format!("swipe velocity {velocity} is outside {VELOCITY_MIN}..={VELOCITY_MAX}"),
                    ));
                }
                actions.push((number, Raw::Swipe(id.to_string(), velocity)));
            }
            "expect" => {
                let (id, canon) = split_first(rest).ok_or_else(|| {
                    steps_invalid(Some(number), "expect needs <step-id> <canonical line>")
                })?;
                if !valid_step_token(id) {
                    return Err(steps_invalid(Some(number), "expect has an invalid step id"));
                }
                if !valid_canon_line(canon) {
                    return Err(steps_invalid(
                        Some(number),
                        "expect canonical line must be <id>|<type>|<text> within the limits",
                    ));
                }
                expects.push((number, id.to_string(), canon.to_string()));
            }
            "page" => {
                let (id, path) = split_first(rest)
                    .ok_or_else(|| steps_invalid(Some(number), "page needs <step-id> <pagePath>"))?;
                if !valid_step_token(id) {
                    return Err(steps_invalid(Some(number), "page has an invalid step id"));
                }
                if !valid_page_path(path) || path.contains(char::is_whitespace) {
                    return Err(steps_invalid(Some(number), "page has an invalid pagePath"));
                }
                pages.push((number, id.to_string(), path.to_string()));
            }
            other => {
                return Err(steps_invalid(
                    Some(number),
                    format!("unknown action '{other}' (capture|click|key|swipe|expect|page)"),
                ))
            }
        }
    }
    if actions.is_empty() {
        return Err(steps_invalid(None, "script has no steps"));
    }
    if actions.len() > STEPS_MAX_ACTIONS {
        return Err(steps_invalid(
            None,
            format!("{} steps exceeds the {STEPS_MAX_ACTIONS}-step limit", actions.len()),
        ));
    }
    let mut captured: Vec<String> = Vec::new();
    for (_, raw) in &actions {
        if let Raw::Capture(id) = raw {
            if captured.contains(id) {
                return Err(steps_invalid(None, format!("duplicate step id '{id}'")));
            }
            captured.push(id.clone());
        }
    }
    let mut attached: BTreeMap<String, Expect> = BTreeMap::new();
    for (number, id, line) in expects {
        if !captured.contains(&id) {
            return Err(steps_invalid(
                Some(number),
                format!("expect names unknown step '{id}'"),
            ));
        }
        attached.entry(id).or_default().lines.push(line);
    }
    for (number, id, path) in pages {
        if !captured.contains(&id) {
            return Err(steps_invalid(
                Some(number),
                format!("page names unknown step '{id}'"),
            ));
        }
        let entry = attached.entry(id).or_default();
        if entry.page_path.replace(path).is_some() {
            return Err(steps_invalid(
                Some(number),
                "page is given twice for the same step",
            ));
        }
    }
    let mut plan = Vec::with_capacity(actions.len());
    for (_, raw) in actions {
        match raw {
            Raw::Capture(id) => {
                let expect = attached.remove(&id).unwrap_or_default();
                plan.push(PlanStep::Capture { id, expect });
            }
            Raw::Click(id) => plan.push(PlanStep::Click(id)),
            Raw::Key(key) => plan.push(PlanStep::Key(key)),
            Raw::Swipe(id, velocity) => plan.push(PlanStep::Swipe { id, velocity }),
        }
    }
    Ok(plan)
}

/// Resolve a step-script file: size/line limits, then realpath containment
/// under the app tree (`tools/apps/`).  Script files are never followed: every
/// symlink (even one whose target is inside the tree) is refused by
/// `symlink_metadata` before the realpath check, unlike the entry-HAP rule,
/// which canonicalizes and accepts an inside target.  The parser only reads
/// this one file; it never follows a path named inside it and has no include
/// mechanism.
fn load_steps_file(
    file: &Path,
    apps_root: &Path,
    repo_root: Option<&Path>,
) -> Result<Script, O5Error> {
    let meta = fs::symlink_metadata(file).map_err(|err| {
        steps_invalid(None, format!("{}: {err}", file.display()))
    })?;
    if !meta.is_file() {
        return Err(steps_invalid(
            None,
            format!("{} is not a regular file", file.display()),
        ));
    }
    if meta.len() > STEPS_MAX_BYTES {
        return Err(steps_invalid(
            None,
            format!("{} is {} bytes (limit {STEPS_MAX_BYTES})", file.display(), meta.len()),
        ));
    }
    let real = fs::canonicalize(file)
        .map_err(|err| steps_invalid(None, format!("{}: {err}", file.display())))?;
    if !real.starts_with(apps_root) {
        return Err(steps_invalid(
            None,
            format!("{} resolves outside tools/apps", file.display()),
        ));
    }
    let bytes = fs::read(&real)
        .map_err(|err| steps_invalid(None, format!("{}: {err}", real.display())))?;
    if bytes.len() as u64 > STEPS_MAX_BYTES {
        return Err(steps_invalid(
            None,
            format!("{} grew past {STEPS_MAX_BYTES} bytes", real.display()),
        ));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| steps_invalid(None, "script is not UTF-8"))?;
    let plan = parse_steps_text(text)?;
    let identity = repo_root
        .and_then(|root| real.strip_prefix(root).ok())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .or_else(|| {
            real.strip_prefix(apps_root)
                .ok()
                .map(|rel| format!("tools/apps/{}", rel.to_string_lossy().replace('\\', "/")))
        })
        .unwrap_or_else(|| {
            file.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "o5-steps.txt".to_string())
        });
    Ok(Script {
        plan,
        path: identity,
        sha256: sha256_hex(&bytes),
    })
}

/// The structural app-selection predicate: `entry_hap`'s realpath must be
/// inside `apps_root`.  A symlink that resolves outside is refused; a path
/// that cannot be resolved is refused rather than guessed.
fn resolve_inside_apps(apps_root: &Path, entry_hap: &Path) -> Result<PathBuf, O5Error> {
    let real = fs::canonicalize(entry_hap).map_err(|err| {
        invalid(
            RECORD_APP_NOT_ALLOWED,
            format!("entry HAP {} cannot be resolved: {err}", entry_hap.display()),
        )
    })?;
    if !real.starts_with(apps_root) {
        return Err(invalid(
            RECORD_APP_NOT_ALLOWED,
            format!("entry HAP {} is outside tools/apps", entry_hap.display()),
        ));
    }
    Ok(real)
}

/// Structural app selection: the entry HAP's realpath must live under the
/// repository `tools/apps/`, and its metadata must name the requested bundle.
fn check_app_allowed(
    entry_hap: &Path,
    bundle: &str,
) -> Result<(PathBuf, Option<PathBuf>), O5Error> {
    let repo_root = hapsim_dscore::dev_repo_root();
    let apps = repo_root
        .as_ref()
        .map(|root| root.join("tools").join("apps"))
        .and_then(|apps| fs::canonicalize(&apps).ok())
        .ok_or_else(|| {
            invalid(
                RECORD_APP_NOT_ALLOWED,
                "cannot locate the repository tools/apps directory",
            )
        })?;
    let real = resolve_inside_apps(&apps, entry_hap)?;
    let preflight =
        hapsim_hap::preflight_with(&real, hapsim_hap::PreflightMode::EmulatorPackage).map_err(
            |err| {
                invalid(
                    RECORD_APP_NOT_ALLOWED,
                    format!("entry HAP metadata is not acceptable: {err}"),
                )
            },
        )?;
    if preflight.bundle_name != bundle {
        // Library-layer depth only: the CLI rejects an explicit `--bundle`
        // mismatch as `hap-bundle-mismatch` first, and derives the bundle from
        // this HAP otherwise, so this branch is unreachable from the CLI.
        return Err(invalid(
            RECORD_APP_NOT_ALLOWED,
            format!(
                "bundle '{bundle}' does not match the entry HAP app.bundleName '{}'",
                preflight.bundle_name
            ),
        ));
    }
    let repo_root = repo_root.and_then(|root| fs::canonicalize(root).ok());
    Ok((apps, repo_root))
}

/// Pick the plan: an explicit file, the complex built-ins, or (for any other
/// app) the `o5-steps.txt` next to the entry HAP.  Nothing is ever fabricated.
fn resolve_script(
    request: &RecordRequest,
    apps_root: &Path,
    repo_root: Option<&Path>,
) -> Result<Script, O5Error> {
    if let Some(file) = &request.steps_file {
        if request.steps.is_some() {
            return Err(invalid(
                "config",
                "--steps-file and --steps are mutually exclusive",
            ));
        }
        return load_steps_file(file, apps_root, repo_root);
    }
    if request.bundle == COMPLEX_BUNDLE {
        return Ok(builtin_script(request.steps.unwrap_or(RecordSteps::Default)));
    }
    if request.steps.is_some() {
        return Err(invalid(
            "config",
            format!(
                "--steps built-ins belong to {COMPLEX_BUNDLE}; pass --steps-file or an o5-steps.txt"
            ),
        ));
    }
    let entry = &request.packages[request.entry];
    let dir = entry.hap.parent().unwrap_or_else(|| Path::new("."));
    let candidate = dir.join("o5-steps.txt");
    if !candidate.exists() {
        return Err(invalid(
            "config",
            format!(
                "no step script for '{}': pass --steps-file FILE or add {}",
                request.bundle,
                candidate.display()
            ),
        ));
    }
    load_steps_file(&candidate, apps_root, repo_root)
}

struct Session {
    hdc: PathBuf,
    device: String,
    timeout: Duration,
    events: Vec<String>,
    work: PathBuf,
    out: PathBuf,
    /// Whole-run cap (unattended only); checked at phase/step boundaries.
    deadline: Option<Instant>,
    max_runtime_ms: Option<u64>,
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
    if request.unattended {
        record_unattended(request, start)
    } else {
        record_manual(request, start)
    }
}

fn record_manual(request: &RecordRequest, start: Instant) -> RecordResult {
    let mut progress = RecordProgress::default();
    match record_inner(request, start, &mut progress, None) {
        Ok((steps, manifest_sha, document)) => {
            eprintln!(
                "HAPSIM-RECORD-DONE steps={steps} frames={steps} out={} manifest_sha256={manifest_sha}",
                hapsim_o5::sanitize_event_value(&request.out.display().to_string())
            );
            RecordResult { document, exit: 0 }
        }
        Err(error) => record_failure(request, &error),
    }
}

/// The failure event plus the one stdout document every failed record emits.
fn record_failure(request: &RecordRequest, error: &O5Error) -> RecordResult {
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

/// Unattended ends either with a typed error or with an explicit environment
/// skip (`HAPSIM-O5-SKIPPED`), which has its own exit-0 opt-in.
enum UnattendedEnd {
    Error(O5Error),
    Skipped(&'static str),
}

fn allow_emu_skip() -> bool {
    std::env::var("HAPSIM_ALLOW_EMU_SKIP").as_deref() == Ok("1")
}

/// A skip is a single stderr line and no OK/DONE event; the exit is 2 unless
/// the shared `HAPSIM_ALLOW_EMU_SKIP=1` soft-gate switch is set.  The switch
/// is a parameter so the mapping is testable without mutating env.
fn record_skipped(request: &RecordRequest, reason: &'static str, allow_skip: bool) -> RecordResult {
    eprintln!("HAPSIM-O5-SKIPPED reason={reason}");
    let exit = if allow_skip { 0 } else { 2 };
    let mut root = BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert("kind".to_string(), Json::Str("hapsim-o5-record".to_string()));
    root.insert("bundle".to_string(), Json::Str(request.bundle.clone()));
    root.insert(
        "out".to_string(),
        Json::Str(request.out.display().to_string()),
    );
    root.insert("exitCode".to_string(), Json::Num(exit as f64));
    root.insert("skipped".to_string(), Json::Bool(true));
    root.insert("skipReason".to_string(), Json::Str(reason.to_string()));
    RecordResult {
        document: Json::Obj(root),
        exit,
    }
}

// ---------------------------------------------------------------------------
// unattended orchestration (P7-B ③)

fn command_timeout(request: &RecordRequest) -> Duration {
    Duration::from_millis(request.timeout_ms.unwrap_or(120_000).max(1))
}

/// Resolve the start/stop scripts.  An explicit `--emulator-start` always
/// wins (its existence is checked by the probe, not here); otherwise the
/// checkout default is used, and `None` only when no checkout root can be
/// located.  `stop.sh` is always derived from `start.sh`, so one failure
/// value covers both.  The caller passes the root in so the `None` branch is
/// unit-testable without touching the process environment.
fn emulator_scripts(
    explicit: Option<&Path>,
    repo_root: Option<&Path>,
) -> Option<(PathBuf, PathBuf)> {
    let start = match explicit {
        Some(path) => path.to_path_buf(),
        None => repo_root?.join("tools").join("emulator").join("start.sh"),
    };
    let stop = start.with_file_name("stop.sh");
    Some((start, stop))
}

/// Map the resolved start/stop pair to the unattended end: no resolvable
/// start script is the `missing-emulator` skip (stop derives from start, so
/// there is no second exit).  `unattended_inner` calls this so the mapping —
/// not just the helper value — is what the unit tests pin.
fn emulator_scripts_end(
    explicit: Option<&Path>,
    repo_root: Option<&Path>,
) -> Result<(PathBuf, PathBuf), UnattendedEnd> {
    emulator_scripts(explicit, repo_root).ok_or(UnattendedEnd::Skipped(O5_SKIP_MISSING_EMULATOR))
}

fn executable(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

fn env_nonempty(name: &str) -> Option<OsString> {
    match std::env::var_os(name) {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

fn o4_path(name: &str, default: PathBuf) -> PathBuf {
    env_nonempty(name).map(PathBuf::from).unwrap_or(default)
}

fn o4_clt_root() -> PathBuf {
    o4_path("O4_CLT_ROOT", PathBuf::from("/opt/command-line-tools"))
}

fn o4_instance_root() -> PathBuf {
    let default = match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home)
            .join(".Huawei")
            .join("Emulator")
            .join("deployed"),
        _ => PathBuf::from(".Huawei/Emulator/deployed"),
    };
    o4_path("O4_DEPLOYED_ROOT", default)
}

fn o4_instance() -> String {
    std::env::var("O4_INSTANCE")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "phone7".to_string())
}

/// Default KVM device node; injected so the probe order is unit-testable.
const KVM_DEVICE: &str = "/dev/kvm";

/// Everything `probe_environment` looks at, collected by the caller.  Taking
/// the paths as values (instead of reading the process environment inside)
/// keeps the five-branch order unit-testable without mutating global env.
struct ProbeInputs<'a> {
    display: bool,
    kvm: &'a Path,
    start: &'a Path,
    stop: &'a Path,
    emulator: &'a Path,
    hdc: &'a Path,
    instance: &'a Path,
}

/// Probe the unattended prerequisites in a fixed order.  Each answer is one
/// of the documented `HAPSIM-O5-SKIPPED` reasons; `None` means "start it".
fn probe_environment(inputs: &ProbeInputs<'_>) -> Option<&'static str> {
    if !inputs.display {
        return Some(O5_SKIP_MISSING_DISPLAY);
    }
    if fs::File::open(inputs.kvm).is_err() {
        return Some(O5_SKIP_MISSING_KVM);
    }
    if !executable(inputs.start) || !executable(inputs.stop) {
        return Some(O5_SKIP_MISSING_EMULATOR);
    }
    if !executable(inputs.emulator) || !executable(inputs.hdc) {
        return Some(O5_SKIP_MISSING_TOOLS);
    }
    if !inputs.instance.is_dir() {
        return Some(O5_SKIP_MISSING_INSTANCE);
    }
    None
}

/// Collect the environment the probe consumes and run it.
fn probe_environment_from_env(
    hdc: &Path,
    start: &Path,
    stop: &Path,
) -> Option<&'static str> {
    let emulator = o4_path(
        "O4_EMULATOR",
        o4_clt_root().join("bin").join("Emulator"),
    );
    let instance = o4_instance_root().join(o4_instance());
    probe_environment(&ProbeInputs {
        display: env_nonempty("DISPLAY").is_some()
            || env_nonempty("WAYLAND_DISPLAY").is_some(),
        kvm: Path::new(KVM_DEVICE),
        start,
        stop,
        emulator: &emulator,
        hdc,
        instance: &instance,
    })
}

/// Emit one O5 event line to stderr.  Unit tests install a thread-local sink so
/// they can assert exactly which lines a path produced; capturing the real
/// process stderr is unsafe under libtest (parallel tests share it).  In
/// production this is a plain `eprintln!`.
fn emit_event(line: String) {
    #[cfg(test)]
    {
        let mut captured = false;
        TEST_EVENTS.with(|cell| {
            if let Some(lines) = cell.borrow_mut().as_mut() {
                lines.push(line.clone());
                captured = true;
            }
        });
        if captured {
            return;
        }
    }
    eprintln!("{line}");
}

#[cfg(test)]
thread_local! {
    static TEST_EVENTS: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Independent budget for the whole stop chain.  `--timeout` bounds each hdc
/// device command — including every individual probe inside the readiness
/// poll — and nothing else; it must never constrain `stop.sh`.  The other
/// budgets have their own sources: a `start.sh` attempt gets
/// `ready_ms + 120 s` ([`default_start_timeout`]), the readiness window is
/// `ready_ms` (default 15 s), and the stop script itself waits
/// `O4_STOP_TIMEOUT` seconds (default 60) for a clean `Emulator -stop`, then
/// spends up to 5 s on SIGTERM and 1 s on SIGKILL.  The stop budget is that
/// same wait (same environment source) plus a 30 s margin.
const STOP_TIMEOUT_DEFAULT_SECS: u64 = 60;
const STOP_TIMEOUT_MARGIN_SECS: u64 = 30;

fn stop_budget() -> Duration {
    let secs = std::env::var("O4_STOP_TIMEOUT")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(STOP_TIMEOUT_DEFAULT_SECS);
    Duration::from_secs(secs.saturating_add(STOP_TIMEOUT_MARGIN_SECS))
}

/// The three-way stop outcome: `Stopped` (stop.sh rc=0, it found work),
/// `NotRunning` (stop.sh rc=0, it found no instance) and the failure
/// subclasses below.  Keeping them typed is what lets a successful recording
/// fail on a real stop failure while never mistaking "already gone" for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopState {
    Stopped,
    NotRunning,
    /// Ran and exited non-zero.
    Rc,
    /// Ran and was killed by a signal (no exit code).
    Signalled,
    /// Our own budget expired and the command was killed.
    TimedOut,
    /// Never spawned.
    SpawnError,
}

impl StopState {
    fn token(self) -> &'static str {
        match self {
            StopState::Stopped => "stopped",
            StopState::NotRunning => "not-running",
            StopState::Rc => "rc",
            StopState::Signalled => "signalled",
            StopState::TimedOut => "timed-out",
            StopState::SpawnError => "spawn-error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StopReport {
    state: StopState,
    /// `None` for a signal, a timeout or a spawn failure; otherwise the code.
    rc: Option<i32>,
    /// Sanitized: the event line must stay one token after `detail=`.
    detail: String,
}

impl StopReport {
    fn from_output(stop: &Path, out: &crate::emulator::CmdOutput) -> StopReport {
        let (state, rc, detail) = if let Some(err) = &out.spawn_error {
            (
                StopState::SpawnError,
                None,
                format!("cannot execute {}: {err}", stop.display()),
            )
        } else if out.timed_out {
            (StopState::TimedOut, out.code, "timed out".to_string())
        } else {
            match out.code {
                Some(code) if out.ok && code == 0 => {
                    let detail = stop_detail(&out.text());
                    let state = if detail == "not-running" {
                        StopState::NotRunning
                    } else {
                        StopState::Stopped
                    };
                    (state, Some(0), detail.to_string())
                }
                Some(code) => (StopState::Rc, Some(code), format!("stop.sh rc={code}")),
                None => (
                    StopState::Signalled,
                    None,
                    "stop.sh_signalled".to_string(),
                ),
            }
        };
        // Every detail is printed after `detail=` and stored in JSON, so it is
        // sanitized exactly once here — no branch may skip it.  The failure
        // shapes are `stop.sh_rc_5`, `stop.sh_signalled`, `timed_out` and
        // `cannot_execute_...`: `stop.sh_signalled` is already a literal token
        // (not an artifact of the sanitizer), and `Rc`'s schematic `N` becomes
        // the exit code, so `detail=` is always one token (DESIGN §19 / NOTES).
        StopReport {
            state,
            rc,
            detail: hapsim_o5::sanitize_event_value(&detail),
        }
    }

    /// Both success states are exit-0 with no live instance left.  A failure
    /// state is "we cannot prove the instance this run started is gone".
    fn ok(&self) -> bool {
        matches!(self.state, StopState::Stopped | StopState::NotRunning)
    }

    /// Every stop attempt prints exactly one of these (PM D8): success keeps
    /// the historical `ok detail=` shape; failure carries a machine-readable
    /// `state=` and `rc=` so a silent WARN is never the only trace.
    fn event_line(&self) -> String {
        if self.ok() {
            format!("HAPSIM-O5-EMULATOR-STOP ok detail={}", self.detail)
        } else {
            format!(
                "HAPSIM-O5-EMULATOR-STOP failed state={} rc={} detail={}",
                self.state.token(),
                self.rc.map_or_else(|| "-".to_string(), |code| code.to_string()),
                self.detail
            )
        }
    }

    fn warn_line(&self) -> Option<String> {
        (!self.ok()).then(|| {
            format!(
                "HAPSIM-RECORD-WARN reason=emulator-stop-failed detail={}",
                self.detail
            )
        })
    }

    /// The `stop` object persisted in `emulator/uninstall.json` on the success
    /// path (state/rc/detail, alongside the probe fields).
    fn json(&self) -> Json {
        let mut map = BTreeMap::new();
        map.insert("state".to_string(), Json::Str(self.state.token().to_string()));
        map.insert(
            "rc".to_string(),
            self.rc.map_or(Json::Null, |code| Json::Num(code as f64)),
        );
        map.insert("detail".to_string(), Json::Str(self.detail.clone()));
        Json::Obj(map)
    }
}

/// Tracks an emulator this run started.  Drop retries the stop on any early
/// return; SIGKILL/power loss is deliberately out of scope (documented).
struct EmulatorGuard {
    stop: Option<PathBuf>,
}

impl EmulatorGuard {
    fn armed(stop: PathBuf) -> EmulatorGuard {
        EmulatorGuard { stop: Some(stop) }
    }

    fn disarmed() -> EmulatorGuard {
        EmulatorGuard { stop: None }
    }

    /// Stop now (once) and report what happened.  The event line is printed
    /// here, so every caller — including Drop — leaves the same trace; the
    /// caller decides whether a failure changes the exit (success path: new
    /// `emulator-stop-failed` reason; failure path: WARN only, never override
    /// the primary error).
    ///
    /// The emulator itself is the start script's `nohup timeout -k 10 … &`
    /// grandchild, not this process's direct child, so the stop is delegated:
    /// `tools/emulator/stop.sh` finds the instance by pgrep on
    /// `…/emulator/Emulator -start <instance>` and, when that pattern cannot
    /// match O4_EMULATOR's path, falls back to the pidfile start.sh records.
    /// The fallback is identity-checked (the file names this instance/work and
    /// `/proc/<pid>/cmdline` carries `-start <instance>` and
    /// `-instancePath <work>/deployed`), so an unrelated or stale pid is never
    /// signalled; a matching pid is stopped via `Emulator -stop`, escalating
    /// to SIGTERM/SIGKILL.
    fn stop_now(&mut self) -> Option<StopReport> {
        let stop = self.stop.take()?;
        let out = run_command(&stop, &[], stop_budget());
        let report = StopReport::from_output(&stop, &out);
        emit_event(report.event_line());
        if let Some(warn) = report.warn_line() {
            emit_event(warn);
        }
        Some(report)
    }
}

impl Drop for EmulatorGuard {
    fn drop(&mut self) {
        let _ = self.stop_now();
    }
}

/// `stopped` when stop.sh reports work, `not-running` when it found no live
/// instance (exit 0 alone cannot tell those apart).
///
/// Known boundary (docs/P7-B-NOTES.md): this predicate is derived from text,
/// and the stdout/stderr reader is bounded by `READER_GRACE` (500 ms).  If a
/// custom stop script emits more than the reader captured before its tail, the
/// "is not running" marker can be missed and `not-running` labelled
/// `stopped`.  Both are successful stops; a failed stop is judged by
/// rc/timed_out/spawn, never by this text, so no failure can be reported as a
/// success.  The shipped stop.sh prints one short line, far below the bound.
fn stop_detail(output: &str) -> &'static str {
    if output.contains("is not running") {
        "not-running"
    } else {
        "stopped"
    }
}

fn ready_ms() -> Option<u64> {
    std::env::var("HAPSIM_EMU_READY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
}

/// Upper bound for one `start.sh` attempt: the boot deadline plus two minutes
/// of slack.  Injected into [`start_emulator`] so the timeout branch can be
/// exercised without waiting for a real boot.
fn default_start_timeout() -> Duration {
    Duration::from_millis(ready_ms().unwrap_or(300_000) + 120_000)
}

/// Start the emulator through `tools/emulator/start.sh`.  Exit 0 arms the
/// stop; exit 4 (already running) is accepted but never takes over the stop.
/// Every other outcome after a successful spawn best-effort stops: the
/// criterion is "this run may have left an instance behind", not a list of
/// start.sh exit codes, because a timeout or a signal carries no code at all
/// and `--emulator-start` may replace the script with any program.
fn start_emulator(
    request: &RecordRequest,
    hdc: &Path,
    start: &Path,
    stop: &Path,
    timeout: Duration,
    start_timeout: Duration,
    wait_ms: u64,
) -> Result<(String, EmulatorGuard), UnattendedEnd> {
    let mut args: Vec<String> = Vec::new();
    let boot_ms = ready_ms();
    if let Some(ms) = boot_ms {
        args.push("--boot-timeout".to_string());
        args.push((ms.div_ceil(1000)).max(1).to_string());
    }
    if let Some(ms) = request.max_runtime_ms {
        // A hard ceiling on the emulator process, with a minute of slack so
        // the recorder's own cap fires first in the normal case.
        args.push("--max-runtime".to_string());
        args.push((ms / 1000 + 60).max(1).to_string());
    }
    let out = run_command(start, &args, start_timeout);
    if let Some(err) = out.spawn_error {
        // Nothing was spawned, so there is nothing this run could have left.
        return Err(UnattendedEnd::Error(O5Error::new(
            EMULATOR_START_FAILED,
            format!("cannot execute {}: {err}", start.display()),
            2,
        )));
    }
    let code = out.code;
    if !out.timed_out && code == Some(4) {
        // Already running: proceed, but never stop someone else's device.
        let device = wait_for_target(hdc, request, timeout, wait_ms)
            .map_err(UnattendedEnd::Error)?;
        return Ok((device, EmulatorGuard::disarmed()));
    }
    if out.timed_out || code != Some(0) {
        // A no-instance stop.sh exits 0, stop_now is idempotent, and a stop
        // failure only prints the STOP event plus HAPSIM-RECORD-WARN, so
        // stopping an instance that was never launched (exit 2/3) is a
        // harmless no-op.  The one confirmed not-ours case is exit 4, handled
        // above.
        let mut guard = EmulatorGuard::armed(stop.to_path_buf());
        let _ = guard.stop_now();
        let detail = if out.timed_out {
            "start.sh timed out".to_string()
        } else {
            format!(
                "start.sh rc={}",
                code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
            )
        };
        return Err(UnattendedEnd::Error(O5Error::new(
            EMULATOR_START_FAILED,
            detail,
            2,
        )));
    }
    // Arm the stop before waiting: if the target never appears, the guard's
    // Drop still stops the emulator this run just started.
    let guard = EmulatorGuard::armed(stop.to_path_buf());
    let device = wait_for_target(hdc, request, timeout, wait_ms)
        .map_err(UnattendedEnd::Error)?;
    Ok((device, guard))
}

/// Why the unattended hdc choice produced no usable hdc.  A configured source
/// (`--hdc` or `HAPSIM_HDC`) that is set but unusable fails closed; only
/// "nothing configured and nothing found" is the environment skip.
enum HdcChoice {
    Found(PathBuf),
    Configured(Failure),
    Missing,
}

/// hdc resolution for unattended runs.  Order is `--hdc`, `HAPSIM_HDC`, the
/// `--emulator-dir` derivative, `PATH`, then the O4 environment the emulator
/// scripts use (`O4_HDC`, `$O4_CLT_ROOT/sdk/.../hdc`).  The inputs are values
/// so the skip/config mapping is unit-testable without touching env.
fn choose_unattended_hdc(
    explicit: Option<&Path>,
    hapsim_hdc: Option<&OsStr>,
    o4_hdc: Option<&OsStr>,
    o4_clt_hdc: &Path,
    derived: &Path,
    path_hdc: Option<&Path>,
) -> HdcChoice {
    if let Some(path) = explicit {
        return match executable_path(path) {
            Some(found) => HdcChoice::Found(found),
            None => HdcChoice::Configured(Failure::config(
                HDC_MISSING,
                format!("--hdc {} is not an executable regular file", path.display()),
            )),
        };
    }
    if let Some(value) = hapsim_hdc {
        // Set-but-unusable never falls through (resolve_hdc's contract): it
        // is a configuration mistake, not an environment skip.
        let path = Path::new(value);
        return match executable_path(path) {
            Some(found) => HdcChoice::Found(found),
            None => HdcChoice::Configured(Failure::config(
                HDC_MISSING,
                format!(
                    "HAPSIM_HDC {} is not an executable regular file",
                    path.display()
                ),
            )),
        };
    }
    for candidate in [
        Some(derived),
        path_hdc,
        o4_hdc.map(Path::new),
        Some(o4_clt_hdc),
    ]
    .into_iter()
    .flatten()
    {
        // O4_HDC set but unusable keeps its existing behaviour: fall through
        // to the remaining sources instead of failing closed.
        if let Some(found) = executable_path(candidate) {
            return HdcChoice::Found(found);
        }
    }
    HdcChoice::Missing
}

fn unattended_hdc_choice(request: &RecordRequest) -> HdcChoice {
    let derived = request
        .emulator_dir
        .join("..")
        .join("command-line-tools")
        .join("sdk")
        .join("default")
        .join("openharmony")
        .join("toolchains")
        .join("hdc");
    let o4_clt_hdc = o4_clt_root()
        .join("sdk")
        .join("default")
        .join("openharmony")
        .join("toolchains")
        .join("hdc");
    let hapsim_hdc = env_nonempty("HAPSIM_HDC");
    let o4_hdc = env_nonempty("O4_HDC");
    let path_hdc = path_lookup("hdc");
    choose_unattended_hdc(
        request.hdc.as_deref(),
        hapsim_hdc.as_deref(),
        o4_hdc.as_deref(),
        &o4_clt_hdc,
        &derived,
        path_hdc.as_deref(),
    )
}

/// Map the hdc choice to the unattended end: only a genuinely missing hdc is
/// the environment skip; a configured-but-unusable one is exit 2.
fn unattended_hdc_end(choice: HdcChoice) -> Result<PathBuf, UnattendedEnd> {
    match choice {
        HdcChoice::Found(path) => Ok(path),
        HdcChoice::Configured(failure) => Err(UnattendedEnd::Error(config_failure(failure))),
        HdcChoice::Missing => Err(UnattendedEnd::Skipped(O5_SKIP_MISSING_TOOLS)),
    }
}

/// The session-level resolver used by `record_inner` once the unattended
/// prelude has already accepted the environment.
fn resolve_unattended_hdc(request: &RecordRequest) -> Result<PathBuf, Failure> {
    match unattended_hdc_choice(request) {
        HdcChoice::Found(path) => Ok(path),
        HdcChoice::Configured(failure) => Err(failure),
        HdcChoice::Missing => Err(Failure::config(
            HDC_MISSING,
            "no executable hdc (pass --hdc or set HAPSIM_HDC)",
        )),
    }
}

fn wait_for_target(
    hdc: &Path,
    request: &RecordRequest,
    timeout: Duration,
    wait_ms: u64,
) -> Result<String, O5Error> {
    let deadline = Instant::now() + Duration::from_millis(wait_ms.max(1));
    loop {
        match select_device(hdc, request.device_id.as_deref(), timeout) {
            Ok(device) => return Ok(device),
            Err(err) => {
                if Instant::now() >= deadline {
                    return Err(O5Error::new(
                        EMULATOR_START_FAILED,
                        format!("no usable hdc target after start.sh: {}", err.detail),
                        2,
                    ));
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

/// Registered `bm dump -n <missing-bundle>` replies that prove absence on a
/// clean device (`tools/apps/multi-module/evidence/hapsim/05-*` … `09-*`,
/// `device-bm-dump-after.txt`).  The differential runner uses the same text as
/// its absence oracle (`tools/apps/differential/run_diff.py`).  An offline
/// device answers rc=0 with `[Fail]ExecuteCommand need connect-key? …`
/// instead, so rc alone proves nothing.
const BM_DUMP_NOT_FOUND: [&str; 1] = ["error: failed to get information"];

/// True only for a registered not-found reply.  The comparison uses the raw
/// merged stdout+stderr (`CmdOutput::text`), never the 240-character
/// `probeSummary`, so a long error message cannot truncate the marker.
fn bm_dump_reports_absent(text: &str) -> bool {
    BM_DUMP_NOT_FOUND.iter().any(|marker| text.contains(marker))
}

/// Reverse-order uninstall of the prefix this command successfully installed,
/// then one `bm dump -n <bundle>` absence probe.  Returns the evidence
/// document even when something failed, so the caller can write it before
/// failing.
fn uninstall_and_probe(
    request: &RecordRequest,
    hdc: &Path,
    device: &str,
    installed: usize,
    timeout: Duration,
) -> (Json, Option<String>) {
    let mut packages = Vec::new();
    let mut detail: Option<String> = None;
    for index in crate::emulator::rollback_order(installed) {
        let package = &request.packages[index];
        let result = uninstall(hdc, device, &request.bundle, package, timeout);
        // The detail distinguishes "could not start" from "no success marker"
        // (emulator::uninstall owns that split); the first failure is kept.
        if let Some(failure) = result.failure {
            if detail.is_none() {
                detail = Some(failure);
            }
        }
        let mut entry = BTreeMap::new();
        entry.insert("module".to_string(), Json::Str(package.module.clone()));
        entry.insert(
            "uninstall".to_string(),
            Json::Str(result.status.as_str().to_string()),
        );
        packages.push(Json::Obj(entry));
    }
    let probe = hdc_shell(
        hdc,
        device,
        &format!("bm dump -n {}", request.bundle),
        timeout,
    );
    let probe_text = probe.text();
    let probe_summary = if probe.spawn_error.is_some() {
        "spawn-error".to_string()
    } else {
        output_summary(&probe_text)
    };
    // A probe only proves absence when it succeeded *and* printed a registered
    // not-found reply.  An offline device returns rc=0 with a connect-key
    // error, an empty or unrecognized reply proves nothing, and a non-zero rc
    // (or a signal) is a failed probe: none of those may count as
    // "uninstalled".  `probe.ok` is success && !timed_out; the raw merged
    // text is the judge, the capped summary is evidence only.
    let probe_rc = probe.code;
    let succeeded = probe.spawn_error.is_none() && !probe.timed_out && probe.ok;
    let not_found = bm_dump_reports_absent(&probe_text);
    let present = succeeded
        && !not_found
        && probe_text.contains(&request.bundle);
    let absent = succeeded && not_found;
    let verdict = if absent {
        "absent"
    } else if present {
        "present"
    } else {
        "unproven"
    };
    if probe.spawn_error.is_some() {
        detail.get_or_insert_with(|| "cannot execute bm dump".to_string());
    } else if probe.timed_out {
        detail.get_or_insert_with(|| "bm dump timed out".to_string());
    } else if !probe.ok {
        detail.get_or_insert_with(|| {
            format!(
                "bm dump rc={} (absence not proven)",
                probe.exit_label()
            )
        });
    } else if present {
        detail.get_or_insert_with(|| {
            format!("bundle '{}' is still present after uninstall", request.bundle)
        });
    } else if !absent {
        detail.get_or_insert_with(|| {
            format!(
                "bm dump did not report the bundle as absent (probeSummary: {probe_summary})"
            )
        });
    }
    let ok = detail.is_none() && absent;
    let mut root = BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert(
        "kind".to_string(),
        Json::Str("hapsim-o5-uninstall".to_string()),
    );
    root.insert("bundle".to_string(), Json::Str(request.bundle.clone()));
    root.insert("ok".to_string(), Json::Bool(ok));
    root.insert("absent".to_string(), Json::Bool(absent));
    root.insert("packages".to_string(), Json::Arr(packages));
    root.insert(
        "probeRc".to_string(),
        probe_rc.map_or(Json::Null, |code| Json::Num(code as f64)),
    );
    root.insert(
        "probeVerdict".to_string(),
        Json::Str(verdict.to_string()),
    );
    root.insert(
        "probeSummary".to_string(),
        Json::Str(probe_summary),
    );
    (Json::Obj(root), if ok { None } else { detail })
}

/// A second replay after `uninstall.json` joins the evidence tree: it proves
/// the unattended output still replays with its final SHA256SUMS.
fn recheck_replay(request: &RecordRequest) -> Result<(), O5Error> {
    let verify = std::env::temp_dir().join(format!(
        "hapsim-o5-unattended-verify-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&verify);
    let replay = hapsim_o5::replay::replay(&hapsim_o5::replay::ReplayRequest {
        bundle: request.bundle.clone(),
        manifest: request.out.join("manifest.json"),
        out: Some(verify.clone()),
        frame_format: hapsim_plan::FrameFormat::Png,
        force: false,
    });
    let result = if replay.exit == 0 {
        Ok(())
    } else {
        Err(O5Error::new(
            RECORD_SELFCHECK_FAILED,
            format!("post-uninstall replay failed (exit {})", replay.exit),
            1,
        ))
    };
    let _ = fs::remove_dir_all(&verify);
    result
}

fn record_unattended(request: &RecordRequest, start: Instant) -> RecordResult {
    unattended_end(request, unattended_inner(request, start), allow_emu_skip())
}

/// The single mapping from an unattended end to the process result.  Only a
/// `Skipped` end may become exit 0 under `HAPSIM_ALLOW_EMU_SKIP`; a config
/// error (for example HAPSIM_HDC set but unusable) is always exit 2.
fn unattended_end(
    request: &RecordRequest,
    end: Result<RecordResult, UnattendedEnd>,
    allow_skip: bool,
) -> RecordResult {
    match end {
        Ok(result) => result,
        Err(UnattendedEnd::Error(error)) => record_failure(request, &error),
        Err(UnattendedEnd::Skipped(reason)) => record_skipped(request, reason, allow_skip),
    }
}

/// How long `unattended_inner` waits between its two `hdc list targets`
/// probes.  The bounded reader can truncate the first response (a target in
/// the lost tail is simply absent), so the prelude samples the list twice and
/// only proceeds on a stable answer.  This is one fixed sleep, deliberately
/// the same order of magnitude as `READER_GRACE` (500 ms): the prelude adds at
/// most this much latency and never polls.
const TARGET_PROBE_SETTLE: Duration = Duration::from_millis(500);

/// The decision from the two target probes.
enum TargetProbe {
    /// The two probes agreed on a target this run may use.
    Selected(String),
    /// Both probes were empty: the caller may start the emulator.
    Empty,
}

/// One `hdc list targets` probe through the shared bounded-command path
/// (`spawn_retrying_text_busy` and `READER_GRACE` live inside `run_command`).
fn probe_targets_once(hdc: &Path, timeout: Duration) -> Result<Vec<String>, O5Error> {
    let out = run_command(hdc, &["list".to_string(), "targets".to_string()], timeout);
    if let Some(err) = out.spawn_error {
        return Err(invalid("hdc-missing", format!("cannot execute hdc: {err}")));
    }
    Ok(parse_targets(&out.text()))
}

/// Render one probe's target list for the change detail.
fn describe_targets(targets: &[String]) -> String {
    if targets.is_empty() {
        "[Empty]".to_string()
    } else {
        targets.join(", ")
    }
}

/// Sample the target list twice and only accept a stable answer.  A truncated
/// first read can turn two targets into one; comparing a second sample after a
/// bounded settle catches that instead of silently installing onto a guessed
/// device.  The residual boundary — two identically truncated reads — is
/// recorded in docs/P7-B-NOTES.md.
///
/// An explicit `--device-id` is an intentional choice, not a guess: it must
/// appear exactly once in each probe, but the list may legitimately hold other
/// targets.  Every later hdc command names the selected target with `-t`.
fn probe_targets_twice(
    hdc: &Path,
    timeout: Duration,
    wanted: Option<&str>,
) -> Result<TargetProbe, O5Error> {
    let first = probe_targets_once(hdc, timeout)?;
    std::thread::sleep(TARGET_PROBE_SETTLE);
    let second = probe_targets_once(hdc, timeout)?;
    if first.is_empty() && second.is_empty() {
        return Ok(TargetProbe::Empty);
    }
    if first != second {
        // Name the targets: two single-target lists that name different
        // devices are the case this error exists for, and a length-only
        // "(1 -> 1 targets)" reads as if nothing changed.
        return Err(invalid(
            "device-ambiguous",
            format!(
                "target list changed between two probes ({} -> {})",
                describe_targets(&first),
                describe_targets(&second)
            ),
        ));
    }
    match wanted {
        Some(id)
            if first.iter().filter(|target| target.as_str() == id).count() == 1
                && second.iter().filter(|target| target.as_str() == id).count() == 1 =>
        {
            Ok(TargetProbe::Selected(id.to_string()))
        }
        Some(id) => Err(invalid(
            "device-ambiguous",
            format!("--device-id '{id}' must appear exactly once in both target lists"),
        )),
        None => match first.len() {
            1 => Ok(TargetProbe::Selected(first.into_iter().next().unwrap())),
            _ => Err(invalid(
                "device-ambiguous",
                "hdc has multiple targets; pass --device-id",
            )),
        },
    }
}

/// The unattended prelude's target decision.  A stable target proceeds; two
/// empty probes hand control to `start`; every other shape fails closed.
/// `proceed` is injected so the guard cells can observe exactly one
/// continuation (the install/record path) or none.
fn resolve_target_or_start<T>(
    hdc: &Path,
    timeout: Duration,
    wanted: Option<&str>,
    start: impl FnOnce() -> Result<(String, EmulatorGuard), UnattendedEnd>,
    proceed: impl FnOnce(String, Option<EmulatorGuard>) -> T,
) -> Result<T, UnattendedEnd> {
    match probe_targets_twice(hdc, timeout, wanted).map_err(UnattendedEnd::Error)? {
        TargetProbe::Selected(device) => Ok(proceed(device, None)),
        TargetProbe::Empty => {
            let (device, guard) = start()?;
            Ok(proceed(device, Some(guard)))
        }
    }
}

fn unattended_inner(
    request: &RecordRequest,
    start: Instant,
) -> Result<RecordResult, UnattendedEnd> {
    let timeout = command_timeout(request);
    let wait_ms = ready_ms().unwrap_or(15_000);
    let hdc = unattended_hdc_end(unattended_hdc_choice(request))?;

    let (device, started) = resolve_target_or_start(
        &hdc,
        timeout,
        request.device_id.as_deref(),
        || {
            let repo_root = hapsim_dscore::dev_repo_root();
            let (start_script, stop_script) =
                emulator_scripts_end(request.emulator_start.as_deref(), repo_root.as_deref())?;
            if let Some(reason) = probe_environment_from_env(&hdc, &start_script, &stop_script) {
                return Err(UnattendedEnd::Skipped(reason));
            }
            start_emulator(
                request,
                &hdc,
                &start_script,
                &stop_script,
                timeout,
                default_start_timeout(),
                wait_ms,
            )
        },
        |device, guard| (device, guard),
    )?;
    let mut guard = started.unwrap_or_else(EmulatorGuard::disarmed);

    let mut progress = RecordProgress::default();
    // The prelude's rechecked device is the only target choice this run may
    // make; `record_inner` uses it as-is and cleanup uses the same value.
    let recorded = record_inner(request, start, &mut progress, Some(&device));

    // Cleanup runs for success and failure alike.  Only the prefix this
    // command successfully installed is touched: `install -r` cannot tell a
    // fresh install from a pre-installed copy of the same bundle, so a clean
    // baseline is required (docs/P6-MULTI-MODULE.md §6.2).  A pre-existing
    // emulator is never stopped.
    let mut uninstall_json = None;
    let mut uninstall_failed = None;
    if progress.installed > 0 {
        let (json, failure) =
            uninstall_and_probe(request, &hdc, &device, progress.installed, timeout);
        emit_uninstall_event(progress.installed, &json, failure.is_some());
        uninstall_json = Some(json);
        uninstall_failed = failure;
    }
    // The stop result is part of the success evidence (PM D8): stop.sh may be
    // a real failure even though the recording succeeded.  The event line and
    // the WARN are printed here; the success/failure judgement happens in
    // `finish_recording` after the uninstall proof is on disk.
    let stop_report = guard.stop_now();

    finish_recording(
        request,
        recorded,
        uninstall_json,
        uninstall_failed,
        stop_report,
        recheck_replay,
    )
}

/// The `HAPSIM-O5-UNINSTALL` trace line.  `probeRc` mirrors the evidence
/// document, including `null` for a spawn failure or a signalled probe, so the
/// numeric and null shapes are distinguishable without opening
/// `emulator/uninstall.json`.
fn emit_uninstall_event(installed: usize, json: &Json, failed: bool) {
    let probe_rc = match json.get("probeRc") {
        Some(Json::Num(code)) => format!("{}", *code as i64),
        _ => "null".to_string(),
    };
    emit_event(format!(
        "HAPSIM-O5-UNINSTALL {} packages={} absent={} probeRc={probe_rc}",
        if failed { "failed" } else { "ok" },
        installed,
        json.get("absent").and_then(Json::as_bool).unwrap_or(false)
    ));
}

/// The post-recording outcome, in product order (PM D8/F2):
/// failure branch WARN -> success: persist cleanup evidence -> judge uninstall
/// -> judge stop -> second replay -> DONE.  `recheck` is injected so a test can
/// pin the call-point order without a real replay.
///
/// A failed recording has already deleted its own output tree (OutCleanup), so
/// there is nowhere to persist cleanup evidence; the uninstall and STOP events
/// are its trace and the primary error is returned unchanged.
fn finish_recording(
    request: &RecordRequest,
    recorded: Result<(usize, String, Json), O5Error>,
    uninstall_json: Option<Json>,
    uninstall_failed: Option<String>,
    stop_report: Option<StopReport>,
    recheck: impl FnOnce(&RecordRequest) -> Result<(), O5Error>,
) -> Result<RecordResult, UnattendedEnd> {
    let (steps, manifest_sha, document) = match recorded {
        Ok(recorded) => recorded,
        Err(error) => {
            if let Some(failure) = uninstall_failed {
                emit_event(format!(
                    "HAPSIM-RECORD-WARN reason=uninstall-failed detail={}",
                    hapsim_o5::sanitize_event_value(&failure)
                ));
            }
            return Err(UnattendedEnd::Error(error));
        }
    };
    // Evidence was recorded: persist the uninstall proof and the stop result —
    // success or failure alike — and refresh SHA256SUMS before judging either
    // cleanup outcome.  This is what makes a failed cleanup leave evidence.
    persist_cleanup(
        request,
        uninstall_json.as_ref(),
        uninstall_failed,
        stop_report.as_ref(),
    )?;
    if let Some(report) = stop_report.as_ref().filter(|report| !report.ok()) {
        return Err(UnattendedEnd::Error(O5Error::new(
            EMULATOR_STOP_FAILED,
            format!(
                "{}; recording exists at {} (recorded, stop failed)",
                report.detail,
                request.out.display()
            ),
            1,
        )));
    }
    recheck(request).map_err(UnattendedEnd::Error)?;
    emit_event(format!(
        "HAPSIM-RECORD-DONE steps={steps} frames={steps} out={} manifest_sha256={manifest_sha}",
        hapsim_o5::sanitize_event_value(&request.out.display().to_string())
    ));
    Ok(RecordResult { document, exit: 0 })
}

/// The cleanup decision after a successful recording: persist the uninstall
/// proof (success or failure alike) and refresh `SHA256SUMS` *before* judging
/// the cleanup outcome, so a failed cleanup still leaves
/// `emulator/uninstall.json` behind.  This order is the product behaviour, so
/// it lives in one testable function instead of inline in `unattended_inner`.
fn persist_cleanup(
    request: &RecordRequest,
    uninstall_json: Option<&Json>,
    uninstall_failed: Option<String>,
    stop_report: Option<&StopReport>,
) -> Result<(), UnattendedEnd> {
    if let Some(json) = uninstall_json {
        persist_uninstall(request, json, stop_report).map_err(UnattendedEnd::Error)?;
    }
    match uninstall_failed {
        Some(failure) => Err(UnattendedEnd::Error(O5Error::new(
            UNINSTALL_FAILED,
            format!(
                "{failure}; recording exists at {} (recorded, cleanup failed)",
                request.out.display()
            ),
            1,
        ))),
        None => Ok(()),
    }
}

/// Write `emulator/uninstall.json` and refresh `SHA256SUMS` over the recorded
/// tree.  Shared by the successful and the failed cleanup path so the failure
/// evidence is never dropped.  The `stop` object (state/rc/detail) joins the
/// probe fields, so a stop failure on an otherwise successful recording is on
/// disk before `emulator-stop-failed` is reported.
fn persist_uninstall(
    request: &RecordRequest,
    json: &Json,
    stop_report: Option<&StopReport>,
) -> Result<(), O5Error> {
    let document = match json {
        Json::Obj(map) => {
            let mut map = map.clone();
            if let Some(report) = stop_report {
                map.insert("stop".to_string(), report.json());
            }
            Json::Obj(map)
        }
        other => other.clone(),
    };
    let bytes = to_bytes(&document);
    write_0600(&request.out.join("emulator/uninstall.json"), &bytes)?;
    let sums = sums_for_tree(&request.out)?;
    rewrite_0600(&request.out.join("SHA256SUMS"), sums.as_bytes())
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

/// Run one recording.  `preselected` is the device the unattended prelude
/// already approved with its two probes; when it is `Some`, that id is this
/// run's single selection point and `select_device` is never called here.
/// `None` keeps the manual path's own single `list targets`.
fn record_inner(
    request: &RecordRequest,
    start: Instant,
    progress: &mut RecordProgress,
    preselected: Option<&str>,
) -> Result<(usize, String, Json), O5Error> {
    // Structural app selection happens before anything is created: the entry
    // HAP's realpath must be inside the repository tools/apps tree and its
    // metadata must name the requested bundle.
    let entry_hap = request.packages[request.entry].hap.clone();
    let (apps_root, repo_root) = check_app_allowed(&entry_hap, &request.bundle)?;
    let script = resolve_script(request, &apps_root, repo_root.as_deref())?;
    let plan = script.plan;
    let script_id = script.path;
    let script_sha256 = script.sha256;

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
        hdc: if request.unattended {
            resolve_unattended_hdc(request)
        } else {
            resolve_hdc(request.hdc.as_deref(), &request.emulator_dir)
        }
        .map_err(config_failure)?,
        device: String::new(),
        timeout: Duration::from_millis(request.timeout_ms.unwrap_or(120_000).max(1)),
        events: Vec::new(),
        work,
        out: request.out.clone(),
        deadline: request
            .max_runtime_ms
            .map(|ms| start + Duration::from_millis(ms.max(1))),
        max_runtime_ms: request.max_runtime_ms,
    };
    // Install/launch/capture/uninstall/`bm dump` all read this one value.  The
    // unattended prelude's approved id is used verbatim: a second probe here
    // could pick a different target than the one cleanup was told about.
    let device = match preselected {
        Some(id) => id.to_string(),
        None => select_device(&session.hdc, request.device_id.as_deref(), session.timeout)
            .map_err(config_failure)?,
    };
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

    for (index, package) in request.packages.iter().enumerate() {
        check_runtime(&session)?;
        match install(&session.hdc, &session.device, &package.hap, session.timeout) {
            InstallOutcome::Ok => progress.installed = index + 1,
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
    check_runtime(&session)?;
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
        check_runtime(&session)?;
        match plan_step {
            PlanStep::Capture { id, expect } => {
                step_seq += 1;
                let captured =
                    capture_step(&mut session, request, step_seq, &id, &mut device_size)?;
                let previous_canon = last_captured.as_ref().map(|(_, sha)| sha.as_str());
                check_expectations(
                    &id,
                    &expect,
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
                    &id,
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
                let (x, y) = node_center(&tree, &node_id, "click")?;
                check_screen(device_size, x, y, &node_id)?;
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
                        hapsim_o5::sanitize_event_value(&node_id)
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
                        hapsim_o5::sanitize_event_value(&key)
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
                let (x0, y0, x1, y1) = node_bounds(&tree, &id, "swipe")?;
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
                check_screen(device_size, cx, from_y, &id)?;
                check_screen(device_size, cx, to_y, &id)?;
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
                    velocity: Some(velocity),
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
                        hapsim_o5::sanitize_event_value(&id)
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
        record_script_path: script_id,
        record_script_sha256: script_sha256,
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

/// Whole-run cap check at phase/step boundaries.  Per-device-command bounds
/// stay on `session.timeout`; this is deliberately coarse-grained (an hdc
/// call already in flight is bounded by its own timeout).
fn check_runtime(session: &Session) -> Result<(), O5Error> {
    if session.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        let ms = session.max_runtime_ms.unwrap_or(0);
        return Err(O5Error::new(
            RECORD_TIMEOUT,
            format!("whole run exceeded --max-runtime {ms} ms"),
            1,
        ));
    }
    Ok(())
}

/// A step's resolved point must be on screen before it is sent.  Bounds are
/// only known from the step's own UITree, so this check is at execution time
/// and the action is never sent when it fails.
fn check_screen(
    size: Option<(u32, u32)>,
    x: i64,
    y: i64,
    node: &str,
) -> Result<(), O5Error> {
    if let Some((width, height)) = size {
        if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
            return Err(invalid(
                RECORD_STEPS_INVALID,
                format!(
                    "node '{node}' maps to ({x},{y}) outside the {width}x{height} screen"
                ),
            ));
        }
    }
    Ok(())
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
    for line in &expect.lines {
        if !canon.lines().any(|have| have == line) {
            problems.push(format!("canonical line missing: {line}"));
        }
    }
    if let Some(want) = &expect.page_path {
        match page_path(tree) {
            Some(have) if have == want => {}
            Some(have) => problems.push(format!("pagePath {have:?} != {want:?}")),
            None => problems.push(format!("pagePath missing (want {want:?})")),
        }
    }
    let current = sha256_hex(canon.as_bytes());
    if expect.changed {
        if previous_canon_sha == Some(current.as_str()) {
            problems.push("canonical text is unchanged from the previous capture".to_string());
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    // The out tree is removed wholesale on any failure (OutCleanup), so the
    // only trace of "the capture succeeded but the state was wrong" is stderr.
    // Carry the failing step's canonical digest there -- not to disk -- so the
    // failure can still be attributed without weakening all-or-nothing.
    Err(O5Error::new(
        RECORD_EXPECT_FAILED,
        format!(
            "step {id}: {}; canon_sha256={current}",
            problems.join("; ")
        ),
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

/// Replace an existing file in place (unattended appends `uninstall.json`
/// after recording, so SHA256SUMS is rewritten).  Same 0600/no-follow rules.
fn rewrite_0600(path: &Path, bytes: &[u8]) -> Result<(), O5Error> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .create(false)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|err| invalid("config", format!("{}: {err}", path.display())))?;
    file.write_all(bytes)
        .map_err(|err| invalid("config", format!("{}: {err}", path.display())))?;
    let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    Ok(())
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

    /// Run `f` while collecting every `emit_event` line on this thread.
    fn capture_events<T>(f: impl FnOnce() -> T) -> (T, String) {
        TEST_EVENTS.with(|cell| *cell.borrow_mut() = Some(Vec::new()));
        let value = f();
        let text = TEST_EVENTS.with(|cell| cell.borrow_mut().take().unwrap_or_default().join("\n"));
        (value, text)
    }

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

    fn test_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hapsim-o5-steps-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn steps_parser_accepts_the_documented_sample() {
        let plan = parse_steps_text(
            "capture 01-home-initial\n\
             click p6_item_0\n\
             key Back\n\
             swipe p6_settings_rows 20000\n\
             expect 01-home-initial p6_home_count|Text|P6-COUNT: 0\n\
             page 01-home-initial pages/Index\n",
        )
        .unwrap();
        assert_eq!(plan.len(), 4);
        match &plan[0] {
            PlanStep::Capture { id, expect } => {
                assert_eq!(id, "01-home-initial");
                assert_eq!(expect.lines, ["p6_home_count|Text|P6-COUNT: 0"]);
                assert_eq!(expect.page_path.as_deref(), Some("pages/Index"));
            }
            other => panic!("unexpected first step: {other:?}"),
        }
        match &plan[3] {
            PlanStep::Swipe { id, velocity } => {
                assert_eq!(id, "p6_settings_rows");
                assert_eq!(*velocity, 20_000);
            }
            other => panic!("unexpected last step: {other:?}"),
        }
    }

    #[test]
    fn steps_parser_rejects_an_unknown_action_with_its_line() {
        let error = parse_steps_text("capture a\nbogus x\n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        assert!(error.detail.contains("line 2"), "{}", error.detail);
    }

    #[test]
    fn steps_parser_rejects_out_of_range_velocity_and_bad_canonical_lines() {
        let error = parse_steps_text("capture a\nswipe n 199\n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        assert!(error.detail.contains("line 2"));
        let error = parse_steps_text("capture a\nexpect a not-a-canonical-line\n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        assert!(error.detail.contains("line 2"));
    }

    #[test]
    fn steps_parser_rejects_unknown_assertion_targets_and_duplicate_ids() {
        let error = parse_steps_text("capture a\nexpect missing x|Text|y\n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        assert!(error.detail.contains("unknown step"));
        let error = parse_steps_text("capture a\ncapture a\n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        assert!(error.detail.contains("duplicate step id"));
    }

    #[test]
    fn steps_parser_rejects_too_many_lines() {
        // Exactly STEPS_MAX_LINES is accepted (blank lines still count).
        let at_limit = format!("{}capture a\n", "\n".repeat(STEPS_MAX_LINES - 1));
        assert_eq!(parse_steps_text(&at_limit).unwrap().len(), 1);
        let text = format!("{}capture a\n", "\n".repeat(STEPS_MAX_LINES));
        let error = parse_steps_text(&text).unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
    }

    #[test]
    fn steps_file_must_stay_inside_the_app_tree() {
        let root = test_dir("contain");
        let apps = root.join("apps");
        let outside = root.join("outside");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let inside_file = apps.join("o5-steps.txt");
        let outside_file = outside.join("o5-steps.txt");
        fs::write(&inside_file, "capture 01\n").unwrap();
        fs::write(&outside_file, "capture 02\n").unwrap();
        let script = load_steps_file(&inside_file, &apps, None).unwrap();
        assert_eq!(script.plan.len(), 1);
        let error = load_steps_file(&outside_file, &apps, None).unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        // Script files are never followed: the symlink is refused by the
        // `symlink_metadata` regular-file check, before realpath.
        let escape = apps.join("escape.txt");
        std::os::unix::fs::symlink(&outside_file, &escape).unwrap();
        let error = load_steps_file(&escape, &apps, None).unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn steps_file_over_one_mib_is_refused_before_parsing() {
        let root = test_dir("oversize");
        let file = root.join("o5-steps.txt");
        fs::write(&file, vec![b'a'; STEPS_MAX_BYTES as usize + 1]).unwrap();
        let error = load_steps_file(&file, &root, None).unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        assert!(error.detail.contains("limit"), "{}", error.detail);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn app_selection_follows_realpath_and_refuses_escape() {
        let root = test_dir("appsel");
        let apps = root.join("apps");
        let outside = root.join("outside");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let inside = apps.join("app.hap");
        let escaped = outside.join("app.hap");
        fs::write(&inside, b"x").unwrap();
        fs::write(&escaped, b"x").unwrap();
        assert_eq!(resolve_inside_apps(&apps, &inside).unwrap(), inside);
        // realpath, not lexical containment: an inside symlink to an inside
        // file is accepted, while a lexically-inside symlink whose target
        // escapes is refused.
        let inside_link = apps.join("inside-link.hap");
        std::os::unix::fs::symlink(&inside, &inside_link).unwrap();
        assert_eq!(resolve_inside_apps(&apps, &inside_link).unwrap(), inside);
        let link = apps.join("link.hap");
        std::os::unix::fs::symlink(&escaped, &link).unwrap();
        let error = resolve_inside_apps(&apps, &link).unwrap_err();
        assert_eq!(error.reason, RECORD_APP_NOT_ALLOWED);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn step_coordinates_outside_the_screen_are_refused() {
        let error = check_screen(Some((320, 240)), 320, 10, "n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        let error = check_screen(Some((320, 240)), 10, -1, "n").unwrap_err();
        assert_eq!(error.reason, RECORD_STEPS_INVALID);
        check_screen(Some((320, 240)), 319, 239, "n").unwrap();
    }

    fn dummy_request(bundle: &str, hap: PathBuf) -> RecordRequest {
        RecordRequest {
            packages: vec![EmulatorPackage {
                hap,
                role: crate::emulator::PackageRole::Entry,
                module: "entry".to_string(),
            }],
            entry: 0,
            bundle: bundle.to_string(),
            module: "entry".to_string(),
            ability: "EntryAbility".to_string(),
            device_id: None,
            emulator_dir: PathBuf::new(),
            hdc: None,
            hilog_tag: "HAPSIM_P6".to_string(),
            out: PathBuf::new(),
            profile: "phone".to_string(),
            timeout_ms: None,
            steps: None,
            steps_file: None,
            unattended: false,
            emulator_start: None,
            max_runtime_ms: None,
        }
    }

    #[test]
    fn non_complex_app_discovers_o5_steps_next_to_the_hap() {
        let root = test_dir("discover");
        let apps = root.join("apps");
        let app = apps.join("demo");
        fs::create_dir_all(&app).unwrap();
        let hap = app.join("entry.hap");
        fs::write(&hap, b"x").unwrap();
        let steps = app.join("o5-steps.txt");
        fs::write(&steps, "capture 01\n").unwrap();
        let mut request = dummy_request("com.example.demo", hap.clone());
        let script = resolve_script(&request, &apps, None).unwrap();
        assert_eq!(script.plan.len(), 1);
        assert_eq!(script.path, "tools/apps/demo/o5-steps.txt");
        fs::remove_file(&steps).unwrap();
        let error = resolve_script(&request, &apps, None).unwrap_err();
        assert_eq!(error.reason, "config");
        assert!(error.detail.contains("o5-steps.txt"));
        // A built-in name is only meaningful for the complex app.
        fs::write(&steps, "capture 01\n").unwrap();
        request.steps = Some(RecordSteps::Short);
        let error = resolve_script(&request, &apps, None).unwrap_err();
        assert_eq!(error.reason, "config");
        let _ = fs::remove_dir_all(&root);
    }

    /// Minimal UITree shaped like the recorded fixture: an anonymous envelope,
    /// a typed root with `pagePath`, and the two home texts as its children.
    fn home_tree(page_path: &str) -> Json {
        fn attrs(pairs: &[(&str, &str)]) -> Json {
            let mut map = BTreeMap::new();
            for (key, value) in pairs {
                map.insert((*key).to_string(), Json::Str((*value).to_string()));
            }
            Json::Obj(map)
        }
        fn node(attributes: Json, children: Vec<Json>) -> Json {
            let mut map = BTreeMap::new();
            map.insert("attributes".to_string(), attributes);
            map.insert("children".to_string(), Json::Arr(children));
            Json::Obj(map)
        }
        node(
            attrs(&[("id", ""), ("type", "")]),
            vec![node(
                attrs(&[("id", ""), ("type", "root"), ("pagePath", page_path)]),
                vec![
                    node(
                        attrs(&[
                            ("id", "p6_home_title"),
                            ("type", "Text"),
                            ("text", "P6 COMPLEX HOME"),
                        ]),
                        vec![],
                    ),
                    node(
                        attrs(&[
                            ("id", "p6_home_count"),
                            ("type", "Text"),
                            ("text", "P6-COUNT: 0"),
                        ]),
                        vec![],
                    ),
                ],
            )],
        )
    }

    #[test]
    fn expect_hit_returns_ok() {
        let tree = home_tree("pages/Index");
        let canon = hapsim_o5::canon::canonical(&tree);
        assert_eq!(page_path(&tree), Some("pages/Index"));
        let expect = Expect::new(
            &[
                "p6_home_title|Text|P6 COMPLEX HOME",
                "p6_home_count|Text|P6-COUNT: 0",
            ],
            Some("pages/Index"),
        );
        assert!(check_expectations("01-home-initial", &expect, &tree, &canon, None).is_ok());
    }

    #[test]
    fn expect_missing_line_is_record_expect_failed() {
        let tree = home_tree("pages/Index");
        let canon = hapsim_o5::canon::canonical(&tree);
        // The node is absent from this recording: the promised line cannot be
        // found even though the page is right.
        let expect = Expect::new(
            &["p6_item_0|Button|OPEN alpha"],
            Some("pages/Index"),
        );
        let error =
            check_expectations("01-home-initial", &expect, &tree, &canon, None).unwrap_err();
        assert_eq!(error.reason, RECORD_EXPECT_FAILED);
        assert_eq!(error.exit, 1);
        assert!(
            error.detail.contains("canonical line missing: p6_item_0"),
            "{}",
            error.detail
        );
        // The canonical digest travels on stderr even though the out tree is
        // deleted on failure.
        assert!(
            error.detail.contains(&sha256_hex(canon.as_bytes())),
            "{}",
            error.detail
        );
    }

    #[test]
    fn expect_page_path_mismatch_fails() {
        let tree = home_tree("pages/Detail");
        let canon = hapsim_o5::canon::canonical(&tree);
        let expect = Expect::new(&[], Some("pages/Index"));
        let error = check_expectations("02-detail", &expect, &tree, &canon, None).unwrap_err();
        assert_eq!(error.reason, RECORD_EXPECT_FAILED);
        assert!(
            error.detail.contains("pagePath \"pages/Detail\" != \"pages/Index\""),
            "{}",
            error.detail
        );
        // A tree with no typed root has no pagePath at all, which is also a
        // failure rather than a silent pass.
        let bare = Json::Obj(BTreeMap::new());
        let error = check_expectations("02-detail", &expect, &bare, "", None).unwrap_err();
        assert_eq!(error.reason, RECORD_EXPECT_FAILED);
        assert!(error.detail.contains("pagePath missing"), "{}", error.detail);
    }

    #[test]
    fn expect_changed_unchanged_canon_fails() {
        let tree = home_tree("pages/Settings");
        let canon = hapsim_o5::canon::canonical(&tree);
        let previous = sha256_hex(canon.as_bytes());
        let expect = Expect {
            lines: Vec::new(),
            page_path: None,
            changed: true,
        };
        let error = check_expectations(
            "06-settings-scrolled",
            &expect,
            &tree,
            &canon,
            Some(previous.as_str()),
        )
        .unwrap_err();
        assert_eq!(error.reason, RECORD_EXPECT_FAILED);
        assert!(
            error.detail.contains("unchanged from the previous capture"),
            "{}",
            error.detail
        );
        // A different previous capture satisfies `changed` without touching
        // the line/page assertions.
        assert!(check_expectations(
            "06-settings-scrolled",
            &expect,
            &tree,
            &canon,
            Some("deadbeef"),
        )
        .is_ok());
    }

    /// P7-A's replay semantics live in `short` step 2 (`NO_EXPECT`) plus the
    /// shared home assertion on step 1; pin that shape so a later edit to the
    /// chain cannot silently relax what the two-frame fixture replays.
    #[test]
    fn short_plan_pins_the_p7a_assertion_combo() {
        let plan = builtin_plan(RecordSteps::Short);
        assert_eq!(plan.len(), 3);
        match &plan[0] {
            PlanStep::Capture { id, expect } => {
                assert_eq!(id, "01-home-initial");
                assert_eq!(expect.page_path.as_deref(), Some("pages/Index"));
                assert!(expect
                    .lines
                    .iter()
                    .any(|line| line == "p6_home_count|Text|P6-COUNT: 0"));
                assert!(!expect.changed);
            }
            other => panic!("unexpected first step: {other:?}"),
        }
        match &plan[1] {
            PlanStep::Click(id) => assert_eq!(id, "p6_home_tap"),
            other => panic!("unexpected second step: {other:?}"),
        }
        match &plan[2] {
            PlanStep::Capture { id, expect } => {
                assert_eq!(id, "02-home-tap");
                // NO_EXPECT is deliberate: P7-A's post-tap frame is compared
                // byte-for-byte by replay, not asserted against live text.
                assert!(expect.lines.is_empty());
                assert!(expect.page_path.is_none());
                assert!(!expect.changed);
            }
            other => panic!("unexpected third step: {other:?}"),
        }
    }

    fn fake_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
        // Write to a private name, then rename: a script that is exec'd while
        // another test thread happens to fork holds a write descriptor for a
        // moment, which surfaces as ETXTBSY.  Nothing execs the private name,
        // so the visible file never has a writer attached.
        let path = dir.join(name);
        let staging = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        fs::write(&staging, body).unwrap();
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&staging, &path).unwrap();
        path
    }

    /// Fake hdc: the uninstall always succeeds, `bm dump` runs `probe`.
    fn fake_probe_hdc(dir: &Path, probe: &str) -> PathBuf {
        fake_executable(
            dir,
            "hdc",
            &format!(
                "#!/bin/sh\ncase \"$*\" in\n  *\"bm uninstall\"*) echo 'uninstall bundle successfully'; exit 0 ;;\n  *\"bm dump\"*) {probe} ;;\n  *) exit 1 ;;\nesac\n"
            ),
        )
    }

    /// `uninstall_and_probe` with one installed package and the given
    /// `bm dump` behavior (`rm` the returned root afterwards).
    fn probe_with(tag: &str, probe: &str) -> (PathBuf, Json, Option<String>) {
        let root = test_dir(tag);
        let hdc = fake_probe_hdc(&root, probe);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let (json, failure) = uninstall_and_probe(
            &request,
            &hdc,
            "127.0.0.1:5555",
            1,
            Duration::from_secs(10),
        );
        (root, json, failure)
    }

    #[test]
    fn uninstall_probe_counts_the_registered_not_found_text_as_absent() {
        let (root, json, failure) = probe_with(
            "probe-absent",
            "printf '%s\\n' 'error: failed to get information and the parameters may be wrong.'; exit 0",
        );
        assert_eq!(failure, None);
        assert_eq!(json.get("ok").and_then(Json::as_bool), Some(true));
        assert_eq!(json.get("absent").and_then(Json::as_bool), Some(true));
        assert_eq!(json.get("probeRc").and_then(Json::as_f64), Some(0.0));
        assert_eq!(
            json.get("probeVerdict").and_then(Json::as_str),
            Some("absent")
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The judge reads the raw merged output, never the 240-character
    /// `probeSummary`: a reply whose registered marker starts after byte 240
    /// must still prove absence even though the summary cannot show it.
    #[test]
    fn absence_is_judged_on_raw_output_not_the_truncated_summary() {
        let padding = "x".repeat(300);
        let probe = format!(
            "printf '%s\\n' '{padding}' \
             'error: failed to get information and the parameters may be wrong.'; exit 0"
        );
        let (root, json, failure) = probe_with("probe-long-marker", &probe);
        assert_eq!(failure, None);
        assert_eq!(json.get("absent").and_then(Json::as_bool), Some(true));
        let summary = json
            .get("probeSummary")
            .and_then(Json::as_str)
            .expect("probeSummary is a string");
        assert!(
            !summary.contains("failed to get information"),
            "probeSummary must be capped before the marker: {summary}"
        );
        assert!(
            summary.len() <= 243,
            "probeSummary is not capped at 240 + \"...\": {}",
            summary.len()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_registered_not_found_reply_proves_absence() {
        for marker in BM_DUMP_NOT_FOUND {
            assert!(bm_dump_reports_absent(marker), "{marker}");
            assert!(bm_dump_reports_absent(&format!(
                "{marker} and the parameters may be wrong."
            )));
        }
        // The offline reply is rc=0 too, but is not a registered absence.
        assert!(!bm_dump_reports_absent(
            "[Fail]ExecuteCommand need connect-key? please confirm a device by help info"
        ));
        assert!(!bm_dump_reports_absent(""));
    }

    #[test]
    fn uninstall_probe_serializes_a_missing_exit_code_as_null() {
        // Killed by a signal: code is None, so probeRc must be JSON null, not 0.
        let (root, json, failure) = probe_with("probe-signal", "kill -TERM $$");
        assert!(failure.is_some());
        assert_eq!(json.get("probeRc"), Some(&Json::Null));
        assert_eq!(json.get("absent").and_then(Json::as_bool), Some(false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstall_probe_refuses_an_offline_probe_that_exits_zero() {
        // The offline device answers rc=0 with the connect-key text; treating
        // "output does not name the bundle" as absence would be fail-open.
        let (root, json, failure) = probe_with(
            "probe-offline",
            "printf '%s\\n' '[Fail]ExecuteCommand need connect-key? please confirm a device by help info'; exit 0",
        );
        let failure = failure.expect("an offline probe must not prove absence");
        assert!(
            failure.contains("did not report the bundle as absent"),
            "{failure}"
        );
        assert_eq!(json.get("ok").and_then(Json::as_bool), Some(false));
        assert_eq!(json.get("absent").and_then(Json::as_bool), Some(false));
        assert_eq!(json.get("probeRc").and_then(Json::as_f64), Some(0.0));
        assert_eq!(
            json.get("probeVerdict").and_then(Json::as_str),
            Some("unproven")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstall_probe_records_a_non_zero_rc_as_failure() {
        let (root, json, failure) = probe_with("probe-rc1", "exit 1");
        let failure = failure.expect("rc=1 probe must not prove absence");
        assert!(failure.contains("bm dump rc=1"), "{failure}");
        assert_eq!(json.get("ok").and_then(Json::as_bool), Some(false));
        assert_eq!(json.get("absent").and_then(Json::as_bool), Some(false));
        assert_eq!(json.get("probeRc").and_then(Json::as_f64), Some(1.0));
        let _ = fs::remove_dir_all(&root);
    }

    /// Low-priority ① (item 178): the uninstall event line carries `probeRc=`
    /// for both the numeric and the null shape.  Deleting the field from the
    /// format string reds both assertions.
    #[test]
    fn uninstall_event_line_carries_the_numeric_and_null_probe_rc() {
        fn doc(probe_rc: Json, ok: bool) -> Json {
            let mut map = BTreeMap::new();
            map.insert("schemaVersion".to_string(), Json::Num(1.0));
            map.insert(
                "kind".to_string(),
                Json::Str("hapsim-o5-uninstall".to_string()),
            );
            map.insert("ok".to_string(), Json::Bool(ok));
            map.insert("absent".to_string(), Json::Bool(false));
            map.insert("probeRc".to_string(), probe_rc);
            Json::Obj(map)
        }
        let (_, events) =
            capture_events(|| emit_uninstall_event(1, &doc(Json::Num(0.0), true), false));
        assert!(
            events.contains("HAPSIM-O5-UNINSTALL ok packages=1 absent=false probeRc=0"),
            "{events}"
        );
        // A spawn failure or signal has no exit code; the evidence document
        // and the event line both say null.
        let (_, events) = capture_events(|| emit_uninstall_event(2, &doc(Json::Null, false), true));
        assert!(
            events.contains("HAPSIM-O5-UNINSTALL failed packages=2 absent=false probeRc=null"),
            "{events}"
        );
    }

    /// D9: the first failure detail says whether the uninstall command could
    /// not start or merely printed no success marker; the two are different
    /// sentences, not one shared "did not report success".
    #[test]
    fn uninstall_probe_distinguishes_spawn_failure_from_output_mismatch() {
        let spawn_root = test_dir("probe-spawn-distinct");
        let request = dummy_request("com.hapsim.p6complex", spawn_root.join("entry.hap"));
        let (_, failure) = uninstall_and_probe(
            &request,
            &spawn_root.join("no-such-hdc"),
            "127.0.0.1:5555",
            1,
            Duration::from_millis(100),
        );
        let failure = failure.expect("a missing hdc cannot prove absence");
        assert!(failure.contains("could not start"), "{failure}");
        assert!(!failure.contains("did not report success"), "{failure}");

        let out_root = test_dir("probe-output-distinct");
        let hdc = fake_executable(
            &out_root,
            "hdc",
            "#!/bin/sh\ncase \"$*\" in\n  *\"bm uninstall\"*) echo nope; exit 0 ;;\n  \
             *\"bm dump\"*) printf '%s\\n' 'error: failed to get information and the parameters may be wrong.'; exit 0 ;;\n  \
             *) exit 1 ;;\nesac\n",
        );
        let request = dummy_request("com.hapsim.p6complex", out_root.join("entry.hap"));
        let (_, failure) =
            uninstall_and_probe(&request, &hdc, "127.0.0.1:5555", 1, Duration::from_secs(5));
        let failure = failure.expect("an uninstall without its marker must fail");
        assert!(failure.contains("did not report success"), "{failure}");
        assert!(!failure.contains("could not start"), "{failure}");
        let _ = fs::remove_dir_all(&spawn_root);
        let _ = fs::remove_dir_all(&out_root);
    }
    #[test]
    fn failed_uninstall_still_persists_its_evidence() {
        let (probe_root, json, failure) = probe_with("persist-failed", "exit 1");
        assert!(failure.is_some());
        let root = test_dir("persist-out");
        let out = root.join("out");
        fs::create_dir_all(out.join("emulator")).unwrap();
        fs::write(out.join("manifest.json"), b"{}\n").unwrap();
        fs::write(out.join("SHA256SUMS"), "").unwrap();
        let mut request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        request.out = out.clone();
        persist_uninstall(&request, &json, None).unwrap();
        let written = fs::read_to_string(out.join("emulator/uninstall.json")).unwrap();
        let parsed = json::parse(&written).unwrap();
        assert_eq!(parsed.get("ok").and_then(Json::as_bool), Some(false));
        assert_eq!(parsed.get("absent").and_then(Json::as_bool), Some(false));
        assert_eq!(parsed.get("probeRc").and_then(Json::as_f64), Some(1.0));
        let sums = fs::read_to_string(out.join("SHA256SUMS")).unwrap();
        assert!(sums.contains("  manifest.json\n"), "{sums}");
        assert!(sums.contains("  emulator/uninstall.json\n"), "{sums}");
        let mode = fs::metadata(out.join("emulator/uninstall.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&probe_root);
    }

    /// Pin the branch *order* `unattended_inner` uses after a successful
    /// recording.  Calling `persist_uninstall` directly (as the test above
    /// does) cannot see a swap that returns the cleanup failure first; this
    /// test drives `persist_cleanup`, so moving the write after the failure
    /// return leaves no uninstall.json and turns red.
    #[test]
    fn failed_cleanup_persists_before_it_reports_the_failure() {
        let (probe_root, json, failure) = probe_with("persist-order", "exit 1");
        let failure = failure.expect("rc=1 probe must be a cleanup failure");
        let root = test_dir("persist-order-out");
        let out = root.join("out");
        fs::create_dir_all(out.join("emulator")).unwrap();
        fs::write(out.join("manifest.json"), b"{}\n").unwrap();
        fs::write(out.join("SHA256SUMS"), "").unwrap();
        let mut request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        request.out = out.clone();
        match persist_cleanup(&request, Some(&json), Some(failure), None) {
            Err(UnattendedEnd::Error(err)) => {
                assert_eq!(err.reason, UNINSTALL_FAILED);
                assert_eq!(err.exit, 1);
            }
            _ => panic!("a failed cleanup must still be reported as an error"),
        }
        let written = fs::read_to_string(out.join("emulator/uninstall.json"))
            .expect("uninstall.json must reach disk before the failure is reported");
        let parsed = json::parse(&written).unwrap();
        assert_eq!(parsed.get("ok").and_then(Json::as_bool), Some(false));
        // The refreshed two-column manifest really covers the tree (the same
        // check `sha256sum -c` performs).
        let sums = fs::read_to_string(out.join("SHA256SUMS")).unwrap();
        assert!(sums.contains("  manifest.json\n"), "{sums}");
        assert!(sums.contains("  emulator/uninstall.json\n"), "{sums}");
        for line in sums.lines() {
            let (hash, rel) = line.split_once("  ").expect(line);
            let bytes = fs::read(out.join(rel)).unwrap();
            assert_eq!(hash, sha256_hex(&bytes), "{rel}");
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&probe_root);
    }

    /// A recorded tree with the two files `persist_uninstall` needs.
    fn cleanup_request(tag: &str) -> (PathBuf, RecordRequest) {
        let root = test_dir(tag);
        let out = root.join("out");
        fs::create_dir_all(out.join("emulator")).unwrap();
        fs::write(out.join("manifest.json"), b"{}\n").unwrap();
        fs::write(out.join("SHA256SUMS"), "").unwrap();
        let mut request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        request.out = out;
        (root, request)
    }

    fn recorded_ok() -> Result<(usize, String, Json), O5Error> {
        let mut document = BTreeMap::new();
        document.insert(
            "kind".to_string(),
            Json::Str("hapsim-o5-record".to_string()),
        );
        Ok((2, "manifest-sha".to_string(), Json::Obj(document)))
    }

    fn uninstall_doc() -> Json {
        let mut map = BTreeMap::new();
        map.insert("schemaVersion".to_string(), Json::Num(1.0));
        map.insert(
            "kind".to_string(),
            Json::Str("hapsim-o5-uninstall".to_string()),
        );
        map.insert("ok".to_string(), Json::Bool(false));
        map.insert("absent".to_string(), Json::Bool(false));
        map.insert("probeRc".to_string(), Json::Num(1.0));
        Json::Obj(map)
    }

    fn stopped_report() -> StopReport {
        StopReport {
            state: StopState::Stopped,
            rc: Some(0),
            detail: "stopped".to_string(),
        }
    }

    fn persisted_stop(request: &RecordRequest) -> Json {
        let written = fs::read_to_string(request.out.join("emulator/uninstall.json"))
            .expect("uninstall.json must be on disk");
        json::parse(&written)
            .unwrap()
            .get("stop")
            .cloned()
            .expect("stop object")
    }

    /// F2 call-point order: with a failed cleanup the evidence is written
    /// first, the uninstall failure is returned, and the injected recheck is
    /// never reached.  Deleting the `persist_cleanup` call makes this red;
    /// moving it after the recheck makes the recheck flag red.
    #[test]
    fn success_with_failed_cleanup_persists_the_stop_result_first() {
        let (root, request) = cleanup_request("finish-uninstall-failed");
        let mut recheck_called = false;
        let result = finish_recording(
            &request,
            recorded_ok(),
            Some(uninstall_doc()),
            Some("bm dump rc=1 (absence not proven)".to_string()),
            Some(stopped_report()),
            |_| {
                recheck_called = true;
                Ok(())
            },
        );
        match result {
            Err(UnattendedEnd::Error(error)) => {
                assert_eq!(error.reason, UNINSTALL_FAILED);
                assert_eq!(error.exit, 1);
            }
            _ => panic!("a failed cleanup must be reported"),
        }
        assert!(
            !recheck_called,
            "the cleanup failure must return before the second replay"
        );
        let stop = persisted_stop(&request);
        assert_eq!(stop.get("state").and_then(Json::as_str), Some("stopped"));
        assert_eq!(stop.get("rc").and_then(Json::as_f64), Some(0.0));
        assert_eq!(stop.get("detail").and_then(Json::as_str), Some("stopped"));
        let sums = fs::read_to_string(request.out.join("SHA256SUMS")).unwrap();
        assert!(sums.contains("  emulator/uninstall.json\n"), "{sums}");
        let _ = fs::remove_dir_all(&root);
    }

    /// F2 call-point order: the injected recheck fails *after* the uninstall
    /// proof (including the stop object) reached disk.  Moving the persist
    /// after the recheck makes the file disappear and this cell red.
    #[test]
    fn recheck_failure_keeps_the_persisted_evidence() {
        let (root, request) = cleanup_request("finish-recheck-failed");
        let result = finish_recording(
            &request,
            recorded_ok(),
            Some(uninstall_doc()),
            None,
            Some(stopped_report()),
            |_| {
                Err(O5Error::new(
                    RECORD_SELFCHECK_FAILED,
                    "post-uninstall replay failed (exit 1)",
                    1,
                ))
            },
        );
        match result {
            Err(UnattendedEnd::Error(error)) => {
                assert_eq!(error.reason, RECORD_SELFCHECK_FAILED);
                assert_eq!(error.exit, 1);
            }
            _ => panic!("a recheck failure must be reported"),
        }
        let stop = persisted_stop(&request);
        assert_eq!(stop.get("state").and_then(Json::as_str), Some("stopped"));
        let _ = fs::remove_dir_all(&root);
    }

    /// D8 success path: a stop failure is evidence first, then the new reason
    /// (`emulator-stop-failed`, exit 1), and the second replay never runs.
    #[test]
    fn a_stop_failure_after_a_recording_persists_evidence_then_fails() {
        let (root, request) = cleanup_request("finish-stop-failed");
        let failed = StopReport {
            state: StopState::Rc,
            rc: Some(5),
            detail: "stop.sh_rc_5".to_string(),
        };
        let result = finish_recording(
            &request,
            recorded_ok(),
            Some(uninstall_doc()),
            None,
            Some(failed),
            |_| panic!("a failed stop must return before the second replay"),
        );
        match result {
            Err(UnattendedEnd::Error(error)) => {
                assert_eq!(error.reason, EMULATOR_STOP_FAILED);
                assert_eq!(error.exit, 1);
                assert!(error.detail.contains("stop.sh_rc_5"), "{}", error.detail);
            }
            _ => panic!("a failed stop must be reported"),
        }
        let stop = persisted_stop(&request);
        assert_eq!(stop.get("state").and_then(Json::as_str), Some("rc"));
        assert_eq!(stop.get("rc").and_then(Json::as_f64), Some(5.0));
        assert_eq!(
            stop.get("detail").and_then(Json::as_str),
            Some("stop.sh_rc_5")
        );
        let _ = fs::remove_dir_all(&root);
    }
    /// Fake start/stop pair.  The stop script appends one byte per call and
    /// exits with `stop_rc`, so a test can count calls (0, 1, 2) and also
    /// model a failing stop (the WARN path that must not change the outcome).
    fn start_stop_pair(
        root: &Path,
        tag: &str,
        start_body: &str,
        stop_rc: u8,
    ) -> (PathBuf, PathBuf, PathBuf) {
        let marker = root.join("stopped");
        let start = fake_executable(root, &format!("{tag}-start.sh"), start_body);
        let stop = fake_executable(
            root,
            &format!("{tag}-stop.sh"),
            &format!(
                "#!/bin/sh\nprintf x >> '{}'\nexit {stop_rc}\n",
                marker.display()
            ),
        );
        (start, stop, marker)
    }

    fn stop_calls(marker: &Path) -> usize {
        fs::read(marker).map(|bytes| bytes.len()).unwrap_or(0)
    }

    /// `Command::spawn` can report ETXTBSY when another test thread forks
    /// while this fake script's write descriptor is briefly inherited (the
    /// same fork/exec window the lock test documents).  Retry only that
    /// symptom, briefly; every other outcome is returned unchanged.
    /// Retry the whole start call on a *reported* ETXTBSY detail.  Production
    /// now retries the spawn itself (`emulator::spawn_retrying_text_busy`, the
    /// shared 40 x 5 ms helper), so this wrapper is normally a single call;
    /// it stays as the test entry point for the start-path tests.
    fn start_emulator_retrying_text_busy(
        request: &RecordRequest,
        hdc: &Path,
        start: &Path,
        stop: &Path,
        timeout: Duration,
        start_timeout: Duration,
        wait_ms: u64,
    ) -> Result<(String, EmulatorGuard), UnattendedEnd> {
        for _ in 0..40 {
            match start_emulator(request, hdc, start, stop, timeout, start_timeout, wait_ms) {
                Err(UnattendedEnd::Error(err)) if err.detail.contains("Text file busy") => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                other => return other,
            }
        }
        start_emulator(request, hdc, start, stop, timeout, start_timeout, wait_ms)
    }

    fn expect_start_failure(result: Result<(String, EmulatorGuard), UnattendedEnd>) -> O5Error {
        match result {
            Err(UnattendedEnd::Error(err)) => {
                assert_eq!(err.reason, EMULATOR_START_FAILED);
                assert_eq!(err.exit, 2);
                err
            }
            Err(UnattendedEnd::Skipped(_)) => panic!("expected an error, not a skip"),
            Ok(_) => panic!("expected an error, got a started emulator"),
        }
    }

    /// Fake `hdc` for the two-probe target cells.  `list targets` bumps a probe
    /// counter and runs `answers` (which may branch on `$n`, 1-based);
    /// `install` appends one byte to an install counter.  Both counters are
    /// files under `root`, so a test can assert call counts directly.
    fn fake_sequential_hdc(root: &Path, answers: &str) -> PathBuf {
        let probes = root.join("hdc-probes");
        let installs = root.join("hdc-installs");
        fake_executable(
            root,
            "hdc-seq",
            &format!(
                "#!/bin/sh\n\
                 probes='{}'\n\
                 installs='{}'\n\
                 case \"$*\" in\n\
                   'list targets')\n\
                     n=$(cat \"$probes\" 2>/dev/null || echo 0)\n\
                     n=$((n+1))\n\
                     printf '%s\\n' \"$n\" > \"$probes\"\n\
                     {answers}\n\
                     ;;\n\
                   install*)\n\
                     printf x >> \"$installs\"\n\
                     printf '%s\\n' 'install bundle successfully'\n\
                     ;;\n\
                   *)\n\
                     exit 1\n\
                     ;;\n\
                 esac\n",
                probes.display(),
                installs.display()
            ),
        )
    }

    fn probe_count(root: &Path) -> u32 {
        fs::read_to_string(root.join("hdc-probes"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0)
    }

    fn bytes_at(path: &Path) -> usize {
        fs::read(path).map(|bytes| bytes.len()).unwrap_or(0)
    }

    /// B (item 178): two probes that agree on one target proceed, and the
    /// install continuation runs exactly once (the fake hdc counts both the
    /// `list targets` calls and the install command).
    #[test]
    fn a_stable_unique_target_proceeds_to_install_once() {
        let root = test_dir("target-stable");
        let hdc = fake_sequential_hdc(&root, "printf '%s\\n' '127.0.0.1:5555'");
        let mut installs = 0;
        let device = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            None,
            || panic!("a stable target must not start the emulator"),
            |device, guard| {
                assert!(guard.is_none(), "a stable target owns no emulator");
                run_command(
                    &hdc,
                    &["install".to_string(), "entry.hap".to_string()],
                    Duration::from_secs(5),
                );
                installs += 1;
                device
            },
        ) {
            Ok(device) => device,
            Err(_) => panic!("two identical unique probes must proceed"),
        };
        assert_eq!(device, "127.0.0.1:5555");
        assert_eq!(installs, 1, "the continuation must run once");
        assert_eq!(probe_count(&root), 2, "both probes must run");
        assert_eq!(bytes_at(&root.join("hdc-installs")), 1);
        let _ = fs::remove_dir_all(&root);
    }

    /// B (item 178): a first probe that saw one target and a second that saw
    /// two must fail closed with the existing `device-ambiguous`/exit 2 and
    /// never reach install.  Deleting the second probe (using the first result
    /// directly) makes this cell red.
    #[test]
    fn a_target_list_that_changes_between_probes_fails_closed_before_install() {
        let root = test_dir("target-changed");
        let hdc = fake_sequential_hdc(
            &root,
            "if [ \"$n\" -eq 1 ]; then printf '%s\\n' '127.0.0.1:5555'; \
             else printf '%s\\n' '127.0.0.1:5555' '127.0.0.1:5557'; fi",
        );
        let mut installs = 0;
        let err = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            None,
            || panic!("a changed target list must not start the emulator"),
            |_device, _guard| installs += 1,
        ) {
            Err(UnattendedEnd::Error(err)) => err,
            Err(UnattendedEnd::Skipped(_)) => panic!("a changed list is an error, not a skip"),
            Ok(()) => panic!("a changed target list must fail closed"),
        };
        assert_eq!(err.reason, "device-ambiguous");
        assert_eq!(err.exit, 2);
        assert!(
            err.detail
                .contains("target list changed between two probes"),
            "{}",
            err.detail
        );
        assert_eq!(installs, 0, "no install may run on an inconsistent list");
        assert_eq!(bytes_at(&root.join("hdc-installs")), 0);
        let _ = fs::remove_dir_all(&root);
    }

    /// B (item 178): empty -> one target is also a change, so it fails closed
    /// instead of starting the emulator (the old 0 branch) or selecting the
    /// target.  Mutating the equality check to "only look at the second
    /// probe" makes this cell red.
    #[test]
    fn an_empty_first_probe_and_a_target_second_probe_fails_closed_without_starting() {
        let root = test_dir("target-0-then-1");
        let hdc = fake_sequential_hdc(
            &root,
            "if [ \"$n\" -eq 1 ]; then printf '%s\\n' '[Empty]'; \
             else printf '%s\\n' '127.0.0.1:5555'; fi",
        );
        let mut installs = 0;
        let err = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            None,
            || panic!("0 -> 1 must not start the emulator"),
            |_device, _guard| installs += 1,
        ) {
            Err(UnattendedEnd::Error(err)) => err,
            Err(UnattendedEnd::Skipped(_)) => panic!("a changed list is an error, not a skip"),
            Ok(()) => panic!("0 -> 1 must fail closed"),
        };
        assert_eq!(err.reason, "device-ambiguous");
        assert_eq!(err.exit, 2);
        assert!(
            err.detail
                .contains("target list changed between two probes"),
            "{}",
            err.detail
        );
        assert_eq!(installs, 0);
        let _ = fs::remove_dir_all(&root);
    }

    /// B (item 178): two empty probes keep the existing behaviour — the
    /// emulator start runs (and owns the guard), then the continuation installs
    /// once.
    #[test]
    fn two_empty_probes_still_start_the_emulator() {
        let root = test_dir("target-0-0");
        let hdc = fake_sequential_hdc(&root, "printf '%s\\n' '[Empty]'");
        let started = root.join("start-calls");
        let start_script = fake_executable(
            &root,
            "start.sh",
            &format!("#!/bin/sh\nprintf x >> '{}'\n", started.display()),
        );
        let stop_script = fake_executable(&root, "stop.sh", "#!/bin/sh\nexit 0\n");
        let mut installs = 0;
        let device = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            None,
            || {
                run_command(&start_script, &[], Duration::from_secs(5));
                Ok((
                    "127.0.0.1:5555".to_string(),
                    EmulatorGuard::armed(stop_script),
                ))
            },
            |device, guard| {
                assert!(guard.is_some(), "a started emulator must own a guard");
                installs += 1;
                drop(guard);
                device
            },
        ) {
            Ok(device) => device,
            Err(_) => panic!("two empty probes must start the emulator"),
        };
        assert_eq!(device, "127.0.0.1:5555");
        assert_eq!(bytes_at(&started), 1, "start must run once");
        assert_eq!(installs, 1, "the continuation must run once");
        assert_eq!(probe_count(&root), 2, "both probes must run");
        let _ = fs::remove_dir_all(&root);
    }

    /// Item 178 follow-up: an explicit `--device-id` that appears once in each
    /// of two identical multi-target probes is the user's choice, not a guess,
    /// and proceeds to install once.  Requiring a unique list here reds this
    /// cell.
    #[test]
    fn an_explicit_device_id_in_an_identical_multi_target_list_proceeds() {
        let root = test_dir("target-multi-id");
        let hdc = fake_sequential_hdc(&root, "printf '%s\\n' '127.0.0.1:5555' '127.0.0.1:5557'");
        let mut installs = 0;
        let device = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            Some("127.0.0.1:5555"),
            || panic!("an explicit device id must not start the emulator"),
            |device, guard| {
                assert!(guard.is_none(), "an explicit selection owns no emulator");
                installs += 1;
                device
            },
        ) {
            Ok(device) => device,
            Err(_) => panic!("an id present exactly once in both probes must proceed"),
        };
        assert_eq!(device, "127.0.0.1:5555");
        assert_eq!(installs, 1);
        assert_eq!(probe_count(&root), 2);
        let _ = fs::remove_dir_all(&root);
    }

    /// Item 178 follow-up: the id must appear **exactly once** in each probe.
    /// A duplicate line is ambiguous even though `any` would accept it;
    /// relaxing `count() == 1` back to `any` makes this cell red.
    #[test]
    fn a_duplicate_device_id_in_both_probes_fails_closed_before_install() {
        let root = test_dir("target-duplicate-id");
        let hdc = fake_sequential_hdc(&root, "printf '%s\\n' '127.0.0.1:5555' '127.0.0.1:5555'");
        let mut installs = 0;
        let err = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            Some("127.0.0.1:5555"),
            || panic!("an ambiguous id must not start the emulator"),
            |_device, _guard| installs += 1,
        ) {
            Err(UnattendedEnd::Error(err)) => err,
            Err(UnattendedEnd::Skipped(_)) => panic!("a duplicate id is an error, not a skip"),
            Ok(()) => panic!("a duplicate id must fail closed"),
        };
        assert_eq!(err.reason, "device-ambiguous");
        assert_eq!(err.exit, 2);
        assert!(
            err.detail
                .contains("must appear exactly once in both target lists"),
            "{}",
            err.detail
        );
        assert_eq!(installs, 0, "no install may run on an ambiguous id");
        let _ = fs::remove_dir_all(&root);
    }

    /// Item 178 follow-up: once a target is selected, every hdc command except
    /// the two `list targets` probes must name it with `-t <id>`; nothing may
    /// fall back to a default device.  Dropping a `-t` or substituting another
    /// device reds this cell.
    #[test]
    fn every_hdc_command_after_target_selection_carries_the_chosen_id() {
        let root = test_dir("target-t-flag");
        let log = root.join("hdc-argv");
        let hdc = fake_executable(
            &root,
            "hdc-t",
            &format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$*\" >> '{}'\n\
                 case \"$*\" in\n\
                   'list targets') printf '%s\\n' '127.0.0.1:5555' ;;\n\
                   *' install '*) printf '%s\\n' 'install bundle successfully' ;;\n\
                   *' file recv '*) : ;;\n\
                   *' shell '*)\n\
                     case \"$*\" in\n\
                       *'bm uninstall'*) printf '%s\\n' 'uninstall bundle successfully' ;;\n\
                       *'uitest dumpLayout'*)\n\
                         printf '%s\\n' 'DumpLayout saved to /data/local/tmp/hapsim-emu-ready.json'\n\
                         printf '%s\\n' '{{\"attributes\":{{\"type\":\"root\"}}}}' ;;\n\
                       *'aa start'*) printf '%s\\n' 'start ability successfully' ;;\n\
                       *) : ;;\n\
                     esac ;;\n\
                   *) : ;;\n\
                 esac\n",
                log.display()
            ),
        );
        let hap = root.join("entry.hap");
        fs::write(&hap, b"hap").unwrap();
        let package = EmulatorPackage {
            hap: hap.clone(),
            role: crate::emulator::PackageRole::Entry,
            module: "entry".to_string(),
        };
        let mut calls = 0;
        let device = match resolve_target_or_start(
            &hdc,
            Duration::from_secs(5),
            None,
            || panic!("a stable target must not start the emulator"),
            |device, _guard| {
                match install(&hdc, &device, &hap, Duration::from_secs(5)) {
                    InstallOutcome::Ok => {}
                    _ => panic!("the fake install must report success"),
                }
                launch(
                    &hdc,
                    &device,
                    "com.hapsim.p6complex",
                    "EntryAbility",
                    Duration::from_secs(5),
                )
                .expect("the fake launch must report success");
                hdc_shell(&hdc, &device, "echo hi", Duration::from_secs(5));
                hdc_recv(
                    &hdc,
                    &device,
                    "/data/local/tmp/x",
                    &root.join("local.bin"),
                    Duration::from_secs(5),
                );
                wait_for_app(
                    &hdc,
                    &device,
                    "com.hapsim.p6complex",
                    Duration::from_secs(5),
                    Some(1_000),
                )
                .expect("the fake readiness probe must succeed");
                let _ = uninstall(
                    &hdc,
                    &device,
                    "com.hapsim.p6complex",
                    &package,
                    Duration::from_secs(5),
                );
                calls += 1;
                device
            },
        ) {
            Ok(device) => device,
            Err(_) => panic!("a stable target must proceed"),
        };
        assert_eq!(device, "127.0.0.1:5555");
        assert_eq!(calls, 1);
        let logged = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines.get(0), Some(&"list targets"));
        assert_eq!(lines.get(1), Some(&"list targets"));
        assert!(
            lines.len() > 2,
            "the continuation ran no hdc command: {logged}"
        );
        for line in &lines[2..] {
            assert!(
                line.starts_with("-t 127.0.0.1:5555 "),
                "hdc command without the selected target: {line}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Item 180: the two-probe approval is the *only* target selection the
    /// run makes.  Driving `unattended_inner` itself (not just the helper),
    /// install, launch, uninstall and the `bm dump` probe must all name the
    /// approved id.  The fake hdc answers `5557` from the third `list targets`
    /// on, so a reverted single-probe `select_device` inside `record_inner`
    /// (an extra probe) makes every downstream command drift to `5557`.
    #[test]
    fn unattended_inner_installs_and_cleans_up_on_the_approved_target_only() {
        let repo = hapsim_dscore::dev_repo_root()
            .expect("the test binary must run from inside the dev tree");
        let hap = repo
            .join("tools")
            .join("apps")
            .join("complex")
            .join("dist")
            .join("entry-default-signed.hap");
        assert!(hap.is_file(), "missing fixture HAP: {}", hap.display());
        let root = test_dir("unattended-single-target");
        let log = root.join("hdc-argv");
        let probes = root.join("hdc-probes");
        let hdc = fake_executable(
            &root,
            "hdc-single",
            &format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$*\" >> '{}'\n\
                 case \"$*\" in\n\
                   'list targets')\n\
                     n=$(cat '{}' 2>/dev/null || echo 0)\n\
                     n=$((n+1))\n\
                     printf '%s\\n' \"$n\" > '{}'\n\
                     if [ \"$n\" -le 2 ]; then\n\
                       printf '%s\\n' '127.0.0.1:5555'\n\
                     else\n\
                       printf '%s\\n' '127.0.0.1:5557'\n\
                     fi ;;\n\
                   *' install '*) printf '%s\\n' 'install bundle successfully' ;;\n\
                   *) exit 1 ;;\n\
                 esac\n",
                log.display(),
                probes.display(),
                probes.display()
            ),
        );
        let out = root.join("out");
        let mut request = dummy_request(COMPLEX_BUNDLE, hap);
        request.unattended = true;
        request.hdc = Some(hdc);
        request.out = out.clone();
        request.timeout_ms = Some(10_000);

        // Launch fails on purpose: install succeeded, so cleanup still runs,
        // and the run stops without needing the full capture chain.  The
        // failure path removes `out`; the argv log lives outside it.
        let err = match unattended_inner(&request, Instant::now()) {
            Err(UnattendedEnd::Error(err)) => err,
            Err(UnattendedEnd::Skipped(reason)) => {
                panic!("a configured hdc must not be skipped: {reason}")
            }
            Ok(_) => panic!("the fake `aa start` must fail the launch"),
        };
        assert_eq!(err.reason, "launch-failed");
        assert_eq!(err.exit, 1);
        assert!(
            !out.exists(),
            "the failed record must remove its output dir"
        );

        let logged = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        let list_lines = lines.iter().filter(|line| **line == "list targets").count();
        assert_eq!(
            list_lines, 2,
            "record_inner must not probe again (mutating the Some branch back to select_device reds this): {logged}"
        );
        assert_eq!(lines.get(0), Some(&"list targets"));
        assert_eq!(lines.get(1), Some(&"list targets"));
        for line in &lines[2..] {
            assert!(
                line.starts_with("-t 127.0.0.1:5555 "),
                "hdc command without the approved target: {line}"
            );
            assert!(
                !line.contains("127.0.0.1:5557"),
                "hdc command drifted to the post-approval target: {line}"
            );
        }
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("-t 127.0.0.1:5555 install")),
            "install must name the approved target: {logged}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("-t 127.0.0.1:5555 shell")
                    && line.contains("bm uninstall")),
            "cleanup must uninstall on the approved target: {logged}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("-t 127.0.0.1:5555 shell")
                    && line.contains("bm dump")),
            "the absence probe must name the approved target: {logged}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Item 180 follow-up S2: two probes that name different targets fail
    /// closed *before* anything else.  This is the cell that reds when
    /// `probe_targets_twice` falls back to a single probe: the run would then
    /// install on 5555 and end with `launch-failed`/exit 1 instead of
    /// `device-ambiguous`/exit 2.  A1 pins the approved id; S2 pins the
    /// disagreement itself, so neither cell carries the other's argument.
    #[test]
    fn unattended_inner_fails_closed_when_the_two_probes_name_different_targets() {
        let repo = hapsim_dscore::dev_repo_root()
            .expect("the test binary must run from inside the dev tree");
        let hap = repo
            .join("tools")
            .join("apps")
            .join("complex")
            .join("dist")
            .join("entry-default-signed.hap");
        assert!(hap.is_file(), "missing fixture HAP: {}", hap.display());
        let root = test_dir("unattended-probe-disagrees");
        let log = root.join("hdc-argv");
        let probes = root.join("hdc-probes");
        let hdc = fake_executable(
            &root,
            "hdc-disagree",
            &format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$*\" >> '{}'\n\
                 case \"$*\" in\n\
                   'list targets')\n\
                     n=$(cat '{}' 2>/dev/null || echo 0)\n\
                     n=$((n+1))\n\
                     printf '%s\\n' \"$n\" > '{}'\n\
                     if [ \"$n\" -eq 1 ]; then\n\
                       printf '%s\\n' '127.0.0.1:5555'\n\
                     else\n\
                       printf '%s\\n' '127.0.0.1:5557'\n\
                     fi ;;\n\
                   *' install '*) printf '%s\\n' 'install bundle successfully' ;;\n\
                   *) exit 1 ;;\n\
                 esac\n",
                log.display(),
                probes.display(),
                probes.display()
            ),
        );
        let out = root.join("out");
        let mut request = dummy_request(COMPLEX_BUNDLE, hap);
        request.unattended = true;
        request.hdc = Some(hdc);
        request.out = out.clone();
        request.timeout_ms = Some(10_000);

        let err = match unattended_inner(&request, Instant::now()) {
            Err(UnattendedEnd::Error(err)) => err,
            Err(UnattendedEnd::Skipped(reason)) => {
                panic!("a configured hdc must not be skipped: {reason}")
            }
            Ok(_) => panic!("two different probe answers must fail closed"),
        };
        assert_eq!(err.reason, "device-ambiguous");
        assert_eq!(err.exit, 2);
        assert!(
            err.detail
                .contains("target list changed between two probes"),
            "{}",
            err.detail
        );
        // The detail must name what changed, not just repeat the length.
        assert!(
            err.detail.contains("127.0.0.1:5555") && err.detail.contains("127.0.0.1:5557"),
            "{}",
            err.detail
        );

        let logged = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(
            lines,
            vec!["list targets", "list targets"],
            "a disagreement must stop before any other hdc command: {logged}"
        );
        assert!(
            !logged.contains("install"),
            "no install may run on an inconsistent target list: {logged}"
        );
        assert!(!out.exists(), "the prelude must not create the output dir");
        let _ = fs::remove_dir_all(&root);
    }

    /// Item 183 F4-1: `check_expectations` is not just a helper -- the `?` in
    /// the recording loop must actually end the run.  This drives the
    /// production entry (`record` -> `record_inner`) with a fake hdc and the
    /// tracked components HAP, so the fake UITree reaches the assertion with
    /// its expected node missing.  Changing that `?` to `let _ =` makes this
    /// cell fail (the run then reaches self-check/success instead of
    /// `record-expect-failed`); breaking the predicate instead reds the
    /// helper cells.  The fake argv proves install/launch/capture really ran.
    #[test]
    fn record_loop_propagates_expect_failure_and_removes_out() {
        let repo = hapsim_dscore::dev_repo_root()
            .expect("the test binary must run from inside the dev tree");
        let hap = repo
            .join("tools")
            .join("apps")
            .join("components")
            .join("dist")
            .join("entry-default-signed.hap");
        assert!(hap.is_file(), "missing fixture HAP: {}", hap.display());
        let steps_file = repo
            .join("tools")
            .join("apps")
            .join("components")
            .join("testdata")
            .join("o5-steps-fail.txt");
        assert!(
            steps_file.is_file(),
            "missing unit-test step script: {}",
            steps_file.display()
        );
        // The tracked 300x120 frame keeps the fake tree's root bounds
        // (`[0,0][300,120]`) consistent, so decode/normalize pass.
        let png = repo
            .join("tests")
            .join("fixtures")
            .join("o5")
            .join("frames")
            .join("0001-01-home-initial.png");
        assert!(png.is_file(), "missing PNG fixture: {}", png.display());

        let root = test_dir("record-expect-fail");
        let tree_path = root.join("tree.json");
        // Capture succeeds and returns a populated page; only the script's
        // expected `cmp_home_open` node is absent, which is exactly the
        // "device collected, state wrong" case `record-expect-failed` names.
        fs::write(
            &tree_path,
            br#"{"attributes":{"id":"","type":"","bounds":"[0,0][300,120]"},"children":[{"attributes":{"id":"","type":"root","pagePath":"pages/Index","bounds":"[0,0][300,120]"},"children":[{"attributes":{"id":"cmp_home_title","type":"Text","text":"P6 COMPONENTS HOME","bounds":"[10,10][200,40]"},"children":[]}]}]}"#,
        )
        .unwrap();
        let log = root.join("hdc-argv");
        let hdc = fake_executable(
            &root,
            "hdc-record-expect-fail",
            &format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$*\" >> '{}'\n\
                 for a in \"$@\"; do last=\"$a\"; done\n\
                 case \"$*\" in\n\
                   'list targets') printf '%s\\n' '127.0.0.1:5555' ;;\n\
                   *' install '*) printf '%s\\n' 'install bundle successfully' ;;\n\
                   *' file recv '*)\n\
                     case \"$*\" in\n\
                       *hapsim-o5.png*) cp '{}' \"$last\" ;;\n\
                       *hapsim-o5.json*) cp '{}' \"$last\" ;;\n\
                       *) exit 1 ;;\n\
                     esac ;;\n\
                   *' shell '*)\n\
                     case \"$*\" in\n\
                       *'uitest dumpLayout'*hapsim-emu-ready*)\n\
                         printf '%s\\n' 'DumpLayout saved to /data/local/tmp/hapsim-emu-ready.json'\n\
                         cat '{}' ;;\n\
                       *'uitest dumpLayout'*)\n\
                         printf '%s\\n' 'DumpLayout saved to /data/local/tmp/hapsim-o5.json' ;;\n\
                       *'snapshot_display'*)\n\
                         printf '%s\\n' 'Success: snapshot display /data/local/tmp/hapsim-o5.png' ;;\n\
                       *'aa start'*) printf '%s\\n' 'start ability successfully' ;;\n\
                       *'param get'*) printf '%s\\n' 'fake-value' ;;\n\
                       *'hilog -x'*) : ;;\n\
                       *) : ;;\n\
                     esac ;;\n\
                   version*) printf '%s\\n' 'Ver: 3.2.0f' ;;\n\
                   *) exit 1 ;;\n\
                 esac\n",
                log.display(),
                png.display(),
                tree_path.display(),
                tree_path.display()
            ),
        );

        let out = root.join("out");
        let mut request = dummy_request("com.hapsim.p6components", hap);
        request.hdc = Some(hdc);
        request.out = out.clone();
        request.steps_file = Some(steps_file);
        // Bounds the launch settle and every hdc call; the fake scripts finish
        // in milliseconds, so this is headroom, not a hidden timeout.
        request.timeout_ms = Some(1_500);

        let result = record(&request);

        assert_eq!(result.exit, 1, "document: {:?}", result.document);
        assert_eq!(
            result
                .document
                .get("failureReason")
                .and_then(Json::as_str),
            Some(RECORD_EXPECT_FAILED),
            "document: {:?}",
            result.document
        );
        let detail = result
            .document
            .get("failureDetail")
            .and_then(Json::as_str)
            .unwrap_or_default();
        assert!(
            detail.contains("canonical line missing: cmp_home_open|Button|OPEN DETAIL"),
            "{detail}"
        );
        assert!(
            !out.exists(),
            "a failed record must remove its output directory"
        );

        let logged = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("-t 127.0.0.1:5555 install -r ")),
            "install must run: {logged}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains(" shell ") && line.contains("aa start")),
            "launch must run: {logged}"
        );
        assert!(
            lines.iter().any(|line| line.contains(" shell ")
                && line.contains("uitest dumpLayout -p /data/local/tmp/hapsim-o5.json")),
            "the capture dumpLayout must run before the failure: {logged}"
        );
        assert!(
            lines.iter().any(|line| line.contains(" file recv ")
                && line.contains("/data/local/tmp/hapsim-o5.json")),
            "the capture tree must be received before the failure: {logged}"
        );
        // The tracked script has a second capture after the failing
        // expectation, so a loop that kept going instead of propagating the
        // failure would take a second screenshot/receive.  Exactly one of
        // each proves the run stopped at the failed expectation.
        let snapshots = lines
            .iter()
            .filter(|line| line.contains("shell snapshot_display"))
            .count();
        assert_eq!(
            snapshots, 1,
            "the unreached second capture must not screenshot: {logged}"
        );
        let frame_recvs = lines
            .iter()
            .filter(|line| {
                line.contains(" file recv ") && line.contains("/data/local/tmp/hapsim-o5.png")
            })
            .count();
        assert_eq!(
            frame_recvs, 1,
            "the unreached second capture must not receive a screenshot: {logged}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Every post-spawn non-zero exit stops exactly once.  5/6/7 are the
    /// documented "launched, then failed" codes, but the guard must not be a
    /// code whitelist: each of these cells is its own test so dropping one
    /// code's arm reds exactly that cell.
    #[test]
    fn start_exit_7_stops_what_it_started() {
        let root = test_dir("start-exit7");
        let (start, stop, marker) =
            start_stop_pair(&root, "e7", "#!/bin/sh\nsleep 0.2 &\nexit 7\n", 0);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let err = expect_start_failure(
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &start,
                &stop,
                Duration::from_secs(5),
                Duration::from_secs(5),
                300,
            ),
        );
        assert!(err.detail.contains("rc=7"), "{}", err.detail);
        assert_eq!(stop_calls(&marker), 1, "stop.sh must run once after rc=7");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn start_exit_6_stops_what_it_started() {
        let root = test_dir("start-exit6");
        let (start, stop, marker) =
            start_stop_pair(&root, "e6", "#!/bin/sh\nsleep 0.2 &\nexit 6\n", 0);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let err = expect_start_failure(
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &start,
                &stop,
                Duration::from_secs(5),
                Duration::from_secs(5),
                300,
            ),
        );
        assert!(err.detail.contains("rc=6"), "{}", err.detail);
        assert_eq!(stop_calls(&marker), 1, "stop.sh must run once after rc=6");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn start_exit_5_stops_what_it_started() {
        let root = test_dir("start-exit5");
        let (start, stop, marker) =
            start_stop_pair(&root, "e5", "#!/bin/sh\nsleep 0.2 &\nexit 5\n", 0);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let err = expect_start_failure(
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &start,
                &stop,
                Duration::from_secs(5),
                Duration::from_secs(5),
                300,
            ),
        );
        assert!(err.detail.contains("rc=5"), "{}", err.detail);
        assert_eq!(stop_calls(&marker), 1, "stop.sh must run once after rc=5");
        let _ = fs::remove_dir_all(&root);
    }

    /// 2/3 happen before or while launching, but the criterion is "a spawned
    /// start may have left something", so they still best-effort stop (a
    /// no-op for the real stop.sh).  A failing stop only warns; it must not
    /// replace the start error, and it must not run twice.
    #[test]
    fn start_usage_failures_still_best_effort_stop() {
        for code in [2u8, 3u8] {
            let root = test_dir(&format!("start-exit{code}"));
            let (start, stop, marker) = start_stop_pair(
                &root,
                &format!("e{code}"),
                &format!("#!/bin/sh\nexit {code}\n"),
                1,
            );
            let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
            let err = expect_start_failure(
                start_emulator_retrying_text_busy(
                    &request,
                    &root.join("unused-hdc"),
                    &start,
                    &stop,
                    Duration::from_secs(5),
                    Duration::from_secs(5),
                    300,
                ),
            );
            assert!(
                err.detail.contains(&format!("rc={code}")),
                "{}",
                err.detail
            );
            assert_eq!(
                stop_calls(&marker),
                1,
                "stop.sh must run exactly once after rc={code}"
            );
            let _ = fs::remove_dir_all(&root);
        }
    }

    /// A start that outlives its deadline carries no exit code.  The emulator
    /// is the start script's grandchild, so the leaked pipe writer here also
    /// pins the D2 bound: the call must return, and the stop must run.
    #[test]
    fn start_timeout_stops_what_it_started() {
        let root = test_dir("start-timeout");
        let (start, stop, marker) =
            start_stop_pair(&root, "timeout", "#!/bin/sh\nsleep 10 &\nsleep 30\n", 0);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let began = Instant::now();
        let err = expect_start_failure(
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &start,
                &stop,
                Duration::from_secs(5),
                Duration::from_millis(200),
                300,
            ),
        );
        let elapsed = began.elapsed();
        assert_eq!(err.detail, "start.sh timed out");
        assert_eq!(stop_calls(&marker), 1, "stop.sh must run once on timeout");
        assert!(
            elapsed < Duration::from_secs(3),
            "the timeout path blocked for {elapsed:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A start killed by a signal has `code == None`; it is not a whitelist
    /// member, yet it may have left the same instance behind.
    #[test]
    fn start_signal_stops_what_it_started() {
        let root = test_dir("start-signal");
        let (start, stop, marker) =
            start_stop_pair(&root, "signal", "#!/bin/sh\nkill -TERM $$\n", 0);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let err = expect_start_failure(
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &start,
                &stop,
                Duration::from_secs(5),
                Duration::from_secs(5),
                300,
            ),
        );
        assert_eq!(err.detail, "start.sh rc=?");
        assert_eq!(stop_calls(&marker), 1, "stop.sh must run once on a signal");
        let _ = fs::remove_dir_all(&root);
    }

    /// F3: the success branch must arm *before* waiting.  A start that exits 0
    /// but never yields a target is still this run's instance, so the guard
    /// armed in that branch has to stop it on the error return.  Mutating
    /// `armed` to `disarmed` there makes this cell red.
    #[test]
    fn start_success_without_a_target_stops_what_it_started() {
        let root = test_dir("start-success-no-target");
        let (start, stop, marker) = start_stop_pair(&root, "snt", "#!/bin/sh\nexit 0\n", 0);
        let hdc = fake_executable(&root, "hdc-empty", "#!/bin/sh\nprintf '%s\\n' '[Empty]'\n");
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let err = expect_start_failure(start_emulator_retrying_text_busy(
            &request,
            &hdc,
            &start,
            &stop,
            Duration::from_secs(5),
            Duration::from_secs(5),
            300,
        ));
        assert!(
            err.detail.contains("no usable hdc target"),
            "{}",
            err.detail
        );
        assert_eq!(
            stop_calls(&marker),
            1,
            "a successful start with no target must still be stopped"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// F3: a successful start returns a *armed* guard.  Dropping it stops
    /// exactly once; deleting `Drop`'s `stop_now()` makes this cell red.
    #[test]
    fn start_success_returns_an_armed_guard() {
        let root = test_dir("start-success-armed");
        let (start, stop, marker) = start_stop_pair(&root, "sa", "#!/bin/sh\nexit 0\n", 0);
        let hdc = fake_executable(
            &root,
            "hdc-target",
            "#!/bin/sh\nprintf '%s\\n' '127.0.0.1:5555'\n",
        );
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let (device, guard) = match start_emulator_retrying_text_busy(
            &request,
            &hdc,
            &start,
            &stop,
            Duration::from_secs(5),
            Duration::from_secs(5),
            300,
        ) {
            Ok(pair) => pair,
            Err(_) => panic!("a unique target must be accepted"),
        };
        assert_eq!(device, "127.0.0.1:5555");
        assert_eq!(stop_calls(&marker), 0, "arming must not stop immediately");
        drop(guard);
        assert_eq!(
            stop_calls(&marker),
            1,
            "dropping the armed guard stops once"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// D7: `--timeout` bounds hdc calls and the target wait, never the stop
    /// chain.  A 2 s request timeout with an 8 s stop.sh must still let the
    /// stop finish (own budget: O4_STOP_TIMEOUT + 30 s margin).  Reverting
    /// `stop_budget()` to `command_timeout()` kills the script at 2 s and
    /// turns the event line into `failed state=timed-out`, so this cell reds.
    #[test]
    fn timeout_does_not_bound_the_stop_chain() {
        let root = test_dir("stop-budget");
        let start = fake_executable(&root, "budget-start.sh", "#!/bin/sh\nexit 7\n");
        let marker = root.join("stopped");
        let stop = fake_executable(
            &root,
            "budget-stop.sh",
            &format!(
                "#!/bin/sh\nprintf x >> '{}'\nsleep 8\nexit 0\n",
                marker.display()
            ),
        );
        let mut request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        request.timeout_ms = Some(2_000);
        let began = Instant::now();
        let (result, events) = capture_events(|| {
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &start,
                &stop,
                command_timeout(&request),
                Duration::from_secs(5),
                300,
            )
        });
        let elapsed = began.elapsed();
        let err = expect_start_failure(result);
        assert!(err.detail.contains("rc=7"), "{}", err.detail);
        assert_eq!(stop_calls(&marker), 1, "stop.sh must run exactly once");
        assert!(
            events.contains("HAPSIM-O5-EMULATOR-STOP ok detail=stopped"),
            "the stop did not complete under its own budget: {events}"
        );
        assert!(
            !events.contains("HAPSIM-RECORD-WARN"),
            "a completed stop must not warn: {events}"
        );
        assert!(
            elapsed < stop_budget(),
            "the stop took {elapsed:?}, past its own budget"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// D8/PM: every stop prints one STOP line, and a failure is never only a
    /// WARN.  The typed report also carries the failure subclass.
    #[test]
    fn a_failed_stop_prints_its_own_event_line_and_a_warn() {
        let root = test_dir("stop-event-failed");
        let stop = fake_executable(&root, "fail-stop.sh", "#!/bin/sh\nexit 5\n");
        let (report, events) = capture_events(|| {
            let mut guard = EmulatorGuard::armed(stop);
            guard.stop_now()
        });
        let report = report.expect("an armed guard reports its stop");
        assert!(!report.ok());
        assert_eq!(report.state, StopState::Rc);
        assert_eq!(report.rc, Some(5));
        assert!(
            events.contains("HAPSIM-O5-EMULATOR-STOP failed state=rc rc=5 detail=stop.sh_rc_5"),
            "the failed STOP line is not the documented shape: {events}"
        );
        assert!(
            events.contains("HAPSIM-RECORD-WARN reason=emulator-stop-failed detail=stop.sh_rc_5"),
            "the historical WARN was dropped: {events}"
        );
        // `detail=` must always be one token, in the event line and the WARN.
        fn one_token(line: &str) -> &str {
            let (_, detail) = line.split_once("detail=").expect("detail= present");
            assert!(!detail.is_empty(), "empty detail: {line}");
            assert!(!detail.contains(' '), "detail is not one token: {line}");
            detail
        }
        for line in events.lines() {
            if line.contains("detail=") {
                one_token(line);
            }
        }
        // A timed-out stop is its own subclass with no rc; its documented
        // detail is `timed_out` (the raw "timed out" is sanitized).
        let slow = fake_executable(&root, "slow-stop.sh", "#!/bin/sh\nsleep 5\n");
        let out = run_command(&slow, &[], Duration::from_millis(100));
        let timed_out = StopReport::from_output(&slow, &out);
        assert_eq!(timed_out.state, StopState::TimedOut);
        assert_eq!(timed_out.rc, None);
        let line = timed_out.event_line();
        assert_eq!(
            line,
            "HAPSIM-O5-EMULATOR-STOP failed state=timed-out rc=- detail=timed_out"
        );
        assert_eq!(one_token(&line), "timed_out");
        let warn = timed_out.warn_line().expect("a failure warns");
        assert_eq!(
            warn,
            "HAPSIM-RECORD-WARN reason=emulator-stop-failed detail=timed_out"
        );
        assert_eq!(one_token(&warn), "timed_out");
        assert_eq!(
            timed_out.json().get("detail").and_then(Json::as_str),
            Some("timed_out")
        );
        // A signalled stop has no exit code: the detail is the explicit
        // literal `stop.sh_signalled`, not a shape produced by sanitizing `?`.
        let terminated = fake_executable(&root, "term-stop.sh", "#!/bin/sh\nkill -TERM $$\n");
        let out = run_command(&terminated, &[], Duration::from_secs(5));
        let signalled = StopReport::from_output(&terminated, &out);
        assert_eq!(signalled.state, StopState::Signalled);
        assert_eq!(signalled.rc, None);
        let line = signalled.event_line();
        assert_eq!(
            line,
            "HAPSIM-O5-EMULATOR-STOP failed state=signalled rc=- detail=stop.sh_signalled"
        );
        assert_eq!(one_token(&line), "stop.sh_signalled");
        let warn = signalled.warn_line().expect("a failure warns");
        assert_eq!(
            warn,
            "HAPSIM-RECORD-WARN reason=emulator-stop-failed detail=stop.sh_signalled"
        );
        assert_eq!(one_token(&warn), "stop.sh_signalled");
        // A spawn failure names the execution error, not a fabricated rc.
        let missing = StopReport::from_output(
            Path::new("/no-such-dir/stop.sh"),
            &run_command(
                Path::new("/no-such-dir/stop.sh"),
                &[],
                Duration::from_millis(100),
            ),
        );
        assert_eq!(missing.state, StopState::SpawnError);
        let missing_line = missing.event_line();
        assert!(missing_line.contains("state=spawn-error rc=-"));
        let spawn_detail = one_token(&missing_line);
        assert!(spawn_detail.starts_with("cannot_execute"), "{spawn_detail}");
        let _ = fs::remove_dir_all(&root);
    }

    /// The failure path (recording already failed) keeps its own reason and
    /// exit, but the STOP failed line is still emitted: the WARN is not the
    /// only trace.
    #[test]
    fn a_failed_recording_keeps_the_failed_stop_event_and_its_own_reason() {
        let (root, request) = cleanup_request("finish-rec-failed");
        let stop = fake_executable(&root, "rec-fail-stop.sh", "#!/bin/sh\nexit 5\n");
        let (result, events) = capture_events(|| {
            let report = {
                let mut guard = EmulatorGuard::armed(stop);
                guard.stop_now()
            };
            finish_recording(
                &request,
                Err(O5Error::new(RECORD_UNSTABLE, "tree did not converge", 1)),
                Some(uninstall_doc()),
                Some("bm uninstall module 'entry' did not report success (rc=1)".to_string()),
                report,
                |_| panic!("a failed recording never reaches the second replay"),
            )
        });
        match result {
            Err(UnattendedEnd::Error(error)) => {
                assert_eq!(error.reason, RECORD_UNSTABLE);
                assert_eq!(error.exit, 1);
            }
            _ => panic!("the recording error must win"),
        }
        assert!(
            events.contains("HAPSIM-O5-EMULATOR-STOP failed state=rc rc=5"),
            "the failed stop left no STOP line: {events}"
        );
        assert!(
            events.contains("HAPSIM-RECORD-WARN reason=emulator-stop-failed"),
            "{events}"
        );
        // The output tree is gone by design in this path: no fake evidence.
        assert!(!request.out.join("emulator/uninstall.json").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// The spawn-failure boundary: nothing ran, so nothing is stopped.  This
    /// is the only post-spawn-free outcome besides a confirmed exit 4.
    #[test]
    fn start_spawn_failure_does_not_stop() {
        let root = test_dir("start-spawn");
        let (_, stop, marker) = start_stop_pair(&root, "spawn", "#!/bin/sh\nexit 0\n", 0);
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let err = expect_start_failure(
            start_emulator_retrying_text_busy(
                &request,
                &root.join("unused-hdc"),
                &root.join("no-such-start.sh"),
                &stop,
                Duration::from_secs(5),
                Duration::from_secs(5),
                300,
            ),
        );
        assert!(err.detail.contains("cannot execute"), "{}", err.detail);
        assert_eq!(stop_calls(&marker), 0, "nothing was spawned, nothing to stop");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_checkout_root_maps_to_the_missing_emulator_skip() {
        // The helper's `None` is not the product branch: `emulator_scripts_end`
        // is what `unattended_inner` calls, and it must yield the `Skipped`
        // value (stop derives from start, so there is no second exit).
        match emulator_scripts_end(None, None) {
            Err(UnattendedEnd::Skipped(reason)) => {
                assert_eq!(reason, O5_SKIP_MISSING_EMULATOR)
            }
            Err(UnattendedEnd::Error(_)) => panic!("a missing start is a skip, not an error"),
            Ok(_) => panic!("no checkout root must not resolve a start script"),
        }
        // An explicit --emulator-start always resolves (its existence is the
        // probe's job).
        let explicit = Path::new("/tmp/no-such-dir/start.sh");
        let (start, stop) = emulator_scripts_end(Some(explicit), None).ok().unwrap();
        assert_eq!(start, explicit);
        assert_eq!(stop, PathBuf::from("/tmp/no-such-dir/stop.sh"));
        let root = Path::new("/repo");
        let (start, stop) = emulator_scripts_end(None, Some(root)).ok().unwrap();
        assert_eq!(start, PathBuf::from("/repo/tools/emulator/start.sh"));
        assert_eq!(stop, PathBuf::from("/repo/tools/emulator/stop.sh"));
    }

    /// `missing-tools` at the mapping layer for the non-probe producer: no
    /// `--hdc` and every source unavailable is the skip `unattended_inner`
    /// returns, not a config error.
    #[test]
    fn unattended_hdc_missing_maps_to_the_missing_tools_skip() {
        let root = test_dir("hdc-choice-missing");
        let choice = choose_unattended_hdc(
            None,
            None,
            None,
            &root.join("clt-hdc"),
            &root.join("derived-hdc"),
            None,
        );
        match unattended_hdc_end(choice) {
            Err(UnattendedEnd::Skipped(reason)) => assert_eq!(reason, O5_SKIP_MISSING_TOOLS),
            Err(UnattendedEnd::Error(_)) => panic!("nothing configured is a skip"),
            Ok(_) => panic!("no source must not resolve"),
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn explicit_hdc_missing_is_a_config_error() {
        let root = test_dir("hdc-choice-explicit");
        let choice = choose_unattended_hdc(
            Some(&root.join("no-such-hdc")),
            None,
            None,
            &root.join("clt-hdc"),
            &root.join("derived-hdc"),
            None,
        );
        match unattended_hdc_end(choice) {
            Err(UnattendedEnd::Error(err)) => {
                assert_eq!(err.reason, HDC_MISSING);
                assert_eq!(err.exit, 2);
                assert!(err.detail.contains("--hdc"), "{}", err.detail);
            }
            Err(UnattendedEnd::Skipped(_)) => panic!("--hdc is a config error, not a skip"),
            Ok(_) => panic!("an unusable --hdc must not resolve"),
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unusable_hapsim_hdc_is_a_config_error_not_a_skip() {
        let root = test_dir("hdc-choice-hapsim");
        // An executable O4 fallback must not rescue a broken HAPSIM_HDC.
        let o4 = fake_executable(&root, "o4-hdc", "#!/bin/sh\nexit 0\n");
        let choice = choose_unattended_hdc(
            None,
            Some(OsStr::new("/nonexistent/hdc")),
            Some(o4.as_os_str()),
            &root.join("clt-hdc"),
            &root.join("derived-hdc"),
            None,
        );
        match unattended_hdc_end(choice) {
            Err(UnattendedEnd::Error(err)) => {
                assert_eq!(err.reason, HDC_MISSING);
                assert_eq!(err.exit, 2);
                assert!(err.detail.contains("HAPSIM_HDC"), "{}", err.detail);
            }
            Err(UnattendedEnd::Skipped(_)) => panic!("must not degrade to a skip"),
            Ok(_) => panic!("an unusable HAPSIM_HDC must not resolve"),
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// The `2,0` opt-in only ever applies to a skip.  A config error keeps
    /// exit 2 even with the soft-gate switch on.
    #[test]
    fn allow_skip_never_turns_a_config_error_into_exit_zero() {
        let root = test_dir("allow-config");
        let mut request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        request.out = root.join("out");
        let config = unattended_end(
            &request,
            Err(UnattendedEnd::Error(O5Error::new(
                HDC_MISSING,
                "HAPSIM_HDC /nonexistent/hdc is not an executable regular file",
                2,
            ))),
            true,
        );
        assert_eq!(config.exit, 2);
        assert!(config.document.get("skipped").is_none());
        // Control: the same switch on a genuine skip still exits 0.
        let skipped = unattended_end(
            &request,
            Err(UnattendedEnd::Skipped(O5_SKIP_MISSING_TOOLS)),
            true,
        );
        assert_eq!(skipped.exit, 0);
        assert_eq!(
            skipped.document.get("skipped").and_then(Json::as_bool),
            Some(true)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_environment_reports_each_reason_in_the_documented_order() {
        let root = test_dir("probe-env");
        let start = fake_executable(&root, "start.sh", "#!/bin/sh\nexit 0\n");
        let stop = fake_executable(&root, "stop.sh", "#!/bin/sh\nexit 0\n");
        let emulator = fake_executable(&root, "Emulator", "#!/bin/sh\nexit 0\n");
        let hdc = fake_executable(&root, "hdc", "#!/bin/sh\nexit 0\n");
        let noexec = root.join("noexec");
        fs::write(&noexec, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&noexec, fs::Permissions::from_mode(0o644)).unwrap();
        let instance = root.join("instance");
        fs::create_dir_all(&instance).unwrap();
        let missing = root.join("missing-kvm");
        // An existing readable file stands in for a usable /dev/kvm.
        let kvm_ok = &start;

        let probe = |display: bool,
                     kvm: &Path,
                     start: &Path,
                     stop: &Path,
                     emulator: &Path,
                     hdc: &Path,
                     instance: &Path| {
            probe_environment(&ProbeInputs {
                display,
                kvm,
                start,
                stop,
                emulator,
                hdc,
                instance,
            })
        };

        // Fixed order: display before kvm, kvm before tools, tools before
        // instance.
        assert_eq!(
            probe(false, &missing, &start, &stop, &emulator, &hdc, &instance),
            Some(O5_SKIP_MISSING_DISPLAY)
        );
        assert_eq!(
            probe(true, &missing, &start, &stop, &emulator, &hdc, &instance),
            Some(O5_SKIP_MISSING_KVM)
        );
        assert_eq!(
            probe(true, kvm_ok, &noexec, &stop, &emulator, &hdc, &instance),
            Some(O5_SKIP_MISSING_EMULATOR)
        );
        assert_eq!(
            probe(true, kvm_ok, &start, &stop, &noexec, &hdc, &instance),
            Some(O5_SKIP_MISSING_TOOLS)
        );
        assert_eq!(
            probe(true, kvm_ok, &start, &stop, &emulator, &hdc, &missing),
            Some(O5_SKIP_MISSING_INSTANCE)
        );
        // Every prerequisite present: nothing to skip.
        assert_eq!(
            probe(true, kvm_ok, &start, &stop, &emulator, &hdc, &instance),
            None
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stop_event_distinguishes_stopped_from_not_running() {
        // The real stop.sh already-gone branch.
        assert_eq!(
            stop_detail("instance phone7 is not running\n"),
            "not-running"
        );
        // The real stop.sh stop branch, and any custom stop script.
        let stopped = "stopping instance phone7 (pid 42)\nEmulator -stop rc=0\nstopped after 3s\n";
        assert_eq!(stop_detail(stopped), "stopped");
        assert_eq!(stop_detail(""), "stopped");
    }

    #[test]
    fn already_running_is_accepted_without_taking_over_the_stop() {
        let root = test_dir("start-exit4");
        let marker = root.join("stopped");
        let start = fake_executable(&root, "start.sh", "#!/bin/sh\nexit 4\n");
        let stop = fake_executable(
            &root,
            "stop.sh",
            &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
        );
        let hdc = fake_executable(&root, "hdc", "#!/bin/sh\nprintf '%s\\n' '127.0.0.1:5555'\n");
        let request = dummy_request("com.hapsim.p6complex", root.join("entry.hap"));
        let (device, guard) = match start_emulator_retrying_text_busy(
            &request,
            &hdc,
            &start,
            &stop,
            Duration::from_secs(5),
            Duration::from_secs(5),
            300,
        ) {
            Ok(pair) => pair,
            Err(_) => panic!("exit 4 must be accepted as already running"),
        };
        assert_eq!(device, "127.0.0.1:5555");
        drop(guard);
        assert!(!marker.exists(), "exit 4 must never take over the stop");
        let _ = fs::remove_dir_all(&root);
    }
}
