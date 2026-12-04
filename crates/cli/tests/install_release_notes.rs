// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The release notes that `playbook install` prints when it replaces an older
//! binary (ADR 0037 decision 5.4). The bootstrap installer runs against a stub
//! release whose asset is the real built binary, so the notes are read and
//! printed by the real `playbook install`. The shared `curl`, `uname` and `gh`
//! stubs serve the release, its SHA256SUMS and the notes file. `$HOME` and
//! `$PLAYBOOK_BIN_DIR` are scratch directories and every inherited
//! `PLAYBOOK_*`, `CLAUDE_*`, `XDG_*` and `CI` variable is removed.

#![cfg(unix)]

#[path = "support/install_stubs.rs"]
mod install_stubs;
#[path = "support/shell_exec.rs"]
mod shell_exec;
#[path = "support/shell_fixture.rs"]
mod shell_fixture;
#[path = "support/shell_run.rs"]
mod shell_run;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use install_stubs::{install_stubs, sha256_hex};
use shell_exec::write_exec;
use shell_fixture::Work;
use shell_run::{both, repo_root};

/// The release under test: the crate version, because the real binary
/// reports it and the bootstrap insists the two match.
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// An older release that the test installs first.
const OLD_VERSION: &str = "0.16.0";
/// A release whose notes are for another version.
const OTHER_VERSION: &str = "9.9.9";
const ASSET: &str = concat!(
    "playbook-",
    env!("CARGO_PKG_VERSION"),
    "-x86_64-unknown-linux-musl"
);
const NOTES_FILE: &str = "release-notes.json";
const BREAKING: &str = "The old flag is gone";
const FULL_NOTES: &str = concat!(
    "Full notes: https://github.com/amplifiedengineer/playbook/releases/tag/v",
    env!("CARGO_PKG_VERSION")
);
const UPGRADE_LINE: &str = concat!(
    "playbook updated from 0.16.0 to ",
    env!("CARGO_PKG_VERSION"),
    "."
);

/// The notes file of release `version`, with one breaking change when
/// `breaking` is set and no section otherwise.
fn notes(version: &str, breaking: Option<&str>) -> String {
    let sections = match breaking {
        Some(text) => format!(
            r#"[{{"name":"breaking","title":"Breaking changes","items":[{{"type":"feat","scope":null,"text":"{text}","pr":null,"breaking":true}}]}}]"#
        ),
        None => "[]".to_string(),
    };
    format!(
        r#"{{"format":1,"component":"playbook","version":"{version}","tag":"v{version}","previous":"{OLD_VERSION}","previous_tag":null,"date":"2026-10-16","sections":{sections}}}"#
    )
}

