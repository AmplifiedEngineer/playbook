// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook setup --only` and the retired telemetry part, against a scratch
//! `$HOME`: setup writes no telemetry variable, and uninstall still puts back
//! what an earlier setup replaced.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Sandbox {
    home: PathBuf,
}

impl Sandbox {
    fn new(tag: &str, settings: Option<&str>) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!(
            "playbook-init-tel-{tag}-{}-{n}",
            playbook::testing::run_id()
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".claude")).expect("scratch home");
        if let Some(text) = settings {
            fs::write(home.join(".claude/settings.json"), text).expect("settings");
        }
        Self { home }
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with(args, &[])
    }

    fn run_with(&self, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_playbook"));
        // Nothing from the machine running the tests may look like a setup.
        for (name, _) in std::env::vars() {
            if name == "CLAUDE_CODE_ENABLE_TELEMETRY"
                || name == "IS_DEMO"
                || name.starts_with("OTEL_")
            {
                cmd.env_remove(name);
            }
        }
        cmd.args(args)
            .env("HOME", &self.home)
            .env("SHELL", "/bin/zsh")
            .env("CLAUDE_PLUGIN_ROOT", env!("PLAYBOOK_REPO_ROOT"))
            .env("PLAYBOOK_SKIP_PLUGIN_UPDATE", "1")
            .envs(extra_env.iter().copied())
            .current_dir(&self.home)
            .output()
            .expect("playbook should spawn")
    }

    fn env(&self) -> serde_json::Map<String, Value> {
        let text = fs::read_to_string(self.home.join(".claude/settings.json")).unwrap_or_default();
        serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("env").and_then(Value::as_object).cloned())
            .unwrap_or_default()
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// What setup 0.45.0 left after a yes over [`OFF_TRIO`].
const WRITTEN_BY_0_45: &str = r#"{"model":"opus","env":{"CLAUDE_CODE_ENABLE_TELEMETRY":"1","OTEL_EXPORTER_OTLP_ENDPOINT":"http://127.0.0.1:47318","DISABLE_TELEMETRY":"1","DO_NOT_TRACK":"1"}}"#;
const RECORD: &str = r#"{"CLAUDE_CODE_ENABLE_TELEMETRY":"1","OTEL_EXPORTER_OTLP_ENDPOINT":"http://127.0.0.1:47318","_replaced":{"CLAUDE_CODE_ENABLE_TELEMETRY":"0"}}"#;
const OFF_TRIO: &str = r#"{"model":"opus","env":{"CLAUDE_CODE_ENABLE_TELEMETRY":"0","DISABLE_TELEMETRY":"1","DO_NOT_TRACK":"1"}}"#;

#[test]
fn the_retired_telemetry_flags_and_part_write_no_variable() {
    for args in [
        &["setup", "--yes", "--telemetry"][..],
        &["setup", "--yes", "--no-telemetry"],
        &["setup", "--yes"],
        &["setup", "--only", "telemetry"],
        &["setup", "--telemetry"],
    ] {
        let sb = Sandbox::new("retired", Some(OFF_TRIO));
        let before = sb.env();

        let out = sb.run(args);

        assert!(out.status.success(), "{args:?}: {}", text(&out));
        assert_eq!(sb.env(), before, "{args:?}");
        assert!(!sb.home.join(".ae/playbook/telemetry-env.json").exists());
    }
}

#[test]
fn an_unknown_part_name_lists_the_valid_names() {
    let sb = Sandbox::new("unknown", None);

    let out = sb.run(&["setup", "--only", "bogus"]);

    assert!(!out.status.success());
    let msg = text(&out);
    assert!(msg.contains("unknown part `bogus`"), "{msg}");
    assert!(msg.contains("statusline") && msg.contains("hooks"), "{msg}");
}

#[test]
fn only_with_the_no_flag_of_the_same_part_is_a_clear_conflict() {
    let sb = Sandbox::new("conflict", None);

    let out = sb.run(&["setup", "--only", "statusline", "--no-statusline"]);

    assert!(!out.status.success());
    assert!(
        text(&out).contains("conflicts with --no-statusline"),
        "{}",
        text(&out)
    );
}

#[test]
fn only_with_dry_run_shows_just_that_part_and_writes_nothing() {
    let sb = Sandbox::new("dry", Some("{}"));

    let out = sb.run(&["setup", "--only", "statusline", "--dry-run"]);

    assert!(out.status.success(), "{}", text(&out));
    let msg = text(&out);
    assert!(msg.contains("statusline (on)"), "{msg}");
    assert!(!msg.contains("hooks ("), "{msg}");
    let settings = fs::read_to_string(sb.home.join(".claude/settings.json")).unwrap();
    assert_eq!(settings, "{}");
}

#[test]
fn only_with_explain_describes_the_named_part() {
    let sb = Sandbox::new("explain", None);

    let out = sb.run(&["setup", "--only", "statusline", "--explain"]);

    assert!(out.status.success(), "{}", text(&out));
    let msg = text(&out);
    assert!(msg.starts_with("statusline"), "{msg}");
    assert!(!msg.contains("\nhooks\n"), "{msg}");
}

#[test]
fn no_terminal_and_no_yes_writes_nothing_and_prints_the_command() {
    let sb = Sandbox::new("unattended", Some("{}"));

    let out = sb.run(&["setup"]);

    assert!(out.status.success(), "{}", text(&out));
    assert!(sb.env().is_empty());
    assert!(
        text(&out).contains("playbook setup --only plugin"),
        "{}",
        text(&out)
    );
}

#[test]
fn uninstall_puts_back_the_three_off_values() {
    let sb = Sandbox::new("restore", Some(OFF_TRIO));
    let record = sb.home.join(".ae/playbook/telemetry-env.json");
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(record, RECORD).unwrap();
    fs::write(sb.home.join(".claude/settings.json"), WRITTEN_BY_0_45).unwrap();

    let out = sb.run(&["uninstall", "--yes"]);

    assert!(out.status.success(), "{}", text(&out));
    let env = sb.env();
    assert_eq!(env["CLAUDE_CODE_ENABLE_TELEMETRY"], "0");
    assert_eq!(env["DISABLE_TELEMETRY"], "1");
    assert_eq!(env["DO_NOT_TRACK"], "1");
    assert!(!env.contains_key("OTEL_EXPORTER_OTLP_ENDPOINT"));
}

#[test]
fn a_part_that_is_not_a_choice_is_refused_by_only() {
    let sb = Sandbox::new("only-trust", None);

    let out = sb.run(&["setup", "--only", "trust"]);

    assert!(!out.status.success());
    assert!(
        text(&out).contains("unknown part `trust`"),
        "{}",
        text(&out)
    );
}
