// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Behavioural tests for the `preread-edit-check` and `preread-size-check`
//! PreToolUse hooks, Rust ports of the retired shell original and
//! the retired shell original. Every assertion in
//! the retired shell tests has
//! a counterpart here. Each test spawns the built `playbook` binary with a
//! JSON payload on stdin and a scratch `HOME`, the same way the bash suites
//! invoke the python scripts with `HOME="$WORK"`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh, unique scratch directory for one test, so parallel test threads
/// never collide on the same path.
fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "playbook-hooks-preread-{tag}-{}-{n}",
        playbook::testing::run_id()
    ));
    fs::create_dir_all(&dir).expect("scratch dir should be creatable");
    // Canonical, so a path under it is already what the hook resolves it to.
    // The temp dir itself is a symlink on macOS (`/var` and `/tmp`).
    fs::canonicalize(&dir).expect("scratch dir should resolve")
}

/// A file path inside this test's own scratch dir. The hook resolves the path
/// through `abspath`, which canonicalises it only when its parent exists, so a
/// shared fixed path like `/tmp/x/file.py` behaved differently depending on
/// whether anything on the machine had ever created `/tmp/x`.
fn target(home: &Path, name: &str) -> String {
    home.join("proj").join(name).to_string_lossy().into_owned()
}

