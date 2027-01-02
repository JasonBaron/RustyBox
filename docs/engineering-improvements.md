# Engineering improvements

The [console management roadmap](roadmap.md) sets the current priorities and acceptance tests for r9 through r17.

Source review of the local v0.15.6 fork, December 14, 2026. This is an implementation backlog, not certification of console behavior. RomM is the intended authoritative library when connected. Preserve the existing application and improve its operational reliability incrementally.

For current functionality and validation, see the [Console workflow](console-workflow.md)
and [transfer reliability](transfer-reliability.md). The original review below
describes the baseline before these changes.

## Findings against the requested scope

| Area | Existing foundation | Remaining work or qualification |
|---|---|---|
| Docker | Multi-stage build, locked Cargo dependencies, pinned abgx source, Compose, persistent /config | Floating base images and latest Compose image; add release provenance, repeatable build instructions and tested upgrade/rollback procedure. Health endpoint returns static ok, not dependency readiness. |
| Storage | Typed libraries, multiple paths, local/agent paths, path health | Model staging and conversion scratch space explicitly; assess ZAR support and per-path write policy. Avoid forced filesystem reorganization. |
| Inventory | SQLite items and console scan cache | Console comparison matches Title ID only. Library side counts item rows while console side counts folders. Add explicit units and disc/package verification before claiming completeness. |
| Conversion | ISO/GOD tools, conversion plans, disk-space check | Introduce reusable validated artifacts keyed by source identity and converter options/version; persistent stage state and interrupted-output handling. |
| FATX | Name sanitization, selectable GOD layout, FAT32 file-size check | No FATX component validation found in console send path. Validate final and temporary names and case-insensitive collisions before writes; prefer Title ID layout for console destinations. |
| FTP | Passive-mode client, listing compatibility, fake Aurora test server | Add capability-aware behavior, reconnect policy, bounded retries and configurable timeouts. Self-test currently treats failed REST tests as failures alongside required operations. |
| Integrity | .part then rename, uploaded-size check, conflict refusal unless replacing | Same-size files are skipped without content verification. Add persistent deployment manifests and explicitly named verification levels. Size equality must not be labelled checksum verified. |
| Multi-disc | Disc fields, metadata, conversion and replacement handling | Title ID comparison cannot prove complete disc sets; classify install-only discs and required additional content. |
| Region/language | Existing identifiers and metadata provide a foundation | Audit field provenance and completeness; add preferences and release warnings before bulk deployment. |
| Jobs | Browser-independent tasks, resource queues, SQLite history, cancellation, SSE | Interrupted jobs become failed after restart; no stage recovery. Add transfer metrics, retry failed items, pause/resume and scheduling. Active events are held in memory and saved on completion, not checkpointed continuously. |
| Capacity | Transfer plans calculate source tree bytes; FAT32 limits checked | Console free-space discovery/manual capacity, reserve and replacement accounting. |
| RomM | No RomM integration found in reviewed console/library flow | Add read-first API adapter and stable RomM entry mapping; use RomM metadata rather than create another authoritative catalog. |
| Download clients | SABnzbd/qBittorrent integration and download tracking modules | Improve container-aware diagnostics and shared-path validation; verify completion gates and cleanup policy before unattended import. |
| Metadata | IGDB module, cover cache, matching UI | Provider diagnostics, targeted refresh and Aurora integration need further review. |
| Updates/DLC/trainers | Existing content, updates and extras modules | Extend inventory and compatibility checks rather than duplicate existing installers. Preserve dashboard/plugin configuration. |
| UI | Comparison, selection, job page and transfer preview | Explain count units and evidence; group discs, preserve filters and show readiness/reuse/selected bytes. |
| API | Existing axum routes across the application | Publish a versioned API contract and stable error schemas, add readiness/configuration validation and stage retry endpoints. |
| Optional expansion | USB, extras, homebrew/content foundation | Defer expansion until deployment correctness is established; keep modules optional. |

