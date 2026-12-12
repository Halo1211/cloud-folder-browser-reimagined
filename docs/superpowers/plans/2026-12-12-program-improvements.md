# Rencana Implementasi Peningkatan Cloud Folder Browser

> Agen pelaksana memakai `subagent-driven-development` atau `executing-plans`. Setiap paket kerja memiliki tes, review, dan commit sendiri.

**Tujuan**. Mempermudah alur dari membuka share sampai mengunduh, mempercepat penggunaan pada folder besar, serta menemukan dan menutup bug dengan skenario yang dapat diulang.

**Pendekatan**. Pertahankan pemisahan TypeScript, command Tauri, dan crate Rust. Gunakan fixture lokal untuk mereproduksi kondisi yang dilihat pengguna. Ukur lebih dulu sebelum mengubah jalur yang lambat.

**Acuan**. [Skenario dan perintah tes](../../testing.md), [pemetaan GUI](../../rust-migration/GUI-MAPPING.md), dan [instruksi repo](../../../AGENTS.md).

## Baseline dan batas sprint

- Run terakhir terverifikasi memiliki 508 tes workspace Rust, 50 tes backend Tauri, dan 18 tes frontend. Build MSI, NSIS, dan portable beserta checksum lulus.
- Layout terakhir diuji dari 900 × 560 sampai 2560 × 1080. Working tree saat rencana ditulis memuat penyesuaian GUI yang belum diverifikasi ulang, termasuk ukuran awal 1000 × 625. Ambil screenshot dan jalankan matriks lagi sebelum menetapkan baseline baru.
- Tes harian memakai share simulasi, penyimpanan sementara, dan server loopback. Uji provider live menggunakan akun uji hanya saat akses sudah tersedia.
- `old/` tetap acuan paritas. Format riwayat, pengaturan, dan backup yang sudah dipakai harus bisa dibaca oleh versi baru. Periksa Context7 sebelum memakai API crate baru.
- Agen OpenCode gratis boleh bekerja paralel pada file berbeda. Ketua memeriksa diff dan tes, memutuskan trade-off, serta memberi ACC. Orkestrasi dan log cukup satu ringkasan per paket.

## Urutan kerja

| Gelombang | Paket | Hasil | Prasyarat |
| --- | --- | --- | --- |
| 1 | B1, F1, O1 | Skenario terukur, UI nyaman, baseline performa | Rekam kondisi awal |
| 2 | B2, F2, O2 | Perbaikan bug prioritas, antrean mudah dipahami, tree dan compare lebih cepat | B1, O1 |
| 3 | F3, O3, B3 | Pemulihan share lebih jelas, transfer lebih efisien, rilis terverifikasi | Perbaikan integritas data sudah lulus |

F1 dan F2 berpotensi menyentuh `app/src/styles.css`. Jadwalkan edit CSS secara bergiliran. B2 diberi prioritas atas optimisasi bila reproduksi menunjukkan risiko kehilangan data atau file salah tujuan.

## Improvisasi fitur

### F1 — Workspace yang nyaman di laptop dan monitor lebar

**Cakupan**. `app/src/styles.css`, `app/src/components/tree.ts`, `app/src/views/mainWindow.ts`, konfigurasi jendela Tauri, dan tes titlebar.

- [ ] Jalankan layout saat ini pada ukuran 900 × 560, 1000 × 625, 1280 × 720, 1366 × 768, 1600 × 900, dan 2560 × 1080. Untuk desktop, tambah skala Windows 100%, 125%, dan 150% jika tersedia.
- [ ] Tetapkan ukuran awal 16:10 berdasarkan screenshot baseline. Di ukuran minimum, prioritaskan kolom nama, tombol Compare, dan ruang untuk tree. Di layar lebar, manfaatkan ruang untuk metadata dan hasil perbandingan.
- [ ] Tambahkan pemisah panel yang dapat diubah dengan mouse dan keyboard, berdasarkan kebutuhan yang terlihat di screenshot. Pertahankan ukuran minimum tiap panel dan posisi yang masuk akal saat jendela diperkecil.
- [ ] Uji navigasi Tab, fokus saat dialog ditutup, nama panjang bertingkat, serta tema terang dan gelap.

**ACC**. Tombol utama terlihat, nama panjang dapat dibaca melalui tooltip atau detail, judul kolom selaras dengan baris, dan dialog bisa ditutup lewat keyboard. Posisi panel tetap valid setelah resize atau pembukaan ulang jika disimpan.

### F2 — Antrean dan riwayat dengan tindakan yang jelas

**Cakupan**. `app/src/views/downloadHistory.ts`, `app/src/views/syncResults.ts`, kontrak status pada `app/src/types.ts` dan `app/src-tauri/src/model.rs`, serta command transfer bila diperlukan.

