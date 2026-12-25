// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The session management core (ADR-0024, stage 1): one derived record per
//! recent agent session, with its repo, branch, worktree, linked issue or PR,
//! state, last activity, context size and cost. Read only. It writes nothing,
//! stores no prompt text and never acts on a session: the hint on a record is a
//! suggestion for the person reading it.
//!
//! The list comes from the rows the hooks write to `playbook.db`. The branch
//! and the context size come from the last main turn of each transcript, and
//! the cost from the status line's cost store.
//!
//! The pure parts (`build`, `issue_from_branch`, the renderers) take their
//! inputs as arguments so tests need no git, `gh` or terminal. The impure part
//! (`gather`) looks up the working directory, the worktree and the pull
//! request, each bounded by a timeout, and reads `unknown` on failure.

pub(crate) mod activity;
#[expect(
    dead_code,
    reason = "nothing calls the closer until `sessions sweep --apply` does"
)]
pub(crate) mod close;
pub(crate) mod import;
pub mod links;
pub(crate) mod state;
pub(crate) mod store;
mod sweep;
mod view;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
pub use view::{age, link_label, tokens, worktree_label, Place, Pr, PrKind, Record, State};

/// Seconds of silence after which a session no longer counts as active.
pub(crate) const ACTIVE_SECONDS: i64 = 900;

/// Seconds of silence under which a session reads `working`.
pub const WORKING_SECONDS: i64 = 120;
const DAY: i64 = 86_400;

/// Days without activity after which an unfinished session reads `stale`.
pub const STALE_AFTER_DAYS: i64 = 3;
/// How many days back `playbook sessions` looks for sessions.
pub const RECENT_DAYS: i64 = 7;
/// Claude Code keeps its history under this folder when it is set.
const CLAUDE_CONFIG_DIR_VAR: &str = "CLAUDE_CONFIG_DIR";

/// The limits that decide a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub stale_after_days: i64,
    pub recent_days: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            stale_after_days: STALE_AFTER_DAYS,
            recent_days: RECENT_DAYS,
        }
    }
}

/// The first number in a branch name that looks like an issue, or `None`.
/// `feat/536-foo` and `fix/issue-536` give 536. A year (1990 to 2100) is not
/// an issue.
pub fn issue_from_branch(branch: &str) -> Option<u64> {
    branch
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|s| s.parse::<u64>().ok())
        .find(|n| *n > 0 && !(1990..=2100).contains(n))
}

/// Whether a branch is a repo's trunk, which never counts as a session's work.
pub fn is_trunk(branch: &str) -> bool {
    matches!(branch, "main" | "master" | "trunk" | "develop" | "")
}

/// The suggestion for a state, and whether it needs attention.
fn advice(state: State, dirty: Option<bool>) -> (bool, String) {
    let keeps = dirty == Some(true);
    match (state, keeps) {
        (State::Done, true) => (
            true,
            "work landed but the worktree has uncommitted changes: commit or discard them by hand, nothing is removed".into(),
        ),
        (State::Done, false) => (
            false,
            "work landed: close this session, `playbook worktree sweep` removes a clean worktree".into(),
        ),
        (State::Stale, true) => (
            true,
            "stale with uncommitted changes: resume it or commit the work".into(),
        ),
        (State::Stale, false) => (false, "stale: archive or close this session".into()),
        (State::Waiting, _) => (
            false,
            "waiting for you: answer it in its terminal".into(),
        ),
        (State::Crashed, _) => (
            true,
            "the agent exited without a clean end: resume it or close the session".into(),
        ),
        (State::Working | State::Idle | State::Closed, _) => (false, String::new()),
    }
}

/// One stored session with what its transcript and the cost store add.
#[derive(Debug, Clone, Default)]
pub(crate) struct Input {
    pub id: String,
    pub agent: String,
    pub repo: String,
    pub branch: String,
    pub row: state::Row,
    /// The newest of the row's times and the transcript's last turn.
    pub last_activity: i64,
    pub context_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

/// Whether `row` had activity within the recent window at `now`.
fn is_recent(row: &state::Row, now: i64, cfg: Settings) -> bool {
    row.last_event()
        .is_some_and(|t| now - t < cfg.recent_days * DAY)
}

/// One record per input, newest activity first. `lookup` supplies the place
/// and the PR of a session by id.
pub(crate) fn build(
    inputs: &[Input],
    now: i64,
    cfg: Settings,
    lookup: &dyn Fn(&str) -> (Place, Option<Pr>),
) -> Vec<Record> {
    let mut records: Vec<Record> = inputs
        .iter()
        .map(|input| {
            let (place, pr) = lookup(&input.id);
            let state = state::derive(&input.row, pr, now, cfg);
            let (needs_attention, hint) = advice(state, place.dirty);
            Record {
                id: input.id.clone(),
                agent: input.agent.clone(),
                repo: input.repo.clone(),
                branch: input.branch.clone(),
                place,
                issue: issue_from_branch(&input.branch),
                pr,
                state,
                last_activity: input.last_activity,
                context_tokens: input.context_tokens,
                cost_usd: input.cost_usd,
                needs_attention,
                hint,
            }
        })
        .collect();
    records.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| a.id.cmp(&b.id))
    });
    records
}

