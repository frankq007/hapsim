//! Black-box checks for the CLI's run contract: the live event tee under a
//! flood, the successful-run `failureReason`/exit-event consistency, and an
//! absurd --timeout never becoming "no timeout".

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hapsim-cli-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(root: &Path, engine: &Path, extra: &[&str]) -> Run {
    // Fixtures stay beside the data root: a root carrying an engine script or
    // host/sysroot is (correctly) not dedicated.
    run_with_data(root, &root.join("data"), engine, extra)
}

fn run_with_data(root: &Path, data_root: &Path, engine: &Path, extra: &[&str]) -> Run {
    let host = root.join("host");
    let sysroot = root.join("sysroot");
    std::fs::create_dir_all(&host).unwrap();
    std::fs::create_dir_all(&sysroot).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_hapsim"))
        .args([
            "run",
            "com.example.app",
            "--headless",
            "--instance",
            "it",
            "--data-root",
            data_root.to_str().unwrap(),
            "--host",
            host.to_str().unwrap(),
            "--sysroot",
            sysroot.to_str().unwrap(),
            "--engine",
            engine.to_str().unwrap(),
        ])
        .args(extra)
        .output()
        .unwrap();
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[test]
fn flood_keeps_terminal_and_exit_events_on_their_own_lines() {
    let root = temp_dir("flood");
    let engine = script(
        &root,
        "engine-flood",
        r"yes '0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz' | head -n 130000
printf 'status runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub\n' >&3
printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub\n'
exit 2",
    );
    // --json sends the live event tee to stderr, exactly where an agent reads
    // the terminal event and the CLI's own exit event.
    let run = run(&root, &engine, &["--json"]);
    assert_eq!(run.code, 2);
    let lines: Vec<&str> = run.stderr.lines().collect();
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("HAPSIM-ENGINE-START-FAILED")
                && line.ends_with("reason=runtime-stub")),
        "the terminal event is not a line of its own (stderr {} bytes)",
        run.stderr.len()
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("HAPSIM-RUN exit status=2")),
        "the exit event is not a line of its own (stderr {} bytes)",
        run.stderr.len()
    );
    assert!(
        !run.stderr.contains("cap=8388608HAPSIM"),
        "a truncation note glued onto the next event"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("HAPSIM-EVENT-TRUNCATED")
                && line.contains("limit=total cap=8388608")),
        "the total-cap note is missing from the tee"
    );
    assert!(
        run.stdout.contains("\"failureReason\": \"runtime-stub\""),
        "the run document lost the fd-3 failure reason ({} bytes)",
        run.stdout.len()
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn successful_run_omits_failure_reason_from_json_and_exit_event() {
    let root = temp_dir("ok");
    let engine = script(
        &root,
        "engine-ok",
        r"printf 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok\n' >&3
printf 'HAPSIM-ENGINE-READY runtime=arkvm appStarted=false bootstrapOnly=true\n'
exit 0",
    );
    let run = run(&root, &engine, &["--json"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("\"failureReason\": null"),
        "a successful run must not report failureReason: {}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("\"ok\""),
        "the internal ok token leaked into the JSON document: {}",
        run.stdout
    );
    let exit_line = run
        .stderr
        .lines()
        .find(|line| line.starts_with("HAPSIM-RUN exit "))
        .unwrap_or_else(|| panic!("no exit event on stderr:\n{}", run.stderr));
    assert!(
        !exit_line.contains("reason="),
        "the exit event still reports the internal ok token: {exit_line}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn unverified_bootstrap_is_reported_even_at_exit_zero() {
    // A degraded engine (optional pending symbol missing) exits 0 but must not
    // claim success.  The CLI keeps the exit code verbatim and surfaces the
    // reason so an agent reading the document sees the degradation.  Exit 0
    // therefore does not mean the bootstrap succeeded.
    let root = temp_dir("unverified");
    let engine = script(
        &root,
        "engine-unverified",
        r"printf 'HAPSIM-ENGINE-READY runtime=arkvm appStarted=false bootstrapOnly=true\n'
printf 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-unverified\n' >&3
exit 0",
    );
    let run = run(&root, &engine, &["--json"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("\"exitCode\": 0"),
        "the document lost the exit code: {}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("\"failureReason\": \"bootstrap-unverified\""),
        "the degradation did not reach failureReason: {}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("\"failureReason\": null"),
        "a degraded bootstrap was reported as a clean run: {}",
        run.stdout
    );
    assert!(
        run.stderr
            .lines()
            .any(|line| line.starts_with("HAPSIM-RUN exit ")
                && line.contains("status=0")
                && line.contains("reason=bootstrap-unverified")),
        "the exit event lost the degradation reason:\n{}",
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

const FRESH_PARTIAL_STATUS: &str = "status runtime=none appStarted=false bootstrapOnly=false \
     reason=fresh-partial freshDeleted=data/app,data/storage freshRemaining=cache \
     freshDetail=cache:permission-denied";

#[test]
fn fresh_partial_is_a_json_error_document_with_both_lists() {
    let root = temp_dir("fresh-partial");
    let engine = script(
        &root,
        "engine-fresh-partial",
        &format!(
            "printf '{FRESH_PARTIAL_STATUS}\\n' >&3\n\
             printf 'HAPSIM-ENGINE-START-FAILED runtime=none appStarted=false \
             bootstrapOnly=false reason=fresh-partial\\n'\n\
             exit 2"
        ),
    );
    let run = run(&root, &engine, &["--json", "--fresh"]);
    assert_eq!(run.code, 2, "stderr:\n{}\nstdout:\n{}", run.stderr, run.stdout);
    // Exactly one document, in the documented error shape -- not the run
    // document with a failureReason.
    let doc = hapsim_profile::json::parse(&run.stdout)
        .unwrap_or_else(|err| panic!("stdout is not one JSON document ({err}): {}", run.stdout));
    assert!(doc.get("mode").is_none(), "the run document leaked: {}", run.stdout);
    let error = doc.get("error").expect("no error object");
    assert_eq!(error.get("code").unwrap().as_str(), Some("fresh-partial"));
    assert_eq!(error.get("reason").unwrap().as_str(), Some("fresh-partial"));
    let strings = |value: &hapsim_profile::json::Json| -> Vec<String> {
        value
            .as_arr()
            .expect("not an array")
            .iter()
            .map(|item| item.as_str().expect("not a string").to_string())
            .collect()
    };
    assert_eq!(strings(error.get("deleted").unwrap()), ["data/app", "data/storage"]);
    assert_eq!(strings(error.get("remaining").unwrap()), ["cache"]);
    assert!(
        error
            .get("message")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("cache: permission-denied"),
        "the errno detail is missing from the message: {}",
        run.stdout
    );
    // Human text names both halves; the exit event still carries the reason.
    assert!(
        run.stderr.contains(
            "hapsim: fresh reset incomplete: deleted [data/app,data/storage] remaining [cache]"
        ),
        "stderr:\n{}",
        run.stderr
    );
    assert!(
        run.stderr
            .lines()
            .any(|line| line.starts_with("HAPSIM-RUN exit status=2")
                && line.contains("reason=fresh-partial")),
        "the exit event lost the reason:\n{}",
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn fresh_partial_text_mode_lists_deleted_and_remaining() {
    let root = temp_dir("fresh-partial-text");
    let engine = script(
        &root,
        "engine-fresh-partial-text",
        &format!("printf '{FRESH_PARTIAL_STATUS}\\n' >&3\nexit 2"),
    );
    let run = run(&root, &engine, &["--fresh"]);
    assert_eq!(run.code, 2, "stderr:\n{}", run.stderr);
    assert!(
        run.stdout
            .lines()
            .any(|line| line.starts_with("HAPSIM-RUN exit status=2")
                && line.contains("reason=fresh-partial")),
        "stdout:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains(
            "hapsim: fresh reset incomplete: deleted [data/app,data/storage] remaining [cache]"
        ),
        "stderr:\n{}",
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn successful_fresh_run_has_no_fresh_partial_marker() {
    let root = temp_dir("fresh-ok");
    let engine = script(
        &root,
        "engine-fresh-ok",
        r"printf 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok\n' >&3
exit 0",
    );
    let run = run(&root, &engine, &["--json", "--fresh"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("\"exitCode\": 0"),
        "the reset changed the success document: {}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("fresh-partial") && !run.stderr.contains("fresh-partial"),
        "a successful reset reported a partial failure:\nstdout {}\nstderr {}",
        run.stdout,
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn real_failure_keeps_its_failure_reason() {
    let root = temp_dir("abc");
    let engine = script(
        &root,
        "engine-abc",
        r"printf 'status runtime=arkvm appStarted=false bootstrapOnly=false reason=abc-missing\n' >&3
printf 'HAPSIM-ENGINE-START-FAILED runtime=arkvm appStarted=false bootstrapOnly=false reason=abc-missing\n'
exit 2",
    );
    let run = run(&root, &engine, &["--json"]);
    assert_eq!(run.code, 2);
    assert!(
        run.stdout.contains("\"failureReason\": \"abc-missing\""),
        "failureReason lost a real failure: {}",
        run.stdout
    );
    assert!(
        run.stderr
            .lines()
            .any(|line| line.starts_with("HAPSIM-RUN exit ") && line.contains("reason=abc-missing")),
        "the exit event lost the failure reason:\n{}",
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn absurd_timeout_is_rejected_instead_of_disabling_the_watchdog() {
    let root = temp_dir("timeout");
    let engine = script(&root, "engine-sleep", "sleep 5");
    let run = run(&root, &engine, &["--timeout", "1e300"]);
    assert_eq!(
        run.code, 2,
        "an absurd timeout must be a usage error, not exit {} (stderr:\n{})",
        run.code, run.stderr
    );
    assert!(
        run.stderr.contains("too large"),
        "the error does not explain the timeout bound: {}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("HAPSIM-RUN exit"),
        "the run started despite an invalid timeout:\n{}",
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn with_wm_without_frame_out_is_a_usage_error_before_the_run() {
    let root = temp_dir("wm-usage");
    let engine = script(&root, "engine-marker", "true");
    let result = run(&root, &engine, &["--with-wm"]);
    assert_eq!(result.code, 2, "stderr:\n{}", result.stderr);
    assert!(
        result.stderr.contains("--frame-out"),
        "the error does not name the missing flag: {}",
        result.stderr
    );
    assert!(
        !result.stderr.contains("HAPSIM-RUN exit"),
        "the run started despite an invalid switch:\n{}",
        result.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn with_wm_writes_wm_on_only_when_switched_on() {
    let root = temp_dir("wm-conf");
    let engine = script(&root, "engine-marker", "true");
    let data_root = root.join("data");
    let conf = data_root.join("run/it/launcher.conf");

    // D1 conf: --frame-out without --with-wm carries no wm_on key.
    let d1_run = run(
        &root,
        &engine,
        &["--with-arkui", "--frame-out", "out.rgba", "--config-only"],
    );
    assert_eq!(d1_run.code, 0, "stderr:\n{}", d1_run.stderr);
    let d1 = std::fs::read_to_string(&conf).unwrap();
    assert!(d1.contains("frame_out"), "conf:\n{d1}");
    assert!(!d1.contains("wm_on"), "D1 conf leaked wm_on:\n{d1}");

    // On: the same run plus --with-wm differs by exactly the one key.
    let wm_run = run(
        &root,
        &engine,
        &[
            "--with-arkui",
            "--frame-out",
            "out.rgba",
            "--with-wm",
            "--config-only",
        ],
    );
    assert_eq!(wm_run.code, 0, "stderr:\n{}", wm_run.stderr);
    let wm = std::fs::read_to_string(&conf).unwrap();
    assert!(wm.contains("wm_on         = 1"), "conf:\n{wm}");
    let expected = d1.replace(
        "main_module   = com.hapsim.Bootstrap",
        "wm_on         = 1\nmain_module   = com.hapsim.Bootstrap",
    );
    assert_eq!(wm, expected, "wm conf is not the D1 conf plus wm_on");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn contradictory_event_status_warns_once_without_fd3() {    // No fd 3 line at all: the status comes from the HAPSIM-ENGINE- event
    // fallback, which must normalize the contradiction AND warn exactly once,
    // just like the fd-3 path does.
    let root = temp_dir("contradiction-events");
    let engine = script(
        &root,
        "engine-contradiction-events",
        r"printf 'HAPSIM-ENGINE-READY runtime=arkvm appStarted=true bootstrapOnly=true\n'
exit 0",
    );
    let run = run(&root, &engine, &["--json"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("\"runtime\": \"unknown\""),
        "the contradictory event status was not normalized: {}",
        run.stdout
    );
    assert!(
        run.stdout.contains("\"appStarted\": false"),
        "appStarted was not normalized: {}",
        run.stdout
    );
    assert!(
        run.stdout.contains("\"bootstrapOnly\": false"),
        "bootstrapOnly was not normalized: {}",
        run.stdout
    );
    assert_eq!(
        run.stderr.matches("HAPSIM-WARN status-contradictory").count(),
        1,
        "expected exactly one status-contradictory warning on stderr:\n{}",
        run.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn timeout_kill_omits_the_internal_ok_reason() {
    // The engine reports reason=ok, then hangs and is killed by the timeout.
    // The internal success token must not surface as a failure reason: the
    // 124 exit code is the failure signal.
    let root = temp_dir("timeout-ok");
    let engine = script(
        &root,
        "engine-ok-sleep",
        r"printf 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok\n' >&3
sleep 5",
    );
    let run = run(&root, &engine, &["--json", "--timeout", "0.5"]);
    assert_eq!(run.code, 124, "stderr:\n{}", run.stderr);
    assert!(
        run.stdout.contains("\"exitCode\": 124"),
        "the document lost the timeout exit code: {}",
        run.stdout
    );
    assert!(
        run.stdout.contains("\"failureReason\": null"),
        "the internal ok token surfaced as a failureReason: {}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("\"failureReason\": \"ok\""),
        "the internal ok token leaked into the document: {}",
        run.stdout
    );
    let exit_line = run
        .stderr
        .lines()
        .find(|line| line.starts_with("HAPSIM-RUN exit "))
        .unwrap_or_else(|| panic!("no exit event on stderr:\n{}", run.stderr));
    assert!(
        exit_line.contains("status=124"),
        "the exit event is not the timeout exit: {exit_line}"
    );
    assert!(
        !exit_line.contains("reason="),
        "the exit event still reports the internal ok token: {exit_line}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// The exact text the tee must emit as a complete line once the 8 MiB capture
/// fills.  A bare `contains` check cannot see a note glued onto the following
/// engine line, because the flood lines do not start with `HAPSIM`.
const TOTAL_NOTE: &str = "HAPSIM-EVENT-TRUNCATED stream=stdout limit=total cap=8388608";

/// The exact text the tee must emit as a complete line when one event line
/// passes the 64 KiB line cap.
const LINE_NOTE: &str = "HAPSIM-EVENT-TRUNCATED stream=stdout limit=line cap=65536";

/// A truncation note must arrive as exactly `note`, on its own line, on both
/// observation surfaces: `--json` tees events to stderr, a plain run tees
/// them to stdout.  A note whose terminating newline is dropped glues onto
/// the bytes emitted after it and no longer compares equal.
fn assert_note_is_a_whole_line(root: &Path, engine: &Path, note: &str) {
    for (label, extra, stderr) in [("stderr", vec!["--json"], true), ("stdout", vec![], false)] {
        let run = run(root, engine, &extra);
        assert_eq!(run.code, 2, "{label} run failed:\n{}", run.stderr);
        let text = if stderr { &run.stderr } else { &run.stdout };
        let notes: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("HAPSIM-EVENT-TRUNCATED"))
            .collect();
        assert!(
            notes.iter().any(|line| *line == note),
            "the {label} stream has no whole `{note}` line: {notes:?}"
        );
        for line in &notes {
            assert_eq!(
                *line, note,
                "the {label} truncation note is glued onto following bytes: {line:?}"
            );
        }
    }
}

#[test]
fn truncation_note_is_a_whole_line_on_stdout_and_stderr() {
    let root = temp_dir("truncation-lines");
    let engine = script(
        &root,
        "engine-flood",
        r"yes '0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz' | head -n 130000
printf 'status runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub\n' >&3
exit 2",
    );
    assert_note_is_a_whole_line(&root, &engine, TOTAL_NOTE);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn line_cap_note_is_a_whole_line_on_stdout_and_stderr() {
    // One 100000-byte physical line: the reader keeps 64 KiB and discards the
    // rest of that line, so the line-cap note fires exactly once.  A note
    // emitted without its newline would glue onto the truncated line.
    let root = temp_dir("line-cap");
    let engine = script(
        &root,
        "engine-line-cap",
        r"head -c 100000 /dev/zero | tr '\0' a
printf '\n'
printf 'status runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub\n' >&3
exit 2",
    );
    assert_note_is_a_whole_line(&root, &engine, LINE_NOTE);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn total_cap_note_is_a_whole_line_at_the_exact_boundary() {
    // 8192 lines of 1023 bytes + newline are exactly the 8 MiB total cap, so
    // `total` lands on a line boundary and the next event is the first one to
    // see `total >= cap` at the top of the loop.  That is the only path where
    // the top-of-loop total note fires; a note without its newline would glue
    // onto the following HAPSIM-ENGINE-READY line.
    let root = temp_dir("total-cap-boundary");
    let engine = script(
        &root,
        "engine-total-boundary",
        r#"line=$(head -c 1023 /dev/zero | tr '\0' a)
yes "$line" | head -n 8192
printf 'HAPSIM-ENGINE-READY runtime=stub appStarted=false bootstrapOnly=false\n'
printf 'status runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub\n' >&3
exit 2"#,
    );
    assert_note_is_a_whole_line(&root, &engine, TOTAL_NOTE);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn bootstrap_failure_exit_one_is_forwarded_verbatim() {
    // launcher.c returns 1 when bootstrap raises an uncaught exception, but
    // the host build never reaches that path.  A fake engine stands in: the
    // CLI must forward exit 1, keep the reason, and report runtime=arkvm
    // instead of renumbering the child's exit code.
    let root = temp_dir("exit-one");
    let engine = script(
        &root,
        "engine-bootstrap-failed",
        r"printf 'HAPSIM-ENGINE-START-FAILED runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-failed\n'
printf 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-failed\n' >&3
exit 1",
    );
    let json = run(&root, &engine, &["--json"]);
    assert_eq!(
        json.code, 1,
        "exit 1 was renumbered to {} (stderr:\n{})",
        json.code, json.stderr
    );
    assert!(
        json.stdout.contains("\"exitCode\": 1"),
        "the document lost the exit code: {}",
        json.stdout
    );
    assert!(
        json.stdout
            .contains("\"failureReason\": \"bootstrap-failed\""),
        "the document lost the bootstrap-failed reason: {}",
        json.stdout
    );
    assert!(
        json.stdout.contains("\"runtime\": \"arkvm\""),
        "the document lost the runtime: {}",
        json.stdout
    );
    let exit_line = json
        .stderr
        .lines()
        .find(|line| line.starts_with("HAPSIM-RUN exit "))
        .unwrap_or_else(|| panic!("no exit event on stderr:\n{}", json.stderr));
    assert!(
        exit_line.starts_with("HAPSIM-RUN exit status=1 "),
        "the exit event did not forward exit 1: {exit_line}"
    );
    assert!(
        exit_line
            .contains("runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-failed"),
        "the exit event lost the bootstrap-failed verdict: {exit_line}"
    );

    // The non --json surface tees the engine event and the exit event to
    // stdout; both must still be whole lines with the same verdict.
    let plain = run(&root, &engine, &[]);
    assert_eq!(plain.code, 1, "plain run failed:\n{}", plain.stderr);
    assert!(
        plain.stdout.lines().any(|line| line
            == "HAPSIM-ENGINE-START-FAILED runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-failed"),
        "the START-FAILED event was not forwarded on stdout:\n{}",
        plain.stdout
    );
    assert_eq!(
        plain
            .stdout
            .lines()
            .filter(|line| line.starts_with("HAPSIM-RUN exit "))
            .count(),
        1,
        "expected exactly one exit event:\n{}",
        plain.stdout
    );
    let plain_exit = plain
        .stdout
        .lines()
        .find(|line| line.starts_with("HAPSIM-RUN exit "))
        .unwrap_or_else(|| panic!("no exit event on stdout:\n{}", plain.stdout));
    assert!(
        plain_exit.starts_with("HAPSIM-RUN exit status=1 "),
        "the plain exit event did not forward exit 1: {plain_exit}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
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
fn missing_data_root_is_created_private_and_used() {
    let root = temp_dir("data-missing");
    let engine = script(&root, "engine-noop", "exit 0");
    let data = root.join("data");
    assert!(!data.exists(), "the data root must start missing");
    let run = run_with_data(&root, &data, &engine, &["--config-only"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert!(
        data.join("run/it/launcher.conf").is_file(),
        "the created root was not used: {}",
        run.stdout
    );
    assert_eq!(mode(&data), 0o700, "a created data root must be 0700");
    assert_eq!(mode(&data.join("run")), 0o700, "run/ must be 0700");
    assert_eq!(mode(&data.join("run/it")), 0o700, "the instance dir must be 0700");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn existing_empty_data_root_is_accepted_without_chmod() {
    let root = temp_dir("data-empty");
    let engine = script(&root, "engine-noop", "exit 0");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    set_mode(&data, 0o755);
    let run = run_with_data(&root, &data, &engine, &["--config-only"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert!(data.join("run/it/launcher.conf").is_file());
    assert_eq!(mode(&data), 0o755, "an existing empty root must not be chmodded");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn existing_layout_is_accepted_and_modes_are_preserved() {
    let root = temp_dir("data-layout");
    let engine = script(&root, "engine-noop", "exit 0");
    let data = root.join("data");
    let first = run_with_data(&root, &data, &engine, &["--config-only"]);
    assert_eq!(first.code, 0, "stderr:\n{}", first.stderr);
    set_mode(&data, 0o751);
    set_mode(&data.join("run"), 0o750);
    let run = run_with_data(&root, &data, &engine, &["--config-only"]);
    assert_eq!(run.code, 0, "stderr:\n{}", run.stderr);
    assert_eq!(mode(&data), 0o751, "the data root mode changed");
    assert_eq!(mode(&data.join("run")), 0o750, "the run/ mode changed");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn foreign_data_root_is_rejected_json_without_side_effects() {
    let root = temp_dir("data-foreign");
    let engine = script(&root, "engine-noop", "exit 0");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("notes.txt"), "user notes\n").unwrap();
    set_mode(&data, 0o751);
    let before_entries = entries(&data);
    let before_mode = mode(&data);
    let before_mtime = std::fs::metadata(&data).unwrap().modified().unwrap();

    let run = run_with_data(&root, &data, &engine, &["--config-only", "--json"]);
    assert_eq!(run.code, 2, "stderr:\n{}\nstdout:\n{}", run.stderr, run.stdout);
    assert!(
        run.stdout
            .contains("\"code\": \"data-root-not-dedicated\""),
        "the error code is missing: {}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("\"reason\": \"data-root-not-dedicated\""),
        "the error reason is missing: {}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains(&format!("\"path\": \"{}\"", data.display())),
        "the offending path is missing: {}",
        run.stdout
    );
    assert!(run.stderr.starts_with("hapsim: "), "no human error: {}", run.stderr);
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
    let root = temp_dir("data-link");
    let engine = script(&root, "engine-noop", "exit 0");
    let target = root.join("target");
    std::fs::create_dir_all(&target).unwrap();
    set_mode(&target, 0o755);
    let data = root.join("data");
    std::os::unix::fs::symlink(&target, &data).unwrap();
    let before_mtime = std::fs::metadata(&target).unwrap().modified().unwrap();

    let run = run_with_data(&root, &data, &engine, &["--config-only", "--json"]);
    assert_eq!(run.code, 2, "stderr:\n{}\nstdout:\n{}", run.stderr, run.stdout);
    assert!(
        run.stdout
            .contains("\"reason\": \"data-root-not-dedicated\""),
        "the error reason is missing: {}",
        run.stdout
    );
    assert_eq!(entries(&target), Vec::<String>::new(), "the link was followed");
    assert_eq!(mode(&target), 0o755, "the target was chmodded");
    assert_eq!(
        std::fs::metadata(&target).unwrap().modified().unwrap(),
        before_mtime,
        "the target was touched"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// The shim switch is validated before the data root is created, so a typo
/// cannot leave a half-prepared instance behind.
#[test]
fn invalid_shim_mode_is_rejected_before_side_effects() {
    let root = temp_dir("shim-mode");
    let host = root.join("host");
    let sysroot = root.join("sysroot");
    let data = root.join("data");
    std::fs::create_dir_all(&host).unwrap();
    std::fs::create_dir_all(&sysroot).unwrap();
    let engine = script(&root, "engine-noop", "exit 0");
    let output = Command::new(env!("CARGO_BIN_EXE_hapsim"))
        .args([
            "run",
            "com.example.app",
            "--headless",
            "--instance",
            "it",
            "--data-root",
            data.to_str().unwrap(),
            "--host",
            host.to_str().unwrap(),
            "--sysroot",
            sysroot.to_str().unwrap(),
            "--engine",
            engine.to_str().unwrap(),
            "--config-only",
        ])
        .env("HAPSIM_SHIM_MODE", "append")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("not one of: prepend, off"),
        "the switch error is missing: {stderr}"
    );
    assert!(!data.exists(), "a rejected switch created the data root");
    std::fs::remove_dir_all(&root).unwrap();
}

/// A non-UTF-8 argv used to abort with a Rust panic (`std::env::args()`
/// unwraps internally).  It must be a typed usage error (exit 2) instead, and
/// it must happen before anything touches the data root.
#[test]
fn non_utf8_argv_is_a_usage_error_not_a_panic() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let root = temp_dir("non-utf8");
    let data = root.join("data");
    let bad = OsString::from_vec(b"com.example.\xff".to_vec());
    let output = Command::new(env!("CARGO_BIN_EXE_hapsim"))
        .arg("run")
        .arg(bad)
        .args(["--config-only", "--data-root", data.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "a non-UTF-8 argv must be a usage error, stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("not valid UTF-8"),
        "the typed error is missing: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "the CLI panicked on a non-UTF-8 argv: {stderr}"
    );
    assert!(!data.exists(), "a rejected argv created the data root");
    std::fs::remove_dir_all(&root).unwrap();
}

/// P6-F: an argv element over 64 KiB is a usage error before any profile, HAP,
/// data-root or hdc work; exactly the limit is not rejected for its length.
#[test]
fn overlong_argv_is_a_usage_error_before_the_run() {
    let root = temp_dir("argv-limit");
    let engine = script(&root, "engine-marker", "true");
    let at = "p".repeat(64 * 1024);
    let over = "p".repeat(64 * 1024 + 1);

    let accepted_for_length = run(&root, &engine, &["--profile", &at]);
    assert!(
        !accepted_for_length.stderr.contains("argument is too long"),
        "the exact limit was rejected for its length:\n{}",
        accepted_for_length.stderr
    );

    let rejected = run(&root, &engine, &["--profile", &over]);
    assert_eq!(rejected.code, 2, "stderr:\n{}", rejected.stderr);
    assert!(
        rejected.stderr.contains("argument is too long"),
        "the length error is missing:\n{}",
        rejected.stderr
    );
    assert!(
        !rejected.stderr.contains("HAPSIM-RUN exit"),
        "the run started despite an oversized argument:\n{}",
        rejected.stderr
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// P6-F: an oversized argv under `--json` keeps the one-document contract;
/// the limit is checked before the data root is touched.
#[test]
fn overlong_argv_with_json_is_one_error_document() {
    let root = temp_dir("argv-limit-json");
    let data = root.join("data");
    let over = "p".repeat(64 * 1024 + 1);
    let output = Command::new(env!("CARGO_BIN_EXE_hapsim"))
        .args(["run", "com.example.app", "--json"])
        .args(["--profile", &over])
        .args(["--config-only", "--data-root", data.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let doc = hapsim_profile::json::parse(&stdout)
        .unwrap_or_else(|err| panic!("stdout is not one JSON document ({err}): {stdout}"));
    let error = doc.get("error").expect("no error object");
    assert_eq!(error.get("code").unwrap().as_str(), Some("usage"));
    assert!(
        error
            .get("message")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("argument is too long"),
        "the JSON message lost the limit token: {stdout}"
    );
    assert!(!data.exists(), "a rejected argv created the data root");
    std::fs::remove_dir_all(&root).unwrap();
}
