#!/usr/bin/env bash
# Resolve examples only. Never start services or render the operator's .env.
set -euo pipefail
cd "$(dirname "$0")/.."
unset COMPOSE_PROFILES COMPOSE_FILE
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
assert {v["target"] for v in rb["volumes"]}=={"/config","/scratch","/data/rustybox"}
print(profile,"OK",len(services),"services")
' "$profile"
done
