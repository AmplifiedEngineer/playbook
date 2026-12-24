# ADR-0066 Execution Blueprint

- **Parent ADR:** [docs/adr/0066-config-root-under-home-ae.md](0066-config-root-under-home-ae.md)

## System Snapshot

- `crates/common/src/paths.rs:20`: `playbook_root_from` returns `home.join(".config").join("ae").join("playbook")`. `legacy_root_from` (line 27) returns `~/.config/playbook`. Every other path, including the telemetry root (`crates/telemetry/src/config.rs:101`), comes from `playbook_root_from`.
- `crates/cli/src/init/root_move.rs`: `move_root` (line 43) renames `~/.config/playbook` to the root, then `link_old_to_new` (line 84) leaves a symlink. `RootMove` has `Moved`, `NothingToDo` and `Conflict`. The lock folder `root-move.lock` sits in the root's parent. When the symlink fails after the rename, the next run sees no old folder and returns `NothingToDo`.
- `crates/cli/src/main.rs:163`: `real_main` calls `move_root` first inside `if let Ok(...)`, so an `Err` prints nothing. The conflict line names the fixed paths `~/.config/playbook` and `~/.config/ae/playbook`.
- `crates/cli/src/uninstall/mod.rs:147`: `remove_root_symlink` removes `legacy_root_from(home)` only when it is a symlink to the root.
- `crates/cli/src/init/statusline.rs:13`: `playbook_statusline_path` uses `legacy_root_from` for the v0.45.0 `statusline.sh`. It keeps that meaning.
- `crates/common/src/atomic.rs:119`: `ensure_private_dir` creates a folder with mode 0700.
- Path text: 155 files outside `docs/adr` name `.config/ae` or `join("ae")`. By area: `crates/cli/tests` 72, `crates/cli/src` 35, `docs` 24, `crates/telemetry/src` 7, `plugins/playbook/commands` 6, `plugins/playbook/skills` 3, `crates/telemetry/tests` 2, `crates/common/src` 2, and one each in `seed`, `plugins/playbook/agents`, `crates/pbsync/tests` and `crates/data/src`.
- `crates/cli/tests/memory_paths_in_docs.rs` checks that `plugins`, `seed`, `docs`, `README.md` and `CONTRIBUTING.md` name the real memory graph path. Code and shipped text therefore change in one commit.
- `crates/telemetry/src/migrate.rs:26`: `legacy_paths` names two older usage database files as fixed text under `.config/ae/playbook`. Those files sit inside the current root.
- `crates/cli/tests/uninstall.rs:21`: a scratch-home helper with `Drop` cleanup that the uninstall tests share.

## Work Units

### WU-0: Root path and path text

- Requires: nothing
- Goal: the root is `~/.ae/playbook`, the legacy roots have names, and every shipped path names the new root. The existing move still runs, now from `~/.config/playbook` to `~/.ae/playbook`.
- Files:
  - `crates/common/src/paths.rs` | modify | `playbook_root_from` returns `home/.ae/playbook`; add `ae_config_root_from` (`home/.config/ae/playbook`) and `legacy_roots_from` (both legacy roots, `ae_config_root_from` first); name the folder parts as constants; update the doc comments and unit tests.
  - `crates/telemetry/src/migrate.rs` | modify | `legacy_paths` builds its two entries from `crate::config::root(home)` instead of fixed text.
  - Every other file `git grep -l -E '\.config/ae|join\("ae"\)' -- . ':!docs/adr'` lists | modify | replace `.config/ae/playbook` with `.ae/playbook` and the `.join(".config").join("ae")` chains with `.join(".ae")`.
