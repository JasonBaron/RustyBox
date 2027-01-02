#!/usr/bin/env bash
# Run from any directory. Requires Docker; does not need a host Rust installation.
set -euo pipefail
repo_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
docker run --rm \
  -v "$repo_dir:/src:ro" \
  -v rustybox-cargo-cache:/usr/local/cargo \
  -v rustybox-test-target:/target \
  -w /src \
  -e CARGO_TARGET_DIR=/target -e CARGO_PROFILE_TEST_DEBUG=0 -e CARGO_INCREMENTAL=0 \
  rust:1-slim-trixie \
  bash -ec '
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends 7zip util-linux >/dev/null
    for tool in 7z prlimit timeout; do command -v "$tool"; done
    rustup component add rustfmt
    cargo fmt --all --check
    cargo test --locked -j 2
  '
docker run --rm \
  -v "$repo_dir:/src:ro" -w /src \
  node:24-bookworm-slim sh -ec '
    for file in web/js/*.js web/js/pages/*.js; do node --check "$file"; done
    node tests/job_follower.mjs
    node tests/console_inventory.mjs
    node tests/first_run.mjs
    node tests/content_health.mjs
    node tests/app_artwork.mjs
    node tests/artwork_generator.mjs
  '
