# Alpha 7 development notes

Based on the Alpha 6 preview. Test this branch separately before upgrading a shared stack.

## Local content

- Packages with multiple explicit destinations must match each target by a unique filename, ignoring case. Extra readme files and PC utilities are excluded from that mapping. Ambiguous matches and duplicate destinations stop installation.
- ZIP validation distinguishes mislabeled RAR and 7z files from unreadable ZIP data. The 128 MiB limits still apply. A known zero-byte instruction marker is ignored only for an explicit list of Aurora skins.
- Open **Content → Library health** for counts by local path and catalog check. A single file can have different install rules for multiple entries. Use **Check local files** to refresh the results. The first check after upgrade revalidates the old mappings.
- RomM HTTP 404 paths appear separately. Restore missing files or reconcile the original entries in RomM, then reindex in RustyBox. Compare regions and disc numbers before substituting another edition.

## AnyLink360

The Homebrew page shows the installer path for staged Manager packages. Open it in Aurora’s File Manager. The installer handles plugin configuration. Back up the active loader configuration before following the [upstream installation guide](https://github.com/Tupapa2712/AnyLink360#install).

## Verification before release

Check a read-only content library and compare the distinct path count with the individual catalog warnings. Inspect the proposed destination for each file. Verify that a mislabeled archive, ambiguous executable and oversized package all stay blocked. Confirm setup instructions on a console with only the staged installer. Keep the prior image and configuration backup for rollback.
