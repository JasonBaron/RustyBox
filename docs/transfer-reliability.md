# Transfer reliability and console evidence

Production image target: **linux/amd64**. The GitHub workflow uses native x64 Ubuntu;
the Dockerfile also exposes a `test` target for native server validation.

## Sending games

Console destinations default to Title ID layout. Library labels and source paths
are unchanged. Before writes, the plan checks final and temporary path components,
the FATX 42-byte component and 250-byte path limits, invalid characters, case
collisions and the 4 GiB-minus-one file limit. Physical destination names are
conservatively limited to printable ASCII. Non-ASCII names need a safe destination
layout; source names are not rewritten.

The plan queries current free bytes with `CWD /<drive>` followed by
`SITE DRIVEBYTESFREE`. It compares estimated upload bytes plus the configured
reserve (default 1 GiB) with that value. Queued jobs repeat the check when they
start, and each game checks again before uploading. Same-size files that cannot
be overwritten are excluded from upload capacity estimates: they must pass a
content comparison to be skipped, or the transfer stops as a conflict. Replacement
estimates conservatively include all source bytes and do not credit old files as
reclaimable space. External writers can still consume space after a check.

Unknown free space blocks transfers by default. Console Edit → FTP reliability
allows a manual free-space value and drive, reserve adjustment, or an explicit
unknown-space override. Manual values are assertions, not live measurements.

Files are sequential, with configurable connection, command and data inactivity
timeouts, bounded retries and delay. A transient failure creates a fresh control
connection before retrying, discarding pending replies from aborted transfers.
Authentication, source errors, conflicts and checksum mismatches are not silently
retried as transport errors.

By default, new uploads prefer server-side XCRC when advertised and parseable, and otherwise
receive a size check. Full SHA-256 readback is selectable. Existing same-size files
normally get XCRC or SHA-256 readback before being skipped. The explicit saved-checksum option below permits historical evidence. CRC32 is an accidental-corruption check, not a cryptographic proof of
origin. Manifests record the exact method (`ftp_xcrc`, `sha256_readback`, or
`ftp_listing`, or `saved_index`) and retain a source SHA-256 and CRC32.

Version 2 manifests store `source_sha256` and `source_crc32`. Historical
version 1 manifests retain their original `source_sha1` and verification method.
An old SHA-1 value is never interpreted as a SHA-256 result.

### GOD title indexes

A send to a Title ID folder stores `RustyBox.json` next to the content folders.
The v2 document maps relative file paths to source byte lengths, SHA-256, CRC32,
verification methods and Unix check times. Entries cover files processed by
RustyBox. A partial receipt can coexist with untracked or missing files.
A newly completed disc merges its entries with earlier discs. RustyBox
checks the staged JSON by reading it back, then switches the file with
a rollback copy. Foreign or malformed indexes and conflicting `.part` or
`.old` files need review. Keep the prior copy until the replacement is checked.

When upgrading, the first send checks existing files again. A version 1
receipt cannot authorize a saved-checksum skip. Matching game files stay
in place. RustyBox may update the small receipt even when it sends zero
game bytes. Unselected discs keep their original entries until checked.
Enable full readback to force a SHA-256 comparison even when XCRC is available.

**Rollback to Alpha 7.** Alpha 7 cannot parse a v2 title receipt. Restoring
the server configuration does not revert files on the Xbox. Before a
downgrade, back up each affected v2 `RustyBox.json` outside the title folder.
Move only the v2 receipt out of the way, leave game files intact and run a
fresh verification in Alpha 7 with saved-checksum reuse off. If an index
update was interrupted, resolve its temporary files before downgrading.

A private copy under `/config/deployments/<id>/checksums/` binds source
hashes to device, inode, size, and nanosecond modification and change times
on Unix. Sources without these identifiers are hashed again. Converted
images have new scratch files, so expect fresh source hashes. Timestamps
and fingerprints can be unreliable on some network filesystems. Full
readback bypasses both caches. No command path is taken from a title index.

