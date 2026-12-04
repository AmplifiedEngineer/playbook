#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Igor Santos
# SPDX-License-Identifier: Apache-2.0
#
# Bootstrap for the playbook binary. It downloads the release binary for this
# machine, checks it against SHA256SUMS (and its build attestation when gh can).
# It does the same for the pbdoc and pbsync helpers and the release notes when the
# release has them, and leaves them beside the binary. Then it runs that binary's
# own `playbook install`, which does the rest: it puts the binary and the helpers
# in PLAYBOOK_BIN_DIR (default $HOME/.local/bin), prints the release notes after an
# upgrade, links pb, runs migrate and offers `playbook setup`. That logic lives in
# the binary, not here.
# The skills are a separate Claude Code plugin this script never touches.
#
#   curl -fsSL https://raw.githubusercontent.com/amplifiedengineer/playbook/main/install.sh | bash
#
# The release is the latest one, or the one named by PLAYBOOK_REF (a tag such
# as v1.2.3). A branch or a commit has no binary, so it is refused.
# With PLAYBOOK_INSTALL_ONLY=pbtop (install-pbtop.sh does this) it installs only
# pbtop, from its own tarball of the same release, and stops.
set -euo pipefail

RELEASE_REPO="amplifiedengineer/playbook"
# The organization was renamed twice. A release built before a rename carries
# the old name in its build attestation, so the check tries RELEASE_REPO first.
LEGACY_RELEASE_REPOS="amplified-engineer/playbook pragmatic-engineer/playbook"
readonly RELEASE_REPO LEGACY_RELEASE_REPOS
readonly API_BASE="https://api.github.com/repos/$RELEASE_REPO"
readonly DOWNLOAD_BASE="https://github.com/$RELEASE_REPO/releases/download"
readonly BIN_NAME=playbook
readonly SUMS_NAME=SHA256SUMS
readonly NOTES_NAME=release-notes.json
# The helpers that ship beside playbook, each in its own tarball. `playbook install`
# places the ones staged beside the binary.
readonly HELPERS=(pbdoc pbsync)
readonly PBTOP_FIRST_VERSION=0.35.0
readonly SKILLS_CMD="claude plugin marketplace add amplifiedengineer/marketplace && claude plugin install playbook@amplifiedengineer"
PLAYBOOK_BIN_DIR="${PLAYBOOK_BIN_DIR:-$HOME/.local/bin}"
REF="${PLAYBOOK_REF:-}"
OPT_YES=0 OPT_NO_SETUP=0 OPT_NO_MIGRATE=0 ONLY_PBTOP=0 STAGE=""
[ "${PLAYBOOK_INSTALL_ONLY:-}" = pbtop ] && ONLY_PBTOP=1

if [ -t 1 ]; then
    C_B=$'\033[1;34m'; C_Y=$'\033[1;33m'; C_R=$'\033[1;31m'; C_0=$'\033[0m'
else
    C_B=""; C_Y=""; C_R=""; C_0=""
fi
log()  { printf '%s==>%s %s\n' "$C_B" "$C_0" "$*"; }
warn() { printf '%swarning:%s %s\n' "$C_Y" "$C_0" "$*" >&2; }
die()  { printf '%serror:%s %s\n' "$C_R" "$C_0" "$*" >&2; exit 1; }

print_help() {
    cat <<'HELP'
Install the playbook binary.

Usage:
  curl -fsSL https://raw.githubusercontent.com/amplifiedengineer/playbook/main/install.sh | bash
  curl -fsSL .../install.sh | bash -s -- [flags]
  ./install.sh [flags]

What it does: downloads the release binary for this machine, checks it against
SHA256SUMS (and its build attestation when gh can), then runs
`playbook install`, which places playbook in the bin folder, links pb, runs
migrate and offers `playbook setup` (it asks first; with no terminal and no
--yes it only prints the command). If the bin folder is not on PATH, it prints
the export line to add. The skills are a separate plugin, install them with:
  claude plugin marketplace add amplifiedengineer/marketplace
  claude plugin install playbook@amplifiedengineer

Env:
  PLAYBOOK_REF=<tag>             release to install, such as v1.2.3 (default: latest)
  PLAYBOOK_BIN_DIR=<dir>         bin folder (default: $HOME/.local/bin)
  PLAYBOOK_REQUIRE_ATTESTATION=1 abort unless the build attestation verifies

Flags:
  --yes, -y        say yes to every question, including running `playbook setup`
  --no-setup       never offer or run `playbook setup` (same as --no-init)
  --no-migrate     do not run `playbook migrate`
  --ref <tag>      same as PLAYBOOK_REF
  --pbtop          install pbtop alone, the Agent Budget Dashboard
  -h, --help       show this help

Accepted and ignored: --skip-plugin, --skip-deps, --skip-shell.
Retired, with a warning: --aliases, --binary-only, --system-prompt and
--no-system-prompt (set the system prompt with `playbook setup --system-prompt`
or `--no-system-prompt`).
HELP
}

