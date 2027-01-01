# Changelog

All notable changes to Cloud Folder Browser Reimagined are documented here.

## [1.0.12] - 2027-01-01

### Added

- Support TRAWL through its FlareSolverr-compatible `/v1` API for browser sessions.
- Document how to configure and test the local browser solver in Settings.

### Fixed

- Use `http://127.0.0.1:8191` when the browser solver URL is blank, including for saved settings.
- Normalize solver URLs with an existing `/v1` suffix and trailing slashes.

## [1.0.11] - 2026-12-30

- Show overwrite confirmation in `Ask` mode and honor cancellation while it is open.
- Keep cloud imports bound to their original share and support Yandex public single-file links.
- Coordinate download history, checksum manifests, and folder caches across app instances.
- Cancel superseded comparisons, report local path conflicts, and support deep folder caches.
- Stage archive extraction before replacing files and reject invalid partial download paths before sending requests.
- Correct transfer counts, bound WebDAV listings, and report FogLink HTTP errors.
- Publish a standalone Windows x64 EXE alongside the installers and portable ZIP, with SHA-256 checksums for all four downloads.

## [1.0.10] - 2026-12-23

### Fixed

- Yandex Disk deletes and other bodyless successes no longer report a JSON
  error, and WebDAV listings keep a valid date when a later duplicate property
  is malformed.
- WebDAV partial uploads announce the correct inclusive `Content-Range` and
  reject empty content.
- The MEGA meta-MAC is compared in constant time.
- Segment cleanup tolerates a missing output directory, and the resume
  validator sidecar is written only after the partial file was opened, so a
  failed open cannot make the next retry mix two remote representations.
- MEGA public-link loading honours per-provider proxy rules, and debrid
  account checks and link resolution use the app's configured HTTP client.
- FogLink timestamps without an offset are read as local time, like the C#
  app and the folder model.
- Credentials no longer print the share password in `Debug` output.
- The Settings dialog no longer closes (discarding the draft) on a backdrop
  click, and backup import/export cannot be started twice or report success
  after cancellation.
- "Only changed files" now reaches the comparison (`skipMatchingFiles`) and
  the tree filter keys on up-to-date rows, so it can actually hide them.
- Checking or unchecking a folder also updates files hidden by the
  only-changed filter, so stale checks do not reappear.
- Compare folders is disabled while a share is loading, and the sync-results
  import button is disabled while an import runs.
- Sizes no longer render as `1024.00 KiB`, the queue summary spells out
  `0 B`, and the folder date filter matches the WinForms behaviour.
- WebDAV paths under a base path containing escaped characters are no longer
  double-encoded, range downloads reject a body shorter than the requested
  range, and per-call headers replace configured duplicates.
- A `null` MEGA API response is retried like the C# client instead of failing.
- Web-index providers respect a quoted `>` in anchor attributes, ignore
  non-anchor tags such as `<abbr>`, decode names exactly once, and keep The
  Trove's `Created` timestamp at the minimum.
- A blank public-file URL name falls back to the provider's download name.
- Sync results only transfer the files checked in its tree, and cancelling a
  backup operation clears the busy state instead of trapping the dialog.
- UDP network diagnostics use the selected resolver preset instead of the
  disabled custom-server field.
- Add, Edit and Delete are disabled while a share loads, and a superseded
  load no longer reports a bogus failure.
- Retrying the same history id reopens the downloads-finished dialog.
- Saved splitter and progress-overlay positions clear their dirty flag.
- Folder sizes keep their aggregate when the tree is filtered, and Segoe UI no
  longer heads the monospace family.
- Segment sidecars are validated case-insensitively, archive-password writes
  are cancellation-aware, probe range anomalies fall back to a single stream,
  host semaphores are not evicted while in use, proxy rules round-trip through
  serde, retry backoff releases the global slot, and unexpected segment
  cleanup matches by file name.
- Deeply nested MEGA and AllSync shares are rejected instead of overflowing
  the stack.
- A cancelled retry records its transfer as paused, and retry backoff no
  longer holds a global download slot.
