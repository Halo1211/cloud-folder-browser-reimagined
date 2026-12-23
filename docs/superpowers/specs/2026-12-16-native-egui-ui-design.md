# Desain: GUI Native (egui) menggantikan Tauri WebView

Tanggal: 2026-12-16
Status: menunggu persetujuan

## 1. Intent dan alasan

Port Rust dari Cloud Folder Browser saat ini memakai Tauri v2: UI HTML/CSS/TS
dirender di WebView2. WebView2 adalah proses terpisah dengan footprint memori
besar dan startup lambat, padahal seluruh logika aplikasi sudah ada di Rust
(`crates/`).

Tujuan perubahan ini: **ganti lapisan UI menjadi GUI Rust native (egui/eframe)**
agar pemakaian RAM dan waktu startup lebih efisien, tanpa webview, sambil
mempertahankan fitur dan tampilan sedekat mungkin dengan aplikasi WinForms asli
(`old/CloudFolderBrowser` + `docs/screenshots/`).

Semua crate inti (`cfb-core`, `mega-client`, `webdav-client`, `yandex-disk`,
`cfb-providers`, `cfb-net`, `cfb-download`, `cfb-model`, `cfb-accounts`,
`cfb-export`) **tidak diubah**. Yang diganti hanya lapisan aplikasi.

## 2. Goals

1. Aplikasi desktop murni Rust: tidak ada webview, HTML, CSS, JS, atau
   `package.json` di runtime.
2. Semua fitur aplikasi Tauri saat ini tersedia kembali (paritas fitur).
3. Tampilan sedekat mungkin dengan WinForms asli: layout, label, palet warna,
   tipografi, tema System/Light/Dark.
4. RAM idle jauh lebih kecil dari Tauri (target terukur: < 80 MB; perkiraan
   40–60 MB) dan startup < 500 ms di mesin pengembangan.
5. Setiap modul UI punya test; seluruh test frontend TypeScript diport ke Rust.
6. Build tetap memakai gate yang sama: `cargo fmt --all`,
   `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`.

## 3. Non-goals

- Menulis ulang logika bisnis di `crates/` atau mengubah perilakunya.
- Mengubah format data, kripto, protokol provider, atau antarmuka backend.
- Widget Win32 asli per kontrol (mis. TreeView comctl32). egui menggambar
  widget sendiri; kita meniru tampilan, bukan memakai kontrol Win32.
- Dukungan platform selain Windows sebagai target rilis (eframe tetap
  cross-platform, tetapi build/rilis difokuskan Windows).

## 4. Anti-goals (gagal walau teknisnya jalan)

- Masih ada WebView2/HTML/JS di jalur runtime.
- Fitur ada yang hilang dibanding aplikasi Tauri sekarang.
- Tampilan menyimpang jauh dari screenshot WinForms asli.
- RAM tidak turun signifikan dibanding Tauri.

## 5. Constraints

- Rust workspace di root (`crates/`, `app/`). `old/` tidak disentuh.
- Tanpa `unwrap()`/`expect()` di kode produksi; `thiserror` di library,
  `anyhow` di aplikasi.
- Dokumentasi crate (egui, eframe, egui_kittest, rfd, dst.) dicek lewat
  Context7 sebelum ditulis, bukan dari ingatan.
- Commit kecil per tugas, pesan bahasa Inggris.
- Nama/istilah produk dan label UI tetap bahasa Inggris seperti sekarang.

## 6. Pendekatan yang dipertimbangkan

| Pendekatan | RAM | Effort | Mirip WinForms | Catatan |
|---|---|---|---|---|
| **egui/eframe (dipilih)** | sedang | rendah | sedang (via styling) | Immediate mode, tabel/list virtualisasi bawaan, ekosistem besar, cepat di-port |
| Slint | rendah | sedang | sedang–tinggi | Widget lebih rapi, TreeView harus dibuat sendiri, lisensi perlu dicek |
| Win32 common controls | paling rendah | tinggi | tinggi | `unsafe` banyak, tema kustom WinForms sulit, layout/DPI manual |
| Tetap Tauri | tinggi | nol | tinggi | Ditolak: bertentangan dengan alasan (RAM) |