while [ $# -gt 0 ]; do
    case "$1" in
        --yes|-y) OPT_YES=1 ;;
        --no-setup|--no-init) OPT_NO_SETUP=1 ;;
        --no-migrate) OPT_NO_MIGRATE=1 ;;
        --skip-plugin|--skip-deps|--skip-shell) ;;
        --aliases) warn "--aliases is retired: playbook cc and pb cc need no shell line" ;;
        --binary-only) warn "--binary-only is retired: playbook install asks about setup itself; use --no-setup to skip it" ;;
        --system-prompt|--no-system-prompt) warn "$1 is retired: set it with playbook setup $1" ;;
        --pbtop) ONLY_PBTOP=1 ;;
        --skills-only) die "--skills-only is gone: this script installs only the binary. For the skills run: $SKILLS_CMD" ;;
        --ref) shift; REF="${1:-}" ;;
        --ref=*) REF="${1#--ref=}" ;;
        -h|--help) print_help; exit 0 ;;
        *) die "unknown option: $1 (try --help)" ;;
    esac
    shift
done

command -v curl >/dev/null 2>&1 || die "curl is required"
# shasum ships on macOS, sha256sum on Linux (a bare debian container has no shasum).
if command -v shasum >/dev/null 2>&1; then
    CKSUM_CMD=(shasum -a 256 -c)
elif command -v sha256sum >/dev/null 2>&1; then
    CKSUM_CMD=(sha256sum -c)
else
    die "shasum or sha256sum is required to verify the release binary"
fi

# Sets RESOLVED_TAG and RESOLVED_FROM_REF (1 when the tag is not a confirmed
# release: a branch or commit in PLAYBOOK_REF, or no release at all). Only a 404
# means "no release". Any other failure is fatal, since guessing picks the wrong
# release. The unauthenticated API allows 60 requests an hour, so a 403 is routine.
resolve_release() {
    if [ -n "$REF" ]; then
        RESOLVED_TAG="$REF"
        # A tag-shaped ref (v1.2.3, 1.2.3, v1.2.3-rc.1) pins that release.
        if printf '%s' "$REF" | grep -Eq '^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$'; then
            RESOLVED_FROM_REF=0
        else
            RESOLVED_FROM_REF=1
        fi
        return
    fi
    local body code tag
    body="$(mktemp)"
    code="$(curl -sSL -o "$body" -w '%{http_code}' "$API_BASE/releases/latest" 2>/dev/null)" || code="000"
    tag="$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$body" 2>/dev/null | head -n 1)"
    rm -f "$body"
    case "$code" in
        200)
            [ -n "$tag" ] || die "the release API returned 200 with no tag_name; refusing to guess a version"
            RESOLVED_TAG="$tag"; RESOLVED_FROM_REF=0 ;;
        404) RESOLVED_TAG=""; RESOLVED_FROM_REF=1 ;;
        *) die "could not read the release API (HTTP $code); retry, or pin a version with PLAYBOOK_REF=vX.Y.Z" ;;
    esac
}

# The one download seam (curl only, as the test stub serves).
_fetch() {
    curl -fsSL "$1" -o "$2"
}

# Sets TARGET to this machine's release target. macOS reports arm64, never
# aarch64. Under Rosetta, uname -m reports x86_64, and that binary runs there.
release_target() {
    local version="$1" os arch
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os-$arch" in
        Darwin-arm64)  TARGET="aarch64-apple-darwin" ;;
        Darwin-x86_64) TARGET="x86_64-apple-darwin" ;;
        Linux-aarch64) TARGET="aarch64-unknown-linux-musl" ;;
        Linux-x86_64)  TARGET="x86_64-unknown-linux-musl" ;;
        *) die "unsupported platform: $os $arch (a Windows binary is published as playbook-${version}-x86_64-pc-windows-msvc.exe, but this bash installer cannot select it)" ;;
    esac
}

