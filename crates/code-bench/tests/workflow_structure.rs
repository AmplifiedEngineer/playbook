// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Structure of the scheduled workflow, read line by line. The file has a
//! fixed layout (two-space indent per level, one step per `- ` at six spaces),
//! and zizmor lints the same file in CI, so no YAML parser is needed here.

use std::path::{Path, PathBuf};

const ALWAYS: &str = "if: always()";
const UPLOAD_ACTION: &str = "actions/upload-artifact@";
const GATE_COMMAND: &str = "code-bench gate";
const STEP_START: &str = "      - ";
const SHA_LEN: usize = 40;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(file: &str) -> Vec<String> {
    let path = root().join(".github/workflows").join(file);
    std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn bench() -> Vec<String> {
    load("code-bench.yml")
}

/// The lines of each step of the bench job, one block per step.
fn steps(lines: &[String]) -> Vec<Vec<&str>> {
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut in_steps = false;
    for line in lines {
        if line == "    steps:" {
            in_steps = true;
            continue;
        }
        if !in_steps {
            continue;
        }
        if line.starts_with(STEP_START) {
            blocks.push(Vec::new());
        }
        if let Some(block) = blocks.last_mut() {
            block.push(line.as_str());
        }
    }
    blocks
}

fn mentions(block: &[&str], text: &str) -> bool {
    block.iter().any(|l| l.contains(text))
}

/// The lines directly under a top-level or job-level `header:` line, down to
/// the first line indented no deeper than the header.
fn children<'a>(lines: &'a [String], header: &str) -> Vec<&'a str> {
    let depth = header.len() - header.trim_start().len();
    let start = lines.iter().position(|l| l == header).unwrap();
    lines[start + 1..]
        .iter()
        .take_while(|l| l.trim().is_empty() || l.len() - l.trim_start().len() > depth)
        .map(String::as_str)
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn events(lines: &[String]) -> Vec<&str> {
    let mut events: Vec<&str> = children(lines, "on:")
        .into_iter()
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .map(|l| l.trim().trim_end_matches(':'))
        .collect();
    events.sort_unstable();
    events
}

fn assert_timeout_and_least_privilege(lines: &[String], file: &str) {
    let timeout = lines
        .iter()
        .find_map(|l| l.strip_prefix("    timeout-minutes: "))
        .unwrap_or_else(|| panic!("{file} has no timeout"));
    assert!(timeout.trim().parse::<u32>().is_ok(), "{file}");
    assert!(lines.iter().any(|l| l == "permissions: {}"), "{file}");
    let granted: Vec<&str> = children(lines, "    permissions:")
        .into_iter()
        .map(str::trim)
        .collect();
    assert_eq!(granted, ["contents: read"], "{file}");
}

fn assert_pinned(lines: &[String], file: &str) {
    let uses: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.split_once("uses: ").map(|(_, rest)| rest))
        .filter_map(|rest| rest.split_whitespace().next())
        .collect();
    assert!(!uses.is_empty(), "{file}");
    for step in uses {
        let (_, pin) = step.split_once('@').unwrap();
        assert!(
            pin.len() == SHA_LEN && pin.bytes().all(|b| b.is_ascii_hexdigit()),
            "{file}: {step}"
        );
    }
}

#[test]
fn bench_uploads_its_report_after_the_gate_step_and_always() {
    let lines = bench();
    let steps = steps(&lines);
    let gate = steps
        .iter()
        .position(|s| mentions(s, GATE_COMMAND))
        .expect("a gate step");
    let upload = steps
        .iter()
        .position(|s| mentions(s, UPLOAD_ACTION))
        .expect("an upload step");
    assert!(upload > gate);
    assert!(steps[upload].iter().any(|l| l.trim() == ALWAYS));
}

#[test]
fn bench_gate_step_has_no_if_that_could_skip_it() {
    let lines = bench();
    let steps = steps(&lines);
    let gate = steps
        .iter()
        .find(|s| mentions(s, GATE_COMMAND))
        .expect("a gate step");
    assert!(!gate.iter().any(|l| l.trim_start().starts_with("if:")));
}

#[test]
fn bench_runs_on_schedule_and_dispatch_only() {
    assert_eq!(events(&bench()), ["schedule", "workflow_dispatch"]);
}

