# GUI Mapping — WinForms → Tauri (app)

> **Historical.** This maps the WinForms UI to the Tauri/HTML frontend that was
> removed in 1.0.9. The current UI is the native egui app in `app/src/ui/`; use
> this document for WinForms parity reference, not as a description of the
> current code.

The Tauri window opens at 1040 × 650 logical pixels (16:10) and can resize down
to 900 × 560. Compact controls leave more vertical space for both file panes.
Date and size columns scale with their pane width, leaving space for the name.

Every WinForms form named in `old/CloudFolderBrowser/` and its controls mapped to
the HTML/Tauri replica in `app/src/`. Layout, label text and order follow
`MainForm.Designer.cs` + `MainForm.ModernUi.cs` (the runtime layout; the
Designer is superseded by `ConfigureModernUi()`), `FormsMain/*.ModernUi.cs`,
`FormsSecondary/SyncSettingsForm.ModernUi.cs`, the code-built forms
(`SyncPreviewForm`, `DownloadManagerForm`, `AccountManagerForm`) and
`docs/screenshots/main-window.png`. Colours/fonts come from
`Theming/AppTheme.cs` (`ThemeManager.LightPalette/DarkPalette`, Segoe UI 9 pt,
Segoe UI Semibold headings) → CSS variables in `src/styles.css`
(`:root` = light, `:root[data-theme="dark"]` = dark; `System` follows
`prefers-color-scheme`, mirroring the `AppsUseLightTheme` registry read).

Fonts use pt → px at 96 dpi **× 1.5 DPI scale** (= pt × 2), matching the
`docs/screenshots/main-window.png` capture on a 150%-DPI monitor whose
glyphs measure ~1.5× the plain 96-dpi sizes: Segoe UI 9 pt = 18 px (body,
buttons, inputs, tree rows/headers), Segoe UI Semibold 9.5 pt = 19 px
(section titles, compare-bar buttons), 10 pt = 20 px (file-pane titles),
13 pt = 26 px (header title), and the version link's Designer Microsoft
Sans Serif 8.25 pt Bold = 17 px. Layout boxes keep their logical (DIP)
sizes from the C# forms; only the text follows the screenshot scale
(checkboxes 19 px and tree rows 30 px were bumped so 18 px text does not
clip; tree date/size columns widened 112/112/90 → 150/150/110 px for the
same reason — size cells otherwise truncate, and tree date cells now use
the C# `ColumnNode.ToShortDateString()` short-date form instead of a
date-time string).
Two non-palette colours are sampled from the screenshot because native
WinForms controls draw them, not `AppTheme`: `--frame-border` is the
`BorderStyle.FixedSingle` OS frame grey (`#646464` dark — section/pane/
input borders; `#8d8d8d` light and for the date-picker/combo borders),
and `--native-check` is the visual-styles checkbox blue (`#005fb8` dark,
`#0067c0` light). The palette Accent (dark `#d6a15b` = RGB 214,161,91,
also the README badge colour `D6A15B`; light `#9a5b13`) is reserved for
owner-drawn buttons/progress/selection, exactly as in `AppTheme.cs`.

The header version is **v 1.0.4**: `CloudFolderBrowser.csproj`
`<Version>1.0.4</Version>` (README/CHANGELOG agree;
`MainForm.GetApplicationVersion()` reads Major.Minor.Build), mirrored in
`package.json` (read by `src/version.ts` — the label never comes from
mock data), `tauri.conf.json`, `src-tauri/Cargo.toml`
(`snapshot()` reports `CARGO_PKG_VERSION`) and `mock-data.json`.

Rust-side palette reference (RGB → hex):

