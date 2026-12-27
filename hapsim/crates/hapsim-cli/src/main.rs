//! hapsim CLI.  P1-P3 surface: `run` (config-only, dry-run, exec with ArkVM
//! bootstrap),
//! `profiles`, `instances`, `path`, `completion`, `version`, `help`
//! (DESIGN §8).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hapsim_dscore::{reason, Error, Result};
use hapsim_hap::HapPreflight;
use hapsim_launch::LaunchPaths;
use hapsim_plan::{hap_meta, AudioBackend, FrameFormat, InstallRequest, Options, Plan, Renderer};
use hapsim_profile::json::{self, Json};
use hapsim_profile::{Profile, ProfileWarning, StickySource};

const NOTE: &str =
    "Implemented: plan + launcher.conf + engine exec + ArkVM bootstrap (53 fake SAs), \
     HAP preflight, atomic bundle install, native samgr/ipc shims, software frame sink \
     and local window facade, and the --via-emulator path.  appStarted stays false \
     until an AppRunner exists.";

fn main() -> ExitCode {
    // `std::env::args()` panics on a non-UTF-8 argument (e.g. a bundle name
    // with a raw 0xFF byte).  Arguments are parsed as text, so reject such an
    // argv as a typed usage error (exit 2) instead of aborting with a Rust
    // panic.  `args_os` preserves the bytes; `--json` is still recognised so
    // the failure keeps the one-document contract.
    let raw: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let wants_json = json_requested_os(&raw);
    let result = collect_utf8_args(&raw).and_then(|args| dispatch(&args));
    match result {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("hapsim: {err}");
            if matches!(err, Error::Usage(_)) {
                eprintln!("try 'hapsim --help'");
            }
            // Keep stdout parseable for agents: when --json was requested,
            // failures use the same one-document contract as success.
            if wants_json {
                println!("{}", json::to_string(&error_json(&err)));
            }
            ExitCode::from(err.exit_code() as u8)
        }
    }
}

/// Largest accepted single argv element, in bytes (P6-F).  This bounds every
/// `--flag value` and `--flag=value` token as a whole: argv is user input and
/// a multi-megabyte argument has no legitimate use here.  Checked before
/// dispatch, so no profile/HAP/data-root/hdc work starts for an oversized
/// command line.  Exactly the limit is accepted; one more byte is a usage
/// error (exit 2), with the usual one-document `--json` error when requested.
const MAX_ARG_BYTES: usize = 64 * 1024;

/// Convert the raw argv to UTF-8 strings, or reject it as a usage error.  A
/// non-UTF-8 argument cannot be a flag, bundle or path this CLI understands,
/// so failing closed is the only deterministic answer.  Every subcommand
/// receives its arguments from this one function, so the length cap here also
/// covers `parse_run`, `validate_emulator_flags`, `parse_want` and
/// `json_requested_os` without a second check.
fn collect_utf8_args(raw: &[std::ffi::OsString]) -> Result<Vec<String>> {
    let mut args = Vec::with_capacity(raw.len());
    for arg in raw {
        match arg.clone().into_string() {
            Ok(value) => {
                if value.len() > MAX_ARG_BYTES {
                    return Err(Error::usage(format!(
                        "argument is too long ({} bytes; limit {} bytes)",
                        value.len(),
                        MAX_ARG_BYTES
                    )));
                }
                args.push(value);
            }
            Err(_) => {
                return Err(Error::usage(
                    "argument is not valid UTF-8 (hapsim only accepts UTF-8 argv)",
                ))
            }
        }
    }
    Ok(args)
}

/// True when `--json` appears before the `--` want-parameter separator.
fn json_requested_os(args: &[std::ffi::OsString]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_os_str() != "--")
        .any(|arg| arg.as_os_str() == "--json")
}

fn error_json(err: &Error) -> Json {
    let mut error = std::collections::BTreeMap::new();
    error.insert("code".to_string(), Json::Str(err.code().to_string()));
    error.insert("message".to_string(), Json::Str(err.to_string()));
    // The data root rejection is a documented reason with the offending path,
    // so an agent can fix the invocation without parsing the message.
    if let Error::DataRootNotDedicated { path, .. } = err {
        error.insert(
            "reason".to_string(),
            Json::Str("data-root-not-dedicated".to_string()),
        );
        error.insert(
            "path".to_string(),
            Json::Str(path.display().to_string()),
        );
    }
    // An unsafe fallback-derived engine target is rejected before exec, with
    // its reason token and the offending path (DESIGN §7.13).
    if let Error::EngineTargetRefused { path, reason, .. } = err {
        error.insert("reason".to_string(), Json::Str((*reason).to_string()));
        error.insert("path".to_string(), Json::Str(path.display().to_string()));
    }
    // A HAP refusal carries the same shape: code == reason, message, path.
    if let Error::Hap { path, reason, .. } = err {
        error.insert("reason".to_string(), Json::Str((*reason).to_string()));
        error.insert("path".to_string(), Json::Str(path.display().to_string()));
    }
    // An install refusal uses the same shape with an `install-*` reason.
    if let Error::Install { path, reason, .. } = err {
        error.insert("reason".to_string(), Json::Str((*reason).to_string()));
        error.insert("path".to_string(), Json::Str(path.display().to_string()));
    }
    // A --fresh reset that could not finish is not atomic: the document names
    // exactly which subtrees are gone and which remain (DESIGN §7.13).
    if let Error::FreshPartial {
        message,
        deleted,
        remaining,
        ..
    } = err
    {
        error.insert(
            "reason".to_string(),
            Json::Str("fresh-partial".to_string()),
        );
        error.insert("message".to_string(), Json::Str(message.clone()));
        error.insert(
            "deleted".to_string(),
            Json::Arr(deleted.iter().map(|name| Json::Str(name.clone())).collect()),
        );
        error.insert(
            "remaining".to_string(),
            Json::Arr(
                remaining
                    .iter()
                    .map(|name| Json::Str(name.clone()))
                    .collect(),
            ),
        );
    }
    let mut root = std::collections::BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert("error".to_string(), Json::Obj(error));
    Json::Obj(root)
}

