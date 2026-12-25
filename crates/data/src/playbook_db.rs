// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook.db` in the data folder: the session rows the hooks write and the
//! cost totals the status line writes. This module owns the schema, the
//! version row and the one open call.
//!
//! On first open a hook or a command moves an old `sessions.db` into it with
//! [`crate::migrate`]. When both files exist, `playbook.db` wins and the old
//! file is set aside, because a merge by primary key would drop events. The
//! status line never moves the file: while only `sessions.db` exists it skips
//! its write, so the first `playbook.db` is always a complete copy.

use crate::migrate::{migrate, notice, set_aside, Move, Outcome, Policy};
use playbook_common::atomic::{ensure_private_dir, make_db_file_private};
use playbook_common::sqlite::retry_busy;
use playbook_store::{schema, Connection};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The file name inside the data folder.
pub const FILE: &str = "playbook.db";
/// The file the session rows lived in before this one.
pub const LEGACY_SESSIONS_FILE: &str = "sessions.db";
/// The layout this build writes.
pub const SCHEMA_VERSION: i64 = 1;

/// Times are Unix seconds. `meta` is created by `schema::check_and_stamp`.
const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS sessions (
    session_id TEXT PRIMARY KEY,
    agent TEXT,
    cwd TEXT,
    repo TEXT,
    branch TEXT,
    worktree TEXT,
    convention TEXT,
    pr_number INTEGER,
    pr_kind TEXT,
    pr_head_oid TEXT,
    pr_base TEXT,
    pr_checked_at INTEGER,
    started_at INTEGER,
    last_prompt_at INTEGER,
    last_stop_at INTEGER,
    waiting_since INTEGER,
    waiting_after_prompt INTEGER NOT NULL DEFAULT 0,
    ended_at INTEGER,
    end_reason TEXT,
    crashed_at INTEGER,
    closed_at INTEGER,
    closed_reason TEXT,
    close_blocked_at INTEGER,
    close_blocked_reason TEXT
);
CREATE TABLE IF NOT EXISTS session_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT
);
CREATE TABLE IF NOT EXISTS lifecycle_actions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    action TEXT NOT NULL,
    target TEXT,
    result TEXT,
    tip_sha TEXT,
    undo_hint TEXT
);
CREATE TABLE IF NOT EXISTS session_cost (
    session_id TEXT PRIMARY KEY,
    cost_usd REAL NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS day_cost (
    session_id TEXT NOT NULL,
    day_start INTEGER NOT NULL,
    cost_usd REAL NOT NULL,
    PRIMARY KEY (session_id, day_start)
);
";

/// `playbook.db` in the data folder `data`.
pub fn path_in(data: &Path) -> PathBuf {
    data.join(FILE)
}

/// `playbook.db` of the user whose home folder is `home`.
pub fn path_from(home: &Path) -> PathBuf {
    path_in(&crate::data_dir_from(home))
}

fn legacy_of(path: &Path) -> PathBuf {
    path.with_file_name(LEGACY_SESSIONS_FILE)
}

/// Whether an old `sessions.db` still waits to move into `path`.
pub fn waiting(path: &Path) -> bool {
    let legacy = legacy_of(path);
    legacy != path && legacy.is_file() && !path.exists()
}

/// Moves an old `sessions.db` next to `path` into it. A move that cannot run
/// now (another process holds it, or the old file is busy) is an error while
/// `path` does not exist, so the caller creates nothing and the next open
/// tries again. A corrupt old file is set aside, and a fresh file starts.
pub fn prepare(path: &Path) -> Result<(), String> {
    let legacy = legacy_of(path);
    if legacy == path || !legacy.is_file() {
        return Ok(());
    }
    let step = Move {
        old: legacy.clone(),
        new: path.to_path_buf(),
        policy: Policy::KeepNew,
    };
    match migrate(&step) {
        Ok(Outcome::Corrupt(e)) => {
            set_aside(&legacy)?;
            notice(&format!(
                "playbook: set aside the unreadable {} ({e}) and started a new {FILE}",
                legacy.display()
            ));
        }
        Ok(Outcome::Moved) => notice(&format!(
            "playbook: moved {} to {}",
            legacy.display(),
            path.display()
        )),
        Ok(_) => {}
        Err(e) if !path.exists() => return Err(e),
        Err(_) => {}
    }
    if waiting(path) {
        return Err(format!(
            "{} waits to move to {FILE}; try again",
            legacy.display()
        ));
    }
    Ok(())
}

/// Opens `path`, creating it with its schema, after [`prepare`]. A file
/// stamped by a newer build is refused before any table is touched. `busy`
/// is the wait for the write lock and the budget for the first statements.
pub fn open_at(path: &Path, busy: Duration) -> Result<Connection, String> {
    prepare(path)?;
    create(path, busy)
}

/// [`open_at`] for the status line: it never moves the old file, and skips
/// (an error) while only `sessions.db` exists.
pub fn open_without_move(path: &Path, busy: Duration) -> Result<Connection, String> {
    if waiting(path) {
        return Err(format!(
            "{LEGACY_SESSIONS_FILE} has not moved to {FILE} yet"
        ));
    }
    create(path, busy)
}

fn create(path: &Path, busy: Duration) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    // Owner only before SQLite creates it: the rows hold local paths.
    make_db_file_private(path)?;
    let conn = Connection::open(path).map_err(|e| format!("failed to open {FILE}: {e}"))?;
    // Before any statement that can contend for the write lock: the default
    // busy timeout is 0.
    conn.busy_timeout(busy)
        .map_err(|e| format!("failed to set busy_timeout on {FILE}: {e}"))?;
    // The WAL switch skips the busy handler, so retry it for a bounded time.
    retry_busy(|| conn.pragma_update(None, "journal_mode", "WAL"), busy)
        .map_err(|e| format!("failed to set journal_mode=WAL on {FILE}: {e}"))?;
    // In WAL mode NORMAL cannot corrupt the file, and it skips an fsync per
    // commit, which keeps a hook write fast.
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| format!("failed to set synchronous on {FILE}: {e}"))?;
    schema::check_and_stamp(&conn, FILE, SCHEMA_VERSION).map_err(|e| e.to_string())?;
    retry_busy(|| conn.execute_batch(SCHEMA_SQL), busy)
        .map_err(|e| format!("failed to create the {FILE} schema: {e}"))?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const BUSY: Duration = Duration::from_millis(2000);

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "playbook-db-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A `sessions.db` as 0.45.0 wrote it: version 1, the three tables, and
    /// an event id gap so `sqlite_sequence` matters.
    fn old_sessions(dir: &Path) -> PathBuf {
        let path = dir.join(LEGACY_SESSIONS_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
             INSERT INTO meta VALUES ('schema_version', '1');
             CREATE TABLE sessions (session_id TEXT PRIMARY KEY, agent TEXT, cwd TEXT,
               repo TEXT, branch TEXT, worktree TEXT, convention TEXT, pr_number INTEGER,
               pr_kind TEXT, pr_head_oid TEXT, pr_base TEXT, pr_checked_at INTEGER,
               started_at INTEGER, last_prompt_at INTEGER, last_stop_at INTEGER,
               waiting_since INTEGER, waiting_after_prompt INTEGER NOT NULL DEFAULT 0,
               ended_at INTEGER, end_reason TEXT, crashed_at INTEGER, closed_at INTEGER,
               closed_reason TEXT, close_blocked_at INTEGER, close_blocked_reason TEXT);
             CREATE TABLE session_events (id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL, detail TEXT);
             CREATE TABLE lifecycle_actions (id INTEGER PRIMARY KEY AUTOINCREMENT,
               at INTEGER NOT NULL, session_id TEXT NOT NULL, action TEXT NOT NULL,
               target TEXT, result TEXT, tip_sha TEXT, undo_hint TEXT);
             INSERT INTO sessions (session_id, agent, started_at) VALUES ('a', 'claude-code', 10);
             INSERT INTO sessions (session_id, agent, started_at) VALUES ('b', 'claude-code', 20);
             INSERT INTO session_events (session_id, at, kind) VALUES ('a', 10, 'start');
             INSERT INTO session_events (session_id, at, kind) VALUES ('a', 11, 'stop');
             DELETE FROM session_events WHERE id = 2;
             INSERT INTO lifecycle_actions (at, session_id, action) VALUES (12, 'a', 'close');",
        )
        .unwrap();
        path
    }

    fn count(conn: &Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn an_old_sessions_db_moves_with_every_row_and_its_event_ids() {
        // Arrange
        let dir = scratch("move");
        let old = old_sessions(&dir);
        let new = path_in(&dir);

        // Act
        let conn = open_at(&new, BUSY).unwrap();
        conn.execute(
            "INSERT INTO session_events (session_id, at, kind) VALUES ('a', 13, 'x')",
            [],
        )
        .unwrap();

        // Assert
        assert!(!old.exists());
        assert!(dir.join("sessions.db.migrated").exists());
        assert_eq!(count(&conn, "sessions"), 2);
        assert_eq!(count(&conn, "lifecycle_actions"), 1);
        assert_eq!(count(&conn, "session_cost"), 0);
        let newest: i64 = conn
            .query_row("SELECT MAX(id) FROM session_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(newest, 3, "the deleted id 2 is not reused");
    }

    #[test]
    fn a_second_open_moves_nothing() {
        let dir = scratch("twice");
        old_sessions(&dir);
        let new = path_in(&dir);
        drop(open_at(&new, BUSY).unwrap());
        let migrated = dir.join("sessions.db.migrated");
        let stamp = fs::metadata(&migrated).unwrap().modified().unwrap();

        drop(open_at(&new, BUSY).unwrap());

        assert_eq!(fs::metadata(&migrated).unwrap().modified().unwrap(), stamp);
    }

    #[test]
    fn with_both_files_playbook_db_keeps_its_rows_and_the_old_file_is_set_aside() {
        // Arrange
        let dir = scratch("both");
        let new = path_in(&dir);
        let conn = create(&new, BUSY).unwrap();
        conn.execute("INSERT INTO sessions (session_id) VALUES ('kept')", [])
            .unwrap();
        drop(conn);
        old_sessions(&dir);

        // Act
        let conn = open_at(&new, BUSY).unwrap();

        // Assert
        assert_eq!(count(&conn, "sessions"), 1);
        assert!(!dir.join(LEGACY_SESSIONS_FILE).exists());
        assert!(dir.join("sessions.db.migrated").exists());
    }

    #[test]
    fn a_corrupt_sessions_db_is_set_aside_and_a_new_file_starts() {
        let dir = scratch("corrupt");
        fs::write(dir.join(LEGACY_SESSIONS_FILE), b"not a database at all").unwrap();

        let conn = open_at(&path_in(&dir), BUSY).unwrap();

        assert_eq!(count(&conn, "sessions"), 0);
        assert!(!dir.join(LEGACY_SESSIONS_FILE).exists());
    }

    #[test]
    fn the_status_line_open_skips_while_only_sessions_db_exists() {
        // Arrange
        let dir = scratch("skip");
        old_sessions(&dir);
        let new = path_in(&dir);

        // Act
        let skipped = open_without_move(&new, BUSY);

        // Assert
        assert!(skipped.is_err());
        assert!(!new.exists(), "the status line created nothing");
        drop(open_at(&new, BUSY).unwrap());
        assert!(open_without_move(&new, BUSY).is_ok());
    }

    #[test]
    fn a_newer_playbook_db_is_refused_and_left_unchanged() {
        let dir = scratch("newer");
        let new = path_in(&dir);
        let conn = Connection::open(&new).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
             INSERT INTO meta VALUES ('schema_version', '99');",
        )
        .unwrap();
        drop(conn);

        let err = open_at(&new, BUSY).unwrap_err();

        assert!(err.contains("playbook.db"), "{err}");
        let conn = Connection::open(&new).unwrap();
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 1);
    }
}
