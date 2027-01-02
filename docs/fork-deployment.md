# Preparing a RustyBox release

[Install an existing preview](installation.md) · [Roadmap](roadmap.md) · [Console workflow](console-workflow.md)

## Scope

The development build is **0.16.0-alpha.8**. Its feature baseline is r15. The UI and `/api/status` expose the package version, work milestone and source revision. Use the commit and image ID to identify a specific build. Neither a healthy container nor a file checksum confirms that an application launches on hardware.

## Build and package a preview

Use a clean checkout with Git, Bash, Python 3, Docker and Compose on Linux AMD64. Commit the proposed release first. Keep personal configuration and secrets outside the tree.

```bash
set -e
./scripts/check-release.sh
./scripts/clippy.sh
./scripts/scan-release.sh
docker compose config --quiet
./scripts/check-stack.sh
./scripts/test-docker.sh
probe_env=$(mktemp -d)
python3 -m venv "$probe_env"
"$probe_env/bin/python" -m pip install pyftpdlib==2.2.0
"$probe_env/bin/python" -m unittest discover -s tests -p test_console_probe.py -v
revision=$(git rev-parse HEAD)
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
git archive "$revision" -- Cargo.toml Cargo.lock Dockerfile LICENSE src web data |
  docker build --platform linux/amd64 --build-arg "RUSTYBOX_REVISION=$revision" \
    -t "local/rustybox:$version" -
./scripts/scan-release.sh "local/rustybox:$version"
./scripts/package-preview.sh
```

The package script checks version consistency, the image architecture, revision label and runtime identity. It tests the UI, catalog, login enforcement and health endpoint in temporary containers without network access. It writes the source, compressed Docker image, installation guide, Compose file, license, image ID, revision and checksums to `dist/rustybox-<version>/`. It refuses to overwrite an existing preview. No publication occurs. Retain the complete directory. Verify the manifest independently before loading an image.

## Release candidate gates

| Priority | Requirement | Evidence |
|---|---|---|
| Required for RC | Clean build, tests, authentication, persistent config, backup and rollback from the previous release | CI logs, image ID and independent install and restore record |
| Required for RC | Xbox safety and recovery | Disposable hardware diagnostic, real interrupted game transfer, retry, checksum readback, unchanged second pass and Aurora launch |
| Required for RC | Supported RomM and local workflows, source preservation, explicit confirmation for destructive changes | Test results for each supported format, offline errors, scratch cleanup and wrong-target protection |
| Required for RC | Document known limits, resolve critical defects, review third-party distribution and privacy | Changelog, redacted issue report and reviewed artifact |
| Required if advertised as supported | Full-stack onboarding, emulator and Homebrew workflows | Fresh startup and authenticated import or launch with the exact versions offered |
| Nice to have | More dashboards, themes, extra providers, automatic ROMarr handoff, ARM64 distribution | Track separately on the [roadmap](roadmap.md) |

Use [deployment requirements](stack.md) to determine what to install. Optional services are independent of core release acceptance. Mark unverified integrations experimental.

## Acceptance record

Record the commit, image ID, date, operator, host architecture, dashboard and source type for each rehearsal. Capture job IDs and redacted errors. Record skips explicitly. A fix that changes the build requires a new identity and fresh evidence.

| Check | Pass condition |
|---|---|
| Automated | Formatting, locked Rust tests, browser regressions, FTP probe, version checks and container smoke tests pass. Review ignored tests individually. |
| Clean install | A second operator can load the package, start Compose or Portainer, configure login and open the dashboard using the included guide. |
| Upgrade and rollback | Stop the previous version on a disposable dataset. Copy its complete config. Start the candidate against a copy, check library records, then start the previous image with the restored backup. Verify the original records. |
| Real Xbox | Scan an existing title and manual Homebrew install. Deploy one owned game to an empty test destination. Interrupt a separate transfer, reconnect, retry and read back. Confirm an unchanged second pass and launch in Aurora. |
| RomM and local storage | Check at least one ISO, ZAR and ZIP, stale file, failed download, offline provider and duplicate local copy. Confirm temporary cleanup, preservation of sources and a refused stale delete confirmation. |
| Homebrew | Test one emulator and two cartridge games, settings preservation, one custom skin and rollback. Confirm startup and plugin settings are unchanged. Distinguish staged installers from running software. |
| Support | Document supported architectures, known issues, data migration and restore steps, and how to send a redacted report. No unresolved data-loss, wrong-target, authentication or recovery failure. |

## Before public distribution

- Confirm the source and redistribution terms for bundled data, images, Rust dependencies and the separate abgx360 binary. Include applicable notices, corresponding source and build instructions. Record the pinned [X360Forge source](https://github.com/WB2024/X360Forge/tree/fdb0aeac1e81b51051ec130eef617675b9d5475c/x_tool/abgx360-src). Review public artifacts and repository history for private material.
- Review the candidate with a second tester. Publish known limitations and the tested upgrade path. Keep application installs, activation, reboot and cleanup explicit.
- For a new version, update Cargo.toml, Cargo.lock, README, Compose and installation instructions together. Rebuild and repeat the checks. Avoid reusing an existing release tag.
- In this fork, the [container workflow](../.github/workflows/container.yml) checks pull requests, configured branches and manual runs. In `JasonBaron/RustyBox`, a matching `v<package-version>` tag publishes the tested image under its commit, version and `latest`. A push to `develop` publishes the tested commit and `nightly`. The testing channel updates on pushes. There is no scheduled rebuild or stack deployment. Check package visibility and verify the published image by digest before announcing it.
