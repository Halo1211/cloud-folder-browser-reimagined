# Bukti eksekusi — Sprint closeout

Plan: `2026-12-13-sprint-closeout.md`. Snapshot Windows: detached worktree `C:/Users/Albert/AppData/Local/hermes/cache/scratch/cfb-closeout-1213`, HEAD `a0c61b4` plus tracked diff dan file tes/dokumen/benchmark terpilih dari checkout. File probe untracked dengan nama malformed tidak disalin. Checkout utama tidak diubah oleh pengujian.

| Paket | Bukti | Status |
| --- | --- | --- |
| 0 | Snapshot terisolasi dibuat; `git diff --check` lulus. | Baseline tersedia. |
| B1/B2 | OpenCode gratis `muse-ember-1.1-free` mereview diff restart transfer: error sebelum validasi respons sukses tidak memotong file parsial. Dua percobaan review sebelumnya timeout. Tes Rust snapshot lulus. | Cakupan review parsial; belum ada bukti gagal tulis dan kegagalan setelah respons valid pada matriks penutupan. |
| F1/F2/F3 | 90 tes frontend dari 20 file lulus, build produksi lulus. | Matriks GUI/DPI dan demo pemulihan native belum tercatat. |
| O1/O2 | Filter 10k: median 1412.888 → 102.848 ms, tetapi baris akhir 2382 → 2339. Filter 1k: 139.311 → 10.055 ms, baris akhir 258 → 255. Hash fixture masing-masing tetap `7111ff21` dan `6bf418e8`. Snapshot juga mengubah `changedOnlyTree` agar membuang folder yang menjadi kosong dan mencocokkan path tambahan; hasil ini bukan bukti optimisasi dengan output setara. | Perlu perbandingan dengan semantik filter yang sama, plus pengukuran compare/transfer. |
| O3 | Dua regresi koaleser termasuk di antara 52 tes Tauri yang lulus. Fixture sintetis mempertahankan progres terakhir dan event terminal, dengan 101 penerusan dari 10.000 input. | Bukti jumlah event, bukan throughput atau biaya wall-clock. |
| B3 | Rustfmt dan Clippy seluruh target lulus untuk workspace dan Tauri; 512 tes workspace, 52 tes Tauri, 90 tes frontend dan build frontend lulus di snapshot. | MSI, NSIS, dan ZIP dari snapshot ini dibangun dengan `CARGO_TARGET_DIR` eksplisit ke worktree; ketiga SHA-256 cocok. EXE portable hasil ekstrak membuka jendela dan melaporkan 1.0.4. Artefak di `cfb-closeout-1213/release/`. Compare/antrean offline pada EXE kandidat belum diuji. |

## Verifikasi lanjutan

- B2: worker OpenCode gratis `muse-ember-1.1-free` menambahkan regresi HTTP 503 dan HTTP 200 dengan body terputus (5 dari 10.000 byte). Keduanya membuktikan byte file tujuan lama tetap utuh dan laporan transfer gagal. Tes diintegrasikan ke checkout utama; Rustfmt, Clippy dan 514 tes workspace lulus. Ini belum mencakup kegagalan tulis ke disk.

- O2: ulang dengan `changedOnly.ts` dari baseline pada kedua sisi di worktree sementara, lalu pulihkan file kandidat (`git hash-object` = `be1c2856d68c6f5f08ba09d71ae2545f5fa0408d`). Pada 10.000 node, median 1367.609 → 88.261 ms dengan 2382 baris pada kedua sisi. Pada 1.000 node, median 120.227 → 7.775 ms dengan 258 baris pada kedua sisi. Ini mengisolasi semantik Changed Only untuk benchmark filter; tidak membuktikan kesetaraan hasil Compare native.
- F1: browser fixture pada 900×560, 1000×625, 1280×720, 1366×768, 1600×900, dan 2560×1080: tombol Compare di dalam viewport, tanpa overflow horizontal dokumen. Belum mencakup DPI Windows atau interaksi splitter.
- F2: browser fixture `Compare folders` → Sync preview (7 transfer) → Continue → Transfer queue. Pause dan Resume `kyoto-walk.mp4` menghasilkan status Paused lalu Downloading dengan jumlah byte yang sama. Ini simulasi browser, bukan pemeriksaan portable.
- Worker gratis `muse-ember-1.1-free` mengonfirmasi fixture browser adalah `app/mock-data.json`; panduan belum mendokumentasikan fixture offline untuk EXE Tauri.

Keputusan: jangan tandai ACC O2 berdasarkan waktu dari perbandingan yang outputnya berbeda; jangan jadikan smoke startup pada paket versi sama sebagai pengganti uji skenario pada snapshot kandidat. Tidak ada commit, merge, push, atau publish.
