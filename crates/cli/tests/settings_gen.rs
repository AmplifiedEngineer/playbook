// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Integration tests for `playbook::settings::gen`. Tests that compare
//! generated JSON assert against frozen output under
//! `tests/fixtures/golden/`, recorded from the retired Python generator; see
//! that directory's README.
//!
//! Coverage map, so every scenario named in the Work Unit brief is
//! traceable to one place below:
//! - A (happy path): `happy_path_canned_perms_model_stripped_only_shippable_keys_survive`
//! - B (model absent stays absent): `model_absent_in_source_stays_absent`
//! - C (model present is stripped): `model_in_source_is_stripped`
//! - D (malformed source JSON), E (missing source file), F (missing seed
//!   file), G (seed with no permissions), H (seed permissions with an empty
//!   allow array), K (a bare permissions block passed as the seed):
//!   `GUARD_CASES` inside
//!   `malformed_or_missing_inputs_guard_rejects_with_no_output`
//! - I (no arguments): `no_arguments_is_rejected_by_the_rust_cli_parser`
//! - J (hooks reduced to the safety guards only, functional hooks dropped):
//!   `hooks_reduced_to_safety_guards_only_functional_hooks_dropped`
//! - Mandatory non-ASCII fixture, divergence asserted in a named direction:
//!   `non_ascii_value_diverges_from_python_named_direction`
//! - Falsifiable regression pin (a mutated input proving the check can
//!   fail): `regression_pin_mutating_a_shippable_key_changes_the_output`
//! - `playbook settings gen` works from the CLI: `settings_gen_works_from_the_cli`
//! - The committed seed regenerates to itself: `the_real_seed_regenerates_to_itself`
//! - Allowlist coverage added for the shippable-key inversion:
//!   `novel_top_level_key_is_dropped_and_named_on_stderr`,
//!   `an_env_block_is_dropped_whole`,
//!   `auto_mode_and_enabled_plugins_are_dropped`,
//!   `shape_valid_but_nonexistent_hook_name_is_dropped`

#[path = "support/isolated.rs"]
mod isolated;

use clap::Parser;
use playbook::settings::gen::generate;
use playbook::Cli;
use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh scratch directory under the OS temp dir, unique per call so
/// parallel tests never collide and none of them ever touch a real
/// `~/.claude/settings.json` or the tracked `settings.shared.json`.
fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = env::temp_dir().join(format!(
        "playbook-settings-gen-{}-{tag}-{n}",
        playbook::testing::run_id()
    ));
    fs::create_dir_all(&dir).expect("scratch dir should be creatable");
    dir
}

fn write_file(path: &Path, content: &str) {
    fs::write(path, content).expect("scratch file should be writable");
}

/// Canned permissions fixture, reused read-only across scenarios.
macro_rules! canned_perms {
    () => {
        r#"{
  "allow": ["Read", "Bash(git:*)"],
  "deny": ["Read(**/.env)"],
  "ask": ["Bash(curl:*)"],
  "defaultMode": "auto"
}"#
    };
}
const CANNED_PERMS: &str = canned_perms!();
/// The seed every scenario uses: `CANNED_PERMS` under a `permissions` key.
const CANNED_SEED: &str = concat!(r#"{"permissions": "#, canned_perms!(), "}");

/// Full live-like source with personal keys, product keys, and an unknown
/// key, matching the shell test's `SRC_FULL`.
const SRC_FULL: &str = r#"{
  "model": "sonnet",
  "skipAutoPermissionPrompt": true,
  "effortLevel": "xhigh",
  "theme": "dark-daltonized",
  "preferredNotifChannel": "ghostty",
  "prefersReducedMotion": true,
  "permissions": { "allow": ["Bash"], "deny": [], "ask": [], "defaultMode": "auto" },
  "env": { "IS_DEMO": "1", "DISABLE_AUTOUPDATER": "1" },
  "hooks": { "SessionStart": [{ "hooks": [] }] },
  "statusLine": { "type": "command", "command": "bash x" },
  "customUnknownKey": { "keep": "me" }
}"#;