- [ ] Bentuk satu tabel status dan tindakan UI untuk antre, berjalan, pause, selesai, gagal, dan dibatalkan. Ambil data dari status yang sudah tersedia sebelum menambah field.
- [ ] Tampilkan alasan terakhir, ukuran yang bisa dilanjutkan bila diketahui, dan tombol yang sesuai. Riwayat MEGA tanpa metadata dekripsi mengarahkan pengguna membuka share asal. Pilihan retry dan resume HTTP diuji terpisah.
- [ ] Tambahkan filter status dan pencarian nama hanya pada antrean atau riwayat yang memerlukannya. Uji seleksi massal dan kegagalan sebagian.
- [ ] Uji alur Compare → review → Download → Pause → Resume di fixture lokal, termasuk dua klik cepat pada aksi yang sama.

**ACC**. Setiap status menawarkan tindakan yang valid, klik berulang tidak menggandakan job, dan kegagalan transfer memberi cara pemulihan yang dapat dijalankan.

### F3 — Alur share dan pemulihan pengaturan

**Cakupan**. `app/src/views/mainWindow.ts`, `app/src/views/settings.ts`, `app/src/api.ts`, dan command backend yang terkait.

- [ ] Petakan kondisi koneksi share seperti URL invalid, kedaluwarsa, kredensial ditolak, dan timeout. Tampilkan konteks tindakan berikutnya dengan menyamarkan kredensial.
- [ ] Pertahankan share yang sudah berhasil dibuka saat percobaan selanjutnya gagal. Simpan input yang gagal di editor agar pengguna bisa memperbaikinya.
- [ ] Perjelas preview impor backup dan perubahan yang akan diterapkan. Uji batal sebelum commit, backup lama, serta lokasi folder lama yang sudah tidak tersedia.
- [ ] Jalankan tiga demo lengkap dengan fixture. Gunakan share gagal lalu pulih, impor berhasil lalu restart, serta impor dibatalkan dengan kondisi lama tetap utuh.

**ACC**. Dropdown, tree, dan hasil compare menunjuk ke share yang sama. Batal impor tidak menulis perubahan. Ekspor dan impor tetap kompatibel dengan backup yang didukung.

## Optimisasi fitur

### O1 — Baseline yang dapat diulang

**Cakupan**. Fixture lokal dan dokumentasi pengukuran di `docs/testing.md`. Tambahkan skrip benchmark hanya jika pengukuran berulang memerlukannya.

- [ ] Siapkan pohon deterministik 1.000, 10.000, dan 50.000 node dengan kedalaman bervariasi. Siapkan transfer loopback dengan respons penuh, Range, latency tetap, dan interupsi terkontrol.
- [ ] Rekam versi, spesifikasi mesin, ukuran fixture, dan modus build. Ukur waktu membuka tree, mengetik filter, menyelesaikan compare, memproses event antrean, dan throughput unduhan.
- [ ] Pisahkan hasil cold dan warm. Jalankan minimal 10 pengulangan untuk perbandingan awal dan simpan median serta waktu terburuk. Gunakan sampel lebih banyak jika ingin menetapkan p95.

**ACC**. Agen lain bisa mengulang pengukuran dari langkah yang sama. Penyebab utama yang dipilih untuk O2 dan O3 disertai angka baseline.

### O2 — Tree, filter, dan perbandingan folder besar

**Cakupan**. `app/src/components/tree.ts`, `app/src/views/mainWindow.ts`, `app/src-tauri/src/backend.rs`, dan `crates/cfb-model/src/sync.rs` sesuai hotspot.

- [ ] Pilih satu hotspot terukur. Contoh kandidat adalah render ulang seluruh tree ketika filter berubah, pengurutan ulang node yang sama, atau scan local tree yang berulang.
- [ ] Buat tes yang mengunci perilaku filter, urutan, expand, pilihan folder bertingkat, dan hasil Download/Overwrite/Skip/Rename. Sertakan perubahan share saat scan lama masih berjalan.
- [ ] Terapkan perbaikan terkecil. Uji render bertahap atau pengurangan render ulang bila profiler menunjukkan DOM sebagai bottleneck. Kurangi scan ulang hanya jika input dan invalidasi snapshot bisa dibuktikan benar.
- [ ] Bandingkan dengan O1 pada mesin dan fixture yang sama.

**ACC**. Target awal penurunan median waktu interaksi hotspot minimal 20% pada 10.000 node, dengan hasil perbandingan identik dan tanpa regresi bermakna pada 1.000 node. Jika target meleset, catat angka dan review penyebab sebelum melanjutkan.

### O3 — Transfer, event progres, dan penyimpanan checksum

