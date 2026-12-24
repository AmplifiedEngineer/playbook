// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The collector daemon end to end: which playbook commands and hooks start
//! it, and the done bars D1, D2, D3, D5 and D6 of the collector daemon plan.
//! Every test runs the real binary in a scratch HOME, and every test that can
//! start a collector holds a `Daemon` guard that kills it.

#[path = "support/collector_guard.rs"]
mod collector_guard;
#[path = "support/isolated.rs"]
mod isolated;

use collector_guard::{kill_all, within};
use playbook::cc::telemetry::TEST_SPAWN_VAR;
use playbook::usage::daemon::{lock_path, lock_state, stamp_path, LockState, TEST_HANG_VAR};
use playbook::usage::run::Paths;
use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TOKEN: &str = "test-token";
/// How long a collector the test or a command started may take to come up.
const UP_BOUND: Duration = Duration::from_secs(30);
const SESSION_START: &[u8] = br#"{"session_id":"s1","source":"startup"}"#;
const PROMPT: &[u8] =
    br#"{"session_id":"s1","prompt":"hello","hook_event_name":"UserPromptSubmit"}"#;

fn pid_alive(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
}

/// Sets a test-only variable on `cmd`. A release build never reads one, so a
/// test that needs it would pass for the wrong reason: fail loudly instead.
fn test_var(cmd: &mut Command, name: &str, value: &str) {
    if !cfg!(debug_assertions) {
        panic!("{name} is read only by debug builds; run these tests in the debug profile");
    }
    cmd.env(name, value);
}

/// A scratch home where telemetry is set up for the playbook collector: a
/// recorded port and token, and user settings that point at them.
struct Home {
    home: PathBuf,
    port: u16,
}

impl Home {
    fn new() -> Home {
        Home::with_state(|port| format!(r#"{{"pid":0,"port":{port},"token":"{TOKEN}"}}"#))
    }

    /// A home whose `collector.json` is `state(port)`.
    fn with_state(state: impl Fn(u16) -> String) -> Home {
        let home = Home::bare();
        let data = home.data();
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("collector.json"), state(home.port)).unwrap();
        home.point_settings_here();
        home
    }

    /// A scratch home with a free port picked and nothing written.
    fn bare() -> Home {
        // A port free now: the shared default would make parallel tests
        // fight over one port. Nothing holds it, so a clash stays possible
        // but rare.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        Home {
            home: isolated::fresh_home(),
            port,
        }
    }

    fn point_settings_here(&self) {
        fs::create_dir_all(self.home.join(".claude")).unwrap();
        fs::write(
            self.home.join(".claude/settings.json"),
            format!(
                r#"{{"env":{{"CLAUDE_CODE_ENABLE_TELEMETRY":"1","OTEL_EXPORTER_OTLP_ENDPOINT":"http://127.0.0.1:{}"}}}}"#,
                self.port
            ),
        )
        .unwrap();
    }

    fn data(&self) -> PathBuf {
        self.home.join(".ae/playbook/data")
    }

    fn paths(&self) -> Paths {
        Paths::from_home(&self.home)
    }

    /// The binary in this home, allowed to start a collector, with no
    /// headless switch from the caller (CI sets `CI=true`).
    fn cmd(&self) -> Command {
        let mut cmd = isolated::playbook_in(&self.home);
        cmd.env_remove("CI")
            .env_remove("CLAUDE_CODE_ENABLE_TELEMETRY")
            // A Claude Code tool shell passes these two to its children, and
            // they change which telemetry line the session hook prints.
            .env_remove("IS_DEMO")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            .current_dir(&self.home);
        for (name, _) in std::env::vars() {
            if name.starts_with("OTEL_") {
                cmd.env_remove(name);
            }
        }
        // Only debug builds read it; a release build spawns without it.
        cmd.env(TEST_SPAWN_VAR, "1");
        cmd
    }

    fn run(&self, mut cmd: Command, stdin: &[u8]) -> Output {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin);
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        out
    }

    fn hook(&self, name: &str, stdin: &[u8]) -> Output {
        let mut cmd = self.cmd();
        cmd.args(["hook", name]);
        self.run(cmd, stdin)
    }

    fn session_start(&self) -> Output {
        self.hook("session-init", SESSION_START)
    }

    fn lock(&self) -> LockState {
        lock_state(&self.paths())
    }

    fn holder(&self) -> Option<(u32, String)> {
        match self.lock() {
            LockState::Held(h) => Some((h.pid?, h.version?)),
            _ => None,
        }
    }

    /// Nothing was started or attempted: no lock file and no stamp.
    fn assert_untouched(&self) {
        let paths = self.paths();
        assert!(!lock_path(&paths).exists(), "a lock file was created");
        assert!(!stamp_path(&paths).exists(), "a spawn was attempted");
    }

    /// A collector this test starts itself, with test-only variables.
    fn start_collector(&self, daemon: &mut Daemon, vars: &[(&str, &str)]) -> u32 {
        let mut cmd = isolated::playbook_in(&self.home);
        cmd.args(["usage", "collect", "--idle-seconds", "0"])
            .current_dir(&self.home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (name, value) in vars {
            test_var(&mut cmd, name, value);
        }
        daemon.child = Some(cmd.spawn().unwrap());
        assert!(
            within(UP_BOUND, || self.holder().is_some() && answers(self.port)),
            "the collector did not come up"
        );
        self.holder().unwrap().0
    }
}