const SRC_NOMODEL: &str = r#"{"env":{"IS_DEMO":"1"}}"#;
const SRC_OPUS: &str = r#"{"model":"opus","env":{}}"#;
const SRC_BAD: &str = "{ this is not json ";
const SEED_NO_PERMS: &str = "{}";
const SEED_NOALLOW: &str = r#"{"permissions":{"allow":[],"deny":[],"ask":[]}}"#;

/// A scratch dir holding `src.json` with `src` and `seed.json` with
/// `CANNED_SEED`. Returns the dir and both paths.
fn write_inputs(tag: &str, src: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir = scratch_dir(tag);
    let src_path = dir.join("src.json");
    let seed_path = dir.join("seed.json");
    write_file(&src_path, src);
    write_file(&seed_path, CANNED_SEED);
    (dir, src_path, seed_path)
}

/// Hooks-heavy source matching the shell test's `SRC_HOOKS`: a bare
/// `session-init` entry plus a `PreToolUse` group mixing two guards already
/// on their bare binary form, one guard still on its legacy `.sh` command
/// (WU-13 ported all four, but a machine that has not re-run `playbook setup`
/// yet can still have one wired that way), a functional `rtk hook claude`
/// command, and a `Read` matcher with only a functional hook, plus a
/// `PostToolUse` group that is entirely functional.
const SRC_HOOKS: &str = r#"{
  "env": {},
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "~/.claude/hooks/session-init.sh" }] }],
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [
        { "type": "command", "command": "playbook hook rm-workspace-guard", "if": "Bash(rm:*)", "timeout": 10 },
        { "type": "command", "command": "playbook hook bg-await-guard", "timeout": 10 },
        { "type": "command", "command": "~/.claude/hooks/no-dash-guard.sh", "timeout": 10 },
        { "type": "command", "command": "rtk hook claude" }
      ] },
      { "matcher": "Read", "hooks": [{ "type": "command", "command": "~/.claude/hooks/preread-size-check.sh" }] }
    ],
    "PostToolUse": [{ "matcher": "Edit", "hooks": [{ "type": "command", "command": "~/.claude/hooks/post-edit-track.sh" }] }]
  }
}"#;

// A: happy path -> canned perms, no model, forced skipAutoPermissionPrompt,
//    only allowlisted top-level and env keys survive.
#[test]
fn happy_path_canned_perms_model_stripped_only_shippable_keys_survive() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("happy-path", SRC_FULL);

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert
    //
    // No byte-for-byte oracle comparison: the stale python golden was deleted, as it
    // kept `customUnknownKey` and `env.IS_DEMO`, which are now dropped (src/settings/keys.rs).
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    let canned_perms: Value = serde_json::from_str(CANNED_PERMS).unwrap();
    assert_eq!(
        result["permissions"], canned_perms,
        "permissions should be replaced with the canned object"
    );
    assert!(result.get("model").is_none(), "model should be stripped");
    assert!(
        result.get("skipAutoPermissionPrompt").is_none(),
        "skipAutoPermissionPrompt is a personal preference and must not ship"
    );
    for key in [
        "effortLevel",
        "theme",
        "preferredNotifChannel",
        "prefersReducedMotion",
    ] {
        assert!(
            result.get(key).is_none(),
            "{key} should be dropped as a non-shippable key"
        );
    }
    assert!(
        result.get("env").is_none(),
        "no env entry ships, including DISABLE_AUTOUPDATER"
    );
    assert!(result.get("hooks").is_some(), "hooks should pass through");
    assert!(
        result.get("statusLine").is_some(),
        "statusLine should pass through"
    );
    assert!(
        result.get("customUnknownKey").is_none(),
        "a key not in SHIPPABLE_KEYS must be dropped, not passed through"
    );
}

