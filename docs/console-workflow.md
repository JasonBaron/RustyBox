# Console inventory and on-demand deployment

The Console Games page groups sources and console folders under one game (Title
ID), with expandable disc/package rows. With archive sources, the default is **All game libraries**. A saved library filter
takes precedence. The RomM filter includes local alternatives for matching Title IDs. Use Sources to switch views. Search, filters and expanded game rows are
kept for the browser session. Selection is disc/package based, with a parent
checkbox for a game's available sources and a review step before deployment.

Each disc exposes its source library, relative path, package path when applicable,
Media ID, physical source bytes and console evidence. When multiple source
releases exist for a disc, the user selects the intended one. Known missing discs
and mixed Media IDs are flagged for review. A cached title folder without package
metadata is labelled "Title found; disc unverified". Rescan after upgrading to
populate package-level metadata. Matching packages show only the locations where that disc and Media ID were
found. An unknown or different Media ID needs review. The scan alone does not
verify content. Deployment history records size and checksum results separately.

The game checkbox reflects partial selection and ignores unavailable discs.
Changing consoles or library scope clears the selection. Search and filters keep
it, with a hidden count and **Show selected** to review the full batch. **Select
missing discs** skips titles flagged for review. Search includes Media IDs,
library names, package names and console paths.

Each console folder has separate copy and removal actions. Copy requires a
writable local GOD library. Removing a folder deletes its entire contents,
including saves or add-ons inside it. Review the specific path and file count
before confirming.

GOD title directories containing multiple packages are expanded using STFS
headers, not merely counted as one disc. Selecting one package transfers only
that container and its associated `.data` files. Selecting several packages from
the same source title folder coalesces into one source request. Separate ISO discs
can share one physical title destination and retain distinct GOD containers.
Installation-only, multiplayer, DLC and mandatory-content disc roles are not yet
classified automatically; the deployment plan warns about this limitation.

## One deployment job

1. Resolve selected library/folder sources to the provider-neutral `Loc` interface.
2. Prefer healthy GOD packages, then disc images, then archives. Console sends
   `exact_source: true` to honor the selected copy. Older API clients omitting
   the flag can still reuse a GOD package for an ISO with matching Title ID,
   Media ID and disc number.
3. If conversion is needed, estimate converted output and preflight console space.
4. Check temporary storage. Local ISOs are read directly, preserving the source;
   remote agent-backed ISOs are copied to scratch in bounded 1 MiB chunks.
5. Convert one ISO at a time to GOD. Confirm Title ID, Media ID, disc and basic
   generated-part availability. Preserve the exact planned destination layout.
6. Transfer through the verification/retry pipeline. Preserve source files and
   existing unrelated console content.
7. Remove that job's disposable ISO/GOD scratch files. Do not register generated
   scratch output as a new permanent library entry.
8. Refresh console package inventory and merge file-level deployment evidence.

Conversion requires a seekable source and finalized GOD hash/header output. This
implementation bounds memory and temporary storage; it does not stream an
unfinished GOD package directly to FTP or place an entire ISO in RAM. By default failed or
cancelled jobs attempt to remove their own scratch directory. A retry may need to
convert the selected ISO again.

## Connection and cached inventory (r9)

The Console page checks FTP login and binary mode on entry and every 30 seconds
while visible. **Check again** retries immediately. The probe uses the saved
profile, creates no files and skips a console with an active or queued job.
Offline means the FTP service was unreachable or timed out. Login failure,
other FTP errors and a busy console have separate states.

Search, source selection, deployment history and profile editing remain
available offline. Browsing, self-test, refresh, file changes, transfers and
verification require a connection. The last successful scan stays visible
after failure. Rescan to clear a stale warning before using the repair shortcuts.
**Check on console** in Games opens the title across sources. Compare can open
the same inventory filtered to the first library.

## Verify or repair a GOD disc

