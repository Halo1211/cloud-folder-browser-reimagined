//! Main window: the WinForms `MainForm` layout, top to bottom.

use eframe::egui;

use crate::{
    app::App,
    changed_only::changed_only_snapshot_tree,
    model::Snapshot,
    ui::{compare_bar, file_panes, filter_bar, header, place, source_bar},
    widgets::file_tree::{FileTree, FileTreeOptions},
};

/// View-model of the main window controls (mirrors `MainFormModel`).
pub struct MainWindowState {
    pub filter: String,
    pub from_date: String,
    pub to_date: String,
    pub flat: bool,
    pub only_changed: bool,
    pub progress_overlay: bool,
    pub selected_share_id: String,
    /// The user picked a share from the combo; snapshots must not reset it
    /// until the selection is known/settled.
    pub share_dirty: bool,
    pub share_key: String,
    /// Share whose load failed; the Edit button becomes "Fix link".
    pub pending_share_edit: Option<String>,
    pub local_path: String,
    pub selected_bytes: u64,
    pub selected_files: usize,
    pub share_loading: bool,
    pub comparing: bool,
    pub status: String,
    pub status_percent: Option<f32>,
    pub cloud_tree: FileTree,
    pub local_tree: FileTree,
    pub split_percent: f32,
    /// The user moved the splitter / toggled the overlay and the backend
    /// snapshot has not caught up yet; such a snapshot must not overwrite it.
    pub split_dirty: bool,
    pub overlay_dirty: bool,
}

/// Adopts a snapshot value unless the user changed it and the snapshot has
/// not caught up with that change yet.
fn adopt<T: PartialEq>(current: &mut T, incoming: T, dirty: &mut bool) {
    if *dirty {
        if *current == incoming {
            *dirty = false;
        }
    } else if *current != incoming {
        *current = incoming;
    }
}

impl MainWindowState {
    pub fn new(snapshot: Option<&Snapshot>) -> Self {
        let mut state = Self {
            filter: String::new(),
            from_date: "2012-01-01".into(),
            to_date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            flat: false,
            only_changed: true,
            progress_overlay: false,
            selected_share_id: String::new(),
            share_dirty: false,
            share_key: String::new(),
            pending_share_edit: None,
            local_path: String::new(),
            selected_bytes: 0,
            selected_files: 0,
            share_loading: false,
            comparing: false,
            status: "Choose a cloud share and local folder".into(),
            status_percent: Some(0.0),
            cloud_tree: FileTree::new(true),
            local_tree: FileTree::new(false),
            split_percent: 50.0,
            split_dirty: false,
            overlay_dirty: false,
        };
        if let Some(snapshot) = snapshot {
            state.sync_from(snapshot);
        }
        state
    }

    pub fn sync_from(&mut self, snapshot: &Snapshot) {
        // Keep a share the user picked from the combo even when the snapshot
        // still names another one as active (a snapshot produced before they
        // connected must not reset the selection). Fall back only when the
        // selected share no longer exists.
        let known = |id: &str| snapshot.shares.iter().any(|share| share.id == id);
        if !self.share_dirty || !known(&self.selected_share_id) {
            self.selected_share_id = if known(&snapshot.active_share_id) {
                snapshot.active_share_id.clone()
            } else {
                snapshot
                    .shares
                    .first()
                    .map(|share| share.id.clone())
                    .unwrap_or_default()
            };
        }
        if self.selected_share_id == snapshot.active_share_id {
            // The snapshot caught up with the user's pick.
            self.share_dirty = false;
        }
        self.share_key = snapshot
            .shares
            .iter()
            .find(|share| share.id == self.selected_share_id)
            .map(|share| share.key.clone())
            .unwrap_or_default();
        self.local_path.clone_from(&snapshot.local_folder_path);
        adopt(
            &mut self.progress_overlay,
            snapshot.settings.use_progress_bar,
            &mut self.overlay_dirty,
        );
        let split =
            crate::widgets::splitter::normalize_split_percent(snapshot.settings.file_split_percent);
        adopt(&mut self.split_percent, split, &mut self.split_dirty);
        self.reload_trees(snapshot);
    }

    /// Rebuilds both trees from a snapshot, preserving checks and expansion.
    pub fn reload_trees(&mut self, snapshot: &Snapshot) {
        let cloud = changed_only_snapshot_tree(snapshot, self.only_changed);
        // Checks belong to one share: share-relative paths repeat across
        // shares, so a new share resets them instead of restoring them.
        self.cloud_tree.set_share(&snapshot.active_share_id);
        self.cloud_tree.set_data(&cloud, true, true);
        self.local_tree.set_data(&snapshot.local_tree, false, true);
        self.apply_tree_options();
        self.update_selected();
    }

    /// Pushes the filter bar values into the tree views.
    pub fn apply_tree_options(&mut self) {
        self.cloud_tree.set_options(FileTreeOptions {
            flat: self.flat,
            filter: self.filter.trim().to_lowercase(),
            from_date: crate::format::parse_iso_date(&self.from_date),
            to_date: crate::format::parse_iso_date(&self.to_date),
        });
        self.local_tree.set_options(FileTreeOptions::default());
    }

    pub fn update_selected(&mut self) {
        let (files, bytes) = self.cloud_tree.checked_totals();
        self.selected_files = files;
        self.selected_bytes = bytes;
    }

    pub fn selected_label(&self) -> String {
        crate::format::format_selected(self.selected_bytes, self.selected_files)
    }

    pub fn set_status(&mut self, text: impl Into<String>, percent: Option<f32>) {
        self.status = text.into();
        self.status_percent = percent;
    }
}