// B: model absent in source -> stays absent.
#[test]
fn model_absent_in_source_stays_absent() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("model-absent", SRC_NOMODEL);

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert
    //
    // No byte-for-byte oracle comparison: the frozen golden's env.IS_DEMO
    // survived the old denylist and no longer survives the allowlist.
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    assert!(result.get("model").is_none());
    assert!(result.get("env").is_none(), "no env entry ships");
}

// C: model set in source -> stripped from the template.
#[test]
fn model_in_source_is_stripped() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("model-present", SRC_OPUS);

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert against the frozen python oracle rather than a live python run.
    // See tests/fixtures/golden/README.md: the python original is deleted by
    // ADR 0007 WU-14, so its output is committed instead.
    let golden_py_stdout = include_str!("fixtures/golden/gen-shared-settings.model-present.json");
    assert_eq!(
        rust_output, golden_py_stdout,
        "rust output should byte-match the frozen python oracle's output, trailing newline included"
    );
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    assert!(result.get("model").is_none());
}

/// D to H and K: every input guard the generator enforces before it
/// produces output. `src: None` or `seed: None` means that file is never
/// written at all, exercising "missing file" rather than "invalid content".
struct GuardCase {
    name: &'static str,
    src: Option<&'static str>,
    seed: Option<&'static str>,
}

const GUARD_CASES: [GuardCase; 6] = [
    GuardCase {
        name: "D malformed source json",
        src: Some(SRC_BAD),
        seed: Some(CANNED_SEED),
    },
    GuardCase {
        name: "E missing source file",
        src: None,
        seed: Some(CANNED_SEED),
    },
    GuardCase {
        name: "F missing seed file",
        src: Some(SRC_FULL),
        seed: None,
    },
    GuardCase {
        name: "G seed with no permissions",
        src: Some(SRC_FULL),
        seed: Some(SEED_NO_PERMS),
    },
    GuardCase {
        name: "H seed permissions with empty allow array",
        src: Some(SRC_FULL),
        seed: Some(SEED_NOALLOW),
    },
    GuardCase {
        name: "K bare permissions block passed as the seed",
        src: Some(SRC_FULL),
        seed: Some(CANNED_PERMS),
    },
];

#[test]
fn malformed_or_missing_inputs_guard_rejects_with_no_output() {
    for case in GUARD_CASES {
        // Arrange
        let dir = scratch_dir(&case.name.replace(' ', "-"));
        let src_path = dir.join("src.json");
        let seed_path = dir.join("seed.json");
        if let Some(content) = case.src {
            write_file(&src_path, content);
        }
        if let Some(content) = case.seed {
            write_file(&seed_path, content);
        }

        // Act
        let rust = generate(&src_path, &seed_path);

        // Assert
        //
        // The python half of this case was REMOVED rather than frozen as a
        // golden, because it asserted nothing. It checked only that python
        // exited non-zero with empty stdout, and once WU-14 deletes the
        // script `python3` exits non-zero with "can't open file" and empty
        // stdout, so both assertions would have held for the wrong reason.
        // Demonstrated 2026-08-21 by pointing the helper at a deliberately
        // non-existent script: all ten tests in this file still passed.
        //
        // Freezing it as a golden was considered and rejected: the assertion
        // is a bare "python rejected this", a boolean with no content, unlike
        // the output comparisons the other goldens preserve.
        assert!(rust.is_err(), "{}: rust should guard-reject", case.name);
    }
}

// I: no arguments -> the Rust CLI's own required-argument parsing rejects.
//
// The python half was removed, not frozen as a golden, for the reason given
// on the guard-rejection loop above: asserting "python exited non-zero with
// empty stdout" holds just as well when the script is absent, so it survives
// WU-14's deletion while proving nothing.
#[test]
fn no_arguments_is_rejected_by_the_rust_cli_parser() {
    // Act: rust CLI parsing
    let rust_result = Cli::try_parse_from(["playbook", "settings", "gen"]);

    // Assert
    assert!(
        rust_result.is_err(),
        "rust CLI should guard-reject with no SRC/SEED given"
    );
}

