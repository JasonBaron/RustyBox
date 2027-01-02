#!/usr/bin/env bash
# Temporary configuration only. No host network, host directories or devices.
set -euo pipefail
cd "$(dirname "$0")/.."
image=${1:?Specify the image tag or digest}
revision=${2:?Specify the source revision used for the build}
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
[[ $(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image") == "$revision" ]] || {
  echo "Unexpected image revision" >&2; exit 1;
}
[[ $(docker image inspect --format '{{.Config.User}}' "$image") == "1000:1000" ]] || {
  echo "Expected non-root RustyBox runtime" >&2; exit 1;
}
container=
cleanup() {
  if [[ -n $container ]]; then docker rm -fv "$container" >/dev/null; fi
}
trap cleanup EXIT
start() {
  container=$(docker run -d --network none --read-only --tmpfs /config:uid=1000,gid=1000,mode=0700 --tmpfs /tmp \
    -e RUSTYBOX_TLS_BIND=off -e RUSTYBOX_MOCK=true "$@" "$image")
  docker exec "$container" sh -ec 'test "$(id -u)" = 1000 && test -w /config && test -w /tmp' || {
    docker logs "$container" >&2
    return 1
  }
  for attempt in {1..30}; do
    if docker exec "$container" rustybox healthcheck >/dev/null 2>&1; then return; fi
    sleep 1
  done
  docker logs "$container" >&2
  exit 1
}
request() {
  docker exec "$container" bash -ec 'exec 3<>/dev/tcp/127.0.0.1/8080
    printf "GET %s HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n" "$1" >&3
    cat <&3' smoke "$1"
}
start
docker exec "$container" rustybox --version | grep -Fx "rustybox $version"
request /api/status | python3 -c '
import sys,json
status=json.loads(sys.stdin.buffer.read().split(b"\r\n\r\n",1)[1])
if status["version"]!=sys.argv[1] or status["revision"]!=sys.argv[2] or status["mock"] is not True:
    raise SystemExit("Unexpected runtime version, revision or mode")
print("Mock API",status["version"],status["build"],status["revision"])
' "$version" "$revision"
for path in / /api/consoles /api/libraries /api/homebrew; do
  response=$(request "$path")
  [[ $response == HTTP/*" 200 "* ]] || { echo "Failed GET $path" >&2; exit 1; }
done
cleanup
container=
start -e RUSTYBOX_AUTH_USER=smoke -e RUSTYBOX_AUTH_PASSWORD=isolated-test-only
response=$(request /api/status)
[[ $response == HTTP/*" 401 "* ]] || { echo "Expected login protection" >&2; exit 1; }
echo "Health, version, UI, catalog and authentication checks passed"
