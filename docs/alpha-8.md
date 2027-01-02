# Alpha 8 candidate checklist

Record the commit, AMD64 image digest and hardware used for each check. Repeat affected checks after changing the candidate.

## Required for this alpha

- [ ] Run release consistency, Rust, browser, Python FTP, coverage and strict Clippy checks. Review the current SonarQube results and open security findings. Confirm the HTTPS listener works with a clean configuration.
- [ ] Scan the source and final image. Triage high severity findings by advisory and affected feature. Block on secrets, critical CVEs and high CVEs with a listed fix. Review outstanding risks before publishing.
- [ ] Test a clean Xbox-only install, local directories and optional RomM. Upgrade a copy of an Alpha 7 config, confirm library settings survive, then rehearse a rollback using its backup.
- [ ] Run a read-only inventory, interrupt an upload mid-file, check the resume offset and verify a fresh pass with zero uploads. Include a local ZIP and a RomM ZAR. Verify a real disconnect independently of an in-app cancellation.
- [ ] Launch both games on hardware. Check that startup settings and other titles remain intact. Record dashboard, loader and console variation. Document missing coverage such as native RomM ZIP delivery.
- [ ] Review release notes, redistribution terms and privacy. Publish the tested digest with version-specific pull and rollback instructions only after approval.

- [ ] Exercise [XEX import](console-workflow.md#import-an-extracted-game-from-the-xbox) on a real extracted game. Verify the original remains intact, reinstall the GOD and confirm it launches in Aurora.
- [ ] Test an opt-in ISO upload to a disposable RomM library, including duplicate handling, a permission failure and discovery after a library scan.

## Storage during upgrades

Mount the private server configuration at `/config`. Back it up while the service is stopped. The process user must own the database and key files so it can restrict their permissions. Check that the same user can create a scratch directory in `RUSTYBOX_TEMP_DIR` and that sufficient space is visible inside the container. Check this explicitly on pooled filesystems. Keep read-only source mounts read-only. Avoid recursive ownership changes on shared libraries.

The console index lives at `/<drive>/RustyBox/index.json`. It is separate from launchable applications. Preserve it when updating a dashboard.

## Scan baseline

The initial AMD64 preview on Debian 13.8 had 78 high severity package matches for 24 distinct CVEs. A clean trixie-slim scan reproduced 53 matches. Four util-linux advisories repeated across eleven binaries each. The other 25 matches came from 7zip, fdisk and its library, ncurses, curl and Kerberos dependencies. There were no fixed versions listed for those high findings in that scan. Recheck the actual release digest.

Review the archive reader first because it handles externally supplied bytes. Limit the decoder to 7z format, bound time, memory and output, and keep credentials out of the child environment. Run the container unprivileged. Keep direct USB administration optional. Track the [Debian 7zip](https://security-tracker.debian.org/tracker/source-package/7zip) and [util-linux](https://security-tracker.debian.org/tracker/source-package/util-linux) updates. Rebuild and rescan when fixes ship.

## Later work

Test the companion on hardware. Existing read-only installations should continue working without additional credentials.