- `reuse_checksums=true` allows a skip only with matching local and remote
  records of a prior checksum verification, matching current source hashes
  and matching live name and size. A new or changed file needs XCRC or
  SHA-256 readback. Indexed mode checkpoints every eight completed files.
- `repair=true` authorizes file replacement within selected game content at
  the planned path. It requires checksum verification for uploads and cannot
  be combined with `replace=true`. `checksum_readback=true` takes precedence
  over checksum reuse.
- The `checksum_summary` log event counts source cache hits, reused console
  records, fresh checksum matches and size checks separately.

Temporary files are verified before promotion. Replacement keeps an old-file
backup until the new file is in place. A leftover replacement backup requires
review rather than silent deletion on retry. Copies under other game folders are
removed only after the new expected files have passed verification. Same-folder
replacement preserves unrelated and extra existing files; it is not an atomic
whole-game replacement. Saved games, DLC and updates retain their existing
protection rules.

For an interrupted upload, RustyBox compares its temporary file with the source
prefix using XCRC or SHA-256 readback. A matching prefix allows APPE to send only
the remaining bytes, even when REST is unavailable. A complete matching file
can move into place without another upload. An oversized or mismatched partial
file or an unsupported APPE command triggers a fresh upload from byte zero.
Resumed files require a full content check before promotion. Manifests track
reused bytes in `resumed_bytes`. Capacity checks still budget for a full upload
of an incomplete file in case appending fails.

