# Testing the fork

See [preview and release](fork-deployment.md) for the commands. The automated suite covers mock FTP failures, transfer recovery, catalog matching, local deletion, scanned homebrew, package checks and RomM cartridge transfers with scripted services. Live downloads and launch behavior depend on the target environment.

Record the build revision, platform, steps, expected result, observed result and redacted job details. Separate application health, file validation, console readback and successful launch. A passing health check alone proves only that the HTTP server answered.

## Rust lint checks

Run `./scripts/clippy.sh` from the repository root with Docker. The container workflow runs this check before testing and publishing. It uses the locked dependencies and covers every workspace target, including tests. Clippy correctness and suspicious lints fail the build. Other warnings appear in the Actions summary for review.

## Alpha 8 browser checks

Run the web tests from the repository root with Node 24 and npm, or use Docker.

```sh
docker run --rm -v "$PWD:/src:ro" -w /src node:24-bookworm-slim sh scripts/test-web.sh
```

The runner installs locked test dependencies in a temporary directory with install scripts disabled. The shipped browser code needs no npm packages. The tests use simulated API responses to check FTP availability, out-of-order transfer plans, retry failures, artwork recovery, changing job status and Help navigation. Live FTP and dashboard behavior still need a console.

## Alpha 5 community test build

On December 24, 2026, the Linux ARM64 Docker test run passed 278 distinct Rust tests. Five optional tests were ignored. An additional nested test result is excluded from that count. Both JavaScript regression suites and three isolated FTP probe tests passed. Trivy found no known vulnerabilities in the updated Rust lockfile or secret matches in the reviewed source at scan time. Image packages are checked separately.

### Alpha 5 repeat transfers

On December 24, 2026 the Linux AMD64 Alpha 5 image passed a two-format transfer test on one PeerPressure Xbox running Aurora. The image ID was `sha256:13f81f9aba538fad1b98e20d0d5311ca0bb86b966168dbcb9db06a184e6e57f9`. A fresh inventory and directory checks confirmed both titles were absent before the first sends.

| RomM source | First send | First upload | Fresh second send | Files verified and skipped | Repeat game bytes sent |
| --- | --- | ---: | --- | ---: | ---: |
| Skyrim Legendary Edition, disc 1 (ZAR) | 17m 34s | 4,062,154,752 bytes | 10m 21s | 25 of 25 | 0 |
| Alan Wake bonus disc (ZIP) | 25m 45s | 6,307,033,088 bytes | 14m 43s | 38 of 38 | 0 |

Each send downloaded the selected archive from RomM, verified the extracted disc, rebuilt GOD in temporary storage and read every Xbox file back for SHA-1 verification. The generated paths, sizes, SHA-1 and CRC32 values matched across builds. All four jobs confirmed cleanup. There were no retries, size-only checks or reused checksums. Repair, replacement, artwork and dashboard actions were off.

A final scan confirmed 24 and 37 data parts respectively, plus one header per title. Game byte counts exclude the small `RustyBox.json` indexes refreshed during verification. Both Skyrim Legendary Edition disc 1 and the Alan Wake bonus disc launched successfully in Aurora on my PeerPressure Xbox 360. The Alan Wake main game, Skyrim's expansion installer and other mod configurations were outside this test.

### Standalone library check

In a separate offline test, the same Alpha 5 image started with mock mode off and no RomM configuration. It indexed a synthetic ISO and a ZIP containing the same disc from read-only local folders. Both scans returned the expected title ID, media ID and disc number. The physical Xbox transfers used RomM.

## Alpha 4 upgrade and rollback

On 2026-12-24 the Linux AMD64 preview passed a same-host rehearsal with disposable configuration and library mounts, networking disabled and mock mode enabled. The Alpha 4 image ID matched the private package and the running service. The ZIP, its extracted files and the package manifest were verified.

1. Start Alpha 3 (`b202cc3`), create a trainers library and scan one fixture. Stop the container and back up the entire configuration.
2. Start Alpha 4 (`1cbfcfc`) with that configuration. Compare the library and path records, excluding only free disk space and last scan time. The indexed count, IDs, paths, settings and all other fields matched.
3. Create an additional library on Alpha 4. Stop the container, restore the original backup and start Alpha 3. The original library still matched and the additional library was absent.

The Alpha 4 health, UI, catalog and unauthenticated access checks passed in isolated containers. The standalone Compose file and all six stack profiles passed configuration checks. Both JavaScript test suites passed. An independent Portainer install and restore, live full-stack onboarding and launch from Aurora remain open.

## Alpha 4 repeat conversion

