// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Helpers for the folder that holds the `playbook` binary. Setup no longer
//! writes a PATH block: hook commands name the binary by its full folder (see
//! `init::wire`), so no shell startup file needs one.
//!
//! What stays: `strip` removes the block older setups wrote, for
//! `playbook uninstall --remove-binary`. Each such block starts with the
//! `# playbook binary` marker, which `strip` keys on.

use crate::init::rcfile::{self, RcStrip};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// Comment that opens the block older setups wrote, which `strip` removes.
pub const MARKER: &str = "# playbook binary";

/// The shell family, read from `$SHELL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathShell {
    Zsh,
    Bash,
    Fish,
    /// Any other shell.
    Other,
}

impl PathShell {
    /// Detect the shell from a `$SHELL` value such as `/bin/zsh`.
    pub fn detect(shell_env: &str) -> PathShell {
        match shell_env.rsplit('/').next().unwrap_or(shell_env) {
            "zsh" => PathShell::Zsh,
            "bash" => PathShell::Bash,
            "fish" => PathShell::Fish,
            _ => PathShell::Other,
        }
    }
}

/// The directory to put on PATH: the directory of the first `playbook` on
/// `path_var` that is the running binary (so a Homebrew symlink dir wins over
/// the Cellar path), else the directory of the running binary itself.
pub fn resolve_bin_dir(path_var: &OsStr, exe: &Path) -> PathBuf {
    let real_exe = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    for dir in std::env::split_paths(path_var) {
        let candidate = dir.join("playbook");
        if dir.is_absolute() && fs::canonicalize(&candidate).is_ok_and(|c| c == real_exe) {
            return dir;
        }
    }
    exe.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// The PATH a child process should get so that `playbook` resolves to the
/// running binary: `None` when `path_var` already does, else `path_var` with
/// the binary's directory first. Hooks run in a non-interactive `bash -c`
/// that never reads a rc file and inherits the PATH of the process that
/// started Claude Code, so the launcher uses this for the sessions it starts.
pub fn path_with_self(path_var: &OsStr, exe: &Path) -> Option<std::ffi::OsString> {
    let real_exe = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let covered = std::env::split_paths(path_var).any(|dir| {
        dir.is_absolute() && fs::canonicalize(dir.join("playbook")).is_ok_and(|c| c == real_exe)
    });
    if covered {
        return None;
    }
    let dir = exe.parent()?.to_path_buf();
    let mut dirs = vec![dir];
    dirs.extend(std::env::split_paths(path_var));
    std::env::join_paths(dirs).ok()
}

fn fish_file(home: &Path) -> PathBuf {
    home.join(".config/fish/conf.d/playbook.fish")
}

/// Remove the PATH block older setups wrote to each shell startup file, for
/// `playbook uninstall --remove-binary` and the `old-path-blocks` migration.
/// The fish file is deleted when it is ours (it holds the marker). Every other
/// file keeps its remaining content.
pub fn strip(home: &Path, stamp: u64, dry_run: bool) -> Vec<RcStrip> {
    let mut changed = rcfile::strip_binary_path_files(
        &[
            home.join(".zshenv"),
            home.join(".bashrc"),
            home.join(".bash_profile"),
            home.join(".bash_login"),
            home.join(".profile"),
        ],
        stamp,
        dry_run,
    );
    let fish = fish_file(home);
    if fs::read(&fish).is_ok_and(|c| c.windows(MARKER.len()).any(|w| w == MARKER.as_bytes())) {
        let mut entry = RcStrip {
            rc_file: fish.clone(),
            backup: None,
            unwritable: false,
            error: None,
        };
        if !dry_run {
            let backup = fish.with_file_name(format!("playbook.fish.bak-{stamp}"));
            match fs::copy(&fish, &backup).and_then(|_| fs::remove_file(&fish)) {
                Ok(()) => entry.backup = Some(backup),
                Err(err) => entry.error = Some(err.to_string()),
            }
        }
        changed.push(entry);
    }
    changed
}

/// The first executable file called `name` in the directories of `path`, the
/// way a shell would find a command. Used by setup to see whether `pb` is taken.
pub fn command_on_path(name: &str, path: &std::ffi::OsStr) -> Option<std::path::PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|p| p.metadata().is_ok_and(|m| m.is_file() && is_executable(&m)))
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &std::fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::test_support::scratch_dir as raw_scratch;

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = raw_scratch(tag);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_non_executable_file_named_pb_is_not_a_command() {
        let bin = scratch_dir("path-plain-pb");
        fs::write(bin.join("pb"), "data").unwrap();
        assert!(command_on_path("pb", bin.as_os_str()).is_none());
    }

    #[test]
    fn strip_removes_only_the_block_and_the_fish_file() {
        let home = scratch_dir("path-strip");
        fs::write(
            home.join(".zshenv"),
            "export A=1\n\n# playbook binary\nexport PATH=\"/opt/pb/bin:$PATH\"\n",
        )
        .unwrap();
        fs::create_dir_all(fish_file(&home).parent().unwrap()).unwrap();
        fs::write(
            fish_file(&home),
            "# playbook binary\nfish_add_path -g \"/opt/pb/bin\"\n",
        )
        .unwrap();
        let changed = strip(&home, 7, false);
        assert_eq!(changed.len(), 2);
        assert_eq!(
            fs::read_to_string(home.join(".zshenv")).unwrap(),
            "export A=1\n"
        );
        assert!(!fish_file(&home).exists());
    }

    #[test]
    fn strip_leaves_a_user_path_edit_alone() {
        let home = scratch_dir("path-strip-user");
        let body = "export PATH=\"$HOME/x:/opt/pb/bin:$PATH\"\n";
        fs::write(home.join(".zshenv"), body).unwrap();
        assert!(strip(&home, 7, false).is_empty());
        assert_eq!(fs::read_to_string(home.join(".zshenv")).unwrap(), body);
    }

    #[test]
    fn a_child_path_gets_the_binary_dir_only_when_it_is_missing() {
        let home = scratch_dir("path-child");
        let bin = home.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("playbook"), "x").unwrap();
        let exe = bin.join("playbook");
        let other = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let got = path_with_self(&other, &exe).unwrap();
        assert_eq!(std::env::split_paths(&got).next().unwrap(), bin);
        assert_eq!(std::env::split_paths(&got).count(), 3);
        let has = std::env::join_paths([bin.as_path(), Path::new("/usr/bin")]).unwrap();
        assert_eq!(path_with_self(&has, &exe), None);
    }

    #[test]
    fn the_bin_dir_is_the_path_entry_that_resolves_to_the_binary() {
        let home = scratch_dir("path-resolve");
        let real = home.join("cellar");
        let link = home.join("bin");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&link).unwrap();
        fs::write(real.join("playbook"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(real.join("playbook"), link.join("playbook")).unwrap();
        let path = std::env::join_paths([&link]).unwrap();
        assert_eq!(resolve_bin_dir(&path, &real.join("playbook")), link);
        assert_eq!(
            resolve_bin_dir(OsStr::new(""), &real.join("playbook")),
            real
        );
    }
}
