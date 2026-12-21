// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Detached cache refreshes: a lock, a failure wait, a watchdog and `PATH`
//! lookup, shared by every background command the status line starts.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Seconds a background command may run before its watchdog kills it.
const REFRESH_TIMEOUT_SECS: u32 = 60;
/// Slack after the watchdog fires, so a lock is never stale while its run lives.
const LOCK_GRACE_SECS: i64 = 10;
/// Age after which a refresh lock is treated as abandoned.
const LOCK_STALE_SECS: i64 = REFRESH_TIMEOUT_SECS as i64 + LOCK_GRACE_SECS;
/// Seconds to wait after a failed refresh before calling the command again. A
/// branch with no PR fails on every call, and the status line renders every
/// few seconds. Without this wait, each render spends GitHub rate limit.
const FAILED_RETRY_SECS: i64 = 300;
/// Age given to a cache or marker file that does not exist yet.
const MISSING_AGE_SECS: i64 = 999_999;

const REFRESH_SCRIPT: &str = r#"lock="$1"; cache="$2"; failed="$3"; tmp="$2.tmp.$$"; limit="$4"; shift 4
trap 'rm -f "$lock"' EXIT
NO_COLOR=1 GIT_TERMINAL_PROMPT=0 "$@" >"$tmp" 2>/dev/null &
pid=$!
( sleep "$limit"; kill "$pid" 2>/dev/null ) >/dev/null 2>&1 &
dog=$!
if wait "$pid" && mv "$tmp" "$cache"; then rm -f "$failed"; else rm -f "$tmp"; : >"$failed"; fi
pkill -P "$dog" 2>/dev/null; kill "$dog" 2>/dev/null
"#;

/// First executable named `name` on `path`.
pub(crate) fn find_in_path(name: &str, path: &str) -> Option<PathBuf> {
    path.split(':').filter(|d| !d.is_empty()).find_map(|dir| {
        let cand = Path::new(dir).join(name);
        let meta = std::fs::metadata(&cand).ok()?;
        (meta.is_file() && is_executable(&meta)).then_some(cand)
    })
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &std::fs::Metadata) -> bool {
    true
}

/// File mtime in epoch seconds, 0 when it cannot be read.
fn file_mtime(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(crate::common::time::epoch_secs_of)
        .unwrap_or(0)
}

/// Age of `p` in seconds, or `missing` when the file does not exist.
pub(crate) fn age_of(p: &Path, now: i64, missing: i64) -> i64 {
    if p.is_file() {
        now - file_mtime(p)
    } else {
        missing
    }
}

fn beside(cache: &Path, suffix: &str) -> PathBuf {
    let mut path = cache.as_os_str().to_owned();
    path.push(suffix);
    PathBuf::from(path)
}

/// The file a failed refresh of `cache` touches, and a good one removes.
fn failed_marker(cache: &Path) -> PathBuf {
    beside(cache, ".failed")
}

/// Whether `cache` is older than `ttl` and no refresh failed within the last
/// [`FAILED_RETRY_SECS`], or within `ttl` when that is longer.
pub(crate) fn refresh_due(cache: &Path, now: i64, ttl: i64) -> bool {
    let wait = ttl.max(FAILED_RETRY_SECS);
    let failed_age = age_of(&failed_marker(cache), now, MISSING_AGE_SECS);
    // A marker dated further ahead than the whole wait means the clock went
    // back; without this it would hold every refresh until the clock caught up.
    let failure_settled = failed_age >= wait || failed_age < -wait;
    age_of(cache, now, MISSING_AGE_SECS) >= ttl && failure_settled
}

