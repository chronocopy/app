#!/usr/bin/env bash
# Builds the Apple Silicon binary at target/aarch64-apple-darwin/release/chronocopy and signs it.
# The release workflow uses this too, so there is one build recipe.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --locked --release --target aarch64-apple-darwin
binary=target/aarch64-apple-darwin/release/chronocopy
# cargo leaves the binary only linker-signed. macOS keeps a privacy permission (NAS, Documents, ...)
# only for a binary with a real signature, so scheduled runs would ask again every time. The
# identifier must stay the same.
codesign --force --sign - --identifier com.chronocopy.cli "$binary"
codesign --verify --strict "$binary"
"$binary" --version