- Resumed segmented downloads no longer trust a full-length segment without a
  persisted hash, and their pre-flight hashing stops on cancel.
- Cross-job artifact collisions are rejected before a transfer batch starts.
- Oversized settings values saturate instead of turning negative in a backup.
- A failed `shares.json` write leaves the loaded shares unchanged.
- Backup request ids are process-wide, so a late result cannot land in a
  reopened dialog.
- The downloads-finished dialog reopens after a retried history id, since
  every status is tracked.
- Escape closes the inline proxy-rule editor, and backup Export/Open cannot be
  started twice.
- The account toast no longer claims a connection for an inactive account,
  the route list refreshes after removing an account, and duplicate share
  names are rejected.
- The folder date filter keeps matching child rows, as the Aga.Controls tree
  does.
- Proxy secrets are held in zeroizing buffers, a failed share-credential read
  no longer lets the next save erase every saved share password, and that file
  is replaced atomically.
- The share editor warns when a link uses plain `http://`.
- Web-index parsing keeps a quoted `>` inside attributes, ignores non-anchor
  tags, decodes names once, recovers unclosed elements, keeps trailing slashes
  in unquoted hrefs, and both it and AllSync/WebDAV no longer collapse
  distinct non-UTF-8 percent escapes; WebDAV rejects out-of-range content
  lengths.
- MEGA public-folder downloads send the share id with the download lookup.
- Backups carry the saved share-password cache, import both the current share
  format and the legacy C# dictionary, and never erase the cache with an empty
  backup field.
- MEGA transfers use the MEGA per-provider proxy rule (other providers still
  need their identity persisted on the job).
- The sync comparison uses the exact floating-point size tolerance, Windows
  path comparison normalizes separators, retry backoff has a one-second floor,
  and the backup password length counts UTF-16 units.
- Finishing a network test no longer clears the backup dialog's busy state,
  and editing an account with an unknown provider no longer rewrites it as
  MEGA.
- Per-provider proxy rules now apply to transfers too (resolved from the
  share URL), activating an account verifies its stored credentials first in
  the background, a cancelled transfer no longer blocks the next
  downloads-finished dialog, and a failed checksum-manifest write is reported
  in the history entry instead of being dropped.
- MEGA request errors no longer include the request URL (which carries the
  session id), and unknown MEGA node types are skipped instead of failing the
  whole share.
- Legacy DPAPI account secrets are refused when exporting a settings backup,
  like the other legacy secrets.
- WinHTTP per-protocol proxy lists without the requested scheme fall back to
  direct, and empty SOCKS entries are ignored.
- Saved-folder caches accept missing collections and a missing name like the
  C# constructor, and local folder paths use the platform separator.
- A DoT endpoint's `tls://` scheme is accepted in any case.
- Direct and MEGA-native routes no longer attach the automatic debrid
  resolver, the app's HTTP clients honour "Bypass proxy for local addresses",
  and the blocking MEGA client honours the configured DNS resolver.
- A superseded share load no longer reports a failure, the new-files folder
  uses the local day, and a preferred route whose account was removed resets
  to Automatic.
- Background results are routed to the dialog instance that owns the request
  id, and date columns sort by instant instead of ISO text.
- Installer fixes: quoted NSIS uninstall/display-icon paths, an NSIS icon,
  HKLM key paths for the per-machine MSI registry component, no MSI
  downgrades, and guards that stop the MSI and NSIS builds from being
  installed side by side.
- PAR2 repair with a PAR2 set present but no tool configured now fails
  instead of extracting un-repaired data, and a DoT endpoint with port 0
  falls back to 853.
- Public-file URL names keep distinct non-UTF-8 escapes, and an undecodable
  share-password cache is left untouched instead of being overwritten.
- The tree date filter uses the displayed local date, the progress-overlay
  checkbox now gates the busy overlay, row clicks work in every column, the
  share combo follows the active share unless the user picked one, the whole
  date field opens the picker, the header width matches the scrollbar, toast
  text picks the higher-contrast colour, and the pane titles match the
  reference ("Cloud files"/"Local files").