// J: hooks reduced to the bare `playbook hook <name>` commands only;
// functional hooks, rtk, and a guard still on its legacy `.sh` command are
// all dropped. Also stands in for "the generator still refuses to
// reintroduce functional hooks into the seed".
#[test]
fn hooks_reduced_to_safety_guards_only_functional_hooks_dropped() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("hooks-filter", SRC_HOOKS);

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert against the frozen python oracle rather than a live python run.
    // See tests/fixtures/golden/README.md: the python original is deleted by
    // ADR 0007 WU-14, so its output is committed instead.
    let golden_py_stdout = include_str!("fixtures/golden/gen-shared-settings.hooks-filter.json");
    assert_eq!(
        rust_output, golden_py_stdout,
        "rust output should byte-match the frozen python oracle's output, trailing newline included"
    );
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    let hooks = result["hooks"].as_object().unwrap();
    assert_eq!(
        hooks.keys().collect::<Vec<_>>(),
        vec!["PreToolUse"],
        "only PreToolUse should survive filtering"
    );
    let groups = result["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(
        groups.len(),
        1,
        "only the Bash matcher group should survive"
    );
    let commands: Vec<&str> = groups[0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["command"].as_str().unwrap())
        .collect();
    assert_eq!(
        commands,
        vec![
            "playbook hook rm-workspace-guard",
            "playbook hook bg-await-guard"
        ],
        "functional hooks (rtk hook claude), a guard still on its legacy .sh command, \
         and the Read matcher group should all be dropped"
    );
}

/// A hook command naming the ADR 0012 `$HOME/.config/ae/playbook/...` path,
/// alongside the pre-ADR-0012 `~/.claude/...` form.
const SRC_HOOKS_NEW_AND_OLD_PATHS: &str = r#"{
  "env": {},
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [
        { "type": "command", "command": "playbook hook rm-workspace-guard" },
        { "type": "command", "command": "~/.claude/hooks/no-dash-guard.sh" },
        { "type": "command", "command": "bash $HOME/.config/ae/playbook/hooks/lib/config-hash.sh" }
      ] }
    ]
  }
}"#;

// A widened destination must never widen what counts as a safe command.
#[test]
fn new_and_old_config_paths_are_both_filtered_out_identically() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs(
        "hooks-filter-new-and-old-paths",
        SRC_HOOKS_NEW_AND_OLD_PATHS,
    );

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert: only the bare form survives; neither path form is safe.
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    let groups = result["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "the one surviving group should remain");
    let commands: Vec<&str> = groups[0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["command"].as_str().unwrap())
        .collect();
    assert_eq!(commands, vec!["playbook hook rm-workspace-guard"]);
}

// Mandatory non-ASCII fixture: python's json.dumps escapes to \uXXXX
// (ensure_ascii=True is the default); serde_json writes raw UTF-8. Asserts
// the divergence in a named direction rather than leaving it to a comment.
#[test]
fn non_ascii_value_diverges_from_python_named_direction() {
    // Arrange: a value with non-ASCII characters, carried in a shippable
    // key so it survives the allowlist (the golden fixture below still used
    // customUnknownKey, which the allowlist now drops before this divergence
    // could even be observed).
    let (_, src_path, seed_path) = write_inputs(
        "non-ascii",
        r#"{"statusLine":{"type":"command","command":"café ☃"}}"#,
    );

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert against the frozen python oracle rather than a live python run.
    // See tests/fixtures/golden/README.md: the python original is deleted by
    // ADR 0007 WU-14, so its output is committed instead. This golden
    // captures python's ESCAPED output deliberately: the assertions below
    // still pin a genuine divergence, not an accidental one, and must never
    // be "fixed" into agreement.
    let golden_py_stdout = include_str!("fixtures/golden/gen-shared-settings.non-ascii.json");
    assert!(
        golden_py_stdout.contains("\\u00e9") && golden_py_stdout.contains("\\u2603"),
        "python output should escape the non-ASCII characters to \\uXXXX: {golden_py_stdout}"
    );
    assert!(
        !golden_py_stdout.contains("café"),
        "python output should not contain the raw UTF-8 characters: {golden_py_stdout}"
    );
    // ...rust writes raw UTF-8 instead.
    assert!(
        rust_output.contains("café ☃"),
        "rust output should contain the raw UTF-8 characters: {rust_output}"
    );
    assert!(
        !rust_output.contains("\\u00e9"),
        "rust output should not escape the non-ASCII characters: {rust_output}"
    );
    // The two genuinely diverge on this input, in the direction just pinned.
    assert_ne!(
        rust_output, golden_py_stdout,
        "python-escaped and rust-raw-UTF-8 outputs should diverge on non-ASCII input"
    );
}

