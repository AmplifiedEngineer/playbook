# ADR-0066 Quality Report

- **Parent ADR:** [0066-config-root-under-home-ae.md](0066-config-root-under-home-ae.md)
- **Blueprint:** [0066-config-root-under-home-ae-blueprint.md](0066-config-root-under-home-ae-blueprint.md)

## Gate checklist

| Phase | Verdict | Round |
|---|---|---|
| fact-check | PASS | 5, inline |
| adversarial | PASS | 5 |
| test-review | PASS | 5 |

The gate check exited 0 against the final record and blueprint.

## What the gate changed

Round 1 of the inline fact-check corrected four line citations and found the real `repos_marker` implementations in `crates/cli/src/usage_host.rs` and `crates/telemetry/src/standalone.rs`.

Round 1 of the adversarial review returned FAIL. Decision 3 now repoints a legacy symlink only when it named the moved folder, creates no symlink at a path that did not exist, and rolls the rename back when a symlink call fails. Decision 4 now warns about a foreign symlink when the new root would start empty, and `main.rs` prints a move error instead of dropping it. WU-1 checks that a legacy root is a folder. WU-3 (policy guard and telemetry marker) left this blueprint. The review kept Segment 1 whole, because the path change alone would give a machine on the unreleased `main` layout an empty `~/.ae/playbook`.

Round 1 of the test review returned FAIL. The blueprint added a real-legacy-folder scenario and an empty-parent scenario to uninstall, a lock scenario with a real folder, a Scenario Outline for the layouts and the second run, failure injection through a small trait with lock release checks, and binary-level tests in `crates/cli/tests/root_move_cli.rs`.

Rounds 2 to 5 closed warnings. A failed symlink call now removes the symlinks the run created. A relative symlink resolves against its parent before the move compares it. The foreign-symlink outcome is `RootMove::ForeignLink { link }`. The warning fires only when `~/.ae/playbook` does not exist, so a run after a move stays quiet.

## Advisory items kept for implementation

1. The policy guard does not match paths through a legacy symlink (`crates/cli/src/hooks/policy_guard.rs:358`, `:378`, `:689`). The gap exists on `main` today and needs its own issue and PR.
2. The telemetry repo marker matches only the current root. A cwd under a legacy root falls back to the git remote.
3. The conflict and foreign-symlink lines print on every invocation until the user fixes the folders.
4. After Segment 2 merges, rerun the release dry run before the 0.46.0 release.

After the gate, on 2026-12-24, decision 1 gained the fallback to a real legacy root. The shipped `playbook_root_from` has it, and the first text left it out.
