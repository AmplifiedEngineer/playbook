// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook statusline`: golden output for a few shapes, the behavioural
//! cases ported from the retired shell suite, and a determinism run over
//! every fixture.

mod common;

use common::{bin, have, run, strip_ansi, Scratch};
use playbook::common::par;
use playbook::statusline::{render, Env};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const GREEN: &str = "\x1b[38;2;166;227;161m";
const YELLOW: &str = "\x1b[38;2;249;226;175m";
const RED: &str = "\x1b[38;2;243;139;168m";
const DIM: &str = "\x1b[38;2;127;132;156m";
const ORANGE: &str = "\x1b[38;2;250;179;135m";
const RESET: &str = "\x1b[0m";

fn rust(home: &Path, root: &Path, payload: &str, env: &[(&str, &str)]) -> Vec<u8> {
    let mut cmd = Command::new(bin());
    cmd.arg("statusline");
    run(cmd, home, root, payload, env)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_.-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// A git repo under `home` with a GitHub origin and an optional cached PR.
fn repo(home: &Path, branch: &str, remote: &str) -> PathBuf {
    let dir = home.join("proj/nested-repo");
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
    };
    git(&["init", "-q", "-b", branch]);
    git(&["remote", "add", "origin", remote]);
    dir
}

fn cache_file(home: &Path, kind: &str, repo: &Path, branch: &str, body: &str) {
    let dir = home.join(".cache/statusline");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!(
        "{kind}-{}.json",
        slug(&format!("{}::{branch}", repo.display()))
    );
    std::fs::write(dir.join(name), body).unwrap();
}

fn pr_json(state: &str, review: &str, rollup: &str, extra: &str) -> String {
    format!(
        r#"{{"number":42,"author":{{"login":"alice"}},"reviewDecision":"{review}","state":"{state}","mergedAt":"2020-01-02T03:04:05Z","closedAt":"2020-01-03T03:04:05Z","body":"","latestReviews":[],"reviewRequests":[],"statusCheckRollup":{rollup}{extra}}}"#
    )
}

fn payload(cwd: &Path, rest: &str) -> String {
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(",{rest}")
    };
    format!(r#"{{"cwd":"{}"{rest}}}"#, cwd.display())
}

const FULL: &str = r#""session_id":"sess-full","model":{"id":"claude-opus-4-8","display_name":"Opus 4.8"},"effort":{"level":"high"},"thinking":{"enabled":true},"context_window":{"used_percentage":72.5,"total_input_tokens":250000,"context_window_size":1000000,"current_usage":{"input_tokens":0,"cache_creation_input_tokens":10,"cache_read_input_tokens":990}},"cost":{"total_cost_usd":1.2345,"total_duration_ms":600000},"rate_limits":{"five_hour":{"used_percentage":55.4,"resets_at":1000},"seven_day":{"used_percentage":60}}"#;

/// A reset time far enough ahead (year 2100) to be open whenever the tests run.
const WINDOW_STILL_OPEN: i64 = 4_102_444_800;

// ---- golden output ---------------------------------------------------------

#[test]
fn a_bare_cwd_prints_only_the_collapsed_path() {
    let s = Scratch::new();
    let out = text(&rust(&s.0, &s.0, &payload(&s.0, ""), &[]));
    assert_eq!(out, format!("{GREEN}~{RESET}\n"));
}

#[test]
fn a_full_session_prints_model_context_and_economics_lines() {
    let s = Scratch::new();
    let out = text(&rust(&s.0, &s.0, &payload(&s.0, FULL), &[]));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3);
    let sep = format!("{DIM} | {RESET}");
    let line2 = format!(
        "{ORANGE}Opus 4.8{RESET} {DIM}(high, thinking){RESET}{sep}{DIM}Ctx{RESET} {YELLOW}[███████░░░] 72%{RESET} {DIM}(250k/1000k){RESET} {DIM}→{RESET} {YELLOW}18%{RESET} {DIM}to compact{RESET} {DIM}·{RESET} {RED}⚠ context rot risk{RESET}"
    );
    assert_eq!(lines[1], line2);
    let line3 = format!(
        "{ORANGE}$1.2345{RESET} {DIM}(next <$0.01){RESET}{sep}{DIM}Cache{RESET} {GREEN}99%{RESET}{sep}{DIM}5h{RESET} {YELLOW}55%{RESET}{sep}{DIM}Rate 7d:{RESET} {YELLOW}60%{RESET}"
    );
    assert_eq!(lines[2], line3);
    assert!(!out.contains("/min"));
}

#[test]
fn a_failing_pr_prints_the_branch_the_pr_and_the_ci_badge() {
    if !have("git") {
        return;
    }
    let s = Scratch::new();
    let r = repo(&s.0, "chore/x", "https://github.com/testowner/testrepo.git");
    cache_file(
        &s.0,
        "pr",
        &r,
        "chore/x",
        &pr_json(
            "OPEN",
            "APPROVED",
            r#"[{"status":"completed","conclusion":"failure"}]"#,
            "",
        ),
    );
    let out = text(&rust(
        &s.0,
        &s.0,
        &payload(&r, ""),
        &[("STATUSLINE_OSC8", "false")],
    ));
    let line1 = out.lines().next().unwrap();
    let left = format!("{GREEN}~/proj/nested-repo{RESET} {RED}ϓ \x1b]8;;https://github.com/testowner/testrepo/tree/chore/x\x1b\\chore/x\x1b]8;;\x1b\\{RESET} {YELLOW}[$]{RESET}");
    let right = format!(
        "{ORANGE}PR #42{RESET} {RED}CI ✗ 1/1{RESET} {}@alice{RESET} {GREEN}APPROVED{RESET}",
        "\x1b[38;2;205;214;244m"
    );
    assert!(line1.starts_with(&left), "{line1:?}");
    assert!(line1.ends_with(&right), "{line1:?}");
}

// ---- the background gh refresh ----------------------------------------------

/// How long a test waits for a detached refresh to finish.
const REFRESH_DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);
/// An hour later: past both the cache TTL and the wait after a failed refresh.
const AN_HOUR: i64 = 3600;

