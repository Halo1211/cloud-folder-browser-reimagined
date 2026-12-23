# Native egui UI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ganti seluruh lapisan UI Tauri/WebView dengan GUI Rust native (egui/eframe) yang setara fitur dan sedekat mungkin dengan WinForms asli.

**Architecture:** Crate baru `app-native` (paket `cfb-app`, binary `cloud-folder-browser`) berisi bekas `backend.rs` (logika, tanpa Tauri), `AppService` sebagai pengganti command Tauri, `AppEvent` + `EventSink` untuk komunikasi tugas latar ke UI, serta modul `ui/`/`widgets/`/`theme/` untuk tampilan egui. Semua crate di `crates/` tidak berubah. Aplikasi Tauri lama dibekukan sebagai pembanding sampai paritas tercapai, lalu dihapus.

**Tech Stack:** Rust 2024, egui/eframe 0.33, egui_kittest (test UI), rfd (dialog native), tokio, serde.

**Spec:** `docs/superpowers/specs/2026-12-16-native-egui-ui-design.md`

## Global Constraints

- Tanpa WebView2/HTML/JS di runtime.
- Tanpa `unwrap()`/`expect()` di kode produksi; `thiserror` di library, `anyhow` di aplikasi.
- Semua crate di `crates/` tetap; `old/` tidak disentuh.
- Gate tiap tugas: `cargo fmt --all && cargo clippy --workspace -- -D warnings && cargo test --workspace`.
- Label UI bahasa Inggris seperti aplikasi sekarang; komentar kode bahasa Inggris; dokumen internal boleh Indonesia.
- Versi aplikasi satu sumber: `app-native/Cargo.toml` (1.0.8) lewat `env!("CARGO_PKG_VERSION")`.
- Palette persis dari design doc 7.5 (`#f6f5f1`, `#9a5b13`, dst.).
- API crate dicek lewat Context7 sebelum dipakai.
- Commit kecil, pesan bahasa Inggris: `feat(app): ...`.

## Review Focus

- Tree berisi puluhan ribu node: UI harus tetap responsif (gambar hanya baris terlihat, filter dihitung saat data berubah, bukan tiap frame).
- Event progress download datang saat dialog lain terbuka: tidak boleh hilang, menimpa state, atau membuat frame freeze.
- Respons async yang datang terlambat (share/compare lama): hasil lama tidak boleh menimpa state baru (LatestRequest/generation).
- Operasi dialog yang async (Save, Compare, Start transfer): tombol tidak bisa diklik dua kali, error tampil, dialog tidak nyangkut terbuka.
- Permintaan kredensial dari provider saat dialog lain terbuka: dialog kredensial selalu tampil di atas dan jawabannya tidak menggantung.

---

### Task 1: Scaffold `app-native` + theme

**Files:**
- Modify: `Cargo.toml` (tambah `app-native` ke members)
- Create: `app-native/Cargo.toml`, `app-native/src/main.rs`, `app-native/src/lib.rs`
- Create: `app-native/src/theme/mod.rs`, `app-native/src/theme/fonts.rs`
- Test: `app-native/src/theme/mod.rs` (`#[cfg(test)]`)

**Interfaces:**
- Produces: `pub enum ThemeMode { System, Light, Dark }` (serde, dari model lama), `pub struct Palette { window, surface, surface_raised, border, frame_border, text, muted, accent, accent_hover, danger, success, selection, input, accent_text: Color32 }`, `pub fn palette(mode: ThemeMode) -> Palette`, `pub fn apply(ctx: &egui::Context, mode: ThemeMode)`, `pub fn install_fonts(ctx: &egui::Context)`.

- [ ] **Step 1: Test gagal** di `theme/mod.rs`: light `window == Color32::from_rgb(0xf6,0xf5,0xf1)`, dark `window == Color32::from_rgb(0x17,0x17,0x14)`, accent light `#9a5b13`, dark accent `#d6a15b`.
- [ ] **Step 2: Jalankan** `cargo test -p cfb-app theme` → FAIL (module belum ada).
- [ ] **Step 3: Implementasi** `Palette`, `palette()`, `apply()` (isi `ctx.set_visuals_of(Theme::Light/Dark, visuals)`, `ctx.set_theme(ThemePreference::...)`), `fonts.rs` (cari `segoeui.ttf` di `%WINDIR%\Fonts`, fallback font embedded/`egui` default).
- [ ] **Step 4: Jalankan test** → PASS, lalu `cargo run -p cfb-app` menampilkan jendela kosong bertema.
- [ ] **Step 5: Commit** `feat(app): scaffold native egui app with WinForms palette`.

### Task 2: Pindahkan backend dan lepaskan Tauri