/// The table `playbook sessions` prints. Times are relative to `now`, which
/// the footer states in UTC.
pub fn render_text(records: &[Record], now: i64) -> String {
    if records.is_empty() {
        return "No recent sessions.\n".into();
    }
    let header = [
        "STATE", "SESSION", "REPO", "BRANCH", "WORKTREE", "LINK", "LAST", "CONTEXT", "COST",
    ];
    let rows: Vec<[String; 9]> = records
        .iter()
        .map(|r| {
            [
                r.state.label().to_string(),
                view::short_id(&r.id),
                r.repo.clone(),
                r.branch.clone(),
                worktree_label(r),
                link_label(r),
                age(r.last_activity, now),
                tokens(r.context_tokens.unwrap_or(0)),
                r.cost_usd
                    .map_or_else(|| "-".to_string(), |c| format!("${c:.2}")),
            ]
        })
        .collect();
    let mut widths = header.map(str::len);
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let line = |cells: Vec<&str>| {
        let mut out = String::new();
        for (i, cell) in cells.iter().enumerate() {
            if i > 0 {
                out.push_str("  ");
            }
            out.push_str(&format!("{:<w$}", cell, w = widths[i]));
        }
        out.trim_end().to_string()
    };
    let mut out = line(header.to_vec());
    out.push('\n');
    for row in &rows {
        out.push_str(&line(row.iter().map(String::as_str).collect()));
        out.push('\n');
    }
    let attention: Vec<&Record> = records.iter().filter(|r| !r.hint.is_empty()).collect();
    if !attention.is_empty() {
        out.push_str("\nSuggestions (nothing is done for you):\n");
        for r in attention {
            let mark = if r.needs_attention { "!" } else { "-" };
            out.push_str(&format!(
                "{mark} {} {}: {}\n",
                view::short_id(&r.id),
                r.branch,
                r.hint
            ));
        }
    }
    out.push_str(&format!(
        "\n{} sessions, as of {} UTC. Issue links marked ? are guessed from the branch name.\n",
        records.len(),
        crate::usage::tz::clock(now)
    ));
    out
}

/// The `--json` document.
pub fn render_json(records: &[Record], now: i64) -> Value {
    let rows: Vec<Value> = records
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "agent": r.agent,
                "repo": r.repo,
                "branch": r.branch,
                "cwd": r.place.cwd,
                "worktree": r.place.worktree,
                "worktree_convention": r.place.convention,
                "worktree_gone": r.place.gone,
                "uncommitted": r.place.dirty,
                "issue_inferred": r.issue,
                "pr": r.pr.map(|p| json!({"number": p.number, "state": p.kind.label()})),
                "state": r.state.label(),
                "last_activity": r.last_activity,
                "context_tokens": r.context_tokens,
                "cost_usd": r.cost_usd,
                "needs_attention": r.needs_attention,
                "hint": r.hint,
            })
        })
        .collect();
    json!({"generated_at": now, "sessions": rows})
}

/// The folder of Claude Code's transcripts for the user at `home`.
pub fn claude_projects(home: &Path) -> PathBuf {
    std::env::var_os(CLAUDE_CONFIG_DIR_VAR)
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".claude"), PathBuf::from)
        .join("projects")
}

