#!/usr/bin/env bash
# Runs the tests against a real Samba server (tests/smb) on a machine that is not Linux, such as a Mac with
# Docker Desktop: inside a privileged Linux container that has Rust, Docker's command line and the cifs client.
#
#   scripts/smb-test.sh                    all of them
#   scripts/smb-test.sh a_share_that_fills one test, by part of its name
#
# The first run builds the image and compiles the project, which takes a few minutes; later runs reuse both.
set -euo pipefail
cd "$(dirname "$0")/.."

docker info >/dev/null 2>&1 || { echo "Docker is not running. Start Docker Desktop first." >&2; exit 1; }

image=chronocopy-smb-test
docker build -q -t "$image" - >/dev/null <<'DOCKERFILE'
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends cifs-utils sudo && rm -rf /var/lib/apt/lists/*
COPY --from=docker:cli /usr/local/bin/docker /usr/local/bin/docker
DOCKERFILE

# The tests give the Samba container a folder to share. The Docker daemon resolves that path on its own
# side, so it has to be the same folder here and there: a folder inside the Docker VM, shared by path.
share=/var/tmp/chronocopy-smb
docker run --rm --privileged --network host \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -v "$share:$share" -e TMPDIR="$share" \
  -v "$PWD":/src -w /src \
  -v chronocopy-smb-target:/target -e CARGO_TARGET_DIR=/target \
  -v chronocopy-smb-cargo:/usr/local/cargo/registry \
  "$image" cargo test --test smb -- --ignored --test-threads=1 "$@"