struct Sandbox {
    work: Work,
    stubs: PathBuf,
    home: PathBuf,
    bin_dir: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let work = Work::new(&format!("install-notes-{tag}"));
        let stubs = work.dir("stubs");
        let home = work.dir("home");
        let bin_dir = home.join("bin");
        install_stubs(&stubs);
        Self {
            work,
            stubs,
            home,
            bin_dir,
        }
    }

    /// Puts an installed playbook in the bin dir that answers `--version`
    /// with `reply`.
    fn with_installed(self, reply: &str) -> Self {
        write_exec(
            &self.bin_dir.join("playbook"),
            &format!("#!/usr/bin/env bash\necho \"{reply}\"\n"),
        );
        self
    }

    /// Installs the real binary as release `VERSION` with `--no-init
    /// --no-migrate`, serving `notes` as release-notes.json when it is set,
    /// listed in SHA256SUMS with the hash of `notes_hash_of`. Returns whether
    /// the install succeeded, then stdout and stderr.
    fn install(&self, notes: Option<&str>, notes_hash_of: &str) -> (bool, String) {
        let asset = PathBuf::from(env!("CARGO_BIN_EXE_playbook"));
        let mut sums = format!(
            "{}  {ASSET}\n",
            sha256_hex(&fs::read(&asset).expect("binary"))
        );
        sums.push_str(&format!(
            "{}  {NOTES_FILE}\n",
            sha256_hex(notes_hash_of.as_bytes())
        ));
        let mut path = vec![self.stubs.clone()];
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let mut command = Command::new("bash");
        command
            .arg(repo_root().join("install.sh"))
            .args(["--no-init", "--no-migrate"])
            .current_dir(&self.work.0)
            .stdin(Stdio::null());
        for (key, _) in std::env::vars_os() {
            let key_text = key.to_string_lossy();
            if ["PLAYBOOK_", "CLAUDE_", "XDG_"]
                .iter()
                .any(|prefix| key_text.starts_with(prefix))
                || key_text == "CI"
            {
                command.env_remove(&key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("CLAUDE_HOME", self.home.join(".claude"))
            .env("PLAYBOOK_BIN_DIR", &self.bin_dir)
            .env(
                "PATH",
                std::env::join_paths(path).expect("PATH should join"),
            )
            .env("SHELL", "/bin/bash")
            .env("STUB_BODY", format!("{{\"tag_name\": \"v{VERSION}\"}}"))
            .env("STUB_ASSET_FILE", &asset)
            .env("STUB_SUMS_BODY", sums);
        if let Some(notes) = notes {
            command.env("STUB_NOTES_BODY", notes);
        }
        let out = command.output().expect("bash should spawn");
        let text = both(&out);
        if out.status.success() {
            assert!(
                text.contains(&format!(
                    "binary: changed - playbook {VERSION} installed at"
                )),
                "install did not reach the binary step: {text}"
            );
        }
        (out.status.success(), text)
    }
}

#[test]
fn an_upgrade_prints_the_line_and_the_breaking_changes_of_the_notes() {
    // Arrange
    let sandbox = Sandbox::new("upgrade").with_installed(&format!("playbook {OLD_VERSION}"));
    let body = notes(VERSION, Some(BREAKING));

    // Act
    let (ok, out) = sandbox.install(Some(&body), &body);

    // Assert
    assert!(ok, "{out}");
    assert!(
        out.contains(&format!(
            "{UPGRADE_LINE}\nBreaking changes in playbook {VERSION}:\n  - {BREAKING}\n{FULL_NOTES}\n"
        )),
        "{out}"
    );
}

#[test]
fn a_release_without_notes_prints_the_line_and_the_link() {
    // Arrange
    let sandbox = Sandbox::new("missing").with_installed(&format!("playbook {OLD_VERSION}"));
    let body = notes(VERSION, Some(BREAKING));

    // Act
    let (ok, out) = sandbox.install(None, &body);

    // Assert
    assert!(ok, "{out}");
    assert!(
        out.contains(&format!("{UPGRADE_LINE}\n{FULL_NOTES}\n")),
        "{out}"
    );
    assert!(!out.contains("Breaking changes"), "{out}");
}

#[test]
fn notes_that_do_not_match_their_checksum_are_not_read() {
    // Arrange
    let sandbox = Sandbox::new("mismatch").with_installed(&format!("playbook {OLD_VERSION}"));
    let body = notes(VERSION, Some(BREAKING));

    // Act
    let (ok, out) = sandbox.install(Some(&body), "other bytes");

    // Assert
    assert!(ok, "{out}");
    assert!(out.contains(FULL_NOTES), "{out}");
    assert!(!out.contains("Breaking changes"), "{out}");
    assert!(out.contains("the release notes were not shown"), "{out}");
}

#[test]
fn notes_for_another_release_print_only_the_link_and_no_error() {
    // Arrange
    let sandbox = Sandbox::new("other").with_installed(&format!("playbook {OLD_VERSION}"));
    let body = notes(OTHER_VERSION, Some(BREAKING));

    // Act
    let (ok, out) = sandbox.install(Some(&body), &body);

    // Assert
    assert!(ok, "{out}");
    assert!(out.contains(FULL_NOTES), "{out}");
    assert!(!out.contains("Breaking changes"), "{out}");
    assert!(out.contains(&format!("is for {OTHER_VERSION}")), "{out}");
}

#[test]
fn notes_that_do_not_parse_print_the_link_and_no_error() {
    // Arrange
    let sandbox = Sandbox::new("unparsable").with_installed(&format!("playbook {OLD_VERSION}"));
    let body = "not json";

    // Act
    let (ok, out) = sandbox.install(Some(body), body);

    // Assert
    assert!(ok, "{out}");
    assert!(out.contains(FULL_NOTES), "{out}");
    assert!(out.contains("the release notes were not shown"), "{out}");
}

#[test]
fn a_fresh_install_a_reinstall_a_downgrade_and_an_unreadable_version_print_no_line() {
    let installed = [
        ("fresh", None),
        ("same", Some(format!("playbook {VERSION}"))),
        ("downgrade", Some("playbook 99.0.0".to_string())),
        ("unreadable", Some("error: broken!".to_string())),
    ];
    for (tag, reply) in installed {
        // Arrange
        let mut sandbox = Sandbox::new(tag);
        if let Some(reply) = reply {
            sandbox = sandbox.with_installed(&reply);
        }
        let body = notes(VERSION, Some(BREAKING));

        // Act
        let (ok, out) = sandbox.install(Some(&body), &body);

        // Assert
        assert!(ok, "{tag}: {out}");
        assert!(!out.contains("playbook updated"), "{tag}: {out}");
        assert!(!out.contains(FULL_NOTES), "{tag}: {out}");
    }
}