/// Reads the recent session rows, adds each one's last turn and cost, looks
/// up its place and PR, and returns the records with the time they were read
/// at. No database is an empty list. A database that cannot be read is an
/// error.
pub fn load(home: &Path, projects: &Path) -> Result<(Vec<Record>, i64), String> {
    let now = crate::common::time::now_secs();
    let cfg = Settings::default();
    let db = store::db_path_from(home);
    playbook_data::playbook_db::prepare(&db)?;
    let stored: Vec<store::StoredSession> = store::read_sessions(&db)?
        .into_iter()
        .filter(|s| is_recent(&s.row, now, cfg))
        .collect();
    let ids: Vec<String> = stored.iter().map(|s| s.id.clone()).collect();
    let costs = crate::statusline::cost_store::session_costs(
        &crate::statusline::cost_store::cost_db(home),
        &ids,
    );
    let inputs: Vec<Input> = stored
        .iter()
        .map(|s| {
            let turn = links::transcript_file(projects, &s.id)
                .and_then(|f| crate::common::transcript_tail::last_main_turn(&f));
            let row_last = s.row.last_event().unwrap_or_default();
            Input {
                id: s.id.clone(),
                agent: s.agent.clone().unwrap_or_else(|| store::AGENT.into()),
                repo: s.repo.clone().unwrap_or_default(),
                branch: turn
                    .as_ref()
                    .and_then(|t| t.branch.clone())
                    .or_else(|| s.branch.clone())
                    .unwrap_or_default(),
                row: s.row.clone(),
                last_activity: turn.as_ref().map_or(row_last, |t| t.at.max(row_last)),
                context_tokens: turn.as_ref().map(|t| t.context_tokens),
                cost_usd: costs.get(&s.id).copied(),
            }
        })
        .collect();
    let heads: Vec<links::Head> = inputs
        .iter()
        .zip(&stored)
        .map(|(i, s)| links::Head {
            session_id: i.id.clone(),
            branch: i.branch.clone(),
            cwd: s.cwd.clone(),
        })
        .collect();
    let found = links::gather(
        &heads,
        projects,
        home,
        now,
        false,
        &links::pr_of,
        &store::write_back,
    );
    let lookup = |id: &str| found.get(id).cloned().unwrap_or_default();
    Ok((build(&inputs, now, cfg, &lookup), now))
}

/// `playbook sessions`: the text or JSON of [`load`].
pub fn run(json: bool, home: &Path, projects: &Path) -> Result<String, String> {
    let (records, now) = load(home, projects)?;
    if json {
        serde_json::to_string_pretty(&render_json(&records, now))
            .map_err(|e| format!("failed to encode sessions: {e}"))
    } else {
        Ok(render_text(&records, now))
    }
}

