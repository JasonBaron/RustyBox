#!/usr/bin/env bash
# Package the committed source and the matching, already-built AMD64 image.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
./scripts/check-release.sh
revision=$(git rev-parse HEAD)
[[ -z $(git status --porcelain --untracked-files=normal) ]] || { echo "Commit or set aside pending changes before packaging." >&2; exit 1; }
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
image="local/rustybox:$version"
base="rustybox-$version"
out="dist/$base"
[[ ! -e $out ]] || { echo "Already exists: $out" >&2; exit 1; }
image_id=$(docker image inspect -f '{{.Id}}' "$image")
[[ $(docker image inspect -f '{{.Os}}/{{.Architecture}}' "$image") == linux/amd64 ]]
./scripts/smoke-image.sh "$image" "$revision"
mkdir -p dist
stage=$(mktemp -d dist/.preview.XXXXXXXX)
mkdir "$stage/source" "$stage/bundle"
git archive --prefix="$base/" "$revision" -- \
  Cargo.toml Cargo.lock .coveragerc sonar-project.properties Dockerfile compose.yaml compose.ghcr.yaml compose.full.yaml compose.local.yaml compose.demo.yaml .env.example .dockerignore .gitignore .github/FUNDING.yml .github/workflows/container.yml \
  LICENSE README.md SECURITY.md .github/ISSUE_TEMPLATE data docs Images scripts src tests web | tar -xf - -C "$stage/source"
bundle="$stage/bundle"
printf '%s\n' "$revision" > "$bundle/REVISION"
cp "$bundle/REVISION" "$stage/source/$base/"
# The standalone guide points to the extracted source for further reading.
python3 - "$bundle/INSTALL.md" "$base" <<'PY'
import pathlib,re,sys
guide=pathlib.Path("docs/installation.md").read_text()
guide=re.sub(r"(\]\()(?!(?:https?://|#))", lambda m: m.group(1)+sys.argv[2]+"/docs/", guide)
pathlib.Path(sys.argv[1]).write_text(guide)
PY
cp LICENSE compose.yaml compose.ghcr.yaml compose.full.yaml compose.local.yaml compose.demo.yaml .env.example "$bundle/"
printf '%s\n' "$image_id" > "$bundle/IMAGE_ID"
COPYFILE_DISABLE=1 tar -C "$stage/source" -czf "$bundle/$base-source.tar.gz" "$base"
docker image save "$image" | gzip -1 > "$bundle/$base-linux-amd64.tar.gz"
[[ $(docker image inspect -f '{{.Id}}' "$image") == "$image_id" ]] || { echo "Image changed during export" >&2; exit 1; }
(
  cd "$bundle"
  gzip -t ./*.tar.gz
  if command -v sha256sum >/dev/null; then
    sha256sum REVISION IMAGE_ID INSTALL.md LICENSE compose.yaml compose.ghcr.yaml compose.full.yaml compose.local.yaml compose.demo.yaml .env.example ./*.tar.gz > SHA256SUMS
    sha256sum -c SHA256SUMS
  else
    shasum -a 256 REVISION IMAGE_ID INSTALL.md LICENSE compose.yaml compose.ghcr.yaml compose.full.yaml compose.local.yaml compose.demo.yaml .env.example ./*.tar.gz > SHA256SUMS
    shasum -a 256 -c SHA256SUMS
  fi
)
mv "$bundle" "$out"
# Only discard the temporary git archive created by this invocation.
python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1])' "$stage/source"
rmdir "$stage"
echo "Private preview prepared in $out"