**Dipilih: egui/eframe.** Alasan: tanpa webview sehingga tujuan RAM tercapai,
paling cepat mencapai paritas seluruh fitur yang sudah ada, cross-platform,
dan mudah dioptimasi lebih lanjut. Slint/Win32 ditolak karena effort jauh
lebih besar untuk keuntungan yang belum terbukti dibutuhkan, dan Tauri
ditolak karena bertentangan dengan tujuan.

Keterbatasan yang diterima: egui bukan kontrol Win32, jadi "identik" berarti
identik secara layout, warna, tipografi, dan perilaku, bukan piksel sempurna.
Verifikasi visual dilakukan terhadap `docs/screenshots/main-window.png` dan
form designer di `old/CloudFolderBrowser`.

## 7. Arsitektur

```
app/ (baru, menggantikan app/ Tauri)
  Cargo.toml            package cfb-app (bin) + lib untuk test
  src/
    main.rs             eframe bootstrap (720p default, ikon aplikasi)
    app.rs              CloudFolderBrowserApp: state UI + update()
    events.rs           AppEvent + kanal dari tugas latar ke UI
    service.rs          AppService: method dari commands.rs tanpa Tauri
    backend.rs          pindahan dari app/src-tauri (logika tetap)
    model.rs            pindahan dari app/src-tauri
    error.rs            pindahan dari app/src-tauri
    paths.rs            pindahan dari app/src-tauri
    credential_broker.rs pindahan dari app/src-tauri
    theme/
      mod.rs            palet + Visuals egui (light/dark/system)
      fonts.rs          font sistem (Segoe UI) + fallback
      icons.rs          ikon vektor sederhana via egui Painter
    ui/
      main_window.rs    kerangka MainForm
      header.rs         judul/versi/aksi/tema
      source_bar.rs     kartu Cloud share + Local folder
      filter_bar.rs     search, From/To, Flat list, selected
      file_panes.rs     dua panel tree
      compare_bar.rs    status, progress, checkbox, tombol
      dialogs/
        mod.rs          kerangka dialog (stack, modal, footer)
        share_editor.rs accounts.rs settings.rs download_history.rs
        sync_preview.rs sync_results.rs fog_link.rs credential.rs
        backup.rs       provider_rules.rs
    widgets/
      file_tree.rs      tree folder + checkbox tri-state + filter + menu
      progress.rs       progress bar/overlay
      splitter.rs       panel resize
      toast.rs          toast overlay
  tests/                test UI headless (egui_kittest)
```

Selama migrasi, aplikasi baru dibangun di `app-native/` agar aplikasi Tauri
tetap bisa dijalankan sebagai pembanding. Setelah paritas terverifikasi,
`app/` Tauri dihapus dan `app-native/` diganti nama menjadi `app/`.

### 7.1 Model aplikasi

egui immediate mode: seluruh state UI hidup di struct Rust, bukan di DOM.

```rust
pub struct CloudFolderBrowserApp {
    snapshot: Snapshot,              // dari backend
    service: Arc<AppService>,         // backend + tokio runtime
    events_tx: Sender<AppEvent>,
    events_rx: Receiver<AppEvent>,
    dialogs: Vec<Dialog>,             // stack dialog modal
    main: MainWindowState,           // tree state, filter, checkbox, dsb.
    theme_mode: ThemeMode,
    toasts: Vec<Toast>,
    busy: Option<BusyState>,
}
```

`update()` tiap frame: proses `events_rx` (drain), gambar titlebar/panel/dialog,
lalu `ctx.request_repaint_after` bila ada pekerjaan berjalan.

### 7.2 Threading dan event

Pola yang sama dengan Tauri sekarang: perintah backend dijalankan async,
progress dikirim ke UI.

- Satu runtime tokio dimiliki `AppService`.
- `AppEvent` enum: `SnapshotChanged(Snapshot)`, `DownloadProgress { .. }`,
  `CredentialRequest { .. }`, `Toast { message, error }`,
  `TaskFinished { kind, result }`.
