# RustyBox console management roadmap

## Community priorities for Alpha 5

My hardware coverage is one PeerPressure console running Aurora. Other configurations need testers. Tell me which setup you use, which step took the most effort and what you'd do differently. A failed or confusing first scan is as useful to hear about as a successful transfer.

| Question for testers | Proposed work | Evidence that would help |
| --- | --- | --- |
| Does your console behave differently? | Test RGH, JTAG, alternate dashboards, external drives and FTP servers. | Mod, dashboard version, storage, scan result and whether the title launches. |
| Can you recover without starting over? | Improve interruption handling, readback and multi-disc repair. | A redacted job summary, whether retry resumed, and the second send's upload count. |
| Where do you lose track of a game? | Combine Games, Console and inventory where they overlap. | The exact screens you switch between to choose a source and see what's installed. |
| How do you manage emulators? | Add per-emulator folder layouts and RomM platform mapping. | Emulator, expected paths, save locations and settings to preserve. |
| What belongs in Aurora? | Expand artwork, themes, plugins and recognition of manual installs. | What you already use and what an update must leave untouched. |
| Who should handle requests? | Hand requests to ROMarr where available and improve standalone indexer setup. | Your preferred workflow and where manual intervention is still needed. |

Use the [feedback template](../.github/ISSUE_TEMPLATE/alpha-feedback.md). These are proposals. Testing recovery, data safety and compatibility comes before adding providers.

## Delivery order

