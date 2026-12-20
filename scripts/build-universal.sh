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
target/universal/chronocopy --version
