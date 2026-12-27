//! `SyncFilesForm` ("Sync results"): files to transfer, transfer actions and
//! the transfer queue with progress, speed and ETA per job.

use eframe::egui::{self, Align, Layout, RichText, TextEdit};

use crate::{
    app::App,
    backend::DownloadProgressEvent,
    format::{format_count, format_eta, format_size, format_speed, progress_percent},
    model::{
        CloudImportPreview, ComparisonRow, DownloadJobStatus, FileNode, NodeKind, SyncPlanAction,
        TransferAction, TransferJob,
    },
    ui::dialogs::Dialog,
    widgets::file_tree::{FileTree, FileTreeOptions, TreeMenu},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferJobAction {
    pub action: TransferAction,
    pub label: &'static str,
}

/// The control actions a queue row validly offers for its status. Finished
/// rows have no live control left; recovery goes through download history.
pub fn transfer_job_actions(status: DownloadJobStatus) -> Vec<TransferJobAction> {
    match status {
        DownloadJobStatus::Queued | DownloadJobStatus::Downloading => vec![
            TransferJobAction {
                action: TransferAction::Pause,
                label: "Pause",
            },
            TransferJobAction {
                action: TransferAction::Cancel,
                label: "Cancel",
            },
        ],
        DownloadJobStatus::Paused => vec![
            TransferJobAction {
                action: TransferAction::Resume,
                label: "Resume",
            },
            TransferJobAction {
                action: TransferAction::Cancel,
                label: "Cancel",
            },
        ],
        _ => Vec::new(),
    }
}

/// Ids bulk-pause may act on: only queued/downloading jobs.
pub fn pausable_job_ids(jobs: &[TransferJob]) -> Vec<String> {
    jobs.iter()
        .filter(|job| {
            matches!(
                job.status,
                DownloadJobStatus::Downloading | DownloadJobStatus::Queued
            )
        })
        .map(|job| job.id.clone())
        .collect()
}

fn transfer_tree(rows: &[ComparisonRow]) -> Vec<FileNode> {
    use std::collections::HashMap;

    // Assembly by index keeps this linear: a folder path resolves through the
    // map instead of rescanning the growing tree for every row (quadratic with
    // a few thousand files).
    enum Entry {
        Folder {
            node: FileNode,
            children: Vec<usize>,
        },
        File(FileNode),
    }

    fn folder_node(path: &str) -> FileNode {
        let name = path
            .rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or(path);
        FileNode {
            id: format!("folder:{path}"),
            name: name.into(),
            kind: NodeKind::Folder,
            created_utc: String::new(),
            modified_utc: String::new(),
            size_bytes: 0,
            check_state: Some(crate::model::CheckState::Checked),
            children: Vec::new(),
        }
    }

    fn ensure_folder(
        path: &str,
        entries: &mut Vec<Option<Entry>>,
        folder_index: &mut HashMap<String, usize>,
        roots: &mut Vec<usize>,
    ) -> usize {
        if let Some(index) = folder_index.get(path) {
            return *index;
        }
        let index = entries.len();
        entries.push(Some(Entry::Folder {
            node: folder_node(path),
            children: Vec::new(),
        }));
        folder_index.insert(path.to_owned(), index);
        let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if segments.len() <= 1 {
            roots.push(index);
        } else {
            let parent_path = format!("/{}", segments[..segments.len() - 1].join("/"));
            let parent = ensure_folder(&parent_path, entries, folder_index, roots);
            if let Some(Some(Entry::Folder { children, .. })) = entries.get_mut(parent) {
                children.push(index);
            }
        }
        index
    }

    fn build(index: usize, entries: &mut Vec<Option<Entry>>) -> Option<FileNode> {
        match entries.get_mut(index)?.take()? {
            Entry::Folder { mut node, children } => {
                for child in children {
                    if let Some(child) = build(child, entries) {
                        node.children.push(child);
                    }
                }
                Some(node)
            }
            Entry::File(file) => Some(file),
        }
    }

    let mut entries: Vec<Option<Entry>> = Vec::new();
    let mut folder_index: HashMap<String, usize> = HashMap::new();
    let mut roots: Vec<usize> = Vec::new();
    for row in rows {
        if row.action == SyncPlanAction::Skip {
            continue;
        }
        let slash = row.cloud_path.rfind('/').unwrap_or(0);
        let dir = if slash > 0 {
            &row.cloud_path[..slash]
        } else {
            "/"
        };
        let file = FileNode {
            id: row.id.clone(),
            // The backend only honours a renamed target for Rename rows.
            name: if row.action == SyncPlanAction::Rename {
                if row.target_name.is_empty() {
                    row.file_name.clone()
                } else {
                    row.target_name.clone()
                }
            } else {
                row.file_name.clone()
            },
            kind: NodeKind::File,
            created_utc: row.created_utc.clone(),
            modified_utc: row.modified_utc.clone(),
            size_bytes: row.size_bytes,
            check_state: Some(crate::model::CheckState::Checked),
            children: Vec::new(),
        };
        let file_index = entries.len();
        entries.push(Some(Entry::File(file)));
        if dir == "/" {
            roots.push(file_index);
        } else {
            let folder = ensure_folder(dir, &mut entries, &mut folder_index, &mut roots);
            if let Some(Some(Entry::Folder { children, .. })) = entries.get_mut(folder) {
                children.push(file_index);
            }
        }
    }
    roots
        .into_iter()
        .filter_map(|index| build(index, &mut entries))
        .collect()
}

pub(crate) fn status_from(event: &str) -> Option<DownloadJobStatus> {
    match event {
        "Queued" => Some(DownloadJobStatus::Queued),
        "Downloading" => Some(DownloadJobStatus::Downloading),
        "Paused" => Some(DownloadJobStatus::Paused),
        "Completed" => Some(DownloadJobStatus::Completed),
        "Skipped" => Some(DownloadJobStatus::Skipped),
        "Failed" => Some(DownloadJobStatus::Failed),
        _ => None,
    }
}

pub struct SyncResultsState {
    /// Distinguishes stacked instances of this dialog (they share one id
    /// otherwise, and a click would reach both).
    pub instance_id: u64,
    pub queue: Vec<TransferJob>,
    pub tree: FileTree,
    pub filter: String,
    pub flat: bool,
    pub route_id: String,
    pub progress_label: String,
    pub import_confirm: Option<(Vec<String>, CloudImportPreview)>,
    /// Why the queue could not be loaded, instead of pretending it is empty.
    pub queue_error: Option<String>,
}

impl SyncResultsState {
    pub fn new(app: &App) -> Self {
        let rows = app
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.comparison.clone())
            .unwrap_or_default();
        let (queue, queue_error) = match &app.service {
            Ok(service) => match service.list_queue() {
                Ok(queue) => (queue, None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            },
            Err(error) => (Vec::new(), Some(error.clone())),
        };
        let route_id = app
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.settings.preferred_debrid_route_id.clone())
            .unwrap_or_default();
        let mut tree = FileTree::new(true);
        tree.set_data(&transfer_tree(&rows), false, false);
        let mut state = Self {
            instance_id: crate::ui::dialogs::next_dialog_instance(),
            queue,
            tree,
            filter: String::new(),
            flat: false,
            route_id,
            progress_label: "No transfer started yet".into(),
            import_confirm: None,
            queue_error,
        };
        state.update_progress_label();
        state
    }

    /// True when the queue has rows and every row finished without a failure.
    pub fn summary(&self) -> String {
        if self.queue.is_empty() {
            return "No files queued yet. Choose Download selected files to start.".into();
        }
        let active = self
            .queue
            .iter()
            .filter(|job| {
                matches!(
                    job.status,
                    DownloadJobStatus::Downloading | DownloadJobStatus::Queued
                )
            })
            .count();
        let total = self
            .queue
            .iter()
            .map(|job| job.total_bytes)
            .fold(0_u64, u64::saturating_add);
        let done = self
            .queue
            .iter()
            .map(|job| job.bytes_downloaded)
            .fold(0_u64, u64::saturating_add);
        format!(
            "{} job(s), {active} active — {} of {} transferred",
            self.queue.len(),
            summary_size(done),
            summary_size(total)
        )
    }

    pub fn update_progress_label(&mut self) {
        match self
            .queue
            .iter()
            .find(|job| job.status == DownloadJobStatus::Downloading)
        {
            Some(job) => {
                self.progress_label = format!(
                    "{} — {}, ETA {}",
                    job.file_name,
                    format_speed(job.bytes_per_second),
                    format_eta(job.eta_seconds)
                );
            }
            None => {
                // Never leave the last job's progress line frozen on screen.
                self.progress_label = if self.queue.is_empty() {
                    "No transfer started yet".into()
                } else if self
                    .queue
                    .iter()
                    .any(|job| job.status == DownloadJobStatus::Paused)
                {
                    "Downloads paused".into()
                } else if self
                    .queue
                    .iter()
                    .any(|job| job.status == DownloadJobStatus::Queued)
                {
                    "Waiting to start".into()
                } else {
                    "All transfers finished".into()
                };
            }
        }
    }

    /// Applies one coalesced progress event from the download manager.
    pub fn apply_progress(&mut self, event: &DownloadProgressEvent) {
        if let Some(job) = self.queue.iter_mut().find(|job| job.id == event.job_id) {
            if let Some(status) = status_from(&event.status) {
                job.status = status;
            }
            job.bytes_downloaded = event.bytes_transferred;
            if let Some(total) = event.total_bytes {
                job.total_bytes = total;
            }
            job.bytes_per_second = event.bytes_per_second;
            job.eta_seconds = event.eta_seconds.unwrap_or(0);
            // A plain progress event carries no error; only clear a stored one
            // when the job is active or succeeded (the backend does the same),
            // so a failed job keeps its message.
            if !event.error.is_empty() {
                job.error.clone_from(&event.error);
            } else if matches!(
                job.status,
                DownloadJobStatus::Queued
                    | DownloadJobStatus::Downloading
                    | DownloadJobStatus::Completed
            ) {
                job.error.clear();
            }
        }
        self.update_progress_label();
    }
}

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut SyncResultsState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let p = app.palette();
    let width = (ctx.available_rect().width() - 80.0).min(1180.0);
    let mut keep = true;
    let mut confirm = state.import_confirm.take();
    let modal =
        egui::Modal::new(egui::Id::new(("sync-results", state.instance_id))).show(ctx, |ui| {
            ui.set_width(width);
            // Never grow past the window: the queue table below takes only what
            // is left after the workspace, so its rows can never be clipped by
            // the window edge.
            ui.set_max_height((ctx.available_rect().height() - 24.0).max(240.0));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Sync results")
                        .size(16.0)
                        .strong()
                        .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::ui::dialogs::close_button(ui, &p) {
                        keep = false;
                    }
                    if ui.add(crate::ui::subtle_button("Settings", &p)).clicked() {
                        opened.push(Dialog::Settings(
                            crate::ui::dialogs::settings::SettingsState::new(app),
                        ));
                    }
                });
            });
            ui.separator();

            // The dialog sizes to its content: the tree column grows with the
            // loaded rows, and the action column needs a floor to fit its buttons.
            let workspace_height = (state.tree.preferred_height(ui) + 8.0)
                .clamp(160.0, 440.0)
                .max(280.0);
            let left_width = width * 0.55;
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(left_width, workspace_height),
                    Layout::top_down(Align::Min),
                    |ui| files_panel(ui, state, &p),
                );
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), workspace_height),
                    Layout::top_down(Align::Min),
                    |ui| actions_panel(ui, app, state, opened),
                );
            });
            ui.separator();
            queue_panel(ui, app, state, &p);
        });
    if modal.should_close() {
        keep = false;
    }
    // The confirmation is drawn one frame after it opens, so the click that
    // opened it cannot also press one of its buttons.
    let opened_confirm = state.import_confirm.take();
    if let Some((paths, preview)) = confirm.clone() {
        let mb = (preview.total_bytes as f64 / 10_000.0).round() / 100.0;
        let modal = egui::Modal::new(egui::Id::new(("import-confirm", state.instance_id))).show(
            ctx,
            |ui| {
                ui.set_width(420.0);
                crate::ui::dialogs::right_aligned_row(ui, |ui| {
                    if crate::ui::dialogs::close_button(ui, &p) {
                        confirm = None;
                    }
                });
                ui.label(format!(
                    "{} new files found. Size: {mb} MB. Download?",
                    preview.file_count
                ));
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(!app.cloud_importing, crate::ui::primary_button("Yes", &p))
                        .clicked()
                    {
                        // Network uploads must not run inside the frame; the result
                        // arrives as AppEvent::CloudImportReady.
                        match &app.service {
                            Ok(service) => {
                                let token = app.cloud_import_request + 1;
                                service.spawn_import_to_cloud_storage(
                                    paths.clone(),
                                    preview.source_revision,
                                    token,
                                );
                                app.cloud_import_request = token;
                                app.cloud_importing = true;
                            }
                            Err(error) => app.toast(error.clone(), true),
                        }
                        confirm = None;
                    }
                    if ui.add(crate::ui::subtle_button("No", &p)).clicked() {
                        confirm = None;
                    }
                });
            },
        );
        if modal.should_close() {
            confirm = None;
        }
    }
    state.import_confirm = confirm.or(opened_confirm);
    keep
}

