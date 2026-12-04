// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `install.sh` installs the pbdoc and pbsync helpers next to playbook by
//! default, from the `<helper>-<version>-<target>.tar.gz` asset of the same
//! release, checked like the playbook binary. A release without an asset still
//! installs playbook. The release's playbook asset is the real built binary, so
//! its own `playbook install` places the helpers.

#[path = "support/install_stubs.rs"]
mod install_stubs;
#[path = "support/shell_exec.rs"]
mod shell_exec;
#[path = "support/shell_fixture.rs"]
mod shell_fixture;
#[path = "support/shell_run.rs"]
mod shell_run;

use install_stubs::{install_stubs, sha256_hex};
use shell_exec::write_exec;
use shell_fixture::Work;
use shell_run::{both, repo_root};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The release version: the crate version, because the bootstrap insists that
/// the binary reports the version of its tag.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASE_BODY: &str = concat!(r#"{"tag_name": "v"#, env!("CARGO_PKG_VERSION"), r#""}"#);
const PLAYBOOK_ASSET: &str = concat!(
    "playbook-",
    env!("CARGO_PKG_VERSION"),
    "-x86_64-unknown-linux-musl"
);
const PBDOC_ASSET: &str = concat!(
    "pbdoc-",
    env!("CARGO_PKG_VERSION"),
    "-x86_64-unknown-linux-musl.tar.gz"
);
const PBSYNC_ASSET: &str = concat!(
    "pbsync-",
    env!("CARGO_PKG_VERSION"),
    "-x86_64-unknown-linux-musl.tar.gz"
);
/// A helper version that is not the release's, for the mismatch case.
const OTHER_VERSION: &str = "9.9.9";
const BACKUP_SUFFIX: &str = ".bak";

/// Serves the playbook binary and the helper tarballs from their own files, and
/// defers every other URL to the shared curl stub. A helper URL fails like a
/// 404 when no tarball is set.
const CURL_WRAPPER: &str = r#"#!/usr/bin/env bash
out=""; url=""
for a in "$@"; do
  if [ "$prev" = "-o" ]; then out="$a"; fi
  case "$a" in http*) url="$a" ;; esac
  prev="$a"
