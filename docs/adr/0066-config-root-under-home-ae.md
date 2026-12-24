# ADR-0066: Keep Playbook's Files Under `~/.ae/playbook`

- **Status:** Accepted
- **Date created:** 2026-12-11
- **Date modified:** 2026-12-24
- **Supersedes:** decisions 1 to 4 of [ADR 0063](0063-config-root-under-ae.md), the root path and the move to it. Its decision 5 and its consequences still hold, with `~/.ae/playbook` in place of `~/.config/ae/playbook`.

## Context

ADR 0063 moved the root from `~/.config/playbook` to `~/.config/ae/playbook`. That change merged in #1885 and has not shipped: v0.45.0, the latest release, still uses `~/.config/playbook`. The release that carries #1885 is on hold until this decision lands.

The root holds more than config. It holds the memory facts and `data/memory.db`, per-session `runtime/` state, the `usage/` store and plans. It also holds git worktrees under `repos/<owner>/<repo>/worktrees`. The XDG layout would split these across `~/.config`, `~/.local/share` and `~/.local/state`. Playbook does not follow it: `playbook_root_from` in `crates/common/src/paths.rs:20` returns `home.join(".config").join("ae").join("playbook")` and does not read `XDG_CONFIG_HOME`.

Every other path comes from that one function. The binary lives outside the root, in `~/.local/bin` or the Homebrew link folder (ADR 0065), and hook commands name the binary's folder (ADR 0064). Neither moves with the root.

The path text is wide. On `main`, 155 files name `.config/ae` in 645 lines, ADRs not counted. The largest are `crates/cli/src/hooks/policy_guard.rs` (51 lines), `crates/cli/tests/hooks_session.rs` (39) and `crates/cli/tests/uninstall.rs` (25).

A second `ae` tool already keeps its files next to playbook: `~/.config/ae/automata` exists on the maintainer's machine.

Git stores absolute paths for each worktree, both in the worktree's `.git` file and in the main repo's `.git/worktrees/<name>/gitdir`. A worktree created under the old root breaks if its path stops resolving. The ADR 0063 move keeps such paths working with a symlink at the old root (`crates/cli/src/init/root_move.rs`).

## Decision Drivers

- The maintainer wants the root directly in the home folder, next to `~/.claude`.
- The root is not XDG-compliant today, so leaving `~/.config` drops no supported behavior.
- v0.45.0 users have not migrated yet. If the next release ships the final path, they migrate once.
- Machines that ran `main` after #1885 already have a real folder at `~/.config/ae/playbook` and a symlink at `~/.config/playbook`. The move has to handle them.
- `automata` sits beside playbook, so the `ae` family folder has more than one member.
- Worktree paths, shell rc lines and settings written by older versions name the old roots and must keep resolving.

## Considered Alternatives

### Keep `~/.config/ae/playbook` (effort: S)

- ADR 0063 as merged. Nothing changes.
- Trade-offs: no work, and the path stays under `~/.config`. It goes against the maintainer's choice, and it keeps data and state in a folder that XDG reserves for config.

### `~/.ae/playbook` (effort: M)

- `playbook_root_from` returns `home/.ae/playbook`. The move gains a second legacy source, `~/.config/ae/playbook`. The 155 files change their path text.
- Trade-offs: one function and one migration change, plus a mechanical text change. The path is shorter and sits next to `~/.claude`. `automata` and future `ae` tools get their own sibling folders.

### Flat `~/.ae` (effort: M)

- `playbook_root_from` returns `home/.ae`. Playbook's folders sit directly in it.
- Trade-offs: the shortest path. Playbook would own the whole `~/.ae` name, and `automata` would have no clean place: its files would mix with playbook's `data/`, `memory/` and `repos/`.

### `~/.ae/playbook` with an override variable (effort: L)

- The default is `~/.ae/playbook`. A `PLAYBOOK_HOME` variable, or `XDG_CONFIG_HOME`, moves it.
- Trade-offs: users can choose the folder. Hook commands run through `bash -c` without a rc file (ADR 0064), so a variable set in a shell file does not reach them, and a hook would read a different root than the CLI. No user has asked for an override.