/// Run `playbook hook <name>` with `stdin_json` piped in and `HOME` pointed
/// at `home`.
fn run_hook(name: &str, home: &Path, stdin_json: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_playbook"))
        .env_remove("CI")
        .env_remove("PLAYBOOK_HEADLESS")
        .args(["hook", name])
        .env("HOME", home)
        .env_remove("HOOK_INPUT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("playbook binary should spawn");
    child
        .stdin
        .as_mut()
        .expect("stdin should be piped")
        .write_all(stdin_json.as_bytes())
        .expect("writing stdin should succeed");
    child.wait_with_output().expect("playbook should exit")
}

fn stdout_string(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout should be valid UTF-8")
}

fn stderr_string(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr should be valid UTF-8")
}

mod preread_edit_check {
    use super::*;

    /// Attempts allowed for a seed and run to land inside one wall-clock
    /// second. Bounded so a pathological clock fails loudly instead of looping.
    const CLOCK_STRADDLE_RETRIES: u32 = 10;

    fn payload(session_id: &str, file_path: &str) -> String {
        format!(r#"{{"session_id":"{session_id}","tool_input":{{"file_path":"{file_path}"}}}}"#)
    }

    /// Write a single-record edits.jsonl for `session_id` under `home`,
    /// mirroring the bash suite's `seed()` helper.
    fn seed_edits(home: &Path, session_id: &str, path: &str, ts: i64) {
        let dir = home
            .join(".config")
            .join("ae")
            .join("playbook")
            .join("runtime")
            .join(session_id);
        fs::create_dir_all(&dir).expect("session dir should be creatable");
        fs::write(
            dir.join("edits.jsonl"),
            format!(r#"{{"path":"{path}","ts":{ts}}}"#),
        )
        .expect("edits.jsonl should be writable");
    }

    fn now() -> i64 {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap()
    }

    /// Write raw `edits.jsonl` content for `session_id` under `home`, for
    /// scenarios that need more than one record or a non-integer `ts`,
    /// which `seed_edits` above cannot express.
    fn seed_edits_raw(home: &Path, session_id: &str, content: &str) {
        let dir = home
            .join(".config")
            .join("ae")
            .join("playbook")
            .join("runtime")
            .join(session_id);
        fs::create_dir_all(&dir).expect("session dir should be creatable");
        fs::write(dir.join("edits.jsonl"), content).expect("edits.jsonl should be writable");
    }

    #[test]
    fn recent_edit_nudges_with_age() {
        // Arrange: this exact file was edited 2 minutes ago.
        let home = scratch_dir("edit-recent");
        seed_edits(&home, "pec", &target(&home, "file.py"), now() - 120);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains("2m ago"),
            "expected a 2m ago nudge, got: {out}"
        );
    }

    #[test]
    fn nudge_emits_a_valid_pretooluse_additional_context_object() {
        // Arrange
        let home = scratch_dir("edit-shape");
        seed_edits(&home, "pec", &target(&home, "file.py"), now() - 120);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        let out = stdout_string(&output);
        let parsed: serde_json::Value =
            serde_json::from_str(out.trim()).expect("stdout should be valid JSON");
        assert_eq!(
            parsed["hookSpecificOutput"]["hookEventName"], "PreToolUse",
            "unexpected shape: {out}"
        );
        assert!(
            parsed["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "additionalContext should carry the nudge message: {out}"
        );
    }

    #[test]
    fn edit_older_than_the_window_stays_silent() {
        // Arrange: 31 minutes ago, one minute past the 30 minute window.
        let home = scratch_dir("edit-outside-window");
        seed_edits(&home, "pec", &target(&home, "file.py"), now() - 1860);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "should stay silent outside the window"
        );
    }

    #[test]
    fn unrelated_path_stays_silent() {
        // Arrange: the only edit on record is a different file.
        let home = scratch_dir("edit-unrelated-path");
        seed_edits(&home, "pec", &target(&home, "other.py"), now() - 60);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "should stay silent for an unrelated path"
        );
    }

    #[test]
    fn seconds_scale_age_renders_as_n_seconds_ago() {
        // Arrange
        let home = scratch_dir("edit-seconds-scale");
        seed_edits(&home, "pec", &target(&home, "file.py"), now() - 10);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains("s ago"),
            "expected a seconds-scale age, got: {out}"
        );
    }

    #[test]
    fn no_edits_file_is_a_silent_no_op() {
        // Arrange: the session directory exists (created by the hook itself
        // via session_dir), but no edits.jsonl was ever written.
        let home = scratch_dir("edit-no-file");

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        assert!(output.status.success(), "exit code should be 0");
        assert_eq!(stdout_string(&output), "");
    }

    #[test]
    fn edit_just_inside_the_1800s_window_still_nudges() {
        // Arrange: 1750 seconds ago, close to but short of the 1800s window.
        // Not the exact 1799s boundary: parallel test threads spawning
        // subprocesses can add enough scheduling delay between seeding and
        // the hook reading its own clock to flip a razor-thin margin.
        let home = scratch_dir("edit-window-inside");
        seed_edits(&home, "pec", &target(&home, "file.py"), now() - 1750);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains("Edit/Write"),
            "expected a nudge just inside the window, got: {out}"
        );
    }

    #[test]
    fn edit_at_the_1800s_window_boundary_stays_silent() {
        // Arrange: exactly 1800 seconds ago; the python source compares with
        // strict `<`, so the boundary itself is excluded.
        let home = scratch_dir("edit-window-boundary");
        seed_edits(&home, "pec", &target(&home, "file.py"), now() - 1800);

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "the window boundary itself should not nudge"
        );
    }

    #[test]
    fn float_ts_inside_window_still_nudges() {
        // Arrange: a JSON float ts, the same as python's plain arithmetic
        // (`now - rec.get("ts", 0)`) would accept, since python does not
        // care whether the number is an int or a float.
        let home = scratch_dir("edit-float-ts");
        let ts = now() as f64 - 120.5;
        seed_edits_raw(
            &home,
            "pec",
            &format!(r#"{{"path":"{}","ts":{ts}}}"#, target(&home, "file.py")),
        );

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains("Edit/Write"),
            "a float ts inside the window should still nudge, got: {out}"
        );
    }

    #[test]
    fn string_ts_record_does_not_abandon_a_later_match() {
        // Arrange: the first record for this path carries a non-numeric
        // "ts". In python that makes `now - rec.get("ts", 0)` raise and
        // abandon the whole scan via the outer except, silently missing the
        // later, genuinely matching record. This port must keep scanning
        // instead and still nudge on that later record.
        let home = scratch_dir("edit-string-ts");
        let recent = now() - 90;
        seed_edits_raw(
            &home,
            "pec",
            &format!(
                "{{\"path\":\"{p}\",\"ts\":\"garbage\"}}\n{{\"path\":\"{p}\",\"ts\":{recent}}}\n",
                p = target(&home, "file.py")
            ),
        );

        // Act
        let output = run_hook(
            "preread-edit-check",
            &home,
            &payload("pec", &target(&home, "file.py")),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains("Edit/Write"),
            "a later valid record should still nudge despite an earlier malformed ts, got: {out}"
        );
    }

    /// the retired shell original renders the age as seconds below
    /// 60, minutes below 3600, hours otherwise. Confirmed against the
    /// python original's own formula for these values rather than assumed
    /// from the Rust formula alone: `python3 -c "for d in (59,60): print('%ds
    /// ago' % d if d < 60 else '%dm ago' % (d // 60))"` prints `59s ago`,
    /// `1m ago`.
    ///
    /// Only the seconds-to-minutes transition (59/60) is reachable here: the
    /// nudge only fires for a match inside `WINDOW` (1800s, 30 minutes,
    /// the retired shell original), so `format_ago`'s minutes-to-hours
    /// transition at 3600s can never actually be hit by this hook in either
    /// language and cannot be pinned through its black-box behaviour.
    #[test]
    fn format_ago_scale_transitions_match_the_python_original() {
        let cases: [(i64, &str); 2] = [(59, "59s ago"), (60, "1m ago")];

        for (delta, expected) in cases {
            // The hook reads its own clock after this test seeds the file, so a
            // wall-clock tick in that gap turns delta 59 into 60 and the case
            // renders "1m ago". No clock seam exists to remove the race: the
            // hook calls SystemTime::now() directly, matching the python
            // original, and adding one to the Rust alone would be an
            // undocumented divergence from the spec this port must match.
            //
            // Sampling now() either side brackets the hook's own read, so equal
            // samples prove it saw the same second and the delta is exact.
            let mut settled = None;
            for attempt in 1..=CLOCK_STRADDLE_RETRIES {
                // Arrange
                let started = now();
                let home = scratch_dir(&format!("edit-format-ago-{delta}-{attempt}"));
                seed_edits(&home, "pec", &target(&home, "file.py"), started - delta);

                // Act
                let output = run_hook(
                    "preread-edit-check",
                    &home,
                    &payload("pec", &target(&home, "file.py")),
                );

                if now() == started {
                    settled = Some(stdout_string(&output));
                    break;
                }
            }

            // Assert
            let out = settled.expect(
                "every attempt straddled a second boundary, so the hook never \
                 observed the seeded delta exactly; suspect the clock or the \
                 machine rather than a formatting regression",
            );
            assert!(
                out.contains(expected),
                "delta {delta}s should render as '{expected}', got: {out}"
            );
        }
    }
}

