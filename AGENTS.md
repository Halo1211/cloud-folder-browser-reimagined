# AGENTS.md — Konversi Cloud Folder Browser ke Rust + Tauri

## Tujuan
Mem-port aplikasi C#/.NET WinForms (`CloudFolderBrowser.sln`, ~47 ribu baris) ke
**Rust (backend) + Tauri v2 (UI web)** di folder `rust/`, dengan fitur yang setara.
Kode C# yang ada adalah **spesifikasi acuan**. Jangan diubah atau dihapus.

## Aturan wajib
1. **Mulai dengan skill.** Pakai skill `using-superpowers` di awal sesi. Ikuti
   `brainstorming`, lalu `writing-plans`, `test-driven-development`, dan
   `verification-before-completion`. Untuk aturan porting, pakai skill `csharp-to-rust-port`.
2. **Dokumentasi crate lewat Context7 MCP.** Cek di sana sebelum memakai API crate
   apa pun (tauri, tokio, reqwest, serde, dsb.). Jangan mengandalkan ingatan.
3. **Ikuti urutan fase** di `docs/rust-migration/PLAN.md`. Kerjakan satu fase
   sampai selesai, lalu centang progresnya di file itu.
4. **Setiap modul punya test.** Port juga test dari `CloudFolderBrowser.Tests` ke
   `#[cfg(test)]` atau `tests/`. Sebelum menyatakan suatu pekerjaan selesai, jalankan:
   `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`
5. Jangan pakai `unwrap()`/`expect()` di kode produksi. Gunakan `thiserror` di
   library dan `anyhow` di aplikasi.
6. Commit kecil per tugas, dengan pesan dalam bahasa Inggris (`feat(core): ...`).

## Peta proyek sumber
| C# | Isi | Target Rust |
|---|---|---|
| `MegaApiClient/` | Klien API MEGA (kripto AES, node) | crate `mega-client` |
| `WebDAVClient/` | Klien WebDAV | crate `webdav-client` |
| `YandexDiskSharp/` | Klien Yandex Disk | crate `yandex-disk` |
| `CloudFolderBrowser/Providers` | Kontrak provider + registry | `cfb-core::providers` |
| `CloudFolderBrowser/Networking` | HTTP, DNS DoH/DoT, proxy, debrid, checksum, bandwidth | `cfb-core::net` |
| `CloudFolderBrowser/Download` | Antrean, resume, segmented, riwayat | `cfb-core::download` |
| `CloudFolderBrowser/Sync`, `Folder` | Perbandingan folder lokal vs remote | `cfb-core::sync` |
| `CloudFolderBrowser/Accounts` | Akun terenkripsi | `cfb-core::accounts` |
| `JDownloader`, `FogLink` | Ekspor/integrasi | `cfb-core::export` |
| `FormsMain`, `FormsSecondary`, `MainForm*`, `Theming`, `TreeviewAdv`, `Aga.Controls` | UI WinForms | `rust/app` (Tauri + frontend) |
