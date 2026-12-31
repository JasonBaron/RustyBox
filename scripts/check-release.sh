#!/usr/bin/env bash
# Offline consistency checks. Run in a checkout or an unpacked source preview.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
locked=$(awk -F'"' '/^name = "rustybox"$/ {getline; print $2; exit}' Cargo.lock)
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$ || $locked != "$version" ]]; then
  echo 'Check the package version in Cargo.toml and Cargo.lock' >&2
  exit 1
fi
if [[ ${GITHUB_REF:-} == refs/tags/* && $GITHUB_REF != "refs/tags/v$version" ]]; then
  echo "Expected tag v$version" >&2
  exit 1
fi
for file in compose.yaml compose.full.yaml compose.demo.yaml README.md docs/installation.md; do
  grep -Fq "local/rustybox:$version" "$file" || { echo "Missing preview image version in $file" >&2; exit 1; }
done
for file in scripts/*.sh; do bash -n "$file"; done
python3 - <<'PY'
from pathlib import Path
import re
for page in [Path("README.md"),*Path("docs").glob("*.md")]:
    for link in re.findall(r"\]\(([^)]+)\)",page.read_text()):
        path=link.split("#")[0]
        if path and ":" not in path and not (page.parent/path).exists():
            raise SystemExit(f"{page} links to missing {path}")
PY
echo "Release files match v$version"