- Build/test infrastructure: one rustls TLS stack (reqwest defaults are
  disabled), a declared Rust 1.85 MSRV, a Linux `cargo check` job for the
  non-Windows branches, LF endings for shell scripts, snapshot mismatches now
  fail their test, the dead Tauri-era benchmark was removed, and the render
  script fails when no snapshot test matches.
- Documentation was brought in line with the native egui app (AGENTS, STATUS,
  DECISIONS, GUI-MAPPING, performance, testing, old/README, README), and
  AGENTS.md plus docs/superpowers/ are tracked again.
- The Automatic route tries every usable debrid account (ignoring empty
  secrets), the history provider column uses the real `CloudServiceType`
  names, folders sort before files in both directions, nested debrid `data`
  no longer shadows a named field, Unix target validation no longer rejects
  system symlink ancestors, legacy saved caches derive
  `SizeTopDirectoryOnly` from `Size`, and the download speed readout matches
  the reference format.

## [1.0.9] - 2026-12-17

### Changed

- The desktop UI is now a native Rust egui application instead of Tauri/WebView2:
  the Tauri shell, HTML/CSS/TypeScript frontend and the Node.js build step are
  gone. All main-window, settings, accounts, download history, sync
  preview/results, share and FogLink workflows are available in the native
  window. Releases keep the MSI, NSIS installer and portable ZIP.
  Measured idle memory of the release build: ~95 MB private / ~135 MB working
  set in a single process, with no WebView2 runtime or child processes.
- The executable now carries the application icon in Explorer and the taskbar.

### Fixed

- Starting transfers and encrypted settings backups run in the background, so
  the window no longer freezes while MEGA links resolve or a backup password is
  derived.
- The download history, transfer queue and sync preview tables lay out only the
  visible rows; the history filter runs once per frame.
- Stacked dialogs of the same type no longer share widget ids, where a click
  could act twice.
- Checked files, expansion and selection no longer leak from one cloud share
  into another.
- A stale snapshot no longer reverts the share the user picked, the splitter
  position or the progress overlay toggle.
- The "all downloads finished" dialog waits for the whole queue instead of the
  first terminal event.
- Credential prompts and the share editor take keyboard focus; Enter saves the
  share editor; clicking outside a form no longer discards typed text.
- Progress events keep a failed job's error message, and the status percent no
  longer snaps to zero at completion.
- Compare-bar checkbox labels are ellipsized instead of running into the next
  control, tree date/size cells clip to their column, and empty states plus
  keyboard focus rings were added to the tree, accounts and proxy rules views.
- Proxy rules and provider health grids spread over the dialog width, and the
  sync results dialog no longer grows past the window.
- Yandex free-space math saturates, and a failing account store surfaces as an
  error instead of silently disabling the debrid link resolver.

## [1.0.8] - 2026-12-15

### Changed

- Second density pass after feedback that the settings dialog still looked
  oversized: base text is now 13px (from 15px), buttons and inputs are
  28-30px tall, grid and tree rows are tighter, and the settings dialog is
  capped at 860px wide with larger vertical margins instead of filling the
  window.


## [1.0.7] - 2026-12-15

### Fixed

- Restore a desktop-scale typography: the UI no longer multiplies the WinForms
  font sizes by 1.5 on top of the monitor's own DPI scale, so the main window
  and dialogs are no longer oversized and no section dwarfs the rest.

### Changed

- Every dialog now has an explicit close (×) button in its header.
- Long settings dialogs keep their footer actions pinned while the body
  scrolls, settings cards reflow to one column on narrow windows, and short
  confirmations use a compact dialog width.
- The FogLink dialog reopens with the saved server address.


## [1.0.6] - 2026-12-15

### Fixed

- Drain aborted segmented-download workers before removing their artifact and
  before falling back, so Windows file handles cannot make the cleanup fail.
- Verify and record a download's SHA-256 after PAR2 repair or archive
  extraction instead of before, and treat the preserved remote timestamp as
  best effort so a committed file cannot be reported as failed.
