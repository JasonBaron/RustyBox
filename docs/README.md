# RustyBox documentation

[Required services and optional Compose profiles](stack.md)

The [main README](../README.md) covers what RustyBox is and how to get started. These pages go deeper.

## Using RustyBox

| Page | What's in it |
|---|---|
| [Installation](installation.md) | Docker Compose, first-run checklist, the drive agent, updating, backups, building from source. |
| [Console workflow](console-workflow.md) | RomM API setup, archive indexing, deploy, repair and Aurora artwork. |
| [Transfer reliability](transfer-reliability.md) | Checksums, recovery and retry. |
| [Library audit](library-audit.md) | Read-only archive and disc comparison. |
| [Configuration reference](configuration.md) | Environment variables, flags, files, ports, USB access. |
| [The interface](interface.md) | Navigation, quick find, themes, what each page shows. |
| [Libraries](libraries.md) | Libraries, folders, primary folders, scanning, Fix misplaced items, tidy. |
| [Drives and import](drives-and-import.md) | The Xbox hard drive through the drive agent, comparing and mirroring, import, tidy rules. |
| [Conversion](conversion.md) | ISO to GOD and back, extract and pack, ISO checking. |
| [Console](console.md) | Aurora over FTP: scan, send, replace, browse, self-test. |
| [Discover](discover.md) | Browsing IGDB with filters (genre, theme, mode, series, developer…), a game's full page, shelves. |
| [Wanted (Usenet and torrents)](wanted.md) | Searching indexers, SABnzbd, the quality profile, importing finished downloads. |
| [Torrents](torrents.md) | qBittorrent, torrent indexers, picking files from `.torrent` files. |
| [Content and updates](content-and-updates.md) | Mods, trainers, homebrew, cheats, saves, title updates. |
| [USB and extras](usb-and-extras.md) | Bad Avatar sticks, backups, notifications, scheduled scans. |
| [IGDB](igdb.md) | Cover art and game details. |
| [Dashboards](integrations.md) | JSON endpoints for Glance and other dashboards. |

## For developers

| Page | What's in it |
|---|---|
| [Xbox formats](xbox-formats.md) | Title IDs, STFS, GOD, XEX and ISO details RustyBox relies on. |
| [Preview and release](fork-deployment.md) | Package a build, test it and review publication requirements. |
| [Testing](testing.md) | What is tested for real, what is simulated, and the safety nets in `cargo test`. |
| [Console management roadmap](roadmap.md) | Release priorities, integration backlog and acceptance tests. |
| [Plan and decisions](plan.md) | Design decisions, milestones and release notes. |
