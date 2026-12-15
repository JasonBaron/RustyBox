# Fork builds and deployment

Production target: Linux Intel/AMD x86-64 (`linux/amd64`). Mac ARM64 smoke tests do
not establish compatibility with the production server.

## GitHub build

The `Test and publish Intel container` workflow runs on native x64 Ubuntu. It:

1. Runs formatting, the locked Rust suite and the job follower regression.
2. Builds the repository Dockerfile for linux/amd64 and checks image architecture.
3. Starts the image with temporary configuration, no network and mock hardware,
   then runs the application health command.
4. Publishes only after these checks pass. Pull requests do not publish.

Pushes to `main` and `fix/job-progress-and-reconnect`, version tags (`v*`), and manual
workflow runs are enabled. Images use `ghcr.io/jasonbaron/rustybox:sha-<full commit>`.
Version tags also publish the corresponding image tag, e.g. `v0.15.6-jb.1`.
There is deliberately no automatically moving `latest` tag or production deployment.
The package authenticates with the workflow's built-in GITHUB_TOKEN, not a personal
access token. Enable Actions in the fork if GitHub displays a fork workflow prompt.

After the first publish, open the package under the GitHub account's Packages page.
Set package visibility to public for anonymous pulls, or configure GHCR credentials
in Portainer if keeping it private. Repository visibility and package visibility
are separate settings.

## Server candidate and cutover

Wait for a successful workflow, then pull the exact published commit tag on the
Intel server. First run a candidate with a separate config volume and mock mode:

```bash
docker pull ghcr.io/jasonbaron/rustybox:sha-<full-commit>
docker run -d --name rustybox-candidate \
  -p 127.0.0.1:18101:8080 \
  -e RUSTYBOX_TLS_BIND=off -e RUSTYBOX_MOCK=true \
  -v rustybox-candidate-config:/config \
  ghcr.io/jasonbaron/rustybox:sha-<full-commit>
docker exec rustybox-candidate rustybox healthcheck
```

Replace `<full-commit>` in the examples. Test the candidate through an SSH tunnel
or temporary proxy; it is intentionally bound to localhost. Remove the candidate
with `docker rm -f rustybox-candidate` after testing.

Before production cutover, ensure no jobs are active and preserve a consistent
backup of `/opt/games/rustybox/config` (including SQLite WAL/SHM if present), plus
the previous image digest and stack definition. Then update only the RustyBox
service image in the existing `games` Portainer stack. Keep its existing mounts,
port 8101 and Nginx proxy. Set `RUSTYBOX_TLS_BIND=off` because Nginx terminates TLS.
Do not mount production configuration into the candidate or run both instances
against the same SQLite database. Production cutover requires separate approval.

Current changes address job log duplication and browser follower lifecycle.
They do not yet add FTP retry, deployment manifests or RomM integration.