fn dispatch(args: &[String]) -> Result<u8> {
    match args.first().map(String::as_str) {
        None => Err(Error::usage(
            "missing command (expected 'hapsim <hap>' or 'hapsim run <bundleName>')",
        )),
        Some("help" | "--help" | "-h") => {
            print_help();
            Ok(0)
        }
        Some("version" | "--version" | "-V") => {
            println!("hapsim {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Some("run") => run_cmd(&args[1..]),
        Some("record") => record_cmd(&args[1..]),
        Some("replay") => replay_cmd(&args[1..]),
        Some("profiles") => profiles_cmd(&args[1..]),
        Some("instances") => instances_cmd(&args[1..]),
        Some("path") => path_cmd(&args[1..]),
        Some("completion") => completion_cmd(&args[1..]),
        Some(other) if other.starts_with('-') => {
            // `--hap` is only valid after `run`; the top-level form is a
            // common mistake, so point at the positional form.  Text only:
            // the error kind and exit code are unchanged.
            let hint = if other == "--hap" {
                " (did you mean 'hapsim <hap>'? '--hap' is only valid after 'run')"
            } else {
                ""
            };
            Err(Error::usage(format!("unknown option '{other}'{hint}")))
        }
        Some(other) if other.ends_with(".hap") || Path::new(other).is_file() => hap_cmd(&args),
        Some(other) => Err(Error::usage(format!(
            "unknown command '{other}' (supported: run, record, replay, profiles, instances, path, completion, version, help)"
        ))),
    }
}

fn print_help() {
    println!(
        "\
hapsim {} — run one HarmonyOS HAP on the host

USAGE
  hapsim <hap> [--json]             preflight metadata; never installs/runs
  hapsim run <bundleName> [options] [-- want-params]
  hapsim record --via-emulator --out DIR [options]
  hapsim replay --bundle NAME --manifest FILE [--out DIR] [options]
  hapsim profiles [--names|NAME] [--json]
  hapsim instances [--json]
  hapsim path [--instance NAME] [--data-root DIR]
  hapsim completion bash|zsh
  hapsim version

RUN OPTIONS
  --profile NAME|FILE   device profile (default phone; see `hapsim profiles --names`)
  --module NAME         entry module name (default entry)
  --ability NAME        entry UIAbility (default module mainElement)
  --hap FILE            preflight FILE; the positional bundleName must match
                        the HAP.  A real run installs it atomically under
                        <data-root>/data/bundles/<bundle>/<versionName> and
                        then launches.  With --dry-run/--config-only it only
                        preflights: no install, no data root, no writes.
                        Repeatable only with --via-emulator: the list is the
                        install order (shared HSP packages first, the one
                        non-shared entry last on a working device); hapsim
                        does not resolve dependencies or reorder.
  --instance NAME       data sandbox ~/.hapsim/run/NAME
  --fresh               clear app data (data/app, data/storage, cache); a
                        failure lists deleted/remaining subtrees and exits
                        non-zero
  --data-root DIR       override ~/.hapsim (must be a dedicated directory)
  --host DIR            host pack root (var.H); default $HAPSIM_HOST or ./host
  --sysroot DIR         image root (var.SYSROOT); default $HAPSIM_SYSROOT or ./sysroot
  --engine FILE         engine binary; default $HAPSIM_ENGINE or <host>/bin/hapsim_engine
  --config-only         write launcher.conf, print it, and stop (print-only
                        when the instance is running)
  --dry-run             resolve everything, write launcher.conf, print the plan
  --json                machine-readable output
  --headless/--window   sets const.hapsim.headless (no presenter yet: inert)
  --system-bars         fake status/navigation bars
  --timeout SEC         overall timeout (engine is killed, exit 124)
  --trace-sa[=SPEC]     record SA requests that reach shim dispatch.  SPEC is
                        off (default), all, saId=N, or a TSV file path; today
                        only the shim layer is observable (no samgr wire)
  --with-etsstdlib      experimental P5-D spike: hand the image etsstdlib.abc
                        to JSNApi before bootstrap.  Default off; the image
                        file is ArkTS static 1.2 and the 1.1 runtime rejects it
  --with-arkui          experimental P5-D0 switch: after the bootstrap, run the
                        minimal hello page abc on the same 1.1 ArkTS runtime
                        (arkts/page/build.sh).  Default off; appStarted stays
                        false and the page is a simulated facade, not ArkUI
  --frame-out FILE      P5-D1 software frame sink: rasterize the page draw list
                        and write it to FILE (requires --with-arkui).  FILE is
                        relative to the instance dir unless absolute and must
                        resolve inside it.  Default off
  --frame-size WxH      frame size for --frame-out (default 320x240; each side
                        <=4096 and W*H <=2097152).  Requires --frame-out
  --frame-format FMT    rgba (default, RGBA8 + text header), pam, or png.
                        Requires --frame-out
  --frame-force         overwrite an existing frame file (default: refuse).
                        Requires --frame-out
  --with-wm             P5-D2 window facade: create a local OHOS Window through
                        the same-SONAME libwm.z.so shim and let Window::Show
                        drive the frame sink (requires --frame-out).  The
                        shim's Window ABI is self-consistent with our own
                        caller only; it is not the image libwm and carries no
                        ACE/AbilityRuntime compatibility promise
  --entry-ohm OHM       P8-C entry productization: execute the HAP's own
                        ets/modules.abc record named by OHM (an exact @bundle:
                        ohm URL such as @bundle:&entry/src/main/ets/pages/Index&)
                        instead of bootstrap.js.  Requires --hap (the abc is
                        extracted under the instance) and --entry-preload-abc.
                        Default off; the default conf gains no key
  --entry-preload-abc F  facade script abc executed with JSNApi::Execute on the
                        same VM before the entry record (requires --entry-ohm;
                        build it with arkts/p8/build.sh).  A missing/invalid or
                        throwing preload fails the run, never continues
  --entry-mocks-abc F   P8-E kit mocks: abc with the @ohos:hilog/@ohos:router
                        mock records (build it with arkts/mocks/build.sh).
                        The engine registers SetBundleName + SetMockModuleList
                        for the bundle/module and pre-executes the records on
                        the same VM.  Requires --entry-ohm; no HAP change
  --entry-chain         P8-E interaction chain: after the entry record call
                        the preload's globalThis.__hapsimP8Step until done and
                        execute sibling records for nav:push replies on the
                        same VM.  Requires --entry-mocks-abc
  --via-emulator        install/launch the HAP on a running HarmonyOS
                        emulator over hdc and collect screenshot, UITree and
                        hilog.  Default off; no engine is launched.  Cannot be
                        combined with --with-arkui, --with-wm, --with-etsstdlib,
                        --frame-out/--frame-size/--frame-format/--frame-force,
                        --trace-sa, --config-only or --dry-run; at least one
                        --hap is required, and --hap may repeat (install
                        order; exactly one non-shared entry, every other
                        package shared).  stdout is one JSON document (also
                        without --json); HAPSIM-EMU-* events go to stderr
  --emulator-dir DIR    emulator install root for hdc discovery (default
                        $HOME/Huawei/Emulator; requires --via-emulator)
  --device-id ID        exact hdc target to use; without it exactly one
                        target is required (requires --via-emulator)
  --hilog-tag TAG       hilog tag collected by the emulator path (default
                        HAPSIM_O4).  TAG must match [A-Za-z0-9_.-]+ and must
                        not start with '-' (guest hilog reads -r/-x/--help as
                        its own options).  It travels inside hdc's single
                        remote-shell argument (requires --via-emulator)
  --evidence-dir DIR    evidence output; default <instance>/evidence.  A
                        relative DIR is under the instance dir and must stay
                        inside it (requires --via-emulator)
  --hdc PATH            hdc binary; default $HAPSIM_HDC, then
                        <emulator-dir>/../command-line-tools/sdk/default/
                        openharmony/toolchains/hdc, then hdc on PATH
                        (requires --via-emulator)
  --renderer auto|software   (gpu rejected: exit 2; auto resolves to software)
  --audio auto|null          (host rejected: exit 2)
  --verify-signature         rejected (exit 2): HAP signatures are never verified

RECORD OPTIONS (real emulator; O5)
  --via-emulator        required: recording needs a real device
  --out DIR             required: a NEW evidence directory (refused if it exists)
  --bundle NAME         entry bundle; defaults to the entry HAP's app.bundleName
  --hap FILE            repeatable, install order (same rules as run --via-emulator)
  --hdc PATH            hdc binary (same resolution as run --via-emulator)
  --device-id ID        exact hdc target
  --emulator-dir DIR    emulator install root for hdc discovery
  --hilog-tag TAG       hilog tag collected per step (default HAPSIM_O4)
  --profile NAME|FILE   recorded profile identity (default phone)
  --steps default|short|none
                        fixed built-in step script for com.hapsim.p6complex.
                        default is the P7-B chain
                        (home/detail/back/settings/toggle/scroll); short is the
                        P7-A two-frame script; none captures one frame
  --steps-file FILE     user step script (UTF-8, <=1 MiB/<=4096 lines/<=64
                        steps; actions capture|click|key|swipe plus optional
                        expect|page).  FILE's realpath must stay under
                        tools/apps/.  Without it, a non-complex app uses the
                        o5-steps.txt next to its entry HAP
  --unattended          one command: start the emulator if no hdc target,
                        record, uninstall this run's packages, prove them
                        absent in emulator/uninstall.json, then stop an
                        emulator this run started.  Missing display/KVM/
                        tools/instance/start.sh prints one HAPSIM-O5-SKIPPED
                        line and exits 2 (0 only with HAPSIM_ALLOW_EMU_SKIP=1)
  --emulator-start FILE override tools/emulator/start.sh (requires --unattended)
  --max-runtime SEC     whole-run cap for --unattended (default 900; per
                        device command stays --timeout)
  --ability NAME        override the HAP's entry ability used for the launch
                        (default: the HAP's mainElement ability)
  --timeout SEC         per device-command timeout (a timeout is classified as
                        exit 1 or 2; record/replay never use 124 or exit 3)

REPLAY OPTIONS (host only; no emulator/hdc/uitest/engine/sysroot)
  --bundle NAME         must equal manifest.bundle
  --manifest FILE       recording manifest.json (the only input)
  --out DIR             output directory (default <manifest dir>/replay)
  --frame-format FMT    png (default), rgba or pam; png is byte-identical to
                        the recording frames and matches the D1 sink profile
  --force               replace an existing empty/replay output directory
  --json                accepted (replay always prints one JSON document)

WANT PARAMETERS (after --)
  --ps KEY VALUE     string        --pi KEY N        int
  --pb KEY true|false              --psn KEY V1,V2   string array
  --pp KEY JSON      parcelable

{NOTE}
",
        env!("CARGO_PKG_VERSION")
    );
}

// ---------------------------------------------------------------------------
// JSON helpers

/// DESIGN §9.4: every JSON document carries `schemaVersion`.
fn with_schema_version(value: Json) -> Json {
    let mut root = match value {
        Json::Obj(map) => map,
        other => {
            let mut map = std::collections::BTreeMap::new();
            map.insert("value".to_string(), other);
            map
        }
    };
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    Json::Obj(root)
}

fn schema_collection(field: &str, items: Vec<Json>) -> Json {
    let mut root = std::collections::BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert(field.to_string(), Json::Arr(items));
    Json::Obj(root)
}

/// DESIGN §9.1: listing documents always carry `warnings` (an array, possibly
/// empty) so a degraded source is visible without changing `schemaVersion`.
fn with_warnings(document: Json, warnings: &[ProfileWarning], sticky: &[StickySource]) -> Json {
    let mut root = match document {
        Json::Obj(map) => map,
        other => {
            let mut map = std::collections::BTreeMap::new();
            map.insert("value".to_string(), other);
            map
        }
    };
    let mut items: Vec<Json> = warnings
        .iter()
        .map(|warning| {
            let mut obj = std::collections::BTreeMap::new();
            obj.insert("dir".to_string(), Json::Str(warning.dir.clone()));
            obj.insert(
                "file".to_string(),
                match &warning.file {
                    Some(file) => Json::Str(file.clone()),
                    None => Json::Null,
                },
            );
            obj.insert("reason".to_string(), Json::Str(warning.reason.clone()));
            Json::Obj(obj)
        })
        .collect();
    // Sticky listing is observational: the source is still used, so it sits
    // in `warnings` next to unreadable sources instead of `skipped`.  `file`
    // stays null and `parent` names the 1777 container that was listed.
    for source in sticky {
        let mut obj = std::collections::BTreeMap::new();
        obj.insert(
            "dir".to_string(),
            Json::Str(source.dir.display().to_string()),
        );
        obj.insert("file".to_string(), Json::Null);
        obj.insert(
            "parent".to_string(),
            Json::Str(source.parent.display().to_string()),
        );
        obj.insert(
            "reason".to_string(),
            Json::Str("sticky-listing-source".to_string()),
        );
        items.push(Json::Obj(obj));
    }
    root.insert("warnings".to_string(), Json::Arr(items));
    Json::Obj(root)
}

/// `HAPSIM-WARN profile-source-skipped` for every existing ancestor profile
/// directory that was refused (unmarked, world-writable, or an unknown euid).
/// Values are double-quoted and escaped so a path with spaces cannot split
/// the line into extra tokens (S5); `--json` carries the same data unquoted.
fn warn_skipped_profile_sources() {
    for source in hapsim_profile::skipped_sources() {
        eprintln!(
            "HAPSIM-WARN profile-source-skipped dir={} reason={}",
            hapsim_dscore::json_string(&source.dir.display().to_string()),
            hapsim_dscore::json_string(source.reason)
        );
    }
}

/// `HAPSIM-WARN sticky-listing-source` for every adopted source that was
/// found by listing a sticky world-writable (1777) `<home>` or
/// `<home>/packs`.  Sticky prevents replacing entries, not adding them; the
/// source stays adopted and the exit code is unchanged.
fn warn_sticky_listing_sources(sources: &[StickySource]) {
    for source in sources {
        eprintln!(
            "HAPSIM-WARN sticky-listing-source dir={} parent={}",
            hapsim_dscore::json_string(&source.dir.display().to_string()),
            hapsim_dscore::json_string(&source.parent.display().to_string())
        );
    }
}

/// A source whose files could not be read degrades to a warning; the healthy
/// sources still list.  No WARN on stdout, so the `HAPSIM-*` contract lines
/// stay clean.  Directory-level problems carry `file="-"`.
fn warn_unreadable_profile_sources(warnings: &[ProfileWarning]) {
    for warning in warnings {
        eprintln!(
            "HAPSIM-WARN profile-source-unreadable dir={} file={} reason={}",
            hapsim_dscore::json_string(&warning.dir),
            hapsim_dscore::json_string(warning.file.as_deref().unwrap_or("-")),
            hapsim_dscore::json_string(&warning.reason)
        );
    }
}

// ---------------------------------------------------------------------------
// profiles

fn profiles_cmd(args: &[String]) -> Result<u8> {
    let mut names_only = false;
    let mut as_json = false;
    let mut wanted: Option<String> = None;
    for arg in args {
        match arg.as_str() {
            "--names" => names_only = true,
            "--json" => as_json = true,
            other if other.starts_with('-') => {
                return Err(Error::usage(format!("profiles: unknown option '{other}'")))
            }
            other if wanted.is_none() => wanted = Some(other.to_string()),
            other => {
                return Err(Error::usage(format!(
                    "profiles: unexpected argument '{other}'"
                )))
            }
        }
    }

    if let Some(name) = wanted {
        if !hapsim_profile::spec_is_path(&name) {
            warn_skipped_profile_sources();
            warn_sticky_listing_sources(&hapsim_profile::sticky_listing_sources());
        }
        let profile = Profile::load(&name)?;
        println!(
            "{}",
            json::to_string(&with_schema_version(profile.to_json()))
        );
        return Ok(0);
    }

    warn_skipped_profile_sources();
    let sticky = hapsim_profile::sticky_listing_sources();
    warn_sticky_listing_sources(&sticky);
    let listing = hapsim_profile::list_names_report()?;
    warn_unreadable_profile_sources(&listing.warnings);
    if names_only {
        if as_json {
            let items = listing.names.into_iter().map(Json::Str).collect();
            let document =
                with_warnings(schema_collection("names", items), &listing.warnings, &sticky);
            println!("{}", json::to_string(&document));
        } else {
            for name in listing.names {
                println!("{name}");
            }
        }
        return Ok(0);
    }

    // Load the exact files listing validated: re-resolving each name could
    // pick a higher-priority file that listing just reported unreadable.
    let profiles: Vec<Profile> = listing
        .profiles
        .iter()
        .map(|listed| hapsim_profile::load_path(&listed.path))
        .collect::<Result<_>>()?;
    if as_json {
        let items = profiles
            .iter()
            .map(|p| {
                let mut obj = std::collections::BTreeMap::new();
                obj.insert("name".to_string(), Json::Str(p.name.clone()));
                obj.insert("deviceType".to_string(), Json::Str(p.device_type.clone()));
                obj.insert("width".to_string(), Json::Num(p.width as f64));
                obj.insert("height".to_string(), Json::Num(p.height as f64));
                obj.insert("densityDpi".to_string(), Json::Num(p.density_dpi as f64));
                obj.insert("description".to_string(), Json::Str(p.description.clone()));
                Json::Obj(obj)
            })
            .collect();
        let document =
            with_warnings(schema_collection("profiles", items), &listing.warnings, &sticky);
        println!("{}", json::to_string(&document));
        return Ok(0);
    }

    for p in profiles {
        println!(
            "{:<12} {:<6} {:>5}x{:<5} {:>3} dpi  {}",
            p.name, p.device_type, p.width, p.height, p.density_dpi, p.description
        );
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// instances / path / completion

fn instances_cmd(args: &[String]) -> Result<u8> {
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            other => return Err(Error::usage(format!("instances: unknown option '{other}'"))),
        }
    }
    let root = hapsim_dscore::data_root()?.join("run");
    let mut rows: Vec<(String, bool, Option<i64>, u64)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = match path.file_name().and_then(|n| n.to_str()) {
                Some(name) => name.to_string(),
                None => continue,
            };
            let pid = std::fs::read_to_string(path.join(".lock"))
                .ok()
                .and_then(|text| text.trim().parse::<i64>().ok());
            let running = hapsim_plan::instance_alive(&path)?;
            rows.push((name, running, pid, dir_size(&path)));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));

    if as_json {
        let items = rows
            .iter()
            .map(|(name, running, pid, size)| {
                let mut obj = std::collections::BTreeMap::new();
                obj.insert("name".to_string(), Json::Str(name.clone()));
                obj.insert("running".to_string(), Json::Bool(*running));
                obj.insert(
                    "pid".to_string(),
                    pid.map(|p| Json::Num(p as f64)).unwrap_or(Json::Null),
                );
                obj.insert("sizeBytes".to_string(), Json::Num(*size as f64));
                obj.insert(
                    "dir".to_string(),
                    Json::Str(root.join(name).display().to_string()),
                );
                Json::Obj(obj)
            })
            .collect();
        println!(
            "{}",
            json::to_string(&schema_collection("instances", items))
        );
        return Ok(0);
    }
    if rows.is_empty() {
        println!("no instances under {}", root.display());
        return Ok(0);
    }
    println!(
        "{:<24} {:>8} {:>8} {:>10}",
        "NAME", "RUNNING", "PID", "SIZE"
    );
    for (name, running, pid, size) in rows {
        let pid = pid.map(|p| p.to_string()).unwrap_or_else(|| "-".into());
        println!(
            "{:<24} {:>8} {:>8} {:>9}K",
            name,
            if running { "yes" } else { "no" },
            pid,
            size / 1024
        );
    }
    Ok(0)
}

fn dir_size(path: &Path) -> u64 {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return 0,
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_dir() {
        let mut total = 0;
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                total += dir_size(&entry.path());
            }
        }
        total
    } else {
        meta.len()
    }
}

