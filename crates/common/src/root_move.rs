// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Moves playbook's root to `~/.ae/playbook` from either legacy
//! root: `~/.config/ae/playbook` or `~/.config/playbook`.
//!
//! The move is one rename of the whole folder, so the data stays where it is
//! and nothing is copied or deleted. A symlink at the moved path points to the
//! new root, and any other legacy symlink that led to the old folder is
//! repointed, so older launchers, shell rc lines and Claude Code settings that
//! still name an old path keep working. The move runs first in every
//! invocation. It does nothing once the legacy paths are symlinks or absent.
//! Two real folders are a conflict: nothing moves and the caller reports it. A
//! legacy symlink to some other folder (a `ForeignLink`) with no real folder
//! to move leaves the new root empty and is reported. When a step fails after
//! the rename, the symlinks are undone and the folder is renamed back.

use crate::atomic::{acquire_dir_lock, ensure_private_dir, remove_stale_lock_dir};
use crate::paths::{legacy_roots_from, target_root_from};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Lock folder that keeps two processes from moving the root at once. It sits
/// next to the new root, in `~/.ae`.
const LOCK_NAME: &str = "root-move.lock";
/// How often a process retries the lock, and how long it waits between tries.
const LOCK_RETRIES: u32 = 50;
const LOCK_DELAY: Duration = Duration::from_millis(100);
/// A lock older than this belongs to a process that died mid-move.
const LOCK_STALE_AGE: Duration = Duration::from_secs(60);

/// What [`move_root`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootMove {
    /// The old folder was renamed to the new root and a symlink was left.
    Moved,
    /// No real legacy folder exists to move, or another process holds the lock.
    NothingToDo,
    /// Two real folders exist. Nothing was moved. `existing` is the first real
    /// legacy folder, `other` the second one or the new root.
    Conflict { existing: PathBuf, other: PathBuf },
    /// No real folder exists and `link` leads to some other folder, so the new
    /// root starts empty.
    ForeignLink { link: PathBuf },
}

/// Moves the first real legacy root to `home/.ae/playbook`, leaves a symlink
/// at the moved path and repoints other legacy symlinks that led to it. Safe
/// to call on every run.
pub fn move_root(home: &Path) -> io::Result<RootMove> {
    move_root_waiting(&RealFs, home, LOCK_RETRIES, LOCK_DELAY)
}

/// The stderr line for a move outcome the user must know about, or `None`
/// when the move went fine or had nothing to do.
pub fn notice(home: &Path, result: &io::Result<RootMove>) -> Option<String> {
    let root = target_root_from(home);
    match result {
        Ok(RootMove::Conflict { existing, other }) => Some(format!(
            "playbook: {} and {} both exist; move one of them by hand",
            existing.display(),
            other.display()
        )),
        Ok(RootMove::ForeignLink { link }) => Some(format!(
            "playbook: {} leads to another folder, so {} starts empty",
            link.display(),
            root.display()
        )),
        Err(err) => Some(format!(
            "playbook: cannot move the root to {}: {err}. Your data stays in the old folder.",
            root.display()
        )),
        Ok(RootMove::Moved | RootMove::NothingToDo) => None,
    }
}

/// [`move_root`] with the lock wait spelled out, so a test need not wait it out.
fn move_root_waiting(
    fs_ops: &dyn FsOps,
    home: &Path,
    retries: u32,
    delay: Duration,
) -> io::Result<RootMove> {
    let legacy = legacy_roots_from(home);
    let new = target_root_from(home);
    if first_real_folder(&legacy).is_none() {
        return Ok(foreign_link(&legacy, &new)
            .map_or(RootMove::NothingToDo, |link| RootMove::ForeignLink { link }));
    }
    if let Some(conflict) = conflict(&legacy, &new) {
        return Ok(conflict);
    }
    let parent = new.parent().unwrap_or(home);
    ensure_private_dir(parent).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!("cannot create {}: {err}", parent.display()),
        )
    })?;
    let lock = parent.join(LOCK_NAME);
    remove_stale_lock_dir(&lock, LOCK_STALE_AGE);
    if !acquire_dir_lock(&lock, retries, delay) {
        return Ok(RootMove::NothingToDo);
    }
    let result = move_locked(fs_ops, &legacy, &new);
    let _ = fs::remove_dir(&lock);
    result
}