/// A `gh` that appends a line to `calls` on each run, then prints `{}` and
/// exits 0, or exits 1 when the file `fail` exists.
fn counting_gh(root: &Path, calls: &Path, fail: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = root.join("counting-stub");
    std::fs::create_dir_all(&dir).unwrap();
    let gh = dir.join("gh");
    let script = format!(
        "#!/bin/sh\necho call >> '{}'\n[ -e '{}' ] && exit 1\necho '{{}}'\n",
        calls.display(),
        fail.display()
    );
    std::fs::write(&gh, script).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// Renders at `at`, then waits until the refresh it started, if any, is done.
fn render_and_settle(input: &str, env: &Env, at: i64, lock: &Path) {
    render(input, env, at);
    let start = std::time::Instant::now();
    while lock.exists() {
        assert!(start.elapsed() < REFRESH_DEADLINE, "refresh never finished");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn call_count(calls: &Path) -> usize {
    std::fs::read_to_string(calls).map_or(0, |s| s.lines().count())
}

#[test]
fn a_branch_with_no_pr_calls_gh_once_until_the_retry_wait_passes() {
    if !have("git") {
        return;
    }
    let s = Scratch::new();
    let r = repo(
        &s.0,
        "feat/no-pr",
        "https://github.com/testowner/testrepo.git",
    );
    let calls = s.0.join("gh-calls");
    let fail = s.0.join("gh-fails");
    std::fs::write(&fail, "").unwrap();
    let stub = counting_gh(&s.0, &calls, &fail);
    let home = s.0.to_str().unwrap();
    let path = format!("{}:/usr/bin:/bin", stub.display());
    let env = Env::from_pairs([
        ("HOME", home),
        ("CLAUDE_CONFIG_DIR", home),
        ("PATH", path.as_str()),
        ("STATUSLINE_SHOW_CI", "false"),
        ("STATUSLINE_PR_CACHE_TTL", "60"),
    ]);
    let dir = s.0.join(".cache/statusline");
    let cache = dir.join(format!(
        "pr-{}.json",
        slug(&format!("{}::feat/no-pr", r.display()))
    ));
    let lock = with_suffix(&cache, ".lock");
    let input = payload(&r, "");
    let now = playbook::common::time::now_secs();

    render_and_settle(&input, &env, now, &lock);
    assert_eq!(call_count(&calls), 1);
    for later in [1, 60, 120] {
        render_and_settle(&input, &env, now + later, &lock);
    }
    assert_eq!(call_count(&calls), 1, "a failed refresh must not repeat");

    std::fs::remove_file(&fail).unwrap();
    render_and_settle(&input, &env, now + AN_HOUR, &lock);
    assert_eq!(call_count(&calls), 2);
    assert_eq!(std::fs::read_to_string(&cache).unwrap().trim(), "{}");
    let failed = with_suffix(&cache, ".failed");
    assert!(!failed.exists(), "a good refresh clears the failure");
}

// ---- behaviours ported from the retired shell status line tests -------------

#[test]
fn context_rot_shows_at_250k_and_not_at_45k() {
    let s = Scratch::new();
    let body = |tokens: u32, window: u32| {
        payload(
            &s.0,
            &format!(
                r#""session_id":"sess-rot","model":{{"display_name":"Sonnet 4.5"}},"context_window":{{"used_percentage":50,"total_input_tokens":{tokens},"context_window_size":{window}}}"#
            ),
        )
    };
    let hot = text(&rust(&s.0, &s.0, &body(250000, 300000), &[]));
    assert!(hot.contains("context rot risk") && hot.contains("250k/300k"));
    let cold = text(&rust(&s.0, &s.0, &body(45000, 200000), &[]));
    assert!(!cold.contains("context rot risk"));
}

#[test]
fn the_five_hour_quota_lives_on_line_three_not_line_two() {
    let s = Scratch::new();
    let out = text(&rust(&s.0, &s.0, &payload(&s.0, FULL), &[]));
    let lines: Vec<&str> = out.lines().collect();
    assert!(!lines[1].contains("5h"));
    assert!(lines[2].contains("5h"));
}

#[test]
fn a_home_with_glob_metacharacters_still_collapses_to_a_tilde() {
    let s = Scratch::new();
    let home = s.0.join("a[b]c");
    std::fs::create_dir_all(&home).unwrap();
    let out = text(&rust(
        &home,
        &s.0,
        &payload(&home, r#""session_id":"sess-glob""#),
        &[],
    ));
    assert!(
        out.contains('~') && !out.contains(home.to_str().unwrap()),
        "{out:?}"
    );
}

fn telemetry_dir(home: &Path, sid: &str) -> PathBuf {
    home.join(".ae/playbook/runtime").join(sid)
}

fn session_payload(home: &Path, sid: &str, used: u32) -> String {
    payload(
        home,
        &format!(
            r#""session_id":"{sid}","cost":{{"total_cost_usd":1.5}},"context_window":{{"used_percentage":{used}}}"#
        ),
    )
}

#[test]
fn a_sample_with_cost_and_usage_is_appended() {
    let s = Scratch::new();
    rust(&s.0, &s.0, &session_payload(&s.0, "sess-sample", 42), &[]);
    let log = std::fs::read_to_string(telemetry_dir(&s.0, "sess-sample").join("telemetry.jsonl"))
        .unwrap();
    assert!(
        log.contains(r#""cost_usd":1.5"#) && log.contains(r#""used_pct":42"#),
        "{log}"
    );
}

#[test]
fn the_capture_marker_follows_the_threshold_and_its_override() {
    let s = Scratch::new();
    rust(&s.0, &s.0, &session_payload(&s.0, "over", 75), &[]);
    assert!(telemetry_dir(&s.0, "over").join("capture-due").is_file());
    rust(&s.0, &s.0, &session_payload(&s.0, "under", 40), &[]);
    assert!(!telemetry_dir(&s.0, "under").join("capture-due").exists());
    rust(
        &s.0,
        &s.0,
        &session_payload(&s.0, "override", 40),
        &[("CC_CAPTURE_AT", "30")],
    );
    assert!(telemetry_dir(&s.0, "override")
        .join("capture-due")
        .is_file());
}

#[test]
fn staying_above_the_threshold_fires_once_and_each_crossing_is_tallied() {
    let s = Scratch::new();
    let dir = telemetry_dir(&s.0, "latch");
    let hi = session_payload(&s.0, "latch", 75);
    let lo = session_payload(&s.0, "latch", 40);
    rust(&s.0, &s.0, &hi, &[]);
    assert!(dir.join("capture-due").is_file());
    std::fs::remove_file(dir.join("capture-due")).unwrap();
    rust(&s.0, &s.0, &hi, &[]);
    rust(&s.0, &s.0, &hi, &[]);
    assert!(!dir.join("capture-due").exists());
    rust(&s.0, &s.0, &lo, &[]);
    rust(&s.0, &s.0, &hi, &[]);
    assert!(dir.join("capture-due").is_file());
    rust(&s.0, &s.0, &lo, &[]);
    rust(&s.0, &s.0, &hi, &[]);
    assert_eq!(
        std::fs::read_to_string(dir.join("capture-crossings")).unwrap(),
        "3"
    );
}

#[test]
fn an_unwritable_session_dir_still_renders() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    let dir = telemetry_dir(&s.0, "ro");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = rust(&s.0, &s.0, &session_payload(&s.0, "ro", 80), &[]);
    assert!(!out.is_empty());
    let is_root = rustix::process::geteuid().is_root();
    assert!(!dir.join("telemetry.jsonl").exists() || is_root);
}

#[test]
fn a_missing_session_id_writes_nothing() {
    let s = Scratch::new();
    let out = rust(
        &s.0,
        &s.0,
        &payload(&s.0, r#""context_window":{"used_percentage":55}"#),
        &[],
    );
    assert!(!out.is_empty());
    assert!(!s.0.join(".ae/playbook/runtime").exists());
}

fn ci_out(roots: Option<&str>) -> String {
    let s = Scratch::new();
    let r = repo(
        &s.0,
        "chore/no-ticket",
        "https://github.com/testowner/testrepo.git",
    );
    cache_file(
        &s.0,
        "pr",
        &r,
        "chore/no-ticket",
        &pr_json(
            "OPEN",
            "APPROVED",
            r#"[{"status":"completed","conclusion":"failure"}]"#,
            "",
        ),
    );
    let roots = roots.map(|x| x.replace("HOME", s.0.to_str().unwrap()));
    let mut env = vec![("STATUSLINE_OSC8", "false")];
    if let Some(r) = roots.as_deref() {
        env.push(("STATUSLINE_CI_ROOTS", r));
    }
    text(&rust(&s.0, &s.0, &payload(&r, ""), &env))
}

#[test]
fn the_ci_badge_follows_statusline_ci_roots() {
    if !have("git") {
        return;
    }
    assert!(ci_out(None).contains("CI ✗ 1/1"));
    assert!(!ci_out(Some("/nonexistent-root")).contains("CI ✗"));
    assert!(ci_out(Some("HOME")).contains("CI ✗ 1/1"));
}

fn jira_out(base: Option<&str>) -> String {
    let s = Scratch::new();
    let r = repo(
        &s.0,
        "feature/PROJ-123-thing",
        "https://github.com/testowner/testrepo.git",
    );
    cache_file(
        &s.0,
        "pr",
        &r,
        "feature/PROJ-123-thing",
        &pr_json("OPEN", "APPROVED", "[]", ""),
    );
    let mut env = vec![("STATUSLINE_OSC8", "true")];
    if let Some(b) = base {
        env.push(("STATUSLINE_JIRA_BASE_URL", b));
    }
    text(&rust(&s.0, &s.0, &payload(&r, ""), &env))
}

#[test]
fn the_jira_ticket_links_only_when_a_base_url_is_configured() {
    if !have("git") {
        return;
    }
    let plain = jira_out(None);
    assert!(
        plain.contains("\x1b[38;2;148;226;213mPROJ-123\x1b[0m")
            && !plain.contains("jira.example")
            && !plain.contains("/browse/")
    );
    let linked = jira_out(Some("https://jira.example.test"));
    assert!(linked.contains("https://jira.example.test/browse/PROJ-123"));
    let slash = jira_out(Some("https://jira.example.test/"));
    assert!(
        slash.contains("https://jira.example.test/browse/PROJ-123") && !slash.contains("//browse")
    );
}

// ---- time-dependent segments, with an injected clock -----------------------

fn env_for(home: &Path) -> Env {
    env_with_columns(home, None)
}

/// A clean environment rooted at `home`, with COLUMNS set when given.
fn env_with_columns(home: &Path, columns: Option<&str>) -> Env {
    let home = home.to_str().unwrap();
    let mut pairs = vec![
        ("HOME", home),
        ("CLAUDE_CONFIG_DIR", home),
        ("PWD", home),
        ("PATH", ""),
        ("PLAYBOOK_TELEMETRY_TZ", "utc"),
    ];
    if let Some(c) = columns {
        pairs.push(("COLUMNS", c));
    }
    Env::from_pairs(pairs)
}

#[test]
fn session_age_and_the_five_hour_countdown_use_the_given_clock() {
    let s = Scratch::new();
    let dir = telemetry_dir(&s.0, "age");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("start-ts"), "1000\n").unwrap();
    // The window is under an hour old, so it has no pace and shows the
    // countdown rather than a projection.
    let body = payload(
        &s.0,
        r#""session_id":"age","rate_limits":{"five_hour":{"used_percentage":10,"resets_at":20000}}"#,
    );
    let out = text(&render(&body, &env_for(&s.0), 1000 + 3660));
    assert!(
        out.contains("Up\x1b[0m \x1b[38;2;166;227;161m1h1m"),
        "{out:?}"
    );
    assert!(out.contains("(4h15m left)"), "{out:?}");
    let young = text(&render(&body, &env_for(&s.0), 1000 + 599));
    assert!(!young.contains("Up"));
}

fn compact_line(window: Option<&str>) -> String {
    let s = Scratch::new();
    let body = payload(
        &s.0,
        r#""context_window":{"used_percentage":80,"context_window_size":1000000}"#,
    );
    let mut pairs = vec![
        ("HOME", s.0.to_str().unwrap()),
        ("PWD", s.0.to_str().unwrap()),
        ("PATH", ""),
    ];
    if let Some(w) = window {
        pairs.push(("CLAUDE_CODE_AUTO_COMPACT_WINDOW", w));
    }
    text(&render(&body, &Env::from_pairs(pairs), 1000))
}

#[test]
fn a_configured_compact_window_sets_the_gap_from_the_model_window() {
    let out = compact_line(Some("850000"));
    assert!(out.contains("5%\x1b"), "{out:?}");
    assert!(!out.contains("10%\x1b"), "{out:?}");
    assert!(out.contains("to compact"), "{out:?}");
}

#[test]
fn a_usage_past_the_configured_compact_window_says_compacting_next_turn() {
    let out = compact_line(Some("800000"));
    assert!(out.contains("COMPACTING NEXT TURN"), "{out:?}");
}

#[test]
fn an_unset_compact_window_keeps_the_ninety_percent_default() {
    let out = compact_line(None);
    assert!(out.contains("10%\x1b"), "{out:?}");
}

#[test]
fn a_non_integer_reset_drops_the_whole_five_hour_segment() {
    let s = Scratch::new();
    let body = payload(
        &s.0,
        r#""rate_limits":{"five_hour":{"used_percentage":10,"resets_at":"2026-09-28T12:00:00Z"}}"#,
    );
    assert!(!text(&render(&body, &env_for(&s.0), 5)).contains("5h"));
}

// ---- fixtures --------------------------------------------------------------

/// Each fixture runs git and the binary several times, and one after another
/// they took 11 s on a macOS runner.
const FIXTURE_JOBS: usize = 8;

struct Case {
    name: &'static str,
    branch: &'static str,
    remote: &'static str,
    cache: Option<(&'static str, String)>,
    rest: &'static str,
    env: Vec<(&'static str, &'static str)>,
    stdin: Option<&'static str>,
    mode: &'static str,
}

fn case(name: &'static str) -> Case {
    Case {
        name,
        branch: "",
        remote: "",
        cache: None,
        rest: "",
        env: vec![],
        stdin: None,
        mode: "",
    }
}

fn cases() -> Vec<Case> {
    let gh = "https://github.com/testowner/testrepo.git";
    let fail = r#"[{"status":"completed","conclusion":"failure"}]"#;
    let running = r#"[{"status":"in_progress","conclusion":null}]"#;
    let graphql = |nodes: &str| {
        format!(
            r#"{{"data":{{"repository":{{"ref":{{"target":{{"statusCheckRollup":{{"contexts":{{"nodes":{nodes}}}}}}}}}}}}}}}"#
        )
    };
    let reviews = r#","latestReviews":[{"author":{"login":"bob"},"state":"APPROVED","submittedAt":"2020-01-01T00:00:00Z"},{"author":{"login":"carol"},"state":"CHANGES_REQUESTED","submittedAt":"2019-01-01T00:00:00Z"},{"author":{"login":"coderabbitai"},"state":"APPROVED","submittedAt":"2020-01-01T00:00:00Z"}],"reviewRequests":[{"login":"dave"},{"name":"core-team"}]"#;
    let mut v = vec![
        case("empty stdin"),
        Case {
            stdin: Some("not json"),
            ..case("invalid json")
        },
        Case {
            rest: FULL,
            ..case("full session, no repo")
        },
        Case {
            rest: r#""context_window":{"used_percentage":95}"#,
            ..case("compacting next turn")
        },
        Case {
            rest: r#""context_window":{"used_percentage":95}"#,
            env: vec![("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE", "98")],
            ..case("compact override")
        },
        Case {
            rest: r#""context_window":{"used_percentage":85.5,"total_input_tokens":999}"#,
            ..case("red context, small tokens")
        },
        Case {
            rest: r#""model":{"display_name":"M"},"thinking":{"enabled":true}"#,
            ..case("thinking only")
        },
        Case {
            rest: r#""cost":{"total_cost_usd":0},"rate_limits":{"five_hour":{"used_percentage":90.5,"resets_at":5},"seven_day":{"used_percentage":50}}"#,
            ..case("zero cost, hot 5h, cool 7d")
        },
        Case {
            rest: r#""context_window":{"current_usage":{"cache_creation_input_tokens":500,"cache_read_input_tokens":100}}"#,
            ..case("cold cache")
        },
        Case {
            rest: FULL,
            env: vec![
                ("STATUSLINE_SHOW_MODEL", "false"),
                ("STATUSLINE_SHOW_CONTEXT", "false"),
                ("STATUSLINE_SHOW_CACHE_RATIO", "false"),
                ("STATUSLINE_SHOW_RATE_LIMITS", "false"),
            ],
            ..case("segments off")
        },
        Case {
            rest: FULL,
            env: vec![("STATUSLINE_CTX_BAR_WIDTH", "20")],
            ..case("wide bar")
        },
        Case {
            rest: FULL,
            env: vec![("COLUMNS", "2000")],
            ..case("wide terminal")
        },
        Case {
            branch: "main",
            remote: gh,
            rest: "",
            ..case("repo without cache")
        },
        Case {
            branch: "main",
            remote: gh,
            mode: "dirty",
            ..case("dirty repo")
        },
        Case {
            branch: "main",
            remote: "https://gitlab.com/o/r.git",
            ..case("non-github remote")
        },
        Case {
            branch: "main",
            remote: gh,
            env: vec![("STATUSLINE_SHOW_GIT", "false")],
            ..case("git off")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "APPROVED", fail, ""))),
            ..case("pr with failing ci")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "REVIEW_REQUIRED", running, ""))),
            ..case("pr with running ci")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "CHANGES_REQUESTED", "[]", reviews))),
            ..case("pr with reviewers")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "", "[]", ""))),
            ..case("pr without review")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("MERGED", "APPROVED", "[]", reviews))),
            ..case("merged pr")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("CLOSED", "", "[]", ""))),
            ..case("closed pr")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "APPROVED", fail, ""))),
            env: vec![("STATUSLINE_OSC8", "true")],
            ..case("pr with links")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "APPROVED", fail, ""))),
            env: vec![("STATUSLINE_SHOW_PR", "false")],
            ..case("pr off")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "APPROVED", fail, ""))),
            env: vec![("STATUSLINE_SHOW_CI", "false")],
            ..case("ci off")
        },
        Case {
            branch: "feature/PROJ-123-x",
            remote: gh,
            cache: Some(("pr", pr_json("OPEN", "APPROVED", "[]", ""))),
            env: vec![
                ("STATUSLINE_OSC8", "true"),
                ("STATUSLINE_JIRA_BASE_URL", "https://j.example/"),
            ],
            ..case("jira from branch")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some((
                "pr",
                pr_json("OPEN", "APPROVED", "[]", r#","body":"see ABC-9 and DEF-1""#)
                    .replace(r#""body":"","#, ""),
            )),
            ..case("jira from body")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some((
                "ci",
                graphql(
                    r#"[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"FAILURE"}]"#,
                ),
            )),
            ..case("standalone failing ci")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some((
                "ci",
                graphql(r#"[{"__typename":"StatusContext","state":"PENDING"}]"#),
            )),
            ..case("standalone running ci")
        },
        Case {
            branch: "chore/x",
            remote: gh,
            cache: Some((
                "ci",
                graphql(r#"[{"__typename":"StatusContext","state":"SUCCESS"}]"#),
            )),
            ..case("standalone passing ci")
        },
    ];
    v.push(Case {
        branch: "main",
        remote: gh,
        mode: "unstaged",
        ..case("unstaged change")
    });
    v.push(Case {
        branch: "main",
        remote: gh,
        mode: "detached",
        ..case("detached head")
    });
    v.push(Case {
        rest: r#""rate_limits":{"five_hour":{"used_percentage":10,"resets_at":"2026-09-28T12:00:00Z"}}"#,
        ..case("non-integer reset")
    });
    v.push(Case {
        stdin: Some(r#"{"cwd":"/tmp/a\\cb"}"#),
        ..case("backslash c in cwd")
    });
    v.push(Case {
        stdin: Some(r#"{"cwd":"/tmp/x\\ny\\tz"}"#),
        ..case("backslashes in cwd")
    });
    v
}

fn build(c: &Case, home: &Path) -> (PathBuf, String) {
    let cwd = if c.branch.is_empty() {
        home.to_path_buf()
    } else {
        repo(home, c.branch, c.remote)
    };
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(&cwd)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
    };
    match c.mode {
        "dirty" => {
            std::fs::write(cwd.join("f"), "x").unwrap();
            git(&["add", "f"]);
        }
        "unstaged" => {
            std::fs::write(cwd.join("f"), "x").unwrap();
            git(&["add", "f"]);
            git(&["commit", "-q", "-m", "x"]);
            std::fs::write(cwd.join("f"), "y").unwrap();
        }
        "detached" => {
            git(&["commit", "-q", "--allow-empty", "-m", "x"]);
            git(&["checkout", "-q", "--detach"]);
        }
        _ => {}
    }
    if let Some((kind, body)) = &c.cache {
        cache_file(home, kind, &cwd, c.branch, body);
    }
    let stdin = match c.stdin {
        Some(s) => s.to_string(),
        None if c.name == "empty stdin" => String::new(),
        None => payload(&cwd, c.rest),
    };
    (cwd, stdin)
}

/// Renders `c` in a fresh home. The home differs per run and ages tick over
/// midnight, so both are normalised.
fn rendered(c: &Case, days: &regex::Regex) -> String {
    let s = Scratch::new();
    let (_, stdin) = build(c, &s.0);
    let out = text(&rust(&s.0, &s.0, &stdin, &c.env)).replace(s.0.to_str().unwrap(), "<HOME>");
    days.replace_all(&out, "Nd ago").into_owned()
}

/// Renders `c` in two fresh homes and describes the difference, if any.
fn renders_differ(c: &Case, days: &regex::Regex) -> Option<String> {
    let first = rendered(c, days);
    let second = rendered(c, days);
    (first != second).then(|| format!("{}\n  first:  {first:?}\n  second: {second:?}", c.name))
}

const GOLDEN: &str = "tests/golden/statusline.txt";
const UPDATE_GOLDEN: &str = "UPDATE_STATUSLINE_GOLDEN";

#[test]
fn every_fixture_renders_its_stored_output() {
    let days = regex::Regex::new(r"\d+d ago").unwrap();
    let actual: String = par::map(&cases(), FIXTURE_JOBS, |c| {
        format!("== {}\n{:?}\n", c.name, rendered(c, &days))
    })
    .concat();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN);
    if std::env::var_os(UPDATE_GOLDEN).is_some() {
        std::fs::write(&path, &actual).unwrap();
    }
    let stored = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        actual, stored,
        "the status line changed; if that is intended, run the test with {UPDATE_GOLDEN}=1"
    );
}

#[test]
fn every_fixture_renders_the_same_bytes_on_two_runs() {
    let days = regex::Regex::new(r"\d+d ago").unwrap();
    let failures: Vec<String> = par::map(&cases(), FIXTURE_JOBS, |c| renders_differ(c, &days))
        .into_iter()
        .flatten()
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// ---- rate limit history ----------------------------------------------------

fn statusline_status(home: &Path, payload: &str) -> std::process::ExitStatus {
    use std::io::Write;
    let mut child = Command::new(bin())
        .arg("statusline")
        .env_clear()
        .env("HOME", home)
        .env("PWD", home)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    child.wait().unwrap()
}

#[test]
fn a_reading_adds_one_history_line_and_a_second_one_right_after_adds_none() {
    let s = Scratch::new();
    let data = s.0.join(".ae/playbook/data");
    // The window must still be open, or the merge ignores the reading.
    let body = payload(
        &s.0,
        &FULL.replace(
            r#""resets_at":1000"#,
            &format!(r#""resets_at":{WINDOW_STILL_OPEN}"#),
        ),
    );

    assert!(statusline_status(&s.0, &body).success());
    assert!(statusline_status(&s.0, &body).success());

    let history = std::fs::read_to_string(data.join("rate_limits.jsonl")).unwrap();
    assert_eq!(history.lines().count(), 1, "{history}");
    assert!(history.contains(r#""five_hour":55.4"#), "{history}");
    assert!(!history.contains("sess-full"), "{history}");
}

#[test]
fn an_unwritable_data_folder_still_exits_zero() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    let data = s.0.join(".ae/playbook/data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o500)).unwrap();

    let status = statusline_status(&s.0, &payload(&s.0, FULL));

    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_history_file_that_cannot_be_appended_to_still_exits_zero_and_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    let data = s.0.join(".ae/playbook/data");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("rate_limits.jsonl");
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let before = format!(
        "{{\"t\":{},\"five_hour\":1.0,\"seven_day\":null}}\n",
        secs - 1000
    );
    std::fs::write(&file, &before).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400)).unwrap();
    // a user that can write anyway (root) is not the case under test
    let can_write = std::fs::OpenOptions::new().append(true).open(&file).is_ok();

    let status = statusline_status(&s.0, &payload(&s.0, FULL));

    assert!(status.success(), "{status:?}");
    assert!(can_write || std::fs::read_to_string(&file).unwrap() == before);
}

// ---- line 4: budget projections --------------------------------------------

const BUDGET_NOW: i64 = 1_000_000;
const DAY_SECS: i64 = 86_400;
const SEVEN_DAYS_SECS: i64 = 7 * DAY_SECS;

const FIVE_HOURS_SECS: i64 = 5 * 3600;

/// The colour-stripped lines for the given `rate_limits` members at a fixed
/// clock.
fn budget_lines(members: &str, columns: Option<&str>) -> Vec<String> {
    let s = Scratch::new();
    let body = payload(&s.0, &format!(r#""rate_limits":{{{members}}}"#));
    let out = render(&body, &env_with_columns(&s.0, columns), BUDGET_NOW);
    strip_ansi(&text(&out))
        .lines()
        .map(str::to_string)
        .collect()
}

/// A window member that is `used` percent spent after `elapsed` seconds of a
/// window that is `length` seconds long.
fn window(key: &str, used: f64, elapsed: i64, length: i64) -> String {
    let resets_at = BUDGET_NOW + length - elapsed;
    format!(r#""{key}":{{"used_percentage":{used},"resets_at":{resets_at}}}"#)
}

/// The colour-stripped lines for a 7 day window at `used` percent that has run
/// for `elapsed` seconds of its seven days, at a fixed clock.
fn seven_day_lines(used: f64, elapsed: i64, columns: Option<&str>) -> Vec<String> {
    budget_lines(
        &window("seven_day", used, elapsed, SEVEN_DAYS_SECS),
        columns,
    )
}

/// The same for a 5 hour window.
fn five_hour_lines(used: f64, elapsed: i64) -> Vec<String> {
    budget_lines(&window("five_hour", used, elapsed, FIVE_HOURS_SECS), None)
}

/// Both windows alarming: 7d cap in 2d3h and 5h cap in 1h20m.
fn both_alarm_lines(columns: Option<&str>) -> Vec<String> {
    let members = format!(
        "{},{}",
        window("seven_day", 60.0, 275_400, SEVEN_DAYS_SECS),
        window("five_hour", 60.0, 2 * 3600, FIVE_HOURS_SECS),
    );
    budget_lines(&members, columns)
}

#[test]
fn a_reached_seven_day_cap_adds_a_fourth_line_and_leaves_line_three_alone() {
    let lines = seven_day_lines(100.0, 3 * DAY_SECS, None);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[1], "Rate 7d: 100%");
    assert_eq!(lines[2], "! 7d CAP HIT");
}

#[test]
fn a_seven_day_pace_past_the_cap_names_the_time_left() {
    // 60 percent after 3 of 7 days is 20 percent a day, so 40 left lasts 2 days.
    let lines = seven_day_lines(60.0, 3 * DAY_SECS, None);
    assert_eq!(lines.last().unwrap(), "! 7d cap in 2d", "{lines:?}");
    assert_eq!(lines[1], "7d 60% → 140%");
}

#[test]
fn a_seven_day_window_within_the_cap_adds_no_line() {
    // Line 1 and the line 3 projection print, so a fourth would show as a
    // longer output.
    for (used, elapsed, projection) in [
        (0.0, 3 * DAY_SECS, "7d 0% → 0%"),
        (49.9, 3 * DAY_SECS + DAY_SECS / 2, "7d 50% → 100%"),
    ] {
        let lines = seven_day_lines(used, elapsed, None);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1], projection, "{lines:?}");
    }
}

#[test]
fn a_seven_day_window_already_reset_adds_no_line() {
    let s = Scratch::new();
    let body = payload(
        &s.0,
        r#""rate_limits":{"seven_day":{"used_percentage":100,"resets_at":1000}}"#,
    );
    let out = strip_ansi(&text(&render(&body, &env_for(&s.0), BUDGET_NOW)));
    assert_eq!(out.lines().count(), 2, "{out:?}");
}

#[test]
fn expired_or_undated_windows_keep_the_three_line_layout() {
    // In FULL the 5 hour window reset long before the clock and the 7 day
    // window has no reset time, so neither can make a budget line.
    let s = Scratch::new();
    let body = payload(&s.0, FULL);
    let out = strip_ansi(&text(&render(&body, &env_for(&s.0), BUDGET_NOW)));
    assert_eq!(out.lines().count(), 3, "{out:?}");
}

#[test]
fn the_seven_day_alarm_survives_any_terminal_width() {
    for columns in [None, Some("5"), Some("not-a-number")] {
        let lines = seven_day_lines(100.0, 3 * DAY_SECS, columns);
        assert_eq!(lines.last().unwrap(), "! 7d CAP HIT", "{columns:?}");
    }
}

#[test]
fn the_budget_line_is_red_and_never_relies_on_colour_alone() {
    let s = Scratch::new();
    let body = payload(
        &s.0,
        &format!(
            r#""rate_limits":{{"seven_day":{{"used_percentage":100,"resets_at":{}}}}}"#,
            BUDGET_NOW + DAY_SECS
        ),
    );
    let out = text(&render(&body, &env_for(&s.0), BUDGET_NOW));
    assert!(
        out.ends_with(&format!("{RED}! 7d CAP HIT{RESET}\n")),
        "{out:?}"
    );
}

#[test]
fn a_reached_five_hour_cap_adds_a_fourth_line() {
    let lines = five_hour_lines(100.0, 3600);
    assert_eq!(lines.last().unwrap(), "! 5h CAP HIT", "{lines:?}");
}

#[test]
fn a_five_hour_pace_past_the_cap_names_the_time_left() {
    // 60 percent after 2 hours is 30 percent an hour, so 40 left lasts 1h20m.
    let lines = five_hour_lines(60.0, 2 * 3600);
    assert_eq!(lines.last().unwrap(), "! 5h cap in 1h20m", "{lines:?}");
}

#[test]
fn a_five_hour_window_under_an_hour_in_adds_no_line() {
    let lines = five_hour_lines(60.0, 1800);
    assert_eq!(lines.len(), 2, "{lines:?}");
}

#[test]
fn both_alarms_share_line_four_with_the_seven_day_first() {
    let lines = both_alarm_lines(None);
    assert_eq!(
        lines.last().unwrap(),
        "! 7d cap in 2d3h | ! 5h cap in 1h20m",
        "{lines:?}"
    );
}

#[test]
fn the_five_hour_alarm_is_dropped_whole_when_the_line_is_too_narrow() {
    // The joined line needs 36 columns; the 5h alarm has no short form.
    let both = "! 7d cap in 2d3h | ! 5h cap in 1h20m";
    let lines = both_alarm_lines(Some("36"));
    assert_eq!(lines.last().unwrap(), both, "{lines:?}");
    let lines = both_alarm_lines(Some("35"));
    assert_eq!(lines.last().unwrap(), "! 7d cap in 2d3h", "{lines:?}");
}

// ---- line 4: the Enterprise monthly spend limit ----------------------------

/// The Enterprise usage cache shape: no windows, a 1500.00 USD limit, 986.40
/// used, fetched at `FETCHED`.
const ENTERPRISE_CACHE: &str =
    include_str!("../../telemetry/tests/fixtures/spend/enterprise-usage-based.json");
/// `fetchedAtMs` of the fixture in seconds: 2026-09-03 UTC.
const FETCHED: i64 = 1_788_400_000;
const HOUR_SECS: i64 = 3600;
/// The 10d14h age of the owner's stale cache.
const STALE_AGE: i64 = 10 * DAY_SECS + 14 * HOUR_SECS;
/// The longest `.claude.json` that is read: 512 KiB.
const MAX_CONFIG_BYTES: usize = 512 * 1024;

/// Colour-stripped output lines for a payload at `now`, with `cache` as the
/// Claude config file and `budget` as `usage.budget.monthlyUsd` when given.
fn monthly_lines(
    cache: Option<&str>,
    budget: Option<u32>,
    members: &str,
    now: i64,
    columns: Option<&str>,
) -> Vec<String> {
    let s = Scratch::new();
    if let Some(cache) = cache {
        std::fs::write(s.0.join(".claude.json"), cache).unwrap();
    }
    if let Some(usd) = budget {
        let dir = s.0.join(".ae/playbook");
        std::fs::create_dir_all(&dir).unwrap();
        let body = format!(r#"{{"usage":{{"budget":{{"monthlyUsd":{usd}}}}}}}"#);
        std::fs::write(dir.join("config.json"), body).unwrap();
    }
    let body = payload(&s.0, members);
    let out = render(&body, &env_with_columns(&s.0, columns), now);
    strip_ansi(&text(&out))
        .lines()
        .map(str::to_string)
        .collect()
}

fn enterprise(budget: Option<u32>, age: i64) -> Vec<String> {
    monthly_lines(Some(ENTERPRISE_CACHE), budget, "", FETCHED + age, None)
}

#[test]
fn a_fresh_enterprise_cache_on_pace_to_pass_the_limit_alarms_with_the_time_left() {
    let lines = enterprise(None, HOUR_SECS);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $1,500 mo, cap in 1d",
        "{lines:?}"
    );
}

#[test]
fn a_lower_own_budget_is_the_limit_and_says_so() {
    let lines = enterprise(Some(1000), HOUR_SECS);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $1,000 mo budget, cap in <1m",
        "{lines:?}"
    );
    let lines = enterprise(Some(900), HOUR_SECS);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $900 mo budget CAP HIT",
        "{lines:?}"
    );
}

#[test]
fn a_stale_cache_shows_its_age_and_makes_no_projection() {
    let lines = enterprise(None, STALE_AGE);
    assert_eq!(
        lines.last().unwrap(),
        "acct $986 / $1,500 mo (10d14h old)",
        "{lines:?}"
    );
    let lines = enterprise(Some(1000), STALE_AGE);
    assert_eq!(
        lines.last().unwrap(),
        "acct $986 / $1,000 mo budget (10d14h old)",
        "{lines:?}"
    );
}

#[test]
fn a_stale_cache_over_an_own_budget_still_says_the_cap_was_hit() {
    // Spend only grows within a month, so a stale figure over the limit holds.
    let lines = enterprise(Some(900), STALE_AGE);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $900 mo budget CAP HIT (10d14h old)",
        "{lines:?}"
    );
}