- Tugas latar mengirim event lalu memanggil `egui::Context::request_repaint()`.
- `AppService` menyimpan `Sender<AppEvent>`; method `commands.rs` yang sekarang
  mengembalikan nilai langsung tetap mengembalikan `Result`, dan event dipakai
  untuk progress/kredensial seperti sekarang.
- Dialog kredensial memakai pola broker yang sudah ada: provider meminta
  kredensial → event ke UI → dialog → jawaban lewat channel oneshot.

### 7.3 Permukaan fitur yang diport

Dari `app/src-tauri/src/commands.rs` (~43 perintah) dikelompokkan:

- Snapshot & tema: `get_snapshot`, `get_theme_mode`, `set_theme_mode`.
- Share: `list_shares`, `save_share`, `delete_share`, `select_share`.
- Kredensial: `answer_credential_request`.
- Folder lokal & tree: `select_local_folder`, `refresh_local_folder`.
- Perbandingan & transfer: `compare_folders`, `save_comparison`,
  `start_transfers`, `list_queue`, `control_transfer`, `list_history`,
  `clear_completed_history`, `retry_history`.
- Akun: `list_accounts`, `save_account`, `activate_account`, `remove_account`.
- Jaringan & settings: `list_routes`, `get_settings`, `save_settings`,
  `run_network_test`, `list_provider_proxy_rules`,
  `list_provider_route_options`, `save_provider_proxy_rules`,
  `check_provider_health`, `test_flare_solverr`, `run_network_diagnostics`,
  `clear_dns_cache`.
- Backup: `export_settings_backup`, `import_settings_backup`,
  `preview_settings_backup`.
- Impor/ekspor: `cloud_import_preview`, `import_to_cloud_storage`,
  `export_jdownloader`, `export_foglink`.

Semuanya menjadi method `AppService` (tanpa atribut `#[tauri::command]` dan
tanpa `State`).

### 7.4 Inventaris UI (sumber → modul baru)

| Sekarang (TS / WinForms) | Baru (Rust) |
|---|---|
| `views/windowTitlebar.ts` | `ui/header.rs` (titlebar natif; custom hanya jika screenshot menuntut) |
| `views/mainWindow.ts` | `ui/main_window.rs` + `header/source_bar/filter_bar/file_panes/compare_bar` |
| `components/tree.ts` | `widgets/file_tree.rs` |
| `components/panelResize.ts` | `widgets/splitter.rs` |
| `views/accounts.ts` + `credentialDialogLifecycle.ts` | `ui/dialogs/accounts.rs`, `credential.rs` |
| `views/settings.ts` + `proxyRules.ts` | `ui/dialogs/settings.rs`, `provider_rules.rs`, `backup.rs` |
| `views/downloadHistory.ts` | `ui/dialogs/download_history.rs` |
| `views/syncPreview.ts` | `ui/dialogs/sync_preview.rs` |
| `views/syncResults.ts` | `ui/dialogs/sync_results.rs` |
| `views/smallDialogs.ts` (FogLink, dll.) | `ui/dialogs/fog_link.rs` + dialog kecil lain |
| `MainForm*.cs`, `FormsMain/*`, `FormsSecondary/*` | acuan perilaku/label untuk semua modul di atas |
| `styles.css` + `Theming/AppTheme.cs` | `theme/mod.rs` |

Detail wajib per komponen:

- **Tree**: checkbox tri-state, expand/collapse, nama/ukuran/tanggal, highlight
  seleksi, context menu (cloud: download/select; local: open folder/refresh),
  mode flat, filter nama, rentang tanggal, virtualisasi (hanya baris terlihat
  yang digambar), dan state `expanded`/`checked` yang bertahan saat data
  di-refresh.
- **Main window**: urutan dan label persis seperti sekarang; panel kiri/kanan
  bisa di-resize; progress bar perbandingan; overlay progress opsional;
  checkbox "Only changed files"; tombol Compare/Download history/Open results.
- **Dialog**: modal, footer Cancel/Save, ukuran kecil/penuh sesuai aslinya,
  ESC menutup (kecuali dialog yang sedang sibuk).
