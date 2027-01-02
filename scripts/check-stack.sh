#!/usr/bin/env bash
# Resolve examples only. Never start services or render the operator's .env.
set -euo pipefail
cd "$(dirname "$0")/.."
unset COMPOSE_PROFILES COMPOSE_FILE RUSTYBOX_PUID RUSTYBOX_PGID
export PUID=1201 PGID=1202
export STACK_ROOT=/tmp/rustybox-check DB_PASSWORD=test-db DB_ROOT_PASSWORD=test-root
export ROMM_AUTH_SECRET_KEY=test-key RUSTYBOX_AUTH_USER=test RUSTYBOX_AUTH_PASSWORD=test-only
export RUSTYBOX_ROMM_TOKEN='' IGDB_CLIENT_ID='' IGDB_CLIENT_SECRET=''
compose=(docker compose --env-file /dev/null -f compose.full.yaml)
if DB_PASSWORD='' "${compose[@]}" config --quiet 2>/dev/null; then
  echo "Stack must refuse an unset DB password" >&2
  exit 1
fi
for profile in base romarr indexers usenet torrent full; do
  flags=()
  if [[ $profile != base ]]; then flags=(--profile "$profile"); fi
  "${compose[@]}" ${flags[@]+"${flags[@]}"} config --format json | python3 -c '
import sys,json
profile=sys.argv[1]
services=json.load(sys.stdin)["services"]
optional={"romarr":"romarr","indexers":"prowlarr","usenet":"sabnzbd","torrent":"qbittorrent"}
expected={"rustybox","romm","romm-db"}
if profile=="full": expected.update(optional.values())
elif profile!="base": expected.add(optional[profile])
assert set(services)==expected, set(services)
assert all(p.get("host_ip")=="127.0.0.1" for s in services.values() for p in s.get("ports",[]))
assert not services["romm-db"].get("ports")
rb=services["rustybox"]
assert rb["environment"]["RUSTYBOX_ROMM_MODE"]=="api"
assert rb["user"] == "1201:1202"
assert {v["target"] for v in rb["volumes"]}=={"/config","/scratch","/data/rustybox"}
print(profile,"OK",len(services),"services")
' "$profile"
done

# Standalone and demo never need the database or any optional service.
unset RUSTYBOX_GAMES_PATH RUSTYBOX_CONFIG_PATH RUSTYBOX_ROMM_MODE RUSTYBOX_ROMM_URL
unset RUSTYBOX_PORT RUSTYBOX_DEMO_PORT RUSTYBOX_IMAGE RUSTYBOX_PULL_POLICY
base=(docker compose --env-file /dev/null -f compose.yaml)
if "${base[@]}" -f compose.local.yaml config --quiet 2>/dev/null; then
  echo "Local overlay must require a games path" >&2
  exit 1
fi
for mode in empty local romm combined demo; do
  dc=("${base[@]}")
  export RUSTYBOX_ROMM_MODE='' RUSTYBOX_ROMM_URL='' RUSTYBOX_ROMM_TOKEN=''
  if [[ $mode == local || $mode == combined ]]; then
    export RUSTYBOX_GAMES_PATH=/srv/games
    dc+=(-f compose.local.yaml)
  elif [[ $mode == demo ]]; then
    dc=(docker compose --env-file /dev/null -f compose.demo.yaml)
  fi
  if [[ $mode == romm || $mode == combined ]]; then
    export RUSTYBOX_ROMM_MODE=api RUSTYBOX_ROMM_URL=https://romm.invalid RUSTYBOX_ROMM_TOKEN=fixture
  fi
  "${dc[@]}" config --format json | python3 -c '
import json, sys
mode = sys.argv[1]
services = json.load(sys.stdin)["services"]
assert list(services) == ["demo" if mode == "demo" else "rustybox"]
service = next(iter(services.values()))
assert service["ports"][0]["host_ip"] == "127.0.0.1"
env = service["environment"]
mounts = {v["target"]:v for v in service.get("volumes", [])}
if mode == "demo":
    assert env["RUSTYBOX_MOCK"] == "true" and service["read_only"]
    assert not mounts and set(service["tmpfs"]) == {"/config:uid=1000,gid=1000,mode=0700", "/tmp"}
else:
    assert service["user"] == "1000:1000"
    assert "/config" in mounts and "RUSTYBOX_MOCK" not in env
    assert (env["RUSTYBOX_ROMM_MODE"]=="api" and bool(env["RUSTYBOX_ROMM_TOKEN"])) == (mode in ("combined","romm"))
    assert ("/data/games" in mounts) == (mode in ("local","combined"))
    if "/data/games" in mounts:
        assert mounts["/data/games"]["read_only"]
        assert not mounts["/data/games"].get("bind",{}).get("create_host_path")
print(mode, "OK")
' "$mode"
done

# Registry installs should work without a local image or a library.
unset RUSTYBOX_ROMM_MODE RUSTYBOX_ROMM_TOKEN RUSTYBOX_GAMES_PATH
for tag in latest nightly "v$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)"; do
  if [[ $tag != latest ]]; then export RUSTYBOX_IMAGE="ghcr.io/jasonbaron/rustybox:$tag"; fi
  docker compose --env-file /dev/null -f compose.ghcr.yaml config --format json | python3 -c '
import json, sys
services = json.load(sys.stdin)["services"]
assert set(services) == {"rustybox"}
rb = services["rustybox"]
assert rb["image"] == "ghcr.io/jasonbaron/rustybox:" + sys.argv[1]
assert rb["user"] == "1000:1000"
assert rb["pull_policy"] == "always" and rb["platform"] == "linux/amd64"
assert rb["ports"][0]["host_ip"] == "127.0.0.1"
assert {v["target"] for v in rb["volumes"]} == {"/config"}
print("registry", sys.argv[1], "OK")
' "$tag"
done
