# GUI bug audit and egui review (2026-12-17)

## 1. Goal

A comprehensive bug check and GUI audit of the native app (`app/`), then fix
what is worth fixing and prove it with the repository gates.

## 2. Scope

- In scope: every `.rs` file under `app/src` that draws or manages egui state
  (`ui/`, `widgets/`, `app.rs`, `theme/`), plus the dialogs.
- Out of scope: the cloud-client crates (`crates/*`), the C# reference under
  `old/`, release packaging.

## 3. Method

1. **Gates first**: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace`,
   `./tools/audit-layout.ps1` (21 sub-GUIs x 5 size/theme/zoom variants, 105
   checks: inside window, inside parent, text not clipped, rows aligned).
2. **egui review** per the `egui-review` skill, codebase scope, four parallel
   general-purpose subagents with read-only missions:
   - A1 frame loop and repaint (blocking work, per-frame cost, missing
     `request_repaint`, unbounded drawing);
   - A2 IDs and widget state (stateful widgets without unique ids, index keys,
     state lost between frames, panel order, serde state);
   - A3 API and Rust correctness (removed/deprecated APIs, wrong response
     checks, missing `mark_changed`, borrow workarounds, `unwrap` on user
     input, dropped errors, wasm hazards);
   - A4 UX and accessibility (hardcoded colours, colour-only state,
     icon-only buttons, missing disabled hints, destructive actions,
     per-widget font sizes, missing progress, keyboard reachability).
   Each agent must confirm findings by following the code and score
   confidence (80+ confirmed, 60-79 investigate, below 60 dropped).
3. **GUI audit** (lead, not agents):
   - `./tools/render-ui.ps1 -All` and inspect every rendered sub-GUI in
     light and dark;
   - main-window pixel parity against `docs/screenshots/main-window.png`
     (`./tools/compare-reference.ps1`) stays at least at the committed
     scores;
   - compact/minimum sizes and 150% zoom: covered by the layout matrix.
4. **Triage**: the lead judges every finding: fix now, note in the plan, or
   reject with a reason.
5. **Fix and verify**: apply the accepted fixes, then re-run all gates from
   step 1 and commit.

## 4. Definition of done

- All gates green after the fixes.
- Every finding from step 2/3 is either fixed or recorded with a reason.
- No change to behaviour except where a finding requires it, and the
  functional tests still pass.

## 5. Findings and outcome (executed)

Sources: four parallel read-only egui review agents (frame loop, IDs/state,
API/Rust, UX/accessibility) and the lead's GUI audit (layout matrix, light and
dark renders, pixel parity).

### Fixed

| # | Area | Finding |
|---|------|---------|
| 1 | tests | Intermittent `STATUS_ACCESS_VIOLATION` when snapshot tests run in parallel (wgpu device teardown race); snapshot tests now take a shared lock. |
| 2 | both bars | Custom checkbox changed its value without `mark_changed()`, so the progress-overlay setting was never saved and the tree never refreshed. |
| 3 | sync results | Confirmed cloud import ran `block_on` on the UI thread (network uploads). Now spawned on the runtime with `AppEvent::CloudImportReady` and a busy overlay. |
| 4 | compare bar | Whole cloud tree walked every frame to test "any checked"; now uses the maintained `selected_files` count. |
| 5 | sync preview | Every comparison row built each frame; now a virtualized `TableBuilder`. |
| 6 | sync results | Transfer queue built every frame; now a virtualized `TableBuilder`. |
| 7 | history | Every history entry cloned each frame; rows are now borrowed. |
| 8 | filter bar | From/To date pickers shared one persistent widget id (both calendars opened together); each has its own `id_salt`. |
| 9 | settings | All settings tabs and sub-views shared one ScrollArea id (scroll position leaked between views); each view has its own salt. |
| 10 | accounts | Editor fields had unstable auto ids when the provider changed (cursor/undo bleeding between fields); fields now have stable salts. |
| 11 | file tree | The row-wide click target was registered after the checkbox/expander and swallowed their clicks; it is registered first and the row label is no longer selectable. |
| 12 | filter bar | Picking a date updated the model but never reapplied the tree filter. |
| 13 | accounts | Row cell labels stole clicks from the row selection target. |
| 14 | history | Backend errors were discarded and shown as an empty history; they are stored and rendered. |
| 15 | app | `refresh_trees` did not refresh the checked totals (stale "selected" label and Compare enablement). |
| 16 | file tree | Header scrollbar estimate used a 24 px row instead of the real row height. |
| 17 | both bars | Checkboxes were announced as "mixed" regardless of state; real state is reported now. |
| 18 | header | Hand-painted theme combo had no accessibility node and no focus ring. |
| 19 | toasts | White text failed contrast on the light dark-theme fills; text colour follows luminance and a status icon was added. |
| 20 | accounts | "Save & connect" left the modal dead with no busy indicator; a spinner and label are shown. |
| 21 | dialogs | Glyph-only buttons were named "✕"/"▾"; they now expose "Close" and "Expand/Collapse <folder>". |
| 22 | source bar | Edit/Delete were enabled with no share and had no hint; both are disabled with a reason tooltip, and the disabled Compare button explains itself. |
| 23 | history | "Clear completed" deleted persistent history without confirmation; a confirmation modal was added. |
| 24 | shell | Focus is now visible on the custom checkboxes and the theme combo, and the splitter shows its grip when focused. |

### Deferred (documented, not done)

- Backup export/preview/import still runs PBKDF2 on the UI thread (bounded,
  sub-second freeze per click); moving it to the runtime needs three new
  events and is tracked as follow-up.
- The download-history grid still lays out every visible row (the per-frame
  clone is gone); virtualizing it needs a fixed-height table refactor.
- Focus rings on every remaining hand-painted control (tree rows, account
  rows, painted close button) and consolidating the type scale: the sizes
  deliberately match the reference screenshot, so a scale refactor is a
  separate design task.

### Rejected with reason

- "Custom combos keep light-theme colours in dark mode": intentional. The
  reference screenshot shows the native WinForms combo and date picker
  staying light in dark mode, and the parity goal is to look like the
  original; the light field, white frame and blue focus selection are
  reproduced literally.

### Verification

`cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
`cargo test --workspace` and `./tools/audit-layout.ps1` are green. Main-window
pixel parity did not regress (header 93.9, source 92.9, filter 92.5, tree
98.9, compare 93.0).

## 6. Screenshot folder (for user review)

`snapshot_every_sub_gui` renders every sub-GUI (22 cases) in the dark and
light themes into `app/tests/snapshots/gui-<case>-<theme>.png`:

```powershell
$env:UPDATE_SNAPSHOTS='1'
cargo test -p cfb-app snapshot_every_sub_gui -- --ignored
Remove-Item Env:UPDATE_SNAPSHOTS
Copy-Item app/tests/snapshots/gui-*.png target/gui-screenshots/ -Force
```

`target/gui-screenshots/` holds the 44 images ready to be annotated one by
one. The defaults used there are 1180x780, no zoom, the fixture data and the
same case construction as the layout audit, so what the audit checks is what
the screenshots show.