- **Toast**: pojok bawah, hilang otomatis, error berwarna merah.

### 7.5 Tema dan tampilan

Palet dari `app/src/styles.css` (dipakai juga oleh `AppTheme.cs`):

| Token | Light | Dark |
|---|---|---|
| window | `#f6f5f1` | `#171714` |
| surface | `#ffffff` | `#20201d` |
| surface-raised | `#f1efea` | `#2a2925` |
| border | `#d3cfc6` | `#3e3c36` |
| frame-border | `#8d8d8d` | `#646464` |
| text | `#25231f` | `#f3f1eb` |
| muted | `#69655d` | `#aba69c` |
| accent | `#9a5b13` | `#d6a15b` |
| accent-hover | `#7c460b` | `#e5b879` |
| danger | `#b42318` | `#e85b50` |
| success | `#287a4b` | `#5cb87e` |
| selection | `#f4e6d0` | `#453825` |
| input | `#ffffff` | `#191916` |
| accent-text | `#ffffff` | `#071922` |

- Tema System mengikuti OS (`egui::ThemePreference::System`, fallback crate
  `dark-light` bila versi egui belum mendukung).
- Font: Segoe UI dari sistem Windows bila tersedia, fallback font embedded
  (mis. Noto Sans) agar tetap deterministik di mesin tanpa Segoe UI.
- Spacing, radius, dan tinggi kontrol dikalibrasi terhadap screenshot asli.

### 7.6 Dialog file/folder

Memakai dialog native Windows via crate `rfd` (folder picker, open/save file
untuk daftar share, backup, ekspor). Pengganti plugin dialog Tauri.

### 7.7 Rilis dan packaging

*Diputuskan pemilik produk:* pertahankan kontrak rilis sekarang.

- Artefak: MSI, NSIS `setup.exe`, dan portable ZIP dengan nama produk yang
  sama (`Cloud Folder Browser Reimagined`).
- Versi: satu sumber kebenaran di `app/Cargo.toml` (dibaca lewat
  `env!("CARGO_PKG_VERSION")` menggantikan `version.ts`); `Build-Release.ps1`
  memvalidasi versi itu terhadap tag rilis, bukan tiga file terpisah.
- Upgrade di tempat: installer baru memakai UpgradeCode MSI dan AppId NSIS
  yang sama dengan installer Tauri lama (diambil dari installer 1.0.8 yang
  ada). Bila kode lama tidak bisa dipulihkan, installer wajib mendeteksi dan
  menghapus versi lama dulu. Langkah verifikasi: install 1.0.8 Tauri, lalu
  upgrade ke versi egui, harus jadi satu instalasi.
- `tools/Build-Release.ps1` ditulis ulang: build `cargo build --release`,
  buat MSI (cargo-wix/WiX), NSIS via `makensis`, portable ZIP, lalu
  `SHA256SUMS.txt` seperti sekarang.
- CI `.github/workflows` menyesuaikan: tidak perlu Node/npm untuk build.

## 8. Test

1. **Port test TS** ke Rust unit test (modul yang sama tempatnya):
   `changedOnly`, `formatSelected`/`parseIsoDate`, `LatestRequest`,
   `describeShareLoadFailure`, `finishShareLoad`, share state, sync preview,
   sync results, download history, settings state, proxy rules,
   panel resize, tree performance (10 ribu node).
2. **UI headless** dengan `egui_kittest`: render main window, buka/tutup tiap
   dialog, klik checkbox, filter tree, konfirmasi label tombol ada. Test ini
   memakai harness tanpa jendela sehingga aman di CI.
3. **Backend**: `backend_tests.rs` yang ada tetap jalan.
4. **Paritas manual**: jalankan aplikasi Tauri lama dan aplikasi egui baru
   berdampingan terhadap share uji yang sama, bandingkan dengan screenshot.
5. Gate: `cargo fmt --all && cargo clippy --workspace -- -D warnings &&
   cargo test --workspace`.

## 9. Fase kerja

1. **Scaffold**: crate `cfb-app` di `app-native/`, eframe window, tema + font,
   shell kosong, CI menyesuaikan. Ukur RAM baseline.