- Allow-list: after the replace, only these files may still name `.config/ae`, because they describe a legacy root on purpose: `crates/common/src/paths.rs`, `crates/cli/src/init/root_move.rs`, `crates/cli/src/uninstall/mod.rs`, `crates/cli/src/main.rs` and `crates/cli/tests/uninstall.rs`.
- Verification:
  - `cargo test -p playbook-common paths`
  - `cargo test --workspace`
  - `git grep -l -E '\.config/ae|join\("ae"\)' -- . ':!docs/adr' ':!crates/common/src/paths.rs' ':!crates/cli/src/init/root_move.rs' ':!crates/cli/src/uninstall/mod.rs' ':!crates/cli/src/main.rs' ':!crates/cli/tests/uninstall.rs'` prints nothing.
- Tests (TDD):
  - RED: `playbook_root_from(Path::new("/h"))` equals `/h/.ae/playbook`; `legacy_roots_from(Path::new("/h"))` equals `["/h/.config/ae/playbook", "/h/.config/playbook"]`; the first two entries of `legacy_paths(Path::new("/h"))` equal exactly `["/h/.ae/playbook/usage.db", "/h/.ae/playbook/usage/usage.db"]`. The entries after them are the XDG state files this WU does not touch.
  - GREEN: change `paths.rs` and `legacy_paths`, then run the text replace and fix each test the replace does not cover.
- Done When:
  - [ ] `cargo test --workspace` passes.
  - [ ] The `git grep` above prints nothing.

### WU-1: Move from either legacy root

- Requires: WU-0
- Goal: `move_root` moves the legacy root that is a real folder to `~/.ae/playbook`, per ADR 0066 decisions 3 and 4, and `main` reports every outcome that needs the user.
- Files:
  - `crates/cli/src/init/root_move.rs` | modify | pick the source from `legacy_roots_from` with an `is_dir` check after the symlink check; detect two real folders; put a symlink at the moved path, and repoint a legacy symlink only when its target, resolved against the symlink's parent folder, is the moved folder; create no symlink at a legacy path that did not exist before the move; when a symlink call fails, remove the symlinks this run created, then rename the folder back; release the lock on every path out; report a foreign symlink as `RootMove::ForeignLink { link }`; keep the lock in `~/.ae` and create `~/.ae` through `ensure_private_dir`; `Conflict` and the foreign-symlink outcome carry their paths; the rename and symlink calls go through a small trait so tests can make either fail; unit tests in the same file.
  - `crates/cli/src/main.rs` | modify | print the conflict and foreign-symlink lines from the outcome's paths, and print an `Err` from `move_root` to stderr. The command goes on in every case. `real_main` calls `move_root` before it reads the arguments (`main.rs:161-168`), so `--version` runs the move.
  - `crates/cli/tests/root_move_cli.rs` | create | the binary-level scenarios below.
- Verification:
  - `cargo test -p playbook root_move`
  - `cargo test -p playbook --test root_move_cli`
  - `cargo clippy --workspace --all-targets -- -D warnings`
