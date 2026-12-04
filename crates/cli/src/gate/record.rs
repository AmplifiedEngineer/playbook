// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook gate record` CLI entry point: parse a phase agent's raw output
//! for a `VERDICT: PASS|FAIL|WARN|INCONCLUSIVE` line and upsert it into the
//! gate-check database at the repo and worktree-scoped path under `$HOME/.config/ae/playbook`.

use crate::common::paths::{repo_scoped_dir, RepoScope};
use crate::gate::db;
use crate::gate::hash;
use crate::manifest;
use std::fmt;
use std::io::Read;

/// A stored verdict, matching the `gate_phases.verdict` CHECK constraint in
/// `src/gate/db.rs`. A phase agent reports the first four; `Stuck` is only
/// ever set by the orchestrator through `--stuck`, never parsed from a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
    Warn,
    Inconclusive,
    Stuck,
}

impl Verdict {
    /// The exact uppercase keyword this verdict is stored and matched as.
    pub fn as_str(&self) -> &'static str {
        match self {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::Warn => "WARN",
            Verdict::Inconclusive => "INCONCLUSIVE",
            Verdict::Stuck => "STUCK",
        }
    }

    /// Exact, case-insensitive match against one of the four keywords. Not
    /// public: only `extract_verdict` needs it, and it never partially
    /// matches ("PASSING" must not parse as PASS).
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_uppercase().as_str() {
            "PASS" => Some(Verdict::Pass),
            "FAIL" => Some(Verdict::Fail),
            "WARN" => Some(Verdict::Warn),
            "INCONCLUSIVE" => Some(Verdict::Inconclusive),
            _ => None,
        }
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Scan every line of `raw` for a `verdict:` prefix, tolerant of `#`/`*`
/// heading or bold decoration occurring anywhere in the line. If more than
/// one line matches, the LAST one wins, so a real closing verdict overrides
/// an earlier quoted example. A line that starts with the `verdict:` prefix
/// but carries a value outside the four keywords is not counted as a match:
/// scanning continues and an earlier valid match still stands. `None` is
/// returned when the whole input has no valid match at all.
fn extract_verdict(raw: &str) -> Option<Verdict> {
    let mut result = None;
    for line in raw.lines() {
        let stripped: String = line.chars().filter(|c| *c != '#' && *c != '*').collect();
        let trimmed = stripped.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("verdict:") {
            // `to_ascii_lowercase` only rewrites ASCII bytes in place, so
            // `lower` and `trimmed` share the same byte length: slicing
            // `trimmed` at the same offset keeps the value's original case
            // for `Verdict::parse`.
            let value = trimmed["verdict:".len()..].trim();
            if let Some(verdict) = Verdict::parse(value) {
                result = Some(verdict);
            }
        }
    }
    result
}

/// Read `input`, extract its verdict, hash `source`, and upsert both; never
/// calls [`db::upsert_phase`] if either step fails, so a bad report never overwrites a good one.
pub fn run(
    plan_slug: &str,
    command: &str,
    phase: &str,
    input: &str,
    source: &str,
) -> Result<(), String> {
    run_with(plan_slug, command, phase, input, source, false).map(|_| ())
}

/// Like [`run`], and returns the round number this record is in its revise and
/// re-run series. With `stuck`, a FAIL report is stored as STUCK (no progress
/// between rounds); any other verdict with `stuck` is refused.
pub fn run_with(
    plan_slug: &str,
    command: &str,
    phase: &str,
    input: &str,
    source: &str,
    stuck: bool,
) -> Result<i64, String> {
    if input == "-" && source == "-" {
        return Err(
            "input and source cannot both read from stdin ('-'); stdin can only be drained once"
                .to_string(),
        );
    }
    let raw = read_input(input)?;
    let Some(verdict) = extract_verdict(&raw) else {
        return Err(format!("no VERDICT line found in {input}"));
    };
    let verdict = match (stuck, verdict) {
        (false, v) => v,
        (true, Verdict::Fail) => Verdict::Stuck,
        (true, v) => {
            return Err(format!(
                "--stuck replaces a FAIL verdict, but the report says {v}"
            ))
        }
    };
    let source_hash = hash::read_and_hash(source)?;

    let repo_root =
        manifest::check::toplevel().ok_or_else(|| "not inside a git repository".to_string())?;
    let dest_base = repo_scoped_dir(RepoScope::Worktree).ok_or_else(|| {
        "could not resolve a worktree-scoped storage location; this repo needs a git \
         'origin' remote and a resolvable worktree toplevel, refusing to fall back to a \
         repo-local path"
            .to_string()
    })?;
    let db_path = db::resolve_db_path(&repo_root, &dest_base)?;
    let recorded_at = recorded_at_now();

    let conn = db::open_db(&db_path).map_err(with_retry_hint)?;
    db::upsert_phase(
        &conn,
        plan_slug,
        phase,
        verdict.as_str(),
        &raw,
        command,
        &recorded_at,
        &source_hash,
    )?;
    db::record_round(&conn, plan_slug, phase, verdict.as_str(), &recorded_at)
}