#[test]
fn a_cache_from_an_earlier_month_adds_no_line() {
    let lines = enterprise(None, 40 * DAY_SECS);
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[test]
fn an_enterprise_seat_never_gets_a_five_hour_or_not_known_note() {
    for age in [HOUR_SECS, STALE_AGE] {
        let lines = enterprise(None, age).join("\n");
        assert!(
            !lines.contains("5h") && !lines.contains("not known"),
            "{lines}"
        );
    }
}

#[test]
fn a_missing_or_corrupt_config_file_adds_no_line() {
    for cache in [None, Some("{not json"), Some("{}")] {
        let lines = monthly_lines(cache, None, "", FETCHED + HOUR_SECS, None);
        assert_eq!(lines.len(), 1, "{cache:?} {lines:?}");
    }
}

/// The fixture padded with a string member to exactly `len` bytes.
fn padded(len: usize) -> String {
    let base = ENTERPRISE_CACHE.trim_end();
    let head = &base[..base.len() - 1];
    let fill = len - head.len() - r#","pad":"""#.len() - 1;
    format!(r#"{head},"pad":"{}"}}"#, "x".repeat(fill))
}

#[test]
fn a_config_file_over_the_size_cap_is_skipped_and_one_at_the_cap_is_read() {
    let at_cap = monthly_lines(
        Some(&padded(MAX_CONFIG_BYTES)),
        None,
        "",
        FETCHED + HOUR_SECS,
        None,
    );
    assert_eq!(at_cap.len(), 2, "{at_cap:?}");
    let over = monthly_lines(
        Some(&padded(MAX_CONFIG_BYTES + 1)),
        None,
        "",
        FETCHED + HOUR_SECS,
        None,
    );
    assert_eq!(over.len(), 1, "{over:?}");
}

#[test]
fn a_gateway_figure_on_stdin_wins_over_the_cache() {
    let now = FETCHED + HOUR_SECS;
    let members = format!(
        r#""rate_limits":{{"spend_limit":{{"used_percentage":82,"resets_at":{},"used_usd":410,"limit_usd":500,"period":"monthly"}}}}"#,
        now + 10 * DAY_SECS
    );
    let lines = monthly_lines(Some(ENTERPRISE_CACHE), None, &members, now, None);
    assert!(
        lines
            .last()
            .unwrap()
            .starts_with("! acct $410 / $500 mo, cap in"),
        "{lines:?}"
    );
}

#[test]
fn the_monthly_figure_drops_its_words_before_the_seven_day_alarm_goes() {
    let now = FETCHED + HOUR_SECS;
    let members = format!(
        r#""rate_limits":{{"seven_day":{{"used_percentage":60,"resets_at":{}}}}}"#,
        now + 7 * DAY_SECS - 275_400
    );
    let seven = "! 7d cap in 2d3h";
    let wide = monthly_lines(Some(ENTERPRISE_CACHE), None, &members, now, None);
    assert_eq!(
        wide.last().unwrap(),
        &format!("{seven} | ! acct $986 / $1,500 mo, cap in 1d")
    );
    let narrow = monthly_lines(Some(ENTERPRISE_CACHE), None, &members, now, Some("42"));
    assert_eq!(
        narrow.last().unwrap(),
        &format!("{seven} | ! acct $986 / $1,500 mo")
    );
    let tight = monthly_lines(Some(ENTERPRISE_CACHE), None, &members, now, Some("20"));
    assert_eq!(tight.last().unwrap(), seven);
}

#[test]
fn a_gateway_figure_needs_no_config_file_and_ignores_a_corrupt_one() {
    let now = FETCHED + HOUR_SECS;
    let members = format!(
        r#""rate_limits":{{"spend_limit":{{"used_percentage":82,"resets_at":{},"used_usd":600,"limit_usd":500,"period":"monthly"}}}}"#,
        now + 10 * DAY_SECS
    );
    for cache in [None, Some("{not json")] {
        let lines = monthly_lines(cache, None, &members, now, None);
        assert_eq!(
            lines.last().unwrap(),
            "! acct $600 / $500 mo CAP HIT",
            "{lines:?}"
        );
    }
}

#[test]
fn the_config_file_is_found_under_claude_config_dir_or_else_home() {
    let s = Scratch::new();
    let cfg = s.0.join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join(".claude.json"), ENTERPRISE_CACHE).unwrap();
    let home = s.0.to_str().unwrap();
    let body = payload(&s.0, "");
    let now = FETCHED + HOUR_SECS;
    let last = |pairs: Vec<(&str, &str)>| {
        let out = render(&body, &Env::from_pairs(pairs), now);
        strip_ansi(&text(&out)).lines().last().unwrap().to_string()
    };
    let moved = last(vec![
        ("HOME", home),
        ("CLAUDE_CONFIG_DIR", cfg.to_str().unwrap()),
    ]);
    assert_eq!(moved, "! acct $986 / $1,500 mo, cap in 1d");
    // With the variable unset the file is looked for under HOME, where it is not.
    let unset = last(vec![("HOME", home)]);
    assert_ne!(unset, moved);
    std::fs::write(s.0.join(".claude.json"), ENTERPRISE_CACHE).unwrap();
    assert_eq!(last(vec![("HOME", home)]), moved);
}

#[test]
fn a_cache_is_paced_from_its_fetch_time_not_from_now() {
    // 986.40 used 2d1h into the month, read 6 hours later against a 13000 limit.
    // Paced from the fetch the limit is passed. Paced from now it would only be
    // near, and the alarm would be lost.
    let big = ENTERPRISE_CACHE.replace("150000", "1300000");
    let lines = monthly_lines(Some(&big), None, "", FETCHED + 6 * HOUR_SECS, None);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $13,000 mo, cap in 25d",
        "{lines:?}"
    );
}

