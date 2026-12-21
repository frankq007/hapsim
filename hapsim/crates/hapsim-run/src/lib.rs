//! Run orchestration.
//!
//! `--config-only` and `--dry-run` stop after writing launcher.conf.  A real
//! run writes the conf, then execs `hapsim_engine` with the plan argv and
//! waits for it, enforcing `--timeout` (exit 124) and forwarding its exit
//! code unchanged.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hapsim_dscore::{Error, Result};
use hapsim_launch::{self, LaunchPaths};
use hapsim_plan::Plan;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventStream {
    Off,
    Stdout,
    Stderr,
}

impl EventStream {
    /// Emit one decoded engine line, terminating it when the engine did not
    /// end it with a newline so the next event (e.g. `HAPSIM-RUN exit`) never
    /// glues onto it.
    fn emit_line(self, text: &str, terminated: bool) {
        if self == EventStream::Off {
            return;
        }
        let mut buf = Vec::with_capacity(text.len() + 1);
        buf.extend_from_slice(text.as_bytes());
        if !terminated {
            buf.push(b'\n');
        }
        match self {
            EventStream::Off => {}
            EventStream::Stdout => {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(&buf);
                let _ = out.flush();
            }
            EventStream::Stderr => {
                let mut err = std::io::stderr().lock();
                let _ = err.write_all(&buf);
                let _ = err.flush();
            }
        }
    }
}

#[derive(Debug)]
pub struct Outcome {
    pub mode: Mode,
    pub plan: Plan,
    pub conf_text: String,
    /// Engine stdout (events), tee'd live and kept whole for the caller.
    pub engine_stdout: String,
    /// Engine exit status (0 for config-only/dry-run).
    pub exit_code: i32,
    /// Which runtime the engine reported (`stub`, `arkvm`, or `none`).
    pub runtime: String,
    /// True only when the engine reported that it actually started the app.
    pub app_started: bool,
}

pub fn execute(
    plan: Plan,
    paths: &LaunchPaths,
    mode: Mode,
    events: EventStream,
) -> Result<Outcome> {
    if mode == Mode::Launch {
        // Fail fast on an obviously live instance.  The authoritative lock and
        // the --fresh reset both live in the engine, after flock.
        if instance_alive(&plan.instance_dir()) {
            return Err(Error::config(format!(
                "instance '{}' is already running",
                plan.instance
            )));
        }
    }
    let conf_text = hapsim_launch::generate(&plan, paths)?;
    let (exit_code, engine_stdout) = match mode {
        Mode::ConfigOnly | Mode::DryRun => (0, String::new()),
        Mode::Launch => run_engine(&plan, paths, events)?,
    };
    let (runtime, app_started) = match mode {
        Mode::Launch => detect_runtime(&engine_stdout),
        Mode::ConfigOnly | Mode::DryRun => ("none".to_string(), false),
    };
    Ok(Outcome {
        mode,
        plan,
        conf_text,
        engine_stdout,
        exit_code,
        runtime,
        app_started,
    })
}

/// Read `runtime=` and `appStarted=` from the engine's final event.  Defaults
/// keep the JSON explicit even for an engine that printed no event at all.
fn detect_runtime(engine_stdout: &str) -> (String, bool) {
    let mut runtime = "unknown".to_string();
    let mut app_started = false;
    for token in engine_stdout.split_whitespace() {
        if let Some(value) = token.strip_prefix("runtime=") {
            runtime = value.to_string();
        } else if let Some(value) = token.strip_prefix("appStarted=") {
            app_started = value == "true";
        }
    }
    (runtime, app_started)
}