**0.16.0-alpha.4** sorts directory entries during ISO creation for repeatable GOD conversions. The [two-pass ZAR transfer](testing.md#alpha-4-repeat-conversion) passed on one title. Confirm launch from Aurora and repeat the test on the release candidate. Use the [release candidate gates](fork-deployment.md#release-candidate-gates) to prioritize fixes. The r-numbers below identify work areas. Some shipped in a different order. Use this table to see what remains.

| Priority | Available in the preview | Next acceptance check |
|---|---|---|
| 1. Installation and recovery | Versioned image, local Compose, test scripts and rollback instructions | Rehearse a clean Portainer install, upgrade and restore with an independent tester. Record the revision and image ID. |
| 2. Console reliability | Connection status, checksums, per-disc repair, history and retry | Repeat the [Alpha 2 recovery test](testing.md#alpha-2-xbox-recovery) on the candidate. Check a connection loss, zero uploads on a second pass and launch in Aurora. |
| 3. RomM | API indexing, temporary conversion, archive sources, artwork and cartridge selection | Test a ZAR, a ZIP, an unavailable file and a stale catalog. Confirm source preservation, temporary cleanup and no ambiguous cover writes. |
| 4. Content and Homebrew | Automatic checks, manual install discovery, local file removal, dashboard and Manager staging | Test offline catalog behavior, a corrupt duplicate, a stale deletion confirmation and a manual install. Confirm Aurora still launches. |
| 5. Usability | Separate Games, Console and Compare views | Unify selection, inventory and status. Test multi-disc roles and overrides before broadening automation. |
| 6. Additional integrations | Emulators and cartridge batches, selected Aurora skins | Add emulator-specific profiles, ROMarr handoff and further Homebrew sources after the core workflows pass. |

**Release sequence**

1. **Alpha** · Test with disposable data and collect reproducible defects. Prioritize loss of data, incorrect destinations, credential exposure, failed recovery and startup failures over new integrations.
2. **Release candidate** · Freeze feature changes. Complete the [release checklist](fork-deployment.md) using one candidate revision. Retest fixes and repeat the affected hardware checks.
3. **Stable 0.16.0** · Publish only after the candidate is accepted, open limits are documented, and the final versioned artifact passes the same checks. Keep the previous image and configuration backup.

[Console workflow](console-workflow.md) · [Transfer reliability](transfer-reliability.md) · [Original milestones](plan.md)

## Responsibilities

| Component | Responsibility |
|---|---|
| RustyBox | Inspect consoles, compare sources, plan changes, stage conversions, transfer, verify, repair and recover. Track manually installed content alongside managed installs. |
| RomM, when connected | Supply catalog metadata and game files. Keep the source library read-only. Retain local library access when RomM is offline. |
| ROMarr, when connected | Own game requests, search, download selection and import. RustyBox tracks the request through library availability. |
| Standalone RustyBox | Use mounted libraries without requiring either service. Offer direct Prowlarr and download client setup when the user chooses standalone acquisition. |

Keep one owner per request. If a connected provider goes offline, show the pending
request and last known state. Never silently retry it through another provider.

## r9 · Console health and repair

- Share inventory records between Games, Console and Compare. Keep title, disc,
  Media ID, source variant, actual package path and console identity distinct.
  Show the last successful scan time and flag stale results after a failed scan.
- Add **Verify selected**, **Repair selected** and **Repair all incomplete**.
  Verify reads existing files without uploading game content. Show any proposed
  checksum index writes separately and allow a read-only report.
- Separate fresh verification, previous verification, size-only checks, missing
  files, mismatches and unknown releases. Recover interrupted index updates
  without replacing unrecognized files or trusting paths from an index.
- Preview missing and differing files, estimated transfer bytes, verification
  time, temporary space and reserve. Show an upper bound until a comparison
  resolves unknowns. Recheck space when the job starts.

**Acceptance test** · Start with a 43-part package missing 25 parts and one
same-size corrupt part among the remaining 18. Full verification reports both
conditions. A reviewed repair uploads exactly 26 parts. A second verification
passes, the next repair uploads nothing and other discs and saves are unchanged.

## r10 · Library integrity and storage reclamation

- Audit ZAR and ZIP integrity in the background. Record the result against
  the source version and invalidate it on change. Separate readable headers
  from verified payloads and recoverable disc content.
- Compare extracted game paths, lengths and file hashes across archive and ISO
  sources. Flag differences in disc layout or extra partitions separately.
  Matching Xbox identifiers alone never establish interchangeability.
- Show missing discs, duplicate candidates, unresolved variants, damaged sources
  and potential savings in the [read-only report](library-audit.md). Exclude
  protected roots and active jobs. Quarantine and restore are deferred.

**Acceptance test** · Include a corrupt archive, a valid alternate release with
the same identifiers and an ISO without a replacement. All three stay out of
the candidate list. A changed archive invalidates a previous match.

## r11 · Transfer queue and recovery

- Optionally transfer RomM covers when deploying or repairing games. See
  [cover options and artwork-only retry](console-workflow.md#romm-cover-art-for-aurora).

- Pause at file boundaries, reorder queued work and review all unfinished items
  together. Resume from verified checkpoints after reconnect or restart.
  Revalidate source, destination, permissions and space before continuing.
- Let users retain verified temporary output for a bounded retry window.
  Show the space cost and expiry. Never clean active or unowned files.
- Distinguish upload completion, verification, inventory refresh and dashboard
  readiness. After a requested reboot or Aurora restart, wait for FTP with a
  timeout and rescan. Record the action once and never replay it on retry.

**Acceptance test** · Interrupt a multi-game batch, restart RustyBox and bring
the mock console back online. Retry unfinished work once, preserve completed
items and report a dashboard timeout separately from copy success.

## r12 · Multi-disc roles and additional content

- Classify play, install, optional and additional-content discs where evidence
  permits. Keep a manual override per release and explain uncertain matches.
- Give one title a deployment plan covering its discs, mandatory content, DLC
  and compatible title updates. Reuse the existing package and update checks.
  Show destinations and dependencies before allowing a write.

**Acceptance test** · Preview a title with an install disc, a play disc and
a mismatched update. Route the discs separately, flag the update and require
review for unknown roles. Preserve saves and unrelated content.

## r13 · Plugin mirror, mappings and validation

- Start with **Scan existing files**. Inventory manually downloaded packages
  and installed console files before offering downloads. Match known checksums,
  then offer filename, version and folder hints for manual review.
- Save mappings between local paths, catalog entries and per-console destinations.
  Track present, installed, enabled, outdated, modified, conflicting and unknown
  states independently. Show the evidence for each match.
- Build a reusable package manifest with version, origin, required files,
  checksums, compatible targets, destination rules and configuration files to
  preserve. Reuse it for emulators and Aurora assets.
- Mirror missing or selected versions to a writable local cache. Preview the
  file changes, back up affected configuration and support rollback. Activation
  and any restart are separate choices.

**Acceptance test** · Adopt a manually downloaded plugin without downloading
it again. Preserve a customized config, flag an unknown variant, and restore
the previous version after a simulated failed update. Scanning changes nothing.

## r14 · One inventory with game and console views

- **Games** opens the shared inventory across locations. **Console** opens the
  same inventory scoped to a device, with connection, capacity and file browsing
  controls. Make **Compare** a view of selected locations.
- Use one expandable title row showing discs, releases, source locations, installed
  paths, verification dates and available actions. Share search, filters, selection
  and job links. Keep raw file operations distinct from title-level actions.
- Preserve existing deep links. Reset selections when a target change would
  redirect a pending action.

**Acceptance test** · Find a missing disc from either entry point and receive
the same source options, destination, byte estimate and repair plan. Switching
consoles cannot send a previous selection to the new device.

## r15 · ROMarr handoff and standalone downloads

- [ ] Evaluate [Speedy Games Downloads](https://speedygamesdownloads.com/) as an optional source. Confirm permitted use, supported API or feed, authentication and file metadata. Check for an existing ROMarr provider first. Require explicit enablement, duplicate checks against RomM and a reviewed destination before any import. Keep the integration out of the core release requirements.

- Confirm the installed provider and supported request/status interface against
  the [ROMarr project](https://git.romarr.app/romarr/romarr). Verify request
  creation, deduplication, status and import with a test instance before
  promising those controls. Offer a provider link where an API is unavailable.
- In integrated mode, hand requests to ROMarr once. Show the owning service,
  external ID and status. After import, refresh RomM and match the actual
  files before making the game deployable.
- In standalone mode, turn the existing one-time Prowlarr import into a tested
  setup and sync process. Reconcile by server and indexer ID. Populate available
  indexers, protocol, categories and capabilities. Discover client categories
  where supported. Validate paths, profile, credentials and connectivity.
  Preview additions, changes, disabled entries and errors. Preserve overrides.

**Acceptance test** · Repeated requests and a provider outage create no duplicate
downloads. A standalone setup discovers both Usenet and torrent indexers, survives
an indexer rename and reports a failed capability check with a useful next step.

## r16 · Emulator installation and RomM game sync

- Start with one tested Xbox 360 emulator and platform. Define a per-console
  profile for package version, RomM platform mapping, supported extensions,
  executable, ROMs, artwork, settings, saves and any required user-supplied files.
- Acquire the selected emulator from a verified source or adopt a local package.
  Preview its directory tree and selected games, then stage, transfer and verify.
  Check path limits and collisions before uploading.
- Sync only the selected changes. Preserve user settings, saves and save states
  on upgrades. Track installation and successful launch as separate results.

**Acceptance test** · Install one emulator and two games from a test library.
Repeat with zero changes, then upgrade the emulator and verify settings and
save hashes remain unchanged. Confirm launch on hardware before marking support.

## r17 · Aurora customization and maintenance

- Detect the actual Aurora installation per console. Inventory themes, skins,
  artwork, scripts and layout files. Adopt existing customizations using r13
  mappings. Flag incompatible versions and unknown files.
- Offer a file-level preview, snapshot affected files, apply verified uploads
  and restore a prior snapshot. Keep activation optional. Use r11 readiness
  checks after a requested restart.

**Acceptance test** · Install a theme on a test profile, restore the previous
theme and verify unrelated settings, game paths and content remain unchanged.

## Homebrew automation backlog

- [ ] [XenonNOW](https://github.com/PrincessGhostFace/XenonNow), an unofficial
  GeForce NOW client for Xbox 360. Detect existing installs, verify the GitHub
  release checksum and preview installation or updates. Use
  `/Hdd1/Apps/XenonNow/default.xex` for new installs. Preserve `settings.txt`
  and account data. Keep Aurora as the default dashboard and leave sign-in
  to the user in XenonNOW.