fn path_cmd(args: &[String]) -> Result<u8> {
    let mut instance: Option<String> = None;
    let mut data_root: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--instance" if i + 1 < args.len() => {
                instance = Some(args[i + 1].clone());
                i += 2;
            }
            "--data-root" if i + 1 < args.len() => {
                data_root = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return Err(Error::usage(format!("path: unknown argument '{other}'"))),
        }
    }
    let root = match data_root {
        Some(root) => root,
        None => hapsim_dscore::data_root()?,
    };
    match instance {
        Some(name) => {
            hapsim_plan::validate_instance_name(&name)?;
            println!("{}", root.join("run").join(name).display());
        }
        None => println!("{}", root.display()),
    }
    Ok(0)
}

fn completion_cmd(args: &[String]) -> Result<u8> {
    match args.first().map(String::as_str) {
        Some("bash") => {
            println!(
                r#"_hapsim() {{
  local cur="${{COMP_WORDS[COMP_CWORD]}}"
  local commands="run profiles instances path completion version help"
  if [ "$COMP_CWORD" -eq 1 ]; then
    COMPREPLY=($(compgen -W "$commands" -- "$cur"))
  elif [ "${{COMP_WORDS[1]}}" = profiles ]; then
    COMPREPLY=($(compgen -W "$(hapsim profiles --names 2>/dev/null) --names --json" -- "$cur"))
  fi
}}
complete -F _hapsim hapsim"#
            );
            Ok(0)
        }
        Some("zsh") => {
            println!(
                r#"#compdef hapsim
_hapsim() {{
  local -a commands
  commands=(
    'run:run a bundle'
    'profiles:list device profiles'
    'instances:list data sandboxes'
    'path:print a sandbox path'
    'completion:emit shell completion'
    'version:print version'
    'help:print help'
  )
  _describe 'command' commands
}}
_hapsim "$@""#
            );
            Ok(0)
        }
        Some(other) => Err(Error::usage(format!(
            "completion: expected bash or zsh, got '{other}'"
        ))),
        None => Err(Error::usage("completion: expected bash or zsh")),
    }
}

// ---------------------------------------------------------------------------
// HAP preflight (P4-A)

fn signature_unimplemented() -> Error {
    Error::unsupported(
        "HAPSIM-UNIMPL hap-signature (--verify-signature is not implemented; \
         hapsim performs no HAP signature verification, so the flag is rejected)",
    )
}

/// `hapsim <hap> [--json]` / `hapsim <hap> --verify-signature`.
fn hap_cmd(args: &[String]) -> Result<u8> {
    let mut hap: Option<PathBuf> = None;
    let mut as_json = false;
    let mut verify_signature = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            "--verify-signature" => verify_signature = true,
            other if other.starts_with('-') => {
                return Err(Error::usage(format!("hap: unknown option '{other}'")))
            }
            other if hap.is_none() => hap = Some(PathBuf::from(other)),
            other => {
                return Err(Error::usage(format!(
                    "hap: unexpected argument '{other}' (file already set to '{}')",
                    hap.as_ref().unwrap().display()
                )))
            }
        }
    }
    // Signature verification stays rejected before any archive is read, in
    // both invocation forms (DESIGN §5 Step 1 / §8).
    if verify_signature {
        return Err(signature_unimplemented());
    }
    let hap = hap.ok_or_else(|| Error::usage("hap: missing <file>"))?;
    let preflight = hapsim_hap::preflight(&hap)?;
    print_preflight(&preflight, as_json);
    Ok(0)
}

/// The machine contract: one text line, or one JSON document with the same
/// fields.  All values are already whitelisted, so the text line cannot be
/// split by hostile metadata.
fn print_preflight(preflight: &HapPreflight, as_json: bool) {
    if as_json {
        let mut hap = std::collections::BTreeMap::new();
        hap.insert(
            "bundleName".to_string(),
            Json::Str(preflight.bundle_name.clone()),
        );
        hap.insert("module".to_string(), Json::Str(preflight.module_name.clone()));
        hap.insert(
            "ability".to_string(),
            preflight
                .ability
                .clone()
                .map(Json::Str)
                .unwrap_or(Json::Null),
        );
        hap.insert(
            "moduleType".to_string(),
            Json::Str(preflight.module_type.clone()),
        );
        hap.insert(
            "entry".to_string(),
            Json::Str(preflight.entry.as_str().to_string()),
        );
        let mut root = std::collections::BTreeMap::new();
        root.insert("hap".to_string(), Json::Obj(hap));
        root.insert("preflight".to_string(), Json::Str("ok".to_string()));
        println!("{}", json::to_string(&with_schema_version(Json::Obj(root))));
        return;
    }
    println!(
        "HAPSIM-HAP-PREFLIGHT-OK bundle={} module={} ability={} entry={}",
        preflight.bundle_name,
        preflight.module_name,
        preflight.ability.as_deref().unwrap_or("-"),
        preflight.entry.as_str()
    );
}

// ---------------------------------------------------------------------------
// O5: record (real emulator) and replay (host only)

fn replay_cmd(args: &[String]) -> Result<u8> {
    let mut bundle: Option<String> = None;
    let mut manifest: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut frame_format = FrameFormat::Png;
    let mut force = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].clone();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag.to_string(), Some(value)),
            _ => (arg.clone(), None),
        };
        match flag.as_str() {
            "--bundle" => bundle = Some(take_value(args, &mut i, "--bundle", inline)?),
            "--manifest" => {
                manifest = Some(PathBuf::from(take_value(
                    args,
                    &mut i,
                    "--manifest",
                    inline,
                )?))
            }
            "--out" => {
                out = Some(PathBuf::from(take_value(args, &mut i, "--out", inline)?))
            }
            "--frame-format" => {
                frame_format = FrameFormat::parse(&take_value(
                    args,
                    &mut i,
                    "--frame-format",
                    inline,
                )?)?
            }
            "--force" => force = true,
            "--json" => {}
            other if other.starts_with('-') => {
                return Err(Error::usage(format!("replay: unknown option '{other}'")))
            }
            _ => {
                return Err(Error::usage(format!(
                    "replay: unexpected argument '{arg}' (use --bundle/--manifest)"
                )))
            }
        }
        i += 1;
    }
    let bundle = bundle.ok_or_else(|| Error::usage("replay: missing --bundle"))?;
    let manifest =
        manifest.ok_or_else(|| Error::usage("replay: missing --manifest <file>"))?;
    let result = hapsim_o5::replay::replay(&hapsim_o5::replay::ReplayRequest {
        bundle,
        manifest,
        out,
        frame_format,
        force,
    });
    // stdout is exactly one JSON document, with or without --json.
    println!("{}", json::to_string(&result.document));
    Ok(result.exit)
}

