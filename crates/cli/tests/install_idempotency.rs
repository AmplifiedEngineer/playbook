// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook install` is idempotent: a fresh run places the binary, a second
//! run changes no byte in the home or the bin folder and prints every step as
//! `already done`, and a run after an interrupted run finishes the install.

#![cfg(unix)]

#[path = "support/isolated.rs"]
mod isolated;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = "playbook";
const SHORT_NAME: &str = "pb";
const LOCK_NAME: &str = "update.lock";
/// The stage file an install writes beside the binary: `.playbook.update.<pid>.<nanos>`.
const HALF_WRITTEN_STAGE: &str = ".playbook.update.4242.1";
/// The lock's age that the install treats as left by a dead process.
const STALE_LOCK_DATE: &str = "202601010000";
const FAILED_STATUS: i32 = 1;
/// The separator of a step line: `name: word - detail`.
const STEP_SEPARATOR: &str = " - ";
const CHANGED: &str = "changed";
const ALREADY_DONE: &str = "already done";
const BINARY_STEP: &str = "binary";
const PB_LINK_STEP: &str = "pb link";
/// The PATH the child sees. It has no `pb` of its own.
const TEST_PATH: &str = "/usr/bin:/bin";

/// A fresh folder under the system temp dir, named for this test.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pb-install-idem-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// The payload: this playbook binary, so the migrate step after the copy is the real one.
fn payload() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_playbook"))
}

/// Runs `playbook install` with setup off, so only the bin folder and
/// playbook's own files under the home can change.
fn install(home: &Path, from: &Path, bin: &Path) -> Output {
    isolated::playbook_in(home)
        .env("PATH", TEST_PATH)
        .args([
            "install",
            "--from",
            from.to_str().unwrap(),
            "--bin-dir",
            bin.to_str().unwrap(),
            "--no-setup",
        ])
        .output()
        .unwrap()
}

/// The playbook root of `home`, where the update lock lives.
fn root_of(home: &Path) -> PathBuf {
    playbook::common::paths::playbook_root_from(home)
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The step lines of a run, `name: word - detail`, in print order.
fn step_lines(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(STEP_SEPARATOR))
        .map(str::to_string)
        .collect()
}

/// The `(name, word)` of each step line of a run, in print order.
fn steps_of(out: &Output) -> Vec<(String, String)> {
    step_lines(out)
        .iter()
        .map(|line| {
            let (name, word) = name_and_word(line);
            (name.to_string(), word.to_string())
        })
        .collect()
}

/// The step name and word of a step line, as `(name, word)`.
fn name_and_word(line: &str) -> (&str, &str) {
    let (head, _) = line.split_once(STEP_SEPARATOR).expect("a step line");
    head.split_once(": ").expect("name: word")
}

/// Every regular file and symlink under `root`, keyed by its path below it.
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let key = path.strip_prefix(root).unwrap().display().to_string();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                pending.push(path);
            } else if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).unwrap();
                files.insert(key, target.display().to_string().into_bytes());
            } else {
                files.insert(key, fs::read(&path).unwrap());
            }
        }
    }
    files
}

/// Names ending in `.bak` in the bin folder, sorted.
fn backups(bin: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(bin)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".bak"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_fresh_run_places_the_binary_and_says_changed() {
    let base = scratch("fresh");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = payload();

    let out = install(&home, &from, &bin);

    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), fs::read(&from).unwrap());
    let steps = step_lines(&out);
    assert!(
        steps
            .iter()
            .any(|l| name_and_word(l) == (BINARY_STEP, CHANGED)),
        "{steps:?}"
    );
    assert!(
        steps
            .iter()
            .any(|l| name_and_word(l) == (PB_LINK_STEP, CHANGED)),
        "{steps:?}"
    );
}

#[test]
fn a_second_run_changes_no_byte_in_home_or_bin_and_makes_no_backup() {
    let base = scratch("second");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = payload();
    assert!(install(&home, &from, &bin).status.success());
    let home_before = snapshot(&home);
    let bin_before = snapshot(&bin);

    let out = install(&home, &from, &bin);

    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(snapshot(&home), home_before, "the home folder changed");
    assert_eq!(snapshot(&bin), bin_before, "the bin folder changed");
    assert!(backups(&bin).is_empty(), "{:?}", backups(&bin));
}

#[test]
fn a_second_run_prints_the_same_steps_with_already_done() {
    let base = scratch("words");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = payload();
    let first = install(&home, &from, &bin);

    let second = install(&home, &from, &bin);

    assert!(second.status.success(), "{}", text(&second));
    let first_steps = steps_of(&first);
    let second_steps = steps_of(&second);
    // The same steps in the same order, where a first run's `changed` is
    // `already done` on the second run. A step that was skipped stays skipped.
    let expected: Vec<(String, String)> = first_steps
        .iter()
        .map(|(name, word)| {
            let again = if word == CHANGED { ALREADY_DONE } else { word };
            (name.clone(), again.to_string())
        })
        .collect();
    assert_eq!(second_steps, expected, "{second_steps:?}");
}

#[test]
fn a_run_after_an_interrupted_run_finishes_the_install() {
    let base = scratch("interrupted");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = payload();
    // The interrupted run died after it took the lock and while it wrote the
    // stage file, so the lock is old and the stage file is cut short.
    let lock = root_of(&home).join(LOCK_NAME);
    fs::create_dir_all(&lock).unwrap();
    let touched = Command::new("touch")
        .args(["-t", STALE_LOCK_DATE])
        .arg(&lock)
        .status()
        .unwrap();
    assert!(touched.success());
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join(HALF_WRITTEN_STAGE), b"#!/bin/sh\necho 'pla").unwrap();

    let out = install(&home, &from, &bin);

    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), fs::read(&from).unwrap());
    assert!(fs::symlink_metadata(bin.join(SHORT_NAME)).is_ok());
    assert!(!lock.exists(), "the lock was left behind");

    let home_before = snapshot(&home);
    let again = install(&home, &from, &bin);
    assert!(again.status.success(), "{}", text(&again));
    assert_eq!(snapshot(&home), home_before, "the home folder changed");
    let again_steps = steps_of(&again);
    assert!(
        again_steps
            .iter()
            .filter(|(name, _)| name == BINARY_STEP || name == PB_LINK_STEP)
            .all(|(_, word)| word == ALREADY_DONE),
        "{again_steps:?}"
    );
}

#[test]
fn a_live_lock_stops_the_run_and_changes_nothing() {
    let base = scratch("live-lock");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = payload();
    // Another install holds the lock now, so this run must not place anything.
    let lock = root_of(&home).join(LOCK_NAME);
    fs::create_dir_all(&lock).unwrap();

    let out = install(&home, &from, &bin);

    assert_eq!(out.status.code(), Some(FAILED_STATUS), "{}", text(&out));
    assert!(
        text(&out).contains("another playbook process"),
        "{}",
        text(&out)
    );
    assert!(
        !bin.join(BIN).exists(),
        "the binary was placed under a lock"
    );
    assert!(lock.is_dir(), "the other holder's lock was removed");

    fs::remove_dir(&lock).unwrap();
    let retry = install(&home, &from, &bin);
    assert!(retry.status.success(), "{}", text(&retry));
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), fs::read(&from).unwrap());
}
