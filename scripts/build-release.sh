#!/usr/bin/env bash
# Builds the Apple Silicon binary at target/aarch64-apple-darwin/release/chronocopy and signs it.
# The release workflow uses this too, so there is one build recipe.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=11.0
# Keeps the build machine's folders out of the binary. Set here, not in Cargo.toml, where the key would
# need a newer cargo than `rust-version` asks for.
export CARGO_PROFILE_RELEASE_TRIM_PATHS=object
cargo build --locked --release --target aarch64-apple-darwin
binary=target/aarch64-apple-darwin/release/chronocopy
# cargo leaves the binary only linker-signed. macOS keeps a privacy permission (NAS, Documents, ...)
# only for a binary with a real signature, so scheduled runs would ask again every time. The
# identifier must stay the same.
codesign --force --sign - --identifier com.chronocopy.cli "$binary"
codesign --verify --strict "$binary"
"$binary" --version
