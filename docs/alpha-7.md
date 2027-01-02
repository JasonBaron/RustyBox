# Alpha 7 development notes

Based on the Alpha 6 preview. Test this branch separately before upgrading a shared stack.

## Local content

- Packages with multiple explicit destinations must match each target by a unique filename, ignoring case. Extra readme files and PC utilities are excluded from that mapping. Ambiguous matches and duplicate destinations stop installation.
- ZIP validation distinguishes mislabeled RAR and 7z files from unreadable ZIP data. The 128 MiB limits still apply. A known zero-byte instruction marker is ignored only for an explicit list of Aurora skins.
- Open **Content → Library health** for counts by local path and catalog check. A single file can have different install rules for multiple entries. Use **Check local files** to refresh the results. The first check after upgrade revalidates the old mappings.
- RomM HTTP 404 paths appear separately. Restore missing files or reconcile the original entries in RomM, then reindex in RustyBox. Compare regions and disc numbers before substituting another edition.

## Omni360 and application artwork

Open **Homebrew → Dashboards → Omni360 → Review**. Review downloads only [Omni360.xex from v0.50.0-beta](https://github.com/JustGillin/omni360/releases/tag/v0.50.0-beta). RustyBox checks the release size and SHA-256 before caching it and checks again before install. A matching executable is skipped. A different build stays in place. Use Omni360’s own updater for an existing installation.

In Aurora File Manager, open `Hdd1:/Apps/Omni360/Omni360.xex`. Boot settings stay unchanged. Scan the Apps folder in Aurora, then use **Homebrew → Scan existing files → Application artwork** to choose a [stock or custom cover](application-artwork.md). Verify both dashboards and repeat the same review to confirm it skips matching covers.

## Omni360 download folders

**Homebrew → Import file → Ports** accepts a local Xbox 360 ZIP or 7z package. For example, `Example.zip` targets `Hdd1:/Ports/Example`. Review the file list first. **Scan existing files** checks Ports alongside Apps, Homebrew and Emulators. Each uses its own folder under Hdd1. Dashboards share Apps. If you customized **Omni360 → Downloads**, compare your settings with the destination in Review. RustyBox does not read or change those settings.

## AnyLink360

The Homebrew page shows the installer path for staged Manager packages. Open it in Aurora’s File Manager. The installer handles plugin configuration. Back up the active loader configuration before following the [upstream installation guide](https://github.com/Tupapa2712/AnyLink360#install).

## Verification before release

Check a read-only content library and compare the distinct path count with the individual catalog warnings. Inspect the proposed destination for each file. Verify that a mislabeled archive, ambiguous executable and oversized package all stay blocked. Confirm setup instructions on a console with only the staged installer. Keep the prior image and configuration backup for rollback.
