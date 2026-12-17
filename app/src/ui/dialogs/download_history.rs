//! `DownloadManagerForm`: persistent download history.
//!
//! Port of `app/src/views/downloadHistory.ts` on top of the WinForms original
//! (`old/CloudFolderBrowser/FormsMain/DownloadManagerForm.cs`): the history
//! grid, the status/filename filter, and the resume/retry recovery actions.

use std::collections::HashSet;

use eframe::egui::{self, Align, Color32, Layout, RichText, TextEdit};

use crate::{
    app::App,
    format::{format_count, format_date_time, parent_directory},
    model::{DownloadJobStatus, HistoryEntry},
    theme::Palette,
    ui::dialogs::Dialog,
};

/// Statuses offered by the history filter, in lifecycle order.
pub const HISTORY_STATUSES: [DownloadJobStatus; 6] = [
    DownloadJobStatus::Queued,
    DownloadJobStatus::Downloading,
    DownloadJobStatus::Paused,
    DownloadJobStatus::Completed,
    DownloadJobStatus::Skipped,
    DownloadJobStatus::Failed,
];

/// The C# enum names, also used by the grid and the filter options.
pub fn status_label(status: DownloadJobStatus) -> &'static str {
    match status {
        DownloadJobStatus::Queued => "Queued",
        DownloadJobStatus::Downloading => "Downloading",
        DownloadJobStatus::Paused => "Paused",
        DownloadJobStatus::Completed => "Completed",
        DownloadJobStatus::Skipped => "Skipped",
        DownloadJobStatus::Failed => "Failed",
    }
}

/// Current status filter: every entry, or one exact status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HistoryStatusFilter {
    #[default]
    All,
    Status(DownloadJobStatus),
}

/// `filterHistoryEntries` as indexes into `entries`: exact status match plus
/// a case-insensitive, whitespace-trimmed file-name search. Indexes keep the
/// caller free to read other fields of the owning state.
pub fn filter_history_indices(
    entries: &[HistoryEntry],
    status: HistoryStatusFilter,
    query: &str,
) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            (status == HistoryStatusFilter::All
                || status == HistoryStatusFilter::Status(entry.status))
                && (query.is_empty() || entry.file_name.to_lowercase().contains(&query))
        })
        .map(|(index, _)| index)
        .collect()
}

/// `filterHistoryEntries` as entry references.
pub fn filter_history_entries<'a>(
    entries: &'a [HistoryEntry],
    status: HistoryStatusFilter,
    query: &str,
) -> Vec<&'a HistoryEntry> {
    filter_history_indices(entries, status, query)
        .into_iter()
        .map(|index| &entries[index])
        .collect()
}

/// `historyStatusOptions`: every lifecycle status with its count, zero
/// counts included, after the "All statuses" option.
pub fn history_status_options(entries: &[HistoryEntry]) -> Vec<(HistoryStatusFilter, String)> {
    let mut options = vec![(
        HistoryStatusFilter::All,
        format!("All statuses ({})", entries.len()),
    )];
    for status in HISTORY_STATUSES {
        let count = entries
            .iter()
            .filter(|entry| entry.status == status)
            .count();
        options.push((
            HistoryStatusFilter::Status(status),
            format!("{} ({count})", status_label(status)),
        ));
    }
    options
}

/// What a history row's single recovery action would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryActionKind {
    Resume,
    Retry,
    OpenShare,
    None,
}

/// One history row action: the label shown in the grid and its explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntryAction {
    pub kind: HistoryActionKind,
    pub label: &'static str,
    pub hint: String,
}

/// Native MEGA history rows cannot be retried from the persisted URL alone:
/// the decryption metadata (key/IV/MAC) is not stored with the history entry.
/// The view models expose the two markers that survive serialization: the
/// "MEGA" provider label and the "MEGA native" route name.
pub fn is_native_mega_history_entry(entry: &HistoryEntry) -> bool {
    entry.provider == "MEGA" || entry.route_name.trim().eq_ignore_ascii_case("mega native")
}

/// `historyEntryAction`: the one recovery action a history row offers,
/// mirroring the backend retry gate (Paused | Failed | Queued) and refusing
/// native MEGA rows with guidance to reopen the original share.
pub fn history_entry_action(entry: &HistoryEntry) -> HistoryEntryAction {
    if !entry.status.is_resumable() {
        return HistoryEntryAction {
            kind: HistoryActionKind::None,
            label: "—",
            hint: format!(
                "{} is {}; nothing to resume.",
                entry.file_name,
                status_label(entry.status)
            ),
        };
    }
    if is_native_mega_history_entry(entry) {
        return HistoryEntryAction {
            kind: HistoryActionKind::OpenShare,
            label: "Open original share",
            hint: "MEGA history has no decryption metadata. Reopen the original share and compare again to retry this file.".into(),
        };
    }
    if entry.status == DownloadJobStatus::Failed {
        return HistoryEntryAction {
            kind: HistoryActionKind::Retry,
            label: "Retry",
            hint: if entry.error.is_empty() {
                "Retry this download from history.".into()
            } else {
                entry.error.clone()
            },
        };
    }
    if entry.bytes_on_disk > 0 {
        return HistoryEntryAction {
            kind: HistoryActionKind::Resume,
            label: "Resume",
            hint: format!(
                "Resume from {} bytes already on disk.",
                format_count(entry.bytes_on_disk)
            ),
        };
    }
    HistoryEntryAction {
        kind: HistoryActionKind::Retry,
        label: "Retry",
        hint: "Nothing on disk yet; start this download again.".into(),
    }
}