- Tests (Gherkin, each scenario on its own scratch `HOME`):
  - Scenario Outline: move and rerun. Given `<layout>`, when `move_root` runs, then it returns `Moved`, `~/.ae/playbook/data/memory.db` holds the bytes written before, and each path in `<links>` is a symlink whose `read_link` is `~/.ae/playbook`, and `<absent>` does not exist. When `move_root` runs a second time, then it returns `NothingToDo` and every symlink target is unchanged.
    - Examples:
      - layout "real folder at `~/.config/playbook`" (v0.45.0), links `~/.config/playbook`, absent `~/.config/ae`.
      - layout "real folder at `~/.config/ae/playbook` and a symlink at `~/.config/playbook` to it" (unreleased main), links `~/.config/ae/playbook` and `~/.config/playbook`, absent none.
      - layout "real folder at `~/.config/ae/playbook` and a relative symlink `ae/playbook` at `~/.config/playbook`", links `~/.config/ae/playbook` and `~/.config/playbook`, absent none.
      - layout "real folder at `~/.config/ae/playbook` only", links `~/.config/ae/playbook`, absent `~/.config/playbook`.
  - Scenario: two real legacy folders. Given real folders at `~/.config/playbook` and `~/.config/ae/playbook`, when `move_root` runs, then it returns `Conflict` with both paths, both stay real folders and `~/.ae/playbook` does not exist.
  - Scenario: legacy folder and new root. Given a real folder at `~/.config/playbook` and a folder at `~/.ae/playbook`, when `move_root` runs, then it returns `Conflict` with both paths and both folders keep their files.
  - Scenario: fresh install. Given no legacy root, when `move_root` runs, then it returns `NothingToDo` and `~/.ae` does not exist.
  - Scenario: legacy root is a file. Given a regular file at `~/.config/playbook`, when `move_root` runs, then it returns `NothingToDo`, the file is unchanged and `~/.ae/playbook` does not exist.
  - Scenario: foreign symlink stays. Given a real folder at `~/.config/ae/playbook` and a symlink at `~/.config/playbook` to `<home>/dotfiles/playbook`, when `move_root` runs, then it returns `Moved` and `~/.config/playbook` still points to `<home>/dotfiles/playbook`.
  - Scenario: foreign symlink and no real folder. Given a real folder at `<home>/dotfiles/playbook`, a symlink to it at `~/.config/playbook` and no other legacy root, when `move_root` runs, then it returns `RootMove::ForeignLink { link }` with `link` equal to `~/.config/playbook`, and `~/.ae/playbook` does not exist.
  - Scenario: no warning after a move. Given a real folder at `~/.config/ae/playbook` and a symlink at `~/.config/playbook` to `<home>/dotfiles/playbook`, when `move_root` runs twice, then the first run returns `Moved` and the second returns `NothingToDo`, not `ForeignLink`.
  - Scenario: lock held. Given a real folder at `~/.config/playbook` and a fresh `~/.ae/root-move.lock` folder, when `move_root` runs, then it returns `NothingToDo`, `~/.config/playbook` is still a real folder and `~/.ae/playbook` does not exist.
  - Scenario: symlink fails. Given a real folder at `~/.config/playbook` and a symlink call that returns an error, when `move_root` runs, then it returns `Err`, `~/.config/playbook` is a real folder with its files, `~/.ae/playbook` does not exist and `~/.ae/root-move.lock` does not exist.
  - Scenario: second symlink fails. Given a real folder at `~/.config/ae/playbook`, a symlink to it at `~/.config/playbook`, and a symlink call that succeeds once and then returns an error, when `move_root` runs, then it returns `Err`, `~/.config/ae/playbook` is a real folder with its files, `~/.config/playbook` still points to it, `~/.ae/playbook` does not exist and `~/.ae/root-move.lock` does not exist.
  - Scenario: rename fails. Given a real folder at `~/.config/playbook` and a rename call that returns an error, when `move_root` runs, then it returns `Err`, the folder stays in place and `~/.ae/root-move.lock` does not exist.
  - Scenario: private parent, a `#[cfg(unix)]` test. Given a real folder at `~/.config/playbook`, when `move_root` runs, then `~/.ae` has mode 0700.
  - Scenario: binary moves on first run (`root_move_cli.rs`). Given a scratch `HOME` with the unreleased main layout, when `playbook --version` runs twice, then both runs exit 0 and both legacy paths are symlinks to `<HOME>/.ae/playbook`.
  - Scenario: binary prints a move error (`root_move_cli.rs`). Given a scratch `HOME` with a real folder at `~/.config/playbook` and a regular file at `~/.ae`, when `playbook --version` runs, then it exits 0, stderr contains the full path `<HOME>/.ae`, and `~/.config/playbook` is still a real folder.
- Done When:
  - [ ] Every scenario above passes.

### WU-2: Uninstall removes every legacy symlink

