// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook install`: puts a downloaded playbook binary in its folder. The
//! bootstrap fetches one release tarball, checks it against SHA256SUMS,
//! extracts the `playbook` file and then runs:
//!
//! ```text
//! playbook install --from <path> [--bin-dir <dir>] [--yes] [--no-setup] [--no-migrate]
//! ```
//!
//! The flags, in plain words:
//!
//! - `--from <path>` is required. It is the extracted `playbook` file itself,
//!   not the tarball and not a folder. The file is copied, so the caller keeps
//!   it and may delete it afterwards. The helpers and the release notes are
//!   looked for in the same folder as this file: `pbdoc` and `pbsync` (the
//!   extracted helper binaries), `release-notes.json` and `SHA256SUMS`. The
//!   bootstrap installer puts them there after it checks them. A helper or the
//!   notes missing from that folder are skipped, not an error.
//! - `--bin-dir <dir>` is the folder that gets `playbook` and the `pb` link.
//!   It defaults to `$HOME/.local/bin`. It is created when missing.
//! - `--yes` says yes to every question. It runs `playbook setup` without
//!   asking.
//! - `--no-setup` never offers or runs `playbook setup`.
//! - `--no-migrate` does not run `playbook migrate`.
//!
//! What it does, in this order:
//!
//! 1. Runs `--from --version` as a smoke test. It must print `playbook <version>`.
//! 2. Places the binary at `<bin-dir>/playbook`. When the bytes already match,
//!    nothing is written and no backup is made. Otherwise the old file is
//!    kept as `playbook.<old version>.bak`, the new file is smoke tested
//!    and renamed into place, and the backup is restored if that test fails.
//! 3. Places `pbdoc` and `pbsync` beside it, from the same folder as `--from`,
//!    with the same rule: equal bytes change nothing, a changed one is backed
//!    up as `<name>.<old version>.bak`. A helper missing from that folder is
//!    skipped and the line says so.
//! 4. When step 2 replaced an older binary, prints `playbook updated from A to
//!    B.`, the breaking changes of the release and the link to its notes. The
//!    notes are read from the folder of `--from` and checked against its
//!    `SHA256SUMS`. Without a valid file, only the link prints.
//! 5. Creates the `pb` short-name link, unless it is already correct.
//! 6. Runs `playbook migrate` from the placed binary, unless `--no-migrate`.
//! 7. When `<bin-dir>` is not on PATH, prints one line with the export
//!    command to add. It never edits a shell file.
//! 8. Offers `playbook setup`. With `--yes` it runs. Without it, a terminal
//!    is asked. With no terminal it only prints the command to run.
//!
//! Output is one line per step, `name: word - detail`, with the words `changed`,
//! `already done`, `skipped` or `FAILED`, the same words `setup`, `upgrade` and
//! `migrate` print. A second run with the same binary prints `already done` for
//! each step, changes no bytes and exits 0.
//!
//! Exit codes: 0 when the binary is in place (also when nothing changed), 1
//! when the binary, a helper or `setup` could not be placed or run, and 2 for
//! a usage error. A failed binary step leaves the previous binary in place.
//!
//! `upgrade` places its binary through `place`, the same function, so the two
//! flows keep one rule for backups and rollback.

use crate::init::pb_link;
use crate::init::run::StepStatus;
use crate::release_notes;
use crate::ui::render::{plain_step, ALREADY_DONE, CHANGED, FAILED, SKIPPED};
use crate::update::resolve::compare;
use crate::update::{self, swap, Reply, HELPERS};
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(test)]
mod tests;

