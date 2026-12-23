# AGENTS.md — Konversi Cloud Folder Browser ke Rust + egui

## Tujuan
Mem-port aplikasi C#/.NET WinForms (`old/CloudFolderBrowser.sln`, ~47 ribu baris) ke
**Rust (backend) + egui/eframe (UI native)** di root workspace (`crates/` dan `app/`), dengan fitur yang setara.
Kode C# yang ada adalah **spesifikasi acuan**. Jangan diubah atau dihapus.

## Aturan wajib
1. **Mulai dengan skill.** Pakai skill `using-superpowers` di awal sesi. Ikuti
   `brainstorming`, lalu `writing-plans`, `test-driven-development`, dan
   `verification-before-completion`. Untuk aturan porting, pakai skill `csharp-to-rust-port`.
2. **Dokumentasi crate lewat Context7 MCP.** Cek di sana sebelum memakai API crate
   apa pun (egui, tokio, reqwest, serde, dsb.). Jangan mengandalkan ingatan.
3. **Ikuti urutan fase** di `docs/rust-migration/PLAN.md`. Kerjakan satu fase
   sampai selesai, lalu centang progresnya di file itu.
4. **Setiap modul punya test.** Port juga test dari `old/CloudFolderBrowser.Tests` ke
   `#[cfg(test)]` atau `tests/`. Sebelum menyatakan suatu pekerjaan selesai, jalankan:
   `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`
5. Jangan pakai `unwrap()`/`expect()` di kode produksi. Gunakan `thiserror` di
   library dan `anyhow` di aplikasi.
6. Commit kecil per tugas, dengan pesan dalam bahasa Inggris (`feat(core): ...`).

## Peta proyek sumber
| C# | Isi | Target Rust |
|---|---|---|
| `old/MegaApiClient/` | Klien API MEGA (kripto AES, node) | crate `mega-client` |
| `old/WebDAVClient/` | Klien WebDAV | crate `webdav-client` |
| `old/YandexDiskSharp/` | Klien Yandex Disk | crate `yandex-disk` |
| `old/CloudFolderBrowser/Providers` | Kontrak provider + registry | `crates/cfb-providers` |
| `old/CloudFolderBrowser/Networking` | HTTP, DNS DoH/DoT, proxy, debrid, checksum, bandwidth | `crates/cfb-net` |
| `old/CloudFolderBrowser/Download` | Antrean, resume, segmented, riwayat | `crates/cfb-download` |
| `old/CloudFolderBrowser/Sync`, `Folder` | Perbandingan folder lokal vs remote | `crates/cfb-model` |
| `old/CloudFolderBrowser/Accounts` | Akun terenkripsi | `crates/cfb-accounts` |
| `old/CloudFolderBrowser/JDownloader`, `old/CloudFolderBrowser/FogLink` | Ekspor/integrasi | `crates/cfb-export` |
| `old/CloudFolderBrowser/` (form, tema, dan tree view), `old/Aga.Controls` | UI WinForms | `app/` (egui/eframe native UI) |
