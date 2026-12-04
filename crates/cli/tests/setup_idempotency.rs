// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook setup` is idempotent over the whole home folder: a second run
//! changes no byte, prints every step it changed the first time as `already
//! done`, and a run after an interrupted run restores what the interruption
//! left out.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const ZSH_SHELL: &str = "/bin/zsh";
const OFFLINE_PROXY: &str = "127.0.0.1:9";
/// The PATH the child sees. It has no `pb` of its own.
const TEST_PATH: &str = "/usr/bin:/bin";
const PROMPT_DIR: &str = ".config/ae/playbook/prompts";
const PROMPT_NAME: &str = "SYSTEM_PROMPT.md";
/// The temp name an interrupted atomic write leaves in the prompt folder.
const LEFTOVER_NAME: &str = ".SYSTEM_PROMPT.md.4242.0.tmp";
const CHANGED: &str = "changed";
const ALREADY_DONE: &str = "already done";
const STEP_SEPARATOR: &str = " - ";

struct Sandbox {
    home: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "playbook-setup-idem-{tag}-{}-{n}",
            playbook::testing::run_id()
        ));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude")).expect("scratch home");
        Self { home }
    }

    /// Runs `playbook setup --yes` in the sandbox home, with a cleared
    /// environment so no developer setting reaches the run.
    fn setup(&self) -> Output {
        let out = Command::new(env!("CARGO_BIN_EXE_playbook"))
            .args(["setup", "--yes", "--no-telemetry"])
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", TEST_PATH)
            .env("SHELL", ZSH_SHELL)
            .env("CLAUDE_CONFIG_DIR", self.home.join(".claude"))
            .env("HTTPS_PROXY", OFFLINE_PROXY)
            .env("HTTP_PROXY", OFFLINE_PROXY)
            .env("CLAUDE_PLUGIN_ROOT", env!("PLAYBOOK_REPO_ROOT"))
            .env("PLAYBOOK_SKIP_PLUGIN_UPDATE", "1")
            .current_dir(&self.home)
            .stdin(Stdio::null())
            .output()
            .expect("playbook spawns");
        assert!(out.status.success(), "setup failed: {}", text(&out));
        out
    }

    fn prompt_dir(&self) -> PathBuf {
        self.home.join(PROMPT_DIR)
    }

    fn prompt(&self) -> PathBuf {
        self.prompt_dir().join(PROMPT_NAME)
    }

    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut seen = BTreeMap::new();
        walk(&self.home, &mut seen);
        seen
    }
}

/// Every file and folder under `dir`, keyed by path, with each file's bytes.
fn walk(dir: &Path, seen: &mut BTreeMap<PathBuf, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).expect("stat");
        if meta.is_dir() {
            seen.insert(path.clone(), Vec::new());
            walk(&path, seen);
        } else if meta.file_type().is_symlink() {
            let target = fs::read_link(&path).expect("read link");
            seen.insert(path, target.display().to_string().into_bytes());
        } else {
            seen.insert(path.clone(), fs::read(&path).unwrap_or_default());
        }
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The `(name, word)` of each step line of a run. A step line is
/// `<mark> <name>: <word> - <detail>`, where the mark is the status tag.
fn steps_of(out: &Output) -> Vec<(String, String)> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once(' ')?;
            let (head, _) = rest.split_once(STEP_SEPARATOR)?;
            let (name, word) = head.split_once(": ")?;
            Some((name.to_string(), word.to_string()))
        })
        .collect()
}

#[test]
fn a_second_run_leaves_the_whole_home_tree_identical() {
    let sb = Sandbox::new("rerun");
    sb.setup();
    let first = sb.snapshot();

    let second = sb.setup();

    assert_eq!(sb.snapshot(), first, "the home folder changed");
    assert!(
        !text(&second).contains(&format!(": {CHANGED}{STEP_SEPARATOR}")),
        "a second run reported a change: {}",
        text(&second)
    );
}

#[test]
fn a_second_run_says_already_done_for_each_step_the_first_run_changed() {
    let sb = Sandbox::new("words");
    let first = sb.setup();
    let second = sb.setup();

    let first_steps = steps_of(&first);
    let second_steps = steps_of(&second);
    let changed: Vec<&str> = first_steps
        .iter()
        .filter(|(_, word)| word == CHANGED)
        .map(|(name, _)| name.as_str())
        .collect();
    assert!(
        !changed.is_empty(),
        "the first run changed nothing: {first_steps:?}"
    );
    for name in changed {
        let word = second_steps
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, w)| w.as_str());
        assert_eq!(word, Some(ALREADY_DONE), "step {name}: {second_steps:?}");
    }
}

#[test]
fn a_run_after_an_interrupted_run_restores_the_prompt_and_then_changes_nothing() {
    let sb = Sandbox::new("interrupted");
    sb.setup();
    let prompt = fs::read(sb.prompt()).expect("the first run placed the prompt");

    // An interrupted run got as far as its temp file: the prompt itself was
    // never renamed into place, and the half-written temp file is left behind.
    fs::remove_file(sb.prompt()).unwrap();
    fs::write(sb.prompt_dir().join(LEFTOVER_NAME), b"# half writ").unwrap();

    let recovered = sb.setup();

    assert_eq!(
        fs::read(sb.prompt()).unwrap(),
        prompt,
        "{}",
        text(&recovered)
    );
    let after = sb.snapshot();
    let again = sb.setup();
    assert_eq!(sb.snapshot(), after, "the next run changed a byte");
    assert!(
        !text(&again).contains(&format!(": {CHANGED}{STEP_SEPARATOR}")),
        "{}",
        text(&again)
    );
}