/// Read the whole of `input`: `"-"` means stdin, anything else is a file
/// path.
fn read_input(input: &str) -> Result<String, String> {
    if input == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed to read stdin: {e}"))?;
        Ok(buf)
    } else {
        std::fs::read_to_string(input).map_err(|e| format!("failed to read {input}: {e}"))
    }
}

/// Current UTC time as an ISO-8601 timestamp, via the same `date` subprocess
/// pattern `cc::sessions::local_timestamp` already uses to render a
/// formatted clock reading (`src/cc/sessions.rs:115-133`), rather than
/// adding a new date/time dependency for one human-readable string.
/// `date -u +%Y-%m-%dT%H:%M:%SZ` needs no BSD/GNU fallback the way that
/// formatter does: both date implementations accept `-u` and `+FORMAT`
/// identically for the CURRENT time; that formatter's fallback only exists
/// because it re-renders an arbitrary PAST epoch, which BSD and GNU `date`
/// spell with different flags. Falls back to raw unix seconds, matching
/// `hooks::post_edit_track::now_unix_seconds`'s `SystemTime` usage, if
/// `date` is unavailable at all.
fn recorded_at_now() -> String {
    if let Ok(out) = std::process::Command::new("date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
    {
        if out.status.success() {
            let stamp = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !stamp.is_empty() {
                return stamp;
            }
        }
    }
    crate::common::time::now_epoch_secs().to_string()
}

/// Adds a one line recovery hint to an open failure caused by another
/// process holding the database, so a skill knows the verdict can be retried.
fn with_retry_hint(err: String) -> String {
    let lower = err.to_lowercase();
    if lower.contains("locked") || lower.contains("busy") {
        format!("{err}; the database is in use by another process, retry in a few seconds")
    } else {
        err
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_busy_open_error_gets_a_retry_hint_and_others_do_not() {
        let busy =
            with_retry_hint("failed to set journal_mode=WAL: database is locked".to_string());
        let other = with_retry_hint("failed to open database at /x: permission denied".to_string());

        assert!(busy.ends_with("retry in a few seconds"), "{busy}");
        assert!(!other.contains("retry"), "{other}");
    }

    use super::*;

    #[test]
    fn bare_verdict_line_extracts_pass() {
        // Arrange
        let raw = "VERDICT: PASS";

        // Act
        let result = extract_verdict(raw);

        // Assert
        assert_eq!(result, Some(Verdict::Pass));
    }

    #[test]
    fn heading_decorated_verdict_extracts_fail() {
        // Arrange
        let raw = "## Verdict: FAIL";

        // Act
        let result = extract_verdict(raw);

        // Assert
        assert_eq!(result, Some(Verdict::Fail));
    }

    #[test]
    fn bold_decorated_verdict_extracts_warn() {
        // Arrange
        let raw = "**Verdict:** WARN";

        // Act
        let result = extract_verdict(raw);

        // Assert
        assert_eq!(result, Some(Verdict::Warn));
    }

    #[test]
    fn two_verdict_lines_last_one_wins() {
        // Arrange: an early quoted example line, then the real closing line.
        let raw = "Report format looks like:\nVERDICT: FAIL\n\nActual result:\nVERDICT: PASS";

        // Act
        let result = extract_verdict(raw);

        // Assert
        assert_eq!(result, Some(Verdict::Pass));
    }

    #[test]
    fn run_rejects_stdin_used_for_both_input_and_source() {
        // Arrange: the guard must fire before either stdin read, so no real
        // stdin content is needed for this to be exercised.

        // Act
        let result = run("plan-a", "cmd", "phase", "-", "-");

        // Assert
        let err = result.expect_err("both '-' should be rejected");
        assert!(
            err.contains("input") && err.contains("source") && err.contains("stdin"),
            "error should name the input/source stdin conflict, got: {err}"
        );
    }

    #[test]
    fn a_stuck_line_in_a_report_is_not_a_verdict() {
        // Arrange: STUCK is set by the orchestrator through --stuck only.
        let raw = "VERDICT: STUCK";

        // Act, Assert
        assert_eq!(extract_verdict(raw), None);
        assert_eq!(Verdict::Stuck.as_str(), "STUCK");
    }

    #[test]
    fn stuck_flag_refuses_a_report_that_is_not_fail() {
        // Arrange: the verdict check runs before any repo or db access.
        let dir = std::env::temp_dir().join(format!("gate-stuck-refuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("report.md");
        std::fs::write(&input, "VERDICT: PASS").unwrap();

        // Act
        let result = run_with(
            "plan-a",
            "cmd",
            "phase",
            input.to_str().unwrap(),
            "unused",
            true,
        );

        // Assert
        let err = result.expect_err("--stuck on a PASS report must be refused");
        assert!(
            err.contains("--stuck") && err.contains("PASS"),
            "got: {err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