| Token | Light | Dark |
|---|---|---|
| Window | 246,245,241 `#f6f5f1` | 23,23,20 `#171714` |
| Surface | 255,255,255 `#ffffff` | 32,32,29 `#20201d` |
| SurfaceRaised | 241,239,234 `#f1efea` | 42,41,37 `#2a2925` |
| Border | 211,207,198 `#d3cfc6` | 62,60,54 `#3e3c36` |
| Text | 37,35,31 `#25231f` | 243,241,235 `#f3f1eb` |
| MutedText | 105,101,93 `#69655d` | 171,166,156 `#aba69c` |
| Accent | 154,91,19 `#9a5b13` | 214,161,91 `#d6a15b` |
| AccentHover | 124,70,11 `#7c460b` | 229,184,121 `#e5b879` |
| Danger | 180,35,24 `#b42318` | 232,91,80 `#e85b50` |
| Success | 40,122,75 `#287a4b` | 92,184,126 `#5cb87e` |
| Selection | 244,230,208 `#f4e6d0` | 69,56,37 `#453825` |
| Input | white | 25,25,22 `#191916` |
| AccentText (on primary) | white | 7,25,34 `#071922` |
| FrameBorder (native FixedSingle, sampled) | `#8d8d8d` | `#646464` |
| NativeCheck (visual-styles checkbox, sampled) | `#0067c0` | `#005fb8` |