/// `format_size` renders zero as an empty tree cell; inside a sentence that
/// would read "of  transferred", so the summary spells zero out.
fn summary_size(bytes: u64) -> String {
    let text = format_size(bytes);
    if text.is_empty() {
        "0 B".to_owned()
    } else {
        text
    }
}

fn files_panel(ui: &mut egui::Ui, state: &mut SyncResultsState, p: &crate::theme::Palette) {
    ui.label(
        RichText::new("Files to transfer")
            .size(14.0)
            .strong()
            .color(p.text),
    );
    let filter = ui.add_sized(
        [ui.available_width(), 24.0],
        TextEdit::singleline(&mut state.filter).hint_text("Filter files by name"),
    );
    if filter.changed() {
        state.tree.set_options(FileTreeOptions {
            filter: state.filter.trim().to_lowercase(),
            flat: state.flat,
            ..FileTreeOptions::default()
        });
    }
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0_f32, p.frame_border))
        .show(ui, |ui| {
            let height = (ui.available_height() - 4.0).max(120.0);
            ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                let _ = state.tree.show(ui, p, TreeMenu::Cloud);
            });
        });
}

fn actions_panel(
    ui: &mut egui::Ui,
    app: &mut App,
    state: &mut SyncResultsState,
    opened: &mut Vec<Dialog>,
) {
    let p = app.palette();
    ui.label(
        RichText::new("Transfer actions")
            .size(14.0)
            .strong()
            .color(p.text),
    );
    ui.label(RichText::new(state.summary()).color(p.muted));
    if ui.checkbox(&mut state.flat, "Flat file list").changed() {
        state.tree.set_options(FileTreeOptions {
            filter: state.filter.trim().to_lowercase(),
            flat: state.flat,
            ..FileTreeOptions::default()
        });
    }
    ui.add_space(4.0);
    ui.label(RichText::new("Download route").strong().color(p.text));
    let routes = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.routes.clone())
        .unwrap_or_default();
    egui::ComboBox::from_id_salt("results-route")
        .width(ui.available_width())
        .selected_text(
            routes
                .iter()
                .find(|route| route.id == state.route_id)
                .map(|route| route.name.clone())
                .unwrap_or_else(|| "Automatic".into()),
        )
        .show_ui(ui, |ui| {
            for route in &routes {
                ui.selectable_value(&mut state.route_id, route.id.clone(), &route.name);
            }
        });
    ui.add_space(4.0);
    if ui
        .add_sized(
            [ui.available_width(), 26.0],
            crate::ui::subtle_button("Export JDownloader links", &p),
        )
        .clicked()
    {
        match &app.service {
            Ok(service) => match service.export_jdownloader() {
                Ok(path) => app.toast(format!("JDownloader archive saved: {path}"), false),
                Err(error) => app.toast(error.to_string(), true),
            },
            Err(error) => app.toast(error.clone(), true),
        }
    }
    let importing = app.cloud_importing;
    let import_cloud = ui
        .add_enabled_ui(!importing, |ui| {
            ui.add_sized(
                [ui.available_width(), 26.0],
                crate::ui::subtle_button("Import to cloud storage", &p),
            )
        })
        .inner;
    if import_cloud.clicked() {
        import_to_cloud(app, state, opened);
    }
    let starting = app.transfers_starting;
    let start = ui
        .add_enabled_ui(!starting, |ui| {
            ui.add_sized(
                [ui.available_width(), 26.0],
                crate::ui::primary_button("Download selected files", &p),
            )
        })
        .inner;
    if start.clicked() {
        start_transfers(app, state);
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Transfer progress").strong().color(p.text));
    ui.label(RichText::new(&state.progress_label).color(p.muted));
    for job in state.queue.iter().take(4) {
        let percent = progress_percent(job.bytes_downloaded, job.total_bytes);
        ui.label(
            RichText::new(format!(
                "{} — {:.1}% · {} · ETA {} ({:?})",
                job.file_name,
                percent,
                format_speed(job.bytes_per_second),
                format_eta(job.eta_seconds),
                job.status
            ))
            .size(11.5)
            .color(p.muted),
        );
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 8.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 2.0, p.surface_raised);
        let mut fill = rect;
        fill.set_width(rect.width() * (percent as f32 / 100.0));
        ui.painter().rect_filled(fill, 2.0, p.accent);
    }
    // Nothing to pause when no job is queued or downloading.
    let pausable = !pausable_job_ids(&state.queue).is_empty();
    let pause = ui
        .add_enabled_ui(pausable, |ui| {
            ui.add_sized(
                [ui.available_width(), 26.0],
                egui::Button::new(RichText::new("Pause downloads").color(p.danger))
                    .fill(p.surface_raised)
                    .stroke(egui::Stroke::new(1.0_f32, p.danger)),
            )
        })
        .inner;
    if pause.clicked() {
        pause_all(app, state);
    }
}