mod preread_size_check {
    use super::*;

    /// `{"tool_input":{"file_path":"<path>"<extra>}}`, matching the bash
    /// suite's `payload()` helper.
    fn payload(file_path: &str, extra: &str) -> String {
        format!(r#"{{"tool_input":{{"file_path":"{file_path}"{extra}}}}}"#)
    }

    /// A file with exactly `n` lines, each terminated by a newline, matching
    /// `seq 1 N` (line count = newline count).
    fn write_numbered_lines(path: &Path, n: usize) {
        let content: String = (1..=n).map(|i| format!("{i}\n")).collect();
        fs::write(path, content).expect("fixture file should be writable");
    }

    /// A file with `bytes` total bytes and no newlines at all.
    fn write_bytes_no_newlines(path: &Path, bytes: usize) {
        fs::write(path, "a".repeat(bytes)).expect("fixture file should be writable");
    }

    fn write_text(path: &Path, content: &str) {
        fs::write(path, content).expect("fixture file should be writable");
    }

    #[test]
    fn large_non_allowlisted_file_is_denied_with_counts() {
        // Arrange
        let home = scratch_dir("size-large-denied");
        let big = home.join("big.log");
        write_numbered_lines(&big, 1500);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(big.to_str().unwrap(), ""),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains(r#""permissionDecision":"deny""#),
            "should deny, got: {out}"
        );
        assert!(
            out.contains("1500 lines"),
            "should report the line count, got: {out}"
        );
    }

    #[test]
    fn file_over_the_byte_limit_is_denied_with_a_bounded_line_count() {
        // Arrange: 5000 lines of 80 bytes, 400 KB, past both limits.
        let home = scratch_dir("size-huge-denied");
        let big = home.join("huge.log");
        write_text(&big, &format!("{}\n", "x".repeat(79)).repeat(5000));

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(big.to_str().unwrap(), ""),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(out.contains(r#""permissionDecision":"deny""#), "{out}");
        assert!(out.contains("over 500 lines / 400000 bytes"), "{out}");
    }

    #[test]
    fn small_file_passes() {
        // Arrange
        let home = scratch_dir("size-small-passes");
        let small = home.join("small.txt");
        write_text(&small, "a\nb\nc\n");

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(small.to_str().unwrap(), ""),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "a small file should pass silently"
        );
    }

    #[test]
    fn allowlisted_large_file_passes() {
        // Arrange
        let home = scratch_dir("size-allowlisted-passes");
        let package_json = home.join("package.json");
        write_numbered_lines(&package_json, 1500);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(package_json.to_str().unwrap(), ""),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "an allowlisted file should pass even when large"
        );
    }

    #[test]
    fn explicit_offset_bypasses_the_guard() {
        // Arrange
        let home = scratch_dir("size-offset-bypass");
        let big = home.join("big.log");
        write_numbered_lines(&big, 1500);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(big.to_str().unwrap(), r#","offset":10"#),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "an explicit offset should bypass the guard"
        );
    }

    #[test]
    fn explicit_limit_bypasses_the_guard() {
        // Arrange
        let home = scratch_dir("size-limit-bypass");
        let big = home.join("big.log");
        write_numbered_lines(&big, 1500);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(big.to_str().unwrap(), r#","limit":50"#),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "an explicit limit should bypass the guard"
        );
    }

    #[test]
    fn missing_file_is_a_silent_no_op() {
        // Arrange
        let home = scratch_dir("size-missing-file");
        let missing = home.join("does-not-exist");

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(missing.to_str().unwrap(), ""),
        );

        // Assert
        assert!(output.status.success(), "exit code should be 0");
        assert!(
            !stderr_string(&output).contains("panicked"),
            "should never panic"
        );
        assert_eq!(stdout_string(&output), "");
    }