fn record_cmd(args: &[String]) -> Result<u8> {
    use hapsim_run::o5record::RecordSteps;
    let mut via_emulator = false;
    let mut out: Option<PathBuf> = None;
    let mut bundle: Option<String> = None;
    let mut haps: Vec<PathBuf> = Vec::new();
    let mut hdc: Option<PathBuf> = None;
    let mut device_id: Option<String> = None;
    let mut emulator_dir: Option<PathBuf> = None;
    let mut hilog_tag: Option<String> = None;
    let mut profile = "phone".to_string();
    let mut timeout_ms: Option<u64> = None;
    let mut steps: Option<RecordSteps> = None;
    let mut steps_file: Option<PathBuf> = None;
    let mut unattended = false;
    let mut emulator_start: Option<PathBuf> = None;
    let mut max_runtime_ms: Option<u64> = None;
    let mut ability_override: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].clone();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag.to_string(), Some(value)),
            _ => (arg.clone(), None),
        };
        match flag.as_str() {
            "--via-emulator" => via_emulator = true,
            "--out" => out = Some(PathBuf::from(take_value(args, &mut i, "--out", inline)?)),
            "--bundle" => bundle = Some(take_value(args, &mut i, "--bundle", inline)?),
            "--hap" => haps.push(PathBuf::from(take_value(args, &mut i, "--hap", inline)?)),
            "--hdc" => hdc = Some(PathBuf::from(take_value(args, &mut i, "--hdc", inline)?)),
            "--device-id" => {
                device_id = Some(take_value(args, &mut i, "--device-id", inline)?)
            }
            "--emulator-dir" => {
                emulator_dir = Some(PathBuf::from(take_value(
                    args,
                    &mut i,
                    "--emulator-dir",
                    inline,
                )?))
            }
            "--hilog-tag" => {
                hilog_tag = Some(take_value(args, &mut i, "--hilog-tag", inline)?)
            }
            "--profile" => profile = take_value(args, &mut i, "--profile", inline)?,
            "--timeout" => {
                let secs = take_value(args, &mut i, "--timeout", inline)?;
                timeout_ms = Some(parse_seconds(&secs, "--timeout")?);
            }
            "--steps" => {
                let value = take_value(args, &mut i, "--steps", inline)?;
                steps = Some(match value.as_str() {
                    "default" => RecordSteps::Default,
                    "short" => RecordSteps::Short,
                    "none" => RecordSteps::None,
                    other => {
                        return Err(Error::usage(format!(
                            "record: --steps '{other}' is not supported \
                             (only 'default', 'short' or 'none')"
                        )))
                    }
                });
            }
            "--steps-file" => {
                steps_file = Some(PathBuf::from(take_value(
                    args,
                    &mut i,
                    "--steps-file",
                    inline,
                )?))
            }
            "--unattended" => unattended = true,
            "--emulator-start" => {
                emulator_start = Some(PathBuf::from(take_value(
                    args,
                    &mut i,
                    "--emulator-start",
                    inline,
                )?))
            }
            "--max-runtime" => {
                let secs = take_value(args, &mut i, "--max-runtime", inline)?;
                max_runtime_ms = Some(parse_seconds(&secs, "--max-runtime")?);
            }
            "--ability" => {
                ability_override = Some(take_value(args, &mut i, "--ability", inline)?)
            }
            "--json" => {}
            other if other.starts_with('-') => {
                return Err(Error::usage(format!("record: unknown option '{other}'")))
            }
            _ => {
                return Err(Error::usage(format!(
                    "record: unexpected argument '{arg}' (recording is configured by flags)"
                )))
            }
        }
        i += 1;
    }
    if unattended && !via_emulator {
        return Err(Error::config(
            "record: --unattended requires --via-emulator",
        ));
    }
    if !via_emulator {
        return Err(Error::usage(
            "record: --via-emulator is required (recording needs a real device)",
        ));
    }
    if steps.is_some() && steps_file.is_some() {
        return Err(Error::config(
            "record: --steps and --steps-file are mutually exclusive",
        ));
    }
    if (emulator_start.is_some() || max_runtime_ms.is_some()) && !unattended {
        return Err(Error::config(
            "record: --emulator-start and --max-runtime require --unattended",
        ));
    }
    let max_runtime_ms = if unattended {
        Some(max_runtime_ms.unwrap_or(
            hapsim_run::o5record::DEFAULT_MAX_RUNTIME_SECS * 1000,
        ))
    } else {
        None
    };
    let out = out.ok_or_else(|| Error::usage("record: missing --out <new dir>"))?;
    if haps.is_empty() {
        return Err(Error::usage("record: at least one --hap is required"));
    }
    if let Some(tag) = &hilog_tag {
        if !hapsim_run::emulator::is_hilog_tag(tag) {
            return Err(Error::usage(format!(
                "record: --hilog-tag '{tag}' must match [A-Za-z0-9_.-]+ \
                 and must not start with '-'"
            )));
        }
    }
    if let Some(device) = &device_id {
        if !hapsim_run::emulator::is_device_token(device) {
            return Err(Error::usage(format!(
                "record: --device-id '{device}' must match [A-Za-z0-9_.:-]+"
            )));
        }
    }

    let mut metas = Vec::with_capacity(haps.len());
    let mut preflights = Vec::with_capacity(haps.len());
    for hap in &haps {
        let preflight =
            hapsim_hap::preflight_with(hap, hapsim_hap::PreflightMode::EmulatorPackage)?;
        metas.push(hapsim_run::emulator::PackageMeta {
            hap: hap.clone(),
            bundle: preflight.bundle_name.clone(),
            module: preflight.module_name.clone(),
            module_type: preflight.module_type.clone(),
        });
        preflights.push(preflight);
    }
    let roles = match hapsim_run::emulator::assign_roles(&metas) {
        Ok(roles) => roles,
        Err(problem) => return Err(package_problem(&metas, problem)),
    };
    let entry = roles
        .iter()
        .position(|role| *role == hapsim_run::emulator::PackageRole::Entry)
        .expect("assign_roles returns exactly one entry");
    let entry_bundle = metas[entry].bundle.clone();
    let bundle = match bundle {
        Some(value) => {
            if value != entry_bundle {
                return Err(Error::hap(
                    metas[entry].hap.clone(),
                    reason::HAP_BUNDLE_MISMATCH,
                    format!(
                        "record --bundle {value:?} does not match HAP app.bundleName {entry_bundle:?}"
                    ),
                ));
            }
            value
        }
        None => entry_bundle,
    };
    let ability = match ability_override {
        Some(value) => value,
        None => preflights[entry].ability.clone().ok_or_else(|| {
            Error::usage("record: the HAP has no entry ability; pass --ability NAME")
        })?,
    };
    let module = preflights[entry].module_name.clone();
    for (name, value) in [
        ("bundle", bundle.as_str()),
        ("module", module.as_str()),
        ("ability", ability.as_str()),
    ] {
        if !hapsim_run::emulator::is_app_token(value) {
            return Err(Error::usage(format!(
                "record: {name} '{value}' must match [A-Za-z0-9_.]+"
            )));
        }
    }
    let emulator_dir = emulator_dir.unwrap_or_else(|| match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home).join("Huawei").join("Emulator"),
        _ => PathBuf::new(),
    });
    let packages = metas
        .into_iter()
        .zip(roles)
        .map(|(meta, role)| hapsim_run::emulator::EmulatorPackage {
            hap: meta.hap,
            role,
            module: meta.module,
        })
        .collect();
    let request = hapsim_run::o5record::RecordRequest {
        packages,
        entry,
        bundle,
        module,
        ability,
        device_id,
        emulator_dir,
        hdc,
        hilog_tag: hilog_tag
            .unwrap_or_else(|| hapsim_run::emulator::DEFAULT_HILOG_TAG.to_string()),
        out,
        profile,
        timeout_ms,
        steps,
        steps_file,
        unattended,
        emulator_start,
        max_runtime_ms,
    };
    let result = hapsim_run::o5record::record(&request);
    println!("{}", json::to_string(&result.document));
    Ok(result.exit)
}

#[derive(Debug)]
struct ParsedRun {
    bundle: String,
    profile: String,
    module: String,
    ability: Option<String>,
    /// Repeated `--hap`s in the order given.  With `--via-emulator` this is
    /// the install order (HSPs first, entry last on a working device); the
    /// engine path still accepts exactly one.
    haps: Vec<PathBuf>,
    instance: Option<String>,
    data_root: Option<PathBuf>,
    host: Option<PathBuf>,
    sysroot: Option<PathBuf>,
    engine: Option<PathBuf>,
    headless: bool,
    fresh: bool,
    system_bars: bool,
    verify_signature: bool,
    timeout_ms: Option<u64>,
    renderer: Renderer,
    audio: AudioBackend,
    config_only: bool,
    dry_run: bool,
    json: bool,
    want: Vec<hapsim_plan::WantParam>,
    trace_sa: Option<String>,
    trace_sa_file: Option<PathBuf>,
    with_etsstdlib: bool,
    with_arkui: bool,
    frame_out: Option<PathBuf>,
    frame_size: Option<(u32, u32)>,
    frame_format: Option<FrameFormat>,
    frame_force: bool,
    with_wm: bool,
    /// P8-C entry productization.  Both must be set together; `entry_ohm`
    /// selects the HAP's own record and `entry_preload_abc` the facade script
    /// executed on the same VM first.  `None` keeps the bootstrap path.
    entry_ohm: Option<String>,
    entry_preload_abc: Option<PathBuf>,
    /// P8-E kit mocks abc and interaction-chain switch.  Both off by default;
    /// `entry_chain` requires `entry_mocks_abc`.
    entry_mocks_abc: Option<PathBuf>,
    entry_chain: bool,
    // --via-emulator (default off): a separate execution path over hdc.
    via_emulator: bool,
    emulator_dir: Option<PathBuf>,
    device_id: Option<String>,
    /// `None` means the default tag; `Some` records an explicit flag so the
    /// without-`--via-emulator` check can reject it.
    hilog_tag: Option<String>,
    evidence_dir: Option<PathBuf>,
    hdc: Option<PathBuf>,
}

fn split_want(args: &[String]) -> (&[String], Vec<String>) {
    match args.iter().position(|a| a == "--") {
        Some(pos) => (&args[..pos], args[pos + 1..].to_vec()),
        None => (args, Vec::new()),
    }
}

fn take_value(args: &[String], i: &mut usize, flag: &str, inline: Option<&str>) -> Result<String> {
    if let Some(value) = inline {
        return Ok(value.to_string());
    }
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| Error::usage(format!("{flag} needs a value")))
}

/// Largest accepted `--timeout`.  Anything larger is a usage error: a value
/// that saturates u64 would silently become "no timeout".
const MAX_TIMEOUT_SECS: f64 = 365.0 * 24.0 * 60.0 * 60.0;

fn parse_seconds(value: &str, flag: &str) -> Result<u64> {
    let secs: f64 = value
        .parse()
        .map_err(|_| Error::usage(format!("{flag}: '{value}' is not a number of seconds")))?;
    if !secs.is_finite() || secs < 0.0 {
        return Err(Error::usage(format!("{flag}: seconds must be >= 0")));
    }
    if secs > MAX_TIMEOUT_SECS {
        return Err(Error::usage(format!(
            "{flag}: {value} is too large (maximum {MAX_TIMEOUT_SECS:.0} seconds)"
        )));
    }
    Ok((secs * 1000.0).round() as u64)
}

/// A token that selects what to trace, as opposed to a file path.  This is the
/// only form `--trace-sa` consumes from the next argv slot; a bare bundle name
/// therefore cannot be eaten by accident.  An `saId=` token is always taken as
/// a spec so its value can be validated (a malformed id is a usage error, not
/// a bundle and not a silent saId=0 filter).
fn is_trace_spec(value: &str) -> bool {
    value == "off" || value == "all" || value.starts_with("saId=")
}

/// Validate the numeric value of `saId=N` in either `--trace-sa=N` or
/// `--trace-sa N` form.  Digits only, non-empty, and within the u32 range the
/// shim parses; overflow is rejected instead of wrapping.
fn validate_trace_spec(value: &str) -> Result<()> {
    let Some(digits) = value.strip_prefix("saId=") else {
        return Ok(());
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::usage(format!(
            "--trace-sa: 'saId={digits}' must be a non-negative decimal SA id"
        )));
    }
    match digits.parse::<u64>() {
        Ok(n) if n <= u32::MAX as u64 => Ok(()),
        _ => Err(Error::usage(format!(
            "--trace-sa: 'saId={digits}' is out of range (maximum {})",
            u32::MAX
        ))),
    }
}

/// `--trace-sa[=SPEC]` (DESIGN §7.5.3).
///
/// SPEC is `off`, `all`, `saId=N`, or a file path.  A path means "trace all
/// and append TSV to the file".  With no value the next token is consumed only
/// if it looks like a spec, so `--trace-sa <bundle>` works.
fn parse_trace_sa(
    parsed: &mut ParsedRun,
    head: &[String],
    i: &mut usize,
    inline: Option<&str>,
) -> Result<()> {
    let value: Option<String> = match inline {
        Some(value) if !value.is_empty() => Some(value.to_string()),
        Some(_) => None,
        None => match head.get(*i + 1) {
            Some(next) if is_trace_spec(next) => {
                *i += 1;
                Some(next.clone())
            }
            _ => None,
        },
    };
    if let Some(spec) = &value {
        validate_trace_spec(spec)?;
    }
    match value.as_deref() {
        None | Some("all") => {
            parsed.trace_sa = Some("all".into());
            parsed.trace_sa_file = None;
        }
        Some("off") => {
            parsed.trace_sa = Some("off".into());
            parsed.trace_sa_file = None;
        }
        Some(spec) if spec.starts_with("saId=") => {
            parsed.trace_sa = Some(spec.to_string());
            parsed.trace_sa_file = None;
        }
        Some(path) => {
            parsed.trace_sa = Some("all".into());
            parsed.trace_sa_file = Some(PathBuf::from(path));
        }
    }
    Ok(())
}

