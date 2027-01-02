#!/bin/sh
# Run in the Node test container. Keep dependency installs off the read-only source mount.
set -eu
deps=$(mktemp -d)
trap 'rm -rf "$deps"' EXIT
cp tests/ui/package*.json "$deps/"
npm ci --prefix "$deps" --ignore-scripts --no-fund --no-audit >&2
export NODE_PATH="$deps/node_modules"
for file in web/js/*.js web/js/pages/*.js; do node --check "$file"; done
node --test "$@" tests/*.mjs
