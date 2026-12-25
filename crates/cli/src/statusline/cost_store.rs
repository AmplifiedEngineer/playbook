// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The status line's own cost totals in `playbook.db`. Each render adds the
//! change in a session's cost to today's row, so the month total is a sum
//! over days.

use crate::usage::aggregate::civil_from_days;
use crate::usage::tz::Zone;
use playbook_store::{
    Connection, OpenFlags, OptionalExtension, Result, Transaction, TransactionBehavior,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a render waits for the write lock before it skips the write.
pub const WRITE_BUSY_MS: u64 = 50;
/// How long a read waits for a writer.
pub const READ_BUSY_MS: u64 = 0;
/// Day rows older than this many days are removed.
pub const KEEP_DAYS: i64 = 400;
/// The least time between two prunes.
pub const PRUNE_EVERY_SECS: i64 = 86_400;
/// A drop in cost larger than this means the session started over.
pub const RESTART_DROP_USD: f64 = 0.10;

/// The file under the status line cache folder that holds the month total.
pub const LOCAL_TOTAL_FILE: &str = "monthly-local-total";
/// How long a stored month total is trusted before the database is read again.
pub const LOCAL_TOTAL_CACHE_SECONDS: i64 = 10;
/// The meta key that holds the time of the last prune.
const PRUNED_AT_KEY: &str = "pruned_at";
/// Cents in a dollar. Costs are compared in whole cents so a drop of exactly
/// [`RESTART_DROP_USD`] is not pushed over the line by float error.
const CENTS_PER_USD: f64 = 100.0;

/// Opens `playbook.db` for writing. Any failure is `None`, and so is an old
/// `sessions.db` that a hook has not moved yet.
pub fn open(path: &Path) -> Option<Connection> {
    playbook_data::playbook_db::open_without_move(path, Duration::from_millis(WRITE_BUSY_MS)).ok()
}

/// Adds what `session_id` cost since the last call to today's row. A cost that
/// is not a positive number, or a locked database, writes nothing; the next
/// call adds the whole difference.
pub fn record(path: &Path, zone: Zone, session_id: &str, cost_usd: f64, now: i64) {
    if session_id.is_empty() || !cost_usd.is_finite() || cost_usd <= 0.0 {
        return;
    }
    let Some(mut conn) = open(path) else { return };
    if !needs_write(&conn, session_id, cost_usd, now) {
        return;
    }
    let _ = write(&mut conn, zone, session_id, cost_usd, now);
}

/// Whether a write is due, found with plain reads so an unchanged cost never
/// takes the write lock. A failed read counts as due; the transaction then
/// decides.
fn needs_write(conn: &Connection, session_id: &str, cost_usd: f64, now: i64) -> bool {
    let Ok(stored) = stored_cost(conn, session_id) else {
        return true;
    };
    let Ok(last) = last_prune(conn) else {
        return true;
    };
    cost_delta(stored, cost_usd) > 0.0 || prune_due(last, now)
}

fn stored_cost(conn: &Connection, session_id: &str) -> Result<f64> {
    let stored = conn
        .query_row(
            "SELECT cost_usd FROM session_cost WHERE session_id = ?1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored.unwrap_or(0.0))
}

fn last_prune(conn: &Connection) -> Result<Option<i64>> {
    conn.query_row(
        "SELECT CAST(value AS INTEGER) FROM meta WHERE key = ?1",
        [PRUNED_AT_KEY],
        |r| r.get(0),
    )
    .optional()
}

fn prune_due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|at| now - at >= PRUNE_EVERY_SECS)
}

