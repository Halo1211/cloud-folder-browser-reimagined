---
name: csharp-to-rust-port
description: Use when porting any C# file, class, or test from this repository into the Rust/Tauri workspace at the repository root
---

# Porting C# ke Rust (proyek ini)

## Alur per file atau kelas
1. Baca file C# sumber beserta test terkaitnya di `old/CloudFolderBrowser.Tests`.
2. Tulis test Rust yang gagal lebih dulu (TDD), dengan perilaku dan vektor data yang sama.
3. Implementasikan secara idiomatis. Jangan menerjemahkan baris per baris.
4. Jalankan `cargo test -p <crate>`, lalu centang progresnya di `docs/rust-migration/PLAN.md`.

## Pemetaan tipe dan pola
| C# | Rust |
|---|---|
| `class` + interface | `struct` + `trait` (pakai `async fn` di trait) |
| `null` | `Option<T>` |
| exception | `Result<T, Error>` (`thiserror`) |
| `async Task<T>` | `async fn -> Result<T>` (tokio) |
| `CancellationToken` | `tokio_util::sync::CancellationToken` |
| `HttpClient` | `reqwest::Client` (dipakai bersama, dibuat oleh builder) |
| `JsonConvert` / `System.Text.Json` | `serde` + `serde_json` |
| `event` / `IProgress<T>` | `tokio::sync::mpsc` / `watch`; ke UI lewat `tauri::Emitter::emit` |
| `ProtectedData` (DPAPI) / AES | crate `aes-gcm` / `aes` + `cbc`, `keyring` untuk rahasia |
| `SHA256` | crate `sha2` |
| `App.config` / settings | `serde` + file TOML/JSON di direktori config (`directories`) |
| `Dictionary<K,V>` | `HashMap<K,V>` |
| `lock` | `tokio::sync::Mutex` / `parking_lot::Mutex` |

## Larangan
- Kode logika tidak boleh bergantung pada UI. Simpan logika di crate yang sesuai di `crates/`.
  Tauri hanya berisi `#[tauri::command]` yang tipis.
- Jangan menambah crate baru sebelum mengecek dokumentasinya di Context7.
- Jangan mengubah file C# sumber.