// ---- line 4: a manual budget against this machine's own spend --------------

use playbook::statusline::cost_store::{
    self, LOCAL_TOTAL_CACHE_SECONDS as LOCAL_TOTAL_TTL, LOCAL_TOTAL_FILE,
};
use playbook::usage::tz::Zone;

/// The cost the scratch home starts with, in whole dollars so the printed
/// figure is exact.
const SEEDED_COST: f64 = 15.0;
const MONTHLY_BUDGET: u32 = 1000;
const SEED_SESSION: &str = "seed";

fn costs_db(s: &Scratch) -> PathBuf {
    cost_store::cost_db(&s.0)
}

fn local_line(total: f64) -> String {
    format!("${total:.0}/${MONTHLY_BUDGET} mo budget (local)")
}

/// A home with `usage.budget.monthlyUsd` 1000 and, when `db` is set, one
/// session that cost `SEEDED_COST` at `FETCHED`.
fn local_home(db: bool) -> (Scratch, f64) {
    let s = Scratch::new();
    let dir = s.0.join(".ae/playbook");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config.json"),
        format!(r#"{{"usage":{{"budget":{{"monthlyUsd":{MONTHLY_BUDGET}}}}}}}"#),
    )
    .unwrap();
    if db {
        cost_store::record(&costs_db(&s), Zone::Utc, SEED_SESSION, SEEDED_COST, FETCHED);
    }
    (s, SEEDED_COST)
}