- Only skip an already completed download when the same history entry's file
  still exists at its recorded size; deleted or replaced files download again.
- Ignore a stale run's finalization after cancel-and-retry so it cannot remove
  the new run's control or overwrite its status.
- Deduplicate transfers by destination, honour the plan's explicit Overwrite
  action, insert a queue row and its control together, and apply the configured
  overwrite mode to history retries.
- Keep exact transferred byte counts (instead of rounding through percent),
  clear stale retry errors on progress, and keep FIFO order for equal jobs.
- Report an overlapping manager run as an error instead of silently dropping
  its jobs, and take the per-host limit before the global limit.
- Include the segmented layout's temporary manifest in artifact validation and
  cleanup, and handle bare relative output file names.
- Scope WebDAV Basic credentials and custom headers to the configured origin so
  a server-supplied absolute link cannot leak them to another host.
- Retry MEGA congestion responses with bounded backoff, reject zero or
  oversized server-supplied RSA components, redact secrets from `Debug`
  output, and compare file MACs in constant time.
- Apply the Windows system proxy to fallback provider clients (including the
  blocking MEGA transport) and bound the MEGA API request time.
- Make AllSync listings cancellable, fail instead of silently dropping entries,
  and merge saved share passwords instead of overwriting newer ones.
- Treat a premature Yandex listing page as an error, surface non-JSON error
  bodies, and accept bracketed IPv6 custom DNS endpoints.
- Propagate checksum-manifest read errors so a transient failure cannot wipe
  saved baselines, validate the saved cloud-folder type marker exactly, and
  keep DNS fallback and debrid resolver state bounded.
- In the Tauri app: clean up pending credential prompts when their future is
  dropped, and keep the configured overwrite mode for history retries.
- In the UI: preserve tree check and expansion state across filters and
  repaints, render toasts and context menus inside the top-layer dialog, never
  save proxy rules before they loaded, repaint after local folder selection,
  comparison and partial list imports, serialize theme and overlay saves with
  revert on failure, ignore stale history loads, and guard double saves and
  overlapping account actions.

### Verification

- `cargo fmt --all --check`, `cargo clippy --workspace -- -D warnings`, and
  `cargo test --workspace` pass.
- The Tauri crate passes clippy and its 64 tests; the frontend passes
  `tsc --noEmit` and 102 Vitest tests.


## [1.0.5] - 2026-12-14

### Fixed

- Remember the remote checksum across retries so a resumed download cannot
  silently mix old and new remote content.
- Ignore range-only `Content-MD5` on 206 responses instead of rejecting valid resumes.
- Persist remote validators beside `.part` files and send `If-Range`, so a
  changed remote file restarts from zero after an app restart.
- Show Windows local-path collisions in Compare before queueing.
- Prevent batch retry from queueing duplicate destinations; distinguish Resume from Retry.
- Discard in-flight Compare results when the share changes and restore controls.

### Changed

- Make the Rust workspace and Tauri desktop application the primary project.
  Preserve the original WinForms solution, tests, and build tools under `old/`.
- Open the desktop window at 1100 × 680 logical pixels and make its controls
  fit the 900 × 560 minimum window.
- Build MSI, NSIS, and portable Windows packages with SHA-256 checksums.

## [1.0.4] - 2026-10-14

### Fixed

- Encrypt and scope portable AllSync credentials, pass authentication context
  to downloads, and prevent reuse of a previous share's credentials.
- Handle absolute WebDAV hrefs, distinct folder case, and empty AllSync shares.
- Distinguish rounded web-index sizes from exact lengths and preserve large
  integer byte counts and literal percent characters in generated paths.
- Recover stale unknown-size partial downloads after HTTP 416, accept chunked
  downloads with estimated sizes, and preserve remote modification times.
- Reject unsafe explicit Windows targets and existing download-path reparse
  points, and validate saved-folder metadata before replacing the current tree.
- Keep search callbacks consistent with control lifetime and the latest edit;
  display cloud/local names containing `+` and `%` literally.

