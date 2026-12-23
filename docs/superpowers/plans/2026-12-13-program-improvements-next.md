# Cloud Folder Browser — Rencana Implementasi dan Audit Lanjutan

> Pelaksana: `superpowers:subagent-driven-development`; diagnosis: `superpowers:systematic-debugging`; perubahan perilaku: TDD; final: `superpowers:verification-before-completion`.

**Tujuan:** Selesaikan kriteria sprint lama terlebih dahulu, lalu tingkatkan kejelasan Compare, pemulihan transfer, dan reproduksibilitas QA tanpa mengganti arsitektur Rust/Tauri.

**Acuan:** `2026-12-12-program-improvements.md`, `2026-12-13-sprint-closeout.md`, `2026-12-13-sprint-closeout-evidence.md`, `../../testing.md`.

## Prioritas improvisasi

1. Integritas data: jangan menimpa file lokal atau parsial valid setelah gagal; jelaskan konflik tujuan sebelum antre.
2. Pemulihan: pesan share/backup/transfer menjelaskan tindakan berikutnya; jangan ubah pilihan, konfigurasi, atau hasil compare saat operasi gagal atau basi.
3. Bukti performa: ukur compare dan unduhan secara terpisah dari benchmark DOM shim dan jumlah event. Optimalkan hanya bottleneck terukur.
4. QA yang dapat diulang: satu fixture offline untuk browser dan satu fixture loopback untuk native. Jangan menambahkan mode mock ke binary produksi hanya agar tes lulus.

## A — Selesaikan pekerjaan lama

- [ ] Worker Rust: replikasi gagal menulis dan putus setelah respons diterima di `crates/cfb-download/src/manager.rs`; verifikasi hash file tujuan lama, byte parsial valid, dan kemungkinan resume berikutnya. Reviewer memeriksa juga perbedaan file parsial yang sudah usang.
- [ ] Worker desktop: gunakan server loopback dan folder lokal sementara untuk menjalankan Compare dan mengantre minimal satu file pada portable hasil ekstrak, dengan log request dan hash output. Validasi skenario backup berhasil lalu restart, batal impor, dan backup rusak. Rekam keyboard/fokus, splitter, tema, dan skala Windows 100/125/150% jika tersedia.
- [ ] Worker performa: dokumentasikan fixture compare dengan daftar tindakan deterministik. Jalankan benchmark transfer kecil, besar, multi-host, dan resume; rekam median/worst, throughput, byte ulang, request, hash, dan apakah limiter tetap ditaati. Pisahkan hasil cold/warm. Bandingkan keluaran yang setara sebelum menerima optimisasi.
- [ ] Ketua: integrasikan hanya perubahan yang lulus review, ulangi seluruh gate B3 pada satu snapshot, kemas ulang, cek SHA-256 dan smoke desktop. Jangan publish/push dan jangan centang penerimaan yang belum ada bukti.

## B — Implementasi improvisasi setelah A

- [ ] B1 — Compare/tujuan lokal. Audit `app/src/views/syncPreview.ts`, `app/src/views/syncResults.ts`, backend perencana, dan `cfb-model`. Uji dua sumber dengan nama berbeda yang menuju path lokal yang sama di Windows. Jika belum dicegah, tampilkan konflik sebelum antre; backend tetap menolak rencana bentrok. Buktikan data awal tidak tertimpa dan pilihan Rename yang valid tetap jalan.
- [ ] B2 — Pemulihan antrean. Audit `app/src/views/downloadHistory.ts` dan `cfb-download`. Uji aksi ganda dan batch dengan hanya sebagian job gagal. Jika tiap job belum memberi tindakan valid, perjelas alasannya dan bedakan Resume dari Retry; jangan ubah schema persisten tanpa tes kompatibilitas. Target: satu job per aksi pengguna dan status terakhir sesuai riwayat setelah restart.
- [ ] B3 — Share dan backup. Audit `app/src/views/mainWindow.ts`, `app/src/views/settings.ts` dan backend backup. Uji pergantian share sambil compare tertunda, serta kegagalan impor sebelum dan sesudah penulisan dimulai. Perbaiki hanya gap terkonfirmasi. Target: hasil lama tidak dapat dipakai pada share baru; pembatalan atau kegagalan mempertahankan data lama.
- [ ] B4 — Performa. Dari bukti A, pilih hotspot dominan yang belum memenuhi target. Ukur ulang pada fixture identik setelah patch, kunci hasil Compare dan hash transfer dengan tes; hapus patch optimisasi yang tidak menunjukkan manfaat atau mengubah hasil tanpa persetujuan.

## C — Matriks bug komprehensif dan alur perbaikan

| Area | Kasus normal | Skenario gagal yang diuji |
| --- | --- | --- |
| Share/provider | Buka share dan nested folder | URL rusak/kedaluwarsa, autentikasi ditolak, timeout, respons berubah |
| Compare/path | Download, Overwrite, Skip, Rename | Nama berbeda kapitalisasi ke tujuan sama, folder lokal hilang, scan lama selesai setelah pindah share |
| Transfer | File kecil/besar dan beberapa host | Range salah atau putus, representasi berubah, gagal menulis, overwrite terputus, pause/restart, aksi ganda |
| Akun/settings | Simpan dan impor backup lalu restart | Backup rusak, batal, gagal saat penggantian file, folder pilihan lama hilang |
| GUI | Mouse/keyboard, tema terang/gelap | DPI tinggi, ukuran minimum, fokus hilang, teks panjang, dialog menutupi aksi utama |
| Rilis | MSI, NSIS, portable, manifest | Versi tidak cocok, file hasil build usang, portable di folder baru gagal Compare atau antrean |

- [ ] Tiap worker mencatat ID, snapshot, fixture, langkah, hasil aktual/harapan, bukti, keparahan dan pemilik. Hipotesis tidak dihitung sebagai bug sebelum reproduksi.
- [ ] P0 (kehilangan data/tujuan salah) dan P1 (alur utama buntu) memblokir rilis. P2 diperbaiki per frekuensi/dampak, atau dicatat dengan alasan penundaan spesifik.
- [ ] Untuk tiap bug: reproduksi → telusuri akar sebab dan sibling path → tes merah → patch minimum → tes hijau → review independen → uji snapshot kandidat. Tidak ada klaim bebas bug di luar matriks.
- [ ] Pakai worker gratis eksplisit (`muse-ember-1.1-free`, alternatif `mimo-v2.6-flash-free` setelah smoke). Buat worktree terpisah bagi penulis; jalur review boleh paralel jika baca-saja. Jangan gunakan akun cloud nyata untuk fixture. `old/` tetap tidak berubah.
