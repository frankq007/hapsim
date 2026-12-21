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
            root.to_str().unwrap(),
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
