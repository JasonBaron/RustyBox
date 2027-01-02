#!/usr/bin/env bash
# Run the Rust checks against the locked dependencies, including the test targets.
set -euo pipefail
cd "$(dirname "$0")/.."
docker run --rm \
  -v "$PWD:/src:ro" -w /src \
  -v rustybox-cargo-cache:/usr/local/cargo \
  -v rustybox-test-target:/target \
  -e CARGO_TARGET_DIR=/target -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_INCREMENTAL=0 \
  rust:1-slim-trixie bash -ec '
    rustup component add clippy
    cargo clippy --locked --workspace --all-targets -j 2 --message-format=short -- \
      -D clippy::correctness -D clippy::suspicious
  '
