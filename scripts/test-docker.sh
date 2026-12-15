#!/usr/bin/env bash
# Run from any directory. Requires Docker; does not need a host Rust installation.
set -euo pipefail
repo_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
docker run --rm \
  -v "$repo_dir:/src" \
  -v rustybox-cargo-cache:/usr/local/cargo \
  -v rustybox-test-target:/src/target \
  -w /src \
  rust:1-slim-trixie \
  bash -c 'rustup component add rustfmt && cargo fmt --all --check && cargo test --locked -j 1'
docker run --rm \
  -v "$repo_dir:/src:ro" -w /src \
  node:24-bookworm-slim node tests/job_follower.mjs
