# UI Parity Plan — native egui vs the original GUI

Status: living document. Use it to continue the parity work in a fresh session.

## 1. Goal and definition of done

The native egui app (`app/`) must look and behave like the original GUI:
the WinForms reference under `old/CloudFolderBrowser/` and the reference
screenshot `docs/screenshots/main-window.png` (1462x956, dark theme).

"1000% similar" cannot be guaranteed pixel for pixel: egui rasterises its own
widgets and text (grayscale antialiasing) while the original was rendered by
WinForms / a browser. The measurable goal is:

- Geometry parity: band heights, control frames, column widths and paddings
  within a few pixels of the measured reference.
- Palette parity: exact theme tokens.
- Zero structural defects: nothing outside its container, no clipped text,
  no misaligned rows, in every sub-GUI and at every supported size.
- Feature parity with the old frontend (see the checklist in section 6).

## 2. Current state (2026-12-17)

Pixel parity of the main window against the reference screenshot
(1440x900 client area, dark theme, measured with `tools/compare-reference.ps1`):

| Band    | Match  | Mean abs diff |
|---------|--------|---------------|
| header  | 74.0%  | 58.5 |
| source  | 74.7%  | 54.6 |
| filter  | 75.3%  | 103.0 |
| tree    | 87.4%  | 25.0 |
| compare | 65.2%  | 72.7 |

Structural audit: **105 checks pass** (21 sub-GUIs x 5 variants, see section 4).
`cargo test --workspace`, `cargo clippy --workspace --all-targets -D warnings`
and `cargo fmt --check` are green. Release artifacts build.

## 3. Reference materials

- `docs/screenshots/main-window.png`: the only reference screenshot.
  Client area starts at image (11, 45); client size 1440x900.
  Measured bands: header 68, source 154, filter 52, workspace 548, compare 78.
  Measured palette: window `#171714`, surface `#20201d`, accent `#d6a15b`.
- `old/CloudFolderBrowser/`: WinForms forms and designer files (layout truth
  for dialogs, labels, control order).
- The old web frontend is in git history at `4e0b656^:app/src/` (TS + CSS).
  Useful CSS facts were extracted from `styles.css` there; read it with
  `git show 4e0b656^:app/src/styles.css`.
- `target/parity/reference-measurements.md`: per-band element frames measured
  from the reference screenshot (regenerate it if lost, see section 8).

## 4. Tools

All tools live in `tools/` and run from the repository root.

```powershell
./tools/audit-layout.ps1                # all sub-GUIs, all variants
./tools/audit-layout.ps1 -Case settings # one case (env CFB_AUDIT_CASE)
./tools/render-ui.ps1 -All              # render PNG snapshots to app/tests/snapshots
./tools/compare-reference.ps1           # band scores + side-by-side images
```

- `audit-layout.ps1` runs `dialogs_fit_the_window_without_clipped_text`
  (`app/src/ui/main_window.rs`). It opens each sub-GUI and checks every
  AccessKit node: inside the window, inside its parent, text fits horizontally
  and vertically, and side-by-side siblings share a vertical centre. At small
  sizes, content scrolled below the viewport is allowed but the footer chrome
  must still fit. Variants: light 1000x625, light 900x560 (minimum), dark,
  zoom 150% at the supported minimum, zoom 150% at the default size.
  `CFB_AUDIT_DUMP=1` prints every node rect.
- `render-ui.ps1` renders snapshots with `UPDATE_SNAPSHOTS=1` (needs the
  `snapshot` + `wgpu` features of `egui_kittest`).
- `compare-reference.ps1` samples every 2nd pixel of
  `app/tests/snapshots/main_window_reference.png` (1440x900, dark) against the
  reference screenshot and writes `target/parity/band-<name>-compare.png`
  (reference on top, ours below) and `band-scores.json`.
  Note: invoke it with `. ./tools/compare-reference.ps1` if the shell wrapper
  reports an `out-lineoutput` NullReferenceException.

## 5. Sub-GUI inventory (all parts of the GUI)

1. Main window (header, source bar, filter bar, file panes, compare bar).
2. Share editor (add / edit) and delete-share confirmation.
3. Sync preview (action and target name per row).
4. Sync results (files to transfer, transfer actions, queue) and its
   import-to-cloud confirmation.
5. Download history.
6. Accounts list; account editor (add / edit); remove-account confirmation.
7. Settings main: Downloads tab, DNS & proxy tab, Advanced tab.
8. Settings sub-views: provider proxy rules, provider health, network
   diagnostics, backup export, backup import.
9. FogLink.
10. Downloads finished.
11. Credential prompt (password and provider login variants).

Every one of them is a case in the audit test. Add new sub-GUIs there first.

## 6. Feature checklist (parity with the old frontend)