/// The file name of the binary in the bin folder.
pub const BIN_NAME: &str = "playbook";
/// The bin folder when `--bin-dir` is not given, relative to the home folder.
pub const DEFAULT_BIN_SUBDIR: &str = ".local/bin";
/// The checksum file the bootstrap puts beside `--from`.
const SUMS_NAME: &str = "SHA256SUMS";
/// The folder `--from` names when it has no parent, such as a bare file name.
const CURRENT_DIR: &str = ".";
/// The version named in a backup when the old binary does not run.
const UNKNOWN_VERSION: &str = "unknown";
/// The step names of the lines this flow prints.
pub const BINARY_STEP: &str = "binary";
const PB_LINK_STEP: &str = "pb link";
const MIGRATE_STEP: &str = "migrate";
const SETUP_STEP: &str = "setup";
const NO_MIGRATE_REASON: &str = "--no-migrate given";
const NO_SETUP_REASON: &str = "--no-setup given";
/// What `playbook --version` prints before the version.
const VERSION_PREFIX: &str = "playbook ";
/// The setup subcommand, and the flag that answers its questions.
const SETUP_CMD: &str = "setup";
const SETUP_YES_FLAG: &str = "--yes";
/// The terminal that answers questions even when stdin is a pipe.
const TTY_DEVICE: &str = "/dev/tty";
const SETUP_QUESTION: &str = "Run `playbook setup` now? It adds playbook's hook entries to \
~/.claude/settings.json (your own entries stay) and the other parts it lists. [y/N] ";

/// What `playbook install` was asked to do.
#[derive(Debug, Clone)]
pub struct Options {
    pub from: PathBuf,
    pub bin_dir: PathBuf,
    pub yes: bool,
    pub no_setup: bool,
    pub no_migrate: bool,
}

/// Everything the install reads from or prints to the machine, so tests can
/// fake it.
pub struct Env {
    /// The home folder, where the `pb` link records its answer.
    pub home: PathBuf,
    /// The playbook folder that holds the update lock.
    pub root: PathBuf,
    /// The `PATH` to check the bin folder against.
    pub path_var: OsString,
    /// Prints one summary line on stdout.
    pub say: fn(&str),
    /// Prints one warning on stderr, without the `warning:` prefix.
    pub warn: fn(&str),
    /// Asks a yes or no question.
    pub confirm: fn(&str) -> Reply,
}

impl Env {
    /// The real machine, for a given home folder.
    pub fn real(home: &Path) -> Env {
        Env {
            home: home.to_path_buf(),
            root: crate::common::paths::playbook_root_from(home),
            path_var: std::env::var_os("PATH").unwrap_or_default(),
            say: |line| println!("{line}"),
            warn: |text| eprintln!("warning: {text}"),
            confirm: ask_on_tty,
        }
    }

    fn say(&self, line: &str) {
        (self.say)(line);
    }

    fn warn(&self, text: &str) {
        (self.warn)(text);
    }
}

/// What placing a binary did.
#[derive(Debug)]
pub enum Placed {
    /// The bytes already matched. Nothing was written and no backup was made.
    Unchanged,
    /// The new binary replaced the old one. See `swap::install`.
    Replaced(swap::Installed),
}

/// Places a binary. This is the one rule for both `install` and `upgrade`.
///
/// `stage` is the new binary, already written beside `target` with
/// `swap::write_stage` and checked by the caller. Equal bytes change nothing
/// and remove `stage`. Otherwise the old file is backed up, the new one is
/// smoke tested and renamed into place, and the backup is restored when the
/// smoke test fails.
pub fn place(
    stage: &Path,
    target: &Path,
    old_version: &str,
    new_version: &str,
    smoke: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<Placed, String> {
    let same = match (fs::read(stage), fs::read(target)) {
        (Ok(new), Ok(current)) => new == current,
        _ => false,
    };
    if same {
        let _ = fs::remove_file(stage);
        return Ok(Placed::Unchanged);
    }
    swap::install(stage, target, old_version, new_version, smoke).map(Placed::Replaced)
}

/// Runs `playbook install`. Prints through `env.say` and `env.warn`. An
/// error means the binary is not in place, or setup failed.
pub fn run(opts: &Options, env: &Env) -> Result<(), String> {
    let _lock = update::auto::try_lock(&env.root).map_err(|e| e.to_string())?;
    let (version, bytes) = smoke_from(&opts.from)?;
    let source = source_dir(&opts.from);
    let (target, upgraded_from) = place_binary(opts, env, &version, &bytes)?;
    let helpers = place_helpers(opts, env, &source, &version);
    if let Some(old) = upgraded_from {
        show_notes(env, &source, &old, &version);
    }
    link_pb(env, &target, &opts.bin_dir);
    if opts.no_migrate {
        env.say(&plain_step(MIGRATE_STEP, SKIPPED, NO_MIGRATE_REASON));
    } else {
        migrate(env, &target, &version);
    }
    path_hint(env, &opts.bin_dir);
    let setup = if opts.no_setup {
        env.say(&plain_step(SETUP_STEP, SKIPPED, NO_SETUP_REASON));
        Ok(())
    } else {
        offer_setup(opts, env, &target)
    };
    helpers.and(setup)
}

/// The folder `--from` is in. A bare file name is in the current folder.
fn source_dir(from: &Path) -> PathBuf {
    match from.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from(CURRENT_DIR),
    }
}