/// Run the engine, teeing its stdout lines to `events` as they arrive while
/// accumulating the whole text.  stderr stays inherited on purpose.
fn run_engine(
    plan: &Plan,
    paths: &LaunchPaths,
    events: EventStream,
) -> Result<(i32, String)> {
    let engine = paths.engine_binary();
    if !engine.is_file() {
        return Err(Error::config(format!(
            "engine not found: {} (build native/engine/build.sh, or pass --engine)",
            engine.display()
        )));
    }
    let mut command = Command::new(&engine);
    command.arg(&plan.launcher_conf);
    command.args(plan.engine_args());
    command.stdout(Stdio::piped());
    let mut child = command.spawn().map_err(|e| Error::io(&engine, e))?;

    // Read the pipe line-by-line in a thread: events stream out as the engine
    // produces them, and a full pipe can never deadlock the timeout loop.
    // A channel (not join) keeps a grandchild that inherited the pipe from
    // blocking the CLI after a timeout kill.
    let (tx, rx) = std::sync::mpsc::channel();
    let has_pipe = child.stdout.take().map_or(false, |pipe| {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(pipe);
            let mut full = String::new();
            let mut raw = Vec::new();
            loop {
                raw.clear();
                // Read bytes, never a String: one invalid byte must not end
                // the stream.  `\n` never appears inside a multibyte UTF-8
                // sequence, so per-line lossy decoding is safe.
                match reader.read_until(b'\n', &mut raw) {
                    Ok(0) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&raw);
                        full.push_str(&text);
                        events.emit_line(&text, raw.ends_with(b"\n"));
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(full);
        });
        true
    });

    let (code, timed_out) = match plan.timeout_ms {
        None => {
            let status = child.wait().map_err(|e| Error::io(&engine, e))?;
            (exit_code(status), false)
        }
        // A huge --timeout must never overflow the deadline; if it cannot be
        // represented, fall back to waiting without a watchdog.
        Some(ms) => match Instant::now().checked_add(Duration::from_millis(ms.max(1))) {
            None => {
                let status = child.wait().map_err(|e| Error::io(&engine, e))?;
                (exit_code(status), false)
            }
            Some(deadline) => loop {
                if let Some(status) = child.try_wait().map_err(|e| Error::io(&engine, e))? {
                    break (exit_code(status), false);
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (124, true);
                }
                std::thread::sleep(Duration::from_millis(20));
            },
        },
    };
    let wait = if timed_out {
        Duration::from_millis(500)
    } else {
        Duration::from_secs(5)
    };
    let stdout = if has_pipe {
        rx.recv_timeout(wait).unwrap_or_default()
    } else {
        String::new()
    };
    Ok((code, stdout))
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

/// True when an engine for this instance looks alive.
pub fn instance_alive(dir: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(dir.join("control.sock")).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hapsim_plan::{AudioBackend, Options, Renderer};
    use std::os::unix::fs::PermissionsExt;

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
            anr_timeout_ms: 5000,
            renderer: Renderer::Auto,
            audio: AudioBackend::Null,
            timeout_ms: None,
            data_root: root.to_path_buf(),
            want: Vec::new(),
        }
        .plan()
        .unwrap()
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

    #[test]
    fn config_only_writes_a_readable_conf() {
        let root = std::env::temp_dir().join(format!("hapsim-run-{}", std::process::id()));
        let outcome =
            execute(plan(&root), &paths(None), Mode::ConfigOnly, EventStream::Off).unwrap();
        assert!(outcome.conf_text.contains("var.H"));
        assert!(outcome.plan.launcher_conf.is_file());
        assert_eq!(outcome.exit_code, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_engine_is_a_config_error() {
        let root = std::env::temp_dir().join(format!("hapsim-run2-{}", std::process::id()));
        let err =
            execute(plan(&root), &paths(None), Mode::Launch, EventStream::Off).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert_eq!(err.exit_code(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn forwards_the_engine_exit_code() {
        let root = std::env::temp_dir().join(format!("hapsim-run3-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(&root, "engine7", "exit 7");
        let outcome =
            execute(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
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
            execute(plan, &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 124);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keeps_events_after_invalid_utf8() {
        let root = std::env::temp_dir().join(format!("hapsim-run5-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(&root, "engine-utf8", r"printf 'BEFORE\nX\377Y\nAFTER\n'");
        let outcome =
            execute(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert!(outcome.engine_stdout.contains("BEFORE"));
        assert!(outcome.engine_stdout.contains("AFTER"));
        assert!(outcome.engine_stdout.contains('\u{FFFD}'));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fresh_reset_is_left_to_the_engine() {
        let root = std::env::temp_dir().join(format!("hapsim-run6-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let marker = root.join("run/p1-run/data/app/marker");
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
            execute(plan, &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 0);
        assert!(marker.is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reports_runtime_and_app_started_from_events() {
        let root = std::env::temp_dir().join(format!("hapsim-run7-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let engine = script(
            &root,
            "engine-runtime",
            r"printf 'HAPSIM-ENGINE-READY runtime=stub appStarted=false\n'; exit 2",
        );
        let outcome =
            execute(plan(&root), &paths(Some(engine)), Mode::Launch, EventStream::Off).unwrap();
        assert_eq!(outcome.exit_code, 2);
        assert_eq!(outcome.runtime, "stub");
        assert!(!outcome.app_started);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