2. **Layer layanan**: pindahkan `backend.rs`, `model.rs`, `error.rs`, `paths.rs`,
   `credential_broker.rs` keluar dari Tauri; buat `AppService` + `AppEvent` +
   runtime; snapshot pertama tampil di UI.
3. **Main window chrome**: header, source bar, filter bar, compare bar,
   progress, toast, busy overlay.
4. **File tree widget**: implementasi + test (unit dan perf).
5. **File workspace**: dua panel, context menu, resize splitter.
6. **Dialog** berurutan: share editor/delete → sync preview → sync results →
   download history → accounts + credential → settings (jaringan, DNS, proxy,
   provider rules, backup, health) → FogLink → dialog kecil lain.
7. **Progress download**: event streaming ke UI + overlay.
8. **Paritas test**: semua test TS diport; UI test egui_kittest lengkap.
9. **Finalisasi**: hapus app Tauri, rename `app-native` → `app`, update
   README/CHANGELOG/CI/release script, ukur RAM/startup, bug-fix pass, bundel
   installer Windows + SHA256SUMS.

## 10. Yang diserahkan ke builder

- Versi persis egui/eframe/egui_kittest/rfd (dicek via Context7 saat mulai).
- Nama method `AppService` dan bentuk `AppEvent` final.
- Detail spacing/ukuran kontrol selama menyamakan screenshot.
- Cara membundel font fallback dan ikon aplikasi.
- Rincian test per dialog.
- Apakah titlebar custom dipertahankan atau pakai dekorasi native.

## 11. Klarifikasi dari builder check

1. **Mana yang otoritatif, WinForms atau Tauri?**
   *Diputuskan:* WinForms (`old/CloudFolderBrowser` + `docs/screenshots`) adalah
   acuan **tampilan** untuk layar yang ada di keduanya. Aplikasi Tauri adalah
   acuan **fitur**: semua alur yang sudah ada di Tauri tetap ada. Bila label
   berbeda, pakai label WinForms kecuali perbedaannya memang disengaja (tercatat
   di CHANGELOG). Form yang hanya ada di WinForms tanpa padanan di Tauri
   (`ErrorLogForm`, `LoginMegaForm`, `DownloadsFinishedForm`, dst.) berada di
   luar cakupan; menambahkannya adalah permintaan terpisah.
2. **Apakah `app/` dibekukan selama migrasi?**
   *Diputuskan:* ya, dibekukan pada commit awal migrasi. File dipindahkan satu
   kali; aplikasi Tauri hanya dipakai sebagai pembanding yang bisa dijalankan.
   Tidak ada sinkronisasi fitur/perbaikan dari Tauri kecuali diminta.
3. **Perlakuan test TypeScript?**
   *Diputuskan:* test perilaku/logika diport ke Rust. Test yang khusus webview
   (CSP, DOM, browser-preview, mock API) dipensiunkan dengan alasan tercatat,
   dan diganti egui_kittest bila perilakunya masih relevan. `npm test` tetap
   gate aplikasi Tauri yang dibekukan sampai `app/` dihapus.
4. **Identitas dan format rilis?**
   *Diputuskan pemilik produk:* pertahankan MSI + NSIS + portable ZIP dan
   identitas produk (lihat 7.7).
5. **Sejauh mana paritas perilaku?**
   *Diputuskan:* paritas visual + mouse normal + keyboard dasar (ESC menutup
   dialog, Enter menjalankan tombol default, Tab sesuai default egui, shortcut
   teks standar). Mnemonic WinForms (Alt+huruf) dan paritas aksesibilitas
   penuh di luar cakupan.

## 12. Kriteria selesai

- Aplikasi berjalan tanpa WebView2/HTML/JS.
- Seluruh fitur aplikasi Tauri lama ada dan diuji.
- `cargo fmt`, `clippy -D warnings`, dan `cargo test --workspace` lulus.
- RAM idle dan startup terukur lebih baik dari Tauri (angka dicatat di CHANGELOG).
- Tampilan dibandingkan dengan `docs/screenshots/main-window.png`.
