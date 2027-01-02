<p align="center"><img src="Images/banner.png" alt="RustyBox" width="100%"></p>

# RustyBox for Xbox 360

**0.16.0-alpha.8 · Development build · Linux AMD64 · Docker**

[**♥ Sponsor JasonBaron**](https://github.com/sponsors/JasonBaron) · [**☕ Support WB2024, original RustyBox creator**](https://buymeacoffee.com/succinctrecords)

[![Build and scans](https://github.com/JasonBaron/RustyBox/actions/workflows/container.yml/badge.svg?branch=develop)](https://github.com/JasonBaron/RustyBox/actions/workflows/container.yml?query=branch%3Adevelop) [![Coverage](https://github.com/JasonBaron/RustyBox/actions/workflows/jetrel-coverage.yml/badge.svg?branch=develop)](https://github.com/JasonBaron/RustyBox/actions/workflows/jetrel-coverage.yml?query=branch%3Adevelop) · [Build and scan details](#build-and-scan-details)

**Start with just an Xbox.** Connect to Aurora and scan the console without setting up a library. Add local folders, RomM or both whenever you want to send games. ROMarr is optional.

Pick a game, see which discs are already on your Xbox, and review exactly where each file will go. RustyBox can unpack a ZAR or ZIP, build a Games on Demand (GOD) package in temporary storage, transfer it over FTP and read the files back to verify them.

[Alpha 8 checklist](docs/alpha-8.md) · [Alpha 7 notes](docs/alpha-7.md) · [Deploy](#deploy-with-docker-compose) · [Komodo](docs/installation.md#komodo) · [Portainer](docs/installation.md#portainer) · [RomM](docs/installation.md#romm-api) · [Roadmap](docs/roadmap.md) · [Feedback](#what-id-like-you-to-test) · [Security](SECURITY.md)

![Console showing installed games, missing discs and items needing review](Images/alpha-console.png)

*Alpha 5 in mock mode. The console, storage, game files and metadata shown here are simulated.*

## Why I built this fork

I started out repasting my 360 and ended up trying to solve a very specific problem. I wanted to keep my games compressed in RomM and send one to the Xbox without keeping an ISO and a GOD copy on my server.

[WB2024’s original RustyBox](https://github.com/WB2024/RustyBox) gave me a starting point. I've put roughly 300–400 hours into this fork with help from AI, including work on RomM integration, transfer recovery, web and library safeguards, and testing on my own Xbox.

**My only console runs PeerPressure with Aurora.** I especially want feedback from anyone with an RGH or JTAG console, a different dashboard, or USB storage. This is an alpha. Back up your configuration and start with one noncritical title.

## Build and scan details

| Channel | Docker image | Where to check |
| --- | --- | --- |
| Published preview | `ghcr.io/jasonbaron/rustybox:latest` | [Release notes](https://github.com/JasonBaron/RustyBox/releases) |
| Development | `ghcr.io/jasonbaron/rustybox:nightly` | [Nightly builds and Trivy reports](https://github.com/JasonBaron/RustyBox/actions/workflows/container.yml?query=branch%3Adevelop) |
| Exact build | `ghcr.io/jasonbaron/rustybox:sha-<full-commit>` | [Published images and digests](https://github.com/JasonBaron/RustyBox/pkgs/container/rustybox) |

Open **Help** for your installed version and revision. Match that revision to a workflow run. The summary shows the build platform, Clippy diagnostics and separate Trivy results for the source and runtime image. [Coverage](https://github.com/JasonBaron/RustyBox/actions/workflows/jetrel-coverage.yml) runs separately. A passing build can still have open advisories.

**Recorded Alpha 8 baseline** · [Build e78c451](https://github.com/JasonBaron/RustyBox/actions/runs/53315064089) passed 285 Rust and 29 browser tests. Trivy reported zero source findings, zero image secrets, zero critical and 78 high image matches across 24 distinct advisories. None of those high matches had a listed fix. See the [package breakdown and candidate checklist](docs/alpha-8.md) for context. Check the matching run for newer builds.

## Deploy with Docker Compose

**Extracted games on your Xbox?** The development build can [import a folder containing default.xex](docs/console-workflow.md#import-an-extracted-game-from-the-xbox) as a local GOD or ISO. RomM ISO storage is optional. Use Console to send the GOD back after reviewing the plan.

**Testing Alpha 8?** The nightly image runs as UID/GID 1000 by default. Follow the [non-root setup](docs/installation.md#non-root-setup) before switching an existing stack. The quick start below uses the published release.

Use the [prebuilt Docker image](https://github.com/JasonBaron/RustyBox/pkgs/container/rustybox) on Linux AMD64. For a fresh install, run these commands in an empty directory with Docker and the Compose plugin installed. The server keeps your settings in `./config` and listens on `127.0.0.1:8088`.

```bash
curl -fL https://github.com/JasonBaron/RustyBox/releases/download/v0.16.0-alpha.7/compose.ghcr.yaml -o compose.yaml
docker compose config --quiet
docker compose up -d --wait
docker compose exec -T rustybox rustybox --version
```

The [registry Compose file](compose.ghcr.yaml) defaults to `latest`. To select another image, set `RUSTYBOX_IMAGE` in the same directory’s `.env` file, then run `docker compose up -d --wait` again.

| Image | When to use it |
| --- | --- |
| `ghcr.io/jasonbaron/rustybox:latest` | Follow the current release, including prereleases. |
| `ghcr.io/jasonbaron/rustybox:v0.16.0-alpha.7` | Stay on Alpha 7. |
| `ghcr.io/jasonbaron/rustybox:nightly` | Test successful builds from pushes to `develop`. |

Already running RustyBox? [Back up the config](docs/installation.md#upgrade-and-rollback) and keep your existing mounts and ports. If switching from a local image, change `pull_policy: never` to `pull_policy: always` for registry pulls. For offline use, [download the Alpha 7 image and checksums](https://github.com/JasonBaron/RustyBox/releases/tag/v0.16.0-alpha.7).

<details>
<summary>Build locally or use the offline image</summary>

Use the development source directory with Docker Engine and the Compose plugin on Linux AMD64. The first build needs internet access. If you have a saved image, [load it](docs/installation.md#load-a-saved-image) and skip the build. For an existing stack follow [upgrade and rollback](docs/installation.md#upgrade-and-rollback).

```bash
set -eu
image=local/rustybox:0.16.0-alpha.8
mkdir -p -m 700 config
revision=$(cat REVISION 2>/dev/null || git rev-parse HEAD 2>/dev/null || echo local)
docker build --platform linux/amd64 --build-arg "RUSTYBOX_REVISION=$revision" -t "$image" .
docker compose config --quiet
docker compose up -d --wait
docker compose exec -T rustybox rustybox healthcheck
docker compose exec -T rustybox rustybox --version
```

</details>

1. Open [RustyBox](http://127.0.0.1:8088) on the host. For a remote server, use `ssh -N -L 8088:127.0.0.1:8088 user@docker-host`. Set a login under **Settings → Security** before sharing access. Keep the UI and console FTP private.
2. Open the Dashboard setup guide. Choose **Xbox only** to skip library setup. To add games, use [RomM API access](docs/installation.md#romm-api) with a read token or [mount a local library read-only](docs/installation.md#local-libraries). RomM needs no shared drive. Allow temporary space for the download, extracted image and GOD output.
3. Enable FTP in Aurora. Add the Xbox under **Console**, run a read-only scan, and check the console address, title, disc and destination before sending anything. Leave replacement and repair off for a first test.

The standalone service keeps settings in `./config`. Keep that folder outside disposable source checkouts when upgrading. For a persistent path, Portainer, upgrades or rollback, see the [deployment guide](docs/installation.md). The [optional full stack](docs/stack.md) includes RomM and profiles for additional services. Its configuration checks do not establish end-to-end compatibility.

<details>
<summary>Try the demo without an Xbox</summary>

From the source directory, build or load the local image and run this instead of starting the persistent service. Open [the demo](http://127.0.0.1:18088) and try Games, Console and Jobs. The demo has a separate project and disposable storage. Use only simulated data.

```bash
docker compose -p rustybox-demo -f compose.demo.yaml up -d --wait
```

After testing, run `docker compose -p rustybox-demo -f compose.demo.yaml down`.

</details>

## What I'd like you to test

- **Setup:** Could you get from Docker to a first scan using these instructions? Where did you get stuck?
- **Console compatibility:** Which mod, dashboard and drive did you use? Did the game appear and launch?
- **Repeat transfers:** With full readback enabled and saved checksums off, start a fresh second send of the same source. Did it skip every file? If checksums differ, stop and save the redacted job summary before considering a repair.
- **What next:** Would a combined library and console view, emulator setup, Aurora customization or ROMarr handoff save you the most time? What am I missing?

Reply in the community thread where you found RustyBox. The [feedback template](.github/ISSUE_TEMPLATE/alpha-feedback.md) lists useful details. Remove credentials, IP addresses, personal paths and console identifiers. Report security concerns [privately](SECURITY.md).

[Alpha 5 hardware results](docs/testing.md#alpha-5-repeat-transfers) cover a RomM ZAR and a bonus disc ZIP. Two fresh repeat sends verified all 63 files and uploaded zero game bytes. Both Skyrim Legendary Edition disc 1 and the Alan Wake bonus disc launched successfully in Aurora on my PeerPressure Xbox 360. I’d especially appreciate RGH and JTAG feedback. See the [roadmap](docs/roadmap.md).

## Screenshots

**Games** groups copies by title ID and flags duplicates and multi-disc titles.

![Mock Games library showing ISO and GOD copies, duplicates and disc counts](Images/alpha-games.png)

<details>
<summary>Dashboard, storage and library status</summary>

![Mock dashboard with library counts, available storage and items needing attention](Images/alpha-dashboard.png)

</details>

## Security and library safeguards

- Login supports Argon2 password hashing and HTTP-only session cookies. Login is optional until configured. The supplied Compose files bind web ports to loopback.
- The library and archive code checks paths, rejects unsafe links in supported workflows and limits extraction. Local content deletion checks the selected writable copy again before removal.
- Transfer plans identify the console and destination. Use full readback when integrity matters. Matching sizes alone do not verify file contents.
- CI runs Trivy on the source, Rust lockfile and built image before publishing. SonarQube checks `main` separately. See [scan policy and limitations](SECURITY.md). Review external packages and only use media you are authorized to manage.

## Diagnose transfers

Follow a job with `docker logs --since 15m -f <container>`. RustyBox reports capacity, conversion, verification, retries and recovered bytes. The [recovery diagnostic](docs/transfer-reliability.md#recovery-diagnostic) uses generated data and requires an explicit write flag.

## Customize the sidebar

Use **Settings → Sidebar shortcuts** to show Torrents and choose which optional tools appear in navigation and dashboard shortcuts. Changes apply to the whole server. Hidden pages remain accessible through Quick find. See [navigation](docs/interface.md#navigation).

## Choose a workflow

Open **System → Help** in RustyBox or bookmark `/#help`. Search by task, file type or feature, then follow the links to setup, transfer verification or recovery. Help works offline with the app and includes tools hidden from the sidebar.

| Goal | Where to start |
|---|---|
| Use RomM as the library of record | Enable [RomM API mode](docs/console-workflow.md#romm-api-library) for metadata and downloads without a shared disk. Start with **Index ZAR and ISO**. Include ZIP separately. |
| Use local storage | Mount a library read-only, add its container path in [Libraries](docs/libraries.md), then scan. [Games](docs/interface.md) groups copies by title ID. |
| Send or repair games | [Console](docs/console-workflow.md) lists disc and source alternatives. GOD copies directly. Supported images and archives convert in temporary storage. Review free space and choose optional Aurora cover transfer. |
| Recover a transfer | Inspect [Jobs and verification](docs/transfer-reliability.md). Check the destination and retry unfinished work. A folder on the Xbox alone does not establish a checksum match. |
| Manage trainers and mods | [Content](docs/content-and-updates.md) checks local downloads and scans an online Xbox. Review validation failures, installed paths and available updates. Deleting a writable local copy requires confirmation. |
| Add emulators or customize Aurora | [Homebrew](docs/content-and-updates.md#emulators-and-romm) supports reviewed app uploads, cartridge transfers from RomM, skins, Omni360, Series360 and AnyLink360 Manager. Dashboard activation and plugin setup stay manual. |
| Label installed applications | [Application artwork](docs/application-artwork.md) includes 48 offline covers, custom images and verified updates for Aurora and Omni360. |

Other tools include [image conversion](docs/conversion.md), [drive management](docs/drives-and-import.md), [title updates](docs/content-and-updates.md#title-updates), [Wanted](docs/wanted.md), [torrents](docs/torrents.md) and [USB tools](docs/usb-and-extras.md). The default stack has no host device access.

## Preview limits

- A RomM catalog entry can reference an unavailable file. Review HTTP 404 results at the source. Compressed archives can take time to index.
- Cartridge batches accept up to 50 files and 128 MiB before and after extraction. Each ZIP must contain one supported cartridge. Check emulator compatibility yourself.
- Catalog outages can leave cached entries out of date. Review the source, version and destination before installing. RustyBox does not launch downloaded software.
- See [testing](docs/testing.md) for automation coverage and open hardware checks. Use media you are authorized to manage.

## Credits and license

RustyBox was created by [WB2024](https://github.com/WB2024). This fork builds on [the original RustyBox project](https://github.com/WB2024/RustyBox) and retains its [MIT license and copyright notice](LICENSE). [iso2god-rs](https://github.com/iliazeus/iso2god-rs) and [xdvdfs](https://github.com/antangelo/xdvdfs) provide conversion and filesystem support. The Docker build includes [abgx360](https://github.com/WB2024/X360Forge/tree/fdb0aeac1e81b51051ec130eef617675b9d5475c/x_tool/abgx360-src) as a separate program. See the [distribution checklist](docs/fork-deployment.md#before-public-distribution).

RustyBox is independent of Microsoft. Xbox and Xbox 360 are Microsoft trademarks.

[Sponsor JasonBaron](https://github.com/sponsors/JasonBaron) · [Buy WB2024 a coffee](https://buymeacoffee.com/succinctrecords)
