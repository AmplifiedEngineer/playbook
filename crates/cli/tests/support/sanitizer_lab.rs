// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! A scratch git repository, stub `gh` and `rtk` programs, and a way to run
//! the `commit-message-sanitizer` hook against them, shared by the tests of
//! its PreToolUse rewrite and its PostToolUse backstop.

use super::auto_env::{hook_command, scratch, Scratch};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub(crate) const HOOK: &str = "commit-message-sanitizer";
pub(crate) const COAUTHOR: &str = "Co-Authored-By: Claude <noreply@anthropic.com>";
pub(crate) struct Lab {
    pub scratch: Scratch,
    pub repo: PathBuf,
    pub bin: PathBuf,
}

impl Lab {
    pub(crate) fn new(tag: &str) -> Lab {
        let scratch = scratch(tag);
        let repo = scratch.cwd.join("repo");
        let bin = scratch.cwd.join("bin");
        fs::create_dir_all(&repo).expect("repo dir");
        fs::create_dir_all(&bin).expect("bin dir");
        let lab = Lab { scratch, repo, bin };
        lab.write_stub("rtk", "#!/bin/sh\nexec \"$@\"\n");
        lab.write_stub(
            "gh",
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> \"$(dirname \"$0\")/gh.args\"\nwhile [ $# -gt 0 ]; do case \"$1\" in --body-file) cat \"$2\" >> \"$(dirname \"$0\")/gh.body\";; esac; shift; done\n",
        );
        lab.git(&["init", "-q", "-b", "main"]);
        lab.git(&["config", "user.name", "Test"]);
        lab.git(&["config", "user.email", "test@example.com"]);
        lab.git(&["config", "commit.gpgsign", "false"]);
        lab.git(&["config", "core.hooksPath", "/dev/null"]);
        lab.git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        lab
    }

    pub(crate) fn write_global_config(&self, json: &str) {
        let dir = self
            .scratch
            .home
            .join(".config")
            .join("ae")
            .join("playbook");
        fs::create_dir_all(&dir).expect("config dir");
        fs::write(dir.join("config.json"), json).expect("config file");
    }

    pub(crate) fn write_stub(&self, name: &str, body: &str) {
        let path = self.bin.join(name);
        fs::write(&path, body).expect("stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    pub(crate) fn base(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.repo)
            .env("HOME", &self.scratch.home)
            .env("PATH", self.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env("GIT_EDITOR", "true");
        command
    }

    pub(crate) fn git(&self, args: &[&str]) -> String {
        let out = self.base("git").args(args).output().expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub(crate) fn head(&self) -> String {
        self.git(&["log", "-1", "--format=%B"])
    }

    pub(crate) fn payload(&self, event: &str, command: &str, stdout: &str) -> String {
        json!({
            "hook_event_name": event,
            "tool_name": "Bash",
            "session_id": "lab-session",
            "cwd": self.repo,
            "tool_input": { "command": command, "description": "d", "timeout": 5000 },
            "tool_response": { "stdout": stdout, "stderr": "" },
        })
        .to_string()
    }

    pub(crate) fn run_hook(&self, payload: &str) -> String {
        let mut child = hook_command(&self.scratch, HOOK)
            .current_dir(&self.repo)
            .env("PATH", self.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("playbook spawns");
        child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(payload.as_bytes())
            .expect("stdin accepts the payload");
        let out = child.wait_with_output().expect("playbook exits");
        assert_eq!(out.status.code(), Some(0), "{payload}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The PreToolUse output for `command`.
    pub(crate) fn hook(&self, command: &str) -> String {
        self.run_hook(&self.payload("PreToolUse", command, ""))
    }

    fn path(&self) -> String {
        format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    pub(crate) fn run(&self, command: &str) -> (bool, String) {
        let out = self
            .base("bash")
            .args(["-c", command])
            .output()
            .expect("bash runs");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    }
}

pub(crate) fn assert_no_attribution(message: &str) {
    for needle in ["Claude", "claude.ai", "anthropic", "Generated with"] {
        assert!(
            !message.contains(needle),
            "{needle} survived in: {message:?}"
        );
    }
}

pub(crate) fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, text).expect("file");
    path
}

pub(crate) fn write_executable(dir: &Path, name: &str, text: &str) {
    let path = write(dir, name, text);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}

/// `text` as one single-quoted shell word.
pub(crate) fn sh(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}