/// Step 1: the `--from` file must run and name itself. Returns its version
/// and its bytes.
fn smoke_from(from: &Path) -> Result<(String, Vec<u8>), String> {
    let bytes = fs::read(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    let text = swap::run_version(from).map_err(|e| {
        format!(
            "the binary {} failed its smoke test, nothing was changed: {e}",
            from.display()
        )
    })?;
    let version = version_of(&text).ok_or_else(|| {
        format!(
            "{} did not print a playbook version: '{text}'",
            from.display()
        )
    })?;
    Ok((version, bytes))
}

/// The version in `playbook --version` output, if it has one.
fn version_of(text: &str) -> Option<String> {
    text.strip_prefix(VERSION_PREFIX)
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.contains(char::is_whitespace))
        .map(str::to_string)
}

/// The version of the binary already at `target`: `None` when there is no
/// file, `UNKNOWN_VERSION` when it does not run.
fn installed_version(target: &Path) -> Option<String> {
    if fs::symlink_metadata(target).is_err() {
        return None;
    }
    let version = swap::run_version(target)
        .ok()
        .and_then(|text| version_of(&text))
        .unwrap_or_else(|| UNKNOWN_VERSION.to_string());
    Some(version)
}

/// Step 2: puts the binary at `<bin-dir>/playbook`. Returns that path, and
/// the older version the binary replaced when this was an upgrade. A fresh
/// install, a reinstall, a downgrade and an unreadable old version give `None`.
fn place_binary(
    opts: &Options,
    env: &Env,
    version: &str,
    bytes: &[u8],
) -> Result<(PathBuf, Option<String>), String> {
    fs::create_dir_all(&opts.bin_dir)
        .map_err(|e| format!("cannot create {}: {e}", opts.bin_dir.display()))?;
    let target = opts.bin_dir.join(BIN_NAME);
    if fs::read(&target).is_ok_and(|current| current == bytes) {
        env.say(&already_placed(version, &target));
        return Ok((target, None));
    }
    let previous = installed_version(&target);
    let old = previous
        .clone()
        .unwrap_or_else(|| UNKNOWN_VERSION.to_string());
    let upgraded_from = previous
        .clone()
        .filter(|old| old != UNKNOWN_VERSION && compare(old, version) == Ordering::Less);
    let stage = swap::write_stage(&opts.bin_dir, bytes)
        .map_err(|e| format!("cannot write to {}: {e}", opts.bin_dir.display()))?;
    match place(&stage, &target, &old, version, &swap::run_version)? {
        Placed::Unchanged => {
            env.say(&already_placed(version, &target));
            Ok((target, None))
        }
        Placed::Replaced(done) => {
            for warning in &done.warnings {
                env.warn(warning);
            }
            let replacing = previous
                .map(|old| format!(", replacing {old}"))
                .unwrap_or_default();
            env.say(&plain_step(
                BINARY_STEP,
                CHANGED,
                &format!(
                    "playbook {version} installed at {}{replacing}",
                    target.display()
                ),
            ));
            if let Some(bak) = done.backup {
                env.say(&format!(
                    "kept the previous binary as {}; to roll back: mv -f {} {}",
                    bak.display(),
                    bak.display(),
                    target.display()
                ));
            }
            Ok((target, upgraded_from))
        }
    }
}

/// The version a helper binary reports, the last word of its `--version`,
/// or `None` when it does not run.
fn helper_version(bin: &Path) -> Option<String> {
    swap::run_version(bin)
        .ok()?
        .split_whitespace()
        .last()
        .map(str::to_string)
}

