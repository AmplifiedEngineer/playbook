// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Moves playbook's root from `~/.config/playbook` to `~/.config/ae/playbook`
//! (ADR 0063).
//!
//! The move is one rename of the whole folder, so the data stays where it is
//! and nothing is copied or deleted. A symlink at the old path points to the
//! new root, so older launchers, shell rc lines and Claude Code settings that
//! still name the old path keep working. The move runs first in every
//! invocation. It does nothing once the old path is a symlink or is absent.
//! When both folders exist it moves nothing and reports the conflict.

use playbook_common::atomic::{acquire_dir_lock, ensure_private_dir, remove_stale_lock_dir};
use playbook_common::paths::{legacy_root_from, playbook_root_from};
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

/// Lock folder that keeps two processes from moving the root at once. It sits
/// next to the new root, in `~/.config/ae`.
const LOCK_NAME: &str = "root-move.lock";
/// How often a process retries the lock, and how long it waits between tries.
const LOCK_RETRIES: u32 = 50;
const LOCK_DELAY: Duration = Duration::from_millis(100);
/// A lock older than this belongs to a process that died mid-move.
const LOCK_STALE_AGE: Duration = Duration::from_secs(60);

/// What [`move_root`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootMove {
    /// The old folder was renamed to the new root and a symlink was left.
    Moved,
    /// The old path was already a symlink, or no old folder exists.
    NothingToDo,
    /// Both the old folder and the new root exist. Nothing was moved.
    Conflict,
}

/// Moves `home/.config/playbook` to `home/.config/ae/playbook` and leaves a
/// symlink at the old path. Safe to call on every run.
pub fn move_root(home: &Path) -> io::Result<RootMove> {
    let old = legacy_root_from(home);
    let new = playbook_root_from(home);
    if fs::symlink_metadata(&old).is_err() {
        return Ok(RootMove::NothingToDo);
    }
    if fs::symlink_metadata(&old)?.file_type().is_symlink() {
        return Ok(RootMove::NothingToDo);
    }
    if new.exists() {
        return Ok(RootMove::Conflict);
    }
    let parent = new.parent().unwrap_or(home);
    ensure_private_dir(parent)?;
    let lock = parent.join(LOCK_NAME);
    remove_stale_lock_dir(&lock, LOCK_STALE_AGE);
    if !acquire_dir_lock(&lock, LOCK_RETRIES, LOCK_DELAY) {
        return Ok(RootMove::NothingToDo);
    }
    let result = move_locked(&old, &new);
    let _ = fs::remove_dir(&lock);
    result
}

/// The move itself, under the lock. Another process may have finished the
/// move while this one waited, so the checks run again here.
fn move_locked(old: &Path, new: &Path) -> io::Result<RootMove> {
    if fs::symlink_metadata(old).is_err() || fs::symlink_metadata(old)?.file_type().is_symlink() {
        return Ok(RootMove::NothingToDo);
    }
    if new.exists() {
        return Ok(RootMove::Conflict);
    }
    fs::rename(old, new)?;
    link_old_to_new(old, new)?;
    Ok(RootMove::Moved)
}

/// Leaves a symlink at the old path on Unix. Windows needs elevated rights to
/// create a symlink, so the old path is left empty there.
#[cfg(unix)]
fn link_old_to_new(old: &Path, new: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(new, old)
}

#[cfg(not(unix))]
fn link_old_to_new(_old: &Path, _new: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("root-move-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn moves_the_old_folder_and_leaves_a_symlink_to_it() {
        // Arrange
        let home = scratch("moves");
        let old = legacy_root_from(&home);
        fs::create_dir_all(old.join("data")).unwrap();
        fs::write(old.join("data").join("memory.db"), b"graph").unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        let new = playbook_root_from(&home);
        assert_eq!(outcome, RootMove::Moved);
        assert_eq!(
            fs::read(new.join("data").join("memory.db")).unwrap(),
            b"graph"
        );
        assert!(fs::symlink_metadata(&old).unwrap().file_type().is_symlink());
        assert_eq!(
            fs::read(old.join("data").join("memory.db")).unwrap(),
            b"graph"
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_second_run_does_nothing() {
        // Arrange
        let home = scratch("again");
        fs::create_dir_all(legacy_root_from(&home)).unwrap();
        move_root(&home).unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::NothingToDo);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn no_old_folder_means_nothing_to_move() {
        // Arrange
        let home = scratch("none");

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::NothingToDo);
        assert!(!playbook_root_from(&home).exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn both_folders_present_is_a_conflict_and_nothing_moves() {
        // Arrange
        let home = scratch("conflict");
        let old = legacy_root_from(&home);
        let new = playbook_root_from(&home);
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("keep"), b"old").unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::Conflict);
        assert_eq!(fs::read(old.join("keep")).unwrap(), b"old");
        assert!(fs::symlink_metadata(&old).unwrap().file_type().is_dir());
        let _ = fs::remove_dir_all(&home);
    }
}