fn lines_of(s: &Scratch, now: i64) -> Vec<String> {
    lines_for(s, "", now)
}

/// The colour-stripped lines for a payload with the given members.
fn lines_for(s: &Scratch, members: &str, now: i64) -> Vec<String> {
    let body = payload(&s.0, members);
    strip_ansi(&text(&render(&body, &env_for(&s.0), now)))
        .lines()
        .map(str::to_string)
        .collect()
}

fn session_members(id: &str, cost: f64) -> String {
    format!(r#""session_id":"{id}","cost":{{"total_cost_usd":{cost}}}"#)
}

fn day_total(s: &Scratch) -> f64 {
    let conn = playbook_store::Connection::open(costs_db(s)).unwrap();
    conn.query_row("SELECT COALESCE(SUM(cost_usd), 0) FROM day_cost", [], |r| {
        r.get(0)
    })
    .unwrap()
}

#[test]
fn a_manual_budget_alone_shows_this_machines_spend_marked_local() {
    let (s, cost) = local_home(true);
    let lines = lines_of(&s, FETCHED + HOUR_SECS);
    assert!(
        lines.last().unwrap().starts_with(&local_line(cost)),
        "{lines:?}"
    );
}

#[test]
fn without_a_cost_database_a_manual_budget_still_shows_nothing() {
    let (s, _) = local_home(false);
    let lines = lines_of(&s, FETCHED + HOUR_SECS);
    assert!(!lines.join("\n").contains("mo budget"), "{lines:?}");
    assert!(!costs_db(&s).exists());
    assert!(!s.0.join(".ae/playbook/data/usage.db").exists());
}

#[test]
fn the_claude_cache_keeps_priority_over_local_spend() {
    let (s, _) = local_home(true);
    std::fs::write(s.0.join(".claude.json"), ENTERPRISE_CACHE).unwrap();
    let lines = lines_of(&s, FETCHED + HOUR_SECS);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $1,000 mo budget, cap in <1m",
        "{lines:?}"
    );
}

#[test]
fn the_gateway_reading_keeps_priority_over_local_spend() {
    let (s, _) = local_home(true);
    let now = FETCHED + HOUR_SECS;
    let members = format!(
        r#""rate_limits":{{"spend_limit":{{"used_percentage":82,"resets_at":{},"used_usd":410,"limit_usd":500,"period":"monthly"}}}}"#,
        now + 10 * DAY_SECS
    );
    let body = payload(&s.0, &members);
    let out = strip_ansi(&text(&render(&body, &env_for(&s.0), now)));
    assert!(out.contains("acct $410 / $500 mo"), "{out}");
    assert!(!out.contains("(local)"), "{out}");
}

#[test]
fn the_local_total_is_reused_within_its_ttl_without_reading_the_database() {
    let (s, cost) = local_home(true);
    let now = FETCHED + HOUR_SECS;
    assert!(lines_of(&s, now)
        .last()
        .unwrap()
        .starts_with(&local_line(cost)));
    assert!(s
        .0
        .join(".cache/statusline")
        .join(LOCAL_TOTAL_FILE)
        .is_file());
    let more = 7.0;
    cost_store::record(&costs_db(&s), Zone::Utc, "late", more, now);
    let hit = lines_of(&s, now + LOCAL_TOTAL_TTL - 1);
    assert!(
        hit.last().unwrap().starts_with(&local_line(cost)),
        "{hit:?}"
    );
    std::fs::remove_file(s.0.join(".cache/statusline").join(LOCAL_TOTAL_FILE)).unwrap();
    let miss = lines_of(&s, now + LOCAL_TOTAL_TTL);
    assert!(
        miss.last().unwrap().starts_with(&local_line(cost + more)),
        "{miss:?}"
    );
}

#[test]
fn a_render_after_the_ttl_shows_the_cost_a_render_wrote() {
    let (s, _) = local_home(false);
    let now = FETCHED + HOUR_SECS;
    let first = lines_for(&s, &session_members("a", 2.0), now);
    assert!(
        first.last().unwrap().starts_with(&local_line(2.0)),
        "{first:?}"
    );
    let cached = lines_for(&s, &session_members("a", 6.0), now + LOCAL_TOTAL_TTL - 1);
    assert!(
        cached.last().unwrap().starts_with(&local_line(2.0)),
        "{cached:?}"
    );
    let later = lines_for(&s, &session_members("a", 6.0), now + LOCAL_TOTAL_TTL);
    assert!(
        later.last().unwrap().starts_with(&local_line(6.0)),
        "{later:?}"
    );
    assert_eq!(day_total(&s), 6.0);
}

#[test]
fn two_sessions_add_up() {
    let (s, _) = local_home(false);
    let now = FETCHED + HOUR_SECS;
    lines_for(&s, &session_members("a", 2.0), now);
    let lines = lines_for(&s, &session_members("b", 3.0), now + LOCAL_TOTAL_TTL);
    assert!(
        lines.last().unwrap().starts_with(&local_line(5.0)),
        "{lines:?}"
    );
}