/// Step 3: places each helper of `HELPERS` that `source` holds, beside the
/// binary. A helper that cannot be placed is reported as FAILED and the
/// others are still placed. The error comes last, so setup is still offered.
fn place_helpers(opts: &Options, env: &Env, source: &Path, version: &str) -> Result<(), String> {
    let mut failed = Vec::new();
    for name in HELPERS {
        if let Err(reason) = place_helper(opts, env, source, name, version) {
            env.warn(&plain_step(name, FAILED, &reason));
            failed.push(name);
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "could not place {}; playbook itself is in place",
            failed.join(", ")
        ))
    }
}

/// Places one helper `name` from `source` into `opts.bin_dir`, with the rule
/// `place` uses for the binary: equal bytes change nothing and make no backup.
fn place_helper(
    opts: &Options,
    env: &Env,
    source: &Path,
    name: &str,
    version: &str,
) -> Result<(), String> {
    let Ok(bytes) = fs::read(source.join(name)) else {
        env.say(&plain_step(
            name,
            SKIPPED,
            &format!("no {name} beside the --from file; the release has none for this platform"),
        ));
        return Ok(());
    };
    let target = opts.bin_dir.join(name);
    if fs::read(&target).is_ok_and(|current| current == bytes) {
        env.say(&helper_placed(name, version, &target));
        return Ok(());
    }
    let previous = helper_version(&target);
    let old = previous
        .clone()
        .unwrap_or_else(|| UNKNOWN_VERSION.to_string());
    let stage = swap::write_stage(&opts.bin_dir, &bytes)
        .map_err(|e| format!("cannot write to {}: {e}", opts.bin_dir.display()))?;
    let done = match place(&stage, &target, &old, version, &swap::run_version)? {
        Placed::Unchanged => {
            env.say(&helper_placed(name, version, &target));
            return Ok(());
        }
        Placed::Replaced(done) => done,
    };
    for warning in &done.warnings {
        env.warn(warning);
    }
    let replacing = previous
        .map(|old| format!(", replacing {old}"))
        .unwrap_or_default();
    env.say(&plain_step(
        name,
        CHANGED,
        &format!(
            "{name} {version} installed at {}{replacing}",
            target.display()
        ),
    ));
    if let Some(bak) = done.backup {
        env.say(&format!(
            "kept the previous {name} as {}; to roll back: mv -f {} {}",
            bak.display(),
            bak.display(),
            target.display()
        ));
    }
    Ok(())
}

/// The line for a helper that is already in place at `target`.
fn helper_placed(name: &str, version: &str, target: &Path) -> String {
    plain_step(
        name,
        ALREADY_DONE,
        &format!("{name} {version} at {}", target.display()),
    )
}

/// Step 4, after an upgrade: prints the line, the breaking changes and the
/// link of the release notes. The notes come from `source`, checked against
/// its SHA256SUMS. Without a file, only the link prints. A file that does not
/// check warns, and the link still prints. Never fails the install.
fn show_notes(env: &Env, source: &Path, from: &str, to: &str) {
    env.say(&format!("playbook updated from {from} to {to}."));
    let notes = match read_notes(source, to) {
        Ok(notes) => notes,
        Err(err) => {
            env.warn(&format!("the release notes were not shown: {err}"));
            None
        }
    };
    for line in release_notes::render(notes.as_ref(), from, to).lines() {
        env.say(line);
    }
    release_notes::record_shown(&env.root, to);
}