1. Select discs and choose **Verify selected**. For a repair, use **Repair
   selected** or **Repair all incomplete**. All three start with a comparison.
   Bulk repair uses the entire current library scope regardless of search,
   preferring healthy matching GOD, then ISO, then archive sources. Ambiguous
   copies and unknown releases need manual review. Run separate batches for
   different destination roots or layouts.
2. Review the package paths, scratch estimate and readback time. The estimate
   assumes 4 MiB/s. Verification reads matching-size files in full and compares
   SHA-256. Conversion may take additional time and runs again during repair.
   The default writes only local job history. **Update RustyBox.json** opts in
   to saving verified entries and clearing missing or differing entries for
   the selected packages. Valid interrupted index updates can be recovered on
   a write. Unknown files in reserved slots block the write and are preserved.
3. In Jobs, expand each report for the missing and differing paths. The job
   can finish successfully with differences. **Review repair** checks capacity.
   **Start repair** queues the actual changes. The worker checks the live
   package headers and contents again. It keeps other discs and saves and
   leaves the console running. The byte count can change if files changed
   after verification. Run a final verification to confirm the result.

The original deployment flow remains available for new or missing discs.

Expand the game on **Console**, select the disc and the intended source and
confirm its Media ID. Open **Review deployment** and check the destination.

- **Reuse saved checksums for matching files** checks the current source,
  the private RustyBox cache, the title's `RustyBox.json` and the live file
  size. The first run verifies existing files and creates the index. Without
  XCRC, this can mean downloading each file once. Missing parts are uploaded.
  Verified entries are saved every eight files and at the end of the disc.
- **Full checksum readback** reads the source and Xbox files again. Use this
  after external edits or when investigating corruption. Reuse by itself
  cannot detect a same-size external edit on the console.
- **Repair files in this folder** lets the selected source replace conflicting
  game files at this destination after verification. Keep **Replace** off to
  preserve copies elsewhere. Direct GOD repair reserves missing and resized files plus
  one staging slot for matching-size replacements. Conversions reserve the
  estimated full output until staging completes. A retry clears permission to overwrite and any post-copy action.

For a partial install choose the matching GOD source, keep **After successful
deployment** on **None**, and select Repair if you want to correct differing
parts. Without Repair or Replace, a conflicting file stops that item.
Scans do not upload, repair or generate checksums for existing installations.
A cached checksum is historical evidence. The deployment log separates
fresh checks, saved matches and size-only checks.

## ZAR and ZIP sources

1. Keep the source mount read-only. Set `RUSTYBOX_TEMP_DIR=/data/rustybox/temp`
   or choose another writable folder outside your game libraries. Allow about
   twice the expanded image size plus 1 GiB reserve for one disc.
2. In **Settings > RomM library**, refresh the catalog and click **Scan archives**.
   This creates or rescans the read-only Xbox 360 archive library at the
   configured RomM mount. Follow the scan job and open the library for errors.
   Without RomM, use **Libraries > New library > Xbox 360 archives**, add a
   mounted folder, and choose **Scan now**.
3. **Games > ZAR or ZIP** shows indexed archive copies. On **Console**, choose
   **All game libraries**, expand a game and choose the source for each disc.
   Check the Media ID before selecting a different release. Review the
   temporary storage estimate and destination before starting.
4. For the first transfer, leave replacement off and choose **None** after copy.
   Check the transfer log and launch the game on the console. Keep existing
   ISOs until you have verified the archive and tested the discs you rely on.

