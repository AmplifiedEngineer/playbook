// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Starts one detached `claude -p /usage` when the cached monthly spend
//! figure is stale. Claude Code fetches usage with its own login and rewrites
//! its cache, so the playbook reads no token and calls no endpoint.

use super::budget::PROBE_AFTER_SECS;
use super::{refresh, Env};
use std::path::Path;

/// Set to `false` to turn the probe off.
const PROBE_FLAG: &str = "STATUSLINE_USAGE_PROBE";
const CLAUDE_BIN: &str = "claude";
const CONFIG_DIR_VAR: &str = "CLAUDE_CONFIG_DIR";
const HOME_VAR: &str = "HOME";
const PROBE_CACHE_PREFIX: &str = "usage-probe-";
const PROBE_CACHE_SUFFIX: &str = ".json";
const WORK_DIR: &str = "usage-probe-work";
#[cfg(unix)]
const WORK_DIR_MODE: u32 = 0o700;
/// Hooks and telemetry are off so the probe has no side effects, and with no
/// `--mcp-config` the strict flag starts no MCP server for the watchdog to miss.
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

/// The environment changes that point the probe at the config the render
/// read: a detached child inherits the process environment, not `env`.
pub(crate) fn probe_envs<'a>(env: &'a Env, home: &'a str) -> [(&'static str, Option<&'a str>); 2] {
    [
        (CONFIG_DIR_VAR, env.get(CONFIG_DIR_VAR)),
        (HOME_VAR, Some(home)),
    ]
}

/// Starts the probe unless it is off, `claude` is not on `env`'s `PATH`, the
/// cache folder is relative or the hourly limit for this config has not passed.
pub(crate) fn start(env: &Env, home: &str, claude_json: &Path, cache_dir: &Path, now: i64) {
    if !env.flag(PROBE_FLAG) || !cache_dir.is_absolute() {
        return;
    }
    let Some(claude) = env
        .get("PATH")
        .and_then(|path| refresh::find_in_path(CLAUDE_BIN, path))
    else {
        return;
    };
    let slug = crate::common::slug::slugify(&claude_json.to_string_lossy());
    let cache = cache_dir.join(format!("{PROBE_CACHE_PREFIX}{slug}{PROBE_CACHE_SUFFIX}"));
    if !refresh::refresh_due(&cache, now, PROBE_AFTER_SECS) {
        return;
    }
    let work = cache_dir.join(WORK_DIR);
    if !make_private_dir(&work) {
        return;
    }
    let args: Vec<String> = PROBE_ARGS.iter().map(|a| a.to_string()).collect();
    refresh::fire(
        &claude,
        &cache,
        now,
        &args,
        Some(&work),
        &probe_envs(env, home),
    );
}

/// Creates `dir` readable by this user only.
fn make_private_dir(dir: &Path) -> bool {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, WORK_DIR_MODE);
    builder.create(dir).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const NEGATIVE_WAIT: Duration = Duration::from_secs(2);
    const POSITIVE_WAIT: Duration = Duration::from_secs(20);
    const POLL: Duration = Duration::from_millis(20);
    const NOW: i64 = 1_800_000_000;

    fn wait_for(path: &Path, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if path.exists() {
                return true;
            }
            std::thread::sleep(POLL);
        }
        path.exists()
    }

    /// A folder holding a `claude` that writes `marker` when it runs.
    fn stub_claude(root: &Path, marker: &Path) -> PathBuf {
        let dir = root.join("stub");
        std::fs::create_dir_all(&dir).unwrap();
        let claude = dir.join("claude");
        std::fs::write(
            &claude,
            format!("#!/bin/sh\n: > '{}'\necho '{{}}'\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    fn env_with_path(stub: &Path) -> Env {
        let path = format!("{}:/usr/bin:/bin", stub.display());
        Env::from_pairs([("PATH", path.as_str())])
    }

    #[test]
    fn probe_envs_targets_the_config_the_render_read() {
        let home = "/h";
        let set = Env::from_pairs([("CLAUDE_CONFIG_DIR", "/cfg")]);
        assert_eq!(
            probe_envs(&set, home),
            [("CLAUDE_CONFIG_DIR", Some("/cfg")), ("HOME", Some(home))]
        );
        for pairs in [vec![], vec![("CLAUDE_CONFIG_DIR", "")]] {
            let env = Env::from_pairs(pairs);
            assert_eq!(
                probe_envs(&env, home),
                [("CLAUDE_CONFIG_DIR", None), ("HOME", Some(home))]
            );
        }
    }

    /// Removes a folder created under the current directory, even when an
    /// assertion fails first.
    struct RemoveOnDrop(PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_relative_cache_folder_starts_no_probe() {
        let root = crate::testing::scratch_root("usage-probe-relative");
        let marker = root.join("ran");
        let env = env_with_path(&stub_claude(&root, &marker));
        let claude_json = root.join(".claude.json");

        let relative = PathBuf::from(format!("usage-probe-rel-{}", crate::testing::run_id()));
        let guard = RemoveOnDrop(relative.clone());
        start(&env, "/h", &claude_json, &relative, NOW);
        let ran = wait_for(&marker, NEGATIVE_WAIT);
        let made = relative.exists();
        drop(guard);
        assert!(!ran, "a relative cache folder must not start a probe");
        assert!(!made, "a relative cache folder must not be created");

        let absolute = root.join("cache");
        start(&env, "/h", &claude_json, &absolute, NOW);
        assert!(wait_for(&marker, POSITIVE_WAIT), "the control probe ran");
    }
}
