# RustyBox 0.16.0-alpha.6

New Year testing build for Linux AMD64. [Installation and rollback](installation.md) · [Feedback](../.github/ISSUE_TEMPLATE/alpha-feedback.md)

## What's changed

- The Dashboard offers Xbox-only setup, local folders and RomM. You can mix sources. Open **Setup guide** on an existing installation or visit **#dashboard?setup**.
- A standalone deployment starts with an empty configuration. The local Compose overlay requires an existing folder and mounts it read-only. A separate demo uses simulated data and disposable storage.
- The optional Homebrew catalog pins [AnyLink360 Manager 6.1.0](https://github.com/Tupapa2712/AnyLink360/releases/tag/v6.1.0) and checks its SHA-256 on download and reuse. The Manager is fetched only on request. RustyBox leaves plugin selection, boot configuration and activation to you.
- Existing deployments can keep their paths and credentials. No database migration is introduced by this update.

## Test before sharing

1. Back up the stopped instance and keep the previous image. Upgrade by changing only the RustyBox tag. Check version, login, console and library counts.
2. Check first run separately with a new configuration. Try a console scan without any library, then add one read-only folder. Check a known title and disc. With RomM, start with **Index ZAR and ISO**, then include ZIP.
3. Compare one small transfer against the console, interrupt a noncritical job and retry. Start a fresh second send with full readback enabled, saved checksums disabled and repair off. Expect matching files and zero uploaded game bytes. Confirm the game launches in Aurora.
4. Report the host, mod, dashboard, source type and redacted job results. Prior [Alpha 5 hardware tests](testing.md#alpha-5-repeat-transfers) describe the previous build.

Keep the web UI and FTP private. The demo has no persistent mounts. Use simulated data only. Test external services and hardware separately.
