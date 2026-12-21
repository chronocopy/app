#!/usr/bin/env bash
# Try chronocopy with your own config.local.toml.
#
#   scripts/try.sh             a guided tour: check, repo init, diff, backup, snapshots, status
#   scripts/try.sh <command>   any chronocopy command, e.g. scripts/try.sh versions docs
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
config=${CONFIG:-$root/config.local.toml}
export PATH="$PATH:/opt/homebrew/opt/rustup/bin"

if [ ! -f "$config" ]; then
  echo "No config at $config. Create one, then edit it:" >&2
  echo "  cargo run -- --config '$config' config init" >&2
  exit 1
fi

# To stderr, so that `scripts/try.sh --json ...` stays one JSON document.
echo "Building (a few seconds, longer the first time)…" >&2
cargo build --release --manifest-path "$root/Cargo.toml" >&2
chronocopy() { "$root/target/release/chronocopy" --config "$config" "$@"; }

if [ $# -gt 0 ]; then
  chronocopy "$@"
  exit
fi

# Exit code 2 means "finished with warnings": show them and go on.
step() {
  printf '\n\033[1m== chronocopy %s\033[0m\n' "$*"
  chronocopy "$@" || [ $? -eq 2 ]
}

step config check
chronocopy snapshots >/dev/null 2>&1 || step repo init

printf '\n\033[1m== chronocopy diff\033[0m (last 15 lines; nothing is copied)\n'
preview=$(chronocopy diff) || [ $? -eq 2 ]
tail -n 15 <<<"$preview"

# With no changes, the total is the only line.
if [[ $preview == "To transfer: 0 files"* ]]; then
  echo "Nothing has changed since the last backup, so there is nothing to copy."
else
  printf '\nCopy these files now? [y/N] '
  read -r answer || answer=
  if [[ $answer != [yY]* ]]; then
    echo "Stopped. Nothing was backed up."
    exit
  fi
  step backup --progress
fi

step snapshots
step status
step check --quick

cat <<'EOF'

Now change, add or delete a file in the source folder, run this script again, and then try:

  scripts/try.sh ls
  scripts/try.sh versions 'docs/path/to/file'
  scripts/try.sh restore --date latest --to ~/chronocopy-restore --dry-run
  scripts/try.sh restore --version '~1' --to ~/chronocopy-restore 'docs/path/to/file'
  scripts/try.sh restore --deleted --to ~/chronocopy-restore
EOF
