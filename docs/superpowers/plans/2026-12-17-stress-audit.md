# Stress audit with 1000 entries + comprehensive bug check (2026-12-17)

## 1. Goal

Prove the GUI stays correct with large data sets and fix every defect found, then
re-run a comprehensive bug review on the changed code.

## 2. Phase A - 1000-entry simulation and layout audit

For each list-heavy view, inject 1000 synthetic entries and run the same layout
checks as the audit (`inside window`, `inside parent`, `text fits`,
`rows aligned`), then fix whatever fails:

| View | State field | Entries |
|---|---|---|
| Main window cloud tree | `MainWindowState::cloud_tree` | 1000 nodes |
| Download history | `DownloadHistoryState::entries` | 1000 rows |
| Sync preview | `SyncPreviewState::working` | 1000 rows |
| Sync results queue | `SyncResultsState::queue` | 1000 jobs |
| Accounts | `AccountsState::accounts` | 1000 accounts |
| Proxy rules | `ProxyRulesState::drafts` | 1000 rules |

Rules:
- Content scrolled below the viewport is allowed (the audit's non-strict rule);
  horizontal overflow, clipped text and misaligned rows never are.
- Long names/paths must truncate, not overflow.
- Views that lay out every row each frame get virtualized when the stress test
  shows they must (Grid -> TableBuilder / show_rows).

### Phase A results (2026-12-17)

- New test `thousand_entries_keep_every_view_usable` (app/src/ui/main_window.rs) runs the
  full layout audit with 1000 entries per view, at 1180x780 (100%) and 1350x840 (150%):
  main tree, download history, sync preview, sync results queue, accounts, proxy rules.
- Fixed: the Sync results dialog could grow past the window and clip the queue's last
  row; the modal now caps its height to the window and the queue table takes only the
  remaining space (with a margin).
- Verified the data really loads: the main tree row count is asserted (it is virtualized,
  so the dump alone proves nothing); the grid views lay out all 1000 rows in their scroll
  areas, and the table views stay virtualized (visible rows only). No view needed extra
  virtualization at 1000 entries.

## 3. Phase B - Comprehensive bug check

1. Re-run the four read-only egui review missions (frame loop, IDs/state,
   API/Rust, UX/accessibility) on the current app code with subagents.
2. Re-check the earlier findings' status.
3. Triage every finding: fix, defer with a reason, or reject with a reason.

### Phase B results (2026-12-17)

Four independent read-only reviews (frame loop, IDs/state, API/Rust, UX/accessibility).

Fixed:
- Transfers start in the background (`spawn_start_transfers` + `AppEvent::TransfersStarted`); the
  button is disabled while starting and the queue arrives by event.
- Settings backup export/preview/import run in the background (`SettingsBackup*` events); the busy
  state stays until the result and the imported snapshot is applied from the event.
- "All downloads are finished" waits for the whole queue (seeded run + queue-idle gate).
- Stacked dialogs of one type get per-instance Modal ids (Sync results, Sync preview, Finished).
- Cloud tree checks/expansion belong to one share (`FileTree::set_share`).
- Snapshot syncing no longer reverts a user-picked share, splitter move or overlay toggle.
- Tree expander ids are keyed by node; the credential prompt uses one fixed id.
- Progress events keep a failed job's error and the progress label resets; the status bar keeps
  its percent on terminal events (100% on Completed).
- Compare-bar checkbox labels are ellipsized to their cell; the pause button is disabled when
  nothing can be paused.
- Empty states for the accounts grid and the proxy rules (the tree panes stay blank like the
  reference; an active name filter shows a hint);
  backdrop clicks no longer discard typed text in the credential prompt, share editor, FogLink,
  sync preview and account editor; the credential prompt and share editor take focus, and Enter
  saves the share editor.
- Focus rings and accessible names for the tree rows/checks, account rows, history checkbox and
  status badge, and the pane splitter.
- Tree date/size cells clip to their column; Yandex free-space math saturates; link-resolver store
  errors propagate; `transfer_tree` builds in linear order; account rows are borrowed, not cloned;
  history filters once per frame.

Deferred with a reason:
- Remaining short `block_on` disk/keyring calls and same-frame busy flags: the long operations
  (transfers, backup KDF) are fixed; these are short synchronous writes, and the native file
  dialogs are modal by nature.
- Coalesced progress flush on a timer: progress is throttled per job and the next event flushes it;
  a timer would wake the runtime for every idle transfer.
- Row-rebuild cost in FileTree, cloud-tree deep clones and the snapshot scan: structural
  optimizations that touch the whole data flow; measure first.
- Grid rows are position-keyed: scoping a row with `push_id` breaks the Grid's column bookkeeping
  (verified by the stress audit), and the cell values live in app state, so only focus state moves.

Follow-up (same day): the download-history table was then virtualized with
`egui_extras::TableBuilder` (the 1000-entry audit drops from 9091 to 576 laid-out nodes) and the
run buttons/queue seeding got tests, so the history item is closed after all.

Rejected with a reason:
- Disabled Compare button styling: the reference keeps the accent fill, only dimmed (the parity
  score drops from 93% to 86% with a neutral fill), so parity wins.
- Header Tab order (right-to-left): the header layout follows the reference.
- Dark danger text 4.19:1: the palette matches the WinForms reference; parity is the spec.
- Toast lifetime: transient messages match the reference message box; errors are re-shown where a
  persistent surface exists.
- Button order/titles vs the reference: the port applies one convention (primary rightmost); the
  reference itself is inconsistent.
- Tree context menu keyboard route: right-click matches the reference; shortcuts would be a feature.

## 4. Phase C - Verification

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -D warnings`,
  `cargo test --workspace`, `./tools/audit-layout.ps1`.
- Regenerate the sub-GUI screenshots and the parity scores.
- Rebuild the release artifacts.

## 5. Definition of done

- The 1000-entry stress test passes for every view (or the remaining issue is
  documented with a reason).
- Every review finding is fixed or recorded.
- All gates green, release rebuilt.
