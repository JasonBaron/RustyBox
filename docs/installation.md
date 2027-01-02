# Install, upgrade and roll back RustyBox

Use Docker Engine on Linux AMD64 with the Compose plugin, Komodo or Portainer. Run commands on the Docker host. No registry pull is required for a saved image.

**RomM is optional.** Run RustyBox on its own with read-only game folders mounted in Docker, connect it to the RomM API, or use both. ROMarr is optional too. See [Local libraries](#local-libraries) or [RomM API](#romm-api) below.

For a new installation with RomM and optional download clients, use the [full stack guide](stack.md). Existing stacks should follow the upgrade section below.

## Get the image

### Pull from GitHub Container Registry

For a new installation, save [compose.ghcr.yaml](../compose.ghcr.yaml) as `compose.yaml` in an empty directory. The [quick start](../README.md#deploy-with-docker-compose) uses this file. Choose `ghcr.io/jasonbaron/rustybox:latest` for releases, `ghcr.io/jasonbaron/rustybox:v0.16.0-alpha.7` to pin Alpha 7, or `ghcr.io/jasonbaron/rustybox:nightly` to test builds from `develop`.

If you already use the repository’s local Compose file, keep your volumes, ports and credentials. Set both values in your existing private `.env` before following [upgrade and rollback](#upgrade-and-rollback).

```dotenv
RUSTYBOX_IMAGE=ghcr.io/jasonbaron/rustybox:latest
RUSTYBOX_PULL_POLICY=always
```

### Build from the public source archive

The current source builds `local/rustybox:0.16.0-alpha.8`. The saved image example below uses the published Alpha 7 bundle.

Verify the SHA-256 against the published checksum, unzip the source and enter the extracted directory. Run the [Docker build and deployment steps](../README.md#deploy-with-docker-compose). The build downloads Rust dependencies, Debian packages and pinned abgx360 source. Keep the source separate from persistent data. For Portainer, build on the target node before adding the stack.

### Load a saved image

This option applies only to a separately supplied image bundle. The public source ZIP does not contain a Docker image.

Place the preview files in a fresh directory. Compare the checksum manifest with the copy supplied by the maintainer through a trusted channel. Run from that directory.

```bash
sha256sum -c SHA256SUMS
docker image load -i rustybox-0.16.0-alpha.7-linux-amd64.tar.gz
docker image inspect local/rustybox:0.16.0-alpha.7 \
  --format '{{.Os}}/{{.Architecture}} {{index .Config.Labels "org.opencontainers.image.revision"}}'
```

Expect `linux/amd64` and the commit in `REVISION`. Check the loaded image ID against the included `IMAGE_ID` file with `docker image inspect --format "{{.Id}}" local/rustybox:0.16.0-alpha.7`. The bundle also contains a source archive. Extract it for the Compose file, scripts and full guides.

```bash
tar -xzf rustybox-0.16.0-alpha.7-source.tar.gz
cd rustybox-0.16.0-alpha.7
```

## Non-root setup

Alpha 8 defaults to UID and GID 1000. Create writable bind directories before running Compose. For the default config path, run `mkdir -p -m 700 config` as the intended owner. If that user's numeric IDs differ, set `RUSTYBOX_PUID` and `RUSTYBOX_PGID` in the standalone stack's private `.env` to the values of `id -u` and `id -g`. The full stack uses `PUID` and `PGID`. Older Compose files need an explicit `user: "UID:GID"` on the RustyBox service for custom IDs.

Before moving from Alpha 7, stop RustyBox and [back up its config](#upgrade-and-rollback). Check the owner of the config directory, existing database files, writable destinations and conversion scratch. Grant the chosen account access only to its own writable paths. Keep game sources read-only. Verify the mounts without starting the app by running the following with your updated Compose file.

```bash
docker compose run --rm --no-deps --entrypoint sh rustybox -ec '
  id
  test "$(id -u)" -ne 0
  test -w /config
  if test -d /scratch; then test -w /scratch; fi
'
```

## Fresh installation

1. Pick one persistent installation directory. Keep the same Compose project and config path across upgrades. For a local build or an offline image, use the source folder’s `compose.yaml`. For registry pulls, use the registry file described above.
2. Follow [non-root setup](#non-root-setup) for nightly builds. By default the server writes to `./config`. To use another location, set `RUSTYBOX_CONFIG_PATH` in a private `.env` file to a dedicated absolute host path. For a large library, map a separate writable path to `/scratch` and set `RUSTYBOX_TEMP_DIR=/scratch`. Review peak temporary space for each transfer.
3. For Xbox only, leave both sources unset. For local games, follow the overlay steps below and keep both files in every Compose command. For direct RomM access set all three variables below. Keep credentials outside source control and restrict the permissions on `.env`.
4. In the persistent directory run the commands below.

```bash
docker compose config --quiet
docker compose up -d --wait
docker compose exec -T rustybox rustybox healthcheck
docker compose exec -T rustybox rustybox --version
docker compose logs --tail=30 rustybox
```

Open [the UI](http://127.0.0.1:8088). On another computer, use an SSH tunnel such as `ssh -N -L 8088:127.0.0.1:8088 user@docker-host`. Set a login in **Settings → Security**. You can also set both `RUSTYBOX_AUTH_USER` and `RUSTYBOX_AUTH_PASSWORD` before launch. Environment credentials take priority. Keep access private. For a reverse proxy, use authenticated HTTPS and route to the container on a shared private network or the host loopback binding. The browser drive feature needs a secure browser context.

### First run

Open **Dashboard → Get started with RustyBox**. Choose **Connect Xbox** to test FTP and save the console without a library. Use **Scan console** to inventory games. You can add sources later. Existing installations can expand **Setup guide** or open **#dashboard?setup** to see all options. The guide never launches a scan or transfer on its own.

To try the interface without a console, run `docker compose -p rustybox-demo -f compose.demo.yaml up -d --wait` and open [the demo](http://127.0.0.1:18088). Remove it with `docker compose -p rustybox-demo -f compose.demo.yaml down`. Run the demo file alone. Never point it at real data.

### RomM API

Set these values in the stack environment or `.env`. The base URL must be reachable from inside the container. A Docker service name requires a shared network. Use a token with `platforms.read` and `roms.read`.

```dotenv
RUSTYBOX_ROMM_MODE=api
RUSTYBOX_ROMM_URL=https://romm.example.org
RUSTYBOX_ROMM_TOKEN=replace-with-a-read-token
```

Recreate the container after changing environment values. Open **Settings → RomM library → Index ZAR and ISO**. Use **Index all including ZIP** when needed. Check unavailable files in the job results. See [RomM API setup](console-workflow.md#romm-api-library) for HTTP range requirements and [emulator transfers](content-and-updates.md#emulators-and-romm) for other platforms.

For optional [Xbox folder imports to RomM](console-workflow.md#optional-romm-storage), the configured API token needs ROM write permission. Keep the read-only token for ordinary catalog and download use.

### Local libraries

Place [compose.local.yaml](../compose.local.yaml) alongside [compose.yaml](../compose.yaml). Set `RUSTYBOX_GAMES_PATH=/srv/games` in the project’s private `.env`, using your existing absolute host path. The overlay refuses to create a missing directory. Leave RomM values unset for local-only use.

```bash
docker compose -f compose.yaml -f compose.local.yaml config --quiet
docker compose -f compose.yaml -f compose.local.yaml up -d --wait
```

For a single-file Portainer stack, uncomment the read-only games mount in the base file and replace `/srv/games` with the existing host path. Keep the config volume.

Open **Dashboard → Add local library**. Select the matching type and add the path **inside the container**. For example, if the host has `/srv/games/isos`, add `/data/games/isos` as **ISO games**.

| Folder contents | Library type |
| --- | --- |
| ISO or XISO images | ISO games |
| ZAR files or ZIP files containing disc images | Xbox 360 archives |
| Games on Demand title folders | GOD games |

Scan the library and confirm the title in **Games**. Use **Console** to compare it with the Xbox. Give writable access only to dedicated destinations. See [configuration](configuration.md) for file ownership, [drive agent](drives-and-import.md) for remote disks and [USB tools](usb-and-extras.md) for optional devices.

### Komodo

For Alpha 8, check [directory ownership](#non-root-setup) on the managed host first.

For an existing Git-backed stack, use a registry image with `pull_policy: always` or load the matching local image on the managed Docker host. Update only the RustyBox image in the linked Compose source, leaving the project name, volumes and environment unchanged. Pull the linked repo in Komodo and confirm the expected revision.

Before upgrading, check for active transfers and back up the configuration. For a single-service deployment, select only `rustybox`. Use `--no-deps` and `--pull never` for a local image. If the stack has `--no-recreate`, temporarily replace that flag with `--no-deps` while other deployments are idle. Keep stack teardown disabled. Restore the original flags afterward.

Verify the running container's image ID against the local build and check `/api/status` for the expected version. Check the library paths and console list. To roll back, revert the image pin and repeat the same single-service procedure.

### Portainer

1. For a new standalone stack, paste [compose.ghcr.yaml](../compose.ghcr.yaml) in **Stacks → Add stack → Web editor**. For an offline installation, load the image on the node first and use [compose.yaml](../compose.yaml). Set `RUSTYBOX_CONFIG_PATH` to an absolute path, for example `/srv/rustybox/config`. Set any other environment values in Portainer.
2. For an existing stack, save its definition and follow the backup procedure below. Change only the RustyBox image or its `RUSTYBOX_IMAGE` variable. Preserve existing mounts, network, port mappings, proxy labels and secrets. Leave automatic re-pull off for a locally loaded image.
3. Deploy or update the stack. Check the container health, startup revision and UI version. If the stack has multiple services, verify the others have retained their previous definitions.

## First console check

Enable FTP in Aurora. Add the console and its Aurora path under **Console**. Start with a read-only scan and compare one title and disc with the actual Xbox. **Self-test** writes temporary files. Run it only when ready for a console write. Review a small, noncritical transfer before attempting a batch. See [console workflow](console-workflow.md).

## Upgrade and rollback

1. Wait for active jobs to finish. Record the current image ID, immutable tag, mounts, stack definition and environment. Keep the previous image available. Load the new image under its own tag.
2. Stop **only RustyBox** in Portainer, or use `docker compose stop rustybox`. With the service stopped, back up the entire config directory, including any SQLite WAL and SHM files. Protect the backup as it contains credentials.
3. For the default Compose path, use the example below from the persistent directory. Replace `./config` with the actual bind path if different. Use an account with access to all files. Store a separate copy off the deployment host.

```bash
umask 077
backup="$PWD/rustybox-config-$(date -u +%Y%m%dT%H%M%SZ).tar.gz"
tar -C ./config -czf "$backup" . && tar -tzf "$backup" >/dev/null
```

4. After verifying the backup, change the image tag and start the service. For Compose, update `RUSTYBOX_IMAGE` in `.env` and run `docker compose up -d --wait --no-deps rustybox`. Confirm version, login, library counts, job history and a read-only scan. Never run two instances against the same config.
5. If checks fail, stop RustyBox. Preserve the failed config separately. Restore the backup into a **new empty directory** with original ownership and permissions. Point the original stack at that directory and the previous image. Restart and repeat the checks. Keep the failed copy for diagnosis. Restoring configuration cannot undo transfers or deletions in game storage or on the Xbox.