# Checks the build attestation of file $1. Without a gh that has `attestation`,
# it warns and goes on, unless PLAYBOOK_REQUIRE_ATTESTATION=1.
verify_attestation() {
    local file="$1" name="${1##*/}" strict="${PLAYBOOK_REQUIRE_ATTESTATION:-0}" err
    if ! { command -v gh >/dev/null 2>&1 && gh attestation --help >/dev/null 2>&1; }; then
        [ "$strict" = "1" ] && die "PLAYBOOK_REQUIRE_ATTESTATION=1 but gh with 'attestation' support is not available"
        warn "checksum only, provenance not verified: install gh to check the build attestation"
        return 0
    fi
    local repo gap="" real=""
    # shellcheck disable=SC2086 # the list is words on purpose
    for repo in "$RELEASE_REPO" $LEGACY_RELEASE_REPOS; do
        if err="$(gh attestation verify "$file" --repo "$repo" \
            --signer-workflow "$repo/.github/workflows/release.yml" 2>&1)"; then
            log "Verified the build attestation for $name"
            return 0
        fi
        # Old releases and a gh that is not logged in are a gap, not a mismatch.
        if printf '%s' "$err" | grep -qiE 'no attestations found|failed to fetch|gh auth login|GH_TOKEN|HTTP 401'; then
            gap="${gap:-$err}"
        else
            real="${real:-$err}"
        fi
    done
    if [ -z "$real" ] && [ -n "$gap" ] && [ "$strict" != "1" ]; then
        warn "checksum only, provenance not verified: $(printf '%s' "$gap" | head -n 1)"
        return 0
    fi
    die "attestation verification failed for $name: ${real:-$gap}"
}

# Refuses when RESOLVED_FROM_REF says there is no release.
require_release() {
    [ "$RESOLVED_FROM_REF" -eq 0 ] && return 0
    if [ -n "$REF" ]; then
        die "PLAYBOOK_REF=$REF pins a branch or commit, not a published release; no release binary exists for it. Unset PLAYBOOK_REF to install the latest release together with its matching binary."
    fi
    die "$RELEASE_REPO has published no release; a verified release binary cannot be fetched."
}

# Downloads asset $1 and SHA256SUMS of $RESOLVED_TAG into $STAGE, checks the
# asset's one line in SHA256SUMS, then its attestation. Nothing is run or
# unpacked before this passes.
fetch_verified() {
    local asset="$1"
    _fetch "$DOWNLOAD_BASE/$RESOLVED_TAG/$asset" "$STAGE/$asset" \
        || die "could not download $asset from the $RESOLVED_TAG release"
    # SHA256SUMS is unsigned (TLS and github.com only). The attestation is the proof.
    _fetch "$DOWNLOAD_BASE/$RESOLVED_TAG/$SUMS_NAME" "$STAGE/$SUMS_NAME" \
        || die "could not download $SUMS_NAME from the $RESOLVED_TAG release"
    # Filter to our line first: the check fails on a file that lists other assets.
    (cd "$STAGE" && grep -E "^[0-9a-f]{64}  ${asset}\$" "$SUMS_NAME" > "$asset.sha256") \
        || die "no checksum line for $asset in $SUMS_NAME; the release may be incomplete or corrupt"
    (cd "$STAGE" && "${CKSUM_CMD[@]}" "$asset.sha256") >/dev/null 2>&1 \
        || die "checksum mismatch for $asset; the download is corrupt"
    verify_attestation "$STAGE/$asset"
}

# Runs `playbook install` from the binary $1. Its exit code is ours.
run_install() {
    local args=(install --from "$1" --bin-dir "$PLAYBOOK_BIN_DIR")
    [ "$OPT_YES" -eq 1 ] && args+=(--yes)
    [ "$OPT_NO_SETUP" -eq 1 ] && args+=(--no-setup)
    [ "$OPT_NO_MIGRATE" -eq 1 ] && args+=(--no-migrate)
    "$1" "${args[@]}"
}

# Fails unless the binary $1 runs and reports version $2. A checksum proves the
# bytes arrived intact, not that they run or belong to this tag.
check_version() {
    local out
    out="$("$1" --version 2>/dev/null || true)"
    case "$out" in
        *"$2"*) ;;
        *) die "version mismatch: the downloaded ${1##*/} reports '$out', expected $2" ;;
    esac
}

# Stages helper $1 (pbdoc or pbsync) of $RESOLVED_TAG in STAGE, beside the binary,
# from <name>-<version>-<target>.tar.gz with the same checks as the binary. The
# tarball's one regular file must run and report version $2. A release without
# the tarball for this platform warns and goes on, and playbook installs without it.
stage_helper() {
    local name="$1" version="$2" asset
    asset="${name}-${version}-${TARGET}.tar.gz"
    if ! grep -q -- "  ${asset}\$" "$STAGE/$SUMS_NAME"; then
        warn "$RESOLVED_TAG has no $asset; skipping $name. Re-run this installer once a release includes it."
        return 0
    fi
    log "Fetching $asset"
    fetch_verified "$asset"
    tar -xzf "$STAGE/$asset" -C "$STAGE" "$name" 2>/dev/null \
        || die "$asset holds no $name; the $RESOLVED_TAG release may be corrupt"
    [ -f "$STAGE/$name" ] && [ ! -L "$STAGE/$name" ] \
        || die "$name in $asset is not a regular file"
    chmod 0755 "$STAGE/$name"
    check_version "$STAGE/$name" "$version"
}

