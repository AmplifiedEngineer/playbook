# Release channels

A release reaches users through these channels: the GitHub release assets (built by `ci.yml` and published by `release.yml`), `install.sh`, which downloads those assets, the Homebrew tap `amplifiedengineer/homebrew-tap`, the Nix flake in `amplifiedengineer/nix` and the plugin marketplace `amplifiedengineer/marketplace`. Nothing else ships playbook: there is no AUR package, apt or dnf repository, scoop bucket or winget package. On Windows the route is the raw `.exe` release asset.

After a release is published and checked, the `packages` job of `release.yml` opens a pull request in the tap, in the marketplace and in the nix repository, as the section on the release workflow describes. The tap also checks every 30 minutes for a newer release and bumps a formula itself when the pull request has not merged within an hour.

A release attaches six `playbook` binaries (Linux, macOS and Windows, each on x86_64 and arm64), four `pbdoc` archives (macOS and Linux only), `release-notes.json` and `SHA256SUMS`, which lists the other eleven. It builds no plugin archive. The plugin in `plugins/playbook` ships with the same `vX.Y.Z`, as described next.

## The plugin release

The binary and the plugin share one version line ([ADR 0038](../adr/0038-one-release-line.md)).

- The `version` in `plugin.json` equals the workspace version in `Cargo.toml`. `metadata.minBinaryVersion` is the `X.Y.0` of that minor line.
- The `version-sync` check in `plugin-guards.yml` fails a pull request or a push to `main` when they differ. `ci.yml` builds a release candidate from the same files, so a mismatch never reaches a tag.
- The version bump pull request runs `scripts/bump-version.sh X.Y.Z` (through `scripts/release-prepare.sh`), which sets all of them and the `PLAYBOOK_REF` pins together. A plugin change between releases needs no bump.

The marketplace repository `amplifiedengineer/marketplace` lists the plugin as a `git-subdir` source that points at `plugins/playbook` in this repository.

- The `prepare` and `packages` jobs pin its `ref` to the release tag `vX.Y.Z` and set `metadata.version` once the release is published.
- Claude Code copies only that folder at the tag and updates an installed plugin when the `version` at the new pin is higher.
- There is no separate plugin release. The `playbook-plugin-v` tags made before 0.34.0 stay as history. The `payload-guard` check keeps the folder to markdown and the manifest.

## The release workflow

A version bump is a normal pull request. Run `scripts/release-prepare.sh X.Y.Z`, which runs `scripts/bump-version.sh` and adds the `## playbook X.Y.Z` section to `CHANGELOG.md`, and open the pull request `chore(release): playbook X.Y.Z`. The release notes leave that commit out. A signed tag on the merge commit starts `.github/workflows/release.yml` ([ADR 0039](../adr/0039-release-workflow.md)):

```bash
git fetch origin && git tag -s vX.Y.Z <merge commit> -m "playbook X.Y.Z" && git push origin vX.Y.Z
```

### Build once, then promote

`ci.yml` runs on every push to `main`. When the version in `Cargo.toml` has no published release (a release candidate), it also tests on macOS and arm, and the `build` job calls the shared `rust-build.yml` in `AmplifiedEngineer/workflows`. That builds the six targets natively, runs each binary with `--version`, attests the files and uploads them for 90 days. `scripts/package-release.sh` writes the files of each target: the raw `playbook-X.Y.Z-<target>` (`.exe` on Windows) and, on the four unix targets, `pbdoc-X.Y.Z-<target>.tar.gz` after it builds pbdoc and checks its size budget.

Pull requests, the merge queue and pushes of versions that are already released run Linux only. `pr-gate` needs no macOS or Windows job, and a test in `crates/code-bench/tests/workflow_structure.rs` fails when it does.

GitHub refuses a `v*` tag until `release-gate` passed on that commit of `main`. `release-gate` covers every job of `ci.yml`, on Linux, macOS, arm and Windows, and a skipped job fails it on a candidate. Nobody can bypass it. When the gate fails on the release commit, land the fix and tag the fixed commit. A `ci` run that is older than the artifact retention (90 days) has expired files, so the release fails with "artifacts expired, release a new version".

### The release job

- `release/promote` finds the `ci` run of the tag commit, downloads its six targets and checks each file against the attestation of `rust-build.yml` for that repository, `refs/heads/main` and that commit. It runs `--version` on the x86_64 Linux binary.
- `scripts/release-notes.sh` writes `release-notes.json` and the release body (ADR 0037).
- `release/publish` in `draft` mode writes `SHA256SUMS` and creates a draft release with the files.
- `actions/attest-build-provenance` attests every file again in `release.yml`. The signer `install.sh` and the updater check is this workflow.
- `release/publish` in `publish` mode compares the draft assets with the directory, then publishes the release as the latest.