fn parse_run(args: &[String]) -> Result<ParsedRun> {
    let (head, want_tokens) = split_want(args);
    let mut parsed = ParsedRun {
        bundle: String::new(),
        profile: "phone".into(),
        module: "entry".into(),
        ability: None,
        haps: Vec::new(),
        instance: None,
        data_root: None,
        host: None,
        sysroot: None,
        engine: None,
        headless: false,
        fresh: false,
        system_bars: false,
        verify_signature: false,
        timeout_ms: None,
        renderer: Renderer::Auto,
        audio: AudioBackend::Auto,
        config_only: false,
        dry_run: false,
        json: false,
        want: Vec::new(),
        trace_sa: None,
        trace_sa_file: None,
        with_etsstdlib: false,
        with_arkui: false,
        frame_out: None,
        frame_size: None,
        frame_format: None,
        frame_force: false,
        with_wm: false,
        entry_ohm: None,
        entry_preload_abc: None,
        entry_mocks_abc: None,
        entry_chain: false,
        via_emulator: false,
        emulator_dir: None,
        device_id: None,
        hilog_tag: None,
        evidence_dir: None,
        hdc: None,
    };

    let mut i = 0;
    while i < head.len() {
        let arg = head[i].clone();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag.to_string(), Some(value)),
            _ => (arg.clone(), None),
        };
        match flag.as_str() {
            "--profile" => parsed.profile = take_value(head, &mut i, "--profile", inline)?,
            "--module" => parsed.module = take_value(head, &mut i, "--module", inline)?,
            "--ability" => parsed.ability = Some(take_value(head, &mut i, "--ability", inline)?),
            "--hap" => parsed.haps.push(PathBuf::from(take_value(
                head,
                &mut i,
                "--hap",
                inline,
            )?)),
            "--instance" => parsed.instance = Some(take_value(head, &mut i, "--instance", inline)?),
            "--data-root" => {
                parsed.data_root = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--data-root",
                    inline,
                )?))
            }
            "--host" => {
                parsed.host = Some(PathBuf::from(take_value(head, &mut i, "--host", inline)?))
            }
            "--sysroot" => {
                parsed.sysroot = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--sysroot",
                    inline,
                )?))
            }
            "--engine" => {
                parsed.engine = Some(PathBuf::from(take_value(head, &mut i, "--engine", inline)?))
            }
            "--renderer" => {
                parsed.renderer = Renderer::parse(&take_value(head, &mut i, "--renderer", inline)?)?
            }
            "--audio" => {
                parsed.audio = AudioBackend::parse(&take_value(head, &mut i, "--audio", inline)?)?
            }
            "--timeout" => {
                let secs = take_value(head, &mut i, "--timeout", inline)?;
                parsed.timeout_ms = Some(parse_seconds(&secs, "--timeout")?);
            }
            "--trace-sa" => parse_trace_sa(&mut parsed, head, &mut i, inline)?,
            "--with-etsstdlib" => parsed.with_etsstdlib = true,
            "--with-arkui" => parsed.with_arkui = true,
            "--frame-out" => {
                parsed.frame_out = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--frame-out",
                    inline,
                )?))
            }
            "--frame-size" => {
                let value = take_value(head, &mut i, "--frame-size", inline)?;
                parsed.frame_size = Some(hapsim_plan::parse_frame_size(&value)?);
            }
            "--frame-format" => {
                let value = take_value(head, &mut i, "--frame-format", inline)?;
                parsed.frame_format = Some(FrameFormat::parse(&value)?);
            }
            "--frame-force" => parsed.frame_force = true,
            "--with-wm" => parsed.with_wm = true,
            "--entry-ohm" => {
                parsed.entry_ohm = Some(take_value(head, &mut i, "--entry-ohm", inline)?)
            }
            "--entry-preload-abc" => {
                parsed.entry_preload_abc = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--entry-preload-abc",
                    inline,
                )?))
            }
            "--entry-mocks-abc" => {
                parsed.entry_mocks_abc = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--entry-mocks-abc",
                    inline,
                )?))
            }
            "--entry-chain" => parsed.entry_chain = true,
            "--via-emulator" => parsed.via_emulator = true,
            "--emulator-dir" => {
                parsed.emulator_dir = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--emulator-dir",
                    inline,
                )?))
            }
            "--device-id" => {
                parsed.device_id = Some(take_value(head, &mut i, "--device-id", inline)?)
            }
            "--hilog-tag" => {
                parsed.hilog_tag = Some(take_value(head, &mut i, "--hilog-tag", inline)?)
            }
            "--evidence-dir" => {
                parsed.evidence_dir = Some(PathBuf::from(take_value(
                    head,
                    &mut i,
                    "--evidence-dir",
                    inline,
                )?))
            }
            "--hdc" => {
                parsed.hdc = Some(PathBuf::from(take_value(head, &mut i, "--hdc", inline)?))
            }
            "--config-only" => parsed.config_only = true,
            "--dry-run" => parsed.dry_run = true,
            "--json" => parsed.json = true,
            "--headless" => parsed.headless = true,
            "--window" => parsed.headless = false,
            "--fresh" => parsed.fresh = true,
            "--system-bars" => parsed.system_bars = true,
            "--verify-signature" => parsed.verify_signature = true,
            other if other.starts_with('-') => {
                return Err(Error::usage(format!("run: unknown option '{other}'")))
            }
            _ => {
                if parsed.bundle.is_empty() {
                    parsed.bundle = arg;
                } else {
                    return Err(Error::usage(format!(
                        "run: unexpected argument '{arg}' (bundle already set to '{}')",
                        parsed.bundle
                    )));
                }
            }
        }
        i += 1;
    }

    // Accepted-but-unimplemented flags are rejected instead of quietly
    // changing or ignoring their value.  `--hap` is no longer one of them:
    // P4-A preflights the archive and stops before profiles/plan/exec.
    if parsed.renderer == Renderer::Gpu {
        return Err(Error::unsupported(
            "HAPSIM-UNIMPL renderer-gpu (P1-P3 uses the CPU Skia presenter; use --renderer software|auto)",
        ));
    }
    if parsed.audio == AudioBackend::Host {
        return Err(Error::unsupported(
            "HAPSIM-UNIMPL audio-host (no host audio backend in P1-P3; use --audio auto|null)",
        ));
    }
    // Accepting this flag and doing nothing would claim HAP authenticity that
    // hapsim does not check.  Reject it explicitly until verification exists
    // (DESIGN §5 Step 1 / §8).
    if parsed.verify_signature {
        return Err(signature_unimplemented());
    }
    // There is no UI watchdog.  Exit 3 is an ArkTS-runtime (panda::JSNApi) init
    // failure, kept distinct from the config/usage exit 2 used for rejected
    // flags.
    if parsed.bundle.is_empty() {
        return Err(Error::usage("run: missing <bundleName>"));
    }
    if parsed.config_only && parsed.dry_run {
        return Err(Error::usage(
            "run: --config-only and --dry-run are mutually exclusive",
        ));
    }
    match (&parsed.entry_ohm, &parsed.entry_preload_abc) {
        (None, None) => {}
        (Some(_), Some(_)) => {}
        (Some(_), None) => {
            return Err(Error::usage(
                "run: --entry-ohm requires --entry-preload-abc (the facade script abc)",
            ))
        }
        (None, Some(_)) => {
            return Err(Error::usage(
                "run: --entry-preload-abc requires --entry-ohm (the record to execute)",
            ))
        }
    }
    if parsed.entry_mocks_abc.is_some() && parsed.entry_ohm.is_none() {
        return Err(Error::usage(
            "run: --entry-mocks-abc requires --entry-ohm (the record the mocks serve)",
        ));
    }
    if parsed.entry_chain && parsed.entry_ohm.is_none() {
        return Err(Error::usage(
            "run: --entry-chain requires --entry-ohm (the chain starts at the entry record)",
        ));
    }
    if parsed.entry_chain && parsed.entry_mocks_abc.is_none() {
        return Err(Error::usage(
            "run: --entry-chain requires --entry-mocks-abc (handler kit imports must resolve)",
        ));
    }
    validate_emulator_flags(&parsed)?;
    parsed.want = hapsim_plan::parse_want(&want_tokens)?;
    Ok(parsed)
}

/// `--via-emulator` is a separate execution path: every engine-only switch and
/// every emulator-only switch is rejected rather than silently ignored.  A
/// flag that only makes sense with the other form names both flags in its
/// error, so the message cannot be mistaken for a typo.
fn validate_emulator_flags(parsed: &ParsedRun) -> Result<()> {
    let emulator_only = [
        ("--emulator-dir", parsed.emulator_dir.is_some()),
        ("--device-id", parsed.device_id.is_some()),
        ("--hilog-tag", parsed.hilog_tag.is_some()),
        ("--evidence-dir", parsed.evidence_dir.is_some()),
        ("--hdc", parsed.hdc.is_some()),
    ];
    if !parsed.via_emulator {
        for (flag, set) in emulator_only {
            if set {
                return Err(Error::usage(format!(
                    "{flag} requires --via-emulator"
                )));
            }
        }
        // The engine path installs one HAP into one version directory; only
        // the emulator path knows how to install a package list.
        if parsed.haps.len() > 1 {
            return Err(Error::usage(
                "run: multiple --hap requires --via-emulator \
                 (the engine path accepts exactly one HAP)",
            ));
        }
        return Ok(());
    }
    let conflicts = [
        ("--with-arkui", parsed.with_arkui),
        ("--with-wm", parsed.with_wm),
        ("--with-etsstdlib", parsed.with_etsstdlib),
        (
            "--entry-ohm",
            parsed.entry_ohm.is_some() || parsed.entry_preload_abc.is_some(),
        ),
        (
            "--entry-mocks-abc",
            parsed.entry_mocks_abc.is_some() || parsed.entry_chain,
        ),
        ("--frame-out", parsed.frame_out.is_some()),
        ("--frame-size", parsed.frame_size.is_some()),
        ("--frame-format", parsed.frame_format.is_some()),
        ("--frame-force", parsed.frame_force),
        (
            "--trace-sa",
            parsed.trace_sa.is_some() || parsed.trace_sa_file.is_some(),
        ),
        ("--config-only", parsed.config_only),
        ("--dry-run", parsed.dry_run),
    ];
    for (flag, set) in conflicts {
        if set {
            return Err(Error::usage(format!(
                "--via-emulator and {flag} are mutually exclusive \
                 (the emulator path never launches the engine)"
            )));
        }
    }
    if parsed.haps.is_empty() {
        return Err(Error::usage(
            "--via-emulator requires --hap (preflight needs a real HAP)",
        ));
    }
    // The bundle, module and ability end up inside hdc's one remote-shell
    // argument, so they are restricted to a token alphabet that no shell can
    // expand.  This runs before any HAP read or hdc call.
    for (flag, value) in [
        ("bundle", Some(parsed.bundle.as_str())),
        ("--module", Some(parsed.module.as_str())),
        ("--ability", parsed.ability.as_deref()),
    ] {
        if let Some(value) = value {
            if !hapsim_run::emulator::is_app_token(value) {
                return Err(Error::usage(format!(
                    "--via-emulator: {flag} '{value}' must match [A-Za-z0-9_.]+"
                )));
            }
        }
    }
    if let Some(device) = &parsed.device_id {
        if !hapsim_run::emulator::is_device_token(device) {
            return Err(Error::usage(format!(
                "--via-emulator: --device-id '{device}' must match [A-Za-z0-9_.:-]+"
            )));
        }
    }
    if let Some(tag) = &parsed.hilog_tag {
        if !hapsim_run::emulator::is_hilog_tag(tag) {
            return Err(Error::usage(format!(
                "--via-emulator: --hilog-tag '{tag}' must match [A-Za-z0-9_.-]+ \
                 and must not start with '-' (guest hilog reads -r/-x/--help \
                 as options)"
            )));
        }
    }
    Ok(())
}