The regression test packs two copies of the same folder with opposite file creation orders. It compares the ISO, GOD header and data parts byte for byte. Run it on a filesystem that exposes different directory orders, such as Linux tmpfs.

**Hardware check passed for one title on 2026-12-23.** A console scan confirmed Back to the Future: The Game was absent from the Xbox 360. Both jobs used Alpha 4 (`1cbfcfc`, Linux AMD64), the same RomM ZAR, title ID `443607D6` and media ID `522100B7`. Each job downloaded the ZAR, rebuilt the ISO and GOD package, read back every Xbox file and cleaned up its temporary output.

| Job | Elapsed | Files uploaded | Bytes uploaded | Files skipped | Checksums verified |
| --- | --- | ---: | ---: | ---: | ---: |
| 361, first send | 13m 38s | 13 | 1,916,805,120 | 0 | 13 |
| 362, fresh send | 7m 17s | 0 | 0 | 13 | 13 |

The header and 12 data parts had identical paths, sizes, SHA-1 and CRC32 values in both Xbox receipts. Both jobs reported zero cached checksums, size-only checks and retries. The refreshed inventory showed a healthy package. Launch from Aurora remains untested.

**Repeat on the release candidate.** Use the same build for both runs.

1. Rescan the Xbox and select a single-disc RomM ZAR with no installed copy or retained conversion. Record the source file ID, title ID and media ID.
2. Send it with full checksum readback. Leave replacement, repair, saved checksum reuse, artwork and dashboard actions off. Check that all files passed and temporary output was removed.
3. Start a new send using the same ZAR and destination. Confirm a fresh conversion in the logs. A retry using retained GOD files would skip the step under test.
4. Require both jobs to complete successfully. The second run must verify every file by readback, skip every game file and report zero uploaded files and zero sent bytes. Compare the receipt paths, sizes and hashes across both runs. Verification times may change.

## Alpha 2 Xbox recovery

On 2026-12-23, Linux AMD64 build `74af84f` transferred Worms Collection (title ID `4D4B07D7`) to a physical Xbox 360. A fresh scan showed no existing copy. RustyBox downloaded a single ZAR from the RomM API, extracted the ISO temporarily and converted it to GOD. The transfer used full readback with replacement, artwork and dashboard actions off.

- Job 354 was cancelled during `Data0003`. The last progress sample showed 644,591,616 of 1,383,018,496 bytes (46.6%). RustyBox retained the verified GOD for retry.
- Job 355 reused the conversion, checked the four complete files and verified a 138,412,032-byte prefix on the Xbox. It appended the remaining 32,047,104 bytes of that part. The confirmed prefix was slightly longer than the last progress sample.
- The retry finished in 5m 23s. It sent six files including the resumed part, passed all ten checksum checks with no size-only results, refreshed inventory and reported temporary output cleanup.
- Job 359 started a fresh conversion of the same RomM ZAR with full readback and overwrite disabled. It planned zero upload bytes and sent zero bytes, but failed the first header comparison. An independent FTP readback matched all ten installed files to the original receipt. All ten rebuilt files differed. The seven root entries had the same names, types and sizes, but six started in different sectors.

**Earlier builds.** Alpha 2 and Alpha 3 use filesystem enumeration order when packing the ISO. Sorting each directory makes future repacks reproducible in the local regression test. Existing packages can still use the earlier layout. A fresh conversion mismatch alone is insufficient reason to replace them. Check the original receipt against the installed files first.

This exercise used the Jobs cancel and retry controls. Repeat on the release candidate and separately test a dropped connection, an unchanged second pass with zero uploads and a launch from Aurora.

## Historical upstream report

The [original project's test record](https://github.com/WB2024/RustyBox/blob/main/docs/testing.md) describes earlier releases. Run the current checks before relying on any historical hardware result.

## Automatic safety nets in `cargo test`

- **Garbage in** (`tests/fuzz.rs`): random and mangled bytes and text go through the Xbox file
  parsers, the FTP listing parser, the indexer date parser and the release-name parser, which
  must never panic.
- **The interface** (`tests/web.rs`): every UI script must parse (checked with Node when it is
  installed), every import must point at a real file, and no event handler may return `false` by
  accident (it cancels typing).
- **Moving and removing**: Tidy and Fix misplaced never touch the console's `Content` folder
  layout, saves, or trainer/mod/homebrew/emulator folders; removing a game keeps saves, add-ons
  and updates (see the tests in `src/library/tidy.rs`, `src/library/misplaced.rs`, `tests/import.rs`).
- **Jobs**: a job that panics ends as failed and frees its folders; job history and numbers survive
  a restart (`src/jobs.rs`).
