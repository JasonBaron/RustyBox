# Choosing a RustyBox deployment

| Use case | Required | Optional |
|---|---|---|
| Console only | [Standalone Compose](../compose.yaml) and Aurora FTP | Add game sources later |
| Local directories | [Standalone Compose](../compose.yaml) plus [read-only overlay](../compose.local.yaml) | RomM API |
| Demo | [Demo Compose](../compose.demo.yaml) alone | No Xbox or persistent data |
| Existing RustyBox or existing RomM | [Standalone Compose](../compose.yaml), persistent /config, login for shared access | Read-only library mounts or an existing RomM API |
| Deploy from RomM | Reachable RomM, a read token, sufficient scratch space, Xbox FTP, free space and a supported source | Cover transfer, temporary GOD retention for retry |
| New RomM installation | [Full Compose](../compose.full.yaml) with RustyBox, RomM and MariaDB | ROMarr, Prowlarr, SABnzbd and qBittorrent |
| Local GOD transfers | Local library, FTP and free console space | RomM, metadata providers and download services |
| Acquire and import | Choose one owner for downloads. Configure the services it needs. | ROMarr can manage imports alongside RustyBox. Direct RustyBox request handoff remains on the roadmap. |

## Existing stacks

Keep your current definition, network, paths, credentials and database. Follow [upgrade and rollback](installation.md#upgrade-and-rollback). Change only the RustyBox image. The full example is for an empty installation. Combining the two files or pointing a second MariaDB instance at existing storage can damage the deployment.

## Fresh Linux AMD64 install

1. [Build the RustyBox image](installation.md#build-from-the-public-source-archive) or [load a saved image](installation.md#load-a-saved-image). Skip the standalone Compose startup when using this stack. Put `compose.full.yaml` in a new persistent project directory. Other images come from their registries. Use Docker Compose v2 on a standalone host.
2. Choose an empty absolute `STACK_ROOT` for persistent bind mounts. Create the directories below with write access for the selected PUID and PGID. Use dedicated credentials. Run once from the new project directory as the intended file owner.

```bash
set -eu
umask 077
root=/srv/rustybox-stack
mkdir -p "$root"/rustybox/{config,temp,content} "$root"/romm/{library/roms,assets,config} \
  "$root"/{romarr,prowlarr,sabnzbd,qbittorrent,downloads}
(
  set -C
  cat > .env <<EOF
STACK_ROOT=$root
PUID=$(id -u)
PGID=$(id -g)
RUSTYBOX_AUTH_USER=operator
RUSTYBOX_AUTH_PASSWORD=$(openssl rand -hex 24)
DB_PASSWORD=$(openssl rand -hex 24)
DB_ROOT_PASSWORD=$(openssl rand -hex 24)
ROMM_AUTH_SECRET_KEY=$(openssl rand -hex 32)
RUSTYBOX_ROMM_TOKEN=
EOF
)
docker compose -f compose.full.yaml config --quiet
docker compose -f compose.full.yaml up -d --wait
```

3. Use the generated login from your private `.env`. Keep the file and a backup protected. If you use Portainer instead, paste the full YAML into a **new** standalone stack and supply the same variables in its environment. Set `COMPOSE_PROFILES=full` for all seven services where profiles are supported. Confirm the selected services in the stack. For selective startup use Compose with the flags below.
4. Set up the RomM administrator at [RomM](http://127.0.0.1:8089). Configure metadata providers, add the library and run its scan. Create a token with `roms.read` and `platforms.read`. Set `RUSTYBOX_ROMM_TOKEN`, then run `docker compose -f compose.full.yaml up -d --no-deps rustybox` or update the stack. Open [RustyBox](http://127.0.0.1:8088) and index RomM. RustyBox accesses game files over the API. The conversion workspace and Content libraries are separate.
5. Keep all web interfaces on loopback. For remote access use an SSH tunnel for each port or an authenticated HTTPS proxy. Set up authentication on each application before allowing shared access. The database has no host port.

## Optional services

```bash
docker compose -f compose.full.yaml --profile full up -d
# Or choose individual profiles, for example
docker compose -f compose.full.yaml --profile romarr --profile indexers --profile torrent up -d
```

| Profile | Host port | Address inside the stack | Setup |
|---|---|---|---|
| romarr | 6868 | http://romarr:6868 | Set a password and configure RomM credentials for imports. Has write access to the library. |
| indexers | 9696 | http://prowlarr:9696 | Configure indexers and supply its API key to your chosen download manager. |
| usenet | 8090 | http://sabnzbd:8080 | Configure provider, allowed service hostname, API key and downloads under `/downloads/usenet`. |
| torrent | 8091 | http://qbittorrent:8080 | Change the temporary login and use `/downloads/torrents`. No inbound peer port is published. |

ROMarr and both clients see the same `/downloads` paths. Use the addresses above inside Docker and configure credentials in each app. Profiles start containers only. They do not configure accounts, providers, categories, request routing or import automation. Set up one small authorized import and verify it in RomM before scheduling more. Remove unwanted services explicitly when changing profiles.

Back up the stack definition, private environment, bind mounts and named volumes (database, resources and cache). Use a consistent MariaDB backup or stop the stack before copying volumes. Avoid `down -v`. Test restore under a separate project name with separate paths and ports. See [RomM's versioned example](https://github.com/rommapp/romm/blob/5.5.2/examples/docker-compose.example.yml) and [ROMarr setup](https://git.romarr.app/romarr/romarr).