- [x] Open / Save share list (rfd file dialogs).
- [x] Share combo, Add / Edit / "Fix link" / Delete, key field, Connect.
- [x] Local folder path + Browse.
- [x] Filter: search, From / To date pickers, Flat list, Selected label.
- [x] Cloud tree: tri-state checkboxes, expanders, sortable columns,
      context menu (check all/none, expand/collapse), filter + date range,
      only-changed mode. Local tree: refresh / open folder.
- [x] Compare bar: status, progress overlay toggle, only changed files,
      Download history, Open results, Compare folders, progress bar.
- [x] Resizable panes, persisted split.
- [x] Theme System / Light / Dark, toasts, busy overlay.
- [x] All dialogs listed in section 5, each with a close (X) button.
- [x] Downloads finished dialog driven by the transfer run.

## 7. Known measured values (keep in sync with the code)

- Main window base: header 68, source 154, filter 52, compare 78,
  padding 20, pane separator 17 (`app/src/ui/main_window.rs`,
  `app/src/ui/file_panes.rs`).
- Compact (window <= 1120 wide or <= 720 tall): 49 / 116 / 42 / 58, padding 16.
- Header controls: buttons 96x38 base (84x30 compact), Accounts 142 (118),
  theme combo 124x30 (110x26).
- Source bar: share row 72/72/92, Connect 104, Browse 112, path input flexible.
- Filter bar: date pickers 142 wide, row height 32 base / 28 compact.
- Tree: header 32 base / 26 compact, row 30 / 26, columns
  `name = rest, dates = clamp(17.5% ,88..150), size = clamp(13.5%, 84..110)`,
  Created column hidden when the pane is <= 390 wide (container query parity).
- Compare bar columns: checkbox columns 190 / 194, buttons 212 / 136 / 174
  (scaled down together on narrow windows), row height fills the bar.
- Palette: see `app/src/theme/mod.rs` (`LIGHT` / `DARK` constants).

## 8. Method to continue

1. Pick a band or sub-GUI.
2. If it is the main window: regenerate the reference render and scores:
   ```powershell
   $env:UPDATE_SNAPSHOTS='1'
   cargo test -p cfb-app snapshot_main_window_reference -- --ignored
   Remove-Item Env:UPDATE_SNAPSHOTS
   . ./tools/compare-reference.ps1
   ```
   Then open `target/parity/band-<band>-compare.png` and list the concrete
   differences (control widths, positions, colours, font sizes).
3. Measure the reference element frames (pixel scan with System.Drawing, or
   re-run the measurement task described in section 9).
4. Change the code to match the measured values; keep the structural audit
   green (`./tools/audit-layout.ps1`).
5. Re-score; keep the change only if the band score improves or the change is
   required for correctness/parity of content.
6. For dialogs (no reference screenshot): compare against the WinForms designer
   values in `old/CloudFolderBrowser/**/*.Designer.cs` and the old CSS, then
   verify with the audit and a rendered snapshot (`render-ui.ps1 -All`).

## 9. Regenerating the reference measurements

The report in `target/parity/reference-measurements.md` was produced by a
subagent that scanned `docs/screenshots/main-window.png` with System.Drawing:
palette census per band, connected components per band classified into text,
button frames, input frames, combo frames, checkboxes, panes and separators,
plus specific frames for every control listed in section 5 of the main window.
Re-run that task (same prompt, fresh subagent) if the file is missing.

## 10. Remaining gaps and next steps

- compare band (65.2%): text-heavy; check the exact x of the status label
  (reference starts at 27, ours at 20), the checkbox label gaps, and the
  button font (reference uses Segoe UI Semibold for the compare buttons).
- filter band (75.3%): date picker internals (egui date button vs the
  WinForms DateTimePicker), label colours, exact gaps.
- header (74.0%): button text centring and the version link position.
- source (74.7%): combo/button widths (reference Add/Edit/Delete 66/66/86),
  Connect 104x44 vs our row height.
- All dialogs: only structural parity so far. To go further, capture
  screenshots of the original dialogs (the WinForms forms can be rendered from
  `old/` on a Windows machine) and add them as references, then extend
  `compare-reference.ps1` with a per-dialog reference.
- Semibold titles: the reference uses Segoe UI Semibold; a custom font family
  attempt was rolled back because of cross-test global state. A safe approach
  would be a dedicated `FontFamily::Name` installed before the first frame in
  every harness.

## 11. Constraints

- Do not change behaviour to win pixels; functional tests must stay green.
- Keep the WinForms reference under `old/` untouched.
- No `unwrap` / `expect` in production code (clippy denies them).
- Every UI change: `cargo fmt --all && cargo clippy --workspace --all-targets
  -- -D warnings && cargo test --workspace`.
