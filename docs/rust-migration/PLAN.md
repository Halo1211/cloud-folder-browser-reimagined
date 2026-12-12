# Rencana Migrasi C# → Rust + Tauri

Struktur target:
```
./
  Cargo.toml            (workspace)
  crates/mega-client    crates/webdav-client    crates/yandex-disk
  crates/cfb-*          (providers, net, download, model, accounts, export)
  old/                  (solusi WinForms dan test acuan)
  app/                  (Tauri v2: src-tauri + frontend)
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
- **GUI as close to the original as possible**: replicate the WinForms layout, controls, menus, colours/theme (`Theming/`, `MainForm.ModernUi.cs`), icons (`Assets/`, `Branding/`) and the workflow from `docs/screenshots/`. Compare against the screenshots.
- **Final bug-fix pass**: after all phases, run a bug-detection pass (agent picked by the lead), then the lead (Claude) judges each finding and fixes it.
