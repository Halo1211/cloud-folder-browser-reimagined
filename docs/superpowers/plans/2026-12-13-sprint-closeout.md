# Penutupan Sprint Cloud Folder Browser — Implementation Plan

> Untuk pelaksana: gunakan `superpowers:subagent-driven-development`, `superpowers:using-git-worktrees`, dan `superpowers:verification-before-completion`. Untuk perubahan perilaku, gunakan TDD.

**Goal:** Tutup sisa sprint berdasarkan bukti yang bisa diulang pada satu kandidat Windows, tanpa menimpa perubahan yang masih aktif.

**Architecture:** Pertahankan frontend TypeScript, lapisan Tauri, dan crate Rust. Verifikasi dengan fixture lokal; ubah kode hanya setelah regresi dapat direproduksi.

**Tech stack:** Windows, Git, OpenCode, Cargo, npm, Vitest, Tauri v2.

**Spec:** `docs/superpowers/plans/2026-12-12-program-improvements.md` dan `docs/testing.md`.

## Batas dan pelaporan

`old/` hanya referensi. Cek Context7 sebelum memakai API crate yang baru bagi tugas. Pakai model OpenCode gratis dengan ID eksplisit dan smoke test; ganti dengan model gratis lain jika kuota atau timeout. Beri tiap penulis worktree dan cakupan sendiri. Jangan menyatukan perubahan tumpang tindih sampai review ketua; jangan publish/push. Catat untuk tiap langkah: identitas snapshot, perintah/fixture, aktual vs ekspektasi, bukti, dan status lulus/gagal/terblokir. Temuan yang tidak direproduksi tidak ditandai selesai tanpa alasan.

## 0 — Bekukan baseline kandidat (ketua)

- [ ] Inventaris `git status --short --branch`, `git diff --stat`, `git diff --check` dan file untracked yang relevan. Ekspor salinan tracked diff dan file untracked yang dipilih ke scratch terpisah; kecualikan probe bernama tidak wajar, kredensial, dan artefak build.
- [ ] Buat baseline bersama yang mencakup perubahan warisan yang disetujui, bukan sekadar HEAD `a0c61b4`. Gunakan snapshot terisolasi dan sidik sumber untuk semua hasil; periksa bahwa snapshot tidak berubah sebelum integrasi. Jangan sentuh checkout aktif.

## 1 — B1/B2: integritas transfer (worker Rust, reviewer terpisah)

- [ ] Jalankan `cargo test --locked -p cfb-download -- manager::tests` dan `cargo test --locked -p cfb-net`. Audit `crates/cfb-download/src/manager.rs` dan fixture segmented: respons penuh atau Range, server putus, representasi remote berubah, resume setelah pause/restart, retry dua kali, dan gagal menulis.
- [ ] Verifikasi byte/hashes akhir, bahwa file parsial valid bertahan bila restart gagal, dan bahwa data dari versi remote berbeda tidak digabung. Gunakan fixture loopback/temp, bukan unduhan pengguna. Dokumentasikan batas ketika validator remote tidak ada.
- [ ] Untuk setiap P0/P1 terkonfirmasi, buktikan tes merah pada perilaku yang salah, buat patch minimum, buktikan hijau dan jalur normal. Reviewer mengecek semantik retry, sidecar, dan preservasi data. P0/P1 terbuka memblokir rilis.

## 2 — F1/F2/F3: QA desktop dan pemulihan (worker UI)

- [ ] Ukur viewport 900×560, 1000×625, 1280×720, 1366×768, 1600×900, 2560×1080; cek DPI Windows 100/125/150% bila tersedia. Simpan screenshot beserta tema, ukuran, versi, dan kondisi panel. Verifikasi splitter mouse/keyboard, fokus dialog, nama panjang, dan tombol Compare.
- [ ] Dengan fixture lokal, jalankan Compare → pilih subset → antrekan → pause/resume dan ulang klik pada aksi yang sama; verifikasi tidak ada job ganda dan hasil compare lama tidak dipakai setelah folder diganti.
- [ ] Uji share gagal lalu pulih, backup lama diimpor lalu restart, dan batal impor tanpa perubahan. Sertakan folder lama hilang dan backup rusak. Lingkup patch hanya temuan terkonfirmasi; gunakan `npm --prefix app test` dan `npm --prefix app run build`.

## 3 — O1/O2/O3: bukti kinerja (worker performa)

- [ ] Ulangi `node tools/benchmark-workspace.mjs --rev a0c61b4 --size 10000 --scenario filter` dan varian kandidat tanpa `--rev`; lakukan juga untuk 1000 node. Catat hash fixture, jumlah baris, median/worst minimal 10 sampel warm dan cold terpisah. Target O2: median hotspot turun ≥20% pada 10.000 node tanpa regresi bermakna di 1.000 node; jangan samakan hasil DOM shim dengan WebView/compare.
- [ ] Tambahkan prosedur pengukuran compare end-to-end, transfer kecil/besar, beberapa host, dan Range dengan interupsi terkontrol. Catat throughput, request, byte ulang, checksum akhir, serta batas bandwidth/per host sebelum dan sesudah. Uji persistensi checksum pada dua batch yang tumpang tindih.
- [ ] Jalankan dua tes koaleser di `app/src-tauri/src/backend_tests.rs`; simpan bukti jumlah event dan urutan terminal. Pisahkan manfaat pengurangan event yang terukur dari throughput yang belum terukur. Target O3: throughput atau biaya event membaik ≥15% pada kasus sasaran tanpa rusaknya hasil atau status terminal.

## 4 — B3: kandidat rilis (ketua setelah integrasi)

- [ ] Jalankan seluruh gate `docs/testing.md` pada satu snapshot kandidat: Rustfmt, Clippy `--locked --all-targets -- -D warnings`, tes Rust/Tauri, tes dan build frontend. Jangan gunakan hasil dari snapshot lain sebagai bukti.
- [ ] Jalankan `powershell.exe -NoProfile -File tools/Build-Release.ps1 -ExpectedVersion 1.0.4`. Cocokkan MSI, NSIS, dan ZIP dengan `release/SHA256SUMS.txt`. Ekstrak portable ke direktori baru, cek versi dan startup, lalu jalankan Compare dan antrean offline pada EXE yang sama.
- [ ] Simpan referensi CI Windows bila tersedia atau catat ekuivalen lokal. Inventaris artefak dengan dry run; jangan hapus sumber legacy, konfigurasi, atau file asing yang belum diidentifikasi. Centang hanya kriteria yang buktinya disetujui ketua.

## Fokus review

1. Remote berubah saat resume: tolak campuran byte dan lindungi parsial yang masih sah (Tugas 1).
2. Gagal tulis ketika mengganti unduhan: jangan hilangkan data yang masih diperlukan (Tugas 1).
3. Pengguna berganti folder saat compare: buang hasil usang sebelum antrean (Tugas 2).
4. Batal atau gagal impor: konfigurasi lama tetap utuh setelah restart (Tugas 2).
5. Progress terakhir berdekatan dengan status terminal: status dan payload tidak hilang atau terbalik (Tugas 3).