#[test]
fn bench_matrix_covers_every_pilot_language() {
    let lines = bench();
    let list = lines
        .iter()
        .find_map(|l| l.trim().strip_prefix("language: ["))
        .expect("a language list")
        .trim_end_matches(']');
    let mut languages: Vec<&str> = list.split(',').map(str::trim).collect();
    languages.sort_unstable();
    let manifest = code_bench::corpus::Manifest::bundled().unwrap();
    let mut pilot: Vec<&str> = manifest
        .tier(code_bench::corpus::Tier::Pilot)
        .map(|r| r.language.as_str())
        .collect();
    pilot.sort_unstable();
    pilot.dedup();
    assert_eq!(languages, pilot);
}

#[test]
fn bench_job_has_a_timeout_and_least_privilege() {
    assert_timeout_and_least_privilege(&bench(), "code-bench.yml");
}

#[test]
fn bench_actions_are_pinned_by_sha() {
    assert_pinned(&bench(), "code-bench.yml");
}

/// (workflow file, command of its own pass or fail step, its own switch)
const GATED: [(&str, &str, &str); 3] = [
    ("code-fuzz.yml", "fuzz run", "CODE_FUZZ_ENABLED"),
    (
        "code-mutants.yml",
        "code-bench mutants",
        "CODE_MUTANTS_ENABLED",
    ),
    ("code-e2e.yml", "code-bench e2e", "CODE_E2E_ENABLED"),
];
const NIGHTLY: &str = "nightly";

#[test]
fn each_gated_workflow_uploads_after_its_own_pass_or_fail_step() {
    for (file, command, _) in GATED {
        let lines = load(file);
        let steps = steps(&lines);
        let check = steps
            .iter()
            .position(|s| mentions(s, command))
            .unwrap_or_else(|| panic!("{file} has no step running {command}"));
        let upload = steps
            .iter()
            .position(|s| mentions(s, UPLOAD_ACTION))
            .unwrap_or_else(|| panic!("{file} has no upload step"));
        assert!(upload > check, "{file}");
        assert!(steps[upload].iter().any(|l| l.trim() == ALWAYS), "{file}");
        assert!(
            !steps[check]
                .iter()
                .any(|l| l.trim_start().starts_with("if:")),
            "{file}"
        );
    }
}

#[test]
fn gated_workflows_run_on_schedule_and_dispatch_only_behind_their_own_switch() {
    for (file, _, switch) in GATED {
        let lines = load(file);
        assert_eq!(events(&lines), ["schedule", "workflow_dispatch"], "{file}");
        let gate = format!("    if: vars.{switch} == 'true'");
        assert!(lines.contains(&gate), "{file}");
    }
}

#[test]
fn gated_jobs_have_a_timeout_and_least_privilege() {
    for (file, _, _) in GATED {
        assert_timeout_and_least_privilege(&load(file), file);
    }
}

#[test]
fn gated_actions_are_pinned_by_sha() {
    for (file, _, _) in GATED {
        assert_pinned(&load(file), file);
    }
}

#[test]
fn only_the_fuzz_workflow_uses_nightly_rust() {
    for file in [
        "code-bench.yml",
        "code-mutants.yml",
        "code-fuzz.yml",
        "code-e2e.yml",
    ] {
        let uses_nightly = load(file)
            .iter()
            .filter(|l| !l.trim_start().starts_with('#'))
            .any(|l| l.to_lowercase().contains(NIGHTLY));
        assert_eq!(uses_nightly, file == "code-fuzz.yml", "{file}");
    }
}

#[test]
fn fuzz_matrix_lists_every_fuzz_target() {
    let lines = load("code-fuzz.yml");
    let list = lines
        .iter()
        .find_map(|l| l.trim().strip_prefix("target: ["))
        .expect("a target list")
        .trim_end_matches(']');
    let mut listed: Vec<&str> = list.split(',').map(str::trim).collect();
    listed.sort_unstable();
    let dir = root().join("crates/code/fuzz/fuzz_targets");
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            path.file_stem().unwrap().to_string_lossy().into_owned()
        })
        .collect();
    files.sort_unstable();
    assert_eq!(listed, files);
}

const KEY_NAME: &str = "ANTHROPIC_API_KEY";
const CLIENT_INSTALL: &str = "npm ci --prefix";

#[test]
fn e2e_key_is_visible_to_the_evaluation_step_only() {
    let lines = load("code-e2e.yml");
    let steps = steps(&lines);
    let holders: Vec<usize> = (0..steps.len())
        .filter(|&i| mentions(&steps[i], KEY_NAME))
        .collect();
    let run = steps
        .iter()
        .position(|s| mentions(s, "code-bench e2e"))
        .unwrap();
    assert_eq!(holders, [run]);
    let secrets = lines.iter().filter(|l| l.contains("secrets.")).count();
    assert_eq!(secrets, 1);
}