Nothing is compiled in the release run. A published release is never built or uploaded again, and a tag is never moved. After a failed run, run the job again from the Actions tab.

### After the release

- `verify` downloads the published release, checks the sums and the attestations of the tag run, and runs `--version` on the x86_64 Linux binaries.
- `notes` writes a model summary into the release body, as the section on release notes describes.
- `prepare` has no secrets. It runs the tap's `.github/scripts/bump-formula.sh` for `playbook`, moves the `playbook` entry of the marketplace to `vX.Y.Z` and `X.Y.Z`, and renders the flake with `scripts/render-flake.sh` after it checks `SHA256SUMS` and the three Nix assets against their attestation. The flake is left alone when the release is a backport or is not the latest, so an older release never moves it back. The formula must keep its `pbdoc` resource and have no `pbsync` resource, and `scripts/check-formula-caveats.sh` must pass.
- `packages` runs in the `cicd` environment. For each of the tap, the marketplace and `amplifiedengineer/nix` it writes the file, and `release/packages` opens a pull request with auto-merge through the app token and returns without waiting. The tap and marketplace branch is `release/vX.Y.Z` with the title `chore(release): playbook X.Y.Z`, and when it merges a workflow in that repository tags the merge commit and publishes its own release. The nix branch is `release/nix-vX.Y.Z`.

A failed package pull request leaves the playbook release published. Run the `packages` job again: it does nothing for a repository whose pull request is open, and replaces a stale branch. The flake has no release tags, so users pin the merge commit of the flake pull request. To roll the flake back, open a pull request in that repository that reverts the flake change. The older hashes stay valid because release assets do not change.

The Homebrew and Nix install checks of the old workflow are gone. The tap and the flake repository build their own outputs in their own CI.

### Release notes

`scripts/release-notes.sh` builds the body of the release from the Conventional Commits since the previous `v` tag that touch the playbook paths, the plugin included (ADR 0037).

The sections are Breaking changes, Features, Fixes, Performance and Other changes, in that order. An empty one is left out, and so is the release commit itself. The same notes go into `release-notes.json`, which `SHA256SUMS` lists and the workflow attests.

After `release`, the `notes` job writes a plain-English summary with a model and puts it above the commit list in the release body: a few headings of prose, then `### All changes` with the list's own headings one level down. The summary must pass checks: only allowed headings, no HTML or mentions, links only into this repository, and `playbook prose check --strict` run with the binary of the release itself, which the release attests. A failed check gets one retry. Without the secret the job skips. The job does not block the release: the list and `release-notes.json` stay the record, and a failed or skipped `notes` leaves the body as it was. A rerun of `notes` rebuilds the body from `release-notes.json` and replaces any hand edit, and the owner can still edit the body by hand. Rerun the `notes` job itself, not the whole run: the `release` job refuses a published release. The model, its settings and the prompt live in `scripts/release-summary.sh` and `scripts/release-summary.prompt.md`.

No check fails a release for a breaking change: the notes list the commits marked breaking first. Releases no longer carry `breaking-changes.json` (ADR 0047). A 0.34 binary, the last that read it, treats the missing asset as a release with no breaking changes.

## Credentials

The workflow uses two tokens and one model key:

- `GITHUB_TOKEN`: read the ci run, write the draft and publish the release.
- igorjs GitHub App token: the `packages` pull requests in the tap, the marketplace and the nix repository. Nobody needs it to tag: a maintainer pushes the signed tag.
- `ANTHROPIC_API_KEY`: the one secret of the `release-notes` environment, read only by `notes`. Without it the job skips. The environment must have no required reviewers and no wait timer, or `notes` waits for approval after every release. The environment allows deployment only from `main`, so a workflow on another branch cannot read the key.

The app secrets and their guards:

- `BOT_APP_CLIENT_ID` and `BOT_APP_PRIVATE_KEY` are organization secrets that the playbook, tap and marketplace repositories can read.
- The jobs that read these secrets run in the `cicd` environment: `packages` in `release.yml`, and `auto-update-pr.yml`. The Dependabot auto-merge job runs in the `dependabot` environment. The secrets stay shared. The environments are where protection rules go, and the workflow change alone adds none.
- Each step asks the app only for the permissions it needs. `packages` mints one token per repository.
- The workflow runs only on a push of a `vX.Y.Z` tag. The tag ruleset refuses a tag until `release-gate` passed on that commit.
- Any workflow in those three repositories can read the key. The guards are the rulesets and the checks in each workflow: the downstream release workflows act only on a merged pull request from the app on a `release/v*` branch.
- An organization admin rotates the key and updates both secrets. Pull requests made with the app token run CI, which pull requests made with `GITHUB_TOKEN` do not.
- The app and the maintainers are on the bypass list of the "Protect release tags" ruleset, which also requires `release-gate` on the commit. Tags are signed.

## Rolling back a release

A published release is not deleted and its tag is not moved, because installs and the tap may already point at them. To pull a bad release:

1. Mark it as a pre-release, so it stops being the latest: `gh release edit vX.Y.Z --prerelease --latest=false`. Then mark the previous release as the latest with `gh release edit vA.B.C --latest`. `install.sh` and `playbook upgrade` read the latest release.
2. Add a warning at the top of its notes, saying what is wrong and which version to use. `--notes-file` replaces the whole body, so start from the current notes: `gh release view vX.Y.Z --json body --jq .body > notes.md`, add the warning at the top of `notes.md`, then `gh release edit vX.Y.Z --notes-file notes.md`.
3. Move the plugin back: open a pull request in `amplifiedengineer/marketplace` that sets the `ref` of the `playbook` entry to `vA.B.C` and `metadata.version` to `A.B.C`. New installs then get the previous plugin. Claude Code never installs a lower plugin version over an installed one, so users who already updated keep the bad plugin until the next patch.
4. Move the formulas back: in `amplifiedengineer/homebrew-tap`, run `SOURCE_REPO=playbook TAG_PREFIX=v .github/scripts/bump-formula.sh A.B.C Formula/<formula>.rb` for `playbook`, and open a pull request with the result.
   - The tap's scheduled check never moves a formula back to a lower version, and it skips a pre-release.
5. Ship the fix as the next patch release, which moves the tap and the marketplace forward again.

## Internal tool crates

`playbook-telemetry` and `playbook-code` are workspace members under `crates/`. `playbook` depends on them by path, so there is one `Cargo.lock`.

`playbook-code` is a library of the `playbook` binary and has no release of its own. `playbook-telemetry` is a library of the `playbook` binary too and uses the workspace version. The `telemetry-v` tags before 0.34.0 stay as history.

Release assets by tool:

- playbook: `playbook-<version>-<target>`, the raw binary.
- pbdoc: `pbdoc-<version>-<target>.tar.gz` holding `pbdoc` and `NOTICE-pbdoc`, for the four macOS and Linux targets.
- Windows: `playbook-<version>-x86_64-pc-windows-msvc.exe` and `playbook-<version>-aarch64-pc-windows-msvc.exe`, the raw binaries and the only Windows route.

The Homebrew tap maps each formula to its asset.

### pbsync

Releases before 0.46.0 shipped a `pbsync` archive for the `playbook sync` command. Later releases ship neither. The `prepare` job fails when the tap's `Formula/playbook.rb` still has a `resource "pbsync"`. The first run of a newer `playbook` deletes the old `pbsync` helper beside it, unless Homebrew owns it, and the sync files in the data folder. `playbook uninstall` still removes a `pbsync` left behind.

### pbdoc

Only `install.sh` and Homebrew ship `pbdoc`, the document converter. The Nix flake and the raw release assets give `playbook` without it, and `playbook doc` then reports that no converter is installed. This is a known limit.

Release checklist for the release that adds `pbdoc`: the tap pull request that adds `resource "pbdoc"` to `Formula/playbook.rb` (homebrew-tap #53) merges first, and the release workflow and the installer changes ship together. The `prepare` job fails when the tap formula has no `resource "pbdoc"`, so a tag cut before that pull request merges cannot ship silently.

### Raw asset names

`install.sh`, `playbook upgrade` and tools that read the release by name, such as `cargo binstall` and mise, depend on the raw `playbook-<version>-<target>` name. Those two tools are not a supported channel and no job installs with them.

- `[package.metadata.binstall]` in `crates/cli/Cargo.toml` holds the URL template.
- `scripts/asset-names.test.sh` expands the template for every target `ci.yml` builds and fails when it differs from the name `scripts/package-release.sh` gives the asset.
- The crates.io name `playbook` belongs to another project, so a `cargo binstall` command needs `--git`, and the metadata disables the quick-install strategy.