/// The move itself, under the lock. Another process may have finished the
/// move while this one waited, so the checks run again here.
fn move_locked(fs_ops: &dyn FsOps, legacy: &[PathBuf], new: &Path) -> io::Result<RootMove> {
    let Some(source) = first_real_folder(legacy) else {
        return Ok(RootMove::NothingToDo);
    };
    if let Some(conflict) = conflict(legacy, new) {
        return Ok(conflict);
    }
    fs_ops.rename(source, new)?;
    let mut undo = Undo::default();
    if let Err(err) = relink(fs_ops, legacy, source, new, &mut undo) {
        return Err(undo.roll_back(fs_ops, source, new, err));
    }
    Ok(RootMove::Moved)
}

/// What a half-done move changed, so a failure can put it back.
#[derive(Default)]
struct Undo {
    /// The symlink this run left at the moved folder's old path.
    created: Option<PathBuf>,
    /// Legacy symlinks this run is repointing, with their original targets.
    repointed: Vec<(PathBuf, PathBuf)>,
}

impl Undo {
    /// Removes the created symlinks, restores the repointed ones, then renames
    /// the folder back. Returns `cause`, or an error naming both when the
    /// rollback fails too.
    fn roll_back(
        self,
        fs_ops: &dyn FsOps,
        source: &Path,
        new: &Path,
        cause: io::Error,
    ) -> io::Error {
        let mut failures = Vec::new();
        if let Some(path) = &self.created {
            if let Err(err) = fs_ops.remove_file(path) {
                failures.push(err.to_string());
            }
        }
        for (path, target) in &self.repointed {
            if fs::symlink_metadata(path).is_ok() {
                if let Err(err) = fs_ops.remove_file(path) {
                    failures.push(err.to_string());
                    continue;
                }
            }
            if let Err(err) = fs_ops.symlink(target, path) {
                failures.push(err.to_string());
            }
        }
        if let Err(err) = fs_ops.rename(new, source) {
            failures.push(err.to_string());
        }
        if failures.is_empty() {
            return cause;
        }
        io::Error::new(
            cause.kind(),
            format!(
                "moving the root failed ({cause}) and the rollback failed too ({})",
                failures.join("; ")
            ),
        )
    }
}

/// Leaves a symlink at `source` and repoints the other legacy symlinks that
/// led to it, recording each change in `undo`.
fn relink(
    fs_ops: &dyn FsOps,
    legacy: &[PathBuf],
    source: &Path,
    new: &Path,
    undo: &mut Undo,
) -> io::Result<()> {
    fs_ops.symlink(new, source)?;
    undo.created = Some(source.to_path_buf());
    for other in legacy.iter().filter(|path| *path != source) {
        // Without symlink support the repoint would delete the link and create nothing.
        if cfg!(unix) && points_at(other, source) {
            undo.repointed.push((other.clone(), fs::read_link(other)?));
            fs_ops.remove_file(other)?;
            fs_ops.symlink(new, other)?;
        }
    }
    Ok(())
}

/// A conflict when a second real folder exists next to the first one: another
/// legacy root, or the new root.
fn conflict(legacy: &[PathBuf], new: &Path) -> Option<RootMove> {
    let existing = first_real_folder(legacy)?;
    let other = legacy
        .iter()
        .filter(|path| *path != existing)
        .find(|path| is_real_folder(path))
        .map(PathBuf::as_path)
        .or_else(|| new.exists().then_some(new))?;
    Some(RootMove::Conflict {
        existing: existing.clone(),
        other: other.to_path_buf(),
    })
}

/// The first legacy symlink that leads to a folder other than the new root,
/// when the new root does not exist yet.
fn foreign_link(legacy: &[PathBuf], new: &Path) -> Option<PathBuf> {
    if new.exists() {
        return None;
    }
    legacy
        .iter()
        .find(|path| {
            fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
                && path.is_dir()
                && !points_at(path, new)
        })
        .cloned()
}

fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

/// The first path that is a real folder, not a symlink or a file.
fn first_real_folder(paths: &[PathBuf]) -> Option<&PathBuf> {
    paths.iter().find(|path| is_real_folder(path))
}

/// Whether `link` is a symlink whose target, resolved against the symlink's
/// own folder when relative, is `folder`.
pub(crate) fn points_at(link: &Path, folder: &Path) -> bool {
    if !fs::symlink_metadata(link).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return false;
    }
    let Ok(target) = fs::read_link(link) else {
        return false;
    };
    link.parent().unwrap_or(link).join(target) == folder
}

