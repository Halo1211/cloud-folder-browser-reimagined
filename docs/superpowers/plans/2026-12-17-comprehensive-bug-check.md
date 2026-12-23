# Comprehensive bug check across the whole workspace (2026-12-17, v1.0.9)

## 1. Goal

Find and fix correctness bugs everywhere - not only in the GUI - before the
1.0.9 release: the ten Rust crates, the app backend/service glue, and the
egui UI. The C# code under `old/` is the behavioural specification.

## 2. Phase 0 - Version and packaging

- [x] Bump `app/Cargo.toml` to 1.0.9 (README badge, CHANGELOG).
- [x] Embed the application `.ico` into the executable (`app/build.rs` +
  `app/assets/app.rc`), so Explorer and the taskbar show the product icon.
- [ ] Rebuild the release artifacts.

## 3. Phase 1 - Baseline

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `./tools/audit-layout.ps1`

## 4. Phase 2 - Independent read-only reviews

Six review missions, one per area, each reporting severity, file:line,
evidence and a suggested fix (high-confidence findings only):

| Mission | Area |
|---|---|
| A | `crates/mega-client` - AES crypto, node parsing, login, public folder links |
| B | `crates/webdav-client` + `crates/yandex-disk` - protocol clients |
| C | `crates/cfb-net` + `crates/cfb-winproxy` - HTTP, DNS (DoH/DoT), proxy, bandwidth, FlareSolverr, debrid |
| D | `crates/cfb-download` - queue, resume, segmented downloads, history, checksums, post-processing |
| E | `crates/cfb-providers` + `cfb-model` + `cfb-accounts` + `cfb-export` |
| F | `app/src` backend glue - `backend.rs`, `service.rs`, `events.rs`, `credential_broker.rs`, settings persistence |

The UI was already reviewed in `2026-12-17-stress-audit.md`.

## 5. Phase 3 - Triage and fix

For every finding: fix, or record why it is deferred/rejected in this file.
High and medium findings are fixed; low findings are fixed when cheap and safe.
Each fix gets a regression test.

Also resolve the remaining visual defect from the user's crop (an empty bordered
box with a vertical line) once they say which screen it came from.

### Phase 3 results (2026-12-17)

Fixed (with tests where the behaviour changed):
- `mega-client`: plain file links send the public handle `p` (was `n`, so file links could not be
  resolved); logout sends `sml` and clears the local session even when the request fails; the
  legacy password byte packing matches the C# word packing for characters above U+00FF; bare
  integer API responses retry `-3` like an array response; links with a trailing slash parse;
  the default transport has a connect timeout and API calls a total timeout.
- `webdav-client`: range downloads require `206` (a `200` would corrupt the assembled file) while
  plain downloads accept both like C#; `MOVE`/`COPY` accept `204`; the default client keeps
  cookies like the C# handler; parent filtering also compares origin/query; caller-supplied paths
  escape a literal `%` while hrefs keep their escapes.
- `yandex-disk`: `total`/`limit`/`offset` are read from `_embedded` (folder listings were truncated
  at one page); base URLs lose any query/fragment; the default client has a timeout.
- `cfb-net`: SOCKS proxy credentials are put in the proxy URI (basic_auth only works for HTTP);
  one shared WinHTTP session plus a 30 s resolution cache instead of blocking WPAD/PAC discovery
  per connection; host-semaphore pruning keeps semaphores that other tasks hold; a user
  cancellation no longer counts as a host failure; the JoinError path drains aborted workers; a
  locked sidecar after a finished rename no longer fails the download; proxy port 0 is rejected.
  `cfb-net` now declares reqwest's `blocking` feature it was using through feature unification.
- `cfb-providers`/`cfb-model`/`cfb-accounts`: an unreadable account store is an error, not an empty
  store that the next save would overwrite; proxy URL validation agrees with the runtime validator;
  one shared local-target classifier (IPv6 literals); providers use `CloudFolder::add_file` so the
  folder date reflects the files; naïve index dates are local time like C#; size parsing cannot
  saturate at `i64::MAX`; the Google Drive `?id=` fallback applies whenever `/kind/d/id` does not
  match; reparse-point regular files (OneDrive placeholders) are scanned; the backup length is a
  checked `i32`; an empty saved-folder cache loads as an empty folder.
- `cfb-download`: a cancel during a resolver retry delay records Paused (was Failed); a naïve
  Json.NET timestamp no longer makes the whole history unreadable; an oversized partial is
  discarded on `416`; the size-tolerance doc and default match the C# (0.999 ratio); a status
  update keeps a previously recorded SHA-256.
- `app`: `start_transfers` prepares jobs (network, destinations) without holding the enqueue lock
  and commits rows/controls together, so a retry from the UI cannot freeze behind MEGA round
  trips and a failure cannot leave half the plan running; events from a superseded run are
  dropped; an empty plan reports "Nothing to transfer" instead of the old queue; the route list
  refreshes after account changes; a rejected share delete no longer cancels a running load; the
  MEGA login/import transport honours the configured proxy; the Automatic debrid route prefers the
  most recently activated account.

Deferred with a reason:
- `cfb-download` `same_run` is per manager, not per run: the app builds a fresh manager per run,
  so there is no live impact; a per-run identity needs an API change.
- Blocking `std::fs` calls inside async code: each call is short and the heavy work is already on
  `spawn_blocking`; a full audit would churn many call sites for robustness only.
- `app` synchronous snapshot with a full local scan, queue pruning by id order, and the deep
  snapshot clones: they need a snapshot event / new queue metadata / `Arc` trees across the data
  flow; measure first.
- `AppService` runtime shutdown: `Runtime` waits for blocking tasks on drop, but bounding it needs
  an `Option<Runtime>` refactor across every spawn site.
- AllSync password-store adapter swallowing load failures: matches the C# behaviour; saving is
  skipped only if the load error is surfaced, which is a store-API change.

Rejected with a reason:
- `MEGA` error codes flattened into a message: the code stays in the text; callers do not match on
  it anywhere in this app.

## 6. Phase 4 - Verification

- [ ] Full gates (Phase 1) green after the fixes.
- [ ] Regenerate the GUI screenshots and parity scores.
- [ ] Rebuild the release (MSI, NSIS, portable ZIP, SHA256SUMS) and commit.

## 7. Definition of done

- Every high/medium finding fixed with a test, or documented with a reason.
- All gates green, release 1.0.9 rebuilt, working tree committed.
