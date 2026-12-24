# Library audit

1. Scan mounted ISO and archive folders under **Libraries**. Include the RomM Xbox 360 archive folder if applicable. Remote agents and GOD packages are outside this comparison.
2. Open **Library audit**. **Possible ZAR rebuilds** lists unique same-name ZAR pairs with consistent indexed metadata. Use this quick view for known derivatives. Names alone cannot establish origin.
3. Optionally select **Run full comparison**. The background job works with the console offline. Watch it under **Jobs**. Each full run reads every indexed image and archive, so allow time for disk I/O.
4. Open **Byte-for-byte matches** in the finished report. **Save full report** exports the paths, ZIP member indices, verification times, hashes and reasons for exclusion as JSON. This is a snapshot. Recheck before making storage decisions.

An ordinary scan reads headers. This audit validates the ZAR digest and rebuilds the ISO, or checks the selected ZIP image's CRC and length while extracting it. It does not verify unrelated ZIP members. It hashes the full image and a separate sorted tree of paths, entry types, lengths and file hashes. These checks establish reproducibility, not authenticity or playability.

Only an identical recovered image with a matching known title ID, media ID, disc and disc count qualifies. Each disc is assessed independently. Missing archive discs are listed even if another disc qualifies. File-equivalent repacks can omit partitions, padding or layout information. Keep those ISOs. Read-only paths, RomM, linked files and busy sources are excluded from estimated savings. Bytes are logical file sizes. Retain an independent backup.

RustyBox stages one archive at a time in a private directory under `RUSTYBOX_TEMP_DIR` (default `conversion-temp` under config). Reserve twice the largest expanded image plus 1 GiB. Keep scratch and config outside the library. Successful checks are cached under `iso-audit-v1` in config and reused only while file identity, link count, size and timestamps match. Rescan after changes. **Recheck all files** forces fresh reads. Validation failures are retried on the next run.

The audit offers no move, quarantine or delete operations.

## RomM deployment

Console prefers an available, healthy RomM ZAR over a working ISO, ZIP or GOD for the same disc. Select a different source manually when needed. The existing deployment job expands the archive and converts it to GOD in temporary storage, uploads and checks it, then cleans up the staging directory. Expansion installers stay in the archive and require separate installation. They can have a different title ID from the base game.