fn run_cmd(args: &[String]) -> Result<u8> {
    let parsed = parse_run(args)?;
    // `--via-emulator` is a separate execution path: preflight, then hdc
    // install/launch/collect.  The engine is never launched and no plan,
    // launcher.conf or HAPSIM-RUN line is produced.
    if parsed.via_emulator {
        return run_emulator(&parsed);
    }
    // P4-A: `--hap` always starts with preflight, before any profile
    // resolution, path derivation, data-root check or write.  With
    // `--dry-run`/`--config-only` that is the whole command; a real run
    // continues to P4-B's install below.
    let preflight_only = parsed.dry_run || parsed.config_only;
    let install = if let Some(hap) = parsed.haps.first() {
        let preflight = hapsim_hap::preflight(hap)?;
        if preflight.bundle_name != parsed.bundle {
            return Err(Error::hap(
                hap.clone(),
                reason::HAP_BUNDLE_MISMATCH,
                format!(
                    "run bundle {:?} does not match HAP app.bundleName {:?}",
                    parsed.bundle, preflight.bundle_name
                ),
            ));
        }
        // Entry mode still needs the plan/conf on --config-only/--dry-run so
        // the new keys are inspectable; it continues through the normal
        // path, where extraction and conf rendering happen without launch.
        if preflight_only && parsed.entry_ohm.is_none() {
            print_preflight(&preflight, parsed.json);
            return Ok(0);
        }
        // P4-B refusals that need no data root, profile or lock are decided
        // here, while nothing has been written.  The installer re-validates
        // from its own single read.
        let version = match preflight.version_name.as_deref() {
            Some(version) => version,
            None => {
                return Err(Error::install(
                    hap,
                    reason::INSTALL_VERSION_MISSING,
                    "app.versionName is missing, so no install directory can be named",
                ))
            }
        };
        hap_meta::validate_version_name(version).map_err(|err| {
            Error::install(hap, reason::INSTALL_VERSION_INVALID, err.to_string())
        })?;
        if !parsed.json {
            // The preflight document is the --json success shape; a real run's
            // stdout is the run document, so only the text token is repeated.
            print_preflight(&preflight, false);
        }
        Some(InstallRequest {
            hap: hap.clone(),
            bundle: preflight.bundle_name.clone(),
            version_name: preflight.version_name.clone(),
            version_code: preflight.version_code,
            module: preflight.module_name.clone(),
            module_type: preflight.module_type.clone(),
            abilities: preflight.abilities.clone(),
            main_ability: preflight.ability.clone(),
        })
    } else {
        None
    };
    if !hapsim_profile::spec_is_path(&parsed.profile) {
        warn_skipped_profile_sources();
        warn_sticky_listing_sources(&hapsim_profile::sticky_listing_sources());
    }
    let profile = Profile::load(&parsed.profile)?;
    let data_root = match parsed.data_root {
        Some(root) => root,
        None => hapsim_dscore::data_root()?,
    };
    let options = Options {
        bundle: parsed.bundle,
        module: parsed.module,
        ability: parsed.ability,
        profile,
        instance: parsed.instance,
        hap: parsed.haps.first().cloned(),
        headless: parsed.headless,
        fresh: parsed.fresh,
        system_bars: parsed.system_bars,
        renderer: parsed.renderer,
        audio: parsed.audio,
        timeout_ms: parsed.timeout_ms,
        data_root,
        want: parsed.want,
        install,
        trace_sa: parsed.trace_sa,
        trace_sa_file: parsed.trace_sa_file,
        with_etsstdlib: parsed.with_etsstdlib,
        with_arkui: parsed.with_arkui,
        frame_out: parsed.frame_out,
        frame_size: parsed.frame_size,
        frame_format: parsed.frame_format,
        frame_force: parsed.frame_force,
        with_wm: parsed.with_wm,
        entry: match (parsed.entry_ohm, parsed.entry_preload_abc) {
            (Some(ohm), Some(preload_abc)) => Some(hapsim_plan::EntryInput {
                ohm,
                preload_abc,
                mocks_abc: parsed.entry_mocks_abc,
                chain: parsed.entry_chain,
            }),
            _ => None,
        },
    };
    let plan = options.plan()?;
    let paths = LaunchPaths::resolve(parsed.host, parsed.sysroot, parsed.engine)?;
    let mode = if parsed.config_only {
        hapsim_run::Mode::ConfigOnly
    } else if parsed.dry_run {
        hapsim_run::Mode::DryRun
    } else {
        hapsim_run::Mode::Launch
    };
    if mode == hapsim_run::Mode::Launch {
        if parsed.headless {
            eprintln!(
                "HAPSIM-WARN option-inert headless (P1-P3 has no presenter; \
                 the flag only sets const.hapsim.headless)"
            );
        } else {
            eprintln!("HAPSIM-WARN option-inert window (P1-P3 has no presenter)");
        }
    }
    // Engine events stream live: to stderr for `--json` (stdout stays pure),
    // to stdout otherwise.
    let events = if parsed.json {
        hapsim_run::EventStream::Stderr
    } else {
        hapsim_run::EventStream::Stdout
    };
    let outcome = hapsim_run::execute(plan, &paths, mode, events)?;

    // A failed --fresh is reported as an error document (not the run document)
    // so `deleted[]`/`remaining[]` sit in the documented `error` object.  The
    // engine's exit code is forwarded unchanged, and the usual `HAPSIM-RUN
    // exit` token is still emitted first.
    let fresh_error = fresh_partial_error(&outcome);
    if fresh_error.is_some() && mode == hapsim_run::Mode::Launch {
        if parsed.json {
            eprintln!("{}", run_exit_line(&outcome));
        } else {
            println!("{}", run_exit_line(&outcome));
        }
    }
    if let Some(err) = fresh_error {
        return Err(err);
    }

    if parsed.json {
        // Events were teed to stderr as they arrived; stdout is only the doc.
        // The exit event is part of the agent contract (DESIGN §7.13), so
        // still emit it on stderr in --json mode.
        if mode == hapsim_run::Mode::Launch {
            eprintln!("{}", run_exit_line(&outcome));
        }
        println!("{}", json::to_string(&run_json(&outcome, &paths)));
        return Ok(outcome.exit_code as u8);
    }

    match mode {
        hapsim_run::Mode::ConfigOnly => {
            print!("{}", outcome.conf_text);
            if outcome.conf_written.is_some() {
                println!("HAPSIM-CONFIG-OK {}", outcome.plan.launcher_conf.display());
            } else {
                // A live instance keeps its launcher.conf; the conf above is
                // print-only and must say so.
                println!(
                    "HAPSIM-CONFIG-OK {} not written (instance is running)",
                    outcome.plan.launcher_conf.display()
                );
            }
        }
        hapsim_run::Mode::DryRun => {
            print!("{}", outcome.plan.render_text());
            if outcome.conf_written.is_none() {
                // The conf was not written, so emit it for inspection the
                // same way config-only does.
                print!("{}", outcome.conf_text);
            }
            let engine = paths.engine_binary();
            println!(
                "engine        {} ({})",
                engine.display(),
                if engine.is_file() {
                    "found"
                } else {
                    "not built yet"
                }
            );
            if outcome.conf_written.is_some() {
                println!(
                    "HAPSIM-DRY-RUN-OK instance={} conf={}",
                    outcome.plan.instance,
                    outcome.plan.launcher_conf.display()
                );
            } else {
                println!(
                    "HAPSIM-DRY-RUN-OK instance={} conf={} not written (instance is running)",
                    outcome.plan.instance,
                    outcome.plan.launcher_conf.display()
                );
            }
        }
        hapsim_run::Mode::Launch => println!("{}", run_exit_line(&outcome)),
    }
    Ok(outcome.exit_code as u8)
}

/// `run --via-emulator`: every `--hap` is preflighted before any data-root
/// write or hdc call, roles come from `module.type` (exactly one non-shared
/// entry), and the list is the install order.  A refusal is the usual `hap-*`
/// error document/exit.  Then the emulator module owns device selection,
/// install/rollback, launch and evidence.  The plan is used only for
/// `--instance`/`--data-root` resolution, so profile and instance naming keep
/// their current meaning without building a launcher conf or touching the
/// engine.
fn run_emulator(parsed: &ParsedRun) -> Result<u8> {
    let mut metas = Vec::with_capacity(parsed.haps.len());
    let mut preflights = Vec::with_capacity(parsed.haps.len());
    for hap in &parsed.haps {
        // The emulator path accepts shared HSP packages and dependency
        // declarations; the single-HAP paths keep the P6-2B refusals.
        let preflight = hapsim_hap::preflight_with(
            hap,
            hapsim_hap::PreflightMode::EmulatorPackage,
        )?;
        metas.push(hapsim_run::emulator::PackageMeta {
            hap: hap.clone(),
            bundle: preflight.bundle_name.clone(),
            module: preflight.module_name.clone(),
            module_type: preflight.module_type.clone(),
        });
        preflights.push(preflight);
    }
    let roles = match hapsim_run::emulator::assign_roles(&metas) {
        Ok(roles) => roles,
        Err(problem) => return Err(package_problem(&metas, problem)),
    };
    let entry = roles
        .iter()
        .position(|role| *role == hapsim_run::emulator::PackageRole::Entry)
        .expect("assign_roles returns exactly one entry");
    // Rollback uses `bm uninstall -n <bundle> -m <module>` for every package,
    // so only a token may reach that remote-shell argument.  A single --hap
    // has no rollback command, so its module name is not constrained here.
    for (index, meta) in metas.iter().enumerate() {
        if parsed.haps.len() > 1 && !hapsim_run::emulator::is_app_token(&meta.module) {
            return Err(Error::hap(
                meta.hap.clone(),
                reason::HAP_PACKAGE_ROLE,
                format!(
                    "--hap #{} module.name '{}' must match [A-Za-z0-9_.]+ \
                     (it is used in the rollback command)",
                    index + 1,
                    meta.module
                ),
            ));
        }
    }
    // The positional bundle names the entry, exactly as on the engine path.
    if metas[entry].bundle != parsed.bundle {
        return Err(Error::hap(
            metas[entry].hap.clone(),
            reason::HAP_BUNDLE_MISMATCH,
            format!(
                "run bundle {:?} does not match HAP app.bundleName {:?}",
                parsed.bundle, metas[entry].bundle
            ),
        ));
    }
    let ability = match parsed.ability.clone().or_else(|| preflights[entry].ability.clone()) {
        Some(ability) => ability,
        None => {
            return Err(Error::usage(
                "--via-emulator: the HAP has no entry ability; pass --ability",
            ))
        }
    };
    if !hapsim_run::emulator::is_app_token(&ability) {
        return Err(Error::usage(format!(
            "--via-emulator: ability '{ability}' must match [A-Za-z0-9_.]+"
        )));
    }
    // An entry that is not the last package is statically wrong for a package
    // that declares HSP dependencies, but the caller owns the order and the
    // device is the authority: warn, never block or reorder.
    if entry + 1 != parsed.haps.len() {
        eprintln!("HAPSIM-WARN emulator-entry-not-last");
    }
    if !hapsim_profile::spec_is_path(&parsed.profile) {
        warn_skipped_profile_sources();
        warn_sticky_listing_sources(&hapsim_profile::sticky_listing_sources());
    }
    let profile = Profile::load(&parsed.profile)?;
    let data_root = match &parsed.data_root {
        Some(root) => root.clone(),
        None => hapsim_dscore::data_root()?,
    };
    let options = Options {
        bundle: parsed.bundle.clone(),
        module: parsed.module.clone(),
        ability: Some(ability.clone()),
        profile,
        instance: parsed.instance.clone(),
        hap: parsed.haps.first().cloned(),
        headless: parsed.headless,
        fresh: parsed.fresh,
        system_bars: parsed.system_bars,
        renderer: parsed.renderer,
        audio: parsed.audio,
        timeout_ms: parsed.timeout_ms,
        data_root,
        want: parsed.want.clone(),
        // The emulator installs the HAP itself, so no engine install step.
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
    };
    let plan = options.plan()?;
    let emulator_dir = match &parsed.emulator_dir {
        Some(dir) => dir.clone(),
        None => match std::env::var_os("HOME") {
            Some(home) if !home.is_empty() => PathBuf::from(home)
                .join("Huawei")
                .join("Emulator"),
            _ => PathBuf::new(),
        },
    };
    let packages = metas
        .into_iter()
        .zip(roles)
        .map(|(meta, role)| hapsim_run::emulator::EmulatorPackage {
            hap: meta.hap,
            role,
            module: meta.module,
        })
        .collect();
    let request = hapsim_run::emulator::EmulatorRequest {
        packages,
        entry,
        bundle: parsed.bundle.clone(),
        module: parsed.module.clone(),
        ability,
        device_id: parsed.device_id.clone(),
        emulator_dir,
        hdc: parsed.hdc.clone(),
        hilog_tag: parsed
            .hilog_tag
            .clone()
            .unwrap_or_else(|| hapsim_run::emulator::DEFAULT_HILOG_TAG.to_string()),
        evidence_dir: parsed.evidence_dir.clone(),
        data_root: plan.data_root.clone(),
        instance_dir: plan.instance_dir(),
        timeout_ms: parsed.timeout_ms,
    };
    let report = hapsim_run::emulator::run(&request);
    // stdout is exactly one JSON document, with or without --json; every
    // HAPSIM-EMU-* line went to stderr.
    println!("{}", json::to_string(&report.to_json()));
    Ok(report.exit_code)
}

