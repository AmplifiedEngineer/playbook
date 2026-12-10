# ADR-0063: Keep Playbook's Files Under `~/.config/ae/playbook`

- **Status:** Superseded by [ADR 0066](0066-config-root-under-home-ae.md) (decisions 1 to 4; decision 5 carries over)
- **Date created:** 2026-12-02
- **Date modified:** 2026-12-11

## Context

Playbook keeps its settings, data, memory, runtime state and prompts under `~/.config/playbook`. The `ae` skills and the playbook binary are one product family now, and ADR 0062 makes the binary optional. The folder name should match the family: `~/.config/ae/playbook`.

Earlier installs wrote the old path into places playbook does not control: shell rc lines (`source "$HOME/.config/playbook/shell/zsh/cc.zsh"`), the status line command in `~/.claude/settings.json`, and the trust entry in `~/.claude.json`. A move that leaves those lines broken would fail silently in every shell.

## Decision

1. The root is `~/.config/ae/playbook`. `playbook_root_from` in `crates/common/src/paths.rs` returns it, and every other path is built from that one function.
2. `playbook_common::paths::legacy_root_from` names the old root, `~/.config/playbook`, for the migration and for the legacy checks that find older lines and commands.
3. The first step of every invocation moves the old folder to the new root with one rename, then leaves a symlink at the old path that points to the new root (`crates/cli/src/init/root_move.rs`). Nothing is copied or deleted. The symlink keeps old launchers, rc lines and settings working until a user updates them.
4. A second run does nothing, because the old path is then a symlink. When both folders exist, the move does nothing and the CLI prints one line that names both paths. A lock folder in `~/.config/ae` keeps two processes from moving at once.
5. Fresh installs write the new path. Legacy statusline commands and rc lines stay in the migration and doctor code, so older installs are still found and rewritten.

## Consequences

- Shipped text (the system prompt, plugin commands, docs and the install catalog) names `~/.config/ae/playbook`. ADRs keep the paths of their day.
- Uninstall removes the new root. It removes the old path only when it is the symlink this move left.
- Rolling back means moving the folder back and removing the symlink. The move is one rename, so rollback is one rename too.

## Alternatives

- Keep `~/.config/playbook` and add an alias for `ae`. Rejected: two roots would drift, and the family name would never reach the path users see.
- Copy the folder and delete the old one. Rejected: a copy doubles the data and a failure in the middle loses state.