Use [Jobs and recovery](console-workflow.md#jobs-and-recovery) to review a
failed or cancelled send and retry one or all unfinished items with replacement off.
A retry checks existing files before skipping them.

## Console-side index and refresh

Self-test, console Rescan, Refresh evidence, and game-send completion maintain:

- Local index: `/config/console-<id>-index.json`.
- Local file-level manifests: `/config/deployments/<id>/*.json`.
- Console index: `/<first-games-drive>/RustyBox/index.json`.
- Previous remote generation: `index.json.old`.

The remote index contains a schema/application marker, the last full self-test,
REST capability observation, FEAT output, Aurora revision, raw storage report,
free bytes per configured drive, deployment evidence and live file-size
confirmations. It contains no FTP passwords or RomM tokens. The `.part` index is
read back before promotion, and unrecognized/corrupt existing index files are
not overwritten. A local cached copy remains available when the console is down.

Refresh imports console evidence when the local cache is empty, merges the latest
local deployment records, re-probes optional capabilities and storage, and lists
expected deployment files. Missing and changed-size files remain visible. A
historical checksum result remains historical: refresh confirms sizes, not new
checksums. A cached index never authorizes deletion, executes commands, or proves
an installation is complete or playable. Files outside configured game roots are
reported without following them. Untracked existing games continue to appear in
the regular scan; they do not gain invented deployment evidence.

If index synchronization fails after a transfer, the job log reports it and local
manifests remain available. Required self-test failures fail the job; missing
optional REST, APPE or XCRC support is reported separately.

Console comparison now explains its units and Title ID-only matching. A matching
title folder still does not establish all discs, packages or game content exist.

## API and RomM boundary

- `GET /api/consoles/<id>/deployments`: local deployment manifests / JSON export.
- `GET /api/consoles/<id>/index`: cached console evidence.
- `POST /api/consoles/<id>/index/refresh`: queued refresh and index synchronization.
- `POST /api/consoles/<id>/send/start`: optional `checksum_readback` and a
  single-item `source_ref` with `provider`, `item_id`, and optional `file_id`.
- Console profiles contain `transfer` options for timeouts, retries, verification
  and space policy. Old profiles receive defaults on load.

`GET /api/romm` reports configuration and snapshot counts. `POST /api/romm/refresh`
reads the RomM catalog and atomically replaces the local snapshot. A refresh
in mount mode also collects bounded mount counts (`iso` includes XISO, `zar`, `zip`, `partial`).
Old snapshots may have no `mount` field. Inventory reports `indexed_root` for
local library path overlap and `matched` for exact catalog matches. When no
usable match exists, Console falls back to local inventory. Send requests
can set `exact_source: true` to keep the selected ISO even when a matching GOD
exists. In mount mode `POST /api/romm/archives` creates or reuses a read-only archive library
for the configured local root and returns its `library` and scan `job` IDs.
Use the returned library and item IDs for deployment. Send requests
can include `catalog_sources` keyed by local item ID. The server re-resolves
each match and records it with the deployment. `after_copy` accepts `none`,
`restart_aurora` or `reboot`. See [Console workflow](console-workflow.md) for
mount mapping, supported formats and action prerequisites.

With `RUSTYBOX_ROMM_MODE=api`, `POST /api/romm/archives?quick=true` indexes
ZAR and ISO/XISO files. Omit the query for ZIP support as well. Both return
a `job` ID. Inventory uses library `-1` and negative item IDs tied to file
versions. Send the returned IDs and `catalog_sources` unchanged. A stale file
selection requires a new index and review. HTTP 404s are reported separately
from parser errors. Refer to [RomM API library](console-workflow.md#romm-api-library).

## Validation scope

Fake-server tests cover verified append, APPE rejection, prefix mismatch, optional REST, transient/permanent STOR failures,
corruption, same-size conflicts, FATX preflight, bounded retries, XCRC, index
import/revalidation and unknown/insufficient capacity. A cancellation regression
checks that a console resource remains locked until its worker stops.

Reported console probes confirmed REST returns 502, FEAT advertises XCRC, and
DRIVEBYTESFREE works after CWD to the drive. Revision was 1655. These read-only
probes are not a test of the new upload path. Run a controlled candidate test
before production game transfers.

References for filesystem constraints:
https://fatxplorer.eaton-works.com/fatx-file-system-limitations-reference/
https://wnns.wordpress.com/2007/07/03/fatx-filename-limitations/

### Initial FTP validation on December 15, 2026

- Native Intel full Rust suite: **225 passed, 0 failed, 5 ignored**, including
  a mid-data disconnect and restart regression. Ignored tests were not executed.
- Native test stage checked Rust formatting with `cargo fmt --all --check`.
- Browser follower regression and syntax checks for the changed JavaScript passed locally.
- The reported console probes read revision 1655 and 330,435,592,192 free bytes on
  Hdd1. No new transfer/index implementation was run on the live console during
  these development checks.
- The `local/rustybox:transfer-candidate-20261215` runtime image built successfully
  on the Intel server. See the [Console workflow](console-workflow.md#candidate-validation)
  for the subsequent package selection build and test results.

## Additional console evidence

`scripts/probe-console-ftp.py` is a comprehensive diagnostics helper using `.netrc`.
Without `--write-tests`, it queries read-only diagnostics. With `--write-tests`,
it creates a unique `/Hdd1/RustyBoxProbe-<random>` sandbox and tests binary upload
and exact readback, listing variants, file metadata, XCRC/MD5, renames, overwrite
truncation, case behavior, filename boundaries, REST reads/writes, APPE, interrupted
upload recovery, early read closure, active/passive behavior, nested layouts,
deletes and cleanup. Optional unsupported commands are recorded separately.

It never invokes reboot, restart, shutdown, launch, scan triggers or plugin changes.
Existing game files are not write targets. Cleanup uses only tracked sandbox paths;
if a server creates unexpected names or cleanup fails, the report retains the exact
sandbox to inspect. Diagnostics use a fresh FTP session per independent operation,
except the explicitly labelled control-channel synchronization test. Run with other
console transfers idle. Python 3.9+ is sufficient; the script has no dependencies.

The helper defaults to explicit FTPS with certificate verification and encrypted data.
For an Aurora server that only supports plain FTP, use `--allow-plain-ftp` on a trusted LAN.
Credentials and file contents travel in clear text in this mode. A failed TLS connection
never triggers a downgrade. This option only affects the diagnostic script.

On the Mac, use the absolute checkout path and your server login.

```bash
scp /path/to/RustyBox/scripts/probe-console-ftp.py user@server.example.org:probe-console-ftp.py
```

On the server, run as the account that owns `.netrc`. Replace the example address with the console address.

```bash
python3 ~/probe-console-ftp.py --host 192.0.2.10 --allow-plain-ftp --write-tests --test-parent /Hdd1
```

A unique private report is checkpointed under `~/.rustybox/reports/` after each test. Use `--report` to choose a different path. Unsupported optional commands are
expected; required failures or cleanup failures produce a nonzero exit code.
The helper was exercised against an isolated Python FTP server rejecting REST but
supporting APPE, with required-operation success, cleanup and pre-existing-content
preservation checked. The actual console's reported XCRC `211` multiline response
is now also covered by the Rust fake-server checksum tests.

For a layout discrepancy, record the source format, selected layout, selection
method (selected/missing/folder), item count, preview path, actual destination and
job log. Inspect a small batch first. Missing Title IDs and ISO versus GOD
semantics must be distinguished from a layout changing during execution.

### Console workflow follow-up

The [Console workflow](console-workflow.md) adds unified source/disc grouping,
package-level selection, reuse from a multidisc GOD source, and temporary
ISO-to-GOD conversion within a single deployment job.
Deployment indexes now merge evidence by exact destination file with per-file
recording times and provenance, preserving earlier discs under the same Title ID.

## Recovery diagnostic

Run while the console is idle. Use the numeric console ID from `/api/consoles`. Replace the sample container name and ID. The first command checks connectivity and Hdd1 capacity only. The second writes test data.

```bash
docker exec rustybox rustybox recovery-test --console-id 1
docker exec rustybox rustybox recovery-test --console-id 1 --write-test
```

The write test creates a new `/Hdd1/RB-Test-*` folder, sends 1 MiB of a 3 MiB sample and reconnects without reading the upload completion response. It uses the deployment code to verify the prefix, append or restart, read back the result, repeat with zero uploaded bytes and reject a mismatched partial file. Check `recovery_verified` for actual recovered bytes. Zero can mean a safe restart on FTP servers without APPE. A failed cleanup reports the exact directory. Inspect only that run's sample and part file. No recursive cleanup runs. A power failure or forced termination may leave test files behind.

This exercises FTP transport separately from queued game recovery, dashboard launch and conversion. Diagnostic output appears in the invoking terminal. Web transfers emit structured events to Docker logs.

## Inspect an active transfer

```bash
docker logs --timestamps --since 30m -f rustybox
# Filter one job if jq is installed
docker logs --since 30m -f rustybox 2>&1 | jq -Rrc 'fromjson? | select(.job == 123)'
```

- `console_send_started` and `ftp_capacity` show verification options, available bytes and the reserve.
- `romm_download_completed`, `god_conversion_started`, `god_conversion_verified`, `god_retained` and `god_reused` separate staging and conversion from transfer time.
- `ftp_file_started`, `ftp_upload_plan` and `ftp_readback_started` identify file number, remaining bytes and recovery decision. For active uploads and readbacks, `ftp_progress` samples bytes and average throughput at most once per 15 seconds per stream. A blocked socket cannot generate progress.
- `ftp_attempt_failed` and `ftp_retry` identify retryable errors and attempts. `ftp_checkpoint` marks a saved batch. `ftp_transfer_stopped` reports incomplete work. `checksum_summary` separates transferred bytes including retries from recovered bytes, verified skips and size checks.
- Use the job ID for file paths and detailed messages in Jobs. Protect logs and redact personal details before sharing. The sample stacks rotate three 10 MB log files.