Button roles (`Tag` in C#): `primary` → `.btn-primary` (accent fill),
`subtle`/default → raised fill, `ghost` → surface/no border, `danger` →
danger fill, `danger-subtle` → surface + danger text + palette-Border pen
(`AppTheme.Button_Paint`), rounded corners 8px
(`ModernCard.CreateRoundedPath`, height 38px) — all in `styles.css`.
Exception by screenshot: the main-window **Delete** share button is
`subtle` grey (like Add/Edit), disabled with muted text while only one
share remains (`MainForm.UpdatePublicFoldersSetting`) — the grey/disabled
look in `main-window.png` — not `danger-subtle` red; `danger-subtle`
remains for dialog Remove/Pause buttons.

## MainForm → main window (`src/views/mainWindow.ts`)

Root grid rows are the ModernUi ones: 68 header / 154 source / 52 filter /
1fr workspace / 78 compare bar. Window 1440×900, min 1060×700 (tauri.conf.json).

| WinForms control | HTML |
|---|---|
| `appHeader_panel`, label "Cloud Folder Browser" (Segoe UI Semibold 13pt) | `header.app-header > .app-title` |
| `appVersion_linkLabel` "v 00.00.00" | `button.version-link` → `v {APP_VERSION}` (`src/version.ts` ← `package.json`, mirroring csproj 1.0.4), opens `repositoryUrl` |
| `LoadFromFile_button` → ModernUi "Open list" (112px) | header `.btn-ghost.header-btn` + hidden file input |
| `SaveToFile_button` → "Save list" | header button; downloads `name<TAB>key` lines |
| `fogLink_button` "FogLink" | header button → FogLink dialog |
| `networkSettings_button` → "Settings" | header button → settings dialog |
| `loginMega_button` → "Accounts" (142px, primary) | header `.btn-primary.accounts-btn` → account manager |
| `themeMode_comboBox` System/Light/Dark (124×30) | `select.theme-select` (124×30, white native arrow segment) → `applyTheme` + `set_theme_mode` command |
| Section "Cloud share" (`BuildSection`) | `section.section` |
| `publicFolders_comboBox` | `select` in `.share-row`, options = `shares[].name`, `select_share` on change |
| `addNewPublicFolder_button` "Add" | small button → EditLink dialog (new) |
| `editPublicFolderKey_button` "Edit" | small button → EditLink dialog (active share) |
| `deletePublicFolder_button` "Delete" | small **subtle grey** button, `disabled` while ≤1 share (screenshot's grey/disabled state) → confirm dialog → `delete_share` |
| `publicFolderKey_textBox` (ReadOnly) | readonly `input` = active share key |
| `loadPublicFolderKey_button` → "Connect" (primary, 104px) | primary button; reloads snapshot, status "Connected to …" |
| Section "Local folder", `syncFolderPath_textBox` (ReadOnly) | readonly `input` = `localFolderPath` |
| `browseSyncFolder_button` → "Browse" (primary, 112px) | Tauri: `@tauri-apps/plugin-dialog` folder picker; browser: path prompt dialog |
| `filter_textBox` (cue "Search cloud files by name") | `input[placeholder]` in filter bar |
| `label2` "Modified from" → ModernUi "From"; `afterDate_dateTimePicker` | "From" + `.date-field` (see below) default 2012-01-01 |
| `label3` "to" → ModernUi "To"; `beforeDate_dateTimePicker` | "To" + `.date-field` default today |
| `flatList_checkBox` "Flat list" | checkbox; flattens the cloud tree |
| `checkedFiles_label` "Selected: 0 MB \| 0 files" | `span.selected-label`, updated from cloud-tree checks (`formatSelected`) |
| Pane "Cloud files" + `cloudPublicFolder_treeViewAdv` | `section.file-pane` + `FileTreeView` (see Tree section) |
| Pane "Local files" + `syncFolder_treeViewAdv` | `section.file-pane` + `FileTreeView` (no checkboxes) |
| `comparisonStatus_label` "Choose a cloud share and local folder" | `span.comparison-status` in compare bar |
| `enableProgressPanel_checkBox` → "Progress overlay" (checked) | checkbox; controls busy overlay vs indeterminate bottom bar |
| `hideExistingFiles_checkBox` → "Only changed files" (checked) | checkbox; prunes Skip/UpToDate rows from the cloud tree (mock approximation, see Gaps) |
| `downloadManager_button` "Download history" (primary, 220px) | primary button → DownloadManager dialog |
| `showSyncForm_button` → "Open results" (144px) | button → Sync results dialog |
| `syncFolders_button` → "Compare folders content" → "Compare folders" (174px, primary) | primary button → `compare_folders` → Sync preview dialog |
| `comparisonProgressBar` (ThemedProgressBar, row 2, span 6) | `.progress.compare-progress` |
| `ProgressLoading_panel` + `MainProgressBar` (CircularProgressIndicator) | `.progress-overlay` + CSS spinner, **only** while `setBusy(true)` runs an operation (`[hidden]` CSS — author `display:flex` must not resurrect it on the first frame) |
| `yadiskSpace_progressBar` (hidden quota bar) | **Not replicated** — no Yandex space data in the stub model (see Gaps) |
| `loginYandex_button` "Log in Yadisk", `createArchive_button` "Make Archive" | **Not in ModernUi header**; superseded by Accounts — no separate control (see Gaps) |

### TreeViewAdv → `src/components/tree.ts` (`FileTreeView`)

| WinForms | HTML |
|---|---|
| Columns Name/Created/Modified/Size, widths 300/112/112/90 (Size right, ModernUi `ConfigureTreeColumns`), Sortable; header height 32 (`AppTheme` load pass), 9 pt regular header text | `.tree-header` grid `1fr 150px 150px 110px` (date/size widened from 112/112/90 for the 1.5× text, see Fonts), 32px, 18px regular; header buttons sort siblings |
| `NodeCheckBox1` (`CheckState`, tri-state) on cloud tree only | checkbox per row; setting a folder propagates to descendants and recomputes parents to indeterminate |
| `NodeStateIcon1`, expander glyphs, folder/file icons | SVG folder/file icons + ▸/▾ expander buttons; double-click toggles folders |
| `contextMenuStrip1`: Check all / Check none / Expand all / Collapse all | right-click menu on cloud tree |
| `syncFolderTree_contextMenuStrip`: Refresh folder / Open in exporer (designer spelling kept) | right-click menu on local tree; Refresh re-fetches the snapshot, Open in exporer opens the sync folder root via the opener plugin |
| Filter by name + From/To dates, Flat list | options re-render the tree; folders stay visible when a descendant matches |

Date pickers (`createDateField` in `mainWindow.ts`): ModernUi sets
`CustomFormat = "yyyy-MM-dd"`, and the native picker renders a white edit
box with dark text + chevron even on the dark theme. A locale-formatted
`input[type=date]` (MM/DD/YYYY in en-US) can never match, so `.date-field`
is a text box that always shows `yyyy-MM-dd` (142×32px, white, `#8d8d8d`
border — sampled) with an invisible native date input over the chevron
button for the calendar; both directions sync and only valid
`yyyy-MM-dd` text reaches the tree filter.

## SyncPreviewForm → comparison dialog (`src/views/syncPreview.ts`)

Title "Sync preview", heading "Review synchronization actions", summary label
`{n} transfer(s), {m} skipped, {MB} MB selected`.

| WinForms | HTML |
|---|---|
| Grid columns Action (140, combo), Target name (250), Cloud path (320), Difference (175), Reason (fill) | `table.grid` with `<select>` Download/Overwrite/Skip/Rename and text input per row |
| "Transfer all" (Missing→Download, else Overwrite) | footer button, same rule |
| "Reset suggested" | footer button, restores suggested action/name |
| "Cancel" / "Continue" (primary) | footer buttons; Continue validates Rename targets then `save_comparison` |
| `SyncPlanAction` values | Download / Overwrite / Skip / Rename (exact) |

## SyncFilesForm → Sync results dialog (`src/views/syncResults.ts`)

ModernUi: 1120×720, header 54px "Sync results" + Settings button; workspace
64% / 16px / 36%.

| WinForms | HTML |
|---|---|
| `newFilesTreeViewAdv` (Name 300/Created 120/Modified 120/Size 100, checkboxes, same context menu) | `FileTreeView` in "Files to transfer" panel, built from non-Skip comparison rows |
| `filter_textBox` under the tree | filter input under the tree |
| `transferSummaryLabel` "Preparing transfer summary…" | `.transfer-summary` ("N job(s), M active — X of Y transferred") |
| `flatList2_checkBox` → "Flat file list" | checkbox flattens the results tree |
| "Download route" + `downloadRouteComboBox` | label + select from snapshot routes (default = settings preferred route) |
| `getJdLinks_button` → "Export JDownloader links" | downloads `jdownloader-links.txt` (cloud path + save path per line) |
| `importMega_button` → "Import to cloud storage" | button → `cloud_import_preview` (provider/account check; opens Accounts when unconnected, like C#) → Yes/No confirm "{n} new files found. Size: {MB} MB. Download?" → `import_to_cloud_storage` (MEGA import payload / Yandex save-to-disk) |
| `downloadFiles_button` → "Download selected files" (primary) | `start_transfers` command |
| "Transfer progress" + `DownloadProgress_label` "No transfer started yet" | section label + status line (file + speed + ETA) |
| `label1..4` + `progressBar1..4` pairs | first 4 queue jobs as label+bar pairs (file, %, speed, ETA, status) |
| `stopDownload_button` → "Pause downloads" (danger-subtle) | pauses every active job via `control_transfer` |
| Menu "Settings" | header Settings button → settings dialog |
| *(extension, no WinForms control)* | "Transfer queue" table under the workspace: File/Status/Progress/Speed/ETA/Route/Segments + Pause/Resume/Cancel per job — required queue view; the original shows only the 4 bars |

## DownloadManagerForm → history dialog (`src/views/downloadHistory.ts`)

Title "Download manager", heading "Persistent download history", subtitle
"Interrupted HTTP downloads keep their .part file and can be resumed."

| WinForms | HTML |
|---|---|
| Grid: Status(95) Provider(90) Route(125) File(190) Local path(fill) Bytes(105, N0) Updated(145, g) Error(210) | `table.grid`, same columns/order; status rendered as badge |
| "Refresh" / "Clear completed" / "Open folder" / "Resume / retry" (primary) / "Close" | footer buttons → `list_history`, `clear_completed_history`, `openFolder(parentDirectory(savePath))` via the Tauri opener plugin (silent with no selection, like `Open_Click`), `retry_history`, close |
| Row multi-select (FullRowSelect) | checkbox column (web equivalent) |

## AccountManagerForm + CloudAccountEditorForm → `src/views/accounts.ts`

Manager: title "Cloud accounts", subtitle "Cloud storage and debrid accounts
stay separate, encrypted, and easy to switch."

| WinForms | HTML |
|---|---|
| Grid Status(20)/Provider(34)/Account name(38)/Account / server(54); Active in Success colour; WebDAV shows host | `table.grid`, same columns; double-click activates |
| `_selectionInfo` "Select an account to activate, edit, or remove it." / "… — active — credentials are encrypted for this Windows user." / "… — saved — activate it to verify the connection." | `.selection-info`, same texts (+ server URL line for WebDAV) |
| Buttons Add account (primary) / Edit / Activate (primary) / Remove (danger-subtle) / Close | footer buttons → `save_account`/`activate_account`/`remove_account` |
| Remove confirmation MessageBox | confirm dialog with the same wording |
| Editor: Provider combo (all `CloudAccountProvider` display names), Account name, Email / username (MEGA email for Mega), Server URL (WebDAV only), Password / access token label per provider, per-provider help text, "Get API key" (debrid providers), Cancel / Save & connect | editor dialog with identical show/hide rules, help texts and validation messages ("Enter an account name.", "Enter the password or access token.", "Enter the MEGA email address.", "Enter a valid HTTP or HTTPS WebDAV URL.") |

## SyncSettingsForm → settings dialog (`src/views/settings.ts`)

Title "Download and network settings" (ModernUi), 1040×820.

| WinForms | HTML |
|---|---|
| "Default download route" + `preferredDebridRoute_comboBox` + "Manage accounts" (primary) | route bar on top of the dialog |
| TabControl tabs "Downloads" / "DNS and proxy" / "Advanced" | `.tab-strip` + `.tab-page` |
| Card "Download behavior" — Concurrent downloads, Segments per large file (1–8), Existing file (None/Overwrite all/Overwrite older/Ask), Use a dated "New Files" folder, Speed limit (KiB/s) | card with matching fields |
| Card "File verification" — Verify downloaded file size, Store and verify SHA-256 integrity manifest, Accepted size ratio | card |
| Card "Recovery policy" — Maximum retries, Base delay (ms), exponential-backoff note | card |
| Card "Cloudflare access" — Use FlareSolverr when challenged, Server URL, Timeout (seconds), Test connection, status "Direct mode is active" | card; URL/timeout/test disabled while unchecked (`UpdateFlareSolverrControls`); Test → `test_flare_solverr` (real `FlareSolverrClient` session for example.com), status "Testing..." → "Ready ({n} cookies)" / "Failed: …" with success/danger colours |
| Card "DNS resolver" — Resolver (System (Windows)/Cloudflare (1.1.1.1)/Google (8.8.8.8)/Quad9 (9.9.9.9)/AdGuard (94.140.14.14)/Custom), Protocol (DNS (UDP)/DNS-over-HTTPS/DNS-over-TLS), Custom endpoint, Fall back to Windows DNS if unavailable, Prefer IPv6 addresses, TLS note | card; enable/disable + placeholder rules copied from `UpdateNetworkControls` |
| Card "Proxy" — Mode (Direct (no proxy)/System proxy/Custom proxy), Proxy URL, Username, Password, Connect timeout, Bypass proxy for local addresses, note, "Proxy rules..." | card; fields enabled only in Custom mode; "Proxy rules..." → `ProviderProxyRulesForm` replica (`src/views/proxyRules.ts`): Provider/Mode/Proxy/Auth list, Add rule/Edit/Remove, editor with Provider combo (`ProviderRouteCatalog`), Mode, Proxy URL, Username, Password (blank keeps the stored one; never sent back), BypassLocal; Done → `save_provider_proxy_rules` (validated by `cfb-accounts`, persisted in `provider-proxy-rules.json`, applied via `NetworkConfiguration.provider_proxy_rules`, included in encrypted backups) |
| Diagnostics bar: "Test DNS and HTTPS with these settings.", Clear cache, Providers, Run test (primary) | bar; Run test → `run_network_diagnostics` with the current controls (like `BuildNetworkConfigurationFromControls`), status "Ready — DNS {x} ms; HTTPS {code} in {y} ms", then the Network diagnostics report dialog; Clear cache → `clear_dns_cache` + "DNS cache cleared"; Providers → settings saved first (like `ProviderHealth_Click`), then the Provider health dialog (`check_provider_health`) |
| Card "Transfer engine" — Enable segmented downloads, Downloads per host, auto-applied note | Advanced tab card |
| Card "Post-processing" — Extract completed archives, Run PAR2 repair before extraction, 7-Zip executable, PAR2 executable, Archive password, 7-Zip/PAR2 note | Advanced tab card; archive password local-only |
| Footer: Export backup / Import backup (left), Done (primary, right) | Export: controls saved first, then `BackupPasswordForm` (confirm) → `export_settings_backup` → `CloudFolderBrowser-backup-{yyyyMMdd}.cfbackup` download. Import: file pick → `BackupPasswordForm` (open) → `preview_settings_backup` → OK/Cancel merge confirmation with the account count → `import_settings_backup` → theme reapplied + settings dialog reopened with the imported values. Done → `save_settings` |

## Secondary dialogs (`src/views/smallDialogs.ts` + inline)

| WinForms form | HTML | Notes |
|---|---|---|
| FogLinkForm — "FogLink server adress" (designer spelling), "URL encryption", "encrypt", "save" | FogLink dialog; server saved = toast (stub) | default `https://foglink.onrender.com/` |
| EditLinkForm — "Add/Edit link", Name, URL, Save/Cancel | share Add/Edit dialog in main window | grid: labels/same order |
| PasswordForm — "Link may be protected by password", Password, OK (FF: "Continue")/CANCEL | `openPasswordDialog` (defined; wired to a future backend prompt) | designer OK/CANCEL kept |
| DownloadsFinishedForm — "Finished", message labels, Close, Open folder | `openDownloadsFinishedDialog`: Close (subtle) / Open folder (primary) via the opener plugin, then closes (C# roles/behaviour) | auto-popup after live transfers still pending (see Gaps) |
| LoginMegaForm — "MEGA.NZ", Email, Password, Remember password, Sign in, burner-account warning | **No separate dialog** — MEGA sign-in is the Accounts editor (Mega provider with "MEGA email"/"MEGA password" labels) | see Gaps |
| LoginForm (empty designer stub) | — | no controls in C# either |
| BackupPasswordForm — "Protect encrypted backup" / "Open encrypted backup", Password (+Confirm), Export/Open, Cancel; ≥8 chars, match check | `openBackupPasswordDialog` in `smallDialogs.ts` with the same titles, notes and inline validation texts ("Password too short: Use at least 8 characters.", "Check password: The passwords do not match.") | — |
| ErrorForm / ErrorLogForm ("Error Logs", rich text box) | global toast area (`.toast`, error variant) | see Gaps |
| NetworkDiagnosticsForm — "Network diagnostics", monospace report, Copy/Copied, Close | `openNetworkDiagnosticsDialog`: `.diagnostics-report` pre (GenericMonospace 9.5 pt ⇒ 19 px), Copy → clipboard + "Copied", Close (primary) | TLS probe fields report "Unavailable" (see Gaps) |
| ProviderHealthForm — "Provider health", Provider/State/Latency/HTTP/Route/Detail, Retest/Close | dialog in `settings.ts`: checks run on open, `{n} online • {n} degraded • {n} unreachable` status (danger/muted/success like C#), state cells coloured Online=Success/Degraded=Accent/Offline=Danger, latency "{ms} ms" / "{s:.1} s", HTTP "—" when none; Retest primary | — |
| ProviderProxyRulesForm — "Provider proxy rules" + per-provider rows | `src/views/proxyRules.ts` (see Proxy card row) | — |

## Data layer

| Layer | Files |
|---|---|
| TypeScript interface `Api` | `src/api.ts` — every method maps 1:1 to a `#[tauri::command]` name in `src-tauri/src/commands.rs` (`get_snapshot`, `set_theme_mode`, `save_share`, `compare_folders`, `save_comparison`, `start_transfers`, `control_transfer`, `retry_history`, `save_account`, `activate_account`, `remove_account`, `save_settings`, `run_network_test`, `export_settings_backup`, `import_settings_backup`, `preview_settings_backup`, `list_provider_proxy_rules`, `list_provider_route_options`, `save_provider_proxy_rules`, `check_provider_health`, `test_flare_solverr`, `run_network_diagnostics`, `clear_dns_cache`, `cloud_import_preview`, `import_to_cloud_storage`, …) |
| `TauriApi` | `invoke()` from `@tauri-apps/api/core`; folder picker via `@tauri-apps/plugin-dialog`; open folder via `@tauri-apps/plugin-opener` (`openPath`, capability `opener:allow-open-path`) |
| `MockApi` | same semantics over `app/mock-data.json` for browser preview (`npm run dev`), incl. fixture implementations of backup round-trip (mock envelope), proxy rules, health rows (the C# `LoadPreviewRows` values), diagnostics report, FlareSolverr test and cloud import; `openFolder` throws the desktop-only message |
| Rust backend | `src-tauri/src/{model,backend,commands}.rs` — `AppState` over `cfb-core`/`cfb-net`/`cfb-accounts` crates (shares/settings/proxy-rules JSON in the app-data dir, accounts + history stores, real provider/download wiring), 15 unit tests (`backend.rs` inline + `backend_tests.rs`) |

## Gaps / not yet replicated

1. **Backend wiring is real but partial**: `backend.rs` calls the service
   crates (providers, downloads, accounts, network); the TypeScript
   `MockApi` remains only for plain-browser preview.
2. **`yadiskSpace_progressBar`** (Yandex quota, Free % text) has no stub data.
3. **"Log in Yadisk" / "Make Archive"** designer buttons are not part of the
   ModernUi header; account login is covered by the Accounts dialog, archive
   creation has no stub command.
4. **"Only changed files"** pruning matches comparison rows by file name
   (the stub has no node↔plan identity link); real filtering belongs to
   `cfb-core` sync.
5. **Open/Save list** use a home-grown `name<TAB>key` text format (JSON
   snapshot also accepted on open); the original `.mfdb`/list format and
   Tauri-side file IO are not implemented — browser download only.
6. **Open folder** uses the Tauri opener plugin (`openPath` +
   `opener:allow-open-path` capability); in the browser preview it reports
   the desktop-only message. The designer misspelling "exporer" is kept.
7. **Cloud-storage import limits**: the Yandex quota check is skipped when
   the disk-info call fails (C# blocks on a zero `freeSpace`); the MEGA path
   has no quota check. MEGA import rebuilds node attributes from the name
   only (`mega-client`'s `encrypt_attributes` takes no preserved-attribute
   payload like the C# `Attributes(Name, Attributes)`), and imported nodes
   land in the account root (checked files only — folder nodes are implied
   by their checked children, matching the checked-file set). The
   FogLink-encrypted MEGA import variant (`ImportCheckedEncryptedToMega`,
   used when `usingFogLink`) is not replicated; the direct account import
   is always used.
8. **Network diagnostics TLS probe**: `cfb-net` has no direct TLS probe, so
   protocol/cipher/certificate fields report "Unavailable" with the note
   "Direct TLS probe is not available in this build." (the DNS/HTTPS halves
   are measured for real). Proxy-rule passwords cannot be cleared from the
   editor (blank keeps the stored one); the backend accepts an explicit
   empty string to clear.
9. **LoginMegaForm** as a standalone form (burner-account warning, Remember
   password) is folded into the account editor.
10. **DownloadsFinishedForm** auto-popup after a real transfer completes is
    not hooked up (no live transfer events yet; progress events will arrive
    via Tauri events from `cfb-core`).
11. **Drag/resize** of the file panes (WinForms `SplitContainer`) is replaced
    by a fixed 16px gutter; column resizing of TreeViewAdv is not implemented.
12. **Progress overlay screenshot dimming** (`ProgressLoading_panel.BackgroundImage`
    snapshot) is approximated with a translucent overlay + spinner during
    busy operations only (startup frame is overlay-free).
13. Date pickers are `yyyy-MM-dd` text fields with a hidden native calendar
    (see Date pickers above); the WinForms min/max bounds (2011–2022
    designer artefacts) are not reproduced.

## Pixel-close pass against `docs/screenshots/main-window.png` (2026-12-11)

Rendered with Edge headless at 1462×956 (`msedge --headless=new
--window-size=1462,956`) against the built app and compared pixel-wise.
Verified in both renders: overlay absent at startup (exact window
`#171714` at screen centre), primary buttons exact Accent `#d6a15b`,
`v 1.0.4` small underlined accent link, white `yyyy-MM-dd` date fields
(142×32, `#8d8d8d` border), grey Delete, blue native checkboxes, section/
pane/input borders `#646464`, combo white arrow segments, equal-width
file panes filling the workspace height (50% / 16px / 50% grid rows
68/154/52/1fr/78 as in ModernUi).

Remaining deltas, all state or rendering-metric differences rather than
layout/colour errors: the mock dataset is populated (share name, URLs,
tree contents, "Selected: 2089.9 MB | 7 files", enabled Flat list) where
the snapshot state is the empty first run (ExampleFolderName, empty
trees, disabled Delete/Flat list — our Delete still disables itself at
≤1 share); and the share combo's blue focused-text highlight is a native
WinForms focus artefact a `<select>` does not reproduce.

Font-scale follow-up (same pass): font sizes now follow the screenshot's
150%-DPI metrics (pt × 96/72 × 1.5 = pt × 2 — 9 pt = 18 px, 13 pt =
26 px) instead of the plain 96-dpi conversion above, per the later GUI
request that the WinForms text is larger than ours. Layout boxes keep
their logical sizes, so long labels (header buttons, compare-bar
buttons at their fixed DIP widths) sit tighter than in the 96-dpi pass
and browser text metrics still shift the filter-bar right cluster
(From/To labels, Selected) a few dozen px vs the GDI render.