/// The notes of release `version` beside the binary. `Ok(None)` when the
/// folder has no notes file.
fn read_notes(source: &Path, version: &str) -> Result<Option<release_notes::Notes>, String> {
    let path = source.join(release_notes::ASSET);
    let body = match fs::read(&path) {
        Ok(body) => body,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    let sums_path = source.join(SUMS_NAME);
    let sums =
        fs::read_to_string(&sums_path).map_err(|err| format!("{}: {err}", sums_path.display()))?;
    release_notes::checked(&body, &sums, version).map(Some)
}

/// Step 3: the `pb` short name, through the rule `playbook setup` uses.
fn link_pb(env: &Env, target: &Path, bin_dir: &Path) {
    let link = pb_link::Target {
        exe: target.to_path_buf(),
        install_dir: bin_dir.to_path_buf(),
        path_var: env.path_var.clone(),
    };
    let report = pb_link::step(&env.home, pb_link::Choice::Link, Some(&link));
    let line = plain_step(PB_LINK_STEP, report.status.word(), &report.detail);
    match report.status {
        StepStatus::Failed => env.warn(&line),
        _ => env.say(&line),
    }
}

/// Step 4: the placed binary brings playbook's own files up to date. A
/// failure is a warning, so the binary stays installed. The new binary's
/// lines already name each step with the shared words, so they print as they are.
fn migrate(env: &Env, target: &Path, version: &str) {
    match update::heal_after_swap(target, version) {
        Ok(Some((_, text))) => {
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            if lines.is_empty() {
                env.say(&plain_step(MIGRATE_STEP, ALREADY_DONE, "nothing to do"));
            }
            for line in lines {
                env.say(line);
            }
        }
        Ok(None) => env.say(&plain_step(
            MIGRATE_STEP,
            SKIPPED,
            &format!(
                "playbook {version} is older than {}",
                update::FIRST_FIX_VERSION
            ),
        )),
        Err(warning) => env.warn(&warning),
    }
}

/// The line for a binary that is already in place at `target`.
fn already_placed(version: &str, target: &Path) -> String {
    plain_step(
        BINARY_STEP,
        ALREADY_DONE,
        &format!("playbook {version} at {}", target.display()),
    )
}

/// Step 5: names the export line when the bin folder is not on PATH.
fn path_hint(env: &Env, bin_dir: &Path) {
    let on_path = std::env::split_paths(&env.path_var).any(|dir| dir == bin_dir);
    if on_path {
        return;
    }
    let dir = bin_dir.display();
    env.say(&format!(
        "{dir} is not on PATH; add this line to your shell start-up file: \
export PATH=\"{dir}:$PATH\""
    ));
}

/// Step 6: runs `setup --yes` after a yes. Without a yes, the command is
/// printed and nothing runs.
fn offer_setup(opts: &Options, env: &Env, target: &Path) -> Result<(), String> {
    let command = format!("{} {SETUP_CMD}", target.display());
    let answer = if opts.yes {
        Reply::Yes
    } else {
        (env.confirm)(SETUP_QUESTION)
    };
    match answer {
        Reply::Yes => {}
        Reply::No => {
            env.say(&plain_step(
                SETUP_STEP,
                SKIPPED,
                &format!("not run; to run it, use: {command}"),
            ));
            return Ok(());
        }
        Reply::NoTerminal => {
            env.say(&plain_step(
                SETUP_STEP,
                SKIPPED,
                &format!("there is no terminal to ask in; to run it, use: {command}"),
            ));
            return Ok(());
        }
    }
    let status = Command::new(target)
        .args([SETUP_CMD, SETUP_YES_FLAG])
        .status()
        .map_err(|e| format!("could not run {command}: {e}"))?;
    if !status.success() {
        return Err(format!(
            "{command} {SETUP_YES_FLAG} failed with {status}; see the step report above"
        ));
    }
    env.say(&plain_step(
        SETUP_STEP,
        CHANGED,
        &format!("ran {command} {SETUP_YES_FLAG}"),
    ));
    Ok(())
}

/// Asks on the terminal, reading `/dev/tty` so it works when stdin is a pipe.
/// No terminal gives `NoTerminal`. An empty answer is no.
fn ask_on_tty(question: &str) -> Reply {
    use crate::ui::wizard::{parse_answer, Answer};
    use std::io::{BufRead, BufReader, Write};
    let Ok(tty) = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(TTY_DEVICE)
    else {
        return Reply::NoTerminal;
    };
    let Ok(mut writer) = tty.try_clone() else {
        return Reply::NoTerminal;
    };
    let _ = write!(writer, "{question}");
    let _ = writer.flush();
    let mut line = String::new();
    match BufReader::new(tty).read_line(&mut line) {
        Ok(n) if n > 0 && parse_answer(&line, false) == Answer::Yes => Reply::Yes,
        _ => Reply::No,
    }
}