    #[test]
    fn tsconfig_glob_allowlist_matches() {
        // Arrange: tsconfig.build.json matches the tsconfig.*.json glob.
        let home = scratch_dir("size-tsconfig-glob");
        let tsconfig = home.join("tsconfig.build.json");
        write_numbered_lines(&tsconfig, 1500);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(tsconfig.to_str().unwrap(), ""),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "tsconfig.*.json glob should allowlist it"
        );
    }

    /// Table-driven over several allowlisted basenames, each backed by an
    /// oversized fixture, so the allowlist bypass is pinned across more than
    /// the one or two names the bash suite happens to cover.
    #[test]
    fn allowlisted_basenames_never_deny() {
        // Arrange, Act, Assert
        let names = [
            "README.md",
            "Cargo.lock",
            ".gitignore",
            "Makefile",
            "go.sum",
        ];
        for name in names {
            let home = scratch_dir(&format!("size-allowlist-{name}"));
            let fixture = home.join(name);
            write_numbered_lines(&fixture, 1500);

            let output = run_hook(
                "preread-size-check",
                &home,
                &payload(fixture.to_str().unwrap(), ""),
            );

            assert_eq!(
                stdout_string(&output),
                "",
                "{name} is allowlisted and should never be denied"
            );
        }
    }

    #[test]
    fn exactly_500_lines_passes() {
        // Arrange: at the line limit, not over it.
        let home = scratch_dir("size-line-limit-at");
        let fixture = home.join("at-limit.log");
        write_numbered_lines(&fixture, 500);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(fixture.to_str().unwrap(), ""),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "500 lines is at the limit, not over it"
        );
    }

    #[test]
    fn exactly_501_lines_denies() {
        // Arrange: one line past the limit.
        let home = scratch_dir("size-line-limit-over");
        let fixture = home.join("over-limit.log");
        write_numbered_lines(&fixture, 501);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(fixture.to_str().unwrap(), ""),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains("501 lines"),
            "should deny one line past the limit, got: {out}"
        );
    }

    #[test]
    fn exactly_60000_bytes_passes() {
        // Arrange: at the byte limit, with a line count nowhere near its own
        // limit, so only the byte threshold is on trial.
        let home = scratch_dir("size-byte-limit-at");
        let fixture = home.join("at-byte-limit.log");
        write_bytes_no_newlines(&fixture, 60_000);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(fixture.to_str().unwrap(), ""),
        );

        // Assert
        assert_eq!(
            stdout_string(&output),
            "",
            "60000 bytes is at the limit, not over it"
        );
    }

    #[test]
    fn one_byte_over_60000_denies_even_with_few_lines() {
        // Arrange: one byte past the limit, still with no newlines at all.
        let home = scratch_dir("size-byte-limit-over");
        let fixture = home.join("over-byte-limit.log");
        write_bytes_no_newlines(&fixture, 60_001);

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(fixture.to_str().unwrap(), ""),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains(r#""permissionDecision":"deny""#),
            "should deny purely on byte size, got: {out}"
        );
        assert!(
            out.contains("60001 bytes"),
            "should report the byte count, got: {out}"
        );
    }

    #[test]
    fn unreadable_small_file_is_a_silent_no_op() {
        // Arrange: the file exists and is small, but its content cannot be
        // read (mode 0000); stat still reports its (small) size.
        let home = scratch_dir("size-unreadable");
        let fixture = home.join("locked.txt");
        write_text(&fixture, "a\nb\nc\n");
        let mut perms = fs::metadata(&fixture).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o000);
        fs::set_permissions(&fixture, perms).expect("chmod should succeed");

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(fixture.to_str().unwrap(), ""),
        );

        // Assert
        assert!(output.status.success(), "exit code should be 0");
        assert!(
            !stderr_string(&output).contains("panicked"),
            "should never panic"
        );
        assert_eq!(
            stdout_string(&output),
            "",
            "an unreadable small file should not be denied"
        );

        // Cleanup: restore permissions so the scratch dir can be removed.
        let mut perms = fs::metadata(&fixture).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o644);
        let _ = fs::set_permissions(&fixture, perms);
    }

    #[test]
    fn large_and_unreadable_file_is_still_denied_on_byte_size() {
        // Arrange: the file is both too large and unreadable (mode 0000).
        // `fs::metadata` is a separate stat call that still succeeds for an
        // existing, unreadable file, so the byte-size check alone must
        // still deny it even though the content read fails and defaults
        // the line count to 0.
        let home = scratch_dir("size-large-unreadable");
        let fixture = home.join("locked-big.log");
        write_bytes_no_newlines(&fixture, 60_001);
        let mut perms = fs::metadata(&fixture).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o000);
        fs::set_permissions(&fixture, perms).expect("chmod should succeed");

        // Act
        let output = run_hook(
            "preread-size-check",
            &home,
            &payload(fixture.to_str().unwrap(), ""),
        );

        // Assert
        let out = stdout_string(&output);
        assert!(
            out.contains(r#""permissionDecision":"deny""#),
            "a large unreadable file should still be denied on byte size, got: {out}"
        );
        assert!(
            out.contains("60001 bytes"),
            "should report the byte count from stat, got: {out}"
        );
        assert!(
            out.contains("0 lines"),
            "the unreadable content should default the line count to 0, got: {out}"
        );

        // Cleanup: restore permissions so the scratch dir can be removed.
        let mut perms = fs::metadata(&fixture).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o644);
        let _ = fs::set_permissions(&fixture, perms);
    }

    #[test]
    fn deny_output_matches_the_python_reference_byte_for_byte() {
        // Arrange: the same oversized fixture and payload the frozen golden
        // was captured from.
        let home = scratch_dir("size-byte-identical");
        let big = home.join("big.log");
        write_numbered_lines(&big, 1500);
        let payload_json = payload(big.to_str().unwrap(), "");

        // Act
        let rust_output = run_hook("preread-size-check", &home, &payload_json);

        // Assert against the frozen python oracle rather than a live python
        // run. See tests/fixtures/golden/README.md: the python original is
        // deleted by ADR 0007 WU-14, so its output is committed instead.
        let rust_stdout = stdout_string(&rust_output);
        let golden = include_str!("fixtures/golden/preread-size-check.deny.txt");
        assert!(
            rust_stdout.contains(r#""permissionDecision":"deny""#),
            "sanity: should deny"
        );
        assert_eq!(
            rust_stdout, golden,
            "the deny JSON must be byte-identical to the frozen python output"
        );
    }

    #[test]
    fn image_and_pdf_files_over_the_limit_are_exempt() {
        // Arrange: a PNG ignores offset and limit, so the guard's override
        // cannot work for it and it must never be denied.
        let home = scratch_dir("size-image-exempt");
        let names = [
            "shot.png",
            "photo.JPG",
            "pic.jpeg",
            "anim.gif",
            "img.webp",
            "doc.pdf",
        ];
        for name in names {
            write_bytes_no_newlines(&home.join(name), 300_000);
        }

        // Act
        let outputs: Vec<String> = names
            .iter()
            .map(|name| {
                let file = home.join(name);
                stdout_string(&run_hook(
                    "preread-size-check",
                    &home,
                    &payload(file.to_str().unwrap(), ""),
                ))
            })
            .collect();

        // Assert
        assert!(outputs.iter().all(String::is_empty), "{outputs:?}");
    }

    #[test]
    fn deny_message_hints_at_limiting_command_output() {
        // Arrange
        let home = scratch_dir("size-output-hint");
        let big = home.join("big.log");
        write_numbered_lines(&big, 600);

        // Act
        let out = stdout_string(&run_hook(
            "preread-size-check",
            &home,
            &payload(big.to_str().unwrap(), ""),
        ));

        // Assert
        assert!(out.contains("head or tail"), "{out}");
        assert!(out.contains("--json"), "{out}");
        assert!(out.contains("jq"), "{out}");
    }
}