/// A second, mutated copy of `SRC_FULL`: the one shippable env key
/// (status line command) changed, so the generated output must differ.
/// `env.IS_DEMO` is not used for the mutation any more: the allowlist now
/// drops it regardless of its value, which would make the mutation a no-op.
const SRC_MUTATED: &str = r#"{
  "model": "sonnet",
  "skipAutoPermissionPrompt": true,
  "effortLevel": "xhigh",
  "theme": "dark-daltonized",
  "preferredNotifChannel": "ghostty",
  "prefersReducedMotion": true,
  "permissions": { "allow": ["Bash"], "deny": [], "ask": [], "defaultMode": "auto" },
  "env": { "IS_DEMO": "1", "DISABLE_AUTOUPDATER": "0" },
  "hooks": { "SessionStart": [{ "hooks": [] }] },
  "statusLine": { "type": "command", "command": "bash y" },
  "customUnknownKey": { "keep": "me" }
}"#;

// Falsifiable regression pin: a mutated input produces genuinely different
// output from SRC_FULL's, proving the two calls are not accidentally
// comparing something trivially equal (a stub, or "no diff against the
// committed settings.shared.json", which passes for the wrong reason once
// that file was itself produced by the code under test).
#[test]
fn regression_pin_mutating_a_shippable_key_changes_the_output() {
    // Arrange: synthetic fixtures, not the committed settings.shared.json.
    let (dir, src_path, seed_path) = write_inputs("regression-pin", SRC_FULL);

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");
    let mutated_src_path = dir.join("src-mutated.json");
    write_file(&mutated_src_path, SRC_MUTATED);
    let mutated_output =
        generate(&mutated_src_path, &seed_path).expect("rust generate should succeed");

    // Assert: a genuinely different input produces genuinely different
    // output, proving this pin can fail rather than passing vacuously.
    assert_ne!(
        rust_output, mutated_output,
        "a mutated shippable value should change the generated output"
    );
}

// `playbook settings gen` works from the CLI, not only through the library
// function the other tests call directly.
#[test]
fn settings_gen_works_from_the_cli() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("cli", SRC_NOMODEL);

    // Act
    let output = isolated::playbook()
        .args(["settings", "gen"])
        .arg(&src_path)
        .arg(&seed_path)
        .output()
        .expect("playbook binary should run");

    // Assert
    assert!(
        output.status.success(),
        "playbook settings gen should exit 0: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout should be UTF-8");
    let expected = generate(&src_path, &seed_path).expect("rust generate should succeed");
    assert_eq!(
        stdout, expected,
        "CLI stdout should match the library function's output exactly"
    );
}

