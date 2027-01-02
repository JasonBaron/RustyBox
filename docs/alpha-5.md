# RustyBox 0.16.0-alpha.5

**Community test build for Linux AMD64 · December 24, 2026 · Source only**

**RomM is optional.** Run RustyBox on its own with read-only game folders mounted in Docker, connect it to the RomM API, or use both. ROMarr is optional too. See [standalone setup](installation.md#local-libraries).

This fork of [WB2024's RustyBox](https://github.com/WB2024/RustyBox) connects a RomM library to an Xbox 360. Try a read-only scan first. For a transfer, choose one game you own, inspect the plan and enable full readback. The installed GOD copy stays on the Xbox after temporary conversion files are cleaned up.

[Docker setup](../README.md#deploy-with-docker-compose) · [Portainer](installation.md#portainer) · [Feedback](../.github/ISSUE_TEMPLATE/alpha-feedback.md) · [Roadmap](roadmap.md)

## What changed since Alpha 4

- Updated the ZIP reader and Rustls after dependency scans. Archive readers reject invalid entry names.
- Added Trivy checks for the source and built image to the container workflow. Limited what gets sent to the Docker build.
- Updated setup, recovery and security guidance. The screenshots use simulated data.

## Verify the source download

Use the named attachment `rustybox-0.16.0-alpha.5-source.zip` and its matching `.sha256` file. The ZIP was exported from commit `25f0353e0ac29617aeca49c2750d0780c0c39095`. GitHub's automatically generated source archives can have different bytes. Run this in the download folder on Linux.

```bash
sha256sum -c rustybox-0.16.0-alpha.5-source.zip.sha256
```

On macOS use `shasum -a 256 -c rustybox-0.16.0-alpha.5-source.zip.sha256`. Compare with the [VirusTotal report](https://www.virustotal.com/gui/file/6c2929a125af664c69a40c22a702c4fad209818acffe28677b859cedac649a75).

```text
6c2929a125af664c69a40c22a702c4fad209818acffe28677b859cedac649a75
```

## Local results on December 24

| Check | Result |
| --- | --- |
| VirusTotal | 0 of 65 vendors flagged the exact ZIP. The report does not cover a Docker image or third-party downloads. |
| Gitleaks and Trivy | No secrets detected in the extracted source. Trivy reported no known vulnerabilities in the Rust lockfile. |
| Linux ARM64 test container | 278 distinct Rust tests passed, 5 ignored. Both JavaScript suites and 3 isolated FTP tests passed separately. |
| Compose | Standalone and all six optional profiles passed configuration checks. |
| Local Linux AMD64 build | Mock health, version, UI, catalog and authentication checks passed under emulation. |
| Trivy image scan | Debian 13.8 packages had 0 critical, 77 high, 130 medium, 143 low and 28 unknown findings. Trivy listed no fixes for the high findings. No secrets detected. |

The [scan policy](../SECURITY.md) allowed this local build. The high findings remain open. Scans are a point-in-time check. Base images and advisory data change, so recheck your build. Keep the service private and use a read-only source.

## Where I need help

On my PeerPressure console with Aurora, [Alpha 5 verified all 63 game files](testing.md#alpha-5-repeat-transfers) after fresh conversions of a RomM ZAR and a bonus disc ZIP. Both repeat sends uploaded zero game bytes. Both Skyrim Legendary Edition disc 1 and the Alan Wake bonus disc launched successfully in Aurora on my PeerPressure Xbox 360. RGH and JTAG feedback is welcome.

In a separate offline test, the same Alpha 5 image started with mock mode off and no RomM configuration. It indexed a synthetic ISO and a ZIP containing the same disc from read-only local folders. Both scans returned the expected title ID, media ID and disc number. The physical Xbox transfers used RomM.

Please share your mod, dashboard, storage type and what happened on the first scan. If you test a repeat send, turn saved checksums off and use full readback. Report how many files matched and how many were uploaded. Stop if the plan would replace anything unexpected. Remove personal details before sharing logs.