done
case "$url" in
  */releases/download/*/playbook-*)
    cp "$STUB_PLAYBOOK_FILE" "$out"; exit 0 ;;
  */releases/download/*/pbdoc-*)
    [ -n "${STUB_PBDOC_FILE:-}" ] || exit 22
    cp "$STUB_PBDOC_FILE" "$out"; exit 0 ;;
  */releases/download/*/pbsync-*)
    [ -n "${STUB_PBSYNC_FILE:-}" ] || exit 22
    cp "$STUB_PBSYNC_FILE" "$out"; exit 0 ;;
esac
exec "$STUB_REAL_CURL" "$@"
"#;

fn sums_line(bytes: &[u8], name: &str) -> String {
    format!("{}  {name}\n", sha256_hex(bytes))
}

struct Run {
    out: Output,
    bindir: PathBuf,
}

/// Runs the real `install.sh --no-init --no-migrate` against a fake release.
/// `pbdoc` is the tarball and its SHA256SUMS line, or `None` for a release
/// without the asset.
fn install(work: &Work, pbdoc: Option<(PathBuf, String)>) -> Run {
    install_with(work, pbdoc, None)
}

/// Like `install`, with an optional pbsync tarball and SHA256SUMS line too.
/// The home folder is `home` under `work`, so a second call reuses it.
fn install_with(
    work: &Work,
    pbdoc: Option<(PathBuf, String)>,
    pbsync: Option<(PathBuf, String)>,
) -> Run {
    let stubs = work.dir("stubs");
    install_stubs(&stubs);
    let wrap = work.dir("wrap");
    write_exec(&wrap.join("curl"), CURL_WRAPPER);

    let playbook = PathBuf::from(env!("CARGO_BIN_EXE_playbook"));
    let mut sums = sums_line(&fs::read(&playbook).expect("playbook"), PLAYBOOK_ASSET);

    let home = work.dir("home");
    let bindir = home.join(".local/bin");
    let mut cmd = Command::new("bash");
    cmd.arg(repo_root().join("install.sh"))
        .args(["--no-init", "--no-migrate"]);
    if let Some((tarball, line)) = pbdoc {
        sums.push_str(&line);
        cmd.env("STUB_PBDOC_FILE", tarball);
    } else {
        cmd.env_remove("STUB_PBDOC_FILE");
    }
    if let Some((tarball, line)) = pbsync {
        sums.push_str(&line);
        cmd.env("STUB_PBSYNC_FILE", tarball);
    } else {
        cmd.env_remove("STUB_PBSYNC_FILE");
    }
    let out = cmd
        .env(
            "PATH",
            format!(
                "{}:{}:{}",
                wrap.display(),
                stubs.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("HOME", &home)
        .env("CLAUDE_HOME", home.join(".claude"))
        .env("PLAYBOOK_BIN_DIR", &bindir)
        .env("SHELL", "/bin/bash")
        .env("STUB_CODE", "200")
        .env("STUB_BODY", RELEASE_BODY)
        .env("STUB_SUMS_BODY", sums)
        .env("STUB_PLAYBOOK_FILE", &playbook)
        .env("STUB_REAL_CURL", stubs.join("curl"))
        .env("STUB_GH", "pass")
        .env_remove("PLAYBOOK_REF")
        .env_remove("PLAYBOOK_INSTALL_ONLY")
        .output()
        .expect("bash spawns");
    Run { out, bindir }
}

/// A pbdoc tarball printing `version`, and its SHA256SUMS line.
fn pbdoc_asset(work: &Work, version: &str) -> (PathBuf, String) {
    helper_asset(work, "pbdoc", PBDOC_ASSET, version)
}

/// A tarball for the helper `name` printing `version`, and its SHA256SUMS line.
fn helper_asset(work: &Work, name: &str, asset: &str, version: &str) -> (PathBuf, String) {
    let src = work.dir(&format!("{name}-src"));
    write_exec(
        &src.join(name),
        &format!("#!/usr/bin/env bash\necho \"{name} {version}\"\n"),
    );
    let notice = format!("NOTICE-{name}");
    fs::write(src.join(&notice), "notice\n").expect("notice");
    let tarball = work.dir(&format!("{name}-asset")).join(asset);
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&tarball)
        .arg("-C")
        .arg(&src)
        .args([name, notice.as_str()])
        .status()
        .expect("tar");
    assert!(status.success());
    let line = sums_line(&fs::read(&tarball).expect("tarball"), asset);
    (tarball, line)
}

/// Names of the backup files in `dir`.
fn backups(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("bin dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(BACKUP_SUFFIX))
        .collect();
    names.sort();
    names
}

#[test]
fn pbdoc_is_installed_next_to_playbook_from_its_verified_asset() {
    // Arrange
    let work = Work::new("pbdoc-ok");
    let pbdoc = pbdoc_asset(&work, VERSION);

    // Act
    let run = install(&work, Some(pbdoc));

    // Assert
    let text = both(&run.out);
    assert!(run.out.status.success(), "{text}");
    assert!(run.bindir.join("playbook").exists(), "{text}");
    assert!(
        text.contains(&format!("pbdoc: changed - pbdoc {VERSION} installed at")),
        "{text}"
    );
    let version = Command::new(run.bindir.join("pbdoc"))
        .arg("--version")
        .output()
        .expect("pbdoc runs");
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("pbdoc {VERSION}\n")
    );
}

#[test]
fn a_release_without_a_pbdoc_asset_warns_and_still_installs_playbook() {
    // Arrange
    let work = Work::new("pbdoc-absent");

    // Act
    let run = install(&work, None);

    // Assert
    let text = both(&run.out);
    assert!(run.out.status.success(), "{text}");
    assert!(text.contains("warning:"), "{text}");
    assert!(text.contains(PBDOC_ASSET), "{text}");
    assert!(run.bindir.join("playbook").exists(), "{text}");
    assert!(!run.bindir.join("pbdoc").exists());
}

#[test]
fn a_pbdoc_asset_with_a_wrong_checksum_fails_and_installs_nothing() {
    // Arrange
    let work = Work::new("pbdoc-sum");
    let (tarball, _) = pbdoc_asset(&work, VERSION);
    let wrong = format!("{}  {PBDOC_ASSET}\n", "0".repeat(64));

    // Act
    let run = install(&work, Some((tarball, wrong)));

    // Assert
    let text = both(&run.out);
    assert!(!run.out.status.success(), "{text}");
    assert!(text.contains("checksum mismatch for"), "{text}");
    assert!(!run.bindir.join("pbdoc").exists());
    assert!(!run.bindir.join("playbook").exists());
}

/// A pbdoc tarball holding `names` from a source folder `prepare` fills.
fn custom_asset(work: &Work, prepare: impl FnOnce(&Path), names: &[&str]) -> (PathBuf, String) {
    let src = work.dir("pbdoc-custom-src");
    prepare(&src);
    let tarball = work.dir("pbdoc-custom-asset").join(PBDOC_ASSET);
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&tarball)
        .arg("-C")
        .arg(&src)
        .args(names)
        .status()
        .expect("tar");
    assert!(status.success());
    let line = sums_line(&fs::read(&tarball).expect("tarball"), PBDOC_ASSET);
    (tarball, line)
}

#[test]
fn a_pbdoc_that_is_a_symlink_fails_and_installs_nothing() {
    // Arrange
    let work = Work::new("pbdoc-symlink");
    let asset = custom_asset(
        &work,
        |src| std::os::unix::fs::symlink("/bin/sh", src.join("pbdoc")).expect("symlink"),
        &["pbdoc"],
    );

    // Act
    let run = install(&work, Some(asset));

    // Assert
    let text = both(&run.out);
    assert!(!run.out.status.success(), "{text}");
    assert!(text.contains("is not a regular file"), "{text}");
    assert!(!run.bindir.join("pbdoc").exists());
}

#[test]
fn a_tarball_without_a_pbdoc_entry_fails_and_installs_nothing() {
    // Arrange
    let work = Work::new("pbdoc-missing-entry");
    let asset = custom_asset(
        &work,
        |src| fs::write(src.join("NOTICE-pbdoc"), "notice\n").expect("notice"),
        &["NOTICE-pbdoc"],
    );

    // Act
    let run = install(&work, Some(asset));

    // Assert
    let text = both(&run.out);
    assert!(!run.out.status.success(), "{text}");
    assert!(text.contains("holds no pbdoc"), "{text}");
    assert!(!run.bindir.join("pbdoc").exists());
}

#[test]
fn a_pbdoc_that_reports_another_version_fails_and_installs_nothing() {
    // Arrange
    let work = Work::new("pbdoc-version");
    let asset = pbdoc_asset(&work, OTHER_VERSION);

    // Act
    let run = install(&work, Some(asset));

    // Assert
    let text = both(&run.out);
    assert!(!run.out.status.success(), "{text}");
    assert!(text.contains("version mismatch"), "{text}");
    assert!(!run.bindir.join("pbdoc").exists());
}

#[test]
fn pbsync_is_installed_next_to_playbook_from_its_verified_asset() {
    // Arrange
    let work = Work::new("pbsync-ok");
    let pbsync = helper_asset(&work, "pbsync", PBSYNC_ASSET, VERSION);

    // Act
    let run = install_with(&work, None, Some(pbsync));

    // Assert
    let text = both(&run.out);
    assert!(run.out.status.success(), "{text}");
    assert!(
        text.contains(&format!("pbsync: changed - pbsync {VERSION} installed at")),
        "{text}"
    );
    let version = Command::new(run.bindir.join("pbsync"))
        .arg("--version")
        .output()
        .expect("pbsync runs");
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("pbsync {VERSION}\n")
    );
}

#[test]
fn a_release_without_a_pbsync_asset_warns_and_still_installs_playbook_and_pbdoc() {
    // Arrange
    let work = Work::new("pbsync-absent");
    let pbdoc = pbdoc_asset(&work, VERSION);

    // Act
    let run = install(&work, Some(pbdoc));

    // Assert
    let text = both(&run.out);
    assert!(run.out.status.success(), "{text}");
    assert!(text.contains(PBSYNC_ASSET), "{text}");
    assert!(run.bindir.join("playbook").exists(), "{text}");
    assert!(run.bindir.join("pbdoc").exists(), "{text}");
    assert!(!run.bindir.join("pbsync").exists());
}

#[test]
fn a_pbsync_asset_with_a_wrong_checksum_fails_and_installs_nothing() {
    // Arrange
    let work = Work::new("pbsync-sum");
    let (tarball, _) = helper_asset(&work, "pbsync", PBSYNC_ASSET, VERSION);
    let wrong = sums_line(b"other", PBSYNC_ASSET);

    // Act
    let run = install_with(&work, None, Some((tarball, wrong)));

    // Assert
    let text = both(&run.out);
    assert!(!run.out.status.success(), "{text}");
    assert!(text.contains("checksum mismatch"), "{text}");
    assert!(!run.bindir.join("playbook").exists());
    assert!(!run.bindir.join("pbsync").exists());
}

#[test]
fn a_second_run_changes_no_helper_bytes_and_makes_no_backup() {
    // Arrange
    let work = Work::new("helpers-twice");
    let pbdoc = pbdoc_asset(&work, VERSION);
    let pbsync = helper_asset(&work, "pbsync", PBSYNC_ASSET, VERSION);
    let first = install_with(&work, Some(pbdoc.clone()), Some(pbsync.clone()));
    assert!(first.out.status.success(), "{}", both(&first.out));
    let placed = ["playbook", "pbdoc", "pbsync"].map(|name| {
        (
            name,
            fs::read(first.bindir.join(name)).expect("placed file"),
        )
    });

    // Act
    let second = install_with(&work, Some(pbdoc), Some(pbsync));

    // Assert
    let text = both(&second.out);
    assert!(second.out.status.success(), "{text}");
    for (name, before) in placed {
        assert_eq!(
            fs::read(second.bindir.join(name)).expect("placed file"),
            before,
            "{name} changed on a second run"
        );
    }
    assert!(backups(&second.bindir).is_empty(), "{text}");
    assert!(
        text.contains(&format!("pbdoc: already done - pbdoc {VERSION} at")),
        "{text}"
    );
    assert!(
        text.contains(&format!("pbsync: already done - pbsync {VERSION} at")),
        "{text}"
    );
}
