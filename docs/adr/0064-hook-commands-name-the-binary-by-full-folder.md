# ADR-0064: Hook Commands Name the Binary by Its Full Folder

- **Status:** Accepted
- **Date created:** 2026-12-03
- **Date modified:** 2026-12-03
- **Amends:** [ADR 0031](0031-hooks-in-settings-json.md), decision 1. That decision wrote the bare `playbook hook <name>` command. The bare form is still read, and setup rewrites it to the full path.

## Context

Claude Code runs each hook command through `bash -c`. That shell does not read a rc file. It gets the PATH of the process that started Claude Code. A Claude Code started from an IDE or a desktop launcher may not have the binary on PATH at all.

The bare form needs PATH. The only fix was a PATH line in a shell file. The user does not want more shell edits, so the hook command now carries the path to the binary.

## Decision

1. Each hook command is `<dir>/playbook hook <name>`. `hook_command` in `crates/cli/src/init/wire.rs` builds it. The Claude Code `settings.json` and the Codex `hooks.json` both use it.
2. `<dir>` comes from `hook_dir()` in `crates/cli/src/init/run.rs`. That calls `resolve_bin_dir` in `crates/cli/src/init/path.rs`. It returns the first folder on PATH whose `playbook` is the running binary, so a Homebrew link folder wins over the Cellar path. When no PATH folder matches, it returns the folder of the running binary.
3. `hook_name` in `wire.rs` reads both the full form and the bare form. `wire` rewrites a playbook hook command in bare form to the full path. It leaves a command that the user wrote alone.
4. `check_hook_dir` refuses a folder that cannot sit in a command without quotes. The folder must be an absolute path of letters, digits and `._-+/`, with no trailing slash.
5. The seed, `seed/settings.shared.json`, keeps the bare form. The three-way merge base, `~/.claude/.settings.base.json`, is refreshed from the seed on each run, so it keeps the bare form too. The full path goes only into the user's own settings, after the merge. The seed is shared between machines, and a folder from one machine would be wrong on another.

## Consequences

- A hook runs from any shell, IDE or launcher that can start the binary by its path. It needs no PATH.
- A moved install leaves its hooks on the old folder until `playbook setup` runs again. Doctor Layer 7 warns when a hook names a folder other than the one doctor runs from. It also warns on the bare form, which needs PATH.
- An older install keeps working. The bare form still runs when `playbook` is on PATH. No migration is needed.

## Alternatives

- **Keep the bare form and add a PATH block to `~/.zshenv`.** Rejected. Hooks run through `bash -c`, which does not read `~/.zshenv`. The user also does not want more shell edits.
- **Write absolute paths into the Homebrew Cellar folder.** Rejected. The Cellar path names one version, so each upgrade would leave the hooks on an old folder.
