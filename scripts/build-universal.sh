#!/usr/bin/env bash
# Builds one binary for Apple Silicon and Intel Macs at target/universal/chronocopy.
# The release workflow uses this too, so there is one build recipe.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --release --target "$target"
done
mkdir -p target/universal
lipo -create -output target/universal/chronocopy target/{aarch64,x86_64}-apple-darwin/release/chronocopy
# lipo leaves the Intel half unsigned and the other half only linker-signed. macOS keeps a privacy
# permission (NAS, Documents, ...) only for a binary with a real signature, so scheduled runs would
# ask again every time. The identifier must stay the same.
codesign --force --sign - --identifier com.chronocopy.cli target/universal/chronocopy
codesign --verify --strict target/universal/chronocopy
target/universal/chronocopy --version