The local scanner reads Xbox 360 execution headers. It can group a mounted
archive with an ISO or GOD even if RomM has not matched the path. Indexing
does not verify a whole archive. A ZAR must contain a game tree with root
`default.xex` in the [rom-converto ZAR format](https://github.com/DevYukine/rom-converto/blob/main/crates/rom-converto-lib/src/zar/format.rs). Extraction checks
SHA-256, builds a temporary XDVDFS ISO and removes the expanded tree. Rebuilding
a playable image does not reproduce the original disc byte for byte.

Each ISO or XISO in a stored or deflated ZIP gets its own selectable row.
The first scan can take several minutes. A deflated image may require reading
gigabytes to reach the Xbox header. RustyBox caches successful header reads
while the archive size and modification time stay unchanged. A
suffix such as `/@1` is the member index. Only the selected member is extracted
to a fixed scratch path. Its length and CRC must match. Nested archives,
encrypted ZIPs, split archives and archive sources on remote agents are unsupported.
Limits per ZIP are 4,096 entries and 16 disc images. Images are capped at 12 GiB.
ZAR trees are limited to 100,000 nodes. Use the library view to inspect files
that did not yield a game header.

Archive deployments share one staging queue. The app removes the temporary
ISO after GOD conversion and the GOD after transfer. By default failure or cancellation
triggers cleanup of that job's scratch folder. In Docker logs, look for
`archive_scan`, `archive_stage_started`, `archive_stage_verified`,
`ftp_file_checked` and `archive_cleanup_complete`.

## Temporary storage

Set `RUSTYBOX_TEMP_DIR` to a writable container path on storage with room for one
working disc. For a writable volume mounted at `/data/rustybox`, use the following setting.

```yaml
environment:
  RUSTYBOX_TEMP_DIR: /data/rustybox/temp
```

The fallback is `/config/conversion-temp`. Space checks include estimated output,
a staged remote ISO when needed, and a 1 GiB reserve. A local ISO does not need a
second source copy. Successful jobs remove their owned child directory. Source
libraries can remain read-only.

On startup and every six hours, RustyBox checks the configured temporary directory
for abandoned conversions. Cleanup requires a generated `send-` directory name, a
matching `.rustybox-conversion-v1` marker at least 24 hours old and an exclusive
lock on the marker. Active conversions, symlink entries and unmarked directories
from earlier versions are skipped. This cleanup never contacts the console.

## Removing a library copy

In **Games**, expand a title and choose **Delete ISO** or **Delete GOD** beside
the specific copy. The same actions are available in the cover view. In an ISO
or GOD library, use **Delete** on one row or select visible writable copies and
choose **Delete selected**. Review the library and full paths before confirming.

- An ISO deletion targets the selected file. A GOD deletion removes all game
  discs in the selected title folder. It preserves save, add-on and title update
  folders. Indexed size can exceed the actual space recovered.
- Deletion is permanent. Read-only originals should remain mounted read-only.
  Deleting a library copy leaves copies on the Xbox alone. Removing metadata
  with **Remove info** leaves game files in place.
- RustyBox checks the reviewed index entries again and refuses deletion when a
  console send holds the same source. Wait for that send to finish before retrying.

## Jobs and recovery

Jobs shows 25 rows per page. Open a job to search its log, filter by steps or
issues and retries, page through 150 lines at a time, or save the retained log.
Scrolling up pauses following. Choose **Jump to latest** to resume. Each job
keeps a window of 800 recent events, including progress updates. It also
keeps up to 800 older steps, messages, errors and results separately. Progress
ticks do not use that extra space. Previously expired events cannot be restored.

For container diagnostics, run this on the Docker host.

```sh
docker logs --since 15m --timestamps -f rustybox
```

Look for `job_created` and `job_status` with the same `job` ID. A
`job_cancel_requested` line records a cancellation request without identifying
the caller. During deployment, `ftp_file_checked` records the file number,
bytes, attempt, verification and skip status. `ftp_attempt_failed` records the
error code and retry decision. Use the Jobs page for file names and details.
Container output starts when this build starts and follows Docker log retention.

During a console upload, the three estimates cover the current file, the current
source item (one ISO or one selected GOD set) and the batch. The batch includes
the remaining bytes of the current item plus estimates for later items at the
current average rate. Future conversions can change the actual size. These
estimates cover uploading. Allow additional time for conversion, verification,
retries and the final rescan. The overall job progress bar also includes other
stages, so its percentage can differ from the fraction of bytes uploaded.

**Remove** clears a finished job from history, including its log and retry
selection. Use **Failed** and the checkbox in the table header to select all
failed jobs on the current page. **Remove selected** asks for confirmation.
Running and queued jobs cannot be removed. This operation leaves deployment
records and game files in place. Save the log before removal if needed.

**Settings → Transfers and storage** shows the configured working directory
and retention limits. **Settings → Conversion** controls the number of workers
for on-demand ISO conversion as well as regular conversions.

For console sends started with r3 or later, RustyBox saves the selection and
item outcomes in SQLite. After a restart, interrupted jobs appear as failed.
Recovery requires a retained job record and a saved selection. Older jobs
can still be reviewed. Start those transfers again from **Console**.

Use **Pause** on a running transfer in Jobs. RustyBox waits for the next upload
file boundary and keeps the console reserved. **Resume** reconnects and checks
the file list, completed files and free space. **Earlier** and **Later** move
queued transfers on the same console. Stopping a transfer keeps completed files.

1. Open a failed or cancelled send and select one item or **All unfinished items**.
2. Choose **Review retry**. Verify the sources, destinations and capacity.
3. Start a separate job. RustyBox excludes completed items and disables repair,
   replacement, artwork and dashboard actions on a transfer retry. If the console
   address or planned source or destination changed, review a new plan from
   **Console**. A partial conversion starts over.

After upgrading, reload the console page and reselect any pending RomM
items if their previous selection is stale. RustyBox now derives the internal
item ID from SHA-256. For non-ZIP downloads it checks a supplied
`sha256_hash` first and only uses `sha1_hash` when SHA-256 is absent.
A mismatch stops the transfer. ZIP hashes can describe the extracted
payload, so they are not applied to the archive bytes.

**Keep converted GOD files if the transfer fails** is optional for RomM API
files with a modification timestamp or a supplied SHA-256 or SHA-1 checksum. RustyBox computes a SHA-256
digest of the generated tree and holds an exclusive lock during use.
A failed upload can reuse the conversion for 24 hours. Retry checks the tree
again and checks the file version with RomM. Successful jobs remove their output.
The cleanup task runs on startup and every six hours. Expired files can remain
on disk until the next sweep. Keep the temporary directory private and writable.

## RomM cover art for Aurora

In **Console → Edit**, set Aurora's folder to the FTP directory containing
`Aurora.xex` and `Data/GameData`. Use `Game` if your dashboard exposes that alias.
Refresh and index RomM. In **Review deployment** or the final **Start repair**
review, choose **RomM cover art for Aurora**.

- **Leave covers alone** is the default.
- **Add missing covers** preserves existing files.
- **Add or replace covers and keep backups** compares the existing cover,
  verifies a temporary upload by full readback and keeps a changed original
  as `rb<TITLEID>-<job in hex>.bak` next to the cover.

Only successful game items are eligible. RustyBox uses the selected RomM
record or a unique indexed API match by title ID. It converts the front cover
to a [GC asset](https://github.com/jrobiche/xbox360-aurora-developer-documentation/blob/main/docs/aurora-0.7b.2r1655-assets/README.md)
once per title. Portrait covers get a plain back and spine. Writing a cover requires one matching
`Data/GameData/<TITLEID>_<record ID>` directory. With multiple matches,
**Add missing covers** reports success if every matching record has a
nonempty cover file. Otherwise RustyBox flags the conflict without writing.
Replacement always requires a unique match.
RustyBox leaves ambiguous folders, backgrounds, screenshots and the Aurora
database alone.

If a new title has no record yet, run a **content scan in Aurora**, then open
the original transfer in **Jobs → Retry artwork only**. This uses the original
cover policy and does not resend game files. A RustyBox inventory refresh
cannot create an Aurora record. An artwork warning leaves the game result intact.

### Sync covers for games already on the Xbox (r11a)

Open **Console → Games → Sync artwork…** while the Xbox is online and idle.
If you selected discs, only the matching titles are checked. With no selection,
the review checks **all eligible installed titles**, including games hidden by
filters. Clear the list to pick individual games. Expand **Skipped games** to
see missing matches, multiple RomM records for one title ID or missing covers.

**Sync covers** fills missing covers by default. Choose **Back up and replace
different covers** to refresh changed artwork. The job checks the selected
games against the Xbox again before writing. It uses the Aurora folders and
backup rules above, downloads no game archives and leaves game files, saves
and dashboard state alone. Check **Jobs** for each title's result. If Aurora
has no record yet, scan content in Aurora and run **Sync artwork…** again.

### Unavailable RomM files (r11b)

Expand **Settings → RomM library → Unavailable files** to see the catalog
paths that returned HTTP 404. Indexing retries them each time they are in
scope and groups repeated 404s in the job summary. Check the files on the
RomM mount before rescanning the Xbox 360 platform in RomM. Index again in
RustyBox after restoring files or updating the catalog.

## API additions

- `GET /api/consoles/{id}/artwork` reviews installed titles against indexed
  RomM records. `POST` to the same endpoint with the returned `revision`, a
  nonempty `titles` array of eligible title IDs and `mode` set to `missing` or
  `replace`. A changed inventory or mapping requires a new review.
- `GET /api/consoles/{id}/status` returns `state` and `checked` without a scan.
- `POST /api/consoles/{id}/verify` takes `selection` and optional `save_index`
  (default false). Supply exact library items, selected GOD package paths,
  `checksum_readback: true` and `targets` keyed by item ID. Each target has a
  scanned package `path`, `media_id` and `disc`. The `console_verify` job result
  contains per-item reports and a selection for the normal send plan and start
  endpoints. The worker checks the generated paths and live headers before
  repairing. This selection excludes post-copy actions and whole-game replacement.

- `GET /api/jobs/<id>?from=N` returns retained events from an absolute cursor.
  Use `next` for the next request. Replay `earlier` before `events`. A later
  `from` indicates the live window advanced. `log_expired` indicates a gap
  in retained history.
- `POST /api/jobs/history/remove` accepts `{"ids":[101,102]}`. A missing or
  active ID rejects the entire request.
- `GET /api/jobs/<id>/recovery` returns unfinished source entries for eligible jobs.
- `POST /api/jobs/<id>/retry/<item>/plan` reviews one entry using its returned
  index. `POST /api/jobs/<id>/retry/<item>/start` rechecks it and starts a new job.
- `GET /api/consoles/<id>/inventory?library=0` provides unified ISO/GOD source and
  cached console inventory, including before a first console scan.
- `GET /api/consoles/<id>/compare?library=0` retains the existing compare fields and
  adds source rows and console package metadata. `0` means all libraries.
- Send requests accept `packages: {"<item_id>": ["00007000/<container>", ...]}`.
  Requested package paths must still be present in the actual source inventory.
- Send plans expose `disc`, `package_count`, `converts_iso`, source bytes,
  estimated transfer bytes and capacity evidence.

## RomM API library

Use this mode when RomM owns the Xbox 360 files and metadata. Set the following
in the RustyBox stack, using your internal URL and an existing token with
`platforms.read` and `roms.read`. Use HTTPS outside a trusted container network.

```yaml
environment:
  RUSTYBOX_ROMM_MODE: "api"
  RUSTYBOX_ROMM_URL: "http://romm:8080"
  RUSTYBOX_ROMM_TOKEN: "${RUSTYBOX_ROMM_TOKEN}"
  RUSTYBOX_TEMP_DIR: "/config/conversion-temp"
```

1. Open **Settings > RomM library > Index ZAR and ISO**. This fetches the
   Xbox 360 catalog, including each file ID, path, size and version. It reads
   Xbox headers from ZAR, ZIP with ISO members, ISO and XISO using HTTP byte
   ranges. Choose **Index all including ZIP** for ZIP members. The server must return 206 with correct Content-Range. A proxy
   that strips Range will prevent indexing. Compressed ZIPs may require
   substantial reads. RustyBox saves ZAR and ISO results before reading ZIP files. RomM may count these requests in download history.
2. Check the indexed count and the job log. Ambiguous paths, missing files
   and unreadable images are excluded. A 404 is counted as unavailable, and the job log identifies the path. **Games** groups discs by Xbox Title ID
   and shows the RomM name, description, release date, companies, genres,
   rating and artwork when supplied. Change them in RomM. **Refresh RomM
   catalog** updates these fields and invalidates removed or changed files.
   Run the appropriate index job after file changes. Unchanged file versions
   reuse their cached Xbox identity. The catalog is a local snapshot.
3. In **Console**, select **RomM API** as the disc source. Review the plan
   for temporary space and console capacity. Send, verify and repair use the
   same process. RustyBox rechecks the selected record, requests one file by
   ROM and file ID, checks its byte count, stages and verifies the selected
   archive, then converts to GOD. It checks Xbox title, media and disc
   identity before upload. Only game data and existing RustyBox deployment
   records go to the console. Covers are for the RustyBox UI.
4. Keep temporary storage on a writable volume with enough space for the
   download, extracted data, disc image and GOD output. Each disc's scratch
   directories are removed on success, cancellation or error. No game
   library bind mount is needed. Existing local libraries remain separate.
   Check that your API discs are visible before retiring an old mount.

## RomM shared library

Leave `RUSTYBOX_ROMM_MODE` unset or set it to `mount` for this workflow.

The optional read-only adapter targets RomM 5.5.2. With both containers on the
same Docker network, set these variables under the RustyBox service in Portainer.
Use the internal service name for your network. Use HTTPS for a remote service.

```yaml
environment:
  RUSTYBOX_ROMM_URL: "http://romm:8080"
  RUSTYBOX_ROMM_TOKEN: "${RUSTYBOX_ROMM_TOKEN}"
  RUSTYBOX_ROMM_ROOT: "/data/library"
```

1. Create a [RomM client API token](https://docs.romm.app/5.5.0/developers/client-api-tokens/)
   with only [platforms.read and roms.read](https://docs.romm.app/5.5.0/administration/users-and-roles/).
   Set its value in the Portainer stack environment. Keep the token out of the repository.
2. Mount the Xbox 360 platform folder read-only at `/data/library`. The folder
   must correspond to `roms/<platform fs_slug>` inside the RomM library.
   Use **Scan archives** for ZAR and ZIP. Add an ISO or GOD library for other
   games on the mount if needed.
3. Open **Settings > RomM library > Refresh RomM catalog**. This reads the list
   of platforms and pages of Xbox 360 ROMs including their files. Run it again
   after a catalog change. A failed refresh retains the previous snapshot at
   `/config/romm-catalog.json`. A changed endpoint, token or root requires a new refresh.
4. Open **Console > Games** and check matched ROMs. Choose **RomM · Xbox 360** if
   this tab already has a local source selected. **All game libraries**
   remains available. The RomM view includes other local copies of matched titles. Check path, size, format and scan freshness for unmatched ROMs.

If no RomM sources are usable, Console shows all local libraries even when the
browser saved the RomM filter. Refresh the catalog to count ISO/XISO, ZAR and
ZIP files in the configured mount. This metadata scan is limited to 50,000
entries and checks a ten-second time budget between entries. Incomplete scans
show partial counts. Use the separate **Scan archives** job to read Xbox headers and index the games.
Check `romm_refresh_completed` and `romm_match` in Docker logs for the mount
counts, index coverage and match counts. The archive count uses unique indexed paths per library folder. Several archives can belong to one RomM record, and several records can share an Xbox Title ID.

RomM provides display names and stable ROM and file IDs. The adapter matches
exact mount-relative paths and sizes to local index entries. It excludes
ambiguous paths. Local disc headers determine Title ID, Media ID and disc number.
RustyBox verifies the selected catalog identity again when planning and retains
it in deployment records even when reusing an existing GOD package. Files stay on
the shared mount. Mounted mode keeps the independent Games metadata editor.

## After successful deployment

The action applies to one game deployment job. **None** is the default.
**Restart Aurora** needs the configured folder to contain a non-empty
`Aurora.xex` and the server to report a revision and advertise `SITE RESTART`.
**Reboot console** requires advertised `SITE REBOOT`. Both ask for confirmation.
Actions run once after a changed batch completes and both inventory and evidence
refreshes succeed. They do not span separate jobs. Use None for earlier queued
batches. A disconnect can mean the server already acted. Check the console before
issuing another command. Recovery jobs reset the choice to None.
RustyBox waits up to 90 seconds for FTP and Aurora.xex, then rescans.
A timeout leaves inventory stale and reports dashboard readiness separately.
FTP readiness does not confirm that Aurora has finished its content scan.

**Checksum verified at upload** records a past checksum match for the container and
every required part, with matching sizes at the last evidence refresh. Rescan after
upgrading to populate part counts. This label does not guarantee that a later
same-size edit will be detected. For partial uploads, see [Verify or repair a GOD disc](#verify-or-repair-a-god-disc).

## Xbox 360 packages and images

The ISO scanner accepts `.iso` and `.xiso`. Both need a readable Xbox disc filesystem.
Use the separate **Xbox 360 archives** library for ZAR and ZIP. CHD is unsupported.

Add **Xbox 360 packages** as a library type for standalone LIVE or PIRS files.
Choose **Install on console** and check the Title ID, type and full path. RustyBox
derives `/Hdd1/Content/0000000000000000/<TitleID>/<type>/<filename>` from the
header for DLC (`00000002`), Arcade (`000D0000`) and Content-folder title updates
(`000B0000`). Legacy `TU_` cache updates, saves, GOD parts, archives and unknown
types are excluded. Use the original package filename. The transfer checks free
space and refuses conflicting files. Header recognition and transfer verification
do not establish license, compatibility or launchability. Nothing is launched.

## Console probe findings

Aurora revision 1655 passed all required checks in the comprehensive probe:
39 passed, 6 failed and 8 unsupported, with zero required failures. The test
sandbox was removed and free bytes were unchanged. APPE worked with an exact
readback comparison, while REST read/write resume was unsupported. XCRC and MD5
matched local hashes; XCRC used a multiline 211 reply. LIST ignored its argument,
active mode timed out on the tested network path, plus/comma/semicolon/equals
names failed, brackets and the tested accented name worked, and the 42/43-byte
boundary behaved as expected. The Rust path validator remains conservative about
non-ASCII physical destination components. Title ID destinations avoid that issue.

Self-test now checks APPE with a test file and readback. See
[transfer recovery](transfer-reliability.md#sending-games) for the checks
performed before and after appending to a partial upload.

## First console test

Use a small title that is absent from the target and keep **Replace** off.

1. Rescan, expand the game and select one disc. Filter it out, then use **Show selected** to check that the intended disc is still selected.
2. Review the source, destination, free bytes and reserve. Change layouts and confirm the preview updates before starting.
3. After a transfer, compare the job result and deployment history with the actual console folder. Verify that the original ISO remains and the temporary conversion folder is empty.
4. For a multidisc game, add a second disc to that same folder. Confirm the scan lists both packages. Repeating the selection should skip files that pass content verification.

## Candidate validation

### r4

The Intel server built `local/rustybox:transfer-candidate-20261215-r4`
(`linux/amd64`). Rust formatting passed, with 235 tests passed, zero failed
and five ignored. An isolated mock container passed startup and health checks
with two CPUs and a 2 GiB limit and was removed. SQLite checks upgraded 200
synthetic records from both schema versions 12 and 13 to 14.

Browser tests used sample data for transfer estimates, individual and bulk
history removal, read-only originals, GOD warnings, library confirmation and
storage settings. The real console and running service were left alone.
Compare the batch estimate with observed upload times during the next live test.

### r3

The Intel Linux suite passed 232 Rust tests with zero failures and five ignored.
An in-memory SQLite check applied migration 13 to 200 synthetic job records and
verified that their original fields and logs survived. The browser test used
200 sample jobs and 800 retained events. It checked job and log pagination,
filtering, retry review and a simulated retry start. The job follower and
inventory JavaScript tests also passed.

The server built `local/rustybox:transfer-candidate-20261215-r3` for `linux/amd64`.
An isolated mock container passed startup and health checks with two CPUs and a
2 GiB limit. Docker reported 6.8 MiB at startup. This measurement excludes a
production library, conversion and FTP traffic. The test container was removed.
Live retry and partial-file recovery still need a controlled Aurora test.

### r2

The December 15 r2 Intel Linux candidate passed 228 Rust tests with zero failures
and five intentionally ignored tests. The `linux/amd64` runtime image was built
on the server as `local/rustybox:transfer-candidate-20261215-r2`; isolated mock startup
and its health check passed, and the temporary smoke-test container was removed.
Production was not changed.

JavaScript inventory and job lifecycle checks passed. A browser flow using sample
inventory verified expandable discs, hidden selections, clearing selections when
switching consoles, the GOD copy destination, a single-folder delete preview,
and the deployment plan for one selected GOD disc. The UI test used simulated
responses. A live Aurora transfer remains to be tested.

## Import an extracted game from the Xbox

Use **Tools > Import an extracted Xbox 360 game** for an installed folder
containing a working `default.xex` and its game files. Select one disc at
a time. Keep the console in Aurora with FTP enabled.

1. Select your Xbox and enter the game folder, for example
   `/Hdd1/Games/My Game`. Select the folder that directly contains
   `default.xex`. An executable by itself cannot recreate missing game data.
2. Select a writable local GOD or ISO library. For a RomM copy, select
   **Also store the rebuilt ISO in RomM** or choose **RomM only (ISO)**.
   Only the local GOD option produces a ready-to-copy GOD folder.
3. Review the title ID, media ID, disc, estimated storage and output.
   Start the import and check Jobs. RustyBox stages a copy, packs the ISO
   and checks the disc identity before publishing local output. An existing
   local destination blocks the import. A GOD destination uses one title
   directory, so use separate libraries for additional discs of the same title.
4. To reinstall, open **Console**, select the indexed GOD library and review
   the transfer to your configured GOD folder. Enable full checksum readback.
   Rescan in Aurora and test the new launch entry. The import leaves the
   original extracted game on the Xbox, so both entries may be visible.

Rebuilding includes the files currently installed, including modifications.
It cannot restore omitted files or reproduce the original retail disc.
A matching title and a verified transfer do not establish launch compatibility.

### Optional RomM storage

Refresh the Xbox 360 catalog and index available files before importing.
The upload uses the configured RomM server's chunked API and requires ROM
write permission in addition to the normal read access. Existing read-only
installations can continue to import locally. Use a trusted connection and
leave write permission disabled if you do not need this option.

RustyBox blocks known indexed title IDs and matching ISO filenames. Unindexed
variants under different names can be missed. The upload requests a new ISO
with overwrite disabled. On success run a RomM library scan and refresh the
RustyBox catalog. If the upload fails after a local save, the local result
is kept. Check RomM before retrying with **RomM only**. No shared writable
RomM mount is required.