/// `playbook sessions sweep --dry-run`: what a sweep would do with each
/// finished session's worktree, judged by the worktree sweep guards. Nothing
/// is removed.
pub fn sweep_dry_run(home: &Path, projects: &Path) -> Result<String, String> {
    let (records, now) = load(home, projects)?;
    let judge = |path: &Path| {
        let slug = crate::common::repo::repo_slug_in(path);
        let slug = (!slug.is_empty()).then_some(slug.as_str());
        crate::worktree::would_remove(path, home, slug, path, now)
    };
    Ok(sweep::report(&records, now, &judge))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::test_support::scratch_dir;

    const NOW: i64 = 1_788_400_000;
    const ONE_HOUR: i64 = 3_600;
    const TEN_MINUTES: i64 = 600;

    #[test]
    fn the_default_limits_are_the_built_in_constants() {
        // Arrange
        let cfg = Settings::default();

        // Act
        let limits = (cfg.stale_after_days, cfg.recent_days);

        // Assert
        assert_eq!(limits, (STALE_AFTER_DAYS, RECENT_DAYS));
    }

    fn input(id: &str, ago: i64, branch: &str) -> Input {
        Input {
            id: id.into(),
            agent: store::AGENT.into(),
            repo: "playbook".into(),
            branch: branch.into(),
            row: state::Row {
                started_at: Some(NOW - ago),
                ..state::Row::default()
            },
            last_activity: NOW - ago,
            context_tokens: Some(1150),
            cost_usd: Some(0.75),
        }
    }

    fn none(_: &str) -> (Place, Option<Pr>) {
        (Place::default(), None)
    }

    fn merged(dirty: bool) -> impl Fn(&str) -> (Place, Option<Pr>) {
        move |_| {
            (
                Place {
                    cwd: Some("/w/playbook/536".into()),
                    worktree: Some("/w/playbook/536".into()),
                    convention: "cc",
                    dirty: Some(dirty),
                    ..Place::default()
                },
                Some(Pr {
                    number: 540,
                    kind: PrKind::Merged,
                }),
            )
        }
    }

    #[test]
    fn an_issue_number_comes_from_the_branch_and_a_year_does_not() {
        assert_eq!(issue_from_branch("feat/536-sessions"), Some(536));
        assert_eq!(issue_from_branch("fix/issue-12-x"), Some(12));
        assert_eq!(issue_from_branch("docs/adr-session-management"), None);
        assert_eq!(issue_from_branch("release/2026"), None);
        assert_eq!(issue_from_branch("v2"), None);
        assert_eq!(issue_from_branch("main"), None);
    }

    #[test]
    fn a_waiting_or_crashed_session_gets_its_own_hint() {
        let (attention, hint) = advice(State::Waiting, None);
        assert!(!attention && hint.contains("waiting"));
        let (attention, hint) = advice(State::Crashed, None);
        assert!(attention && hint.contains("without a clean end"));
        assert_eq!(advice(State::Closed, Some(true)), (false, String::new()));
    }

    #[test]
    fn a_record_takes_its_state_from_the_row_and_its_columns_from_the_input() {
        // Arrange
        let inputs = [input("a", TEN_MINUTES, "feat/9-x")];

        // Act
        let records = build(&inputs, NOW, Settings::default(), &none);

        // Assert
        let r = &records[0];
        assert_eq!(r.state, State::Idle);
        assert_eq!(r.cost_usd, Some(0.75));
        assert_eq!(r.context_tokens, Some(1150));
        assert_eq!(r.issue, Some(9));
        assert_eq!(r.last_activity, NOW - TEN_MINUTES);
    }

    #[test]
    fn records_sort_newest_first() {
        // Arrange
        let inputs = [input("mid", ONE_HOUR, "b"), input("new", TEN_MINUTES, "b")];

        // Act
        let ids: Vec<String> = build(&inputs, NOW, Settings::default(), &none)
            .into_iter()
            .map(|r| r.id)
            .collect();

        // Assert
        assert_eq!(ids, ["new", "mid"]);
    }

    #[test]
    fn a_row_is_recent_only_inside_the_window() {
        // Arrange
        let cfg = Settings::default();
        let at = |ago: i64| state::Row {
            last_stop_at: Some(NOW - ago),
            ..state::Row::default()
        };

        // Act
        let inside = is_recent(&at(cfg.recent_days * DAY - 1), NOW, cfg);
        let outside = is_recent(&at(cfg.recent_days * DAY), NOW, cfg);
        let timeless = is_recent(&state::Row::default(), NOW, cfg);

        // Assert
        assert!(inside);
        assert!(!outside);
        assert!(!timeless);
    }

    #[test]
    fn a_finished_session_with_uncommitted_work_needs_attention_and_is_never_removed() {
        let r = &build(
            &[input("a", TEN_MINUTES, "feat/1-x")],
            NOW,
            Settings::default(),
            &merged(true),
        )[0];
        assert_eq!(r.state, State::Done);
        assert!(r.needs_attention);
        assert!(r.hint.contains("nothing is removed"));
    }

    #[test]
    fn a_clean_merged_session_gets_a_suggestion_not_attention() {
        let r = &build(
            &[input("a", TEN_MINUTES, "feat/1-x")],
            NOW,
            Settings::default(),
            &merged(false),
        )[0];
        assert!(!r.needs_attention);
        assert!(r.hint.contains("worktree sweep"));
    }

    #[test]
    fn the_text_has_every_column_the_suggestions_and_a_utc_footer() {
        let mut one = input("abcdef123456", 2 * ONE_HOUR, "feat/536-x");
        one.cost_usd = Some(1.234);
        let text = render_text(
            &build(&[one], NOW, Settings::default(), &merged(false)),
            NOW,
        );
        for want in [
            "STATE",
            "done",
            "abcdef12",
            "playbook",
            "feat/536-x",
            "536 (cc)",
            "PR #540 merged",
            "2h",
            "1k",
            "$1.23",
            "Suggestions",
            "UTC",
        ] {
            assert!(text.contains(want), "missing {want:?} in\n{text}");
        }
        assert_eq!(render_text(&[], NOW), "No recent sessions.\n");
    }

    #[test]
    fn a_session_without_a_cost_or_a_transcript_shows_a_dash_and_null() {
        // Arrange
        let mut one = input("a", TEN_MINUTES, "fix/issue-3");
        one.cost_usd = None;
        one.context_tokens = None;
        let records = build(&[one], NOW, Settings::default(), &none);

        // Act
        let text = render_text(&records, NOW);
        let doc = render_json(&records, NOW);

        // Assert
        let cells: Vec<&str> = text
            .lines()
            .nth(1)
            .expect("a row")
            .split_whitespace()
            .collect();
        assert_eq!(cells[cells.len() - 2..], ["-", "-"], "{text}");
        assert!(doc["sessions"][0]["cost_usd"].is_null());
        assert!(doc["sessions"][0]["context_tokens"].is_null());
    }

    #[test]
    fn the_json_names_the_guess_and_holds_no_message_counts() {
        let doc = render_json(
            &build(
                &[input("a", TEN_MINUTES, "fix/issue-3")],
                NOW,
                Settings::default(),
                &none,
            ),
            NOW,
        );
        let row = &doc["sessions"][0];
        assert_eq!(row["issue_inferred"], 3);
        assert_eq!(row["state"], "idle");
        assert!(row["pr"].is_null());
        assert!(row.get("messages").is_none());
        assert!(row.get("unpriced_messages").is_none());
        assert_eq!(doc["generated_at"], NOW);
    }

    /// A transcript line of an assistant turn on `branch`, `ago` seconds old.
    fn turn_line(branch: &str, ago: i64, now: i64) -> String {
        let at = crate::common::time::iso_utc(now - ago);
        format!(
            r#"{{"type":"assistant","timestamp":"{at}","gitBranch":"{branch}","message":{{"model":"claude-sonnet-5","usage":{{"input_tokens":5,"cache_creation_input_tokens":0,"cache_read_input_tokens":20}}}}}}"#
        )
    }

    fn write_transcript(projects: &Path, id: &str, lines: &[String]) {
        let dir = projects.join("p");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.jsonl")), lines.join("\n") + "\n").unwrap();
    }

    #[test]
    fn load_lists_a_row_without_a_transcript_with_its_stored_branch() {
        // Arrange
        let home = scratch_dir("sessions-load-no-transcript");
        let now = crate::common::time::now_secs();
        crate::testing::seed_session_row(&home, "s1", &[("started_at", now - ONE_HOUR)]).unwrap();
        let conn = store::open_at(&store::db_path_from(&home)).unwrap();
        conn.execute("UPDATE sessions SET branch = 'feat/7-start'", [])
            .unwrap();

        // Act
        let (records, _) = load(&home, &home.join("projects")).unwrap();

        // Assert
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].branch, "feat/7-start");
        assert_eq!(records[0].context_tokens, None);
        assert_eq!(records[0].cost_usd, None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn load_takes_the_branch_and_context_from_the_transcript_and_the_cost_from_the_store() {
        // Arrange
        let home = scratch_dir("sessions-load-transcript");
        let projects = home.join("projects");
        let now = crate::common::time::now_secs();
        crate::testing::seed_session_row(&home, "s1", &[("started_at", now - ONE_HOUR)]).unwrap();
        let conn = store::open_at(&store::db_path_from(&home)).unwrap();
        conn.execute("UPDATE sessions SET branch = 'feat/7-start'", [])
            .unwrap();
        write_transcript(
            &projects,
            "s1",
            &[
                turn_line("feat/7-start", TEN_MINUTES, now),
                turn_line("feat/8-next", 60, now),
            ],
        );
        let costs = crate::statusline::cost_store::cost_db(&home);
        crate::statusline::cost_store::record(&costs, crate::usage::tz::Zone::Utc, "s1", 2.5, now);

        // Act
        let (records, _) = load(&home, &projects).unwrap();

        // Assert
        let r = &records[0];
        assert_eq!(r.branch, "feat/8-next");
        assert_eq!(r.issue, Some(8));
        assert_eq!(r.context_tokens, Some(25));
        assert_eq!(r.cost_usd, Some(2.5));
        assert_eq!(r.last_activity, now - 60);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn load_hides_a_row_older_than_the_window() {
        // Arrange
        let home = scratch_dir("sessions-load-old");
        let now = crate::common::time::now_secs();
        let old = now - RECENT_DAYS * DAY - ONE_HOUR;
        crate::testing::seed_session_row(&home, "old", &[("started_at", old)]).unwrap();
        crate::testing::seed_session_row(&home, "new", &[("started_at", now - ONE_HOUR)]).unwrap();

        // Act
        let (records, _) = load(&home, &home.join("projects")).unwrap();

        // Assert
        let ids: Vec<&str> = records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["new"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_transcript_with_no_assistant_turn_falls_back_to_the_stored_branch() {
        // Arrange
        let home = scratch_dir("sessions-load-no-turn");
        let projects = home.join("projects");
        let now = crate::common::time::now_secs();
        crate::testing::seed_session_row(&home, "s1", &[("started_at", now - ONE_HOUR)]).unwrap();
        let conn = store::open_at(&store::db_path_from(&home)).unwrap();
        conn.execute("UPDATE sessions SET branch = 'feat/7-start'", [])
            .unwrap();
        write_transcript(
            &projects,
            "s1",
            &[r#"{"type":"user","message":{"content":"hi"}}"#.to_string()],
        );

        // Act
        let (records, _) = load(&home, &projects).unwrap();

        // Assert
        assert_eq!(records[0].branch, "feat/7-start");
        assert_eq!(records[0].context_tokens, None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