/// Guidance shown when a share fails to load. The raw error is classified,
/// never echoed, so a link embedded in it cannot leak.
pub fn describe_share_load_failure(
    share_name: &str,
    cause: &str,
    active_share_name: Option<&str>,
) -> String {
    let lower = cause.to_lowercase();
    let mut reason = "The share could not be loaded.";
    let mut action =
        "Choose Fix link to review the saved link, or select the share again to retry.";
    if lower.contains("expired") || lower.contains("unavailable") || lower.contains("not found") {
        reason = "The link is unavailable or expired.";
        action = "Choose Fix link to correct the saved key, or select a different share.";
    } else if lower.contains("timed out") || lower.contains("timeout") {
        reason = "The connection timed out.";
        action =
            "Check your network, DNS, or proxy settings, then select the share again to retry.";
    } else if lower.contains("invalid") || lower.contains("malformed") {
        reason = "The share key or URL is invalid.";
        action = "Choose Fix link to correct the saved key, then select the share again.";
    } else if lower.contains("denied")
        || lower.contains("credential")
        || lower.contains("password")
        || lower.contains("unauthor")
        || lower.contains("forbidden")
        || lower.contains("access")
    {
        reason = "Access was denied.";
        action = "Check credentials or the password, then select the share again.";
    }
    let active_note = match active_share_name {
        Some(active) if active != share_name => {
            format!(" The currently loaded share \"{active}\" remains active.")
        }
        _ => String::new(),
    };
    format!("Could not open \"{share_name}\". {reason} {action}{active_note}")
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let compact = compact(ui);
    ui.spacing_mut().item_spacing.y = 0.0;
    let (header_height, source_height, filter_height, compare_height) = if compact {
        (49.0, 116.0, 42.0, 58.0)
    } else {
        // Measured from docs/screenshots/main-window.png (1462x956).
        (68.0, 154.0, 52.0, 78.0)
    };
    bar(
        ui,
        header_height,
        p.surface,
        // MainForm pads the header (20, 10, 16, 10).
        egui::Margin {
            left: 20,
            right: 16,
            top: 7,
            bottom: 7,
        },
        |ui| header::show(app, ui),
    );
    bar(
        ui,
        source_height,
        p.window,
        egui::Margin::symmetric(20, if compact { 7 } else { 9 }),
        |ui| source_bar::show(app, ui),
    );
    bar(
        ui,
        filter_height,
        p.surface,
        egui::Margin::symmetric(20, if compact { 7 } else { 8 }),
        |ui| filter_bar::show(app, ui),
    );
    let workspace_height = (ui.available_height() - compare_height).max(0.0);
    bar(
        ui,
        workspace_height,
        p.window,
        egui::Margin::symmetric(20, 0),
        |ui| file_panes::show(app, ui),
    );
    bar(
        ui,
        compare_height,
        p.surface,
        egui::Margin::symmetric(20, 10),
        |ui| compare_bar::show(app, ui),
    );
}

/// True for the compact WinForms rules (`max-width: 1120px` or
/// `max-height: 720px` in styles.css).
pub fn compact(ui: &egui::Ui) -> bool {
    let rect = ui.ctx().content_rect();
    rect.width() <= 1120.0 || rect.height() <= 720.0
}

/// One fixed-height band of the WinForms grid, with its own background and
/// padding. Children are laid out inside the padded rectangle.
pub fn bar(
    ui: &mut egui::Ui,
    height: f32,
    fill: egui::Color32,
    padding: egui::Margin,
    add: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, fill);
    let inner = egui::Rect::from_min_max(
        rect.min + egui::vec2(f32::from(padding.left), f32::from(padding.top)),
        rect.max - egui::vec2(f32::from(padding.right), f32::from(padding.bottom)),
    );
    place(ui, inner, add);
}

#[cfg(test)]
mod tests {
    use super::{MainWindowState, adopt, describe_share_load_failure};
    use eframe::egui;
    use egui_kittest::kittest::NodeT;
    use egui_kittest::{Harness, kittest::Queryable};

    use crate::{
        app::App,
        events::{AppEvent, CredentialKindView, CredentialRequest, EventSink},
        model::Snapshot,
    };

    fn test_app_with_sink(
        ctx: &egui::Context,
    ) -> Result<(App, EventSink), Box<dyn std::error::Error>> {
        let (sink, rx) = EventSink::new(ctx.clone());
        let snapshot: Snapshot =
            serde_json::from_str(include_str!("../../tests/fixtures/snapshot.json"))?;
        Ok((
            App::from_parts(Err("test service".into()), Some(snapshot), rx),
            sink,
        ))
    }

    fn test_app(ctx: &egui::Context) -> Result<App, Box<dyn std::error::Error>> {
        Ok(test_app_with_sink(ctx)?.0)
    }