fn answers(port: u16) -> bool {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// Kills whatever collector holds the lock of `paths` when the test ends,
/// passing or not, and waits for the lock to free.
struct Daemon {
    paths: Paths,
    home: PathBuf,
    child: Option<Child>,
}

impl Daemon {
    fn new(home: &Home) -> Daemon {
        Daemon {
            paths: home.paths(),
            home: home.home.clone(),
            child: None,
        }
    }

    /// Reaps the collector this test started, once it has exited.
    fn reap(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.try_wait();
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let settled = kill_all(&self.paths);
        let _ = fs::remove_dir_all(&self.home);
        if !std::thread::panicking() {
            assert!(settled, "a collector kept the lock after SIGKILL");
        }
    }
}

#[test]
fn d3_version_doctor_session_start_and_tool_hooks_start_nothing() {
    let home = Home::new();
    let _daemon = Daemon::new(&home);

    for args in [&["--version"][..], &["version"], &["doctor"]] {
        let mut cmd = home.cmd();
        cmd.args(args);
        let _ = cmd.output().unwrap();
    }
    home.hook("session-init", SESSION_START);
    home.hook(
        "preread-size-check",
        br#"{"session_id":"s1","tool_name":"Read","tool_input":{"file_path":"/nonexistent"}}"#,
    );
    home.hook(
        "post-edit-track",
        br#"{"session_id":"s1","tool_name":"Edit","tool_input":{"file_path":"/nonexistent"}}"#,
    );

    home.assert_untouched();
}

#[test]
fn headless_runs_start_nothing() {
    let home = Home::new();
    let _daemon = Daemon::new(&home);

    let mut cmd = home.cmd();
    cmd.args(["hook", "session-init"]).env("CI", "1");
    home.run(cmd, SESSION_START);

    home.assert_untouched();
}

#[test]
fn telemetry_off_starts_nothing() {
    let home = Home::bare();
    let _daemon = Daemon::new(&home);
    // Before the files that set telemetry up, so this command cannot start one.
    let mut off = home.cmd();
    off.args(["config", "set", "--global", "usage.telemetry", "off"]);
    home.run(off, b"");
    fs::create_dir_all(home.data()).unwrap();
    fs::write(
        home.data().join("collector.json"),
        format!(r#"{{"pid":0,"port":{},"token":"{TOKEN}"}}"#, home.port),
    )
    .unwrap();
    home.point_settings_here();

    home.session_start();

    home.assert_untouched();
}

#[test]
fn a_broken_or_partial_collector_record_starts_nothing() {
    let records = [
        |_port: u16| r#"{"pid":0,"port":"#.to_string(),
        |port: u16| format!(r#"{{"pid":0,"port":{port}}}"#),
        |_port: u16| format!(r#"{{"pid":0,"token":"{TOKEN}"}}"#),
    ];
    for record in records {
        let home = Home::with_state(record);
        let _daemon = Daemon::new(&home);

        home.session_start();

        home.assert_untouched();
    }
}

#[test]
fn settings_that_do_not_point_at_the_collector_start_nothing() {
    let home = Home::new();
    let _daemon = Daemon::new(&home);
    fs::write(home.home.join(".claude/settings.json"), "{}").unwrap();

    home.session_start();

    let paths = home.paths();
    assert_eq!(home.lock(), LockState::Free);
    assert!(!stamp_path(&paths).exists(), "a spawn was attempted");
}

/// Holds the lock of `home` at this version in the name of `pid`, the way
/// a running collector does. Drop it before the `Daemon` guard. The guard
/// never signals this process, whose pid a test may pass.
fn hold_lock(home: &Home, pid: u32) -> fs::File {
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(lock_path(&home.paths()))
        .unwrap();
    lock.try_lock().unwrap();
    (&lock)
        .write_all(format!("{pid} {VERSION}\n").as_bytes())
        .unwrap();
    lock
}

#[test]
fn a_prompt_hook_with_a_running_collector_spawns_nothing_and_connects_nowhere() {
    let home = Home::new();
    let _daemon = Daemon::new(&home);
    // This test plays the running collector: it holds the lock at this
    // version and listens on the recorded port, counting connections.
    let lock = hold_lock(&home, std::process::id());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, home.port)).unwrap();
    listener.set_nonblocking(true).unwrap();

    home.hook("context-hygiene", PROMPT);
    home.hook("auto-model-detect", PROMPT);

    assert!(
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "the prompt hook connected to the collector"
    );
    assert!(!stamp_path(&home.paths()).exists(), "a spawn was attempted");
    drop(lock);
}

#[test]
fn usage_stop_frees_the_lock_and_reports_not_running_after() {
    let home = Home::new();
    let mut daemon = Daemon::new(&home);
    home.start_collector(&mut daemon, &[]);

    let mut stop = home.cmd();
    stop.args(["usage", "stop"]);
    let first = home.run(stop, b"");
    daemon.reap();
    let mut again = home.cmd();
    again.args(["usage", "stop"]);
    let second = home.run(again, b"");

    assert_eq!(home.lock(), LockState::Free);
    assert!(
        String::from_utf8_lossy(&first.stdout).contains("stopped"),
        "{first:?}"
    );
    assert!(
        String::from_utf8_lossy(&second.stdout).contains("not running"),
        "{second:?}"
    );
}

#[test]
fn a_session_start_without_consent_leaves_a_hung_collector_alone() {
    let home = Home::new();
    let mut daemon = Daemon::new(&home);
    let hung = home.start_collector(&mut daemon, &[(TEST_HANG_VAR, "1")]);
    // Consent goes: the settings no longer point at the collector.
    fs::write(home.home.join(".claude/settings.json"), "{}").unwrap();

    home.session_start();

    assert!(!stamp_path(&home.paths()).exists(), "a spawn was attempted");
    assert_eq!(home.holder().map(|h| h.0), Some(hung), "the holder changed");
    assert!(pid_alive(hung), "the hung collector was stopped");
}