#[test]
fn a_render_without_a_session_or_a_cost_writes_nothing() {
    let (s, _) = local_home(false);
    let now = FETCHED + HOUR_SECS;
    lines_for(&s, r#""session_id":"a""#, now);
    lines_for(&s, r#""cost":{"total_cost_usd":4.0}"#, now);
    lines_for(&s, &session_members("a", 0.0), now);
    assert!(!costs_db(&s).exists());
}

#[test]
fn a_render_never_opens_or_changes_the_old_usage_database() {
    let (s, _) = local_home(true);
    let old = playbook::usage::data::usage_db(&s.0);
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"pbtop era bytes").unwrap();
    let before = std::fs::metadata(&old).unwrap().modified().unwrap();
    lines_for(&s, &session_members("a", 2.0), FETCHED + HOUR_SECS);
    assert_eq!(std::fs::read(&old).unwrap(), b"pbtop era bytes");
    assert_eq!(std::fs::metadata(&old).unwrap().modified().unwrap(), before);
}

#[test]
fn rows_written_by_hand_are_read_by_a_render() {
    let (s, _) = local_home(false);
    let now = FETCHED + HOUR_SECS;
    let conn = cost_store::open(&costs_db(&s)).unwrap();
    conn.execute(
        "INSERT INTO day_cost (session_id, day_start, cost_usd) VALUES ('x', ?1, 9.0)",
        [cost_store::month_start(Zone::Utc, now)],
    )
    .unwrap();
    let lines = lines_of(&s, now);
    assert!(
        lines.last().unwrap().starts_with(&local_line(9.0)),
        "{lines:?}"
    );
}

#[test]
fn the_new_month_starts_again_at_zero() {
    let (s, _) = local_home(false);
    let month_start = cost_store::month_start(Zone::Utc, FETCHED);
    let last_minute = month_start - 60;
    let first_minute = month_start + 60;
    lines_for(&s, &session_members("a", 4.0), last_minute);
    let old = lines_of(&s, last_minute + LOCAL_TOTAL_TTL);
    assert!(old.last().unwrap().starts_with(&local_line(4.0)), "{old:?}");
    let new = lines_for(&s, &session_members("a", 6.0), first_minute);
    assert!(new.last().unwrap().starts_with(&local_line(2.0)), "{new:?}");
}

#[test]
fn a_locked_cost_database_does_not_change_what_a_render_prints() {
    let (s, cost) = local_home(true);
    let now = FETCHED + HOUR_SECS;
    let conn = cost_store::open(&costs_db(&s)).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let lines = lines_for(&s, &session_members("a", 2.0), now);
    conn.execute_batch("ROLLBACK").unwrap();
    assert!(
        lines.last().unwrap().starts_with(&local_line(cost)),
        "{lines:?}"
    );
    assert_eq!(day_total(&s), cost);
}

#[test]
fn a_cost_database_that_is_not_sqlite_prints_without_a_total() {
    let (s, _) = local_home(false);
    let path = costs_db(&s);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"junk junk junk junk").unwrap();
    let lines = lines_for(&s, &session_members("a", 2.0), FETCHED + HOUR_SECS);
    assert!(!lines.join("\n").contains("mo budget"), "{lines:?}");
    assert_eq!(std::fs::read(&path).unwrap(), b"junk junk junk junk");
}

// ---- next message estimate on line 3 ---------------------------------------

const NEXT_NOW: i64 = 1_800_000_000;

/// One transcript record `age` seconds before `NEXT_NOW`.
fn transcript_record(age: i64, model: &str, write_5m: u64, write_1h: u64, read: u64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{}","message":{{"model":"{model}","usage":{{"input_tokens":3,"cache_creation_input_tokens":{},"cache_read_input_tokens":{read},"cache_creation":{{"ephemeral_5m_input_tokens":{write_5m},"ephemeral_1h_input_tokens":{write_1h}}}}}}}}}
"#,
        playbook_common::time::iso_utc(NEXT_NOW - age),
        write_5m + write_1h
    )
}

