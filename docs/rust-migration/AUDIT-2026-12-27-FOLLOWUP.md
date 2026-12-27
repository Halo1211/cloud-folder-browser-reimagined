# Tindak lanjut audit Cloud Folder Browser

Putaran ini menutup 10 temuan pada [audit awal](AUDIT-2026-12-27.md) dan meninjau kembali alur persetujuan penimpaan file, pergantian share, penyimpanan bersamaan, pembacaan listing, dan pemulihan arsip.

## Sepuluh temuan audit

| Temuan | Perbaikan dan verifikasi |
| --- | --- |
| 1. Mode `Ask` melewati file tanpa dialog | Aplikasi mengantrekan dialog **Replace existing file?** untuk transfer biasa dan retry. **Skip**, Escape, dan tutup dialog menolak penimpaan. Worker dapat dibatalkan ketika jawaban belum diberikan. Persetujuan berlaku untuk percobaan ulang dalam job yang sama. Tindakan `Overwrite` yang sudah dipilih di rencana tetap berlaku sesuai WinForms. |
| 2. Share Yandex berubah saat impor | Pratinjau menyimpan revisi share dan menolak konfirmasi lama. Job yang sudah dimulai membawa kunci publik, nama root, dan daftar file dari satu snapshot, termasuk ketika share berubah selama panggilan jaringan. Impor MEGA juga membawa node dari snapshot yang sama. |
| 3. Riwayat dan manifest antar-instance | Penulis mengambil kunci file OS, membaca isi terbaru, lalu mengganti JSON secara atomik. Pembaca melihat pembaruan dari instance lain. Tes riwayat menggunakan proses anak yang menulis setelah proses induk melepas kunci. |
| 4. Pemeriksaan lokal lama terus berjalan | Worker memeriksa generasi perbandingan selama enumerasi dan setiap blok baca SHA-256. Hasil yang sudah tersusul tetap ditolak ketika hendak dipublikasikan. |
| 5. Tautan publik Yandex satu file | Metadata `type: file` membentuk satu baris file dan mengambil URL unduhan dari endpoint publik. Impor share jenis ini menghilangkan parameter path relatif. Tes memakai server loopback. |
| 6. Cache pohon sangat dalam | Cache JSON lama tetap terbaca. Validasi membatasi kedalaman masukan dan menggunakan stack khusus untuk pohon dalam. Tes memuat ulang pohon pada batas 1.024 tingkat bersarang. |
| 7. Jumlah transfer baru keliru | Backend mengirim jumlah job yang diajukan pada batch bersama snapshot antrean. Tes UI memeriksa satu transfer baru saat snapshot memuat dua baris. |
| 8. ZIP rusak di tengah ekstraksi | Semua hasil ditulis ke staging terlebih dahulu. Galat saat publikasi memicu pengembalian file dan penghapusan direktori yang baru dibuat. Jalur eksternal 7z/RAR juga menggunakan staging. |
| 9. Listing WebDAV besar | Pembacaan HTTP per potongan membatasi XML listing pada 32 MiB dan parser pada 500.000 node. Tes mencakup listing 12.000 item dan respons yang melebihi batas. |
| 10. Validasi benturan berbeda antarplatform | Pratinjau dan pengelola transfer memakai aturan path tujuan yang sama. Windows menyamakan kapitalisasi. Unix mempertahankan kapitalisasi. Pemeriksaan segmen memakai aturan platform yang sama dengan tujuan file. |

## Perbaikan tambahan

- Entri riwayat dengan URL terlindungi dipertahankan ketika instance lain menulis tanpa kunci. URL plaintext lama dimigrasikan saat penulis memiliki pelindung yang sesuai.
- Entri riwayat lama dengan ID tidak valid mendapat pengganti yang konsisten antar-pembacaan, sehingga ID yang ditampilkan dapat dipakai ketika pengguna mencoba ulang.
- Perbandingan memuat snapshot manifest sekali per batch. Pembacaan manifest mandiri melihat baseline baru dari instance lain.
- Penulis cache folder dengan tujuan sama memakai kunci yang sama sebelum menulis file sementara.
- Dua terminal event yang cepat dalam satu batch tetap tercatat dalam ringkasan unduhan.
- Arsip yang gagal dibaca tidak meninggalkan folder hasil kosong. File yang berbenturan di staging ZIP ditolak sebelum hasil dipublikasikan.
- Transfer berhenti sebelum HTTP jika lokasi `.part` berupa direktori. Tes Unix juga memeriksa perilaku yang memang didukung untuk induk yang merupakan symlink, sambil tetap menguji penolakan symlink pada artefak transfer itu sendiri.
- WebDAV menolak halaman HTML yang dikirim sebagai listing dan membatasi ukuran badan pesan galat.
- Validasi tujuan lokal memakai komponen path, termasuk ketika nama root Unix berakhir dengan backslash literal.

## Verifikasi

- Windows lulus `cargo fmt --all -- --check`, Clippy seluruh workspace dengan `-D warnings`, dan tes workspace. Sebanyak 863 tes aktif lulus. Delapan tes pembuat snapshot visual berstatus `ignored`.
- Ubuntu melalui WSL lulus 233 tes pada `cfb-model`, `webdav-client`, dan `cfb-download`. Tes mencakup sistem berkas Unix dan penulis riwayat dari proses terpisah.
- Tes eksternal di Windows membuat arsip 7z dan RAR sungguhan memakai alat yang terpasang, lalu memverifikasi hasil ekstraksi aplikasi.

Fixture HTTP memakai loopback. Akun cloud langsung memerlukan pengujian tersendiri. Kunci antarproses melindungi transaksi JSON dan publikasi arsip. Koordinasi transfer aktif ke tujuan yang sama pada dua instance dan pemulihan arsip setelah proses dihentikan paksa berada di luar transaksi tersebut.