## Delivery order and acceptance criteria

1. **Job diagnostics:** suppress unchanged step events across progress updates; close reconnect timers and in-flight catch-up on navigation. Regression checks must preserve real step transitions and progress. Implemented in this change; Rust test execution remains pending.
2. **Destination safety:** validate every path component, including temporary upload names, before any directory creation or deletion. Test long names, invalid components, collisions and multi-disc layouts against the fake server. Keep human-readable labels separate from physical paths.
3. **FTP capabilities:** make REST optional, reconnect after protocol desynchronization and distinguish authentication, unsupported command and transient transport errors. Add a fake-server mode rejecting REST; ordinary upload and cleanup must still pass.
4. **Deployment evidence:** persist file manifests and per-item stages. Report unverified, size checked, checksum checked, incomplete and conflicting states separately. Restart must retain evidence and require revalidation before reuse.
5. **Inventory reconciliation:** distinguish unique titles, source variants, discs, packages and files. A missing second disc or package data segment must remain visible even when the Title ID exists on the console.
6. **Unattended operation:** checkpoint progress, retry failed items with bounded reconnects, reuse validated GOD outputs, expose bytes/rate/ETA and capacity preflight. Preserve per-console serialization.
7. **Deployment packaging and RomM:** release images with provenance, readiness and upgrade checks, then add RomM integration using its stable identifiers. Follow with metadata, filters and optional modules.

## Current patch and validation

- `src/jobs.rs`: unchanged step descriptions no longer generate an event for every progress callback. Real transitions, including returning to an earlier description, remain visible. This affects new events; existing repeated history remains unchanged.
- `web/js/jobs.js`: closing a follower cancels pending reconnect timers and ignores catch-up responses that arrive after navigation.
- `tests/job_follower.mjs`: exercises scheduled reconnect cancellation and navigation during catch-up. Run with `node tests/job_follower.mjs`.
- Rust regression added alongside existing job tests. Run `cargo fmt --check` and `cargo test --locked jobs::tests` on a Rust-enabled host. Cargo is unavailable locally and the local Docker daemon is stopped, so compilation and Rust test results are unverified.
- No deployment, live-console transfer, library mutation or container upgrade was performed.

## Local Docker test procedure

Run `./scripts/test-docker.sh` from the checkout. It installs rustfmt in a disposable
Rust container, checks formatting, runs the locked Rust suite, then runs the browser
regression in a Node container. Docker cache volumes preserve dependencies and build
outputs. No production mounts or credentials are passed into these containers.

Use `bash -c`, not `bash -lc`, for commands in the Rust image: the login shell loses
the image's Cargo PATH. The slim image requires `rustup component add rustfmt`.
The initial build failure was a stale application version in Cargo.lock (0.15.5
instead of Cargo.toml's 0.15.6); dependency versions did not need to change.

### Follow-up validation, December 15, 2026

The previous unverified Rust/build status is superseded by these local Docker results:

- Locked Rust suite: 215 passed, 0 failed, 5 ignored. The ignored tests were not run.
- Browser follower regression: passed using host Node.
- Release image: `rustybox:job-fixes` built successfully on the Mac's ARM64 Docker engine.
- Isolated mock startup: `rustybox healthcheck` returned success; the temporary container was removed.
- Default parallel test linking hit a signal-9 resource failure; the successful retry used `cargo test --locked -j 1`.
- No production deployment or real-console testing was performed.


### Transfer reliability implementation

See [transfer reliability](transfer-reliability.md) for the implemented FTP retry,
verification, capacity and console index behavior. This supersedes the initial
backlog entries for those paths. The [Console workflow](console-workflow.md) covers
disc and package reconciliation, temporary conversion, Intel validation and
[per-item retry and bounded logs](console-workflow.md#jobs-and-recovery).
RomM API integration remains separate work.