# Fetches the release notes beside the binary when SHA256SUMS lists them. Only the
# download happens here: `playbook install` checks them against SHA256SUMS and
# prints them. A failed download is not an error, the install then prints only the link.
stage_release_notes() {
    grep -q -- "  ${NOTES_NAME}\$" "$STAGE/$SUMS_NAME" || return 0
    _fetch "$DOWNLOAD_BASE/$RESOLVED_TAG/$NOTES_NAME" "$STAGE/$NOTES_NAME" \
        || rm -f "$STAGE/$NOTES_NAME"
}

install_playbook() {
    require_release
    local version="${RESOLVED_TAG#v}" asset helper
    release_target "$version"
    asset="playbook-${version}-${TARGET}"
    log "Installing release $RESOLVED_TAG"
    STAGE="$(mktemp -d)"
    fetch_verified "$asset"
    mv "$STAGE/$asset" "$STAGE/$BIN_NAME"
    chmod 0755 "$STAGE/$BIN_NAME"
    check_version "$STAGE/$BIN_NAME" "$version"
    for helper in "${HELPERS[@]}"; do
        stage_helper "$helper" "$version"
    done
    stage_release_notes
    run_install "$STAGE/$BIN_NAME"
}

# pbtop alone, from pbtop-<version>-<target>.tar.gz. The tarball is a release
# asset of 0.35.0 on. Nothing else runs.
install_pbtop() {
    require_release
    local version="${RESOLVED_TAG#v}" asset out
    version="${version%%-*}"
    if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || version_lt "$version" "$PBTOP_FIRST_VERSION"; then
        die "$RESOLVED_TAG has no pbtop asset; pbtop alone ships from playbook $PBTOP_FIRST_VERSION on. Until then, install playbook and run: playbook usage"
    fi
    release_target "$version"
    asset="pbtop-${version}-${TARGET}.tar.gz"
    log "Installing pbtop from release $RESOLVED_TAG"
    STAGE="$(mktemp -d)"
    fetch_verified "$asset"
    tar -xzf "$STAGE/$asset" -C "$STAGE" pbtop 2>/dev/null \
        || die "$asset holds no pbtop; the $RESOLVED_TAG release may be corrupt"
    [ -f "$STAGE/pbtop" ] && [ ! -L "$STAGE/pbtop" ] || die "pbtop in $asset is not a regular file"
    chmod 0755 "$STAGE/pbtop"
    check_version "$STAGE/pbtop" "$version"
    mkdir -p "$PLAYBOOK_BIN_DIR"
    cp "$STAGE/pbtop" "$PLAYBOOK_BIN_DIR/.pbtop.tmp"
    mv -f "$PLAYBOOK_BIN_DIR/.pbtop.tmp" "$PLAYBOOK_BIN_DIR/pbtop"
    log "Installed pbtop $version to $PLAYBOOK_BIN_DIR/pbtop"
    case ":$PATH:" in
        *":$PLAYBOOK_BIN_DIR:"*) ;;
        *) log "$PLAYBOOK_BIN_DIR is not on PATH; add this line to your shell start-up file: export PATH=\"$PLAYBOOK_BIN_DIR:\$PATH\"" ;;
    esac
    log "Done. Run pbtop for the Agent Budget Dashboard."
}

# True when version $1 (X.Y.Z) is lower than version $2.
version_lt() {
    local a b i
    IFS=. read -r -a a <<< "$1"
    IFS=. read -r -a b <<< "$2"
    for i in 0 1 2; do
        [ "${a[$i]:-0}" -lt "${b[$i]:-0}" ] && return 0
        [ "${a[$i]:-0}" -gt "${b[$i]:-0}" ] && return 1
    done
    return 1
}

# STAGE holds the download. It is removed on any exit, including an interrupt.
cleanup() {
    if [ -n "$STAGE" ]; then rm -rf "$STAGE"; fi
    return 0
}
trap cleanup EXIT
trap 'exit 1' INT TERM

if [ "$ONLY_PBTOP" -eq 1 ]; then
    resolve_release
    install_pbtop
elif [ "${PLAYBOOK_SKIP_DOWNLOAD:-}" = 1 ]; then
    # Test seam: install the playbook already in PLAYBOOK_BIN_DIR, without the network.
    [ -x "$PLAYBOOK_BIN_DIR/$BIN_NAME" ] || die "PLAYBOOK_SKIP_DOWNLOAD=1 but there is no playbook in $PLAYBOOK_BIN_DIR"
    run_install "$PLAYBOOK_BIN_DIR/$BIN_NAME"
else
    resolve_release
    install_playbook
fi