fn import_to_cloud(app: &mut App, state: &mut SyncResultsState, opened: &mut Vec<Dialog>) {
    if app.cloud_importing {
        return;
    }
    let rows = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.comparison.clone())
        .unwrap_or_default();
    let path_by_id: std::collections::HashMap<&str, &str> = rows
        .iter()
        .map(|row| (row.id.as_str(), row.cloud_path.as_str()))
        .collect();
    let paths: Vec<String> = state
        .tree
        .checked_file_paths()
        .iter()
        .filter_map(|id| path_by_id.get(id.as_str()).map(|path| (*path).to_owned()))
        .collect();
    if paths.is_empty() {
        app.toast("No files checked!", true);
        return;
    }
    let preview = match &app.service {
        Ok(service) => service.cloud_import_preview(&paths),
        Err(error) => Err(crate::error::AppError::Validation(error.clone())),
    };
    match preview {
        Ok(preview) => {
            if preview.provider == "None" || preview.needs_account {
                let _ = opened;
                app.toast("Sign in to an account first.", true);
                return;
            }
            state.import_confirm = Some((paths, preview));
        }
        Err(error) => app.toast(error.to_string(), true),
    }
}

fn selected_cloud_paths(checked: &[String], rows: &[ComparisonRow]) -> Vec<String> {
    let checked: std::collections::HashSet<&str> = checked.iter().map(String::as_str).collect();
    rows.iter()
        .filter(|row| checked.contains(row.id.as_str()))
        .map(|row| row.cloud_path.clone())
        .collect()
}

