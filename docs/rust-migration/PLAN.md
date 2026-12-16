# Rencana Migrasi C# → Rust + GUI Native egui

Struktur target:
```
./
  Cargo.toml            (workspace)
  crates/mega-client    crates/webdav-client    crates/yandex-disk
  crates/cfb-*          (providers, net, download, model, accounts, export)
  old/                  (solusi WinForms dan test acuan)
  app/                  (eframe/egui native app)
```

## Fase 0 — Persiapan
- [x] Buat workspace Rust, sekarang di root, aktifkan `cargo fmt`/`clippy`, dan tambahkan job CI di `.github/workflows`
- [x] Inventaris semua test C# di `old/CloudFolderBrowser.Tests` → `docs/rust-migration/test-inventory.md`

## Fase 1 — Library klien (tanpa UI)
- [x] `webdav-client` (port dari `old/WebDAVClient/`)
- [x] `yandex-disk` (port dari `old/YandexDiskSharp/`)
- [x] `mega-client` (port dari `old/MegaApiClient/`: kripto, login, node, public folder)

## Fase 2 — Crate inti Rust
- [x] `settings` + `accounts` (penyimpanan terenkripsi, backup settings terenkripsi kata sandi)
- [x] `net`: HTTP client factory, proxy HTTP/SOCKS, DNS kustom/DoH/DoT, bandwidth limiter, FlareSolverr, debrid
- [x] `providers`: kontrak + registry + MEGA/Allsync/publik/portable
- [x] `download`: resume, segmented adaptif, antrean per host, prioritas, riwayat, checksum, post-process (ekstrak/PAR2)
- [x] `sync`: perbandingan folder (Download/Overwrite/Skip/Rename)
- [x] `export`: JDownloader, FogLink

## Fase 3 — Aplikasi Tauri
- [x] Scaffold Tauri v2. Buat command tipis yang memanggil `cfb-core`
- [x] Tampilan: tree folder remote, daftar perbandingan, antrean dan riwayat download, akun, pengaturan jaringan, tema
- [x] Event progres download ke frontend

## Fase 4 — Rilis
- [x] Paritas fitur sesuai README, uji manual, bundel installer Windows, SHA256SUMS

## Additional requirements (from the user, 2026-12-11)
- **GUI as close to the original as possible**: use the forms, themes, and assets under `old/CloudFolderBrowser/` as the WinForms reference. Compare the workflow and layout against `docs/screenshots/`.
- **Final bug-fix pass**: after all phases, run a bug-detection pass (agent picked by the lead), then the lead (Claude) judges each finding and fixes it.

## Fase 5 — GUI native egui (menggantikan Tauri)
Detail desain: `docs/superpowers/specs/2026-12-16-native-egui-ui-design.md`.
Rencana kerja: `docs/superpowers/plans/2026-12-16-native-egui-ui.md`.
- [x] Scaffold `cfb-app` (eframe) + tema/palet WinForms + font
- [x] Pindahkan backend dan buat `AppService`/`AppEvent` tanpa Tauri
- [x] Main window: header, source bar, filter bar, compare bar, progress
- [x] File tree virtual (checkbox tri-state, filter, flat, context menu) + splitter pane
- [x] Dialog: share editor, sync preview, sync results, download history, accounts+credential, settings+provider rules+backup, FogLink, downloads finished
- [x] Port semua test frontend TS yang relevan ke Rust + test UI egui_kittest
- [x] Hapus aplikasi Tauri, rename `app-native` → `app`, update CI/README/CHANGELOG
- [x] Rilis MSI + NSIS + portable ZIP dengan identitas produk yang sama
- [ ] Verifikasi visual terhadap `docs/screenshots/main-window.png` dan form designer (butuh mata pengguna)
- [x] Bug-fix pass komprehensif (dua ronde review independen + perbaikan)