/// Turn a role/bundle problem from the pure package planner into the typed
/// `hap-*` refusal (exit 2) the rest of the CLI uses.  Every message names the
/// offending `--hap` position, path and module so an agent can fix the order
/// or the package set without reading the archive.
fn package_problem(
    metas: &[hapsim_run::emulator::PackageMeta],
    problem: hapsim_run::emulator::PackageProblem,
) -> Error {
    use hapsim_run::emulator::PackageProblem;
    match problem {
        PackageProblem::NoEntry => Error::hap(
            metas[0].hap.clone(),
            reason::HAP_PACKAGE_ROLE,
            format!(
                "none of the {} --hap packages is an entry: every package has \
                 module.type 'shared'; pass the non-shared entry package too",
                metas.len()
            ),
        ),
        PackageProblem::MultipleEntries { second } => {
            let first = metas
                .iter()
                .position(|meta| meta.module_type != "shared")
                .unwrap_or(0);
            Error::hap(
                metas[second].hap.clone(),
                reason::HAP_PACKAGE_ROLE,
                format!(
                    "--hap #{} '{}' module '{}' and --hap #{} '{}' module '{}' \
                     are both non-shared; exactly one entry package is allowed",
                    first + 1,
                    metas[first].hap.display(),
                    metas[first].module,
                    second + 1,
                    metas[second].hap.display(),
                    metas[second].module
                ),
            )
        }
        PackageProblem::BundleMismatch { first, second } => Error::hap(
            metas[second].hap.clone(),
            reason::HAP_BUNDLE_MISMATCH,
            format!(
                "--hap #{} '{}' app.bundleName '{}' differs from --hap #{} '{}' \
                 app.bundleName '{}'; every package in one run must share the \
                 entry bundle",
                first + 1,
                metas[first].hap.display(),
                metas[first].bundle,
                second + 1,
                metas[second].hap.display(),
                metas[second].bundle
            ),
        ),
    }
}

/// The failure token worth reporting.  `ok`/`config-check` are internal
/// success tokens, so they are omitted from both the JSON document and the
/// `HAPSIM-RUN exit` event whenever they are the engine's final reason,
/// regardless of the exit code (fd 3 still carries `reason=ok` internally).
/// A timeout kill therefore reports no `failureReason` even though the engine
/// had already written `reason=ok`; exit 124 is the failure signal.
fn reported_failure_reason(outcome: &hapsim_run::Outcome) -> Option<&str> {
    outcome
        .failure_reason
        .as_deref()
        .filter(|reason| !matches!(*reason, "ok" | "config-check"))
}

/// A `--fresh` reset that did not fully finish becomes an `error` document:
/// non-atomic, but never silently half-deleted.  The engine's per-subtree
/// report is carried verbatim; `exit_code` is the engine's own.
fn fresh_partial_error(outcome: &hapsim_run::Outcome) -> Option<Error> {
    if outcome.failure_reason.as_deref() != Some("fresh-partial") {
        return None;
    }
    let list = |names: &[String]| -> String {
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(",")
        }
    };
    let mut message = format!(
        "fresh reset incomplete: deleted [{}] remaining [{}]",
        list(&outcome.fresh_deleted),
        list(&outcome.fresh_remaining)
    );
    for (name, why) in &outcome.fresh_detail {
        message.push_str(&format!("; {name}: {why}"));
    }
    if outcome.fresh_deleted.is_empty() && outcome.fresh_remaining.is_empty() {
        message.push_str("; the engine reported no per-subtree result");
    }
    Some(Error::fresh_partial(
        outcome.exit_code,
        message,
        outcome.fresh_deleted.clone(),
        outcome.fresh_remaining.clone(),
    ))
}

fn run_exit_line(outcome: &hapsim_run::Outcome) -> String {
    let mut line = format!(
        "HAPSIM-RUN exit status={} instance={} conf={} runtime={} appStarted={} bootstrapOnly={}",
        outcome.exit_code,
        outcome.plan.instance,
        outcome.plan.launcher_conf.display(),
        outcome.runtime,
        outcome.app_started,
        outcome.bootstrap_only
    );
    if let Some(reason) = reported_failure_reason(outcome) {
        line.push_str(&format!(" reason={reason}"));
    }
    line
}