- Requires: WU-1
- Goal: uninstall removes each legacy root that is a symlink to `~/.ae/playbook`, leaves real folders and foreign symlinks, and removes `~/.ae` only when nothing else is in it.
- Files:
  - `crates/cli/src/uninstall/mod.rs` | modify | `remove_root_symlink` walks `legacy_roots_from`; remove `~/.ae` when it is empty after the root goes.
  - `crates/cli/tests/uninstall.rs` | modify | scenarios below, on the existing scratch-home helper.
- Verification:
  - `cargo test -p playbook --test uninstall`
- Tests (Gherkin, each scenario on its own scratch `HOME`):
  - Scenario: only playbook in `~/.ae`. Given `~/.ae/playbook`, symlinks to it at both legacy roots, and a folder `~/.config/ae/automata`, when uninstall runs, then `~/.ae`, `~/.config/ae/playbook` and `~/.config/playbook` are gone and `~/.config/ae/automata` still exists.
  - Scenario: shared parent stays. Given `~/.ae/other` next to `~/.ae/playbook`, when uninstall runs, then `~/.ae/playbook` is gone and `~/.ae/other` still exists.
  - Scenario: real legacy folder stays. Given `~/.ae/playbook` and a real folder at `~/.config/playbook` with `data/memory.db`, when uninstall runs, then `~/.config/playbook/data/memory.db` still exists.
  - Scenario: foreign symlink stays. Given `~/.ae/playbook` and a symlink at `~/.config/playbook` to `<home>/dotfiles/playbook`, when uninstall runs, then that symlink still exists with the same target.
  - Scenario: dry run. Given `~/.ae/playbook`, symlinks to it at `~/.config/ae/playbook` and `~/.config/playbook`, and a folder `~/.config/ae/automata`, when uninstall runs with `--dry-run`, then every path still exists and the report lists `~/.ae/playbook` and both legacy symlinks.
- Done When:
  - [ ] The five scenarios pass.

## Ordering

| WU | Requires | Parallel group |
|---|---|---|
| WU-0 | none | none |
| WU-1 | WU-0 | none |
| WU-2 | WU-1 | none |

## Parallel Groups

- Sequential: WU-0, then WU-1, then WU-2. Each one builds on the paths or the layout the one before it leaves.

## Segments

- Segment 1: WU-0 and WU-1 in one PR. A machine on the unreleased main layout that ran WU-0 alone would get an empty `~/.ae/playbook`, because the move from `~/.config/ae/playbook` arrives in WU-1. Landing them together keeps `main` free of that state. Most of the diff is the mechanical path text, and the PR body points reviewers at `paths.rs`, `root_move.rs` and `main.rs`.
- Segment 2: WU-2 in its own PR.
- The 0.46.0 release waits for both segments.

## Dependency Graph

```mermaid
graph TD
    WU0[WU-0 root path and path text] --> WU1[WU-1 move from either legacy root]
    WU1 --> WU2[WU-2 uninstall removes legacy symlinks]
```

## Confidence + open items

- Confidence: HIGH. One function builds the root, and the move already exists for one legacy root.
- Open items (verify downstream):
  - Before committing WU-0, `/playbook:implement` reads each replaced line in `crates/telemetry/src/migrate.rs` and `crates/cli/src/init/migrate.rs` and keeps any line that names a pre-0.25 or v0.45.0 location on purpose.
  - The conflict and foreign-symlink lines print on every invocation until the user fixes the folders, as the ADR 0063 conflict line does today. `/playbook:implement` keeps that behavior and does not add a marker file.
  - The policy guard does not match paths through a legacy symlink (`crates/cli/src/hooks/policy_guard.rs:358`, `:378`, `:689`). That gap exists on `main` today. It needs its own issue and PR after this ADR lands.
  - The telemetry repo marker (`crates/cli/src/usage_host.rs:37`) matches only the current root. A cwd under a legacy root falls back to the git remote (`crates/telemetry/src/repo.rs:62`). This ADR leaves it as it is.
  - After Segment 2 merges, rerun `gh workflow run release.yml -f bump=minor -f dry_run=true` before the real 0.46.0 release, `/playbook:implement` watch.
