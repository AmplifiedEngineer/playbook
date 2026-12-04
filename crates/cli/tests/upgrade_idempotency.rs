// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook upgrade` is idempotent: when the binary is already on the latest
//! release, a run changes no byte and makes no backup, and a second run right
//! after an upgrade changes nothing. The release is a fake served from memory,
//! so nothing here reaches the network.

#![cfg(unix)]

use playbook::common::hash::sha256_hex;
use playbook::update::download::Fetcher;
use playbook::update::resolve::{asset_name, RELEASES_PAGE};
use playbook::update::verify::Attest;
use playbook::update::{self, swap, Env, Options};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const API: &str = "https://api.test/repos/fake";
const DOWNLOAD: &str = "https://dl.test";
const TAG: &str = "v0.17.0";
const LATEST: &str = "0.17.0";
const OLD: &str = "0.16.0";
const OS: &str = "linux";
const ARCH: &str = "x86_64";
const BACKUP_OF_OLD: &str = "playbook.0.16.0.bak";
const CHANGED: &str = "changed";
const ALREADY_DONE: &str = "already done";
const STEP_SEPARATOR: &str = " - ";
const HELPERS: [&str; 2] = ["pbdoc", "pbsync"];

/// A release served from memory. An unknown URL is a 404.
struct FakeRelease(HashMap<String, Vec<u8>>);

impl Fetcher for FakeRelease {
    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        self.0
            .get(url)
            .cloned()
            .ok_or_else(|| format!("{url}: HTTP 404"))
    }
}

/// An attestation that always passes, so the test needs no `gh`.
struct Attested;

impl Attest for Attested {
    fn verify(&self, _: &Path, _: bool) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// A binary that prints `playbook <version>`, as a shell script.
fn script(name: &str, version: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho '{name} {version}'\n").into_bytes()
}

/// The release that serves `LATEST`: the list, the binary and its checksums.
fn release() -> FakeRelease {
    let asset = asset_name(LATEST, OS, ARCH).expect("a known platform");
    let binary = script("playbook", LATEST);
    let mut served = HashMap::new();
    served.insert(
        format!("{API}{RELEASES_PAGE}"),
        format!(r#"[{{"tag_name":"{TAG}","prerelease":false}}]"#).into_bytes(),
    );
    served.insert(format!("{DOWNLOAD}/{TAG}/{asset}"), binary.clone());
    served.insert(
        format!("{DOWNLOAD}/{TAG}/SHA256SUMS"),
        format!("{}  {asset}\n", sha256_hex(&binary)).into_bytes(),
    );
    FakeRelease(served)
}

/// A fresh folder holding `playbook` at `version` and both helpers at
/// `LATEST`, so a run has nothing to fetch for the helpers.
fn install_dir(tag: &str, version: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "playbook-upgrade-idem-{tag}-{}-{n}",
        playbook::testing::run_id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch install folder");
    write_exe(&dir.join("playbook"), &script("playbook", version));
    for name in HELPERS {
        write_exe(&dir.join(name), &script(name, LATEST));
    }
    dir
}

fn write_exe(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("write");
    swap::make_executable(path).expect("executable");
}

fn env_for(dir: &Path, current: &str) -> Env {
    Env {
        exe: dir.join("playbook"),
        path_var: dir.as_os_str().to_os_string(),
        auto_mode: false,
        strict: false,
        windows: false,
        os: OS.into(),
        arch: ARCH.into(),
        current_version: current.into(),
        api_base: API.into(),
        download_base: DOWNLOAD.into(),
        root: dir.join("root"),
        announce: |_| {},
        confirm: |_| update::Reply::Yes,
    }
}

/// Runs `playbook upgrade --yes` against the fake release.
fn upgrade(dir: &Path, current: &str) -> update::Outcome {
    let opts = Options {
        yes: true,
        ..Options::default()
    };
    update::run(
        &opts,
        &env_for(dir, current),
        &release(),
        &Attested,
        &swap::run_version,
    )
    .expect("the upgrade runs")
}

/// Every file under `dir`, keyed by its path below it, with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).expect("readable").flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let key = path.strip_prefix(dir).expect("below dir").display();
                files.insert(key.to_string(), fs::read(&path).expect("file"));
            }
        }
    }
    files
}

fn backups(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("readable")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".bak"))
        .collect();
    names.sort();
    names
}

/// The `name: word` of a step line, when the line is one.
fn word_of(line: &str) -> Option<&str> {
    let (head, _) = line.split_once(STEP_SEPARATOR)?;
    head.split_once(": ").map(|(_, word)| word)
}

#[test]
fn an_upgrade_on_the_latest_release_changes_no_byte_and_makes_no_backup() {
    let dir = install_dir("latest", LATEST);
    let before = snapshot(&dir);

    let outcome = upgrade(&dir, LATEST);

    assert_eq!(outcome.status, update::Status::Current);
    assert_eq!(snapshot(&dir), before, "a byte changed");
    assert!(backups(&dir).is_empty(), "{:?}", backups(&dir));
    assert!(
        outcome.out.iter().any(|l| word_of(l) == Some(ALREADY_DONE)),
        "{:?}",
        outcome.out
    );
    assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
}

#[test]
fn a_second_upgrade_right_after_an_upgrade_changes_nothing() {
    let dir = install_dir("twice", OLD);

    let first = upgrade(&dir, OLD);
    assert_eq!(first.status, update::Status::Upgraded, "{:?}", first.out);
    assert!(
        first.out.iter().any(|l| word_of(l) == Some(CHANGED)),
        "{:?}",
        first.out
    );
    assert_eq!(backups(&dir), vec![BACKUP_OF_OLD.to_string()]);
    let after_first = snapshot(&dir);

    let second = upgrade(&dir, LATEST);

    assert_eq!(second.status, update::Status::Current, "{:?}", second.out);
    assert_eq!(snapshot(&dir), after_first, "the second run changed a byte");
    assert_eq!(backups(&dir), vec![BACKUP_OF_OLD.to_string()]);
    assert!(
        second.out.iter().any(|l| word_of(l) == Some(ALREADY_DONE)),
        "{:?}",
        second.out
    );
    assert!(second.warnings.is_empty(), "{:?}", second.warnings);
}
