// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook install` through the real binary. Each test has its own scratch
//! home and bin folder. The bin folder sits outside the home, so a home
//! listing shows only what the command wrote there.

#![cfg(unix)]

#[path = "support/isolated.rs"]
mod isolated;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

const OLD: &str = "0.30.0";
const NEWER: &str = "0.31.0";
const BIN: &str = "playbook";
const SHORT_NAME: &str = "pb";
const BACKUP_OF_OLD: &str = "playbook.0.30.0.bak";
const SHELL_FILES: [&str; 5] = [
    ".bashrc",
    ".zshrc",
    ".profile",
    ".zprofile",
    ".config/fish/config.fish",
];
const OWN_DIRS: [&str; 2] = [".config/", ".ae/"];
const FAILED_STATUS: i32 = 1;
const USAGE_STATUS: i32 = 2;

/// A fresh folder under the system temp dir, named for this test.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pb-install-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A binary that prints `playbook <version>` for any argument, or one that
/// fails its smoke test.
fn fake(dir: &Path, version: &str, fails: bool) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join("playbook");
    let body = if fails {
        "#!/bin/sh\nexit 3\n".to_string()
    } else {
        format!("#!/bin/sh\necho 'playbook {version}'\n")
    };
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// The PATH the child sees. It has no `pb` of its own, so the link checks
/// do not depend on what the machine running the tests has installed.
const TEST_PATH: &str = "/usr/bin:/bin";

/// Runs `playbook install` with the given arguments in `home`.
fn install(home: &Path, args: &[&str]) -> Output {
    isolated::playbook_in(home)
        .env("PATH", TEST_PATH)
        .arg("install")
        .args(args)
        .output()
        .unwrap()
}

/// `--from`, `--bin-dir` and `--no-setup` for a quick run that skips setup.
fn quick<'a>(from: &'a str, bin: &'a str) -> [&'a str; 6] {
    [
        "--from",
        from,
        "--bin-dir",
        bin,
        "--no-setup",
        "--no-migrate",
    ]
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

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

#[test]
fn a_fresh_install_places_the_binary_and_the_pb_link() {
    let base = scratch("fresh");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), OLD, false);

    let out = install(&home, &quick(from.to_str().unwrap(), bin.to_str().unwrap()));

    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), fs::read(&from).unwrap());
    assert_eq!(fs::read_link(bin.join(SHORT_NAME)).unwrap(), Path::new(BIN));
    assert!(text(&out).contains("installed at"), "{}", text(&out));
}

#[test]
fn a_second_run_changes_no_bytes_and_makes_no_backup() {
    let base = scratch("second");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), OLD, false);
    let args = quick(from.to_str().unwrap(), bin.to_str().unwrap());
    assert!(install(&home, &args).status.success());
    let before = fs::read(bin.join(BIN)).unwrap();
    let listing = snapshot(&bin);

    let out = install(&home, &args);

    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), before);
    assert_eq!(snapshot(&bin), listing, "the bin folder changed");
    assert!(backups(&bin).is_empty());
}

#[test]
fn a_replaced_binary_is_backed_up_once() {
    let base = scratch("replace");
    let home = base.join("home");
    let bin = base.join("bin");
    let old = fake(&base.join("old"), OLD, false);
    let newer = fake(&base.join("new"), NEWER, false);
    let bin_arg = bin.to_str().unwrap();
    assert!(install(&home, &quick(old.to_str().unwrap(), bin_arg))
        .status
        .success());

    let first = install(&home, &quick(newer.to_str().unwrap(), bin_arg));
    let second = install(&home, &quick(newer.to_str().unwrap(), bin_arg));

    assert!(first.status.success(), "{}", text(&first));
    assert!(second.status.success(), "{}", text(&second));
    assert_eq!(backups(&bin), vec![BACKUP_OF_OLD.to_string()]);
    assert_eq!(
        fs::read(bin.join(BACKUP_OF_OLD)).unwrap(),
        fs::read(&old).unwrap()
    );
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), fs::read(&newer).unwrap());
}