    fn harness(app: App) -> Harness<'static, App> {
        eframe_harness(egui::vec2(1180.0, 780.0), app, None)
    }

    /// Runs the real eframe update loop (the WinForms grid owns the whole
    /// window, with no extra margins) with fonts installed before the first
    /// frame, which named font families require. `pixels_per_point` must be
    /// set at build time: changing the zoom after the first frame leaves the
    /// layout and the rendered coordinates out of sync.
    fn eframe_harness(
        size: egui::Vec2,
        app: App,
        theme: Option<crate::model::ThemeMode>,
    ) -> Harness<'static, App> {
        eframe_harness_at_scale(size, app, theme, 1.0)
    }

    fn eframe_harness_at_scale(
        size: egui::Vec2,
        app: App,
        theme: Option<crate::model::ThemeMode>,
        pixels_per_point: f32,
    ) -> Harness<'static, App> {
        Harness::builder()
            .with_size(size)
            .with_pixels_per_point(pixels_per_point)
            .build_eframe(move |cc| {
                crate::theme::fonts::install_fonts(&cc.egui_ctx);
                let mut app = app;
                if let Some(mode) = theme {
                    app.set_theme_mode(&cc.egui_ctx, mode);
                }
                app
            })
    }

    #[test]
    fn the_share_combo_follows_the_active_share_unless_the_user_picked()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut snapshot: Snapshot =
            serde_json::from_str(include_str!("../../tests/fixtures/snapshot.json"))?;
        let first = snapshot
            .shares
            .first()
            .map(|share| share.id.clone())
            .unwrap_or_else(|| panic!("fixture needs a share"));
        let second = snapshot
            .shares
            .get(1)
            .map(|share| share.id.clone())
            .unwrap_or_else(|| panic!("fixture needs two shares"));
        snapshot.active_share_id = first.clone();
        let mut state = MainWindowState::new(Some(&snapshot));
        assert_eq!(state.selected_share_id, first);

        // Saving a share makes it active; the combo follows when untouched.
        snapshot.active_share_id = second.clone();
        state.sync_from(&snapshot);
        assert_eq!(state.selected_share_id, second);

        // A user pick survives a stale snapshot.
        state.selected_share_id = first.clone();
        state.share_dirty = true;
        state.sync_from(&snapshot);
        assert_eq!(state.selected_share_id, first);
        Ok(())
    }

    #[test]
    fn main_window_renders_the_winforms_chrome() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let mut harness = harness(test_app(&ctx)?);
        harness.run_steps(4);
        for label in [
            "Cloud Folder Browser",
            "Open list",
            "Save list",
            "FogLink",
            "Settings",
            "Accounts",
            "Cloud share",
            "From",
            "To",
            "Flat list",
            "Progress overlay",
            "Only changed files",
            "Download history",
            "Open results",
            "Compare folders",
        ] {
            // The accounts button appends its count: "Accounts (n)".
            if label == "Accounts" {
                harness.get_by_label_contains(label);
            } else {
                harness.get_by_label(label);
            }
        }
        // The workspace titles; "Local folder" also names the source card, so
        // only assert it is present.
        assert!(harness.query_all_by_label("Cloud files").count() >= 1);
        assert!(harness.query_all_by_label("Local files").count() >= 1);
        assert!(harness.query_all_by_label("Local folder").count() >= 1);
        Ok(())
    }

    #[test]
    fn flat_list_toggles_the_view_model() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let mut harness = harness(test_app(&ctx)?);
        harness.run_steps(4);
        assert!(!harness.state().main.flat);
        harness.get_by_label("Flat list").click();
        harness.run_steps(4);
        assert!(harness.state().main.flat);
        Ok(())
    }

    #[test]
    fn compare_is_disabled_without_selection() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let snapshot: Snapshot =
            serde_json::from_str(include_str!("../../tests/fixtures/snapshot.json"))?;
        let mut snapshot = snapshot;
        clear_checks(&mut snapshot.cloud_tree);
        let (_sink, rx) = EventSink::new(ctx.clone());
        let app = App::from_parts(Err("test service".into()), Some(snapshot), rx);
        let mut harness = harness(app);
        harness.run_steps(4);
        let before = harness.state().main.status.clone();
        harness.get_by_label("Compare folders").click();
        harness.run_steps(4);
        // The button is disabled, so the click must not start anything.
        assert_eq!(harness.state().main.status, before);
        assert!(!harness.state().main.comparing);
        Ok(())
    }

    #[test]
    fn compare_reports_the_backend_error() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let mut harness = harness(test_app(&ctx)?);
        harness.run_steps(4);
        harness.get_by_label("Compare folders").click();
        harness.run_steps(4);
        assert_eq!(harness.state().main.status, "test service");
        Ok(())
    }

    fn clear_checks(nodes: &mut [crate::model::FileNode]) {
        for node in nodes {
            node.check_state = Some(crate::model::CheckState::Unchecked);
            clear_checks(&mut node.children);
        }
    }

    #[test]
    fn every_key_control_stays_inside_the_window_at_default_and_minimum_sizes()
    -> Result<(), Box<dyn std::error::Error>> {
        for size in [egui::vec2(1000.0, 625.0), egui::vec2(900.0, 560.0)] {
            let ctx = egui::Context::default();
            let app = test_app(&ctx)?;
            let mut harness = eframe_harness(size, app, None);
            harness.run_steps(4);
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for label in [
                "Accounts",
                "Settings",
                "FogLink",
                "Save list",
                "Open list",
                "Cloud share",
                "Connect",
                "Browse",
                "From",
                "To",
                "Flat list",
                "Cloud files",
                "Compare folders",
                "Download history",
                "Open results",
            ] {
                let rect = if label == "Accounts" {
                    harness.get_by_label_contains(label).rect()
                } else {
                    harness.get_by_label(label).rect()
                };
                assert!(
                    window.contains_rect(rect),
                    "{label} at {rect:?} is outside {window:?}"
                );
            }
        }
        Ok(())
    }

    /// wgpu device creation and teardown is not safe when several snapshot
    /// harnesses run on parallel test threads (intermittent
    /// STATUS_ACCESS_VIOLATION), so the snapshot tests take turns.
    static SNAPSHOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn snapshot_guard() -> std::sync::MutexGuard<'static, ()> {
        SNAPSHOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A snapshot that mismatched must fail the test, not be silently
    /// collected and dropped.
    fn assert_snapshots<State>(harness: &mut Harness<'static, State>) {
        let errors = harness.take_snapshot_results().into_inner();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_main_window() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        snapshot_at(egui::vec2(1000.0, 625.0), "main_window", false)
    }

    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_main_window_large() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        // Same client size as the WinForms reference screenshot.
        snapshot_at(egui::vec2(1462.0, 916.0), "main_window_large", false)
    }

    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_main_window_reference() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        // Same state as docs/screenshots/main-window.png: a share and both
        // paths are filled in, but no folder has been loaded yet, nothing is
        // checked and both compare toggles are on. Comparing the chrome
        // against the reference is only fair in the same state.
        let ctx = egui::Context::default();
        let mut snapshot: Snapshot =
            serde_json::from_str(include_str!("../../tests/fixtures/snapshot.json"))?;
        snapshot.cloud_tree.clear();
        snapshot.local_tree.clear();
        snapshot.comparison.clear();
        let (_sink, rx) = EventSink::new(ctx.clone());
        let app = App::from_parts(Err("test service".into()), Some(snapshot), rx);
        // The reference has the share combo focused: WinForms highlights its
        // selected item.
        snapshot_app(
            app,
            egui::vec2(1440.0, 900.0),
            "main_window_reference",
            true,
            Some("Share selector"),
        )
    }

    fn snapshot_at(
        size: egui::Vec2,
        name: &str,
        dark: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let app = test_app(&ctx)?;
        snapshot_app(app, size, name, dark, None)
    }

    fn snapshot_app(
        app: App,
        size: egui::Vec2,
        name: &str,
        dark: bool,
        focus: Option<&str>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mode = if dark {
            crate::model::ThemeMode::Dark
        } else {
            crate::model::ThemeMode::Light
        };
        let mut harness = eframe_harness(size, app, Some(mode));
        harness.run_steps(4);
        if let Some(label) = focus {
            harness.get_by_label_contains(label).focus();
            harness.run_steps(2);
        }
        harness.snapshot(name);
        assert_snapshots(&mut harness);
        Ok(())
    }

    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_glyph_sheet() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        // Segoe UI only covers WGL4. This sheet shows which UI glyphs render
        // and which fall back to the missing-glyph box.
        let sheet = [
            "x", "×", "✕", "▾", "▸", "▼", "▶", "▲", "◀", "✓", "√", "●", "•", "…", "—", "−", "‹",
            "›", "«", "»", "⏵", "⏷",
        ]
        .join("  ");
        let mut harness: Harness<'static, ()> = Harness::builder()
            .with_size(egui::vec2(560.0, 80.0))
            .build_ui_state(
                move |ui, _: &mut ()| {
                    ui.label(egui::RichText::new(&sheet).size(20.0));
                },
                (),
            );
        crate::theme::fonts::install_fonts(&harness.ctx);
        harness.run_steps(2);
        harness.snapshot("glyph_sheet");
        assert_snapshots(&mut harness);
        Ok(())
    }

    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_settings_dialog() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        let ctx = egui::Context::default();
        let app = test_app(&ctx)?;
        let mut harness = eframe_harness(
            egui::vec2(1000.0, 625.0),
            app,
            Some(crate::model::ThemeMode::Light),
        );
        harness.run_steps(3);
        harness.get_by_label("Settings").click();
        harness.run_steps(5);
        harness.snapshot("settings_dialog");
        assert_snapshots(&mut harness);
        Ok(())
    }

    /// Every sub-GUI opened by the audit and rendered into the screenshot
    /// folder (`snapshot_every_sub_gui`).
    const SUB_GUI_CASES: [&str; 22] = [
        "main-window",
        "settings",
        "settings-dns",
        "settings-advanced",
        "settings-proxy-rules",
        "settings-provider-health",
        "settings-export-backup",
        "accounts",
        "accounts-editor-add",
        "accounts-editor-edit",
        "accounts-remove-confirm",
        "foglink",
        "download-history",
        "sync-results",
        "sync-results-import-confirm",
        "share-editor-add",
        "share-editor-edit",
        "delete-share",
        "sync-preview",
        "downloads-finished",
        "credential-password",
        "credential-login",
    ];

    /// Renders one PNG per sub-GUI and theme into `app/tests/snapshots`
    /// (`gui-<case>-<theme>.png`). Run with `UPDATE_SNAPSHOTS=1`; the release
    /// tool copies the folder to `target/gui-screenshots` for annotation.
    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_date_picker_popup() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        let ctx = egui::Context::default();
        let app = test_app(&ctx)?;
        let mut harness = eframe_harness(
            egui::vec2(1180.0, 780.0),
            app,
            Some(crate::model::ThemeMode::Dark),
        );
        harness.run_steps(3);
        harness.get_by_label("2012-01-01").click();
        harness.run_steps(3);
        harness.snapshot("date_picker_popup");
        let errors = harness.take_snapshot_results().into_inner();
        assert!(errors.is_empty(), "{errors:?}");
        Ok(())
    }

    #[test]
    #[ignore = "renders a PNG snapshot for visual comparison"]
    fn snapshot_theme_switch_with_dialog() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        let ctx = egui::Context::default();
        let mut app = test_app(&ctx)?;
        app.dialogs.push(crate::ui::dialogs::Dialog::Accounts(
            crate::ui::dialogs::accounts::AccountsState::new(&app),
        ));
        let size = egui::vec2(1180.0, 780.0);
        let mut harness = eframe_harness(size, app, Some(crate::model::ThemeMode::Dark));
        harness.run_steps(3);
        let ctx = harness.ctx.clone();
        harness
            .state_mut()
            .set_theme_mode(&ctx, crate::model::ThemeMode::Light);
        harness.run_steps(3);
        harness.snapshot("theme_switch_light");
        assert_snapshots(&mut harness);
        Ok(())
    }

    #[test]
    #[ignore = "renders the sub-GUI screenshot folder"]
    fn snapshot_every_sub_gui() -> Result<(), Box<dyn std::error::Error>> {
        let _guard = snapshot_guard();
        for case in SUB_GUI_CASES {
            for (theme, dark) in [("dark", true), ("light", false)] {
                let name = format!("gui-{case}-{theme}");
                let _ = audit_dialog(
                    case,
                    egui::vec2(1180.0, 780.0),
                    1.0,
                    dark,
                    Some(&name),
                    false,
                )?;
            }
        }
        Ok(())
    }

    /// A synthetic history row for the 1000-entry stress audit.
    fn sample_history_entry(index: usize) -> crate::model::HistoryEntry {
        use crate::model::{DownloadJobStatus, HistoryEntry};
        let status = match index % 6 {
            0 => DownloadJobStatus::Completed,
            1 => DownloadJobStatus::Downloading,
            2 => DownloadJobStatus::Paused,
            3 => DownloadJobStatus::Queued,
            4 => DownloadJobStatus::Failed,
            _ => DownloadJobStatus::Skipped,
        };
        HistoryEntry {
            id: format!("history-{index:04}"),
            status,
            provider: ["MEGA", "WebDAV", "Yandex Disk"][index % 3].into(),
            route_name: ["Main", "Backup", "Direct"][index % 3].into(),
            file_name: format!("holiday-video-{index:04}.mp4"),
            save_path: format!("C:\\Downloads\\holiday-video-{index:04}.mp4"),
            bytes_on_disk: 1_000_000 + index as u64 * 4096,
            updated_utc: format!("2026-01-{:02}T{:02}:00:00Z", index % 28 + 1, index % 24),
            error: if index % 6 == 4 {
                "Connection reset by peer".into()
            } else {
                String::new()
            },
        }
    }

    /// A synthetic comparison row for the 1000-entry stress audit.
    fn sample_comparison_row(index: usize) -> crate::model::ComparisonRow {
        use crate::model::{ComparisonRow, SyncDifference, SyncPlanAction};
        let action = match index % 4 {
            0 => SyncPlanAction::Download,
            1 => SyncPlanAction::Overwrite,
            2 => SyncPlanAction::Skip,
            _ => SyncPlanAction::Rename,
        };
        let difference = match index % 5 {
            0 => SyncDifference::Missing,
            1 => SyncDifference::UpToDate,
            2 => SyncDifference::SizeMismatch,
            3 => SyncDifference::ModifiedMismatch,
            _ => SyncDifference::ChecksumMismatch,
        };
        ComparisonRow {
            id: format!("/Photos/IMG_{index:04}.jpg"),
            file_name: format!("IMG_{index:04}.jpg"),
            cloud_path: format!("/Photos/IMG_{index:04}.jpg"),
            target_name: format!("IMG_{index:04}.jpg"),
            action,
            difference,
            reason: if difference == SyncDifference::Missing {
                "Missing locally".into()
            } else {
                String::new()
            },
            size_bytes: 2_000_000 + index as u64 * 1024,
            created_utc: "2024-05-18T09:12:00Z".into(),
            modified_utc: "2024-05-18T09:12:00Z".into(),
        }
    }

    /// A synthetic account row for the 1000-entry stress audit.
    fn sample_account(index: usize) -> crate::model::Account {
        use crate::model::AccountProvider;
        const PROVIDERS: [(AccountProvider, &str); 4] = [
            (AccountProvider::Mega, "MEGA"),
            (AccountProvider::YandexDisk, "Yandex Disk"),
            (AccountProvider::WebDav, "WebDAV"),
            (AccountProvider::Dropbox, "Dropbox"),
        ];
        let (provider, provider_name) = PROVIDERS[index % PROVIDERS.len()];
        crate::model::Account {
            id: format!("account-{index:04}"),
            provider,
            provider_name: provider_name.into(),
            display_name: format!("user{index:04}@example.net"),
            user_name: format!("user{index:04}"),
            server_url: if index % 4 == 2 {
                format!("https://dav{index:04}.example.net")
            } else {
                String::new()
            },
            is_active: index.is_multiple_of(2),
        }
    }

    /// A synthetic cloud-tree node for the 1000-entry stress audit.
    fn sample_file_node(index: usize) -> crate::model::FileNode {
        use crate::model::{FileNode, NodeKind};
        FileNode {
            id: format!("cloud-node-{index:04}"),
            name: format!("movie-{index:04}.mkv"),
            kind: NodeKind::File,
            created_utc: format!("2026-02-{:02}T08:00:00Z", index % 28 + 1),
            modified_utc: format!("2026-03-{:02}T09:30:00Z", index % 28 + 1),
            size_bytes: 700_000_000 + index as u64 * 8192,
            check_state: None,
            children: Vec::new(),
        }
    }

    /// Fills the list-heavy dialog views with a thousand entries for the
    /// stress audit. The main window tree is injected separately, after the
    /// backend snapshot has landed.
    fn seed_stress_data(dialog: &mut Option<crate::ui::dialogs::Dialog>) {
        use crate::ui::dialogs::Dialog;
        match dialog {
            Some(Dialog::SyncResults(state)) => {
                state.queue = (0..1000).map(sample_queue_job).collect();
            }
            Some(Dialog::SyncPreview(state)) => {
                let rows: Vec<_> = (0..1000).map(sample_comparison_row).collect();
                state.working = rows.clone();
                state.suggested = rows;
            }
            Some(Dialog::DownloadHistory(state)) => {
                state.entries = (0..1000).map(sample_history_entry).collect();
            }
            Some(Dialog::Accounts(state)) => {
                state.accounts = (0..1000).map(sample_account).collect();
            }
            Some(Dialog::Settings(state)) => state.stress_fill(),
            _ => {}
        }
    }

    /// A synthetic transfer-queue row for the populated-table screenshot.
    fn sample_queue_job(index: usize) -> crate::model::TransferJob {
        use crate::model::{DownloadJobStatus, TransferJob};
        let total = 1_000_000 + index as u64 * 37_000;
        let done = total * (index as u64 % 10) / 10;
        let status = match index % 5 {
            0 => DownloadJobStatus::Downloading,
            1 => DownloadJobStatus::Queued,
            2 => DownloadJobStatus::Paused,
            3 => DownloadJobStatus::Completed,
            _ => DownloadJobStatus::Failed,
        };
        TransferJob {
            id: format!("job-{index}"),
            file_name: format!("holiday-video-{index:03}.mp4"),
            cloud_path: format!("/Videos/holiday-video-{index:03}.mp4"),
            save_path: format!("C:\\Downloads\\holiday-video-{index:03}.mp4"),
            status,
            bytes_downloaded: done,
            total_bytes: total,
            bytes_per_second: 5_200_000 + index as u64 * 1000,
            eta_seconds: 42 + index as u64,
            route_id: "route-main".into(),
            route_name: if index.is_multiple_of(2) {
                "Main"
            } else {
                "Backup"
            }
            .into(),
            segments: (index % 8 + 1) as u32,
            error: if index % 5 == 4 {
                "Connection reset by peer".into()
            } else {
                String::new()
            },
        }
    }

    #[test]
    fn dialogs_fit_the_window_without_clipped_text() -> Result<(), Box<dyn std::error::Error>> {
        let only = std::env::var("CFB_AUDIT_CASE").ok();
        let variants = [
            ("light", 1.0_f32, false, egui::vec2(1000.0, 625.0)),
            ("light-min", 1.0, false, egui::vec2(900.0, 560.0)),
            ("dark", 1.0, true, egui::vec2(1000.0, 625.0)),
            ("zoom150", 1.5, false, egui::vec2(1350.0, 840.0)),
            ("zoom150-default", 1.5, false, egui::vec2(1500.0, 937.5)),
        ];
        for (variant, zoom, dark, size) in variants {
            for case in SUB_GUI_CASES {
                if only.as_deref().is_some_and(|only| only != case) {
                    continue;
                }
                let problems = audit_dialog(case, size, zoom, dark, None, false)?;
                if problems.is_empty() {
                    eprintln!("audit {case} [{variant}] at {}x{}: OK", size.x, size.y);
                }
                assert!(
                    problems.is_empty(),
                    "layout problems in '{case}' [{variant}] at {}x{}:\n{}",
                    size.x,
                    size.y,
                    problems.join("\n")
                );
            }
        }
        Ok(())
    }

    /// The layout audit with a thousand entries in every list-heavy view:
    /// rows that scroll below the fold are fine, everything else is not.
    #[test]
    fn a_user_picked_share_survives_a_snapshot() {
        let ctx = egui::Context::default();
        let Ok(app) = test_app(&ctx) else {
            panic!("test app");
        };
        let Some(snapshot) = app.snapshot.clone() else {
            panic!("fixture snapshot");
        };
        let other = snapshot
            .shares
            .iter()
            .find(|share| share.id != snapshot.active_share_id)
            .map(|share| share.id.clone());
        let Some(other) = other else {
            panic!("fixture needs two shares");
        };
        let mut state = super::MainWindowState::new(Some(&snapshot));
        state.selected_share_id = other.clone();
        state.share_dirty = true;
        // A snapshot produced before the user picked another share must not
        // reset the combo.
        state.sync_from(&snapshot);
        assert_eq!(state.selected_share_id, other);
        // A share that no longer exists falls back to the active one.
        state.selected_share_id = "deleted-share".into();
        state.sync_from(&snapshot);
        assert_eq!(state.selected_share_id, snapshot.active_share_id);
    }

    #[test]
    fn stale_snapshots_do_not_overwrite_user_changes() {
        let mut value = 50.0_f32;
        let mut dirty = false;
        // No local change: the snapshot drives the value.
        adopt(&mut value, 30.0, &mut dirty);
        assert_eq!(value, 30.0);
        // The user moved it; a snapshot produced before that is ignored.
        value = 70.0;
        dirty = true;
        adopt(&mut value, 30.0, &mut dirty);
        assert_eq!(value, 70.0);
        assert!(dirty);
        // Once the snapshot catches up, it drives the value again.
        adopt(&mut value, 70.0, &mut dirty);
        assert!(!dirty);
        adopt(&mut value, 40.0, &mut dirty);
        assert_eq!(value, 40.0);
    }

    #[test]
    fn transfers_started_event_fills_the_queue() {
        let ctx = egui::Context::default();
        let Ok((mut app, sink)) = test_app_with_sink(&ctx) else {
            panic!("test app");
        };
        let state = crate::ui::dialogs::sync_results::SyncResultsState::new(&app);
        app.dialogs
            .push(crate::ui::dialogs::Dialog::SyncResults(state));
        app.transfers_request = 1;
        app.transfers_starting = true;
        sink.send(AppEvent::TransfersStarted {
            request_id: 1,
            result: Ok(crate::model::StartedTransfers {
                queue: vec![sample_queue_job(0), sample_queue_job(1)],
                submitted: 1,
            }),
        });
        app.drain_events(&ctx);
        assert!(!app.transfers_starting);
        assert_eq!(app.main.status, "1 transfer(s) queued");
        let Some(crate::ui::dialogs::Dialog::SyncResults(state)) = app.dialogs.first() else {
            panic!("sync results dialog missing");
        };
        assert_eq!(state.queue.len(), 2);
    }

    #[test]
    fn thousand_entries_keep_every_view_usable() -> Result<(), Box<dyn std::error::Error>> {
        let only = std::env::var("CFB_AUDIT_CASE").ok();
        for (variant, zoom, size) in [
            ("light", 1.0_f32, egui::vec2(1180.0, 780.0)),
            ("zoom150", 1.5, egui::vec2(1350.0, 840.0)),
        ] {
            for case in [
                "main-window",
                "download-history",
                "sync-preview",
                "sync-results",
                "accounts",
                "settings-proxy-rules",
            ] {
                if only.as_deref().is_some_and(|only| only != case) {
                    continue;
                }
                let problems = audit_dialog(case, size, zoom, false, None, true)?;
                assert!(
                    problems.is_empty(),
                    "layout problems with 1000 entries in '{case}' [{variant}]:\n{}",
                    problems.join("\n")
                );
            }
        }
        Ok(())
    }

    /// Opens one dialog at `size` and reports widgets that fall outside the
    /// window or their parent, clipped text and misaligned rows. With
    /// `stress` the list-heavy views are filled with a thousand entries and
    /// content scrolled below the fold is allowed.
    fn audit_dialog(
        case: &str,
        size: egui::Vec2,
        zoom: f32,
        dark: bool,
        snapshot: Option<&str>,
        stress: bool,
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        use crate::ui::dialogs::{
            Dialog, accounts, download_history, fog_link, settings, share_editor, sync_preview,
            sync_results,
        };
        let ctx = egui::Context::default();
        let mut app = test_app(&ctx)?;
        let mut clicks: Vec<&str> = Vec::new();
        let mut dialog = match case {
            "settings" => Some(Dialog::Settings(settings::SettingsState::new(&app))),
            "settings-dns" => {
                clicks.push("DNS and proxy");
                Some(Dialog::Settings(settings::SettingsState::new(&app)))
            }
            "settings-advanced" => {
                clicks.push("Advanced");
                Some(Dialog::Settings(settings::SettingsState::new(&app)))
            }
            "settings-proxy-rules" => Some(Dialog::Settings(
                settings::SettingsState::audit_view(&mut app, "proxy-rules")
                    .ok_or("proxy rules view")?,
            )),
            "settings-provider-health" => Some(Dialog::Settings(
                settings::SettingsState::audit_view(&mut app, "provider-health")
                    .ok_or("provider health view")?,
            )),
            "settings-export-backup" => {
                clicks.push("Export backup");
                Some(Dialog::Settings(settings::SettingsState::new(&app)))
            }
            "accounts" => Some(Dialog::Accounts(accounts::AccountsState::new(&app))),
            "accounts-editor-add" => {
                let mut state = accounts::AccountsState::new(&app);
                state.editor = Some(accounts::AccountEditorState::new(None));
                Some(Dialog::Accounts(state))
            }
            "accounts-editor-edit" => {
                let account = app
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.accounts.first().cloned());
                let mut state = accounts::AccountsState::new(&app);
                state.editor = Some(accounts::AccountEditorState::new(account.as_ref()));
                Some(Dialog::Accounts(state))
            }
            "accounts-remove-confirm" => {
                let account = app
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.accounts.first().cloned());
                let mut state = accounts::AccountsState::new(&app);
                state.confirm_remove = account;
                state.confirm_just_opened = true;
                Some(Dialog::Accounts(state))
            }
            "foglink" => Some(Dialog::FogLink(fog_link::FogLinkState::new(&app))),
            "download-history" => Some(Dialog::DownloadHistory(
                download_history::DownloadHistoryState::new(&app),
            )),
            "sync-results" => Some(Dialog::SyncResults(sync_results::SyncResultsState::new(
                &app,
            ))),
            "sync-results-import-confirm" => {
                let mut state = sync_results::SyncResultsState::new(&app);
                state.import_confirm = Some((
                    vec!["/Photos/IMG_2042.jpg".into()],
                    crate::model::CloudImportPreview {
                        provider: "Mega".into(),
                        provider_name: "MEGA".into(),
                        needs_account: false,
                        file_count: 1,
                        total_bytes: 1_500_000,
                        source_revision: 0,
                    },
                ));
                Some(Dialog::SyncResults(state))
            }
            "share-editor-add" => Some(Dialog::ShareEditor(share_editor::ShareEditorState::new(
                None,
            ))),
            "share-editor-edit" => {
                let share = app
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.shares.first().cloned());
                Some(Dialog::ShareEditor(share_editor::ShareEditorState::new(
                    share,
                )))
            }
            "delete-share" => {
                let share = app
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.shares.first().cloned());
                share.map(|share| Dialog::DeleteShare(share_editor::DeleteShareState { share }))
            }
            "sync-preview" => {
                let rows = app
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.comparison.clone())
                    .unwrap_or_default();
                Some(Dialog::SyncPreview(sync_preview::SyncPreviewState::new(
                    &rows,
                )))
            }
            "downloads-finished" => Some(Dialog::DownloadsFinished(
                crate::ui::dialogs::downloads_finished::DownloadsFinishedState::new(
                    "C:\\Downloads".into(),
                    "All downloads are finished.\nFailed: 1".into(),
                ),
            )),
            "main-window" => None,
            "credential-password" => {
                app.credential = Some(crate::ui::dialogs::credential::CredentialState::new(
                    crate::events::CredentialRequest {
                        id: "request-audit".into(),
                        provider: "Allsync".into(),
                        share: "audit share".into(),
                        kind: crate::events::CredentialKindView::Password,
                    },
                ));
                None
            }
            "credential-login" => {
                app.credential = Some(crate::ui::dialogs::credential::CredentialState::new(
                    crate::events::CredentialRequest {
                        id: "request-audit-login".into(),
                        provider: "MEGA".into(),
                        share: "audit share".into(),
                        kind: crate::events::CredentialKindView::Login,
                    },
                ));
                None
            }
            other => return Err(format!("unknown dialog {other}").into()),
        };
        if stress {
            seed_stress_data(&mut dialog);
        }
        if let Some(dialog) = dialog {
            app.dialogs.push(dialog);
        }
        let show_main = case == "main-window";
        let check_text = !show_main;
        let mode = if dark {
            crate::model::ThemeMode::Dark
        } else {
            crate::model::ThemeMode::Light
        };
        let mut harness = eframe_harness_at_scale(size, app, Some(mode), zoom);
        harness.run_steps(5);
        if stress && case == "main-window" {
            // The backend snapshot event replaces any seeded snapshot on the
            // first frames, so inject the thousand nodes into the live state.
            // "Only changed files" would filter them out (they are not in the
            // comparison).
            {
                let state = harness.state_mut();
                state.main.only_changed = false;
                if let Some(snapshot) = state.snapshot.as_mut() {
                    snapshot.cloud_tree = (0..1000).map(sample_file_node).collect();
                }
            }
            if let Some(snapshot) = harness.state().snapshot.clone() {
                harness.state_mut().main.reload_trees(&snapshot);
            }
            harness.run_steps(2);
            // The tree is virtualized, so the dump alone cannot prove the
            // thousand nodes arrived; check the model behind it.
            assert_eq!(
                harness.state().main.cloud_tree.row_count(),
                1000,
                "stress tree did not load"
            );
        }
        if !clicks.is_empty() {
            for label in clicks {
                harness.get_by_label(label).click();
                harness.run_steps(4);
            }
        }
        if let Some(name) = snapshot {
            // Simulated data for the annotation screenshots: a transfer queue
            // with a hundred entries shows what the table looks like full.
            if case == "sync-results"
                && let Some(crate::ui::dialogs::Dialog::SyncResults(state)) =
                    harness.state_mut().dialogs.first_mut()
            {
                state.queue = (0..100).map(sample_queue_job).collect();
                harness.run_steps(2);
            }
            harness.snapshot(name);
            // Each harness owns one SnapshotResults; handle it before the
            // harness is dropped so pending results never pile up.
            let errors = harness.take_snapshot_results().into_inner();
            assert!(errors.is_empty(), "{errors:?}");
        }
        // egui_kittest sizes the window in points and zoom only scales the
        // rendered coordinates, so the reported widget bounds are
        // `size * zoom` large.
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size * zoom);
        // At the minimum window size dialog bodies scroll, so content below
        // the window is expected; there we still require the visible chrome
        // (footer buttons) to fit and audit everything inside the window. The
        // stress run always expects scrolling: a thousand entries never fit.
        let strict_window = !stress && ((size.y >= 625.0 && zoom == 1.0) || case == "main-window");
        let mut problems = Vec::new();
        for node in harness.get_all_by_label_contains("") {
            let accesskit = node.accesskit_node();
            // Checkboxes carry the row name next to the box; their 13px box
            // is not where the text is drawn.
            if accesskit.role() == egui::accesskit::Role::CheckBox || !accesskit.has_bounds() {
                continue;
            }
            let label = accesskit.label().unwrap_or_default();
            let rect = node.rect();
            if std::env::var("CFB_AUDIT_DUMP").is_ok() {
                eprintln!(
                    "dump {case}: [{label}] {rect:?} role={:?}",
                    accesskit.role()
                );
            }
            if !window.expand(0.5).contains_rect(rect) {
                if !strict_window {
                    let horizontally_inside =
                        rect.left() >= window.left() - 0.5 && rect.right() <= window.right() + 0.5;
                    // Content scrolled below the fold is expected at small
                    // sizes; horizontal or top overflow never is.
                    let below_the_fold = rect.top() >= window.center().y
                        && rect.bottom() > window.bottom()
                        && horizontally_inside;
                    if below_the_fold {
                        continue;
                    }
                }
                problems.push(format!("outside window: [{label}] {rect:?}"));
                continue;
            }
            if let Some(parent) = node.parent() {
                let parent_accesskit = parent.accesskit_node();
                if parent_accesskit.has_bounds() {
                    let parent_rect = parent.rect();
                    if parent_rect.is_positive() && !parent_rect.expand(1.0).contains_rect(rect) {
                        problems.push(format!(
                            "outside parent: [{label}] {rect:?} not in {parent_rect:?}"
                        ));
                    }
                }
            }
            if !check_text || label.is_empty() {
                continue;
            }
            // The close button paints an X; "Close" is only its accessible
            // name, not drawn text. The same holds for any icon-sized control
            // (tree expanders, the pane splitter): its label is a name for
            // assistive tech, not painted into the box.
            if rect.width() <= 28.0
                && matches!(
                    accesskit.role(),
                    egui::accesskit::Role::Button | egui::accesskit::Role::Unknown
                )
            {
                continue;
            }
            let text = harness.ctx.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(
                        label.clone(),
                        egui::FontId::proportional(13.0),
                        egui::Color32::BLACK,
                    )
                    .size()
            });
            if text.x > rect.width() + 4.0 {
                problems.push(format!(
                    "clipped text: [{label}] text {:.0}px > box {:.0}px",
                    text.x,
                    rect.width()
                ));
            }
            if text.y > rect.height() + 4.0 {
                problems.push(format!(
                    "clipped height: [{label}] text {:.0}px > box {:.0}px",
                    text.y,
                    rect.height()
                ));
            }
            // Side-by-side siblings in one row should share a vertical center.
            if let Some(parent) = node.parent() {
                let my_id = accesskit.id();
                for sibling in parent.children() {
                    let sibling_accesskit = sibling.accesskit_node();
                    if !sibling_accesskit.has_bounds()
                        || sibling_accesskit.id() <= my_id
                        || sibling_accesskit.role() == egui::accesskit::Role::CheckBox
                    {
                        continue;
                    }
                    let other = sibling.rect();
                    let vertical_overlap =
                        (rect.max.y.min(other.max.y) - rect.min.y.max(other.min.y)).max(0.0);
                    let smaller = rect.height().min(other.height());
                    let side_by_side = rect.max.x <= other.min.x || other.max.x <= rect.min.x;
                    let center_delta = (rect.center().y - other.center().y).abs();
                    if side_by_side
                        && smaller > 0.0
                        && vertical_overlap / smaller > 0.5
                        && center_delta > 2.5
                    {
                        problems.push(format!(
                            "misaligned: [{}] and [{}] centers differ by {center_delta:.1}px",
                            label,
                            sibling_accesskit.label().unwrap_or_default()
                        ));
                    }
                }
            }
        }
        // A partially visible row at the bottom of a scrolling table is
        // legitimate and reported with its full rect; the stress run audits
        // the data tables' own geometry instead of the fixed chrome.
        if !strict_window && !stress {
            // The modal chrome must still fit even when the body scrolls.
            for label in [
                "Done", "Cancel", "Close", "Continue", "Save", "Export", "Open", "Yes", "No",
            ] {
                for node in harness.query_all_by_label(label) {
                    if node.accesskit_node().role() != egui::accesskit::Role::Button {
                        continue;
                    }
                    let rect = node.rect();
                    if !window.contains_rect(rect) {
                        problems.push(format!("footer button outside window: [{label}] {rect:?}"));
                    }
                }
            }
        }
        Ok(problems)
    }

    #[test]
    fn close_button_dismisses_a_dialog() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let mut app = test_app(&ctx)?;
        app.dialogs.push(crate::ui::dialogs::Dialog::ShareEditor(
            crate::ui::dialogs::share_editor::ShareEditorState::new(None),
        ));
        let mut harness = harness(app);
        harness.run_steps(4);
        harness.get_by_label("Close").click();
        harness.run_steps(4);
        assert!(harness.state().dialogs.is_empty());
        Ok(())
    }

    #[test]
    fn close_button_dismisses_the_credential_prompt() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let (app, sink) = test_app_with_sink(&ctx)?;
        let mut harness = harness(app);
        harness.run_steps(3);
        sink.send(AppEvent::CredentialRequest(CredentialRequest {
            id: "request-close".into(),
            provider: "Allsync".into(),
            share: "share".into(),
            kind: CredentialKindView::Password,
        }));
        harness.run_steps(3);
        assert!(harness.state().credential.is_some());
        harness.get_by_label("Close").click();
        harness.run_steps(3);
        assert!(harness.state().credential.is_none());
        Ok(())
    }

    #[test]
    fn share_failure_guidance_names_the_shares_without_echoing_the_link() {
        let link = "https://example.invalid/share?token=private-query#private-fragment";
        let guidance = describe_share_load_failure(
            "Expired archive",
            &format!("expired: {link}"),
            Some("Photos"),
        );
        assert!(guidance.contains("Expired archive"));
        assert!(guidance.contains("share \"Photos\" remains active"));
        assert!(guidance.contains("Choose Fix link"));
        assert!(!guidance.contains("private-query"));
        assert!(!guidance.contains("private-fragment"));
    }

    #[test]
    fn share_failure_guidance_classifies_common_errors() {
        assert!(describe_share_load_failure("A", "request timed out", None).contains("timed out"));
        assert!(
            describe_share_load_failure("A", "403 forbidden", None).contains("Access was denied")
        );
        assert!(describe_share_load_failure("A", "invalid key", None).contains("invalid"));
    }

    #[test]
    fn add_link_dialog_opens_and_cancels() -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let mut harness = harness(test_app(&ctx)?);
        harness.run_steps(4);
        let add = harness.get_by_label("Add");
        add.click();
        harness.run_steps(4);
        assert!(!harness.state().dialogs.is_empty());
        harness.get_by_label("Cancel").click();
        harness.run_steps(4);
        assert!(harness.state().dialogs.is_empty());
        Ok(())
    }

    #[test]
    fn accounts_dialog_opens_and_add_account_shows_editor() -> Result<(), Box<dyn std::error::Error>>
    {
        let ctx = egui::Context::default();
        let mut harness = harness(test_app(&ctx)?);
        harness.run_steps(4);
        harness.get_by_label_contains("Accounts").click();
        harness.run_steps(4);
        assert!(matches!(
            harness.state().dialogs.first(),
            Some(crate::ui::dialogs::Dialog::Accounts(_))
        ));
        harness.get_by_label("Add account").click();
        harness.run_steps(4);
        let editor_open = match harness.state().dialogs.first() {
            Some(crate::ui::dialogs::Dialog::Accounts(state)) => state.editor.is_some(),
            _ => false,
        };
        assert!(editor_open);
        harness.get_by_label("Save & connect");
        harness.get_by_label("MEGA password");
        Ok(())
    }

    #[test]
    fn credential_request_opens_a_prompt_and_can_be_cancelled()
    -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let (app, sink) = test_app_with_sink(&ctx)?;
        let mut harness = harness(app);
        harness.run_steps(4);
        sink.send(AppEvent::CredentialRequest(CredentialRequest {
            id: "request-1".into(),
            provider: "Allsync".into(),
            share: "share".into(),
            kind: CredentialKindView::Password,
        }));
        harness.run_steps(4);
        assert!(harness.state().credential.is_some());
        harness.get_by_label("OK").click();
        harness.run_steps(4);
        harness.get_by_label("Enter the share password.");
        harness.get_by_label("Cancel").click();
        harness.run_steps(4);
        assert!(harness.state().credential.is_none());
        Ok(())
    }

    #[test]
    fn broker_cancellation_dismisses_the_prompt_without_an_answer()
    -> Result<(), Box<dyn std::error::Error>> {
        let ctx = egui::Context::default();
        let (app, sink) = test_app_with_sink(&ctx)?;
        let mut harness = harness(app);
        harness.run_steps(4);
        sink.send(AppEvent::CredentialRequest(CredentialRequest {
            id: "request-old".into(),
            provider: "AllSync / Qloud".into(),
            share: "old-share".into(),
            kind: CredentialKindView::Password,
        }));
        harness.run_steps(4);
        assert!(harness.state().credential.is_some());
        sink.send(AppEvent::CredentialRequestCancelled {
            id: "request-old".into(),
        });
        harness.run_steps(4);
        assert!(harness.state().credential.is_none());
        Ok(())
    }
}