#[test]
fn e2e_installs_the_client_from_its_lockfile_before_the_run() {
    let lines = load("code-e2e.yml");
    let steps = steps(&lines);
    let install = steps
        .iter()
        .position(|s| mentions(s, CLIENT_INSTALL))
        .expect("an install step");
    let run = steps
        .iter()
        .position(|s| mentions(s, "code-bench e2e"))
        .unwrap();
    assert!(install < run);
    let dir = root().join(".github/e2e-client");
    assert!(dir.join("package-lock.json").is_file());
    let manifest = std::fs::read_to_string(dir.join("package.json")).unwrap();
    assert!(manifest.contains("\"@anthropic-ai/claude-code\": \"2."));
}

const CI: &str = "ci.yml";
const PR_GATE: &str = "pr-gate";
const NON_LINUX: [&str; 2] = ["macos", "windows"];
const JOB_START: &str = "  ";

/// Each job under `jobs:` with its lines, in file order. A job header is a
/// two-space indented `name:` line, and comment lines are dropped.
fn jobs(lines: &[String]) -> Vec<(String, Vec<&str>)> {
    let mut jobs: Vec<(String, Vec<&str>)> = Vec::new();
    let mut in_jobs = false;
    for line in lines {
        if line == "jobs:" {
            in_jobs = true;
            continue;
        }
        if !in_jobs || line.trim_start().starts_with('#') {
            continue;
        }
        let is_header = line.starts_with(JOB_START)
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim().is_empty();
        if is_header {
            jobs.push((line.trim().trim_end_matches(':').to_string(), Vec::new()));
        } else if let Some((_, body)) = jobs.last_mut() {
            body.push(line.as_str());
        }
    }
    jobs
}

/// The names in the `needs` of one job, in the inline or the list form.
fn needs(body: &[&str]) -> Vec<String> {
    let Some(at) = body.iter().position(|l| l.starts_with("    needs:")) else {
        return Vec::new();
    };
    let value = body[at].trim_start_matches("    needs:").trim();
    if !value.is_empty() {
        return value
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|n| n.trim().to_string())
            .collect();
    }
    body[at + 1..]
        .iter()
        .map_while(|l| l.trim_start().strip_prefix("- "))
        .map(|n| n.trim().to_string())
        .collect()
}

/// The jobs a gate waits for, directly or through another job, that name a
/// macOS or Windows runner or workflow input.
fn non_linux_jobs_behind(lines: &[String], gate: &str) -> Vec<String> {
    let jobs = jobs(lines);
    let mut pending = vec![gate.to_string()];
    let mut seen: Vec<String> = Vec::new();
    let mut found = Vec::new();
    while let Some(name) = pending.pop() {
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        let (_, body) = jobs
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("the workflow has no job {name}"));
        pending.extend(needs(body));
        let text = body.join("\n").to_lowercase();
        if name != gate && NON_LINUX.iter().any(|os| text.contains(os)) {
            found.push(name);
        }
    }
    found.sort_unstable();
    found
}

#[test]
fn pr_gate_waits_for_no_macos_or_windows_job() {
    assert_eq!(
        non_linux_jobs_behind(&load(CI), PR_GATE),
        Vec::<String>::new()
    );
}

#[test]
fn pr_gate_check_finds_a_macos_job_behind_another_job() {
    let fixture: Vec<String> = "jobs:
  unit:
    needs: [mac]
    runs-on: ubuntu-latest
  mac:
    runs-on: macos-latest
  win:
    runs-on: windows-latest
  gate:
    needs:
      - unit
    runs-on: ubuntu-latest"
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(non_linux_jobs_behind(&fixture, "gate"), ["mac"]);
}

#[test]
fn release_gate_waits_for_the_jobs_that_need_other_runners() {
    let lines = load(CI);
    let jobs = jobs(&lines);
    let gate = jobs
        .iter()
        .find(|(n, _)| n == "release-gate")
        .map(|(_, b)| needs(b))
        .expect("a release-gate job");
    for job in [
        "shell-macos",
        "windows-check",
        "windows-smoke",
        "os-test",
        "build",
    ] {
        assert!(gate.iter().any(|n| n == job), "release-gate lacks {job}");
    }
}