#[test]
fn a_failed_smoke_test_leaves_the_old_binary_in_place() {
    let base = scratch("smoke");
    let home = base.join("home");
    let bin = base.join("bin");
    let good = fake(&base.join("good"), OLD, false);
    let bad = fake(&base.join("bad"), NEWER, true);
    let bin_arg = bin.to_str().unwrap();
    assert!(install(&home, &quick(good.to_str().unwrap(), bin_arg))
        .status
        .success());
    let before = fs::read(bin.join(BIN)).unwrap();

    let out = install(&home, &quick(bad.to_str().unwrap(), bin_arg));

    assert_eq!(out.status.code(), Some(FAILED_STATUS), "{}", text(&out));
    assert!(text(&out).contains("smoke test"), "{}", text(&out));
    assert_eq!(fs::read(bin.join(BIN)).unwrap(), before);
    assert!(backups(&bin).is_empty());
}

#[test]
fn the_pb_link_is_created_once() {
    let base = scratch("pb-once");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), OLD, false);
    let args = quick(from.to_str().unwrap(), bin.to_str().unwrap());

    let first = install(&home, &args);
    let made = fs::symlink_metadata(bin.join(SHORT_NAME))
        .unwrap()
        .modified()
        .unwrap();
    let second = install(&home, &args);

    assert!(
        text(&first).contains("pb link: changed"),
        "{}",
        text(&first)
    );
    assert!(
        text(&second).contains("pb link: already done"),
        "{}",
        text(&second)
    );
    assert_eq!(fs::read_link(bin.join(SHORT_NAME)).unwrap(), Path::new(BIN));
    assert_eq!(
        fs::symlink_metadata(bin.join(SHORT_NAME))
            .unwrap()
            .modified()
            .unwrap(),
        made,
        "the link was created again"
    );
}

#[test]
fn a_second_run_says_already_done_and_exits_zero() {
    let base = scratch("already");
    let home = base.join("home");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), OLD, false);
    let args = quick(from.to_str().unwrap(), bin.to_str().unwrap());
    assert!(install(&home, &args).status.success());

    let out = install(&home, &args);

    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!("binary: already done - playbook {OLD} at")),
        "{said}"
    );
    assert!(said.contains("pb link: already done"), "{said}");
    assert!(
        said.lines()
            .all(|l| !l.contains(" installed at ") || l.contains("already")),
        "{said}"
    );
}

#[test]
fn no_shell_file_is_touched_and_only_playbook_config_is_added_under_home() {
    let base = scratch("shell");
    let home = base.join("home");
    let bin = base.join("bin");
    for rel in SHELL_FILES {
        let path = home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("# keep {rel}\n")).unwrap();
    }
    let from = fake(&base.join("tar"), OLD, false);
    let before = snapshot(&home);

    let out = install(
        &home,
        &[
            "--from",
            from.to_str().unwrap(),
            "--bin-dir",
            bin.to_str().unwrap(),
            "--no-setup",
        ],
    );

    assert!(out.status.success(), "{}", text(&out));
    let after = snapshot(&home);
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{path} changed or went away");
    }
    for path in after.keys().filter(|p| !before.contains_key(*p)) {
        assert!(
            OWN_DIRS.iter().any(|d| path.starts_with(d)),
            "{path} was added outside playbook's own config folder"
        );
    }
}

#[test]
fn from_is_required() {
    let base = scratch("usage");
    let out = isolated::playbook_in(&base.join("home"))
        .args(["install", "--no-setup"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(USAGE_STATUS));
}

#[test]
fn the_command_is_listed_in_the_root_help() {
    let out = isolated::playbook().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&out.stdout);

    assert!(
        help.lines().any(|l| l.trim_start().starts_with("install ")),
        "{help}"
    );
}
