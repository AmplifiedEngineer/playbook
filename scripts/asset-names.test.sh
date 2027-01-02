#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Igor Santos
# SPDX-License-Identifier: Apache-2.0
#
# asset-names.test.sh: the release asset names that cargo binstall and mise
# depend on must not change by accident.
#
# Usage: asset-names.test.sh
#
# `cargo binstall` builds the download URL from `[package.metadata.binstall]`
# in crates/cli/Cargo.toml, and `mise use github:amplifiedengineer/playbook`
# picks an asset by the operating system and architecture words in its name.
# Both need the raw binary of each target at playbook-<version>-<target>[.exe]
# (ADR 0039). This test expands the binstall template for every target in the
# build targets of ci.yml and compares it with the name the package script
# gives the asset. It also pins the two metadata lines that keep binstall on those
# assets and off the foreign crates.io crate.
set -euo pipefail

cd "$(dirname "$0")/.."

fail() { echo "FAIL $*" >&2; exit 1; }

ci=.github/workflows/ci.yml
release=.github/workflows/release.yml
package_script=scripts/package-release.sh
cargo=crates/cli/Cargo.toml
version=1.2.3
expected_targets=6

# The quoted target triples that follow `targets:` in a workflow file, one per line.
targets_of() {
  awk '/^ *targets: >-$/ { on = 1; next } on && /^ *[a-z-]+:/ { exit } on { print }' "$1" |
    grep -o '"[a-z0-9_-]*"' | tr -d '"'
}

# The targets ci.yml builds, and the same list that release.yml promotes.
targets="$(targets_of "$ci")"
[ "$(wc -l <<<"$targets" | tr -d ' ')" -eq "$expected_targets" ] \
  || fail "expected $expected_targets build targets in $ci, got: $targets"
[ "$(targets_of "$release")" = "$targets" ] \
  || fail "$release promotes other targets than the $ci build: $(targets_of "$release" | tr '\n' ' ')"

# Windows gets the .exe extension, every other target none.
ext_of() {
  case "$1" in *-windows-*) echo .exe ;; esac
}

# The name the package script gives the raw binary. The single quotes keep the $ literal.
# shellcheck disable=SC2016
line="$(grep -F 'cp "$EXE" "$dist/' "$package_script" || true)"
[ -n "$line" ] || fail "$package_script no longer copies the playbook binary to dist/"
# shellcheck disable=SC2016
pattern="$(sed -n 's|.*"$dist/\(.*\)"$|\1|p' <<<"$line")"
# shellcheck disable=SC2016
[ "$pattern" = 'playbook-$VERSION-$TARGET$ext' ] \
  || fail "the package script names the binary '$pattern'. Change [package.metadata.binstall] in $cargo, the installers and the docs with it."
grep -qxF '  *-windows-*) ext=.exe ;;' "$package_script" \
  || fail "$package_script no longer gives a Windows binary the .exe extension"

# The binstall template.
pkg_url="$(sed -n 's/^pkg-url *= *"\(.*\)"$/\1/p' "$cargo")"
[ -n "$pkg_url" ] || fail "$cargo has no [package.metadata.binstall] pkg-url"
[ "$(sed -n 's/^pkg-fmt *= *"\(.*\)"$/\1/p' "$cargo")" = bin ] || fail "$cargo pkg-fmt must be bin, the asset is a raw binary"
repo="$(sed -n 's/^repository *= *"\(.*\)"$/\1/p' "$cargo")"
[ -n "$repo" ] || fail "$cargo has no repository, which { repo } needs"

grep -qxF 'disabled-strategies = ["quick-install"]' "$cargo" \
  || fail "$cargo must turn the quick-install strategy off, the crates.io name playbook is another project's"

while IFS= read -r target; do
  ext="$(ext_of "$target")"
  want="playbook-$version-$target$ext"
  url="$pkg_url"
  url="${url//\{ repo \}/$repo}"
  url="${url//\{ version \}/$version}"
  url="${url//\{ target \}/$target}"
  url="${url//\{ binary-ext \}/$ext}"
  case "$url" in *"{"*) fail "pkg-url keeps a placeholder binstall may not fill: $url" ;; esac
  [ "$url" = "$repo/releases/download/v$version/$want" ] \
    || fail "binstall asks for $url, the workflow uploads $want"
  # mise picks by these words, so every target must carry them.
  case "$target" in
    *linux* | *apple-darwin | *windows*) ;;
    *) fail "$target has no operating system word mise can match" ;;
  esac
  case "$target" in x86_64-* | aarch64-*) ;; *) fail "$target has no architecture word mise can match" ;; esac
done <<<"$targets"

echo "ok: binstall and mise find playbook-<version>-<target> for all $(wc -l <<<"$targets" | tr -d ' ') targets"