/// Line 3 for a payload with the given model id, usage counts and
/// transcript. `transcript` is `None` for an empty `transcript_path`,
/// `Some(None)` for a path to a missing file and `Some(Some(record))` for a
/// one record file.
fn next_line(
    model_id: &str,
    counts: (i64, i64, i64),
    transcript: Option<Option<String>>,
) -> String {
    let s = Scratch::new();
    let path = match transcript {
        None => String::new(),
        Some(None) => s.0.join("missing.jsonl").display().to_string(),
        Some(Some(record)) => {
            let p = s.0.join("t.jsonl");
            std::fs::write(&p, record).unwrap();
            p.display().to_string()
        }
    };
    let model = if model_id.is_empty() {
        String::new()
    } else {
        format!(r#""model":{{"id":"{model_id}"}},"#)
    };
    let (input, create, read) = counts;
    let body = payload(
        &s.0,
        &format!(
            r#"{model}"transcript_path":"{path}","context_window":{{"current_usage":{{"input_tokens":{input},"cache_creation_input_tokens":{create},"cache_read_input_tokens":{read}}}}},"cost":{{"total_cost_usd":1.2345}}"#
        ),
    );
    let out = text(&render(&body, &env_for(&s.0), NEXT_NOW));
    assert!(!out.contains("/min"), "{out:?}");
    out.lines().nth(1).unwrap_or_default().to_string()
}

#[test]
fn line_three_shows_the_next_message_estimate_by_cache_state() {
    const OPUS: &str = "claude-opus-4-8";
    let sep = format!("{DIM} | {RESET}");
    let cost = format!("{ORANGE}$1.2345{RESET}");
    let cache = format!("{sep}{DIM}Cache{RESET} {GREEN}100%{RESET}");
    let warm = format!("{cost} {DIM}(next ≥$0.10, warm 1m left){RESET}{cache}");
    let unknown = format!("{cost} {DIM}(next ≥$0.10){RESET}{cache}");
    let ctx = (0, 0, 200_000);
    let rec = |age, model: &str, w5, w1| Some(Some(transcript_record(age, model, w5, w1, 200_000)));
    let cases: Vec<(&str, String, String)> = vec![
        (
            "warm, 5m tier",
            next_line(OPUS, ctx, rec(240, OPUS, 1000, 0)),
            warm.clone(),
        ),
        (
            "cold, 5m tier",
            next_line(OPUS, ctx, rec(600, OPUS, 1000, 0)),
            format!("{cost} {RED}! cold cache, next ≥$1.25{RESET}{cache}"),
        ),
        (
            "warm, 1h tier",
            next_line(OPUS, ctx, rec(600, OPUS, 0, 1000)),
            format!("{cost} {DIM}(next ≥$0.10, warm 50m left){RESET}{cache}"),
        ),
        (
            "transcript file missing",
            next_line(OPUS, ctx, Some(None)),
            unknown.clone(),
        ),
        (
            "transcript path empty",
            next_line(OPUS, ctx, None),
            unknown.clone(),
        ),
        (
            "model switch",
            next_line("claude-sonnet-5", ctx, rec(240, OPUS, 0, 0)),
            format!("{cost} {RED}! cold cache, next ≥$0.50{RESET}{cache}"),
        ),
        (
            "no cache write in the transcript",
            next_line(OPUS, ctx, rec(240, OPUS, 0, 0)),
            unknown.clone(),
        ),
        (
            "all counts zero",
            next_line(OPUS, (0, 0, 0), rec(240, OPUS, 1000, 0)),
            cost.clone(),
        ),
        (
            "negative input tokens clamp to zero",
            next_line(OPUS, (-5, 0, 200_000), rec(240, OPUS, 1000, 0)),
            warm.clone(),
        ),
        (
            "unpriced model",
            next_line("claude-opus-4-9", ctx, rec(240, "claude-opus-4-9", 1000, 0)),
            format!("{cost}{cache}"),
        ),
        (
            "no stdin model id falls back to the transcript",
            next_line("", ctx, rec(240, OPUS, 1000, 0)),
            warm,
        ),
    ];
    for (name, got, want) in cases {
        assert_eq!(got, want, "{name}");
    }
}

// ---- line 3: where each window lands at its reset --------------------------

/// The line 3 text of a payload that carries only `rate_limits` members: the
/// second line, since line 2 has nothing to say.
fn window_line(members: &str) -> String {
    let lines = budget_lines(members, None);
    lines.get(1).cloned().unwrap_or_default()
}

/// The coloured output for the given `rate_limits` members at a fixed clock.
fn coloured(members: &str) -> String {
    let s = Scratch::new();
    let body = payload(&s.0, &format!(r#""rate_limits":{{{members}}}"#));
    text(&render(&body, &env_for(&s.0), BUDGET_NOW))
}

#[test]
fn the_five_hour_window_shows_where_it_lands_and_when_it_resets() {
    // 30 percent after 2 hours is 15 an hour, so 3 more hours land at 75.
    // The clock is 13:46 UTC, so the window resets at 16:46.
    let line = window_line(&window("five_hour", 30.0, 2 * 3600, FIVE_HOURS_SECS));
    assert_eq!(line, "5h 30% → 75% at 16:46");
}

#[test]
fn the_seven_day_window_shows_where_it_lands_even_when_low() {
    // 30 percent after 3 days is 10 a day, so 4 more days land at 70.
    let line = window_line(&window("seven_day", 30.0, 3 * DAY_SECS, SEVEN_DAYS_SECS));
    assert_eq!(line, "7d 30% → 70%");
}

#[test]
fn both_windows_project_side_by_side() {
    let members = format!(
        "{},{}",
        window("five_hour", 30.0, 2 * 3600, FIVE_HOURS_SECS),
        window("seven_day", 30.0, 3 * DAY_SECS, SEVEN_DAYS_SECS),
    );
    assert_eq!(
        window_line(&members),
        "5h 30% → 75% at 16:46 | 7d 30% → 70%"
    );
}

#[test]
fn a_projection_past_the_cap_is_red_and_one_under_it_is_not() {
    // 60 percent after 2 hours lands at 150.
    let over = coloured(&window("five_hour", 60.0, 2 * 3600, FIVE_HOURS_SECS));
    assert!(over.contains(&format!("{RED}150%{RESET}")), "{over:?}");
    let under = coloured(&window("five_hour", 30.0, 2 * 3600, FIVE_HOURS_SECS));
    assert!(!under.contains(RED), "{under:?}");
}

#[test]
fn a_very_large_projection_is_capped_in_the_text() {
    // 50 percent after 1 hour of 7 days lands far past any useful number.
    let line = window_line(&window("seven_day", 50.0, 3600, SEVEN_DAYS_SECS));
    assert_eq!(line, "7d 50% → >999%");
}

#[test]
fn a_window_under_an_hour_in_keeps_the_countdown_and_no_projection() {
    let line = window_line(&window("five_hour", 30.0, 1800, FIVE_HOURS_SECS));
    assert_eq!(line, "5h 30% (4h30m left)");
}

#[test]
fn a_reached_window_shows_no_projection() {
    let lines = seven_day_lines(100.0, 3 * DAY_SECS, None);
    assert!(!lines.join("\n").contains('→'), "{lines:?}");
}

#[test]
fn a_reached_five_hour_window_keeps_percent_and_countdown_without_projection() {
    let text = five_hour_lines(100.0, 2 * 3600).join("\n");
    assert!(text.contains("100%") && text.contains("left"), "{text:?}");
    assert!(!text.contains('→'), "{text:?}");
}

#[test]
fn a_window_just_under_the_cap_still_projects() {
    let text = five_hour_lines(99.9, 2 * 3600).join("\n");
    assert!(text.contains('→'), "{text:?}");
}

#[test]
fn no_rate_limits_means_no_window_segments() {
    let line = window_line("");
    assert!(!line.contains("5h") && !line.contains("7d"), "{line:?}");
}

/// Line 3, colour stripped, for a session with the given transcript record
/// and both windows on pace: the 5 hour window at 30 percent after 2 hours
/// and the 7 day one at 30 percent after 3 days, at `NEXT_NOW`.
fn cache_and_projection_line(record: String) -> String {
    let s = Scratch::new();
    let path = s.0.join("t.jsonl");
    std::fs::write(&path, record).unwrap();
    let body = payload(
        &s.0,
        &format!(
            r#""model":{{"id":"claude-opus-4-8"}},"transcript_path":"{}","context_window":{{"current_usage":{{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":200000}}}},"cost":{{"total_cost_usd":1.2345}},"rate_limits":{{"five_hour":{{"used_percentage":30,"resets_at":{}}},"seven_day":{{"used_percentage":30,"resets_at":{}}}}}"#,
            path.display(),
            NEXT_NOW + 3 * 3600,
            NEXT_NOW + 4 * DAY_SECS
        ),
    );
    let out = strip_ansi(&text(&render(&body, &env_for(&s.0), NEXT_NOW)));
    out.lines().nth(1).unwrap_or_default().to_string()
}

/// Asserts `line` holds `cache` and then the two projections, in that order.
fn assert_cache_before_projections(line: &str, cache: &str) {
    let projections = "5h 30% → 75% at 11:00 | 7d 30% → 70%";
    let at_cache = line.find(cache);
    let at_projections = line.find(projections);
    assert!(at_cache.is_some() && at_projections.is_some(), "{line:?}");
    assert!(at_cache < at_projections, "{line:?}");
}

#[test]
fn a_warm_cache_stays_on_line_three_before_the_projections() {
    let line =
        cache_and_projection_line(transcript_record(240, "claude-opus-4-8", 1000, 0, 200_000));
    assert_cache_before_projections(&line, "(next ≥$0.10, warm 1m left)");
}

#[test]
fn a_cold_cache_stays_on_line_three_before_the_projections() {
    let line =
        cache_and_projection_line(transcript_record(600, "claude-opus-4-8", 1000, 0, 200_000));
    assert_cache_before_projections(&line, "! cold cache, next ≥$1.25");
}

// ---- line 4: this chat beside the account spend ---------------------------

/// A payload member with this chat's cost.
fn chat_cost(usd: f64) -> String {
    format!(r#""cost":{{"total_cost_usd":{usd}}}"#)
}

/// Colour-stripped lines for the Enterprise cache fixture and `members` an
/// hour after its fetch.
fn enterprise_with(members: &str, columns: Option<&str>) -> Vec<String> {
    monthly_lines(
        Some(ENTERPRISE_CACHE),
        None,
        members,
        FETCHED + HOUR_SECS,
        columns,
    )
}

#[test]
fn the_chat_cost_sits_before_the_account_spend_and_limit() {
    let lines = enterprise_with(&chat_cost(1.2), None);
    assert_eq!(
        lines.last().unwrap(),
        "chat $1.20 | ! acct $986 / $1,500 mo, cap in 1d",
        "{lines:?}"
    );
}

#[test]
fn the_chat_cost_sits_beside_a_gateway_figure() {
    let now = FETCHED + HOUR_SECS;
    let members = format!(
        r#"{},"rate_limits":{{"spend_limit":{{"used_percentage":41,"resets_at":{},"used_usd":412,"limit_usd":1000,"period":"monthly"}}}}"#,
        chat_cost(1.2),
        now + 27 * DAY_SECS
    );
    let lines = monthly_lines(None, None, &members, now, None);
    // 412 dollars two days into the month is on pace to pass 1,000.
    assert_eq!(
        lines.last().unwrap(),
        "chat $1.20 | ! acct $412 / $1,000 mo, cap in 3d",
        "{lines:?}"
    );
}

#[test]
fn a_narrow_terminal_shortens_the_account_words_then_drops_the_chat() {
    let at = |columns: &str| {
        enterprise_with(&chat_cost(1.2), Some(columns))
            .last()
            .unwrap()
            .clone()
    };
    assert_eq!(at("47"), "chat $1.20 | ! acct $986 / $1,500 mo, cap in 1d");
    assert_eq!(at("46"), "chat $1.20 | ! acct $986 / $1,500 mo");
    assert_eq!(at("36"), "chat $1.20 | ! acct $986 / $1,500 mo");
    assert_eq!(at("35"), "! acct $986 / $1,500 mo");
}

#[test]
fn no_account_figure_means_no_chat_segment() {
    let lines = monthly_lines(None, None, &chat_cost(1.2), FETCHED + HOUR_SECS, None);
    assert!(!lines.join("\n").contains("chat"), "{lines:?}");
}

#[test]
fn a_zero_chat_cost_leaves_only_the_account_figure() {
    let lines = enterprise_with(&chat_cost(0.0), None);
    assert_eq!(
        lines.last().unwrap(),
        "! acct $986 / $1,500 mo, cap in 1d",
        "{lines:?}"
    );
}

#[test]
fn local_spend_against_a_manual_budget_gets_no_chat_segment() {
    let (s, _) = local_home(true);
    let body = payload(&s.0, &chat_cost(1.2));
    let out = strip_ansi(&text(&render(&body, &env_for(&s.0), FETCHED + HOUR_SECS)));
    assert!(out.contains("(local)"), "{out}");
    assert!(!out.contains("chat"), "{out}");
}

#[test]
fn the_account_segment_never_shows_the_email_or_names_in_the_config_file() {
    let with_person = ENTERPRISE_CACHE.replacen(
        r#""oauthAccount":{"#,
        r#""oauthAccount":{"emailAddress":"sentinel@example.com","displayName":"Sentinel Person","organizationName":"Sentinel Org","#,
        1,
    );
    let out = monthly_lines(
        Some(&with_person),
        None,
        &chat_cost(1.2),
        FETCHED + HOUR_SECS,
        None,
    )
    .join("\n");
    assert!(out.contains("acct $986"), "{out}");
    assert!(!out.contains("Sentinel") && !out.contains('@'), "{out}");
}

// ---- line 3: the cache state Claude Code sends on stdin --------------------

/// Line 3, colour stripped, at `NEXT_NOW` for an Opus session with a 200,000
/// token context, the `prompt_cache` members given (none when `None`), and a
/// transcript whose last 5 minute cache write was 240 seconds ago, which on
/// its own says 1 minute is left.
fn stdin_cache_line(prompt_cache: Option<&str>) -> String {
    let s = Scratch::new();
    let path = s.0.join("t.jsonl");
    let record = transcript_record(240, "claude-opus-4-8", 1000, 0, 200_000);
    std::fs::write(&path, record).unwrap();
    let cache = prompt_cache.map_or(String::new(), |c| format!(r#","prompt_cache":{{{c}}}"#));
    let body = payload(
        &s.0,
        &format!(
            r#""model":{{"id":"claude-opus-4-8"}},"transcript_path":"{}","context_window":{{"current_usage":{{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":200000}}}},"cost":{{"total_cost_usd":1.2345}}{cache}"#,
            path.display()
        ),
    );
    let out = strip_ansi(&text(&render(&body, &env_for(&s.0), NEXT_NOW)));
    out.lines().nth(1).unwrap_or_default().to_string()
}

#[test]
fn a_warm_stdin_cache_counts_down_in_seconds_under_a_minute() {
    let line = stdin_cache_line(Some(&format!(
        r#""warm":true,"caching_observed":true,"ttl":"5m","expires_at":{},"recache_tokens_if_cold":200000"#,
        NEXT_NOW + 45
    )));
    assert!(
        line.starts_with("$1.2345 (next ≥$0.10, warm 45s left)"),
        "{line:?}"
    );
}

#[test]
fn a_cold_stdin_cache_prices_its_recache_tokens_at_the_ttl_write() {
    // 100,000 tokens at the Opus 1h write price is $1.00.
    let line = stdin_cache_line(Some(&format!(
        r#""warm":false,"caching_observed":true,"ttl":"1h","expires_at":{},"recache_tokens_if_cold":100000"#,
        NEXT_NOW - 10
    )));
    assert!(
        line.starts_with("$1.2345 ! cold cache, next ≥$1.00"),
        "{line:?}"
    );
}

#[test]
fn a_stdin_cache_with_no_expiry_is_cold_at_the_context_size() {
    let line = stdin_cache_line(Some(
        r#""warm":false,"caching_observed":true,"ttl":"5m","expires_at":null,"recache_tokens_if_cold":null"#,
    ));
    assert!(
        line.starts_with("$1.2345 ! cold cache, next ≥$1.25"),
        "{line:?}"
    );
}

#[test]
fn without_a_stdin_cache_the_transcript_decides() {
    let line = stdin_cache_line(None);
    assert!(
        line.starts_with("$1.2345 (next ≥$0.10, warm 1m left)"),
        "{line:?}"
    );
}

// ---- the usage probe ---------------------------------------------------------

/// `fetchedAtMs` of `ENTERPRISE_CACHE`.
const FIXTURE_FETCHED_MS: &str = "1788400000000";
const MILLIS: i64 = 1000;
const TWO_HOURS: i64 = 2 * AN_HOUR;
const HALF_HOUR: i64 = AN_HOUR / 2;
/// Past the hourly wait by more than one-second file times can move.
const PAST_THE_WAIT: i64 = AN_HOUR + 120;
const FORTY_DAYS: i64 = 40 * DAY_SECS;
/// How long a test waits to be sure a probe did not start.
const NO_PROBE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const PROBE_PREFIX: &str = "usage-probe-";
/// Args file name for a call that carries no `CLAUDE_CONFIG_DIR`.
const NO_CONFIG_NAME: &str = "no-config";
const PROBE_SETTINGS: &str =
    r#"{"disableAllHooks":true,"env":{"CLAUDE_CODE_ENABLE_TELEMETRY":"0"}}"#;
const PROBE_ARGS: [&str; 8] = [
    "-p",
    "/usage",
    "--output-format",
    "json",
    "--no-session-persistence",
    "--strict-mcp-config",
    "--settings",
    PROBE_SETTINGS,
];

fn cache_fetched(now: i64, age: i64) -> String {
    ENTERPRISE_CACHE.replace(FIXTURE_FETCHED_MS, &((now - age) * MILLIS).to_string())
}

/// A scratch home, a counting `claude` stub and helpers to render against it.
struct Probe {
    s: Scratch,
    stub: PathBuf,
}

impl Probe {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let s = Scratch::new();
        let stub = s.0.join("probe-stub");
        std::fs::create_dir_all(&stub).unwrap();
        let script = format!(
            "#!/bin/sh\nname=$(basename \"${{CLAUDE_CONFIG_DIR:-{NO_CONFIG_NAME}}}\")\n\
             echo \"call|$CLAUDE_CONFIG_DIR|$HOME\" >> '{d}/calls'\n\
             printf '%s\\n' \"$@\" > \"{d}/args-$name\"\n\
             pwd -P > \"{d}/cwd-$name\"\n\
             [ -e '{d}/fail' ] && exit 1\n\
             echo '{{}}'\n",
            d = stub.display()
        );
        let claude = stub.join("claude");
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        for dir in ["/usr/bin", "/bin"] {
            assert!(
                !Path::new(dir).join("claude").exists(),
                "a real claude is on the test PATH"
            );
        }
        Probe { s, stub }
    }

    fn home(&self) -> &Path {
        &self.s.0
    }

    fn cache_dir(&self) -> PathBuf {
        self.home().join(".cache/statusline")
    }

    fn fail_file(&self) -> PathBuf {
        self.stub.join("fail")
    }

    /// An env whose `PATH` holds the stub. `config` is `CLAUDE_CONFIG_DIR`.
    fn env(&self, config: Option<&Path>, extra: &[(&str, &str)]) -> Env {
        let home = self.home().to_str().unwrap().to_string();
        let path = format!("{}:/usr/bin:/bin", self.stub.display());
        let mut pairs = vec![
            ("HOME".to_string(), home.clone()),
            ("PWD".to_string(), home),
            ("PATH".to_string(), path),
            ("STATUSLINE_SHOW_GIT".to_string(), "false".to_string()),
            ("PLAYBOOK_TELEMETRY_TZ".to_string(), "utc".to_string()),
        ];
        if let Some(config) = config {
            pairs.push((
                "CLAUDE_CONFIG_DIR".to_string(),
                config.to_str().unwrap().to_string(),
            ));
        }
        pairs.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Env::from_pairs(pairs)
    }

    fn write_cache(&self, config_dir: &Path, body: &str) {
        std::fs::create_dir_all(config_dir).unwrap();
        std::fs::write(config_dir.join(".claude.json"), body).unwrap();
    }

    fn entries(&self, suffix: &str) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(self.cache_dir())
            .map(|dir| dir.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        found.retain(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with(PROBE_PREFIX) && name.ends_with(suffix)
        });
        found.sort();
        found
    }

    /// Renders at `at`, then waits until no probe lock remains.
    fn render(&self, env: &Env, at: i64) -> String {
        let input = payload(self.home(), "");
        let out = text(&render(&input, env, at));
        let start = std::time::Instant::now();
        while !self.entries(".json.lock").is_empty() {
            assert!(start.elapsed() < REFRESH_DEADLINE, "probe never finished");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        out
    }

    /// Each call as `[config tag, HOME]`; every call must carry this home.
    fn calls(&self) -> Vec<String> {
        let body = std::fs::read_to_string(self.stub.join("calls")).unwrap_or_default();
        body.lines()
            .map(|line| {
                let parts: Vec<&str> = line.split('|').collect();
                assert_eq!(parts[0], "call", "{line}");
                assert_eq!(parts[2], self.home().to_str().unwrap(), "{line}");
                parts[1].to_string()
            })
            .collect()
    }

    fn lines_of(&self, file: &str) -> Vec<String> {
        std::fs::read_to_string(self.stub.join(file))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn config_name(config: &Path) -> String {
        config.file_name().unwrap().to_string_lossy().into_owned()
    }
}

#[test]
fn a_stale_spend_cache_runs_one_hooks_off_probe_in_a_private_empty_folder() {
    use std::os::unix::fs::PermissionsExt;
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    p.write_cache(p.home(), &cache_fetched(now, TWO_HOURS));
    let env = p.env(Some(p.home()), &[]);
    p.render(&env, now);
    assert_eq!(p.calls(), [p.home().to_str().unwrap()]);

    let name = Probe::config_name(p.home());
    assert_eq!(p.lines_of(&format!("args-{name}")), PROBE_ARGS);
    let settings: serde_json::Value = serde_json::from_str(PROBE_ARGS[7]).unwrap();
    assert_eq!(settings["disableAllHooks"], true);
    assert_eq!(settings["env"]["CLAUDE_CODE_ENABLE_TELEMETRY"], "0");

    let work = p.cache_dir().join("usage-probe-work");
    let want = work.canonicalize().unwrap();
    assert_eq!(p.lines_of(&format!("cwd-{name}")), [want.to_str().unwrap()]);
    assert_eq!(
        std::fs::metadata(&work).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
}

#[test]
fn the_probe_runs_at_most_once_an_hour_even_when_the_cache_stays_old() {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    p.write_cache(p.home(), &cache_fetched(now, TWO_HOURS));
    let env = p.env(Some(p.home()), &[]);
    p.render(&env, now);
    p.render(&env, now);
    p.render(&env, now + HALF_HOUR);
    assert_eq!(p.calls().len(), 1);
}

/// A home that must not probe, then the change that must make it probe.
fn assert_no_probe_until(
    tag: &str,
    cache: Option<String>,
    extra: &[(&str, &str)],
    fix: impl FnOnce(&Probe, i64) -> Env,
) {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    if let Some(cache) = cache {
        p.write_cache(p.home(), &cache);
    }
    p.render(&p.env(Some(p.home()), extra), now);
    assert!(p.calls().is_empty(), "{tag}");
    assert!(
        std::fs::read_dir(p.cache_dir()).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(PROBE_PREFIX)
        }),
        "{tag}: nothing of the probe may exist"
    );
    let env = fix(&p, now);
    p.render(&env, now);
    assert_eq!(p.calls().len(), 1, "{tag}: the control must probe");
}

#[test]
fn no_probe_starts_for_a_fresh_cache_a_disabled_flag_or_no_usable_spend() {
    let stale = |now: i64| cache_fetched(now, TWO_HOURS);
    let now = playbook::common::time::now_secs();
    assert_no_probe_until(
        "fresh",
        Some(cache_fetched(now, HALF_HOUR)),
        &[],
        |p, now| {
            p.write_cache(p.home(), &stale(now));
            p.env(Some(p.home()), &[])
        },
    );
    assert_no_probe_until(
        "flag off",
        Some(stale(now)),
        &[("STATUSLINE_USAGE_PROBE", "false")],
        |p, _| p.env(Some(p.home()), &[]),
    );
    let old = stale(now);
    let no_spend = [
        ("absent", None),
        (
            "disabled",
            Some(old.replace("\"enabled\":true", "\"enabled\":false")),
        ),
        (
            "zero limit",
            Some(old.replace("\"amount_minor\":150000", "\"amount_minor\":0")),
        ),
    ];
    for (tag, cache) in no_spend {
        assert_no_probe_until(tag, cache, &[], |p, now| {
            p.write_cache(p.home(), &stale(now));
            p.env(Some(p.home()), &[])
        });
    }
}

#[test]
fn a_cache_from_before_this_month_probes() {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    p.write_cache(p.home(), &cache_fetched(now, FORTY_DAYS));
    p.render(&p.env(Some(p.home()), &[]), now);
    assert_eq!(p.calls().len(), 1);
}

#[test]
fn a_failed_probe_waits_an_hour_and_a_good_one_clears_the_marker() {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    p.write_cache(p.home(), &cache_fetched(now, TWO_HOURS));
    std::fs::write(p.fail_file(), "").unwrap();
    let env = p.env(Some(p.home()), &[]);
    p.render(&env, now);
    assert_eq!(p.calls().len(), 1);
    assert_eq!(p.entries(".json.failed").len(), 1);
    p.render(&env, now + HALF_HOUR);
    assert_eq!(p.calls().len(), 1, "a failed probe must not repeat early");
    std::fs::remove_file(p.fail_file()).unwrap();
    p.render(&env, now + PAST_THE_WAIT);
    assert_eq!(p.calls().len(), 2);
    assert!(p.entries(".json.failed").is_empty());
}

#[test]
fn a_probe_already_in_flight_is_not_started_twice() {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    p.write_cache(p.home(), &cache_fetched(now, TWO_HOURS));
    let env = p.env(Some(p.home()), &[]);
    p.render(&env, now);
    let cache = p.entries(".json").pop().expect("a probe cache file");
    std::fs::remove_file(&cache).unwrap();
    let lock = with_suffix(&cache, ".lock");
    std::fs::write(&lock, "").unwrap();
    let input = payload(p.home(), "");
    render(&input, &env, playbook::common::time::now_secs());
    std::thread::sleep(NO_PROBE_WAIT);
    assert_eq!(p.calls().len(), 1);
    assert!(lock.exists());
    std::fs::remove_file(&lock).unwrap();
}

#[test]
fn each_claude_config_has_its_own_hourly_limit() {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    let a = p.home().join("cfg-a");
    let b = p.home().join("cfg-b");
    for config in [&a, &b] {
        p.write_cache(config, &cache_fetched(now, TWO_HOURS));
        p.render(&p.env(Some(config), &[]), now);
    }
    assert_eq!(p.entries(".json").len(), 2);
    assert_eq!(p.calls(), [a.to_str().unwrap(), b.to_str().unwrap()]);
}

#[test]
fn without_claude_config_dir_the_probe_targets_the_home_config() {
    let p = Probe::new();
    let now = playbook::common::time::now_secs();
    p.write_cache(p.home(), &cache_fetched(now, TWO_HOURS));
    p.render(&p.env(None, &[]), now);
    assert_eq!(p.calls(), [""]);
    assert_eq!(p.lines_of(&format!("args-{NO_CONFIG_NAME}")), PROBE_ARGS);
}

#[test]
fn with_no_claude_on_the_path_the_line_is_the_same_and_nothing_is_left() {
    let p = Probe::new();
    let now = FETCHED + TWO_HOURS;
    p.write_cache(p.home(), ENTERPRISE_CACHE);
    let bare = |flag: Option<&str>| {
        let home = p.home().to_str().unwrap();
        let mut pairs = vec![
            ("HOME", home),
            ("CLAUDE_CONFIG_DIR", home),
            ("PWD", home),
            ("PATH", "/usr/bin:/bin"),
            ("STATUSLINE_SHOW_GIT", "false"),
            ("PLAYBOOK_TELEMETRY_TZ", "utc"),
        ];
        if let Some(flag) = flag {
            pairs.push(("STATUSLINE_USAGE_PROBE", flag));
        }
        Env::from_pairs(pairs)
    };
    let input = payload(p.home(), "");
    let with = strip_ansi(&text(&render(&input, &bare(None), now)));
    let without = strip_ansi(&text(&render(&input, &bare(Some("false")), now)));
    assert_eq!(with, without);
    assert!(p.entries("").is_empty());
}