## Decision

1. The root is `~/.ae/playbook`. `playbook_root_from` in `crates/common/src/paths.rs` returns it, and every other path still comes from that one function. Until the move succeeds, it returns the first legacy root that is a real folder. A failed move then does not split the data across two folders.
2. `paths` names two legacy roots, in order: `~/.config/ae/playbook` (unreleased `main` after #1885) and `~/.config/playbook` (v0.45.0 and earlier).
3. The first step of every invocation moves the root. The source is the first legacy root that is a real folder, not a symlink or a file. It moves to `~/.ae/playbook` with one rename, and a symlink to `~/.ae/playbook` takes its place. A legacy root that was a symlink to the moved folder now points at `~/.ae/playbook`, so no symlink points through another. The move creates no symlink at a path that did not exist before, and it leaves a symlink that points anywhere else alone. The move copies and deletes nothing. When a symlink call fails, the move removes the symlinks it created and renames the folder back.
4. The move does nothing when no legacy root is a real folder. When `~/.ae/playbook` does not exist, no legacy root is a real folder, and one is a symlink to another folder, the move prints one line that names it, because the new root starts empty. After a move, a foreign symlink stays without a warning, because the data moved from the real folder. When two real folders exist (two legacy roots, or a legacy root and `~/.ae/playbook`), it moves nothing and prints one line that names both. A failed move prints its error and the command goes on. A lock folder in `~/.ae` keeps two processes from moving at once. The move creates `~/.ae` with mode 0700.
5. Playbook moves only its own folder. It leaves `~/.config/ae` and any other tool in it alone.

We rejected the status quo because the maintainer chose the home folder, and the root holds data and state that do not belong under `~/.config`. We rejected the flat `~/.ae` because `automata` already needs a place in the same family folder. We rejected the override variable because hooks would not see it and no user asked for it.

## Consequences

- Shipped text (the system prompt, plugin commands, docs, help text and the install catalog) names `~/.ae/playbook`. ADRs keep the paths of their day.
- Uninstall removes `~/.ae/playbook`. It removes a legacy root only when it is a symlink to `~/.ae/playbook`, and it leaves a real legacy folder alone. It removes `~/.ae` only when nothing else is in it.
- On Windows the move renames the folder and leaves no symlink, as in ADR 0063. A worktree created under the old root on Windows needs `git worktree repair`.
- The rm guard and policy guard roots, and their tests, change with the path text. The policy guard does not match a path through a legacy symlink, such as `~/.config/playbook/config.json`. That gap exists on `main` today and gets its own change.
- The memory fact `playbook-state-root-layout` names the old root and needs an update.
- `automata` stays at `~/.config/ae/automata`. Moving it is that tool's own decision.
- Rollback is one rename back and the removal of the symlinks.

## Architecture Diagrams

Current state, after ADR 0063:

```mermaid
flowchart LR
    A["~/.config/playbook<br/>(v0.45.0 folder or symlink)"] -->|"rename + symlink"| B["~/.config/ae/playbook<br/>root"]
    C["~/.config/ae/automata"]
    B --- C
```

Proposed state:

```mermaid
flowchart LR
    A["~/.config/playbook<br/>real folder (v0.45.0)"] -->|"rename"| R["~/.ae/playbook<br/>root"]
    B["~/.config/ae/playbook<br/>real folder (unreleased main)"] -->|"rename"| R
    A -.->|"symlink after move, if it existed"| R
    B -.->|"symlink after move, if it existed"| R
    C["~/.config/ae/automata<br/>untouched"]
```

Move on each invocation:

```mermaid
flowchart TD
    S[start] --> F{"a legacy root is a real folder?"}
    F -- no --> N[nothing to do]
    F -- yes --> T{"a second real folder exists?"}
    T -- yes --> X[conflict: print both paths, move nothing]
    T -- no --> L[take lock in ~/.ae]
    L --> M[rename the real folder to ~/.ae/playbook]
    M --> K{"symlink at the old path created?"}
    K -- no --> B[rename the folder back, print the error]
    K -- yes --> P[repoint legacy links that named the moved folder]
    P --> U[release lock]
    B --> U
```
