// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The segments of line 4: where a usage cap stands against its pace. Each
//! segment is plain text; colour and fitting to the terminal width are added
//! by [`super::lines::line_4`]. The words and the leading `!` carry the
//! meaning, so nothing relies on colour alone.

use super::cost_store;
use crate::usage::limits::{brief, fmt_span, LimitPeriod, State};
use crate::usage::limits_source::{manual_budgets, Snapshot};
use crate::usage::monthly_use::{detect, monthly_use, MonthlyUse, Source};
use crate::usage::plan::{self, Account};
use crate::usage::tui::fmt::{money, money_whole};
use crate::usage::tz::Zone;
use std::path::Path;

/// Placed before the words of a segment that is an alarm.
pub const ALARM_MARK: &str = "! ";

/// Segments with a lower number are kept longer on a narrow terminal.
pub const PRIORITY_SEVEN_DAY: u8 = 0;
/// Kept after the 7 day segment on a narrow terminal.
pub const PRIORITY_FIVE_HOUR: u8 = 2;

/// Kept after the 7 day segment and before the 5 hour one.
pub const PRIORITY_MONTHLY: u8 = 1;

/// This chat's cost goes first on a narrow terminal: line 3 already shows it.
pub const PRIORITY_CHAT: u8 = 3;

/// Seconds after which a cached monthly spend figure is worth refreshing.
pub(crate) const PROBE_AFTER_SECS: i64 = 3600;

/// The longest Claude config file the statusline reads. A larger file is
/// skipped, so the line stays cheap whatever Claude Code keeps in there.
pub const MAX_CONFIG_BYTES: u64 = 512 * 1024;

/// One thing line 4 says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The full plain text.
    pub text: String,
    /// A shorter plain text for a narrow terminal, when one still makes sense.
    pub short: Option<String>,
    /// Lower is more important.
    pub priority: u8,
    /// Shown red; the text already starts with [`ALARM_MARK`].
    pub alarm: bool,
}

/// The files the budget reads.
pub struct Files<'a> {
    pub claude_json: &'a Path,
    pub home: &'a Path,
    pub cache_dir: &'a Path,
}

