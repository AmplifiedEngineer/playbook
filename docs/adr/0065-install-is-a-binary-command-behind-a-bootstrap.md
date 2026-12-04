# ADR-0065: `playbook install` Is a Binary Command Behind a Bootstrap

- **Status:** Accepted
- **Date created:** 2026-12-03
- **Date modified:** 2026-12-03
- **Amends:** [ADR 0044](0044-drop-the-shell-launcher.md), the `path` row of decision 5. Setup no longer writes a PATH line. The `path` part is retired and does nothing.

## Context

`install.sh` did the whole install in bash: the download, the checksum, the attestation, the smoke test, the placement, the `pb` link and the PATH line. `playbook upgrade` placed a new binary in Rust, with its own backup and rollback rule. Two copies of the verify and placement rules could drift apart.

## Decision

1. **`playbook install` places the binary.** The command is `playbook install --from <path> [--bin-dir <dir>] [--yes] [--no-setup] [--no-migrate]`, in `crates/cli/src/install/mod.rs`. `--from` is the extracted `playbook` file. `--bin-dir` defaults to `~/.local/bin`.
2. **The steps run in this order.** It runs `--from --version` as a smoke test. It places the binary with `place`. Equal bytes change nothing. Otherwise the old file is kept as `playbook.<old version>.bak`, the new file is smoke tested and renamed into place, and the backup is restored if that test fails. Then it links `pb`, runs `playbook migrate` from the placed binary unless `--no-migrate`, places `pbdoc` and `pbsync` beside the binary when their bytes differ, and prints the release notes when an older binary was replaced. offers setup.
3. **No shell edits.** When the bin folder is not on PATH, the command prints the export line and stops there. With `--yes` it runs `playbook setup --yes`. Without `--yes` it asks on the terminal. With no terminal it prints the command to run.
4. **Exit codes.** 0 when the binary is in place, also when nothing changed. 1 when the binary could not be placed or setup failed. 2 for a usage error.
5. **`install.sh` is a bootstrap.** It resolves the release. It downloads the platform binary, the `pbdoc` and `pbsync` helpers, `release-notes.json` and `SHA256SUMS`, then checks each file's line in `SHA256SUMS`. It stages them beside the binary, so `--from` finds the helpers in the same folder. It checks the build attestation next. With a `gh` that has `attestation` support, it runs `gh attestation verify`. A real mismatch stops the install. Without `gh`, or when the attestation cannot be fetched, it warns and goes on. `PLAYBOOK_REQUIRE_ATTESTATION=1` makes either case stop. Then it smoke tests `--version` and runs the downloaded binary's `playbook install` with its own flags. Its exit code is the install's exit code.
6. **`pbtop` alone.** `install.sh --pbtop` installs `pbtop` itself, in bash. It does not run `playbook install`.
7. **`upgrade` uses the same placement.** `playbook upgrade` places its binary with `install::place`, so the backup and rollback rule is one rule.
8. **Homebrew stays a separate channel.** `playbook upgrade` refuses a Homebrew install (`update::is_homebrew`). Homebrew users update with `brew upgrade playbook`.
9. **Shell files.** Setup and install write no PATH line. Zsh completion keeps its one marked line in `~/.zshrc`, which sources a loader file (ADR 0054, `crates/cli/src/init/completion.rs`).

## Consequences

- There is one verify and placement rule, in Rust. Install and upgrade cannot drift apart on backups or rollback. The idempotency checks live in `crates/cli/src/install/tests.rs`.
- `install.sh` keeps only the download, the checksum, the attestation and the smoke test.
- `playbook install` places `pbdoc` and `pbsync` through the same placement code as the binary, so equal bytes change nothing and make no backup. `playbook upgrade` still places the helpers (`HELPERS` and `complete_helpers` in `crates/cli/src/update/mod.rs`).
- Release notes come from the same code path that `playbook upgrade` uses (`release_notes::render`, ADR 0037), so both flows print the same text.

## Alternatives

- **Keep the download and verify logic in bash.** Rejected. Two copies of the checksum, attestation and placement rules would drift apart. The Rust tests in `crates/cli/src/install/tests.rs` cover only the Rust copy.