**Files:**
- Create: `app-native/src/backend.rs`, `model.rs`, `error.rs`, `paths.rs`, `credential_broker.rs`, `events.rs`, `backend_tests.rs`
- Modify: bekas `backend.rs` pada `start_transfers`, `control_transfer`, `retry_history`, `apply_and_emit_download_event`, `spawn_download`
- Test: `backend_tests.rs` (diport apa adanya)

**Interfaces:**
- Produces: `pub enum AppEvent { SnapshotChanged(Snapshot), DownloadProgress(DownloadProgressEvent), CredentialRequest(CredentialRequest), Toast { message: String, error: bool } }`, `#[derive(Clone)] pub struct EventSink { tx: UnboundedSender<AppEvent>, ctx: egui::Context }` dengan `pub fn send(&self, event: AppEvent)`, `pub struct EguiCredentialBroker` dengan `pub fn answer(&self, id: &str, response: CredentialResponse)`.
- Consumes: `AppState` dari `backend.rs`.

- [ ] **Step 1: Salin** kelima file dari `app/src-tauri/src/` ke `app-native/src/`; ganti `tauri::AppHandle` parameter dengan `sink: EventSink`, `tauri::Emitter::emit(app, PROGRESS_EVENT, progress)` dengan `sink.send(AppEvent::DownloadProgress(progress))`, `tauri::async_runtime::spawn` dengan `tokio::spawn`.
- [ ] **Step 2: Port** `TauriCredentialBroker` ke `EguiCredentialBroker` (kirim `AppEvent::CredentialRequest`, simpan `oneshot::Sender`).
- [ ] **Step 3: Jalankan** `cargo test -p cfb-app` → semua test backend lama PASS; `cargo clippy -p cfb-app -- -D warnings` bersih.
- [ ] **Step 4: Commit** `refactor(app): move backend off Tauri event handles`.

### Task 3: AppService, state aplikasi, dialog framework

**Files:**
- Create: `app-native/src/service.rs`, `app.rs`, `ui/mod.rs`, `ui/dialogs/mod.rs`, `widgets/toast.rs`
- Test: `app-native/src/service.rs`, `ui/dialogs/mod.rs`

**Interfaces:**
- Produces: `pub struct AppService { state: Arc<AppState>, runtime: tokio::runtime::Runtime, sink: EventSink, broker: Arc<EguiCredentialBroker> }` dengan `pub fn new(sink: EventSink) -> anyhow::Result<Self>`, `pub fn block_on<T>(...)`, dan method yang sama dengan 43 command di `app/src-tauri/src/commands.rs` (nama snake_case sama, parameter sama tanpa `State`).
- Produces: `pub enum Dialog { ShareEditor(ShareEditorState), SyncPreview(..), .. }`, `pub struct DialogHost { stack: Vec<Dialog> }` dengan `open`, `close_top`, `is_open`.
- Produces: `pub struct Toast { message: String, error: bool, created: Instant }`, `pub fn show_toasts(ctx, toasts)`.
- Consumes: `AppService`, `EventSink` dari Task 1–2.

- [ ] **Step 1: Test metode service** dengan folder data sementara: `get_snapshot()` mengembalikan snapshot awal; `save_share` lalu `get_snapshot` memuat share itu (`backend_tests.rs` sudah punya helper folder sementara, pakai ulang).
- [ ] **Step 2: Jalankan** test → FAIL.
- [ ] **Step 3: Implementasi** service: pindahkan isi tiap command (tanpa `#[tauri::command]`/`State`), satu runtime tokio dimiliki service, event sink dipasang ke broker dan backend. Implementasi `DialogHost` dan toast.
- [ ] **Step 4: Test PASS** + gate.
- [ ] **Step 5: Commit** `feat(app): add AppService replacing Tauri command wrappers`.

### Task 4: Kerangka main window

**Files:**
- Create: `app-native/src/ui/main_window.rs`, `header.rs`, `source_bar.rs`, `filter_bar.rs`, `compare_bar.rs`
- Test: `app-native/tests/main_window_ui.rs` (egui_kittest)

**Interfaces:**
- Produces: `pub struct MainWindowState { filter: String, from_date: String, to_date: String, flat: bool, only_changed: bool, progress_overlay: bool, selected_bytes: u64, selected_files: usize, status: String, status_percent: Option<f32> }`, `pub fn show(app: &mut CloudFolderBrowserApp, ui: &mut egui::Ui)`.
- Widget wajib (label persis): judul `Cloud Folder Browser`, tombol `Open list`, `Save list`, `FogLink`, `Settings`, `Accounts`, select tema `System/Light/Dark`, kartu `Cloud share` (select share, `Add`, `Edit`, `Delete`, path read-only, `Connect`), kartu `Local folder` (`Browse`), filter (`Search cloud files by name`, `From`, `To`, `Flat list`), status bar (`Only changed files`, `Progress overlay`, `Download history`, `Open results`, `Compare folders`).