fn run_json(outcome: &hapsim_run::Outcome, paths: &LaunchPaths) -> Json {
    let plan: &Plan = &outcome.plan;
    let mut root = match plan.to_json() {
        Json::Obj(map) => map,
        other => {
            let mut map = std::collections::BTreeMap::new();
            map.insert("plan".to_string(), other);
            map
        }
    };
    root.insert(
        "mode".into(),
        Json::Str(
            match outcome.mode {
                hapsim_run::Mode::ConfigOnly => "config-only",
                hapsim_run::Mode::DryRun => "dry-run",
                hapsim_run::Mode::Launch => "launch",
            }
            .into(),
        ),
    );
    root.insert("exitCode".into(), Json::Num(outcome.exit_code as f64));
    root.insert(
        "instanceRunning".into(),
        Json::Bool(outcome.instance_running),
    );
    // `launcherConf` points at a path only when one was actually written; a
    // live instance is never overwritten, so the field is null and the text
    // is available in `launcherConfText` (config-only).
    root.insert(
        "launcherConfWritten".into(),
        Json::Bool(outcome.conf_written.is_some()),
    );
    if outcome.conf_written.is_none() {
        root.insert("launcherConf".into(), Json::Null);
    }
    // Explicitly distinguish "nothing ran" from "the app exited normally":
    // the host stub reports runtime=stub / appStarted=false and exits 2.
    root.insert("runtime".into(), Json::Str(outcome.runtime.clone()));
    root.insert("appStarted".into(), Json::Bool(outcome.app_started));
    // P1-P3 only run the bootstrap; a real app start (P4) clears this.
    root.insert("bootstrapOnly".into(), Json::Bool(outcome.bootstrap_only));
    // Structured failure token, or null when there is no failure to report.
    // A successful run's internal `ok`/`config-check` token is not a failure
    // and must not appear here (or in the exit event).
    root.insert(
        "failureReason".into(),
        reported_failure_reason(outcome)
            .map(|reason| Json::Str(reason.to_string()))
            .unwrap_or(Json::Null),
    );
    root.insert(
        "engine".into(),
        Json::Str(paths.engine_binary().display().to_string()),
    );
    root.insert(
        "engineArgs".into(),
        Json::Arr(plan.engine_args().into_iter().map(Json::Str).collect()),
    );
    root.entry("schemaVersion".into())
        .or_insert(Json::Num(1.0));
    if outcome.mode == hapsim_run::Mode::ConfigOnly || outcome.conf_written.is_none() {
        root.insert(
            "launcherConfText".into(),
            Json::Str(outcome.conf_text.clone()),
        );
    }
    if outcome.mode == hapsim_run::Mode::Launch {
        // Already streamed to stderr; keep the whole event text in the doc.
        root.insert(
            "engineStdout".into(),
            Json::Str(outcome.engine_stdout.clone()),
        );
    }
    Json::Obj(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P6-F: a single argv element is capped at 64 KiB before any dispatch.
    /// Exactly the limit passes; one more byte is a typed usage error (exit 2).
    /// The `--flag=value` form is measured as the whole token.
    #[test]
    fn overlong_argument_is_a_usage_error_at_the_64_kib_boundary() {
        let at = std::ffi::OsString::from("p".repeat(MAX_ARG_BYTES));
        let args = collect_utf8_args(&[at]).unwrap();
        assert_eq!(args[0].len(), MAX_ARG_BYTES);

        let over = std::ffi::OsString::from("p".repeat(MAX_ARG_BYTES + 1));
        let err = collect_utf8_args(&[over]).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{err}");
        assert_eq!(err.exit_code(), 2);
        assert!(err.to_string().contains("argument is too long"), "{err}");

        // Inline `--flag=value` is one element, so its combined length is what
        // the cap sees.
        let inline = std::ffi::OsString::from(format!(
            "--profile={}",
            "p".repeat(MAX_ARG_BYTES - "--profile=".len() + 1)
        ));
        assert_eq!(inline.len(), MAX_ARG_BYTES + 1);
        let err = collect_utf8_args(&[inline]).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{err}");
    }

    #[test]
    fn timeout_accepts_fractions_and_zero() {
        assert_eq!(parse_seconds("0.3", "--timeout").unwrap(), 300);
        assert_eq!(parse_seconds("0", "--timeout").unwrap(), 0);
    }

    #[test]
    fn absurd_timeout_is_a_usage_error_not_no_timeout() {
        assert!(parse_seconds("31536000", "--timeout").is_ok());
        for value in ["1e300", "1e30", "31536001"] {
            let err = parse_seconds(value, "--timeout").unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "{value}: {err}");
            assert_eq!(err.exit_code(), 2);
        }
    }

    #[test]
    fn trace_sa_spec_is_parsed_without_eating_the_bundle() {
        let args: Vec<String> = ["com.example.app", "--trace-sa", "saId=401"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let parsed = parse_run(&args).unwrap();
        assert_eq!(parsed.bundle, "com.example.app");
        assert_eq!(parsed.trace_sa.as_deref(), Some("saId=401"));
        assert!(parsed.trace_sa_file.is_none());

        // Without a spec token the next argv slot is the bundle, not a value.
        let args: Vec<String> = ["--trace-sa", "com.example.app"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let parsed = parse_run(&args).unwrap();
        assert_eq!(parsed.bundle, "com.example.app");
        assert_eq!(parsed.trace_sa.as_deref(), Some("all"));

        // A non-spec value is a TSV destination and implies tracing all.
        let args: Vec<String> = ["com.example.app", "--trace-sa=/tmp/t.tsv"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let parsed = parse_run(&args).unwrap();
        assert_eq!(parsed.trace_sa.as_deref(), Some("all"));
        assert_eq!(parsed.trace_sa_file, Some(PathBuf::from("/tmp/t.tsv")));
    }

    #[test]
    fn trace_sa_rejects_a_malformed_or_overflowing_inline_id() {
        for value in [
            "--trace-sa=saId=abc",
            "--trace-sa=saId=",
            "--trace-sa=saId=12x",
            "--trace-sa=saId=99999999999999999999",
            "--trace-sa=saId=4294967296",
        ] {
            let args: Vec<String> = ["com.example.app", value].iter().map(|a| a.to_string()).collect();
            let err = match parse_run(&args) {
                Err(err) => err,
                Ok(_) => panic!("{value} must be a usage error"),
            };
            assert!(matches!(err, Error::Usage(_)), "{value}: {err}");
            assert_eq!(err.exit_code(), 2);
        }
        // The same validation applies to the space-separated form.
        let args: Vec<String> = ["com.example.app", "--trace-sa", "saId=abc"]
            .iter()
            .map(|a| a.to_string())
            .collect();
        let err = match parse_run(&args) {
            Err(err) => err,
            Ok(_) => panic!("--trace-sa saId=abc must be a usage error"),
        };
        assert!(matches!(err, Error::Usage(_)), "{err}");
        // A valid boundary value still parses.
        let args: Vec<String> = ["com.example.app", "--trace-sa", "saId=4294967295"]
            .iter()
            .map(|a| a.to_string())
            .collect();
        let parsed = parse_run(&args).unwrap();
        assert_eq!(parsed.trace_sa.as_deref(), Some("saId=4294967295"));
    }

    #[test]
    fn trace_sa_is_off_by_default() {
        let args: Vec<String> = ["com.example.app"].iter().map(|a| a.to_string()).collect();
        let parsed = parse_run(&args).unwrap();
        assert!(parsed.trace_sa.is_none());
    }

    #[test]
    fn parse_run_rejects_an_absurd_timeout() {
        let args: Vec<String> = ["com.example.app", "--timeout", "1e300"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let err = match parse_run(&args) {
            Err(err) => err,
            Ok(_) => panic!("an absurd --timeout must not parse"),
        };
        assert!(matches!(err, Error::Usage(_)));
        assert_eq!(err.exit_code(), 2);
    }

    /// P5-D1 frame flags: parsed into the run options, off by default, and a
    /// bad size/format is a usage error (exit 2) before any run work starts.
    #[test]
    fn frame_flags_parse_into_run_options() {
        let args: Vec<String> = [
            "com.example.app",
            "--with-arkui",
            "--frame-out",
            "out.rgba",
            "--frame-size",
            "64x48",
            "--frame-format",
            "png",
            "--frame-force",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        let parsed = parse_run(&args).unwrap();
        assert_eq!(parsed.frame_out, Some(PathBuf::from("out.rgba")));
        assert_eq!(parsed.frame_size, Some((64, 48)));
        assert_eq!(parsed.frame_format, Some(FrameFormat::Png));
        assert!(parsed.frame_force);

        let parsed = parse_run(&["com.example.app".to_string()]).unwrap();
        assert!(parsed.frame_out.is_none());
        assert!(parsed.frame_size.is_none());
        assert!(parsed.frame_format.is_none());
        assert!(!parsed.frame_force);

        for (flag, value) in [
            ("--frame-size", "5000x100"),
            ("--frame-size", "4096x4096"),
            ("--frame-format", "gif"),
        ] {
            let args: Vec<String> = ["com.example.app", flag, value]
                .iter()
                .map(|arg| arg.to_string())
                .collect();
            let err = match parse_run(&args) {
                Err(err) => err,
                Ok(_) => panic!("{flag} {value} must not parse"),
            };
            assert!(matches!(err, Error::Usage(_)), "{flag} {value}: {err}");
            assert_eq!(err.exit_code(), 2);
        }
        let args: Vec<String> = ["com.example.app", "--frame-size", "4096x4096"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let err = match parse_run(&args) {
            Err(err) => err,
            Ok(_) => panic!("4096x4096 must not parse"),
        };
        assert!(err.to_string().contains("frame-size-invalid"));
    }

    /// --via-emulator: off by default; every engine-only flag is an explicit
    /// usage error naming both flags, and the emulator path itself requires
    /// --hap and a token-safe bundle/module/ability.
    #[test]
    fn via_emulator_is_off_by_default_and_rejects_engine_flags() {
        let parsed = parse_run(&["com.example.app".to_string()]).unwrap();
        assert!(!parsed.via_emulator);
        assert!(parsed.emulator_dir.is_none());
        assert!(parsed.device_id.is_none());
        assert!(parsed.evidence_dir.is_none());
        assert!(parsed.hdc.is_none());

        for (flag, value) in [
            ("--emulator-dir", "dir"),
            ("--device-id", "127.0.0.1:5555"),
            ("--evidence-dir", "ev"),
            ("--hdc", "/bin/hdc"),
        ] {
            let args: Vec<String> = ["com.example.app", flag, value]
                .iter()
                .map(|arg| arg.to_string())
                .collect();
            let err = parse_run(&args).unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "{flag}: {err}");
            assert!(err.to_string().contains(flag), "{flag}: {err}");
            assert!(err.to_string().contains("--via-emulator"), "{flag}: {err}");
            assert_eq!(err.exit_code(), 2);
        }

        for conflict in [
            "--with-arkui",
            "--with-wm",
            "--with-etsstdlib",
            "--frame-out",
            "--trace-sa",
            "--config-only",
            "--dry-run",
        ] {
            let mut args: Vec<String> = [
                "com.example.app",
                "--via-emulator",
                "--hap",
                "tests/hap/good-both.hap",
            ]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
            args.push(if conflict == "--trace-sa" {
                "--trace-sa=all".to_string()
            } else {
                conflict.to_string()
            });
            if conflict == "--frame-out" {
                args.push("x".to_string());
            }
            let err = parse_run(&args).unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "{conflict}: {err}");
            assert!(
                err.to_string().contains(conflict),
                "{conflict}: {err}"
            );
            assert!(
                err.to_string().contains("--via-emulator"),
                "{conflict}: {err}"
            );
        }

        // --hap is required before any HAP read or hdc call.
        let args: Vec<String> = ["com.example.app", "--via-emulator"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let err = parse_run(&args).unwrap_err();
        assert!(err.to_string().contains("--hap"), "{err}");

        // A bundle/ability that could reach hdc's remote shell is rejected.
        for args in [
            vec![
                "com.example;id".to_string(),
                "--via-emulator".to_string(),
                "--hap".to_string(),
                "tests/hap/good-both.hap".to_string(),
            ],
            vec![
                "com.example.app".to_string(),
                "--via-emulator".to_string(),
                "--hap".to_string(),
                "tests/hap/good-both.hap".to_string(),
                "--ability".to_string(),
                "$(id)".to_string(),
            ],
        ] {
            let err = parse_run(&args).unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "{args:?}: {err}");
            assert_eq!(err.exit_code(), 2);
        }
    }

    /// P6-2A --hilog-tag: absent means the default (resolved in
    /// run_emulator); an explicit value parses; a non-token value is a usage
    /// error naming both flags before any HAP read or hdc call; and the flag
    /// alone requires --via-emulator.
    #[test]
    fn hilog_tag_defaults_is_validated_and_requires_via_emulator() {
        let parsed = parse_run(&["com.example.app".to_string()]).unwrap();
        assert!(parsed.hilog_tag.is_none());

        let args: Vec<String> = [
            "com.example.app",
            "--via-emulator",
            "--hap",
            "tests/hap/good-both.hap",
            "--hilog-tag",
            "HAPSIM_P6",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        assert_eq!(
            parse_run(&args).unwrap().hilog_tag.as_deref(),
            Some("HAPSIM_P6")
        );

        let args: Vec<String> = [
            "com.example.app",
            "--via-emulator",
            "--hap",
            "tests/hap/good-both.hap",
            "--hilog-tag=HAPSIM_O4",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        assert_eq!(
            parse_run(&args).unwrap().hilog_tag.as_deref(),
            Some("HAPSIM_O4")
        );

        for bad in ["", "a b", "a;id", "$(id)", "a\"b", "a'b"] {
            let args: Vec<String> = [
                "com.example.app",
                "--via-emulator",
                "--hap",
                "tests/hap/good-both.hap",
                "--hilog-tag",
                bad,
            ]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
            let err = parse_run(&args).unwrap_err();
            assert!(matches!(err, Error::Usage(_)), "{bad:?}: {err}");
            assert_eq!(err.exit_code(), 2);
            assert!(err.to_string().contains("--hilog-tag"), "{bad:?}: {err}");
            assert!(err.to_string().contains("--via-emulator"), "{bad:?}: {err}");
        }

        let args: Vec<String> = ["com.example.app", "--hilog-tag", "HAPSIM_P6"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        let err = parse_run(&args).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{err}");
        assert_eq!(err.exit_code(), 2);
        assert!(err.to_string().contains("--hilog-tag"), "{err}");
        assert!(err.to_string().contains("--via-emulator"), "{err}");
    }

    /// P6-2C repeated --hap: a list is emulator-only, the list itself parses
    /// in order, and the engine path still accepts exactly one.
    #[test]
    fn repeated_hap_requires_via_emulator_and_keeps_the_order() {
        let args: Vec<String> = [
            "com.example.app",
            "--hap",
            "tests/hap/multi-hsp.hsp",
            "--hap",
            "tests/hap/multi-entry.hap",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        let err = parse_run(&args).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{err}");
        assert_eq!(err.exit_code(), 2);
        assert!(err.to_string().contains("--hap"), "{err}");
        assert!(err.to_string().contains("--via-emulator"), "{err}");

        let mut emulator_args = args.clone();
        emulator_args.insert(1, "--via-emulator".to_string());
        let parsed = parse_run(&emulator_args).unwrap();
        assert_eq!(
            parsed.haps,
            vec![
                PathBuf::from("tests/hap/multi-hsp.hsp"),
                PathBuf::from("tests/hap/multi-entry.hap")
            ]
        );

        let single: Vec<String> = ["com.example.app", "--hap", "tests/hap/good-both.hap"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(parse_run(&single).unwrap().haps.len(), 1);
    }

    /// A role/bundle refusal is a typed `hap-*` document (exit 2) naming the
    /// offending positions, modules and bundles.
    #[test]
    fn package_role_and_bundle_problems_are_typed() {
        use hapsim_run::emulator::{PackageMeta, PackageProblem};
        let metas = vec![
            PackageMeta {
                hap: PathBuf::from("hsp.hsp"),
                bundle: "com.example.app".to_string(),
                module: "library".to_string(),
                module_type: "shared".to_string(),
            },
            PackageMeta {
                hap: PathBuf::from("entry.hap"),
                bundle: "com.example.app".to_string(),
                module: "entry".to_string(),
                module_type: "entry".to_string(),
            },
            PackageMeta {
                hap: PathBuf::from("feature.hap"),
                bundle: "com.example.app".to_string(),
                module: "feature1".to_string(),
                module_type: "feature".to_string(),
            },
        ];

        let err = package_problem(&metas[..1], PackageProblem::NoEntry);
        assert_eq!(err.code(), reason::HAP_PACKAGE_ROLE);
        assert_eq!(err.exit_code(), 2);

        let err = package_problem(&metas, PackageProblem::MultipleEntries { second: 2 });
        assert_eq!(err.code(), reason::HAP_PACKAGE_ROLE);
        assert_eq!(err.exit_code(), 2);
        for needle in ["--hap #2", "entry", "--hap #3", "feature1"] {
            assert!(err.to_string().contains(needle), "{needle}: {err}");
        }

        let mut other = metas[0].clone();
        other.bundle = "com.example.other".to_string();
        let err = package_problem(
            &[other, metas[1].clone()],
            PackageProblem::BundleMismatch {
                first: 0,
                second: 1,
            },
        );
        assert_eq!(err.code(), reason::HAP_BUNDLE_MISMATCH);
        assert_eq!(err.exit_code(), 2);
        for needle in ["com.example.other", "com.example.app", "--hap #1", "--hap #2"] {
            assert!(err.to_string().contains(needle), "{needle}: {err}");
        }
    }

    /// P5-D2 --with-wm: off by default, on sets the switch, and the plan
    /// rejects it without --frame-out (exit 2) rather than ignoring it.
    #[test]
    fn with_wm_parses_and_requires_frame_out() {
        let parsed = parse_run(&["com.example.app".to_string()]).unwrap();
        assert!(!parsed.with_wm);

        let args: Vec<String> = [
            "com.example.app",
            "--with-arkui",
            "--frame-out",
            "out.rgba",
            "--with-wm",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        assert!(parse_run(&args).unwrap().with_wm);

        // The switch itself parses without --frame-out; the plan-level
        // validation (usage error, exit 2) is covered in hapsim-plan.
        let args: Vec<String> = ["com.example.app", "--with-wm"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert!(parse_run(&args).unwrap().with_wm);
    }
}