/// The segments for the statusline reading at `now`, in the order they show:
/// the 7 day window, this chat's cost, the monthly dollars, the 5 hour window.
/// `chat_usd` is this chat's cost, shown only beside an account figure that
/// Claude reports. `files.claude_json` is Claude Code's config file, read only
/// when stdin carries no monthly dollar figure, and `files.home` is where the
/// manual budget is kept. `zone` decides which day and month a cost belongs to.
/// `on_stale_cache` runs when that file's spend figure is at least
/// [`PROBE_AFTER_SECS`] old. Empty when nothing is worth saying, which is the
/// usual case.
pub fn build(
    snapshot: Option<&Snapshot>,
    chat_usd: f64,
    now: i64,
    files: &Files,
    zone: Zone,
    on_stale_cache: impl FnOnce(),
) -> Vec<Segment> {
    let window = |period| snapshot.and_then(|s| window(s, period, now));
    let monthly = monthly(snapshot, now, files, zone, on_stale_cache);
    let figure = monthly.as_ref().and_then(|m| monthly_segment(m, now));
    let by_claude = monthly.is_some_and(|m| m.source != Source::Local);
    let chat = figure
        .as_ref()
        .filter(|_| by_claude)
        .and_then(|_| chat(chat_usd));
    [
        window(LimitPeriod::SevenDay),
        chat,
        figure,
        window(LimitPeriod::FiveHour),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// `chat $1.20`, this chat's cost, or `None` when it has cost nothing yet.
fn chat(usd: f64) -> Option<Segment> {
    (usd.is_finite() && usd > 0.0).then(|| Segment {
        text: format!("chat {}", money(usd)),
        short: None,
        priority: PRIORITY_CHAT,
        alarm: false,
    })
}

/// The monthly dollar figure: the amount Claude reports (stdin, else the
/// config file cache) against the lower of its limit and the manual budget,
/// or with only a manual budget, this machine's cost for the month.
fn monthly(
    snapshot: Option<&Snapshot>,
    now: i64,
    files: &Files,
    zone: Zone,
    on_stale_cache: impl FnOnce(),
) -> Option<MonthlyUse> {
    let Files {
        claude_json,
        home,
        cache_dir,
    } = *files;
    let mut account = Account::default();
    if detect(snapshot, &account, now).is_none() {
        account = plan::read_limited(claude_json, MAX_CONFIG_BYTES).unwrap_or_default();
        if has_stale_spend(&account, now) {
            on_stale_cache();
        }
    }
    let db = cost_store::cost_db(home);
    let cache = cache_dir.join(cost_store::LOCAL_TOTAL_FILE);
    monthly_use(snapshot, &account, &manual_budgets(home), now, || {
        cost_store::month_used(&db, &cache, zone, now)
    })
}

/// Whether the config file carries a spend figure old enough to refresh. A
/// cache from last month is old enough. The parser keeps only a spend figure
/// with a limit above zero, and `age` is zero for a cache from the future.
fn has_stale_spend(account: &Account, now: i64) -> bool {
    account
        .cache
        .as_ref()
        .is_some_and(|cache| cache.spend.is_some() && cache.age(now) >= PROBE_AFTER_SECS)
}

/// The words for a monthly figure. A stale cache projects nothing: it only
/// says how old it is, and that the cap was hit if the amount already passed it.
fn monthly_segment(m: &MonthlyUse, now: i64) -> Option<Segment> {
    // A cache holds the amount at its fetch time, so the pace is worked out
    // there: hours since the fetch must not dilute it.
    let seen = match m.source {
        Source::Cache { age, .. } => now - age,
        Source::Statusline | Source::Local => now,
    };
    let headroom = m.limit.headroom(seen)?;
    let label = match (m.source, m.own_budget) {
        (Source::Local, _) => "mo budget (local)",
        (_, true) => "mo budget",
        (_, false) => "mo",
    };
    let figure = match m.source {
        Source::Local => format!("${:.0}/${:.0} {label}", m.limit.used, m.limit.limit),
        Source::Statusline | Source::Cache { .. } => format!(
            "acct {} / {} {label}",
            money_whole(m.limit.used),
            money_whole(m.limit.limit)
        ),
    };
    let exceeded = headroom.state == State::Exceeded;
    let (words, alarm, short_ok) = match (m.source, headroom.state) {
        (Source::Cache { age, fresh: false }, _) => {
            let old = format!("({} old)", fmt_span(age));
            let words = if exceeded {
                format!(" CAP HIT {old}")
            } else {
                format!(" {old}")
            };
            (words, exceeded, false)
        }
        (_, State::Exceeded) => (" CAP HIT".to_string(), true, true),
        (_, State::WillExceed { at }) => (
            format!(", cap in {}", fmt_span((at - now).max(0))),
            true,
            true,
        ),
        (_, State::Under) => (", on pace".to_string(), false, true),
        (_, State::OnTrack) => (", near cap".to_string(), false, true),
        (_, State::Unknown) => (String::new(), false, true),
    };
    let mark = if alarm { ALARM_MARK } else { "" };
    let short = (short_ok && !words.is_empty()).then(|| format!("{mark}{figure}"));
    Some(Segment {
        text: format!("{mark}{figure}{words}"),
        short,
        priority: PRIORITY_MONTHLY,
        alarm,
    })
}

/// The 7 day or 5 hour segment of the statusline reading, when that window is
/// reached or on pace to be.
fn window(snapshot: &Snapshot, period: LimitPeriod, now: i64) -> Option<Segment> {
    let priority = match period {
        LimitPeriod::SevenDay => PRIORITY_SEVEN_DAY,
        LimitPeriod::FiveHour => PRIORITY_FIVE_HOUR,
        _ => return None,
    };
    let limit = snapshot
        .limits(now)
        .into_iter()
        .find(|l| l.period == period)?;
    let headroom = limit.headroom(now)?;
    let brief = brief(&limit, &headroom, now)?;
    // A brief is only given for a cap that is hit or on pace to be.
    Some(Segment {
        text: format!("{ALARM_MARK}{}", brief.text),
        short: None,
        priority,
        alarm: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const ENTERPRISE_CACHE: &str =
        include_str!("../../../telemetry/tests/fixtures/spend/enterprise-usage-based.json");
    const FIXTURE_FETCHED_MS: &str = "1788400000000";
    const MILLIS: i64 = 1000;
    const NOW: i64 = 1_800_000_000;
    /// More than the clock skew the cache reader allows.
    const TEN_DAYS_SECS: i64 = 10 * 24 * 3600;
    const WELL_AHEAD_SECS: i64 = 3600;

    fn cache_fetched(age: i64) -> String {
        ENTERPRISE_CACHE.replace(FIXTURE_FETCHED_MS, &((NOW - age) * MILLIS).to_string())
    }

    /// How many times the stale hook ran for `claude_json` content, with
    /// optional stdin dollars.
    fn calls(tag: &str, body: &str, snapshot: Option<&Snapshot>) -> usize {
        let dir = crate::testing::scratch_root(tag);
        let claude_json = dir.join(".claude.json");
        std::fs::write(&claude_json, body).unwrap();
        let count = Cell::new(0);
        let files = Files {
            claude_json: &claude_json,
            home: &dir,
            cache_dir: &dir,
        };
        build(snapshot, 0.0, NOW, &files, Zone::Utc, || {
            count.set(count.get() + 1)
        });
        count.get()
    }

    #[test]
    fn the_hook_runs_once_from_an_hour_old_and_not_before() {
        for (age, want) in [
            (PROBE_AFTER_SECS - 1, 0),
            (PROBE_AFTER_SECS, 1),
            (PROBE_AFTER_SECS + 1, 1),
        ] {
            let got = calls("budget-stale-age", &cache_fetched(age), None);
            assert_eq!(got, want, "age {age}");
        }
    }

    #[test]
    fn a_cache_from_last_month_is_stale() {
        let month = 40 * 24 * 3600;
        assert_eq!(calls("budget-stale-month", &cache_fetched(month), None), 1);
    }

    #[test]
    fn the_hook_does_not_run_without_a_usable_spend_figure() {
        let old = cache_fetched(PROBE_AFTER_SECS * 2);
        let disabled = old.replace("\"enabled\":true", "\"enabled\":false");
        let no_limit = old.replace("\"amount_minor\":150000", "\"amount_minor\":0");
        for (tag, body) in [
            ("budget-no-spend-disabled", disabled),
            ("budget-no-spend-zero-limit", no_limit),
            ("budget-no-spend-empty", "{}".to_string()),
            ("budget-no-spend-bad-json", "{not json".to_string()),
        ] {
            assert_eq!(calls(tag, &body, None), 0, "{tag}");
        }
    }

    #[test]
    fn the_hook_does_not_run_for_a_cache_from_the_future() {
        let body = cache_fetched(-WELL_AHEAD_SECS);
        assert_eq!(calls("budget-stale-future", &body, None), 0);
    }

    #[test]
    fn the_hook_does_not_run_when_stdin_carries_the_monthly_dollars() {
        let input = format!(
            r#"{{"rate_limits":{{"spend_limit":{{"used_percentage":82,"resets_at":{},"used_usd":410,"limit_usd":500,"period":"monthly"}}}}}}"#,
            NOW + TEN_DAYS_SECS
        );
        let snapshot = Snapshot::from_statusline(&input, NOW).expect("stdin snapshot");
        let old = cache_fetched(PROBE_AFTER_SECS * 2);
        assert_eq!(calls("budget-stdin-dollars", &old, Some(&snapshot)), 0);
    }
}