fn write(
    conn: &mut Connection,
    zone: Zone,
    session_id: &str,
    cost_usd: f64,
    now: i64,
) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stored = stored_cost(&tx, session_id)?;
    let delta = cost_delta(stored, cost_usd);
    if delta > 0.0 {
        tx.execute(
            "INSERT INTO day_cost (session_id, day_start, cost_usd) VALUES (?1, ?2, ?3)
             ON CONFLICT (session_id, day_start) DO UPDATE SET cost_usd = cost_usd + ?3",
            (session_id, zone.day_start(zone.day_of(now)), delta),
        )?;
        tx.execute(
            "INSERT INTO session_cost (session_id, cost_usd, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (session_id) DO UPDATE SET cost_usd = ?2, updated_at = ?3",
            (session_id, cost_usd, now),
        )?;
    }
    prune(&tx, zone, now)?;
    tx.commit()
}

/// What to add for a session whose stored cost is `stored` and whose cost now
/// is `cost`. A small dip is rounding and adds nothing; a large one means the
/// session started over.
fn cost_delta(stored: f64, cost: f64) -> f64 {
    if cost >= stored {
        return cost - stored;
    }
    let drop_cents = ((stored - cost) * CENTS_PER_USD).round();
    if drop_cents > (RESTART_DROP_USD * CENTS_PER_USD).round() {
        cost
    } else {
        0.0
    }
}

/// Removes rows older than [`KEEP_DAYS`], at most once per
/// [`PRUNE_EVERY_SECS`].
fn prune(tx: &Transaction, zone: Zone, now: i64) -> Result<()> {
    if !prune_due(last_prune(tx)?, now) {
        return Ok(());
    }
    let cutoff = zone.day_start(zone.day_of(now) - KEEP_DAYS);
    tx.execute("DELETE FROM day_cost WHERE day_start < ?1", [cutoff])?;
    tx.execute("DELETE FROM session_cost WHERE updated_at < ?1", [cutoff])?;
    tx.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = ?2",
        (PRUNED_AT_KEY, now.to_string()),
    )?;
    Ok(())
}

/// The database the costs live in, for the user at `home`.
pub fn cost_db(home: &Path) -> PathBuf {
    playbook_data::playbook_db::path_from(home)
}

/// The first instant of the calendar month holding `now` in `zone`.
pub fn month_start(zone: Zone, now: i64) -> i64 {
    let day = zone.day_of(now);
    let (_, _, day_of_month) = civil_from_days(day);
    zone.day_start(day - (day_of_month - 1))
}

/// The month total at `now`, from `cache` when it is fresh, else from the
/// database at `path` (stored in `cache` for next time).
pub fn month_used(path: &Path, cache: &Path, zone: Zone, now: i64) -> Option<f64> {
    let start = month_start(zone, now);
    if let Some(total) = cached(cache, now, start) {
        return Some(total);
    }
    let total = month_total(path, start)?;
    let _ = std::fs::write(cache, format!("{now} {total}"));
    Some(total)
}

fn cached(cache: &Path, now: i64, month_start: i64) -> Option<f64> {
    let text = std::fs::read_to_string(cache).ok()?;
    let (stamp, total) = text.trim().split_once(' ')?;
    let stamp: i64 = stamp.parse().ok()?;
    let total: f64 = total.parse().ok()?;
    let fresh = (0..LOCAL_TOTAL_CACHE_SECONDS).contains(&(now - stamp));
    (fresh && stamp >= month_start && total.is_finite()).then_some(total)
}

/// Dollars recorded on days starting at or after `month_start`, or `None`
/// when the database cannot be read right now.
pub fn month_total(path: &Path, month_start: i64) -> Option<f64> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).ok()?;
    conn.busy_timeout(Duration::from_millis(READ_BUSY_MS))
        .ok()?;
    conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0) FROM day_cost WHERE day_start >= ?1",
        [month_start],
        |r| r.get(0),
    )
    .ok()
}