fn start_transfers(app: &mut App, state: &mut SyncResultsState) {
    let Some(snapshot) = &mut app.snapshot else {
        return;
    };
    let selected = selected_cloud_paths(&state.tree.checked_file_paths(), &snapshot.comparison);
    if selected.is_empty() {
        app.toast("No files checked!", true);
        return;
    }
    let mut settings = snapshot.settings.clone();
    settings
        .preferred_debrid_route_id
        .clone_from(&state.route_id);
    let service = match &app.service {
        Ok(service) => service,
        Err(error) => {
            app.toast(error.clone(), true);
            return;
        }
    };
    match service.save_settings(settings) {
        Ok(saved) => {
            snapshot.settings = saved;
            // Resolving MEGA links is network work: run it in the background
            // and let AppEvent::TransfersStarted update the queue.
            let token = app.transfers_request + 1;
            app.transfers_request = token;
            app.transfers_starting = true;
            service.spawn_start_transfers(selected, token);
            state.progress_label = "Starting transfers…".into();
        }
        Err(error) => app.toast(error.to_string(), true),
    }
}

fn pause_all(app: &mut App, state: &mut SyncResultsState) {
    let ids = pausable_job_ids(&state.queue);
    if ids.is_empty() {
        return;
    }
    let mut paused = 0;
    let mut first_error = None;
    for id in ids {
        match &app.service {
            Ok(service) => match service.control_transfer(&id, TransferAction::Pause) {
                Ok(queue) => {
                    paused += 1;
                    state.queue = queue;
                }
                Err(error) => {
                    first_error.get_or_insert_with(|| error.to_string());
                }
            },
            Err(error) => {
                first_error.get_or_insert_with(|| error.clone());
            }
        }
    }
    if let Some(error) = first_error {
        app.toast(error, true);
    }
    if paused > 0 {
        state.progress_label = "Downloads paused".into();
    }
}