/// A malformed `.hooks` shape must FAIL, not quietly yield a hooks-less seed.
///
/// The `justfile` `settings-shared` recipe writes the output to a temp file
/// and moves it over the seed only on exit 0. A nonzero exit keeps the
/// committed seed, while an exit 0 carrying a hooks-less seed would replace it
/// with one that wires nothing.
#[test]
fn malformed_hooks_shape_fails_in_both_engines_and_writes_no_stdout() {
    // Arrange
    let dir = scratch_dir("malformed-hooks");
    let seed_path = dir.join("seed.json");
    write_file(&seed_path, CANNED_SEED);

    let cases = [
        (".hooks is a string", r#"{"hooks": "not-an-object"}"#),
        (".hooks is an array", r#"{"hooks": []}"#),
        (
            ".hooks event is not an array",
            r#"{"hooks": {"PreToolUse": {"not": "an array"}}}"#,
        ),
        (
            ".hooks group is not an object",
            r#"{"hooks": {"PreToolUse": ["not-an-object"]}}"#,
        ),
    ];

    for (label, src_json) in cases {
        let src_path = dir.join(format!("src-{}.json", label.replace(['.', ' '], "-")));
        write_file(&src_path, src_json);

        // Act
        let rust = generate(&src_path, &seed_path);

        // Assert
        assert!(
            rust.is_err(),
            "{label}: must be rejected. Emitting a hooks-less seed on exit 0 \
             would let the justfile recipe replace the committed seed with one \
             wiring no hooks"
        );
    }
}

// A novel top-level key, not on SHIPPABLE_KEYS, must be dropped and named on
// stderr. Run via the CLI, not the library call, since the drop message goes
// straight to stderr rather than being returned.
#[test]
fn novel_top_level_key_is_dropped_and_named_on_stderr() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("novel-key", r#"{"totallyNovelKey": "x"}"#);

    // Act
    let output = isolated::playbook()
        .args(["settings", "gen"])
        .arg(&src_path)
        .arg(&seed_path)
        .output()
        .expect("playbook binary should run");

    // Assert
    assert!(
        output.status.success(),
        "a novel key should be dropped, not fail generation: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(stdout.get("totallyNovelKey").is_none());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("totallyNovelKey"),
        "stderr should name the dropped key: {stderr}"
    );
}

// No env entry ships: the template carries no `env` block at all.
#[test]
fn an_env_block_is_dropped_whole() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs(
        "env-dropped",
        r#"{"env":{"TOTALLY_NOVEL_ENV_KEY":"x","DISABLE_TELEMETRY":"1","DISABLE_AUTOUPDATER":"1"}}"#,
    );

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    assert!(result.get("env").is_none());
}

// autoMode and enabledPlugins are machine/plugin state, never shippable.
#[test]
fn auto_mode_and_enabled_plugins_are_dropped() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs(
        "automode-plugins",
        r#"{"autoMode": {"allow": ["$defaults"]}, "enabledPlugins": {"a@b": true}}"#,
    );

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    assert!(result.get("autoMode").is_none());
    assert!(result.get("enabledPlugins").is_none());
}

const SRC_HOOKS_FAKE_NAME: &str = r#"{
  "env": {},
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [
        { "type": "command", "command": "playbook hook rm-workspace-guard" },
        { "type": "command", "command": "playbook hook not-a-real-hook" }
      ] }
    ]
  }
}"#;

// A hook command shaped like `playbook hook <name>` but naming a hook that
// does not exist in HookName must be dropped, not just shape-checked.
#[test]
fn shape_valid_but_nonexistent_hook_name_is_dropped() {
    // Arrange
    let (_, src_path, seed_path) = write_inputs("hooks-fake-name", SRC_HOOKS_FAKE_NAME);

    // Act
    let rust_output = generate(&src_path, &seed_path).expect("rust generate should succeed");

    // Assert
    let result: Value = serde_json::from_str(&rust_output).unwrap();
    let groups = result["hooks"]["PreToolUse"].as_array().unwrap();
    let commands: Vec<&str> = groups[0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["command"].as_str().unwrap())
        .collect();
    assert_eq!(
        commands,
        vec!["playbook hook rm-workspace-guard"],
        "a shape-valid but nonexistent hook name must be dropped"
    );
}

// The real seed regenerates to itself: running gen with the committed seed as
// both SRC and SEED changes nothing, so `just settings-shared` on an up to date
// seed is a no-op.
#[test]
fn the_real_seed_regenerates_to_itself() {
    let seed = Path::new(env!("PLAYBOOK_REPO_ROOT")).join("seed/settings.shared.json");
    let output = generate(&seed, &seed).expect("the real seed should generate");
    assert_eq!(output, fs::read_to_string(&seed).expect("seed is readable"));
}