/// The filesystem calls of the move that can fail, so a test can make one fail.
trait FsOps {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn symlink(&self, target: &Path, at: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
}

struct RealFs;

impl FsOps for RealFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    /// Windows needs elevated rights to create a symlink, so the path is left
    /// empty there.
    fn symlink(&self, target: &Path, at: &Path) -> io::Result<()> {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, at);
        #[cfg(not(unix))]
        {
            let _ = (target, at);
            Ok(())
        }
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::{ae_config_root_from, legacy_root_from};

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
        let new = target_root_from(&home);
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
        assert!(!target_root_from(&home).exists());
        let _ = fs::remove_dir_all(&home);
    }

    fn write_db(root: &Path) {
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data").join("memory.db"), b"graph").unwrap();
    }

    /// Runs `move_root` twice on a layout built by `setup` and checks the
    /// outcomes, the data, the symlinks in `links` and the paths in `absent`.
    #[cfg(unix)]
    fn assert_moves_then_rests(
        tag: &str,
        setup: impl FnOnce(&Path),
        links: &[fn(&Path) -> std::path::PathBuf],
        absent: &[fn(&Path) -> std::path::PathBuf],
    ) {
        // Arrange
        let home = scratch(tag);
        setup(&home);
        let new = target_root_from(&home);

        // Act
        let first = move_root(&home).unwrap();

        // Assert
        assert_eq!(first, RootMove::Moved);
        assert_eq!(
            fs::read(new.join("data").join("memory.db")).unwrap(),
            b"graph"
        );
        for link in links.iter().map(|f| f(&home)) {
            assert!(
                fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "{} is not a symlink",
                link.display()
            );
            assert_eq!(fs::read_link(&link).unwrap(), new);
        }
        for path in absent.iter().map(|f| f(&home)) {
            assert!(
                fs::symlink_metadata(&path).is_err(),
                "{} exists",
                path.display()
            );
        }

        // Act
        let second = move_root(&home).unwrap();

        // Assert
        assert_eq!(second, RootMove::NothingToDo);
        for link in links.iter().map(|f| f(&home)) {
            assert_eq!(fs::read_link(&link).unwrap(), new);
        }
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn moves_a_real_folder_at_the_v0_45_path() {
        assert_moves_then_rests(
            "outline-v045",
            |h| write_db(&legacy_root_from(h)),
            &[legacy_root_from],
            &[|h| ae_config_root_from(h).parent().unwrap().to_path_buf()],
        );
    }

    #[cfg(unix)]
    #[test]
    fn moves_a_real_folder_at_the_ae_config_path_with_a_symlink_at_the_legacy_path() {
        assert_moves_then_rests(
            "outline-main",
            |h| {
                write_db(&ae_config_root_from(h));
                std::os::unix::fs::symlink(ae_config_root_from(h), legacy_root_from(h)).unwrap();
            },
            &[ae_config_root_from, legacy_root_from],
            &[],
        );
    }

    #[cfg(unix)]
    #[test]
    fn moves_a_real_folder_at_the_ae_config_path_with_a_relative_symlink() {
        assert_moves_then_rests(
            "outline-rel",
            |h| {
                write_db(&ae_config_root_from(h));
                std::os::unix::fs::symlink("ae/playbook", legacy_root_from(h)).unwrap();
            },
            &[ae_config_root_from, legacy_root_from],
            &[],
        );
    }

    #[cfg(unix)]
    #[test]
    fn moves_a_real_folder_at_the_ae_config_path_alone() {
        assert_moves_then_rests(
            "outline-only",
            |h| write_db(&ae_config_root_from(h)),
            &[ae_config_root_from],
            &[legacy_root_from],
        );
    }

    #[test]
    fn a_fresh_install_leaves_no_ae_folder() {
        // Arrange
        let home = scratch("fresh");

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::NothingToDo);
        assert!(!home.join(".ae").exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_legacy_root_that_is_a_file_is_left_alone() {
        // Arrange
        let home = scratch("file");
        let old = legacy_root_from(&home);
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, b"not a folder").unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::NothingToDo);
        assert_eq!(fs::read(&old).unwrap(), b"not a folder");
        assert!(!target_root_from(&home).exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn the_new_parent_folder_is_private_after_a_move() {
        use std::os::unix::fs::PermissionsExt;

        // Arrange
        let home = scratch("private");
        fs::create_dir_all(legacy_root_from(&home)).unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::Moved);
        let mode = fs::metadata(home.join(".ae")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let _ = fs::remove_dir_all(&home);
    }

    fn conflict(existing: &Path, other: &Path) -> RootMove {
        RootMove::Conflict {
            existing: existing.to_path_buf(),
            other: other.to_path_buf(),
        }
    }

    #[test]
    fn two_real_legacy_folders_conflict_and_nothing_moves() {
        // Arrange
        let home = scratch("two-real");
        let first = ae_config_root_from(&home);
        let second = legacy_root_from(&home);
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, conflict(&first, &second));
        assert!(is_real_folder(&first));
        assert!(is_real_folder(&second));
        assert!(!target_root_from(&home).exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_legacy_folder_and_the_new_root_conflict_and_keep_their_files() {
        // Arrange
        let home = scratch("legacy-and-new");
        let old = legacy_root_from(&home);
        let new = target_root_from(&home);
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("keep"), b"old").unwrap();
        fs::write(new.join("keep"), b"new").unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, conflict(&old, &new));
        assert_eq!(fs::read(old.join("keep")).unwrap(), b"old");
        assert_eq!(fs::read(new.join("keep")).unwrap(), b"new");
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_foreign_symlink_stays_when_a_real_folder_moves() {
        // Arrange
        let home = scratch("foreign-stays");
        write_db(&ae_config_root_from(&home));
        let target = home.join("dotfiles").join("playbook");
        fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, legacy_root_from(&home)).unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::Moved);
        assert_eq!(fs::read_link(legacy_root_from(&home)).unwrap(), target);
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_foreign_symlink_with_no_real_folder_is_reported() {
        // Arrange
        let home = scratch("foreign-only");
        let target = home.join("dotfiles").join("playbook");
        fs::create_dir_all(&target).unwrap();
        let link = legacy_root_from(&home);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        // Act
        let outcome = move_root(&home).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::ForeignLink { link });
        assert!(!target_root_from(&home).exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_foreign_symlink_draws_no_warning_after_a_move() {
        // Arrange
        let home = scratch("foreign-quiet");
        write_db(&ae_config_root_from(&home));
        let target = home.join("dotfiles").join("playbook");
        fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, legacy_root_from(&home)).unwrap();

        // Act
        let first = move_root(&home).unwrap();
        let second = move_root(&home).unwrap();

        // Assert
        assert_eq!(first, RootMove::Moved);
        assert_eq!(second, RootMove::NothingToDo);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_held_lock_leaves_the_legacy_folder_in_place() {
        // Arrange
        let home = scratch("lock-held");
        let old = legacy_root_from(&home);
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(home.join(".ae").join(LOCK_NAME)).unwrap();

        // Act
        let outcome = move_root_waiting(&RealFs, &home, 2, Duration::from_millis(1)).unwrap();

        // Assert
        assert_eq!(outcome, RootMove::NothingToDo);
        assert!(is_real_folder(&old));
        assert!(!target_root_from(&home).exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Op {
        Rename,
        Symlink,
    }

    /// Real filesystem calls, except the listed `(op, nth)` calls (1-based) fail.
    #[cfg(unix)]
    struct FailingFs {
        failing: Vec<(Op, usize)>,
        calls: std::cell::RefCell<Vec<(Op, usize)>>,
    }

    #[cfg(unix)]
    impl FailingFs {
        fn new(op: Op, nth: usize) -> Self {
            Self {
                failing: vec![(op, nth)],
                calls: std::cell::RefCell::new(Vec::new()),
            }
        }

        fn and(mut self, op: Op, nth: usize) -> Self {
            self.failing.push((op, nth));
            self
        }

        fn check(&self, op: Op) -> io::Result<()> {
            let mut calls = self.calls.borrow_mut();
            let nth = calls.iter().filter(|(o, _)| *o == op).count() + 1;
            calls.push((op, nth));
            if self.failing.contains(&(op, nth)) {
                return Err(io::Error::other(format!("injected {op:?} failure {nth}")));
            }
            Ok(())
        }
    }

    #[cfg(unix)]
    impl FsOps for FailingFs {
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.check(Op::Rename)?;
            RealFs.rename(from, to)
        }

        fn symlink(&self, target: &Path, at: &Path) -> io::Result<()> {
            self.check(Op::Symlink)?;
            RealFs.symlink(target, at)
        }

        fn remove_file(&self, path: &Path) -> io::Result<()> {
            RealFs.remove_file(path)
        }
    }

    #[cfg(unix)]
    fn assert_lock_absent(home: &Path) {
        assert!(fs::symlink_metadata(home.join(".ae").join(LOCK_NAME)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_symlink_rolls_the_folder_back() {
        // Arrange
        let home = scratch("fail-link");
        let old = legacy_root_from(&home);
        write_db(&old);
        let failing = FailingFs::new(Op::Symlink, 1);

        // Act
        let outcome = move_root_waiting(&failing, &home, 2, Duration::from_millis(1));

        // Assert
        assert!(outcome.is_err());
        assert!(is_real_folder(&old));
        assert_eq!(
            fs::read(old.join("data").join("memory.db")).unwrap(),
            b"graph"
        );
        assert!(fs::symlink_metadata(target_root_from(&home)).is_err());
        assert_lock_absent(&home);
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_second_symlink_restores_the_legacy_symlink() {
        // Arrange
        let home = scratch("fail-second-link");
        let real = ae_config_root_from(&home);
        let legacy = legacy_root_from(&home);
        write_db(&real);
        std::os::unix::fs::symlink(&real, &legacy).unwrap();
        let failing = FailingFs::new(Op::Symlink, 2);

        // Act
        let outcome = move_root_waiting(&failing, &home, 2, Duration::from_millis(1));

        // Assert
        assert!(outcome.is_err());
        assert!(is_real_folder(&real));
        assert_eq!(
            fs::read(real.join("data").join("memory.db")).unwrap(),
            b"graph"
        );
        assert_eq!(fs::read_link(&legacy).unwrap(), real);
        assert!(fs::symlink_metadata(target_root_from(&home)).is_err());
        assert_lock_absent(&home);
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_rename_leaves_the_folder_in_place() {
        // Arrange
        let home = scratch("fail-rename");
        let old = legacy_root_from(&home);
        write_db(&old);
        let failing = FailingFs::new(Op::Rename, 1);

        // Act
        let outcome = move_root_waiting(&failing, &home, 2, Duration::from_millis(1));

        // Assert
        assert!(outcome.is_err());
        assert!(is_real_folder(&old));
        assert_eq!(
            fs::read(old.join("data").join("memory.db")).unwrap(),
            b"graph"
        );
        assert_lock_absent(&home);
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_rollback_names_both_failures() {
        // Arrange
        let home = scratch("fail-rollback");
        write_db(&legacy_root_from(&home));
        let failing = FailingFs::new(Op::Symlink, 1).and(Op::Rename, 2);

        // Act
        let outcome = move_root_waiting(&failing, &home, 2, Duration::from_millis(1));

        // Assert
        let message = outcome.unwrap_err().to_string();
        assert!(message.contains("injected Symlink failure 1"), "{message}");
        assert!(message.contains("injected Rename failure 2"), "{message}");
        assert!(message.contains("rollback failed"), "{message}");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn notice_names_the_paths_of_a_conflict() {
        // Arrange
        let home = Path::new("/h");
        let result = Ok(conflict(Path::new("/h/a"), Path::new("/h/b")));

        // Act
        let line = notice(home, &result).unwrap();

        // Assert
        assert!(line.contains("/h/a") && line.contains("/h/b"), "{line}");
    }

    #[test]
    fn notice_names_the_foreign_link_and_the_new_root() {
        // Arrange
        let home = Path::new("/h");
        let result = Ok(RootMove::ForeignLink {
            link: PathBuf::from("/h/.config/playbook"),
        });

        // Act
        let line = notice(home, &result).unwrap();

        // Assert
        assert!(line.contains("/h/.config/playbook"), "{line}");
        assert!(line.contains("/h/.ae/playbook"), "{line}");
    }

    #[test]
    fn notice_includes_the_error() {
        // Arrange
        let result = Err(io::Error::other("disk on fire"));

        // Act
        let line = notice(Path::new("/h"), &result).unwrap();

        // Assert
        assert!(line.contains("disk on fire"), "{line}");
        assert!(line.contains("/h/.ae/playbook"), "{line}");
    }

    #[test]
    fn notice_is_silent_for_moved_and_nothing_to_do() {
        // Arrange / Act / Assert
        for outcome in [RootMove::Moved, RootMove::NothingToDo] {
            assert_eq!(notice(Path::new("/h"), &Ok(outcome)), None);
        }
    }
}
