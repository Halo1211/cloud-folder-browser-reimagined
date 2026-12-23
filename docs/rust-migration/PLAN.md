# C# → Rust + native egui GUI migration plan

Target structure:
```
./
  Cargo.toml            (workspace)
  crates/mega-client    crates/webdav-client    crates/yandex-disk
  crates/cfb-*          (providers, net, download, model, accounts, export)
  old/                  (reference WinForms solution and tests)
  app/                  (eframe/egui native app)
```

## Phase 0 — Preparation
- [x] Create the Rust workspace (now at the root), enable `cargo fmt`/`clippy`, and add CI jobs in `.github/workflows`
- [x] Inventory every C# test in `old/CloudFolderBrowser.Tests` → `docs/rust-migration/test-inventory.md`

## Phase 1 — Client libraries (no UI)
- [x] `webdav-client` (port of `old/WebDAVClient/`)
- [x] `yandex-disk` (port of `old/YandexDiskSharp/`)
- [x] `mega-client` (port of `old/MegaApiClient/`: crypto, login, nodes, public folders)

## Phase 2 — Rust core crates
- [x] `settings` + `accounts` (encrypted storage, password-encrypted settings backup)
- [x] `net`: HTTP client factory, HTTP/SOCKS proxy, custom/DoH/DoT DNS, bandwidth limiter, FlareSolverr, debrid
- [x] `providers`: contracts + registry + MEGA/Allsync/public/portable
- [x] `download`: resume, adaptive segmented downloads, per-host queue, priority, history, checksum, post-processing (extract/PAR2)
- [x] `sync`: folder comparison (Download/Overwrite/Skip/Rename)
- [x] `export`: JDownloader, FogLink

## Phase 3 — Tauri application (historical, replaced in Phase 5)
- [x] Scaffold Tauri v2 with thin commands calling `cfb-core`
- [x] Views: remote folder tree, comparison list, download queue and history, accounts, network settings, theme
- [x] Download progress events to the frontend

## Phase 4 — Release
- [x] Feature parity per the README, manual testing, Windows installer bundle, SHA256SUMS

## Additional requirements (from the user, 2026-12-11)
- **GUI as close to the original as possible**: use the forms, themes, and assets under `old/CloudFolderBrowser/` as the WinForms reference. Compare the workflow and layout against `docs/screenshots/`.
- **Final bug-fix pass**: after all phases, run a bug-detection pass (agent picked by the lead), then the lead judges each finding and fixes it.

## Phase 5 — Native egui GUI (replacing Tauri)
- [x] Scaffold `cfb-app` (eframe) + WinForms theme/palette + fonts
- [x] Move the backend and create `AppService`/`AppEvent` without Tauri
- [x] Main window: header, source bar, filter bar, compare bar, progress
- [x] Virtual file tree (tri-state checkbox, filter, flat list, context menu) + splitter panes
- [x] Dialogs: share editor, sync preview, sync results, download history, accounts+credential, settings+provider rules+backup, FogLink, downloads finished
- [x] Port every relevant frontend TS test to Rust + egui_kittest UI tests
- [x] Remove the Tauri application, rename `app-native` → `app`, update CI/README/CHANGELOG
- [x] Release MSI + NSIS + portable ZIP with the same product identity
- [x] Visual verification against `docs/screenshots/main-window.png` and the form designer (rendered snapshots compared on 2026-12-23)
- [x] Comprehensive bug-fix pass (multiple independent review rounds + fixes)