- [ ] **Step 1: Test kittest**: render, assert label di atas ada; klik `Flat list` mengubah `MainWindowState.flat`.
- [ ] **Step 2: FAIL.**
- [ ] **Step 3: Implementasi** layout (TopBottomPanel untuk header/filter/compare, dua kartu source berdampingan).
- [ ] **Step 4: PASS** + gate.
- [ ] **Step 5: Commit** `feat(app): render main window chrome in egui`.

### Task 5: FileTree widget

**Files:**
- Create: `app-native/src/widgets/file_tree.rs`
- Test: `#[cfg(test)]` di file yang sama + port `tree-performance.test.ts`

**Interfaces:**
- Produces: `pub struct FileTreeOptions { pub flat: bool, pub filter: String, pub from_date: String, pub to_date: String }`, `pub struct FileTree { expanded: HashSet<String>, checked: HashSet<String>, rows: Vec<TreeRow>, .. }` dengan `pub fn set_data(&mut self, nodes: &[FileNode])`, `pub fn set_options(&mut self, options: FileTreeOptions)`, `pub fn checked_file_paths(&self) -> Vec<String>`, `pub fn show(&mut self, ui: &mut egui::Ui, ctx: TreeContext) -> TreeResponse`.
- Perilaku: checkbox tri-state, expand persist saat refresh, filter nama dan rentang tanggal, mode flat, context menu via `TreeContext { menu: Cloud|Local, on_open_folder, on_refresh_folder }`.

- [ ] **Step 1: Test logika** (tanpa UI): filter nama case-insensitive, filter tanggal inklusif, flat list, checked file paths hanya file tercentang, state expanded bertahan setelah `set_data` baru.
- [ ] **Step 2: FAIL.**
- [ ] **Step 3: Implementasi** struktur pohon + `show` dengan `ScrollArea::show_rows` (virtualisasi).
- [ ] **Step 4: Test perf** 10.000 node: `set_data` + filter < 100 ms (tanpa assertion waktu ketat di CI: ukur dan assert di bawah batas longgar).
- [ ] **Step 5: PASS** + gate.
- [ ] **Step 6: Commit** `feat(app): add virtualized file tree widget`.

### Task 6: Dua panel file + splitter

**Files:**
- Create: `app-native/src/ui/file_panes.rs`, `app-native/src/widgets/splitter.rs`
- Test: kittest untuk resize dan click.

**Interfaces:**
- Produces: `pub struct FilePanesState { split: f32 }`, `pub fn show(..)`, `pub fn cloud_tree_mut(..) -> &mut FileTree`, `pub fn local_tree_mut(..) -> &mut FileTree`.
- Perilaku: panel `Cloud files` / `Local files`, splitter bisa digeser, context menu local (`Open folder`, `Refresh`), cloud (`Download`, `Select all`).

- [ ] **Step 1: Test** splitter mengubah `split` saat drag; menu local memanggil callback.
- [ ] **Step 2–5:** FAIL → implementasi → PASS → commit `feat(app): add resizable file panes`.

### Task 7: Dialog share editor / delete

**Files:** `app-native/src/ui/dialogs/share_editor.rs`
- [ ] Test kittest: `Add` membuka dialog, `Save` menambah share, `Cancel` tidak; `Delete` disabled saat share tinggal satu.
- [ ] Implementasi (validasi nama/URL, state sibuk, error toast).
- [ ] Commit `feat(app): add share editor dialog`.

### Task 8: Dialog sync preview

**Files:** `app-native/src/ui/dialogs/sync_preview.rs`
- [ ] Port logika `syncPreview.test.ts` (aksi Download/Overwrite/Skip/Rename, target name, filterisasi baris).
- [ ] Test kittest: baris tampil, ubah aksi, `Save` mengembalikan comparison yang sudah diubah.
- [ ] Implementasi tabel egui dengan kolom yang sama seperti TS/WinForms.
- [ ] Commit `feat(app): add sync preview dialog`.

### Task 9: Dialog sync results

**Files:** `app-native/src/ui/dialogs/sync_results.rs`
- [ ] Port `syncResults.test.ts`.
- [ ] Test kittest: hasil sukses/gagal tampil, tombol retry memanggil service.
- [ ] Implementasi + commit `feat(app): add sync results dialog`.

### Task 10: Download history + progress event