/// A selection split into what `retry_history` accepts and what it refuses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistorySelectionPartition {
    pub eligible_ids: Vec<String>,
    pub resume_ids: Vec<String>,
    pub retry_ids: Vec<String>,
    pub blocked: Vec<HistoryEntry>,
    pub duplicate_destination_ids: Vec<String>,
}

/// Windows path identity for duplicate-destination detection: separators
/// unified, dot segments resolved, drive/UNC roots kept, case folded.
fn windows_destination_key(path: &str) -> String {
    let normalized = path.trim().replace('/', "\\");
    let is_unc = normalized.starts_with("\\\\");
    let is_rooted = normalized.starts_with('\\');
    let drive = {
        let mut chars = normalized.chars();
        match (chars.next(), chars.next(), chars.next()) {
            (Some(letter), Some(':'), None) if letter.is_ascii_alphabetic() => {
                Some(format!("{letter}:"))
            }
            (Some(letter), Some(':'), Some('\\')) if letter.is_ascii_alphabetic() => {
                Some(format!("{letter}:"))
            }
            _ => None,
        }
    };
    let segments: Vec<&str> = normalized
        .split('\\')
        .filter(|part| !part.is_empty())
        .collect();
    let root_length = if is_unc {
        segments.len().min(2)
    } else if drive.is_some() {
        segments.len().min(1)
    } else {
        0
    };
    let root_segments = &segments[..root_length];
    let mut resolved: Vec<&str> = Vec::new();
    for segment in &segments[root_length..] {
        match *segment {
            "." => {}
            ".." => {
                if resolved.last().is_some_and(|last| *last != "..") {
                    resolved.pop();
                } else if !is_rooted {
                    resolved.push(segment);
                }
            }
            _ => resolved.push(segment),
        }
    }
    let root = if is_unc {
        format!("\\\\{}", root_segments.join("\\"))
    } else if let Some(drive) = &drive {
        format!("{drive}\\")
    } else if is_rooted {
        "\\".to_owned()
    } else {
        String::new()
    };
    format!("{root}{}", resolved.join("\\")).to_lowercase()
}

/// `partitionHistorySelection`: splits a (possibly mixed) selection into the
/// entries `retry_history` will accept and the ones it would refuse, so the
/// dialog never sends a doomed batch and can explain what was skipped.
pub fn partition_history_selection<'a>(
    entries: &[HistoryEntry],
    selected_ids: impl IntoIterator<Item = &'a str>,
) -> HistorySelectionPartition {
    let wanted: HashSet<&str> = selected_ids.into_iter().collect();
    let mut partition = HistorySelectionPartition::default();
    let mut seen_destinations = HashSet::new();
    for entry in entries {
        if !wanted.contains(entry.id.as_str()) {
            continue;
        }
        let kind = history_entry_action(entry).kind;
        if kind != HistoryActionKind::Resume && kind != HistoryActionKind::Retry {
            partition.blocked.push(entry.clone());
            continue;
        }
        let destination = windows_destination_key(&entry.save_path);
        if !seen_destinations.insert(destination) {
            partition.duplicate_destination_ids.push(entry.id.clone());
            continue;
        }
        partition.eligible_ids.push(entry.id.clone());
        if kind == HistoryActionKind::Resume {
            partition.resume_ids.push(entry.id.clone());
        } else {
            partition.retry_ids.push(entry.id.clone());
        }
    }
    partition
}

/// `historySelectionHint`: one sentence explaining what the selection will do.
pub fn history_selection_hint(partition: &HistorySelectionPartition) -> String {
    let HistorySelectionPartition {
        resume_ids,
        retry_ids,
        blocked,
        duplicate_destination_ids,
        ..
    } = partition;
    if resume_ids.is_empty()
        && retry_ids.is_empty()
        && blocked.is_empty()
        && duplicate_destination_ids.is_empty()
    {
        return String::new();
    }
    let mut parts = Vec::new();
    if !resume_ids.is_empty() {
        parts.push(format!("{} can resume", resume_ids.len()));
    }
    if !retry_ids.is_empty() {
        parts.push(format!("{} can retry", retry_ids.len()));
    }
    if !duplicate_destination_ids.is_empty() {
        parts.push(format!(
            "{} duplicate destination(s) omitted",
            duplicate_destination_ids.len()
        ));
    }
    if !blocked.is_empty() {
        let needs_share = blocked
            .iter()
            .filter(|entry| is_native_mega_history_entry(entry))
            .count();
        parts.push(if needs_share > 0 {
            format!(
                "{} cannot — reopen the original share for the MEGA item(s)",
                blocked.len()
            )
        } else {
            format!("{} cannot be resumed from history", blocked.len())
        });
    }
    format!("{}.", parts.join("; "))
}