/// The recorded cost of each of `ids` in the database at `path`. A session
/// with no row is missing from the map. Any read failure gives an empty map:
/// the cost is a column of the session list, not its source.
pub fn session_costs(path: &Path, ids: &[String]) -> std::collections::HashMap<String, f64> {
    let mut costs = std::collections::HashMap::new();
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(conn) = Connection::open_with_flags(path, flags) else {
        return costs;
    };
    if conn
        .busy_timeout(Duration::from_millis(READ_BUSY_MS))
        .is_err()
    {
        return costs;
    }
    let Ok(mut stmt) = conn.prepare("SELECT cost_usd FROM session_cost WHERE session_id = ?1")
    else {
        return costs;
    };
    for id in ids {
        if let Ok(Some(cost)) = stmt.query_row([id], |r| r.get::<_, f64>(0)).optional() {
            costs.insert(id.clone(), cost);
        }
    }
    costs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::scratch_root;

    const SECS_PER_DAY: i64 = 86_400;
    const SECS_PER_HOUR: i64 = 3_600;
    const EAST_5H: Zone = Zone::Fixed(5 * 3_600);
    const UTC: Zone = Zone::Utc;
    /// Day 20_000 at 12:00 UTC.
    const NOON: i64 = 20_000 * SECS_PER_DAY + 12 * SECS_PER_HOUR;
    const SESSION: &str = "s1";
    const OTHER: &str = "s2";
    const ONE_CENT: f64 = 0.01;
    const RACE_WRITERS: usize = 4;
    const RACE_ROUNDS: usize = 5;

    fn db(tag: &str) -> PathBuf {
        scratch_root(tag)
            .join("data")
            .join(playbook_data::playbook_db::FILE)
    }

    fn raw(path: &Path) -> Connection {
        Connection::open(path).unwrap()
    }

    fn day_rows(path: &Path) -> Vec<(i64, f64)> {
        let conn = raw(path);
        let mut stmt = conn
            .prepare("SELECT day_start, SUM(cost_usd) FROM day_cost GROUP BY day_start ORDER BY day_start")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn stored(path: &Path, sid: &str) -> Option<f64> {
        raw(path)
            .query_row(
                "SELECT cost_usd FROM session_cost WHERE session_id = ?1",
                [sid],
                |r| r.get(0),
            )
            .ok()
    }

    fn day_count(path: &Path) -> i64 {
        raw(path)
            .query_row("SELECT COUNT(*) FROM day_cost", [], |r| r.get(0))
            .unwrap()
    }

    fn seed_day(path: &Path, sid: &str, day_start: i64, cost: f64) {
        raw(path)
            .execute(
                "INSERT INTO day_cost (session_id, day_start, cost_usd) VALUES (?1, ?2, ?3)",
                (sid, day_start, cost),
            )
            .unwrap();
    }

    fn race_session(round: usize, writer: usize) -> String {
        format!("r{round}-{writer}")
    }

    fn today(zone: Zone, now: i64) -> i64 {
        zone.day_start(zone.day_of(now))
    }

    #[test]
    fn a_new_file_gets_the_schema_and_a_second_open_keeps_its_rows() {
        let path = db("cs-open");
        drop(open(&path).unwrap());
        seed_day(&path, SESSION, 5, 1.5);
        drop(open(&path).unwrap());
        assert_eq!(day_rows(&path), vec![(5, 1.5)]);
        let tables: i64 = raw(&path)
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('session_cost','day_cost','meta')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 3);
    }

    #[test]
    fn open_uses_the_write_ahead_log() {
        let path = db("cs-wal");
        let conn = open(&path).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn a_growing_cost_adds_only_the_difference() {
        let path = db("cs-grow");
        record(&path, UTC, SESSION, 1.0, NOON);
        record(&path, UTC, SESSION, 3.5, NOON + 5);
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 3.5)]);
        assert_eq!(stored(&path, SESSION), Some(3.5));
    }

    #[test]
    fn two_sessions_on_one_day_sum() {
        let path = db("cs-two");
        record(&path, UTC, SESSION, 1.25, NOON);
        record(&path, UTC, OTHER, 2.5, NOON);
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 3.75)]);
    }

    #[test]
    fn a_session_across_local_midnight_splits_its_cost() {
        let path = db("cs-midnight");
        let midnight = today(EAST_5H, NOON) + SECS_PER_DAY;
        record(&path, EAST_5H, SESSION, 2.0, midnight - 60);
        record(&path, EAST_5H, SESSION, 5.0, midnight + 60);
        assert_eq!(
            day_rows(&path),
            vec![(midnight - SECS_PER_DAY, 2.0), (midnight, 3.0)]
        );
    }

    #[test]
    fn an_unchanged_cost_does_not_wait_for_the_write_lock() {
        let path = db("cs-unchanged");
        record(&path, UTC, SESSION, 2.0, NOON);
        let blocker = raw(&path);
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        record(&path, UTC, SESSION, 2.0, NOON + 5);
        record(&path, UTC, SESSION, 2.0 - ONE_CENT, NOON + 10);
        let waited = started.elapsed();
        blocker.execute_batch("ROLLBACK").unwrap();
        assert!(waited < Duration::from_millis(WRITE_BUSY_MS), "{waited:?}");
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 2.0)]);
        assert_eq!(stored(&path, SESSION), Some(2.0));
    }

    #[test]
    fn a_write_that_loses_a_race_is_added_by_the_next_render() {
        let path = db("cs-race");
        drop(open(&path).unwrap());
        for round in 0..RACE_ROUNDS {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(RACE_WRITERS));
            let handles: Vec<_> = (0..RACE_WRITERS)
                .map(|n| {
                    let (path, barrier) = (path.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        let sid = race_session(round, n);
                        barrier.wait();
                        record(&path, UTC, &sid, 1.0, NOON);
                    })
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        }
        for round in 0..RACE_ROUNDS {
            for n in 0..RACE_WRITERS {
                record(&path, UTC, &race_session(round, n), 1.0, NOON);
            }
        }
        let total = RACE_ROUNDS * RACE_WRITERS;
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), total as f64)]);
    }

    #[test]
    fn hook_and_status_line_writers_share_the_file_without_losing_a_row_or_a_cent() {
        // Arrange
        let path = db("cs-mixed");
        drop(crate::sessions::store::open_at(&path).unwrap());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2 * RACE_WRITERS));
        let hook_id = |n: usize| format!("hook-{n}");
        let cost_of = |n: usize| (n + 1) as f64;

        // Act
        let mut handles = Vec::new();
        for n in 0..RACE_WRITERS {
            let (hook_path, hook_gate, id) = (path.clone(), barrier.clone(), hook_id(n));
            handles.push(std::thread::spawn(move || {
                hook_gate.wait();
                let conn = crate::sessions::store::open_at(&hook_path).unwrap();
                crate::sessions::store::prompt(&conn, &id, NOON).unwrap();
            }));
            let (line_path, line_gate, sid) = (path.clone(), barrier.clone(), race_session(0, n));
            handles.push(std::thread::spawn(move || {
                line_gate.wait();
                record(&line_path, UTC, &sid, cost_of(n), NOON);
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        for n in 0..RACE_WRITERS {
            record(&path, UTC, &race_session(0, n), cost_of(n), NOON);
        }

        // Assert
        let rows: i64 = raw(&path)
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, RACE_WRITERS as i64);
        let total: f64 = (0..RACE_WRITERS).map(cost_of).sum();
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), total)]);
    }

    #[test]
    fn the_day_follows_the_zone_given() {
        let utc = db("cs-zone-utc");
        let east = db("cs-zone-east");
        let late = 20_000 * SECS_PER_DAY + 23 * SECS_PER_HOUR;
        record(&utc, UTC, SESSION, 1.0, late);
        record(&east, EAST_5H, SESSION, 1.0, late);
        assert_ne!(day_rows(&utc)[0].0, day_rows(&east)[0].0);
    }

    #[test]
    fn a_big_drop_counts_as_a_restart() {
        let path = db("cs-restart");
        record(&path, UTC, SESSION, 4.0, NOON);
        record(&path, UTC, SESSION, 1.0, NOON + 5);
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 5.0)]);
        assert_eq!(stored(&path, SESSION), Some(1.0));
    }

    #[test]
    fn a_dip_of_a_cent_changes_nothing() {
        let path = db("cs-dip");
        record(&path, UTC, SESSION, 4.0, NOON);
        record(&path, UTC, SESSION, 4.0 - ONE_CENT, NOON + 5);
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 4.0)]);
        assert_eq!(stored(&path, SESSION), Some(4.0));
    }

    #[test]
    fn a_drop_of_exactly_the_limit_is_rounding_and_one_cent_more_is_a_restart() {
        let at_limit = db("cs-edge-at");
        record(&at_limit, UTC, SESSION, 2.0, NOON);
        record(&at_limit, UTC, SESSION, 2.0 - RESTART_DROP_USD, NOON + 5);
        assert_eq!(stored(&at_limit, SESSION), Some(2.0));
        let past = db("cs-edge-past");
        record(&past, UTC, SESSION, 2.0, NOON);
        let low = 2.0 - RESTART_DROP_USD - ONE_CENT;
        record(&past, UTC, SESSION, low, NOON + 5);
        assert_eq!(stored(&past, SESSION), Some(low));
        assert_eq!(day_rows(&past), vec![(today(UTC, NOON), 2.0 + low)]);
    }

    #[test]
    fn a_cost_that_is_zero_negative_or_not_finite_writes_nothing() {
        let path = db("cs-bad");
        for cost in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            record(&path, UTC, SESSION, cost, NOON);
        }
        record(&path, UTC, "", 1.0, NOON);
        assert!(!path.exists());
    }

    #[test]
    fn a_held_write_lock_skips_the_write_and_the_next_record_catches_up() {
        let path = db("cs-lock");
        record(&path, UTC, SESSION, 1.0, NOON);
        let blocker = raw(&path);
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        record(&path, UTC, SESSION, 4.0, NOON + 5);
        blocker.execute_batch("ROLLBACK").unwrap();
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 1.0)]);
        record(&path, UTC, SESSION, 4.0, NOON + 10);
        assert_eq!(day_rows(&path), vec![(today(UTC, NOON), 4.0)]);
    }

    #[test]
    fn a_read_while_a_writer_commits_is_not_blocked() {
        let path = db("cs-read-lock");
        record(&path, UTC, SESSION, 2.0, NOON);
        let blocker = raw(&path);
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert_eq!(month_total(&path, 0), Some(2.0));
    }

    #[test]
    fn the_month_total_ignores_days_before_the_month_start() {
        let path = db("cs-month");
        drop(open(&path).unwrap());
        seed_day(&path, SESSION, 100, 7.0);
        seed_day(&path, SESSION, 200, 1.5);
        seed_day(&path, OTHER, 200, 2.0);
        assert_eq!(month_total(&path, 200), Some(3.5));
        assert_eq!(month_total(&path, 300), Some(0.0));
    }

    #[test]
    fn the_month_total_of_a_missing_file_is_none() {
        assert_eq!(month_total(&db("cs-missing"), 0), None);
    }

    #[test]
    fn a_file_that_is_not_a_database_is_left_alone() {
        let path = db("cs-corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let junk = b"this is not a sqlite file, it is just text".repeat(8);
        std::fs::write(&path, &junk).unwrap();
        assert!(open(&path).is_none());
        record(&path, UTC, SESSION, 1.0, NOON);
        assert_eq!(month_total(&path, 0), None);
        assert_eq!(std::fs::read(&path).unwrap(), junk);
    }

    fn old_row_setup(tag: &str) -> (PathBuf, i64, i64) {
        let path = db(tag);
        drop(open(&path).unwrap());
        let cutoff = today(UTC, NOON) - KEEP_DAYS * SECS_PER_DAY;
        (path, cutoff, cutoff - SECS_PER_DAY)
    }

    #[test]
    fn a_prune_keeps_the_oldest_allowed_day_and_drops_the_one_before() {
        let (path, edge, older) = old_row_setup("cs-prune");
        seed_day(&path, OTHER, edge, 1.0);
        seed_day(&path, OTHER, older, 1.0);
        record(&path, UTC, SESSION, 1.0, NOON);
        let days: Vec<i64> = day_rows(&path).into_iter().map(|r| r.0).collect();
        assert_eq!(days, vec![edge, today(UTC, NOON)]);
    }

    #[test]
    fn a_prune_runs_at_most_once_per_interval() {
        let (path, _, older) = old_row_setup("cs-prune-once");
        record(&path, UTC, SESSION, 1.0, NOON);
        seed_day(&path, OTHER, older, 1.0);
        record(&path, UTC, SESSION, 2.0, NOON + PRUNE_EVERY_SECS - 1);
        assert_eq!(day_count(&path), 3);
        record(&path, UTC, SESSION, 3.0, NOON + PRUNE_EVERY_SECS);
        let days: Vec<i64> = day_rows(&path).into_iter().map(|r| r.0).collect();
        assert!(!days.contains(&older), "{days:?}");
    }

    /// 2026-09-30 22:00 UTC, which is 03:00 on 1 October at UTC+5.
    const LAST_NIGHT_UTC: i64 = 1_790_805_600;
    const MONTH_FILE: &str = "month-cache";

    fn cache(tag: &str) -> PathBuf {
        scratch_root(tag).join(MONTH_FILE)
    }

    #[test]
    fn the_month_starts_at_local_midnight_on_the_first() {
        let sept_1_utc = LAST_NIGHT_UTC - 22 * SECS_PER_HOUR - 29 * SECS_PER_DAY;
        let oct_1_east = LAST_NIGHT_UTC - 3 * SECS_PER_HOUR;
        assert_eq!(month_start(UTC, LAST_NIGHT_UTC), sept_1_utc);
        assert_eq!(month_start(EAST_5H, LAST_NIGHT_UTC), oct_1_east);
    }

    #[test]
    fn a_cost_just_before_local_month_end_is_in_the_old_month() {
        let path = db("cs-edge-month");
        let before = LAST_NIGHT_UTC - 4 * SECS_PER_HOUR;
        record(&path, EAST_5H, SESSION, 3.0, before);
        record(&path, EAST_5H, OTHER, 4.0, LAST_NIGHT_UTC);
        let used = month_used(&path, &cache("cs-edge-cache"), EAST_5H, LAST_NIGHT_UTC);
        assert_eq!(used, Some(4.0));
    }

    #[test]
    fn a_fresh_cached_total_is_used_and_a_stale_one_is_read_again() {
        let path = db("cs-cache");
        let file = cache("cs-cache-file");
        record(&path, UTC, SESSION, 2.0, NOON);
        assert_eq!(month_used(&path, &file, UTC, NOON), Some(2.0));
        record(&path, UTC, SESSION, 6.0, NOON + 1);
        let fresh = NOON + LOCAL_TOTAL_CACHE_SECONDS - 1;
        assert_eq!(month_used(&path, &file, UTC, fresh), Some(2.0));
        let stale = NOON + LOCAL_TOTAL_CACHE_SECONDS;
        assert_eq!(month_used(&path, &file, UTC, stale), Some(6.0));
    }

    #[test]
    fn a_cached_total_from_an_earlier_month_is_not_used() {
        let path = db("cs-cache-month");
        let file = cache("cs-cache-month-file");
        let start = month_start(UTC, NOON);
        std::fs::write(&file, format!("{} 99", start - 1)).unwrap();
        assert_eq!(month_used(&path, &file, UTC, start), None);
    }

    #[test]
    fn the_costs_live_in_playbook_db_in_the_data_folder() {
        let home = Path::new("/home/x");
        let data = playbook_data::data_dir_from(home);
        assert_eq!(cost_db(home), data.join("playbook.db"));
    }
}
