#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Igor Santos
# SPDX-License-Identifier: Apache-2.0
#
# package-release.sh: writes the release files of one target to dist/.
#
# Usage: TARGET=<triple> VERSION=<x.y.z> BIN_DIR=<dir> EXE=<playbook file> package-release.sh
#
# rust-build.yml in AmplifiedEngineer/workflows builds the playbook binary, then runs this script
# in the repository root with those four variables set. The files are the ones release.yml
# publishes and install.sh, the updater, cargo binstall and the package files download (ADR 0039):
#
#   playbook-<version>-<target>[.exe]   the raw binary, on every target
#   pbdoc-<version>-<target>.tar.gz     the pbdoc helper and NOTICE-pbdoc, on the unix targets
#
# pbdoc is a second package, so this script builds it with the same linker setup as the binary.
set -euo pipefail

: "${TARGET:?TARGET is not set}" "${VERSION:?VERSION is not set}"
: "${BIN_DIR:?BIN_DIR is not set}" "${EXE:?EXE is not set}"

# The bundled converter has a fixed size budget (about 16% over the measured size), so a
# dependency that bloats it fails the build.
readonly MAX_PBDOC_BINARY_BYTES=8388608
readonly MAX_PBDOC_TARBALL_BYTES=4718592

dist=dist
mkdir -p "$dist"

case "$TARGET" in
  *-windows-*) ext=.exe ;;
  *) ext= ;;
esac
cp "$EXE" "$dist/playbook-$VERSION-$TARGET$ext"

# Windows ships the raw playbook binary alone.
if [ -n "$ext" ]; then
  exit 0
fi

case "$TARGET" in
  *-linux-musl)
    # rusqlite's bundled SQLite needs a C compiler, and rust-lld links the result.
    linker_var="CARGO_TARGET_$(echo "$TARGET" | tr 'a-z-' 'A-Z_')_LINKER"
    cc_var="CC_$(echo "$TARGET" | tr '-' '_')"
    export "$linker_var=rust-lld" "$cc_var=musl-gcc"
    ;;
esac

cargo build --release --locked -p pbdoc --bin pbdoc --target "$TARGET"

pbdoc="$BIN_DIR/pbdoc"
case "$TARGET" in
  *-apple-darwin)
    codesign --sign - --force "$pbdoc"
    # grep -q would close the pipe early and fail the pipeline, so read the output first.
    signature="$(codesign -dvv "$pbdoc" 2>&1)"
    grep -q 'Signature=adhoc' <<<"$signature"
    ;;
  *-linux-musl)
    kind="$(file -b "$pbdoc")"
    grep -qE 'static-pie linked|statically linked' <<<"$kind"
    ;;
esac

out="$("$pbdoc" --version)"
[ "${out##* }" = "$VERSION" ] \
  || { echo "::error::pbdoc --version says '$out', not $VERSION." >&2; exit 1; }

archive="$dist/pbdoc-$VERSION-$TARGET.tar.gz"
# bsdtar on macOS adds a ._name AppleDouble entry for a file with extended attributes, which
# the updater refuses. Keep it out.
export COPYFILE_DISABLE=1
mac_flag=()
case "$TARGET" in *-apple-darwin) mac_flag=(--no-mac-metadata) ;; esac
tar ${mac_flag[@]+"${mac_flag[@]}"} -czf "$archive" -C "$BIN_DIR" pbdoc -C "$PWD" NOTICE-pbdoc

# tar -t on macOS hides AppleDouble entries, so read the raw names.
python3 - "$archive" <<'PY'
import sys, tarfile
names = [m.name for m in tarfile.open(sys.argv[1])]
bad = [n for n in names if n.rsplit("/", 1)[-1].startswith("._")]
if bad:
    sys.exit(f"::error::{sys.argv[1]} holds AppleDouble entries: {bad}")
PY

binary_bytes="$(wc -c < "$pbdoc" | tr -d ' ')"
tarball_bytes="$(wc -c < "$archive" | tr -d ' ')"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### pbdoc size, $TARGET"
    echo "- binary: $binary_bytes bytes (limit $MAX_PBDOC_BINARY_BYTES)"
    echo "- tarball: $tarball_bytes bytes (limit $MAX_PBDOC_TARBALL_BYTES)"
  } >> "$GITHUB_STEP_SUMMARY"
fi
status=0
if [ "$binary_bytes" -gt "$MAX_PBDOC_BINARY_BYTES" ]; then
  echo "::error::pbdoc is $binary_bytes bytes on $TARGET, over the $MAX_PBDOC_BINARY_BYTES byte limit." >&2
  status=1
fi
if [ "$tarball_bytes" -gt "$MAX_PBDOC_TARBALL_BYTES" ]; then
  echo "::error::The pbdoc tarball is $tarball_bytes bytes on $TARGET, over the $MAX_PBDOC_TARBALL_BYTES byte limit." >&2
  status=1
fi
exit "$status"
