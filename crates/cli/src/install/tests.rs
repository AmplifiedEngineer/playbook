// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

#![cfg(unix)]

use super::*;
use crate::common::test_support::scratch_dir;
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;

const NEW: &str = "0.30.0";
const NEWER: &str = "0.31.0";

thread_local! {
    static SAID: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static WARNED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn say_to_list(line: &str) {
    SAID.with(|s| s.borrow_mut().push(line.to_string()));
}

fn warn_to_list(text: &str) {
    WARNED.with(|w| w.borrow_mut().push(text.to_string()));
}

fn said() -> Vec<String> {
    SAID.with(|s| s.borrow().clone())
}

fn never_asked(_: &str) -> Reply {
    panic!("the question must not be asked here");
}

fn answers_yes(_: &str) -> Reply {
    Reply::Yes
}

fn answers_no(_: &str) -> Reply {
    Reply::No
}

fn no_terminal(_: &str) -> Reply {
    Reply::NoTerminal
}

/// A binary that prints `playbook <version>` for every argument. Its `setup`
/// writes a marker file, so a test can see whether setup ran.
fn fake(dir: &Path, version: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("playbook-{version}"));
    let marker = setup_marker(dir);
    let body = format!(
        "#!/bin/sh\ncase \"$1\" in\n  setup) touch '{}' ;;\n  *) echo 'playbook {version}' ;;\n\
esac\n",
        marker.display()
    );
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A binary that fails its smoke test.
fn broken(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join("playbook-broken");
    fs::write(&path, "#!/bin/sh\nexit 3\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn setup_marker(dir: &Path) -> PathBuf {
    dir.join("setup-ran")
}

/// Whether the fake binary made in `base/tar` ran its `setup`.
fn setup_ran(base: &Path) -> bool {
    setup_marker(&base.join("tar")).exists()
}

/// The environment for a run: home and playbook root under `base`, and the
/// given PATH and question answer.
fn env_in(base: &Path, path_var: &str, confirm: fn(&str) -> Reply) -> Env {
    Env {
        home: base.join("home"),
        root: base.join("home/.config/ae/playbook"),
        path_var: OsString::from(path_var),
        say: say_to_list,
        warn: warn_to_list,
        confirm,
    }
}

fn opts(from: PathBuf, bin_dir: PathBuf) -> Options {
    Options {
        from,
        bin_dir,
        yes: false,
        no_setup: true,
        no_migrate: true,
    }
}

fn backups(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".bak"))
        .collect();
    names.sort();
    names
}

#[test]
fn version_of_reads_only_the_playbook_line() {
    assert_eq!(version_of("playbook 0.30.0\n").as_deref(), Some("0.30.0"));
    assert_eq!(version_of("pbdoc 0.30.0"), None);
    assert_eq!(version_of("playbook "), None);
    assert_eq!(version_of("playbook 0.30.0 extra"), None);
}

#[test]
fn a_fresh_install_places_the_binary_and_says_so() {
    let base = scratch_dir("install-fresh");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", never_asked);

    run(&opts(from.clone(), bin.clone()), &env).unwrap();

    assert_eq!(
        fs::read(bin.join(BIN_NAME)).unwrap(),
        fs::read(&from).unwrap()
    );
    assert!(said()
        .iter()
        .any(|l| l.starts_with("binary: changed - playbook 0.30.0 installed at")));
    assert!(backups(&bin).is_empty());
}

#[test]
fn the_same_bytes_change_nothing_and_make_no_backup() {
    let base = scratch_dir("install-same");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", never_asked);
    run(&opts(from.clone(), bin.clone()), &env).unwrap();
    let before = fs::read(bin.join(BIN_NAME)).unwrap();

    run(&opts(from, bin.clone()), &env).unwrap();

    assert_eq!(fs::read(bin.join(BIN_NAME)).unwrap(), before);
    assert!(backups(&bin).is_empty());
    assert!(said()
        .iter()
        .any(|l| l.starts_with("binary: already done - playbook 0.30.0 at")));
    let stages: Vec<_> = fs::read_dir(&bin)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".playbook"))
        .collect();
    assert!(stages.is_empty(), "no staged copy is left behind");
}

#[test]
fn a_replaced_binary_is_backed_up_once() {
    let base = scratch_dir("install-replace");
    let bin = base.join("bin");
    let env = env_in(&base, "", never_asked);
    let old = fake(&base.join("old"), NEW);
    run(&opts(old.clone(), bin.clone()), &env).unwrap();
    let newer = fake(&base.join("new"), NEWER);

    run(&opts(newer.clone(), bin.clone()), &env).unwrap();
    run(&opts(newer.clone(), bin.clone()), &env).unwrap();

    assert_eq!(backups(&bin), vec!["playbook.0.30.0.bak".to_string()]);
    assert_eq!(
        fs::read(bin.join("playbook.0.30.0.bak")).unwrap(),
        fs::read(&old).unwrap()
    );
    assert_eq!(
        fs::read(bin.join(BIN_NAME)).unwrap(),
        fs::read(&newer).unwrap()
    );
    assert!(said().iter().any(|l| l.contains("replacing 0.30.0")));
}