### Verification

- 469 passing tests, including 44 additional regression cases.
- Release build with warnings treated as errors.

### Changed

- Update GitHub Actions to Node.js 24 versions and reject release tags that do
  not match the application version.
- Preserve local portable settings when rebuilding release packages.
- Simplify the English documentation and clarify supported sources and limits.

## [1.0.3] - 2026-10-01

### Fixed

- Preserve existing files during failed overwrites and validate HTTP resume,
  byte ranges, remote checksums, and content encoding before completion.
- Prevent unsafe reuse of saved segments without a remote version validator,
  cancel sibling workers promptly, and reject transfer target/artifact collisions.
- Keep queued jobs and completed files consistent through pause, retry, and
  cancellation, including cancellation after optional post-processing starts.
- Restrict source credentials to their origin and apply cookie domain, path,
  and Secure rules through redirects and refreshed browser sessions.
- Correct WebDAV parsing, requested subfolder paths, Unicode authentication,
  AllSync/Qloud decoding, FogLink trees, and unknown-size metadata.
- Correct sync preview rename/reset behavior, selection preservation, sorting,
  and size totals; maintain one active account per provider.
- Make history, checksum, account, and folder-cache writes atomic and retain
  usable state when writes or saved-data loading fail.
- Validate saved folder types, MEGA sessions, retry entries, DNS responses,
  cache TTLs, network settings, and encrypted backup contents.
- Protect ZIP extraction from unsafe Windows paths and junctions, stop external
  processes on cancellation, and select matching PAR2 recovery files.
- Preserve JDownloader URL encoding and user data during export failures.

### Changed

- Encrypt and scope saved share passwords while keeping encrypted backups
  portable across Windows users.
- Expand the automated regression suite from 150 to 425 tests.
- Exclude local and generated data from source archives.

### Verification

- Release solution build: zero warnings and zero errors.
- Full regression suite: 425 passing tests, zero failures, and zero skipped tests.
- NuGet advisory check: no vulnerable packages reported.
- UI snapshots inspected for the main window, sync preview, and download history.

Live OAuth/cloud providers and optional external tools were not all tested
end-to-end. See [testing and known limits](docs/testing.md) for validation scope.

## [1.0.2] - 2026-09-23

### Fixed

- Corrected MEGA shared-folder node decryption when a node carries multiple encrypted keys, preventing deserialization errors from appearing as file names.
- Preserved shared keys across child nodes and recognized the selected share root correctly.
- Fixed MEGA folder and file link parsing, including root folders and links to selected children.

## [1.0.1] - 2026-09-20

### Fixed

- Prevented the final download-behavior option from being clipped at higher Windows display scaling settings.

## [1.0.0] - 2026-09-01

### Added

- Encrypted multi-account management for cloud, WebDAV, and debrid providers.
- Automatic direct/native/debrid route selection with scoring, refresh, and cooldown handling.
- Dropbox, Google Drive, TeraBox, generic HTTP(S), and portable provider support.
- Resumable segmented transfers, persistent byte maps, remote checksum validation, and a fair per-host scheduler.
- Sync preview with per-file Download, Overwrite, Skip, and Rename actions.
- Persistent download history, bandwidth limits, live speed, ETA, and pause/resume controls.
- DNS-over-HTTPS, DNS-over-TLS, proxy rules, diagnostics, and provider health checks.
- Password-encrypted settings/account backups and optional SHA-256 integrity manifests.
- Optional safe archive extraction and PAR2 repair integration.
- System, light, and dark themes, refreshed application branding, and a themed loading animation.
- Automated Windows CI and reproducible release packaging.

### Changed

- Updated the application version and release identity to v1.0.0.
- Updated in-app release links to `Halo1211/cloud-folder-browser-reimagined`.
- Migrated the application and bundled libraries to SDK-style .NET 9 projects.

### Upstream

- Forked from [ptrsuder/cloud-folder-browser](https://github.com/ptrsuder/cloud-folder-browser), retaining the original public-folder browser and local comparison workflow.
