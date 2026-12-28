// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The `old-path-blocks` migration: the `# playbook binary` PATH blocks older
//! setups wrote are removed once, with a backup of each changed file, and a
//! second run changes no bytes in a scratch `$HOME`.

use playbook::init::migrate::{active, Ctx, Outcome, PATH_BLOCK_MIGRATION};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The stamp every backup in these tests carries, so its name is known.
const STAMP: u64 = 1_700_000_000;

/// The block an old setup appended to a zsh start-up file.
const OLD_BLOCK: &str = "# playbook binary\nexport PATH=\"/opt/pb/bin:$PATH\"\n";

/// A fresh scratch directory tree, standing in for a user's `$HOME`.
fn temp_home(tag: &str) -> PathBuf {
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let home = std::env::temp_dir().join(format!(
        "playbook-init-path-blocks-{}-{tag}-{n}",
        playbook::testing::run_id()
    ));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).expect("temp home should be creatable");
    home
}

fn ctx(home: &Path) -> Ctx {
    Ctx {
        home: home.to_path_buf(),
        claude_home: home.join(".claude"),
        self_root: None,
        repo: None,
        epoch: STAMP,
    }
}

/// Runs the migration as this build ships it. A step whose `since` is `next`
/// is not in `active()`, so this fails until the step is released.
fn run_migration(home: &Path) -> Outcome {
    let entry = active()
        .into_iter()
        .find(|m| m.id == PATH_BLOCK_MIGRATION)
        .expect("the old-path-blocks migration should run in this build");
    (entry.run)(&ctx(home))
}

/// Every file in `home` whose name starts with `<name>.bak-`.
fn backups_of(home: &Path, name: &str) -> Vec<PathBuf> {
    fs::read_dir(home)
        .expect("home should be readable")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .expect("entry has a name")
                .to_string_lossy()
                .starts_with(&format!("{name}.bak-"))
        })
        .collect()
}

/// Every file under `home` with its bytes, sorted by path, so two snapshots
/// compare equal only when the whole tree is byte-identical.
fn snapshot(home: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut dirs = vec![home.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir)
            .expect("dir should be readable")
            .flatten()
        {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let bytes = fs::read(&path).expect("file should be readable");
                files.push((path, bytes));
            }
        }
    }
    files.sort();
    files
}

#[test]
fn the_old_block_is_removed_and_each_changed_file_is_backed_up() {
    // Arrange
    let home = temp_home("removed");
    let zshenv = home.join(".zshenv");
    let bashrc = home.join(".bashrc");
    let zshenv_before = format!("export A=1\n\n{OLD_BLOCK}");
    let bashrc_before = format!("alias ll=ls\n\n{OLD_BLOCK}");
    fs::write(&zshenv, &zshenv_before).unwrap();
    fs::write(&bashrc, &bashrc_before).unwrap();

    // Act
    let outcome = run_migration(&home);

    // Assert
    assert!(
        matches!(outcome, Outcome::Repeat(_)),
        "a change reports a step"
    );
    assert_eq!(fs::read_to_string(&zshenv).unwrap(), "export A=1\n");
    assert_eq!(fs::read_to_string(&bashrc).unwrap(), "alias ll=ls\n");
    assert_eq!(
        fs::read_to_string(home.join(format!(".zshenv.bak-{STAMP}"))).unwrap(),
        zshenv_before
    );
    assert_eq!(
        fs::read_to_string(home.join(format!(".bashrc.bak-{STAMP}"))).unwrap(),
        bashrc_before
    );
}

#[test]
fn a_second_run_changes_no_bytes_and_makes_no_backup() {
    // Arrange
    let home = temp_home("second");
    fs::write(home.join(".zshenv"), format!("export A=1\n\n{OLD_BLOCK}")).unwrap();
    let first = run_migration(&home);
    assert!(matches!(first, Outcome::Repeat(_)));
    let after_first = snapshot(&home);

    // Act
    let second = run_migration(&home);

    // Assert
    assert!(matches!(second, Outcome::Quiet), "nothing left to remove");
    assert_eq!(snapshot(&home), after_first, "the tree is byte-identical");
    assert_eq!(backups_of(&home, ".zshenv").len(), 1, "no second backup");
}

#[test]
fn the_user_lines_around_the_old_block_survive() {
    // Arrange
    let home = temp_home("around");
    let zshenv = home.join(".zshenv");
    let before = format!(
        "export EDITOR=vim\nexport PATH=\"$HOME/tools:$PATH\"\n\n{OLD_BLOCK}\nalias ll='ls -l'\n"
    );
    fs::write(&zshenv, &before).unwrap();

    // Act
    run_migration(&home);

    // Assert
    assert_eq!(
        fs::read_to_string(&zshenv).unwrap(),
        "export EDITOR=vim\nexport PATH=\"$HOME/tools:$PATH\"\n\nalias ll='ls -l'\n"
    );
}

#[test]
fn a_file_without_the_old_block_is_not_touched() {
    // Arrange
    let home = temp_home("untouched");
    let profile = home.join(".profile");
    let body = "export PATH=\"/opt/pb/bin:$PATH\"\nexport EDITOR=vim\n";
    fs::write(&profile, body).unwrap();
    let before = snapshot(&home);

    // Act
    let outcome = run_migration(&home);

    // Assert
    assert!(
        matches!(outcome, Outcome::Quiet),
        "no block, nothing to report"
    );
    assert_eq!(snapshot(&home), before, "the tree is byte-identical");
    assert!(backups_of(&home, ".profile").is_empty());
}

#[test]
fn an_export_line_the_user_added_a_folder_to_stays() {
    // Arrange
    let home = temp_home("edited");
    let body = "# playbook binary\nexport PATH=\"/opt/pb/bin:/opt/mine:$PATH\"\n";
    fs::write(home.join(".zshenv"), body).unwrap();

    // Act
    let outcome = run_migration(&home);

    // Assert
    assert!(matches!(outcome, Outcome::Quiet));
    assert_eq!(fs::read_to_string(home.join(".zshenv")).unwrap(), body);
}