#[test]
fn a_failed_smoke_test_leaves_the_old_binary_in_place() {
    let base = scratch_dir("install-smoke");
    let bin = base.join("bin");
    let env = env_in(&base, "", never_asked);
    let good = fake(&base.join("good"), NEW);
    run(&opts(good.clone(), bin.clone()), &env).unwrap();
    let before = fs::read(bin.join(BIN_NAME)).unwrap();

    let err = run(&opts(broken(&base.join("bad")), bin.clone()), &env).unwrap_err();

    assert!(err.contains("smoke test"), "{err}");
    assert_eq!(fs::read(bin.join(BIN_NAME)).unwrap(), before);
    assert!(backups(&bin).is_empty());
}

#[test]
fn a_from_file_that_is_not_a_binary_is_refused_before_anything_is_created() {
    let base = scratch_dir("install-not-binary");
    let from = base.join("README");
    fs::create_dir_all(&base).unwrap();
    fs::write(&from, "not a program\n").unwrap();
    let bin = base.join("bin");
    let env = env_in(&base, "", never_asked);

    let err = run(&opts(from, bin.clone()), &env).unwrap_err();

    assert!(err.contains("smoke test"), "{err}");
    assert!(!bin.exists());
}

#[test]
fn a_pb_link_is_created_once_and_then_reported_as_installed() {
    let base = scratch_dir("install-pb");
    let bin = base.join("bin");
    let env = env_in(&base, "", never_asked);
    let from = fake(&base.join("tar"), NEW);

    run(&opts(from.clone(), bin.clone()), &env).unwrap();
    assert_eq!(
        fs::read_link(bin.join("pb")).unwrap(),
        Path::new("playbook")
    );
    run(&opts(from, bin.clone()), &env).unwrap();

    assert!(said().iter().any(|l| l.starts_with("pb link: changed - ")));
    assert!(said()
        .iter()
        .any(|l| l.starts_with("pb link: already done - ")));
}

#[test]
fn a_bin_dir_off_path_gets_the_export_line_and_one_on_path_does_not() {
    let base = scratch_dir("install-path");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);

    let off = env_in(&base, "/usr/bin:/bin", never_asked);
    run(&opts(from.clone(), bin.clone()), &off).unwrap();
    let export = format!("export PATH=\"{}:$PATH\"", bin.display());
    assert!(said().iter().any(|l| l.contains(&export)), "{:?}", said());

    SAID.with(|s| s.borrow_mut().clear());
    let on = env_in(&base, &format!("/usr/bin:{}", bin.display()), never_asked);
    run(&opts(from, bin), &on).unwrap();
    assert!(!said().iter().any(|l| l.contains("export PATH")));
}

#[test]
fn yes_runs_setup_without_asking() {
    let base = scratch_dir("install-yes");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", never_asked);
    let mut o = opts(from, bin.clone());
    o.yes = true;
    o.no_setup = false;

    run(&o, &env).unwrap();

    assert!(setup_ran(&base));
}

#[test]
fn a_yes_typed_at_the_prompt_runs_setup() {
    let base = scratch_dir("install-typed-yes");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", answers_yes);
    let mut o = opts(from, bin.clone());
    o.no_setup = false;

    run(&o, &env).unwrap();

    assert!(setup_ran(&base));
}

#[test]
fn a_no_at_the_prompt_prints_the_command_and_runs_nothing() {
    let base = scratch_dir("install-no");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", answers_no);
    let mut o = opts(from, bin.clone());
    o.no_setup = false;

    run(&o, &env).unwrap();

    assert!(!setup_ran(&base));
    assert!(said()
        .iter()
        .any(|l| l.starts_with("setup: skipped - not run; to run it, use:")));
}

#[test]
fn no_terminal_prints_the_command_and_runs_nothing() {
    let base = scratch_dir("install-no-tty");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", no_terminal);
    let mut o = opts(from, bin.clone());
    o.no_setup = false;

    run(&o, &env).unwrap();

    assert!(!setup_ran(&base));
    assert!(said()
        .iter()
        .any(|l| l.contains("no terminal") && l.contains("setup")));
}

#[test]
fn no_setup_never_asks() {
    let base = scratch_dir("install-no-setup");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", never_asked);

    run(&opts(from, bin.clone()), &env).unwrap();

    assert!(!setup_ran(&base));
    assert!(said()
        .iter()
        .any(|l| l == "setup: skipped - --no-setup given"));
}

#[test]
fn migrate_runs_the_placed_binary_for_a_release_that_has_it() {
    let base = scratch_dir("install-migrate");
    let bin = base.join("bin");
    let from = fake(&base.join("tar"), NEW);
    let env = env_in(&base, "", never_asked);
    let mut o = opts(from, bin);
    o.no_migrate = false;

    run(&o, &env).unwrap();

    assert!(said().iter().any(|l| l == "playbook 0.30.0"));
}

#[test]
fn place_with_equal_bytes_removes_the_stage_and_reports_unchanged() {
    let base = scratch_dir("install-place-same");
    fs::create_dir_all(&base).unwrap();
    let target = fake(&base, NEW);
    let stage = swap::write_stage(&base, &fs::read(&target).unwrap()).unwrap();
    let smoke = swap::run_version;

    let placed = place(&stage, &target, NEW, NEW, &smoke).unwrap();

    assert!(matches!(placed, Placed::Unchanged));
    assert!(!stage.exists());
}
