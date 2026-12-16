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

## 2. Current state (2026-12-17, after the second parity pass)

Pixel parity of the main window against the reference screenshot
(1440x900 client area, dark theme, measured with `tools/compare-reference.ps1`):

| Band    | Match  | Mean abs diff |
|---------|--------|---------------|
| header  | 93.9%  | 19.7 |
| source  | 92.9%  | 20.9 |
| filter  | 92.4%  | 23.3 |
| tree    | 98.9%  | 3.1 |
| compare | 93.0%  | 18.8 |

Overall weighted match across the five bands: ~96%.

Structural audit: **105 checks pass** (21 sub-GUIs x 5 variants, see section 4).
`cargo test --workspace`, `cargo clippy --workspace --all-targets -D warnings`
and `cargo fmt --check` are green. Release artifacts build.

What changed in the second pass (all committed):

- The reference snapshot now renders the same **state** as the screenshot:
  share and paths filled in, empty trees, nothing checked, both compare
  toggles on, share combo focused. Comparing chrome in a different state was
  the largest source of fake differences (tree went 87.4% -> 96.9% from this
  alone).
- The Ui test harnesses run through `HarnessBuilder::build_eframe`, i.e. the
  real `App::update` loop. `egui_kittest`'s Ui harness wraps the closure in a
  `Frame` with an **8 px outer margin**; that offset alone cost ~12 points in
  the header and put every band 8 px below the reference (compare 65 -> 85).
- Main-window bands now follow the measured designer geometry: header title
  26 px at x=27, Open list 112, designer margins, WinForms-style theme combo;
  filter row with measured gaps and light date pickers; compare row with the
  measured 190/194/212/8/136/8/174 columns, checked Win11 checkboxes and the
  dim-accent disabled Compare button; cloud/local cards with the WinForms
  row heights (38/8/44), 66/66/86 buttons and 104 px Connect; tree columns
  300/112/112/90 with separators, 31 px header and the 16 px splitter.
- The two trees no longer share one `ScrollArea` id (the duplicate-id warning
  in the running app).
- `theme::fonts` binds a `semibold` family (Segoe UI Semibold when the host
  has `seguisb.ttf`); `build_eframe` applies fonts before the first frame.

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
  padding 20 (header keeps the designer's 16 on the right),
  pane separator 16 (`app/src/ui/main_window.rs`, `app/src/ui/file_panes.rs`).
- Compact (window <= 1120 wide or <= 720 tall): 49 / 116 / 42 / 58, padding 16.
- Header controls: buttons 96x38 base (84x30 compact), Open list 112,
  Accounts 142 (118), theme combo 124x30 (110x26), title 26 px at x=27.
- Source bar: share row 38 high with buttons 66/66/86, gap 8, path row 44
  high with a 104 px Connect, Browse 112; cloud padding (12, 8, 12, 10),
  local padding (12, 17, 12, 1).
- Filter bar: row 31 high, date pickers 142 wide (light field), search input
  ends 16 px before its cell, then measured gaps 34/11/18/13/13/5.
- Tree: header 31 base / 26 compact, row 30 / 26, columns
  300 / 112 / 112 / 90 (scaled down together; Created hidden when the pane
  is <= 390 wide), 1 px `#0e0e0c` column separators.
- Compare bar columns: status flex, then 190 / 194 / 212 / 8 / 136 / 8 / 174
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

The bands are now limited by text rasterisation and by strings we cannot know:

- Font rendering: the reference uses GDI+/ClearType (subpixel colour fringes);
  egui rasterises grayscale antialiasing. Every text run therefore differs at
  the glyph level no matter the position. The reference text is also often
  larger than the designer values imply (the app title measures ~26 px, which
  is 13 pt at 144 dpi - the screenshot seems to mix 96 dpi layout with
  scaled-up fonts). The title was tuned to 26 px empirically; other labels
  were tested at larger sizes and got *worse*, so they stay at their current
  sizes.
- Reference strings we cannot know: the search box, the selected-files label
  and the status sentence contain data from the original session; our
  snapshot renders the empty-state strings.
- The share combo shows a blue text selection in the reference (focused
  WinForms DropDownList). We reproduce it when the combo has focus, which the
  snapshot forces; the selection text itself differs (share name).
- The `#0078d7`/`#005fb8` native accents and the light date pickers are
  reproduced literally because the original controls did not follow the dark
  theme.
- Semibold: `seguisb.ttf` is not present on the current machine, so the
  family falls back to the regular face; the infra is ready for hosts that
  have it.
- All dialogs: only structural parity so far. To go further, capture
  screenshots of the original dialogs (the WinForms forms can be rendered
  from `old/` on a Windows machine), add them as references, and extend
  `compare-reference.ps1` with a per-dialog reference.

## 11. Constraints

- Do not change behaviour to win pixels; functional tests must stay green.
- Keep the WinForms reference under `old/` untouched.
- No `unwrap` / `expect` in production code (clippy denies them).
- Every UI change: `cargo fmt --all && cargo clippy --workspace --all-targets
  -- -D warnings && cargo test --workspace`.
