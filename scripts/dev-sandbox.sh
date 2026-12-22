#!/usr/bin/env bash
# A throw-away world under target/dev/ to try chronocopy on. It never touches your real config.
# Safe to run again: it only creates what is missing.
set -euo pipefail
cd "$(dirname "$0")/.."

sandbox=$PWD/target/dev
config=$sandbox/config.toml
mkdir -p "$sandbox/docs" "$sandbox/nas"
[ -f "$sandbox/docs/hello.txt" ] || echo hello >"$sandbox/docs/hello.txt"
[ -f "$config" ] ||
  printf 'repo = "%s/nas/repo"\nhost = "dev"\n[[source]]\nname = "docs"\npath = "%s/docs"\n' \
    "$sandbox" "$sandbox" >"$config"
[ -f "$sandbox/nas/repo/repo.toml" ] || cargo run --quiet -- --config "$config" repo init
