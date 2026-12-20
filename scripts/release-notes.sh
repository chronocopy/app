#!/usr/bin/env bash
# Prints the CHANGELOG.md section of one version. Fails if there is none.
set -euo pipefail

version=${1:?usage: release-notes.sh <version>}
changelog=$(dirname "$0")/../CHANGELOG.md

notes=$(awk -v heading="## [$version]" '
  index($0, "## ") == 1 { found = index($0, heading) == 1; next }
  found
' "$changelog")

if [ -z "$(tr -d '[:space:]' <<<"$notes")" ]; then
  echo "CHANGELOG.md has no section for $version" >&2
  exit 1
fi
printf '%s\n' "$notes"