/// Dialog state: the loaded history, the filter, and the current selection.
pub struct DownloadHistoryState {
    pub entries: Vec<HistoryEntry>,
    pub status: HistoryStatusFilter,
    pub query: String,
    pub selected: HashSet<String>,
    pub retry_in_flight: bool,
    pub refresh_in_flight: bool,
    pub clear_in_flight: bool,
    /// Confirmation modal before the completed rows are dropped for good.
    pub confirm_clear: bool,
    /// Why the history could not be loaded, instead of pretending it is empty.
    pub load_error: Option<String>,
}

impl DownloadHistoryState {
    pub fn new(app: &App) -> Self {
        let (entries, load_error) = match &app.service {
            Ok(service) => match service.list_history() {
                Ok(entries) => (entries, None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            },
            Err(error) => (Vec::new(), Some(error.clone())),
        };
        Self {
            entries,
            status: HistoryStatusFilter::All,
            query: String::new(),
            selected: HashSet::new(),
            retry_in_flight: false,
            refresh_in_flight: false,
            clear_in_flight: false,
            confirm_clear: false,
            load_error,
        }
    }

    /// Replaces the history rows and drops selections that no longer exist.
    fn set_entries(&mut self, entries: Vec<HistoryEntry>) {
        self.entries = entries;
        let known: HashSet<&str> = self.entries.iter().map(|entry| entry.id.as_str()).collect();
        self.selected.retain(|id| known.contains(id.as_str()));
    }

    fn busy(&self) -> bool {
        self.retry_in_flight || self.refresh_in_flight || self.clear_in_flight
    }
}

/// `HistoryFilter` + `render()`: count readout above the grid. Takes the
/// already filtered count so the entries are not filtered twice per frame.
fn count_label(state: &DownloadHistoryState, visible: usize) -> String {
    if state.status == HistoryStatusFilter::All && state.query.trim().is_empty() {
        let total = state.entries.len();
        format!("{total} entr{}", if total == 1 { "y" } else { "ies" })
    } else {
        format!("{visible} of {} shown", state.entries.len())
    }
}

fn status_color(status: DownloadJobStatus, palette: &Palette) -> Color32 {
    match status {
        DownloadJobStatus::Failed => palette.danger,
        DownloadJobStatus::Completed => palette.success,
        DownloadJobStatus::Downloading => palette.accent,
        DownloadJobStatus::Paused => palette.muted,
        _ => palette.text,
    }
}

/// Colored status badge (`badge` / `badge-failed` / `badge-completed` /
/// `badge-downloading`); returns whether it was clicked for row selection.
fn status_badge(ui: &mut egui::Ui, status: DownloadJobStatus, p: &Palette) -> bool {
    let frame = egui::Frame::new()
        .fill(p.surface_raised)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(status_label(status))
                    .size(12.0)
                    .color(status_color(status, p)),
            );
        });
    let response = frame.response.interact(egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, status_label(status))
    });
    if response.has_focus() {
        ui.painter().rect_stroke(
            frame.response.rect,
            2.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn set_selected(selected: &mut HashSet<String>, id: &str, checked: bool) {
    if checked {
        selected.insert(id.to_owned());
    } else {
        selected.remove(id);
    }
}

fn clickable_cell(ui: &mut egui::Ui, width: f32, text: &str, color: Color32) -> bool {
    ui.add_sized(
        [width, 18.0],
        egui::Label::new(RichText::new(text).color(color)).truncate(),
    )
    .clicked()
}

fn clickable_cell_with_hint(
    ui: &mut egui::Ui,
    width: f32,
    text: &str,
    color: Color32,
    hint: &str,
) -> bool {
    let response = ui.add_sized(
        [width, 18.0],
        egui::Label::new(RichText::new(text).color(color)).truncate(),
    );
    let clicked = response.clicked();
    if !hint.is_empty() {
        let _ = response.on_hover_text(hint);
    }
    clicked
}

fn resume_button_label(partition: &HistorySelectionPartition) -> String {
    let mut parts = Vec::new();
    if !partition.resume_ids.is_empty() {
        parts.push(format!("Resume ({})", partition.resume_ids.len()));
    }
    if !partition.retry_ids.is_empty() {
        parts.push(format!("Retry ({})", partition.retry_ids.len()));
    }
    if parts.is_empty() {
        "Resume / retry".to_owned()
    } else {
        parts.join(" / ")
    }
}

fn action_counts(partition: &HistorySelectionPartition) -> String {
    let mut parts = Vec::new();
    if !partition.resume_ids.is_empty() {
        parts.push(format!("{} resume", partition.resume_ids.len()));
    }
    if !partition.retry_ids.is_empty() {
        parts.push(format!("{} retry", partition.retry_ids.len()));
    }
    parts.join(" / ")
}

fn refresh(app: &mut App, state: &mut DownloadHistoryState) {
    if state.refresh_in_flight {
        return;
    }
    state.refresh_in_flight = true;
    let result = match &app.service {
        Ok(service) => service.list_history().map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    state.refresh_in_flight = false;
    match result {
        Ok(entries) => {
            state.load_error = None;
            state.set_entries(entries);
        }
        Err(error) => {
            state.load_error = Some(error.clone());
            app.toast(error, true);
        }
    }
}

fn clear_completed(app: &mut App, state: &mut DownloadHistoryState) {
    if state.clear_in_flight {
        return;
    }
    state.clear_in_flight = true;
    let result = match &app.service {
        Ok(service) => service
            .clear_completed_history()
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    state.clear_in_flight = false;
    match result {
        Ok(entries) => {
            state.set_entries(entries);
            app.toast("Completed downloads cleared.", false);
        }
        Err(error) => app.toast(error, true),
    }
}

fn open_selected_folder(state: &DownloadHistoryState) {
    let Some(entry) = state
        .entries
        .iter()
        .find(|entry| state.selected.contains(&entry.id))
    else {
        return;
    };
    let directory = parent_directory(&entry.save_path);
    if directory.is_empty() {
        return;
    }
    crate::ui::open_external(&directory);
}

/// Queues the eligible part of the selection; returns true when the dialog
/// should close (the reference view closes after a successful retry).
fn resume_retry(app: &mut App, state: &mut DownloadHistoryState) -> bool {
    if state.retry_in_flight {
        return false;
    }
    let partition =
        partition_history_selection(&state.entries, state.selected.iter().map(String::as_str));
    if partition.eligible_ids.is_empty() {
        let message = if partition.blocked.iter().any(is_native_mega_history_entry) {
            "MEGA downloads cannot be resumed from history. Reopen the original share and compare again."
        } else {
            "Select a paused, failed, or queued download to resume or retry."
        };
        app.toast(message, true);
        return false;
    }
    state.retry_in_flight = true;
    let result = match &app.service {
        Ok(service) => service
            .retry_history(&partition.eligible_ids)
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    state.retry_in_flight = false;
    match result {
        Ok(queue) => {
            let queue_length = queue.len();
            if let Some(snapshot) = &mut app.snapshot {
                snapshot.queue = queue;
            }
            for id in &partition.eligible_ids {
                state.selected.remove(id);
            }
            let mut message = format!(
                "{} transfer(s) queued; {queue_length} in queue.",
                action_counts(&partition)
            );
            if !partition.duplicate_destination_ids.is_empty() {
                message.push_str(&format!(
                    " {} duplicate destination(s) were omitted.",
                    partition.duplicate_destination_ids.len()
                ));
            }
            if !partition.blocked.is_empty() {
                message.push_str(&format!(
                    " {} selected item(s) were skipped because they cannot be resumed from history.",
                    partition.blocked.len()
                ));
            }
            app.toast(message, false);
            true
        }
        Err(error) => {
            app.toast(error, true);
            false
        }
    }
}

fn history_columns(available: f32) -> [f32; 8] {
    // Provider, Route, File, Local path, Bytes, Updated, Error, Action.
    const DESIGN: [f32; 8] = [90.0, 125.0, 190.0, 240.0, 105.0, 145.0, 210.0, 150.0];
    // Checkbox and status columns size themselves; ~9 cell gaps of 8 px.
    let reserved = 18.0 + 70.0 + 9.0 * 8.0;
    let total: f32 = DESIGN.iter().sum();
    let scale = ((available - reserved) / total).clamp(0.35, 1.25);
    DESIGN.map(|width| width * scale)
}

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut DownloadHistoryState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let _ = opened;
    let p = app.palette();
    let width = (ctx.available_rect().width() - 80.0).min(1280.0);
    // The WinForms dialog is 1080x640; let the grid take the leftover height.
    let grid_height = (ctx.available_rect().height() - 300.0).clamp(160.0, 420.0);
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new("download-manager")).show(ctx, |ui| {
        ui.set_width(width);
        if crate::ui::dialogs::dialog_header(ui, "Persistent download history", &p, !state.busy()) {
            keep = false;
        }
        ui.label(
            RichText::new("Interrupted HTTP downloads keep their .part file and can be resumed.")
                .color(p.muted),
        );
        ui.add_space(6.0);

        // One filter pass per frame, shared by the count readout and the grid.
        let visible = filter_history_indices(&state.entries, state.status, &state.query);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Status").color(p.text));
            let options = history_status_options(&state.entries);
            let selected_label = options
                .iter()
                .find(|(value, _)| *value == state.status)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| "All statuses".to_owned());
            egui::ComboBox::from_id_salt("history-status")
                .width(160.0)
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for (value, label) in &options {
                        ui.selectable_value(&mut state.status, *value, label);
                    }
                });
            ui.add_sized(
                [240.0, 24.0],
                TextEdit::singleline(&mut state.query).hint_text("Search file name"),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(count_label(state, visible.len())).color(p.muted));
            });
        });
        ui.add_space(4.0);

        let mut row_toggle: Option<(String, bool)> = None;
        egui::ScrollArea::both()
            .max_height(grid_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                // Size the columns from the real viewport, not the window: the
                // modal frame and the scroll bar take their share.
                let columns = history_columns(ui.available_width());
                egui::Grid::new("download-history-grid")
                    .striped(true)
                    .spacing(egui::vec2(8.0, 4.0))
                    .show(ui, |ui| {
                        for (label, width) in [
                            ("", None),
                            ("Status", None),
                            ("Provider", Some(columns[0])),
                            ("Route", Some(columns[1])),
                            ("File", Some(columns[2])),
                            ("Local path", Some(columns[3])),
                            ("Bytes", Some(columns[4])),
                            ("Updated", Some(columns[5])),
                            ("Error", Some(columns[6])),
                            ("Action", Some(columns[7])),
                        ] {
                            let text = RichText::new(label).strong().color(p.text);
                            match width {
                                Some(width) => {
                                    ui.add_sized([width, 18.0], egui::Label::new(text).truncate());
                                }
                                None => {
                                    ui.label(text);
                                }
                            }
                        }
                        ui.end_row();

                        if visible.is_empty() {
                            let (text, color) = match (&state.load_error, state.entries.is_empty())
                            {
                                (Some(error), true) => (error.as_str(), p.danger),
                                (_, true) => ("No downloads in history yet.", p.muted),
                                _ => ("No history entries match this filter.", p.muted),
                            };
                            ui.label(RichText::new(text).color(color));
                            ui.end_row();
                            return;
                        }

                        for index in &visible {
                            let entry = &state.entries[*index];
                            let mut checked = state.selected.contains(&entry.id);
                            let checkbox = ui.checkbox(&mut checked, "");
                            // The box has no visible text; give it the row's
                            // name so it is announced meaningfully.
                            checkbox.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::Checkbox,
                                    true,
                                    checked,
                                    &entry.file_name,
                                )
                            });
                            if checkbox.changed() {
                                row_toggle = Some((entry.id.clone(), checked));
                            }
                            if status_badge(ui, entry.status, &p) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell(ui, columns[0], &entry.provider, p.text) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell(ui, columns[1], &entry.route_name, p.text) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell_with_hint(
                                ui,
                                columns[2],
                                &entry.file_name,
                                p.text,
                                &entry.file_name,
                            ) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell_with_hint(
                                ui,
                                columns[3],
                                &entry.save_path,
                                p.muted,
                                &entry.save_path,
                            ) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell(
                                ui,
                                columns[4],
                                &format_count(entry.bytes_on_disk),
                                p.text,
                            ) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell(
                                ui,
                                columns[5],
                                &format_date_time(&entry.updated_utc),
                                p.text,
                            ) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            if clickable_cell_with_hint(
                                ui,
                                columns[6],
                                &entry.error,
                                p.danger,
                                &entry.error,
                            ) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            let action = history_entry_action(entry);
                            let action_color = if action.kind == HistoryActionKind::None {
                                p.muted
                            } else {
                                p.text
                            };
                            if clickable_cell_with_hint(
                                ui,
                                columns[7],
                                action.label,
                                action_color,
                                &action.hint,
                            ) {
                                row_toggle =
                                    Some((entry.id.clone(), !state.selected.contains(&entry.id)));
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some((id, checked)) = row_toggle {
            set_selected(&mut state.selected, &id, checked);
        }

        ui.add_space(4.0);
        let partition =
            partition_history_selection(&state.entries, state.selected.iter().map(String::as_str));
        let hint = history_selection_hint(&partition);
        let resume_label = resume_button_label(&partition);
        let can_open = state.entries.iter().any(|entry| {
            state.selected.contains(&entry.id) && !parent_directory(&entry.save_path).is_empty()
        });
        let busy = state.busy();
        ui.label(RichText::new(hint).color(p.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(!busy, crate::ui::subtle_button("Close", &p))
                .clicked()
            {
                keep = false;
            }
            let resume = ui
                .add_enabled(
                    !busy && !partition.eligible_ids.is_empty(),
                    crate::ui::primary_button(&resume_label, &p),
                )
                .on_hover_text(
                    if partition.eligible_ids.is_empty() && !state.selected.is_empty() {
                        "None of the selected downloads can be resumed from history."
                    } else {
                        "Resume or retry the selected downloads."
                    },
                );
            if resume.clicked() && resume_retry(app, state) {
                keep = false;
            }
            if ui
                .add_enabled(
                    !busy && can_open,
                    crate::ui::subtle_button("Open folder", &p),
                )
                .clicked()
            {
                open_selected_folder(state);
            }
            if ui
                .add_enabled(!busy, crate::ui::subtle_button("Clear completed", &p))
                .clicked()
            {
                state.confirm_clear = true;
            }
            if ui
                .add_enabled(!busy, crate::ui::subtle_button("Refresh", &p))
                .clicked()
            {
                refresh(app, state);
            }
        });
    });
    if modal.should_close() {
        keep = false;
    }
    if state.confirm_clear {
        let confirm = egui::Modal::new(egui::Id::new("clear-history-confirm")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label("Clear the completed downloads from the history?");
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(crate::ui::primary_button("Clear", &p)).clicked() {
                    clear_completed(app, state);
                    state.confirm_clear = false;
                }
                if ui.add(crate::ui::subtle_button("Cancel", &p)).clicked() {
                    state.confirm_clear = false;
                }
            });
        });
        if confirm.should_close() {
            state.confirm_clear = false;
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{
        DownloadHistoryState, HistoryActionKind, HistoryStatusFilter, filter_history_entries,
        history_entry_action, history_selection_hint, history_status_options,
        is_native_mega_history_entry, partition_history_selection, windows_destination_key,
    };
    use crate::model::{DownloadJobStatus, HistoryEntry};

    fn entry(overrides: impl FnOnce(&mut HistoryEntry)) -> HistoryEntry {
        let mut entry = HistoryEntry {
            id: "entry-1".into(),
            status: DownloadJobStatus::Paused,
            provider: "WebDAV".into(),
            route_name: "Direct".into(),
            file_name: "report.pdf".into(),
            save_path: "C:\\downloads\\report.pdf".into(),
            bytes_on_disk: 512,
            updated_utc: "2026-12-12T00:00:00Z".into(),
            error: String::new(),
        };
        overrides(&mut entry);
        entry
    }

    fn visible_ids<'a>(
        entries: &'a [HistoryEntry],
        status: HistoryStatusFilter,
        query: &str,
    ) -> Vec<&'a str> {
        filter_history_entries(entries, status, query)
            .into_iter()
            .map(|entry| entry.id.as_str())
            .collect()
    }

    fn partition_ids(ids: &[String]) -> Vec<&str> {
        ids.iter().map(String::as_str).collect()
    }

    #[test]
    fn filters_by_exact_status() {
        let entries = [
            entry(|entry| {
                entry.id = "a".into();
                entry.file_name = "Alpha Movie.mkv".into();
                entry.status = DownloadJobStatus::Failed;
            }),
            entry(|entry| {
                entry.id = "b".into();
                entry.file_name = "beta report.pdf".into();
                entry.status = DownloadJobStatus::Completed;
            }),
            entry(|entry| {
                entry.id = "c".into();
                entry.file_name = "Gamma Report.xlsx".into();
                entry.status = DownloadJobStatus::Paused;
            }),
        ];
        assert_eq!(
            visible_ids(
                &entries,
                HistoryStatusFilter::Status(DownloadJobStatus::Failed),
                ""
            ),
            ["a"]
        );
    }

    #[test]
    fn searches_file_names_case_insensitively_with_surrounding_spaces_trimmed() {
        let entries = [
            entry(|entry| {
                entry.id = "a".into();
                entry.file_name = "Alpha Movie.mkv".into();
            }),
            entry(|entry| {
                entry.id = "b".into();
                entry.file_name = "beta report.pdf".into();
            }),
            entry(|entry| {
                entry.id = "c".into();
                entry.file_name = "Gamma Report.xlsx".into();
            }),
        ];
        assert_eq!(
            visible_ids(&entries, HistoryStatusFilter::All, "  REPORT "),
            ["b", "c"]
        );
    }

    #[test]
    fn combines_status_and_filename_search() {
        let entries = [
            entry(|entry| {
                entry.id = "a".into();
                entry.file_name = "Alpha Movie.mkv".into();
                entry.status = DownloadJobStatus::Failed;
            }),
            entry(|entry| {
                entry.id = "b".into();
                entry.file_name = "beta report.pdf".into();
                entry.status = DownloadJobStatus::Completed;
            }),
            entry(|entry| {
                entry.id = "c".into();
                entry.file_name = "Gamma Report.xlsx".into();
                entry.status = DownloadJobStatus::Paused;
            }),
        ];
        assert_eq!(
            visible_ids(
                &entries,
                HistoryStatusFilter::Status(DownloadJobStatus::Paused),
                "report"
            ),
            ["c"]
        );
        assert!(
            visible_ids(
                &entries,
                HistoryStatusFilter::Status(DownloadJobStatus::Completed),
                "alpha"
            )
            .is_empty()
        );
    }

    #[test]
    fn status_options_list_every_lifecycle_status_with_counts() {
        let entries = [
            entry(|entry| entry.status = DownloadJobStatus::Failed),
            entry(|entry| entry.status = DownloadJobStatus::Completed),
            entry(|entry| entry.status = DownloadJobStatus::Paused),
        ];
        let options = history_status_options(&entries);
        assert_eq!(options[0].1, "All statuses (3)");
        assert_eq!(
            options
                .iter()
                .find(|(value, _)| *value == HistoryStatusFilter::Status(DownloadJobStatus::Queued))
                .map(|(_, label)| label.as_str()),
            Some("Queued (0)")
        );
        assert_eq!(
            options
                .iter()
                .find(|(value, _)| *value == HistoryStatusFilter::Status(DownloadJobStatus::Failed))
                .map(|(_, label)| label.as_str()),
            Some("Failed (1)")
        );
    }

    #[test]
    fn offers_resume_for_a_paused_entry_with_bytes_already_on_disk() {
        let action = history_entry_action(&entry(|entry| {
            entry.status = DownloadJobStatus::Paused;
            entry.bytes_on_disk = 512;
        }));
        assert_eq!(action.kind, HistoryActionKind::Resume);
        assert_eq!(action.label, "Resume");
    }

    #[test]
    fn offers_retry_for_a_paused_entry_with_nothing_on_disk_yet() {
        let action = history_entry_action(&entry(|entry| {
            entry.status = DownloadJobStatus::Paused;
            entry.bytes_on_disk = 0;
        }));
        assert_eq!(action.kind, HistoryActionKind::Retry);
        assert_eq!(action.label, "Retry");
    }

    #[test]
    fn offers_retry_for_a_failed_entry() {
        let action = history_entry_action(&entry(|entry| {
            entry.status = DownloadJobStatus::Failed;
            entry.bytes_on_disk = 10;
        }));
        assert_eq!(action.kind, HistoryActionKind::Retry);
        assert_eq!(action.label, "Retry");
    }

    #[test]
    fn offers_no_retry_for_terminal_or_already_running_entries() {
        for status in [
            DownloadJobStatus::Completed,
            DownloadJobStatus::Skipped,
            DownloadJobStatus::Downloading,
        ] {
            let action = history_entry_action(&entry(move |entry| entry.status = status));
            assert_eq!(action.kind, HistoryActionKind::None);
            assert_eq!(action.label, "—");
        }
    }

    #[test]
    fn directs_native_mega_history_to_the_original_share_instead_of_retrying() {
        let by_provider = history_entry_action(&entry(|entry| {
            entry.status = DownloadJobStatus::Failed;
            entry.provider = "MEGA".into();
            entry.route_name = "Automatic".into();
        }));
        assert_eq!(by_provider.kind, HistoryActionKind::OpenShare);
        assert_eq!(by_provider.label, "Open original share");
        assert!(is_native_mega_history_entry(&entry(|entry| {
            entry.provider = "MEGA".into()
        })));

        let by_route = history_entry_action(&entry(|entry| {
            entry.status = DownloadJobStatus::Paused;
            entry.provider = "HTTP".into();
            entry.route_name = "mega native".into();
        }));
        assert_eq!(by_route.kind, HistoryActionKind::OpenShare);
    }

    #[test]
    fn keeps_only_resumable_non_mega_entries_eligible_in_a_mixed_selection() {
        let entries = [
            entry(|entry| {
                entry.id = "paused".into();
                entry.status = DownloadJobStatus::Paused;
            }),
            entry(|entry| {
                entry.id = "failed".into();
                entry.status = DownloadJobStatus::Failed;
                entry.save_path = "C:\\downloads\\failed.pdf".into();
            }),
            entry(|entry| {
                entry.id = "done".into();
                entry.status = DownloadJobStatus::Completed;
            }),
            entry(|entry| {
                entry.id = "mega".into();
                entry.status = DownloadJobStatus::Paused;
                entry.provider = "MEGA".into();
            }),
        ];

        let partition =
            partition_history_selection(&entries, ["paused", "failed", "done", "mega", "gone"]);

        assert_eq!(partition_ids(&partition.eligible_ids), ["paused", "failed"]);
        assert_eq!(
            partition
                .blocked
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["done", "mega"]
        );
    }

    #[test]
    fn deduplicates_selected_retries_by_case_insensitive_windows_destination() {
        let entries = [
            entry(|entry| {
                entry.id = "first".into();
                entry.status = DownloadJobStatus::Paused;
                entry.save_path = "C:\\downloads\\Report.pdf".into();
            }),
            entry(|entry| {
                entry.id = "duplicate".into();
                entry.status = DownloadJobStatus::Failed;
                entry.save_path = "c:/DOWNLOADS/report.PDF".into();
            }),
        ];

        let partition = partition_history_selection(&entries, ["first", "duplicate"]);

        assert_eq!(partition_ids(&partition.eligible_ids), ["first"]);
        assert_eq!(partition_ids(&partition.resume_ids), ["first"]);
        assert!(partition.retry_ids.is_empty());
        assert_eq!(
            partition_ids(&partition.duplicate_destination_ids),
            ["duplicate"]
        );
    }

    #[test]
    fn deduplicates_paths_that_windows_resolves_through_dot_segments() {
        let entries = [
            entry(|entry| {
                entry.id = "with-parent".into();
                entry.save_path = "C:\\downloads\\folder\\..\\report.pdf".into();
            }),
            entry(|entry| {
                entry.id = "normalized".into();
                entry.save_path = "c:/downloads/report.pdf".into();
            }),
        ];

        let partition = partition_history_selection(&entries, ["with-parent", "normalized"]);

        assert_eq!(partition_ids(&partition.eligible_ids), ["with-parent"]);
        assert_eq!(
            partition_ids(&partition.duplicate_destination_ids),
            ["normalized"]
        );
    }

    #[test]
    fn returns_no_eligible_ids_for_an_empty_selection() {
        let partition = partition_history_selection(&[entry(|_| {})], std::iter::empty::<&str>());
        assert!(partition.eligible_ids.is_empty());
        assert!(partition.blocked.is_empty());
    }

    #[test]
    fn windows_destination_key_normalizes_separators_case_and_dot_segments() {
        assert_eq!(
            windows_destination_key("C:\\Downloads\\Report.pdf"),
            "c:\\downloads\\report.pdf"
        );
        assert_eq!(
            windows_destination_key("c:/DOWNLOADS/report.PDF"),
            "c:\\downloads\\report.pdf"
        );
        assert_eq!(
            windows_destination_key("C:\\downloads\\folder\\..\\report.pdf"),
            "c:\\downloads\\report.pdf"
        );
        assert_eq!(windows_destination_key("  C:\\a\\.\\b  "), "c:\\a\\b");
    }

    #[test]
    fn windows_destination_key_keeps_unc_and_relative_roots() {
        // The TypeScript reference concatenates the UNC root without a
        // trailing separator; the key keeps that exact shape so duplicate
        // detection matches the reference view.
        assert_eq!(
            windows_destination_key("\\\\server\\share\\folder\\..\\file.txt"),
            "\\\\server\\sharefile.txt"
        );
        assert_eq!(
            windows_destination_key("relative\\..\\..\\file.txt"),
            "..\\file.txt"
        );
        assert_eq!(
            windows_destination_key("\\root\\..\\file.txt"),
            "\\file.txt"
        );
    }

    #[test]
    fn explains_a_mixed_selection_instead_of_silently_dropping_blocked_rows() {
        let entries = [
            entry(|entry| {
                entry.id = "paused".into();
                entry.status = DownloadJobStatus::Paused;
            }),
            entry(|entry| {
                entry.id = "mega".into();
                entry.status = DownloadJobStatus::Failed;
                entry.provider = "MEGA".into();
            }),
        ];
        let partition = partition_history_selection(&entries, ["paused", "mega"]);

        let hint = history_selection_hint(&partition);
        assert!(hint.contains("1 can resume"));
        assert!(hint.contains("1 cannot"));
        assert!(hint.contains("original share"));
    }

    #[test]
    fn selection_hint_is_empty_when_nothing_is_selected() {
        assert_eq!(
            history_selection_hint(&partition_history_selection(
                &[entry(|_| {})],
                std::iter::empty::<&str>()
            )),
            ""
        );
    }

    #[test]
    fn modal_renders_the_history_grid_and_footer() -> Result<(), Box<dyn std::error::Error>> {
        use egui_kittest::{Harness, kittest::Queryable};

        let ctx = eframe::egui::Context::default();
        let (_sink, events_rx) = crate::events::EventSink::new(ctx.clone());
        let snapshot: crate::model::Snapshot =
            serde_json::from_str(include_str!("../../../tests/fixtures/snapshot.json"))?;
        let app =
            crate::app::App::from_parts(Err("test service".into()), Some(snapshot), events_rx);
        let state = DownloadHistoryState {
            entries: vec![entry(|entry| {
                entry.id = "a".into();
                entry.status = DownloadJobStatus::Failed;
                entry.error = "boom".into();
            })],
            status: HistoryStatusFilter::All,
            query: String::new(),
            selected: HashSet::from(["a".to_owned()]),
            retry_in_flight: false,
            refresh_in_flight: false,
            clear_in_flight: false,
            confirm_clear: false,
            load_error: None,
        };
        let mut harness = Harness::builder()
            .with_size(eframe::egui::vec2(1180.0, 780.0))
            .build_ui_state(
                |ui, (app, state): &mut (crate::app::App, DownloadHistoryState)| {
                    let mut opened = Vec::new();
                    let _ = super::show(ui.ctx(), app, state, &mut opened);
                },
                (app, state),
            );
        harness.run();
        for label in [
            "Persistent download history",
            "Interrupted HTTP downloads keep their .part file and can be resumed.",
            "Provider",
            "Local path",
            "Updated",
            "Action",
            "Refresh",
            "Clear completed",
            "Open folder",
            "Retry (1)",
        ] {
            harness.get_by_label(label);
        }
        // Both the title-bar close glyph and the footer button are named
        // "Close".
        assert!(harness.query_all_by_label("Close").count() >= 2);
        Ok(())
    }
}