mod preread_reread {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn payload(session_id: &str, file_path: &str, extra: &str) -> String {
        format!(
            r#"{{"session_id":"{session_id}","tool_input":{{"file_path":"{file_path}"{extra}}}}}"#
        )
    }

    fn write_lines(path: &Path, n: usize) {
        let content: String = (1..=n).map(|i| format!("{i}\n")).collect();
        fs::write(path, content).expect("fixture file should be writable");
    }

    fn read(home: &Path, session_id: &str, file: &Path, extra: &str) -> String {
        stdout_string(&run_hook(
            "preread-size-check",
            home,
            &payload(session_id, file.to_str().unwrap(), extra),
        ))
    }

    fn is_denied(out: &str) -> bool {
        out.contains(r#""permissionDecision":"deny""#)
    }

    #[test]
    fn unchanged_file_read_twice_is_denied_the_second_time() {
        // Arrange
        let home = scratch_dir("reread-unchanged");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        assert!(!is_denied(&read(&home, "rr1", &file, "")));

        // Act
        let out = read(&home, "rr1", &file, "");

        // Assert
        assert!(is_denied(&out), "should deny, got: {out}");
        assert!(out.contains("300 lines"), "should name the count: {out}");
        assert!(out.contains("Grep"), "should hint at Grep: {out}");
        assert!(
            out.contains("playbook code outline"),
            "should name the code outline command: {out}"
        );
    }

    #[test]
    fn first_read_is_allowed() {
        // Arrange
        let home = scratch_dir("reread-first");
        let file = home.join("notes.txt");
        write_lines(&file, 300);

        // Act
        let out = read(&home, "rr2", &file, "");

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn changed_file_is_allowed_again() {
        // Arrange
        let home = scratch_dir("reread-changed");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr3", &file, "");
        write_lines(&file, 301);

        // Act
        let out = read(&home, "rr3", &file, "");

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn same_size_file_with_a_newer_mtime_is_allowed_again() {
        // Arrange
        let home = scratch_dir("reread-mtime");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr4", &file, "");
        let handle = fs::File::options().write(true).open(&file).unwrap();
        handle
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();

        // Act
        let out = read(&home, "rr4", &file, "");

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn read_after_a_compaction_is_allowed() {
        // Arrange
        let home = scratch_dir("reread-compact");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr5", &file, "");
        run_hook(
            "session-init",
            &home,
            r#"{"session_id":"rr5","source":"compact"}"#,
        );

        // Act
        let out = read(&home, "rr5", &file, "");

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn read_with_an_offset_or_limit_is_never_denied() {
        // Arrange
        let home = scratch_dir("reread-range");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr6", &file, "");

        // Act
        let with_offset = read(&home, "rr6", &file, r#","offset":10"#);
        let with_limit = read(&home, "rr6", &file, r#","limit":50"#);

        // Assert
        assert_eq!(with_offset, "");
        assert_eq!(with_limit, "");
    }

    #[test]
    fn a_partial_first_read_does_not_make_the_full_read_a_repeat() {
        // Arrange
        let home = scratch_dir("reread-partial");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr7", &file, r#","limit":50"#);

        // Act
        let out = read(&home, "rr7", &file, "");

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn file_longer_than_the_read_cap_is_never_denied() {
        // Arrange: the harness truncates it, so an earlier read was partial.
        let home = scratch_dir("reread-truncated");
        let file = home.join("notes.csv");
        fs::write(&file, "a\n".repeat(2500)).unwrap();
        let allowlisted = home.join("Cargo.lock");
        fs::write(&allowlisted, "a\n".repeat(2500)).unwrap();

        // Act
        let out = (
            read(&home, "rr8", &allowlisted, ""),
            read(&home, "rr8", &allowlisted, ""),
        );

        // Assert
        assert_eq!(out, (String::new(), String::new()));
    }

    #[test]
    fn short_file_is_never_denied() {
        // Arrange
        let home = scratch_dir("reread-short");
        let file = home.join("notes.txt");
        write_lines(&file, 149);
        read(&home, "rr9", &file, "");

        // Act
        let out = read(&home, "rr9", &file, "");

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn file_at_the_minimum_line_count_is_denied_on_repeat() {
        // Arrange
        let home = scratch_dir("reread-min");
        let file = home.join("notes.txt");
        write_lines(&file, 150);
        read(&home, "rr10", &file, "");

        // Act
        let out = read(&home, "rr10", &file, "");

        // Assert
        assert!(is_denied(&out), "got: {out}");
    }

    #[test]
    fn image_and_pdf_reads_are_exempt() {
        // Arrange
        let home = scratch_dir("reread-image");
        let png = home.join("shot.png");
        let pdf = home.join("doc.PDF");
        fs::write(&png, "x\n".repeat(400)).unwrap();
        fs::write(&pdf, "x\n".repeat(400)).unwrap();
        read(&home, "rr11", &png, "");
        read(&home, "rr11", &pdf, r#","pages":"1-2""#);

        // Act
        let again_png = read(&home, "rr11", &png, "");
        let again_pdf = read(&home, "rr11", &pdf, r#","pages":"1-2""#);

        // Assert
        assert_eq!(again_png, "");
        assert_eq!(again_pdf, "");
    }

    #[test]
    fn subagent_read_is_never_denied() {
        // Arrange
        let home = scratch_dir("reread-subagent");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr12", &file, "");
        let body = format!(
            r#"{{"session_id":"rr12","agent_id":"a1","tool_input":{{"file_path":"{}"}}}}"#,
            file.display()
        );

        // Act
        let out = stdout_string(&run_hook("preread-size-check", &home, &body));

        // Assert
        assert_eq!(out, "");
    }

    #[test]
    fn same_file_in_another_session_is_allowed() {
        // Arrange
        let home = scratch_dir("reread-other-session");
        let file = home.join("notes.txt");
        write_lines(&file, 300);
        read(&home, "rr13", &file, "");

        // Act
        let out = read(&home, "rr14", &file, "");

        // Assert
        assert_eq!(out, "");
    }
}