**Cakupan**. `crates/cfb-download/src/manager.rs`, `crates/cfb-net/src/segmented.rs`, `crates/cfb-model/src/checksum.rs`, dan event bridge yang terukur.

- [ ] Ukur transfer kecil tunggal, transfer besar, beberapa host, dan resume setelah interupsi. Pisahkan waktu hash, aktivitas disk, throughput, serta jumlah event progres.
- [ ] Kurangi kerja yang berulang pada bottleneck yang terukur. Jika volume event menjadi masalah, gabungkan event progres dengan interval terbatas. Status akhir tetap sampai ke UI dan riwayat.
- [ ] Uji bahwa batas bandwidth, batas per host, sidecar, serta baseline checksum tetap konsisten setelah cancel, resume, dan dua batch yang tumpang tindih.
- [ ] Bandingkan throughput, jumlah request, dan byte yang ditransfer ulang dari fixture yang sama.

**ACC**. Hash akhir identik dan file parsial yang masih valid dipakai kembali. Target awal throughput atau biaya event membaik minimal 15% pada kasus sasaran, tanpa pelanggaran batas transfer atau hilangnya status akhir.

## Bughunt dan bug fix

### B1 — Matriks reproduksi yang dapat dijalankan

- [ ] Jalankan [skenario regresi yang ada](../../testing.md). Bentuk matriks share, compare, transfer, pengaturan, dan GUI dengan satu kondisi normal dan satu kondisi gagal per alur.
- [ ] Tambahkan kasus disk hampir penuh atau simulasi gagal menulis, koneksi terputus saat Range, respons remote berubah, folder lokal hilang, backup rusak, dua percobaan retry, serta restart setelah pause.
- [ ] Untuk tiap temuan, simpan versi, fixture, langkah, hasil aktual, hasil yang diharapkan, dan bukti. Catat platform serta resolusi untuk bug UI.
- [ ] Klasifikasikan P0 untuk kehilangan data atau file salah tujuan, P1 untuk alur utama terblokir, dan P2 untuk gangguan visual atau kasus dengan cara pemulihan yang jelas.

**ACC**. Setiap temuan dapat direproduksi atau ditandai belum terkonfirmasi dengan alasan. Temuan prioritas tinggi memiliki pemilik dan area file yang jelas.

### B2 — Perbaikan berdasarkan bukti

- [ ] Untuk setiap bug P0/P1 terkonfirmasi, buat tes yang gagal karena gejala yang tepat. Blokir rilis selama kasus integritas data masih dapat direproduksi.
- [ ] Terapkan perubahan terkecil di satu area. Uji lagi skenario gagal, jalur normal, dan data dari versi sebelumnya yang tersentuh.
- [ ] Minta reviewer memeriksa diff, efek pada retry atau penyimpanan sebagian, dan bukti red/green. Ketua ACC setelah tes terkait lulus.
- [ ] Tangani P2 berdasarkan frekuensi dan dampak. Catat alasan setiap temuan yang ditunda.

**ACC**. Temuan yang ditutup memiliki tes regresi atau langkah verifikasi manual yang spesifik. Bug gagal direproduksi ulang setelah patch.

### B3 — Pengujian rilis dan kebersihan repo

- [ ] Jalankan Rustfmt, Clippy dengan `-D warnings`, seluruh tes Rust dan Tauri, `npm test`, serta build frontend mengikuti [panduan tes](../../testing.md).
- [ ] Bangun MSI, NSIS, dan portable. Cocokkan versi metadata dan hash setiap paket dengan manifest. Ekstrak portable ke folder baru, buka aplikasi, lalu jalankan satu skenario Compare dan antrean offline.
- [ ] Verifikasi workflow Windows jika branch pengujian tersedia. Simpan referensi run atau hasil ekuivalen lokal.
- [ ] Inventaris file yang bisa dibangun ulang. Periksa dry run dan path absolut sebelum membersihkan artefak build yang aman. Pertahankan sumber legacy, file konfigurasi lokal, dan paket rilis yang masih dibutuhkan. Catat bila kebijakan alat masih menolak penghapusan.

**ACC rilis**. Semua suite lulus, tiap paket hadir dan checksum cocok, tidak ada bug P0/P1 terbuka pada alur yang berubah, serta commit dan catatan batas pengujian dapat ditelusuri.

## Format serah terima per agen

Catat ID paket, area file, skenario reproduksi, hasil gagal sebelum perbaikan, hasil setelah perbaikan, dan hal yang masih perlu dicek. Satu agen menulis pada satu area. Reviewer fokus pada kriteria ACC. Ketua menggabungkan hasil yang sudah lulus dan mengambil alih diagnosis ketika agen buntu.