/// Runs `bin` in the background to refresh `cache`, guarded by `cache.lock` so
/// at most one refresh is in flight. Never waits for the child. `cwd` is the
/// child's working folder. Each `envs` entry sets a variable in the child, or
/// removes it when the value is `None`.
pub(crate) fn fire(
    bin: &Path,
    cache: &Path,
    now: i64,
    args: &[String],
    cwd: Option<&Path>,
    envs: &[(&str, Option<&str>)],
) {
    let lock = beside(cache, ".lock");
    if age_of(&lock, now, 0) > LOCK_STALE_SECS {
        let _ = std::fs::remove_file(&lock);
    }
    if std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
        .is_err()
    {
        return;
    }
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(REFRESH_SCRIPT)
        .arg("_")
        .arg(&lock)
        .arg(cache)
        .arg(failed_marker(cache))
        .arg(REFRESH_TIMEOUT_SECS.to_string())
        .arg(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    for (key, value) in envs {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let spawned = cmd.spawn();
    if spawned.is_err() {
        let _ = std::fs::remove_file(&lock);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_lock_stays_fresh_for_longer_than_the_watchdog_allows_the_run() {
        assert!(LOCK_STALE_SECS > i64::from(REFRESH_TIMEOUT_SECS));
    }

    use super::*;

    const FIRE_WAIT_SECS: u64 = 10;
    const POLL_MILLIS: u64 = 20;

    #[test]
    fn a_missing_or_expired_cache_is_due_and_a_fresh_one_is_not() {
        let dir = crate::testing::scratch_root("statusline-due-cache");
        let cache = dir.join("pr-x.json");
        let now = crate::common::time::now_secs();
        assert!(refresh_due(&cache, now, 60));
        std::fs::write(&cache, "{}").unwrap();
        assert!(!refresh_due(&cache, now, 60));
        assert!(refresh_due(&cache, now + 60, 60));
    }

    #[test]
    fn a_failed_refresh_holds_the_next_call_for_the_retry_wait() {
        let dir = crate::testing::scratch_root("statusline-due-failed");
        let cache = dir.join("pr-x.json");
        let now = crate::common::time::now_secs();
        std::fs::write(failed_marker(&cache), "").unwrap();
        assert!(!refresh_due(&cache, now, 60));
        assert!(!refresh_due(&cache, now + FAILED_RETRY_SECS - 1, 60));
        assert!(refresh_due(&cache, now + FAILED_RETRY_SECS, 60));
    }

    #[test]
    fn a_fresh_cache_is_not_due_even_after_an_old_failure() {
        let dir = crate::testing::scratch_root("statusline-due-fresh-after-failure");
        let cache = dir.join("pr-x.json");
        let now = crate::common::time::now_secs();
        std::fs::write(failed_marker(&cache), "").unwrap();
        std::fs::write(&cache, "{}").unwrap();
        assert!(!refresh_due(
            &cache,
            now + FAILED_RETRY_SECS,
            FAILED_RETRY_SECS * 2
        ));
    }

    #[test]
    fn a_marker_far_in_the_future_after_a_clock_change_does_not_hold_refreshes() {
        let dir = crate::testing::scratch_root("statusline-due-clock-back");
        let cache = dir.join("pr-x.json");
        let now = crate::common::time::now_secs();
        std::fs::write(failed_marker(&cache), "").unwrap();
        assert!(!refresh_due(&cache, now - 1, 60));
        assert!(refresh_due(&cache, now - FAILED_RETRY_SECS - 1, 60));
    }

    #[test]
    fn a_ttl_longer_than_the_retry_wait_also_spaces_failed_calls() {
        let dir = crate::testing::scratch_root("statusline-due-long-ttl");
        let cache = dir.join("pr-x.json");
        let now = crate::common::time::now_secs();
        let ttl = FAILED_RETRY_SECS * 2;
        std::fs::write(failed_marker(&cache), "").unwrap();
        assert!(!refresh_due(&cache, now + FAILED_RETRY_SECS, ttl));
        assert!(refresh_due(&cache, now + ttl, ttl));
    }

    #[test]
    fn fire_runs_in_the_given_folder_with_the_given_environment() {
        let dir = crate::testing::scratch_root("statusline-fire-cwd-envs");
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let cache = dir.join("c.json");
        let args = [
            "-c".to_string(),
            r#"pwd -P; echo "$PB_T_SET"; echo "${HOME-unset}""#.to_string(),
        ];
        fire(
            Path::new("/bin/sh"),
            &cache,
            crate::common::time::now_secs(),
            &args,
            Some(&work),
            &[("PB_T_SET", Some("1")), ("HOME", None)],
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(FIRE_WAIT_SECS);
        while !cache.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(POLL_MILLIS));
        }
        let out = std::fs::read_to_string(&cache).expect("the refresh wrote its cache");
        let lines: Vec<&str> = out.lines().collect();
        let want = work.canonicalize().unwrap();
        assert_eq!(lines, [want.to_str().unwrap(), "1", "unset"]);
    }
}