**Files:** `app-native/src/ui/dialogs/download_history.rs`, `widgets/progress.rs`
- [ ] Port `downloadHistory.test.ts` dan `api.progress.test.ts` (coalescing event sudah di backend; sisi UI: event progress memperbarui baris tanpa kehilangan event saat dialog terbuka).
- [ ] Test kittest: event `DownloadProgress` masuk ke antrean dan memperbarui baris.
- [ ] Implementasi: tabel history, tombol pause/resume/cancel/retry/clear, progress bar + overlay opsional.
- [ ] Commit `feat(app): add download history and progress UI`.

### Task 11: Accounts + credential dialog

**Files:** `app-native/src/ui/dialogs/accounts.rs`, `credential.rs`
- [ ] Port `accounts.test.ts`, `credentialDialogLifecycle.test.ts`, `credentialDialog.test.ts`.
- [ ] Test kittest: request kredensial muncul di atas dialog lain, submit mengirim jawaban, cancel mengirim batal.
- [ ] Implementasi (daftar akun, aktifkan, hapus, tambah; form login MEGA; password).
- [ ] Commit `feat(app): add accounts and credential dialogs`.

### Task 12: Settings + provider rules + backup

**Files:** `app-native/src/ui/dialogs/settings.rs`, `provider_rules.rs`, `backup.rs`
- [ ] Port `settingsState.test.ts`, `proxyRules.test.ts`.
- [ ] Test kittest: bagian settings tampil, ubah nilai lalu `Save` memanggil `save_settings`, `Test network` menampilkan hasil, export/import backup.
- [ ] Implementasi semua bagian: Jaringan (proxy, DNS custom/DoH/DoT), Debrid/route, FlareSolverr, Provider proxy rules + health, Backup, Diagnostics, Clear DNS cache.
- [ ] Commit `feat(app): add settings and provider rules dialogs`.

### Task 13: FogLink + dialog kecil

**Files:** `app-native/src/ui/dialogs/fog_link.rs`, `small_dialogs.rs`
- [ ] Port `fogLinkDialog.test.ts` dan `smallDialogs` terkait.
- [ ] Test kittest tiap dialog.
- [ ] Implementasi (FogLink export, konfirmasi, dialog input).
- [ ] Commit `feat(app): add FogLink and small dialogs`.

### Task 14: Paritas test frontend + test UI lengkap

**Files:** `app-native/tests/`, port semua test TS yang masih relevan.
- [ ] Petakan tiap file `app/src/**/*.test.ts` ke test Rust; yang dipensiunkan dicatat di `docs/rust-migration/test-inventory.md`.
- [ ] Port `changedOnly`, `format`, `latestRequest`, `browser-preview-regression` (perilaku tree, bukan DOM), `flow-regression`, `f3-share-recovery`, `shareState`, `panelResize`.
- [ ] Jalankan `cargo test --workspace` → semua PASS.
- [ ] Commit `test(app): port frontend behavior tests to Rust`.

### Task 15: Finalisasi, rilis, bug-fix pass

**Files:**
- Delete: `app/` (Tauri) setelah verifikasi
- Rename: `app-native/` → `app/`
- Modify: `Cargo.toml`, `tools/Build-Release.ps1`, `.github/workflows/*`, `README.md`, `CHANGELOG.md`, `docs/rust-migration/PLAN.md`

- [ ] Verifikasi paritas manual berdampingan dengan aplikasi Tauri lama.
- [ ] Hapus `app/` lama dan rename `app-native` → `app`; update semua path.
- [ ] Tulis ulang `Build-Release.ps1`: build Rust, MSI (cargo-wix/WiX), NSIS (`makensis`), portable ZIP, `SHA256SUMS.txt`; versi dari `app/Cargo.toml`.
- [ ] Uji upgrade dari instalasi 1.0.8 Tauri ke installer baru (harus satu instalasi).
- [ ] Ukur RAM idle dan startup; catat di CHANGELOG.
- [ ] Bug-fix pass: jalankan review menyeluruh, perbaiki temuan.
- [ ] Update PLAN.md (semua fase tercentang) dan README (tidak ada lagi WebView2/node).
- [ ] Commit akhir `feat(app): replace Tauri webview with native egui UI`.

## Self-Review

- Spec 7.1 (model aplikasi): Task 3–4.
- Spec 7.2 (threading/event): Task 2–3, 10.
- Spec 7.3 (permukaan fitur): Task 3, 7–13.
- Spec 7.4 (inventaris UI): Task 4–13.
- Spec 7.5 (tema): Task 1.
- Spec 7.6 (dialog native): Task 4, 7, 12.
- Spec 7.7 (rilis): Task 15.
- Spec 8 (test): tiap task + Task 14.
- Spec 11 (kriteria selesai): Task 15.
- Review Focus: tree perf (Task 5), progress event (Task 10), latest request (Task 4, 7, 8), dialog async (Task 7–13), credential (Task 11).
