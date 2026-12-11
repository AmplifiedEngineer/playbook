// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The built binary moves the root to `~/.ae/playbook` on its first run and
//! says so on stderr when the move fails.

#![cfg(unix)]

#[path = "support/isolated.rs"]
mod isolated;

use std::fs;
use std::os::unix::fs::symlink;

#[test]
fn the_first_run_moves_the_root_and_the_second_run_leaves_it() {
    // Arrange
    let home = isolated::fresh_home();
    let ae_config = playbook::common::paths::ae_config_root_from(&home);
    let legacy = home.join(".config/playbook");
    fs::create_dir_all(&ae_config).unwrap();
    fs::write(ae_config.join("keep"), b"data").unwrap();
    symlink(&ae_config, &legacy).unwrap();
    let new = home.join(".ae/playbook");

    // Act
    let first = isolated::playbook_in(&home)
        .arg("--version")
        .output()
        .expect("spawn playbook");
    let second = isolated::playbook_in(&home)
        .arg("--version")
        .output()
        .expect("spawn playbook");

    // Assert
    assert!(first.status.success(), "exit: {:?}", first.status);
    assert!(second.status.success(), "exit: {:?}", second.status);
    assert_eq!(fs::read_link(&ae_config).unwrap(), new);
    assert_eq!(fs::read_link(&legacy).unwrap(), new);
    assert_eq!(fs::read(new.join("keep")).unwrap(), b"data");
}

#[test]
fn a_failed_move_is_reported_with_the_path_and_the_command_still_runs() {
    // Arrange
    let home = isolated::fresh_home();
    let legacy = home.join(".config/playbook");
    fs::create_dir_all(&legacy).unwrap();
    let blocker = home.join(".ae");
    fs::write(&blocker, b"not a folder").unwrap();

    // Act
    let out = isolated::playbook_in(&home)
        .arg("--version")
        .output()
        .expect("spawn playbook");

    // Assert
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "exit: {:?}", out.status);
    assert!(
        stderr.contains(&blocker.display().to_string()),
        "stderr: {stderr}"
    );
    assert!(fs::symlink_metadata(&legacy).unwrap().file_type().is_dir());
}