/// Excel-like cell border: the right and bottom grid lines of the cell.
fn excel_border(ui: &egui::Ui) {
    let rect = ui.max_rect();
    let stroke = egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color);
    let painter = ui.painter();
    painter.line_segment(
        [
            egui::pos2(rect.right() - 0.5, rect.top()),
            egui::pos2(rect.right() - 0.5, rect.bottom()),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.bottom() - 0.5),
            egui::pos2(rect.right(), rect.bottom() - 0.5),
        ],
        stroke,
    );
}

fn queue_panel(
    ui: &mut egui::Ui,
    app: &mut App,
    state: &mut SyncResultsState,
    p: &crate::theme::Palette,
) {
    ui.label(
        RichText::new("Transfer queue")
            .size(14.0)
            .strong()
            .color(p.text),
    );
    if state.queue.is_empty()
        && let Some(error) = &state.queue_error
    {
        ui.label(RichText::new(error).color(p.danger));
    }
    // The modal caps its own height; the queue scrolls inside what remains,
    // leaving a margin so the last row never touches the window edge.
    let max_height = (ui.available_height() - 22.0).max(80.0);
    let mut control: Option<(String, TransferAction)> = None;
    // The queue is persistent and unbounded; a virtualized table keeps the
    // dialog responsive when thousands of jobs are listed.
    egui_extras::TableBuilder::new(ui)
        .striped(true)
        .auto_shrink([false, true])
        .max_scroll_height(max_height)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(egui_extras::Column::remainder().at_least(140.0))
        .column(egui_extras::Column::exact(84.0))
        .column(egui_extras::Column::exact(170.0))
        .column(egui_extras::Column::exact(70.0))
        .column(egui_extras::Column::exact(64.0))
        .column(egui_extras::Column::exact(90.0))
        .column(egui_extras::Column::exact(64.0))
        .column(egui_extras::Column::remainder().at_least(90.0))
        .header(22.0, |mut header| {
            for label in [
                "File", "Status", "Progress", "Speed", "ETA", "Route", "Segments", "",
            ] {
                header.col(|ui| {
                    excel_border(ui);
                    ui.label(RichText::new(label).strong().color(p.text));
                });
            }
        })
        .body(|body| {
            body.rows(38.0, state.queue.len(), |mut row_ui| {
                let index = row_ui.index();
                let job = &state.queue[index];
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.add(
                        egui::Label::new(&job.file_name)
                            .truncate()
                            .selectable(false),
                    );
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.label(format!("{:?}", job.status));
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    let percent = progress_percent(job.bytes_downloaded, job.total_bytes);
                    ui.vertical(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(150.0, 12.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 2.0, p.surface_raised);
                        let mut fill = rect;
                        fill.set_width(rect.width() * (percent as f32 / 100.0));
                        ui.painter().rect_filled(fill, 2.0, p.accent);
                        ui.label(
                            RichText::new(format!(
                                "{percent:.1}% ({} / {})",
                                format_count(job.bytes_downloaded),
                                format_count(job.total_bytes)
                            ))
                            .size(11.0)
                            .color(p.muted),
                        );
                    });
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.label(format_speed(job.bytes_per_second));
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.label(format_eta(job.eta_seconds));
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.add(
                        egui::Label::new(&job.route_name)
                            .truncate()
                            .selectable(false),
                    );
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.label(job.segments.to_string());
                });
                row_ui.col(|ui| {
                    excel_border(ui);
                    ui.horizontal(|ui| {
                        for action in transfer_job_actions(job.status) {
                            if ui.button(action.label).clicked() {
                                control = Some((job.id.clone(), action.action));
                            }
                        }
                    });
                });
            });
        });
    if let Some((id, action)) = control {
        match &app.service {
            Ok(service) => match service.control_transfer(&id, action) {
                Ok(queue) => {
                    state.queue = queue;
                    state.queue_error = None;
                    if action == TransferAction::Cancel {
                        app.note_transfer_cancelled(&id);
                    }
                }
                Err(error) => app.toast(error.to_string(), true),
            },
            Err(error) => app.toast(error.clone(), true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        pausable_job_ids, selected_cloud_paths, summary_size, transfer_job_actions, transfer_tree,
    };
    use crate::model::{DownloadJobStatus, TransferAction, TransferJob};

    #[test]
    fn transfer_summary_handles_large_combined_sizes() {
        let job = TransferJob {
            id: "a".into(),
            file_name: "large.bin".into(),
            cloud_path: "/large.bin".into(),
            save_path: String::new(),
            status: DownloadJobStatus::Completed,
            bytes_downloaded: u64::MAX / 2 + 1,
            total_bytes: u64::MAX / 2 + 1,
            bytes_per_second: 0,
            eta_seconds: 0,
            route_id: String::new(),
            route_name: String::new(),
            segments: 0,
            error: String::new(),
        };
        let state = super::SyncResultsState {
            instance_id: 0,
            queue: vec![
                job.clone(),
                TransferJob {
                    id: "b".into(),
                    ..job
                },
            ],
            tree: crate::widgets::file_tree::FileTree::new(true),
            filter: String::new(),
            flat: false,
            route_id: String::new(),
            progress_label: String::new(),
            import_confirm: None,
            queue_error: None,
        };
        let maximum = summary_size(u64::MAX);
        assert!(
            state
                .summary()
                .contains(&format!("{maximum} of {maximum} transferred"))
        );
    }

    #[test]
    fn summary_sizes_spell_out_zero_instead_of_leaving_a_gap() {
        assert_eq!(summary_size(0), "0 B");
        assert_eq!(summary_size(1536), "1.50 KiB");
    }

    #[test]
    fn selected_transfer_paths_follow_the_tree_checks() {
        use crate::model::{ComparisonRow, SyncDifference, SyncPlanAction};
        let row = |id: &str, path: &str| ComparisonRow {
            id: id.into(),
            file_name: format!("{id}.jpg"),
            cloud_path: path.into(),
            target_name: String::new(),
            action: SyncPlanAction::Download,
            difference: SyncDifference::Missing,
            reason: String::new(),
            size_bytes: 1,
            created_utc: String::new(),
            modified_utc: String::new(),
        };
        let rows = vec![row("a", "/A/a.jpg"), row("b", "/B/b.jpg")];

        assert_eq!(selected_cloud_paths(&["b".to_owned()], &rows), ["/B/b.jpg"]);
        assert!(selected_cloud_paths(&[], &rows).is_empty());
    }

    #[test]
    fn transfer_tree_nests_folders_and_keeps_row_order() {
        use crate::model::{ComparisonRow, FileNode, SyncDifference, SyncPlanAction};
        let row = |id: &str, path: &str, action: SyncPlanAction| ComparisonRow {
            id: id.into(),
            file_name: format!("{id}.jpg"),
            cloud_path: path.into(),
            target_name: String::new(),
            action,
            difference: SyncDifference::Missing,
            reason: String::new(),
            size_bytes: 10,
            created_utc: String::new(),
            modified_utc: String::new(),
        };
        let rows = vec![
            row("a", "/Photos/2024/a.jpg", SyncPlanAction::Download),
            row("b", "/Photos/b.jpg", SyncPlanAction::Download),
            row("c", "/root.jpg", SyncPlanAction::Download),
            row("skip", "/Photos/skip.jpg", SyncPlanAction::Skip),
            row("d", "/Photos/2024/d.jpg", SyncPlanAction::Download),
        ];
        let tree = transfer_tree(&rows);
        let names = |nodes: &[FileNode]| {
            nodes
                .iter()
                .map(|node| node.name.clone())
                .collect::<Vec<_>>()
        };
        // The folder comes first (created by row a), then the root file.
        assert_eq!(names(&tree), ["Photos", "c.jpg"]);
        let Some(photos) = tree.iter().find(|node| node.name == "Photos") else {
            panic!("Photos folder missing");
        };
        assert_eq!(names(&photos.children), ["2024", "b.jpg"]);
        let Some(year) = photos.children.iter().find(|node| node.name == "2024") else {
            panic!("2024 folder missing");
        };
        assert_eq!(names(&year.children), ["a.jpg", "d.jpg"]);
    }

    fn actions_for(status: DownloadJobStatus) -> Vec<TransferAction> {
        transfer_job_actions(status)
            .into_iter()
            .map(|action| action.action)
            .collect()
    }

    #[test]
    fn offers_pause_and_cancel_while_queued_or_downloading() {
        for status in [DownloadJobStatus::Queued, DownloadJobStatus::Downloading] {
            assert_eq!(
                actions_for(status),
                vec![TransferAction::Pause, TransferAction::Cancel]
            );
        }
    }

    #[test]
    fn offers_resume_and_cancel_for_a_paused_transfer() {
        assert_eq!(
            actions_for(DownloadJobStatus::Paused),
            vec![TransferAction::Resume, TransferAction::Cancel]
        );
    }

    #[test]
    fn offers_no_control_actions_for_finished_transfers() {
        for status in [
            DownloadJobStatus::Completed,
            DownloadJobStatus::Failed,
            DownloadJobStatus::Skipped,
        ] {
            assert!(actions_for(status).is_empty());
        }
    }

    #[test]
    fn selects_only_queued_and_downloading_jobs_for_bulk_pause() {
        let statuses = [
            DownloadJobStatus::Queued,
            DownloadJobStatus::Downloading,
            DownloadJobStatus::Paused,
            DownloadJobStatus::Completed,
            DownloadJobStatus::Failed,
        ];
        let jobs: Vec<TransferJob> = statuses
            .iter()
            .enumerate()
            .map(|(index, status)| TransferJob {
                id: format!("job-{index}"),
                file_name: String::new(),
                cloud_path: String::new(),
                save_path: String::new(),
                status: *status,
                bytes_downloaded: 0,
                total_bytes: 0,
                bytes_per_second: 0,
                eta_seconds: 0,
                route_id: String::new(),
                route_name: String::new(),
                segments: 0,
                error: String::new(),
            })
            .collect();
        assert_eq!(pausable_job_ids(&jobs), ["job-0", "job-1"]);
    }
}
