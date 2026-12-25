#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Igor Santos
# SPDX-License-Identifier: Apache-2.0
#
# check-formula-caveats.sh: fails when a Homebrew formula still names usage
# sync or the `pbsync` helper. Both are gone, so the caveats must not send
# users to them.
#
# Usage: check-formula-caveats.sh FORMULA
set -euo pipefail

RETIRED_NAMES=('playbook sync' 'pbsync')

if [ "$#" -ne 1 ]; then
  echo "usage: check-formula-caveats.sh FORMULA" >&2
  exit 2
fi
FORMULA="$1"

if [ ! -f "$FORMULA" ]; then
  echo "::error::$FORMULA does not exist." >&2
  exit 1
fi

for name in "${RETIRED_NAMES[@]}"; do
  if grep -qF "$name" "$FORMULA"; then
    echo "::error::$FORMULA still names \`$name\`, which is gone. Merge the homebrew-tap change first." >&2
    exit 1
  fi
done
