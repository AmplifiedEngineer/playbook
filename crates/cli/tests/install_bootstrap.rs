// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `install.sh` end to end against a stub release that serves the real built
//! `playbook` binary as its asset. The bootstrap downloads, checks SHA256SUMS,
//! checks the version, then runs `playbook install`. Stubbed `curl`, `uname`
//! and `gh` stand in for GitHub.

#[path = "support/install_stubs.rs"]
mod install_stubs;
#[path = "support/shell_exec.rs"]
mod shell_exec;
#[path = "support/shell_fixture.rs"]
mod shell_fixture;
#[path = "support/shell_run.rs"]
mod shell_run;

use install_stubs::{install_stubs, sha256_hex};
use shell_fixture::Work;
use shell_run::{both, repo_root};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The release tag: the crate version, because the bootstrap insists that the
/// binary reports the version of its tag.
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The asset of this stub platform (Linux x86_64).
const ASSET: &str = concat!(
    "playbook-",
    env!("CARGO_PKG_VERSION"),
    "-x86_64-unknown-linux-musl"
);

struct Run {
    rc: i32,
    out: String,
    home: PathBuf,
    bindir: PathBuf,
}

/// Runs `install.sh --no-setup --no-migrate` against a stub release whose asset
/// is `asset` and whose SHA256SUMS is `sums`.
fn run(work: &Work, name: &str, asset: &Path, sums: &str, uname: (&str, &str)) -> Run {
    let stubs = work.dir(&format!("stubs-{name}"));
    install_stubs(&stubs);
    let home = work.dir(&format!("home-{name}"));
    let bindir = home.join(".local/bin");
    let out = Command::new("bash")
        .arg(repo_root().join("install.sh"))
        .args(["--no-setup", "--no-migrate"])
        .env(
            "PATH",
            format!(
                "{}:{}",
                stubs.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("HOME", &home)
        .env("CLAUDE_HOME", home.join(".claude"))
        .env("PLAYBOOK_BIN_DIR", &bindir)
        .env("SHELL", "/bin/bash")
        .env_remove("PLAYBOOK_REQUIRE_ATTESTATION")
        .env_remove("PLAYBOOK_REF")
        .env("STUB_CODE", "200")
        .env("STUB_BODY", format!(r#"{{"tag_name": "v{VERSION}"}}"#))
        .env("STUB_ASSET_FILE", asset)
        .env("STUB_SUMS_BODY", sums)
        .env("STUB_UNAME_S", uname.0)
        .env("STUB_UNAME_M", uname.1)
        .output()
        .expect("bash spawns");
    Run {
        rc: out.status.code().unwrap_or(-1),
        out: both(&out),
        home,
        bindir,
    }
}

/// The real binary and its SHA256SUMS line, for the stub release.
fn release(work: &Work) -> (PathBuf, String) {
    let dir = work.dir("release");
    let asset = dir.join(ASSET);
    fs::copy(env!("CARGO_BIN_EXE_playbook"), &asset).expect("copy playbook");
    let sums = format!(
        "{}  {ASSET}\n",
        sha256_hex(&fs::read(&asset).expect("asset"))
    );
    (asset, sums)
}

fn good_run(work: &Work, name: &str) -> Run {
    let (asset, sums) = release(work);
    run(work, name, &asset, &sums, ("Linux", "x86_64"))
}

/// Names of the backup files in `dir`.
fn backups(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".bak"))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_fresh_install_from_a_stub_release_places_the_binary() {
    let work = Work::new("boot-fresh");
    let (asset, _) = release(&work);
    let r = good_run(&work, "a");
    assert_eq!(r.rc, 0, "{}", r.out);
    let placed = r.bindir.join("playbook");
    assert_eq!(
        fs::read(&placed).expect("placed binary"),
        fs::read(&asset).expect("asset"),
        "the placed binary is the release's bytes"
    );
    assert!(
        r.out.contains("Verified") || r.out.contains("checksum only"),
        "{}",
        r.out
    );
    assert!(
        !r.home.join(".bashrc").exists() && !r.home.join(".zshenv").exists(),
        "no shell file is written"
    );
}

#[test]
fn a_second_run_is_byte_identical_and_makes_no_backup() {
    let work = Work::new("boot-twice");
    let first = good_run(&work, "a");
    assert_eq!(first.rc, 0, "{}", first.out);
    let before = fs::read(first.bindir.join("playbook")).expect("first binary");

    let (asset, sums) = release(&work);
    let second = run(&work, "a", &asset, &sums, ("Linux", "x86_64"));
    assert_eq!(second.rc, 0, "{}", second.out);
    let after = fs::read(second.bindir.join("playbook")).expect("second binary");
    assert_eq!(before, after, "a second run changes no bytes");
    assert!(
        backups(&second.bindir).is_empty(),
        "no backup on a second run"
    );
}

#[test]
fn a_bad_checksum_stops_before_the_binary_is_placed() {
    let work = Work::new("boot-sum");
    let (asset, _) = release(&work);
    let wrong = format!("{}  {ASSET}\n", "0".repeat(64));
    let r = run(&work, "a", &asset, &wrong, ("Linux", "x86_64"));
    assert_ne!(r.rc, 0, "{}", r.out);
    assert!(r.out.contains("checksum mismatch"), "{}", r.out);
    assert!(!r.bindir.join("playbook").exists(), "nothing was placed");
}

#[test]
fn an_unsupported_platform_stops_with_a_clear_message() {
    let work = Work::new("boot-platform");
    let (asset, sums) = release(&work);
    let r = run(&work, "a", &asset, &sums, ("SunOS", "sparc64"));
    assert_ne!(r.rc, 0, "{}", r.out);
    assert!(
        r.out.contains("unsupported platform: SunOS sparc64"),
        "{}",
        r.out
    );
    assert!(!r.bindir.join("playbook").exists(), "nothing was placed");
}
