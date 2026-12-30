//! Application shell: egui state and the per-frame update.

use eframe::egui;

use crate::{
    events::{AppEvent, EventSink},
    model::{Snapshot, ThemeMode},
    service::AppService,
    theme::{self, DARK, LIGHT, Palette},
    ui::{self, main_window::MainWindowState},
    widgets::toast::Toast,
};

pub struct App {
    pub(crate) theme_mode: ThemeMode,
    pub(crate) system_dark: bool,
    pub(crate) events_rx: tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    pub(crate) service: Result<AppService, String>,
    pub(crate) snapshot: Option<Snapshot>,
    pub(crate) main: MainWindowState,
    pub(crate) dialogs: Vec<ui::dialogs::Dialog>,
    pub(crate) credential: Option<ui::dialogs::credential::CredentialState>,
    pub(crate) overwrite_requests: std::collections::VecDeque<crate::events::OverwriteRequest>,
    pub(crate) toasts: Vec<Toast>,
    pub(crate) share_request: u64,
    pub(crate) comparison_request: u64,
    pub(crate) local_folder_request: u64,
    /// Latest background cloud import; older results are dropped.
    pub(crate) cloud_import_request: u64,
    pub(crate) cloud_importing: bool,
    /// Latest background transfer start; older results are dropped.
    pub(crate) transfers_request: u64,
    pub(crate) transfers_starting: bool,
    /// Status of every job seen in the current transfer run.
    pub(crate) run_jobs: std::collections::HashMap<String, crate::model::DownloadJobStatus>,
    pub(crate) run_finished_shown: bool,
}

impl App {
    /// Window/header icon from the same 32x32 asset the WinForms app used.
    pub fn icon_data() -> Option<egui::IconData> {
        let image = image::load_from_memory(include_bytes!("../assets/icon-32.png")).ok()?;
        let image = image.into_rgba8();
        Some(egui::IconData {
            rgba: image.as_raw().clone(),
            width: image.width(),
            height: image.height(),
        })
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::fonts::install_fonts(&cc.egui_ctx);
        let (events, events_rx) = EventSink::new(cc.egui_ctx.clone());
        let service = AppService::new(events).map_err(|error| error.to_string());
        let snapshot = service
            .as_ref()
            .ok()
            .and_then(|service| service.get_snapshot().ok());
        let app = Self::from_parts(service, snapshot, events_rx);
        theme::apply(&cc.egui_ctx, app.theme_mode);
        app
    }

    /// Builds the shell from already-created parts (also used by UI tests).
    pub fn from_parts(
        service: Result<AppService, String>,
        snapshot: Option<Snapshot>,
        events_rx: tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    ) -> Self {
        let theme_mode = snapshot
            .as_ref()
            .map_or(ThemeMode::System, |s| s.theme_mode);
        let main = MainWindowState::new(snapshot.as_ref());
        Self {
            theme_mode,
            system_dark: false,
            events_rx,
            service,
            snapshot,
            main,
            dialogs: Vec::new(),
            credential: None,
            overwrite_requests: std::collections::VecDeque::new(),
            toasts: Vec::new(),
            share_request: 0,
            comparison_request: 0,
            local_folder_request: 0,
            cloud_import_request: 0,
            cloud_importing: false,
            transfers_request: 0,
            transfers_starting: false,
            run_jobs: std::collections::HashMap::new(),
            run_finished_shown: false,
        }
    }

    /// Queues a transient message in the bottom-right corner.
    pub fn toast(&mut self, message: impl Into<String>, error: bool) {
        self.toasts.push(Toast::new(message, error));
    }

    fn busy_message(&self) -> Option<&'static str> {
        if self.main.comparing {
            Some("Preparing comparison…")
        } else if self.main.share_loading {
            Some("Loading cloud folder…")
        } else if self.cloud_importing {
            Some("Importing to cloud storage…")
        } else {
            None
        }
    }

    fn show_busy(&self, ctx: &egui::Context) {
        // The reference's UseProgressPanel decides whether the loading panel
        // appears at all.
        if !self.main.progress_overlay {
            return;
        }
        let Some(message) = self.busy_message() else {
            return;
        };
        let p = self.palette();
        egui::Area::new(egui::Id::new("busy-overlay"))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(egui::Stroke::new(1.0_f32, p.frame_border))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(egui::RichText::new(message).color(p.text));
                        });
                    });
            });
    }

    pub fn palette(&self) -> Palette {
        let dark = self.theme_mode == ThemeMode::Dark
            || (self.theme_mode == ThemeMode::System && self.system_dark);
        if dark { DARK } else { LIGHT }
    }

    pub fn set_theme_mode(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.theme_mode = mode;
        theme::apply(ctx, mode);
        // `set_theme`/`set_visuals_of` do not schedule a repaint themselves.
        ctx.request_repaint();
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.theme_mode = mode;
            snapshot.settings.theme_mode = mode;
        }
        let saved = match &self.service {
            Ok(service) => service.set_theme_mode(mode).map(|_| ()),
            Err(_) => Ok(()),
        };
        if let Err(error) = saved {
            self.toast(format!("Theme not saved: {error}"), true);
        }
    }

    /// Replaces the snapshot and refreshes every view model that mirrors it.
    pub fn set_snapshot(&mut self, snapshot: Snapshot) {
        self.main.sync_from(&snapshot);
        self.snapshot = Some(snapshot);
    }

    /// Rebuilds the trees after a filter or only-changed toggle.
    pub fn refresh_trees(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            self.main.reload_trees(snapshot);
        } else {
            self.main.apply_tree_options();
            self.main.update_selected();
        }
    }

    pub(crate) fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                AppEvent::OverwriteRequested(request) => self.overwrite_requests.push_back(request),
                AppEvent::CredentialRequest(request) => {
                    // A new prompt replaces the old one; the old request must
                    // not keep waiting for a dialog that is gone.
                    if let Some(old) = self.credential.take()
                        && old.request.id != request.id
                        && let Ok(service) = &self.service
                    {
                        let _ = service.answer_credential_request(&old.request.id, None);
                    }
                    self.credential = Some(crate::ui::dialogs::credential::CredentialState::new(
                        request,
                    ));
                }
                AppEvent::CredentialRequestCancelled { id } => {
                    if self
                        .credential
                        .as_ref()
                        .is_some_and(|state| state.request.id == id)
                    {
                        self.credential = None;
                    }
                }
                AppEvent::DownloadProgress(progress) => {
                    if self.main.progress_overlay {
                        // Terminal events carry no percent; keep the bar at
                        // the last known fraction (or 100% on success)
                        // instead of snapping back to zero.
                        let mut percent = progress.percent.map(f32::from).or_else(|| {
                            let total = progress.total_bytes?;
                            (total > 0)
                                .then_some(progress.bytes_transferred as f32 / total as f32 * 100.0)
                        });
                        if progress.status == "Completed" {
                            percent = Some(100.0);
                        }
                        self.main.set_status(
                            format!("{}: {:.0}%", progress.status, percent.unwrap_or(0.0)),
                            percent,
                        );
                    }
                    for dialog in &mut self.dialogs {
                        if let crate::ui::dialogs::Dialog::SyncResults(results) = dialog {
                            results.apply_progress(&progress);
                        }
                    }
                    // A terminal event of one job must not open the dialog
                    // while the queue still has active rows (a run may
                    // contain many jobs). Every status is tracked so a retry
                    // of the same history id starts a fresh run.
                    let queue_idle = self.transfer_queue_idle();
                    if let Some(status) =
                        crate::ui::dialogs::sync_results::status_from(&progress.status)
                        && track_run(
                            &mut self.run_jobs,
                            &mut self.run_finished_shown,
                            &progress.job_id,
                            status,
                            queue_idle,
                        )
                    {
                        self.open_downloads_finished();
                    }
                }
                AppEvent::ShareConnected {
                    request_id,
                    share_id,
                    result,
                } => {
                    if request_id != self.share_request {
                        continue;
                    }
                    self.main.share_loading = false;
                    match result {
                        Ok(snapshot) => {
                            let snapshot = *snapshot;
                            self.main.pending_share_edit = None;
                            let name = snapshot
                                .shares
                                .iter()
                                .find(|share| share.id == snapshot.active_share_id)
                                .map(|share| share.name.clone())
                                .unwrap_or_default();
                            self.set_snapshot(snapshot);
                            self.main
                                .set_status(format!("Connected to {name}"), Some(100.0));
                        }
                        // The user saved or deleted the share while it was
                        // loading; the cancelled load is not a failure.
                        Err(error) if is_superseded_share_error(&error) => {}
                        Err(error) => {
                            self.main.pending_share_edit = Some(share_id.clone());
                            let attempted = self
                                .snapshot
                                .as_ref()
                                .and_then(|snapshot| {
                                    snapshot
                                        .shares
                                        .iter()
                                        .find(|share| share.id == share_id)
                                        .map(|share| share.name.clone())
                                })
                                .unwrap_or_else(|| "selected share".into());
                            let active = self.snapshot.as_ref().and_then(|snapshot| {
                                snapshot
                                    .shares
                                    .iter()
                                    .find(|share| share.id == snapshot.active_share_id)
                                    .map(|share| share.name.clone())
                            });
                            let guidance = crate::ui::main_window::describe_share_load_failure(
                                &attempted,
                                &error,
                                active.as_deref(),
                            );
                            self.main.set_status(
                                active.map_or_else(
                                    || "The share did not load.".to_owned(),
                                    |name| format!("Still showing \"{name}\". The requested share did not load."),
                                ),
                                Some(100.0),
                            );
                            self.toast(guidance, true);
                        }
                    }
                }
                AppEvent::ComparisonReady { request_id, result } => {
                    if request_id != self.comparison_request {
                        continue;
                    }
                    self.main.comparing = false;
                    match result {
                        Ok(outcome) => {
                            let rows = outcome.rows;
                            if let Some(snapshot) = &mut self.snapshot {
                                snapshot.comparison.clone_from(&rows);
                                snapshot.unchanged_cloud_paths = outcome.unchanged_cloud_paths;
                            }
                            self.refresh_trees();
                            if rows.is_empty() {
                                self.main
                                    .set_status("Everything is up to date", Some(100.0));
                            } else {
                                self.main.set_status("Comparison ready", Some(100.0));
                                self.dialogs.push(crate::ui::dialogs::Dialog::SyncPreview(
                                    crate::ui::dialogs::sync_preview::SyncPreviewState::new(&rows),
                                ));
                            }
                        }
                        Err(error) => self.main.set_status(error, Some(0.0)),
                    }
                }
                AppEvent::NetworkDiagnosticsReady { request_id, result } => {
                    if let Some(state) = self.settings_state_for_request(request_id) {
                        state.apply_network_diagnostics(request_id, result);
                    }
                }
                AppEvent::ProviderHealthReady { request_id, result } => {
                    if let Some(state) = self.settings_state_for_request(request_id) {
                        state.apply_provider_health(request_id, result);
                    }
                }
                AppEvent::FlareSolverrReady { request_id, result } => {
                    if let Some(state) = self.settings_state_for_request(request_id) {
                        state.apply_flare_result(request_id, result);
                    }
                }
                AppEvent::FogLinkEncrypted { request_id, result } => {
                    for dialog in &mut self.dialogs {
                        if let crate::ui::dialogs::Dialog::FogLink(state) = dialog
                            && state.request_id == request_id
                        {
                            state.busy = false;
                            state.request_id = 0;
                            state.result = match &result {
                                Ok(url) => format!("Encrypted FogLink URL: {url}"),
                                Err(error) => error.clone(),
                            };
                        }
                    }
                }
                AppEvent::AccountSaved { request_id, result } => {
                    let mut toast: Option<(String, bool)> = None;
                    let mut saved: Option<Vec<crate::model::Account>> = None;
                    let matching = self.dialogs.iter_mut().find_map(|dialog| match dialog {
                        crate::ui::dialogs::Dialog::Accounts(state) => {
                            let editor_match = state
                                .editor
                                .as_ref()
                                .is_some_and(|editor| editor.save_request == request_id);
                            let activation_match = state.activation_request != 0
                                && state.activation_request == request_id;
                            (editor_match || activation_match).then_some((state, editor_match))
                        }
                        _ => None,
                    });
                    if let Some((state, editor_match)) = matching {
                        state.busy = false;
                        state.activation_request = 0;
                        let pending_id = if editor_match {
                            state
                                .editor
                                .as_ref()
                                .map(|editor| editor.pending_id.clone())
                                .unwrap_or_default()
                        } else {
                            state.activation_id.take().unwrap_or_default()
                        };
                        match result {
                            Ok(accounts) => {
                                let account =
                                    accounts.iter().find(|account| account.id == pending_id);
                                let provider = account
                                    .map(|account| account.provider_name.clone())
                                    .unwrap_or_default();
                                let active = account.is_some_and(|account| account.is_active);
                                state.editor = None;
                                state.accounts.clone_from(&accounts);
                                state.selected_id = Some(pending_id);
                                saved = Some(accounts);
                                toast = Some((
                                    if active && !provider.is_empty() {
                                        format!("Connected to {provider}.")
                                    } else {
                                        "Account saved.".to_owned()
                                    },
                                    false,
                                ));
                            }
                            Err(error) => {
                                if let Some(editor) = &mut state.editor {
                                    editor.busy = false;
                                    editor.error = Some(error.clone());
                                }
                                toast = Some((error, true));
                            }
                        }
                    }
                    if let (Some(accounts), Some(snapshot)) = (saved, &mut self.snapshot) {
                        snapshot.accounts = accounts;
                    }
                    // A new or activated account changes the download routes;
                    // the combo boxes must not keep the old list.
                    if let Ok(service) = &self.service
                        && let Ok(routes) = service.list_routes()
                        && let Some(snapshot) = &mut self.snapshot
                    {
                        snapshot.routes = routes;
                    }
                    if let Some((message, error)) = toast {
                        self.toast(message, error);
                    }
                }
                AppEvent::LocalFolderChanged { request_id, result } => {
                    if request_id != self.local_folder_request {
                        continue;
                    }
                    match result {
                        Ok(snapshot) => {
                            let path = snapshot.local_folder_path.clone();
                            self.set_snapshot(*snapshot);
                            self.main.set_status(format!("Local folder: {path}"), None);
                        }
                        Err(error) => self.main.set_status(error, Some(0.0)),
                    }
                }
                AppEvent::CloudImportReady { request_id, result } => {
                    if request_id != self.cloud_import_request {
                        continue;
                    }
                    self.cloud_importing = false;
                    match result {
                        Ok(result) => {
                            let message = if result.message.is_empty() {
                                "Finished".to_owned()
                            } else {
                                result.message
                            };
                            self.toast(message, false);
                        }
                        Err(error) => self.toast(error, true),
                    }
                }
                AppEvent::TransfersStarted { request_id, result } => {
                    if request_id != self.transfers_request {
                        continue;
                    }
                    self.transfers_starting = false;
                    match result {
                        Ok(batch) => {
                            let queue = batch.queue;
                            let count = batch.submitted;
                            // Seed the run tracker with the jobs that are
                            // still active, so the "finished" dialog waits
                            // for every one of them instead of opening on the
                            // first terminal event.
                            for job in &queue {
                                if matches!(
                                    job.status,
                                    crate::model::DownloadJobStatus::Queued
                                        | crate::model::DownloadJobStatus::Downloading
                                ) {
                                    self.run_jobs.entry(job.id.clone()).or_insert(job.status);
                                }
                            }
                            for dialog in &mut self.dialogs {
                                if let crate::ui::dialogs::Dialog::SyncResults(results) = dialog {
                                    results.queue = queue.clone();
                                    results.update_progress_label();
                                }
                            }
                            self.main
                                .set_status(format!("{count} transfer(s) queued"), Some(0.0));
                        }
                        Err(error) => {
                            self.toast(error, true);
                            for dialog in &mut self.dialogs {
                                if let crate::ui::dialogs::Dialog::SyncResults(results) = dialog {
                                    results.progress_label = "Could not start transfers".into();
                                }
                            }
                        }
                    }
                }
                AppEvent::SettingsBackupExported { request_id, result } => {
                    let toast = match self.settings_state_for_request(request_id) {
                        Some(state) if request_id == state.backup_request => {
                            state.backup_exported(result)
                        }
                        _ => continue,
                    };
                    if let Some(message) = toast {
                        self.toast(message, false);
                    }
                }
                AppEvent::SettingsBackupPreviewed { request_id, result } => {
                    if let Some(state) = self.settings_state_for_request(request_id)
                        && request_id == state.backup_request
                    {
                        state.backup_previewed(result);
                    }
                }
                AppEvent::SettingsBackupImported { request_id, result } => {
                    let imported = match self.settings_state_for_request(request_id) {
                        Some(state) if request_id == state.backup_request => {
                            state.backup_imported(result)
                        }
                        _ => continue,
                    };
                    if let Some(snapshot) = imported {
                        crate::ui::dialogs::settings::apply_imported_snapshot(ctx, self, *snapshot);
                        let draft = self
                            .snapshot
                            .as_ref()
                            .map(|snapshot| snapshot.settings.clone())
                            .unwrap_or_default();
                        if let Some(state) = self.settings_state_for_request(request_id) {
                            state.draft = draft;
                        }
                        self.toast(
                            "Backup imported. Settings and account list are now active. Review the local folder if its location changed.",
                            false,
                        );
                    }
                }
            }
        }
    }

    fn settings_state_for_request(
        &mut self,
        request_id: u64,
    ) -> Option<&mut crate::ui::dialogs::settings::SettingsState> {
        self.dialogs.iter_mut().find_map(|dialog| match dialog {
            crate::ui::dialogs::Dialog::Settings(state) if state.matches_request(request_id) => {
                Some(state)
            }
            _ => None,
        })
    }

    /// Opens `DownloadsFinishedForm` for the run that just drained. Only the
    /// jobs seen in this run count; older rows kept in the queue are ignored.
    fn open_downloads_finished(&mut self) {
        use crate::model::DownloadJobStatus;
        let failed = self
            .run_jobs
            .values()
            .filter(|status| **status == DownloadJobStatus::Failed)
            .count();
        let directory = self
            .run_queue_directory()
            .or_else(|| {
                self.snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.local_folder_path.clone())
            })
            .unwrap_or_default();
        let message = if failed > 0 {
            format!("All downloads are finished.\nFailed: {failed}")
        } else {
            "All downloads are finished.".to_owned()
        };
        self.dialogs
            .push(crate::ui::dialogs::Dialog::DownloadsFinished(
                crate::ui::dialogs::downloads_finished::DownloadsFinishedState::new(
                    directory, message,
                ),
            ));
    }

    /// True when no transfer row is queued or downloading, so the current run
    /// really drained.
    fn transfer_queue_idle(&self) -> bool {
        use crate::model::DownloadJobStatus;
        self.dialogs.iter().all(|dialog| match dialog {
            crate::ui::dialogs::Dialog::SyncResults(results) => results.queue.iter().all(|job| {
                !matches!(
                    job.status,
                    DownloadJobStatus::Queued | DownloadJobStatus::Downloading
                )
            }),
            _ => true,
        })
    }

    /// A cancelled transfer leaves the queue without a terminal event; drop
    /// it from the run tracker so it cannot block the next finished dialog.
    pub(crate) fn note_transfer_cancelled(&mut self, id: &str) {
        self.run_jobs.remove(id);
        let queue_idle = self.transfer_queue_idle();
        if finished_run_pending(&self.run_jobs, self.run_finished_shown, queue_idle) {
            self.run_finished_shown = true;
            self.open_downloads_finished();
        }
    }

    /// Destination folder of a job from the current run, if the queue still
    /// knows it.
    fn run_queue_directory(&self) -> Option<String> {
        let service = self.service.as_ref().ok()?;
        let queue = service.list_queue().ok()?;
        queue
            .iter()
            .filter(|job| self.run_jobs.contains_key(&job.id))
            .find_map(|job| {
                let parent = crate::format::parent_directory(&job.save_path);
                (!parent.is_empty()).then_some(parent)
            })
    }
}

/// Tracks one transfer run from progress events. Returns true exactly once,
/// when the run drains. A new job after a finished run starts a fresh run.
fn is_superseded_share_error(error: &str) -> bool {
    // AppError::Validation is displayed with an "invalid input: " prefix.
    error.ends_with("Share loading was superseded.")
}

fn terminal_status(status: crate::model::DownloadJobStatus) -> bool {
    use crate::model::DownloadJobStatus;
    matches!(
        status,
        DownloadJobStatus::Completed | DownloadJobStatus::Skipped | DownloadJobStatus::Failed
    )
}

fn finished_run_pending(
    run_jobs: &std::collections::HashMap<String, crate::model::DownloadJobStatus>,
    shown: bool,
    queue_idle: bool,
) -> bool {
    !shown
        && !run_jobs.is_empty()
        && queue_idle
        && run_jobs.values().all(|status| terminal_status(*status))
}

fn track_run(
    run_jobs: &mut std::collections::HashMap<String, crate::model::DownloadJobStatus>,
    shown: &mut bool,
    job_id: &str,
    status: crate::model::DownloadJobStatus,
    queue_idle: bool,
) -> bool {
    match run_jobs.get(job_id) {
        // A never-seen id starts a run once the previous one is terminal.
        None if *shown => {
            run_jobs.clear();
            *shown = false;
        }
        // The same id going active again is a retry: keep the other jobs
        // that are still running but allow the finished dialog once more.
        Some(previous) if terminal_status(*previous) && !terminal_status(status) => {
            if run_jobs.values().all(|status| terminal_status(*status)) {
                run_jobs.clear();
            }
            *shown = false;
        }
        _ => {}
    }
    run_jobs.insert(job_id.to_owned(), status);
    if finished_run_pending(run_jobs, *shown, queue_idle) {
        *shown = true;
        return true;
    }
    false
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.system_dark = ctx.style().visuals.dark_mode;
        let dark = self.theme_mode == crate::model::ThemeMode::Dark
            || (self.theme_mode == crate::model::ThemeMode::System && self.system_dark);
        if ctx.style().visuals.dark_mode != dark {
            // The egui visuals can lag behind the app palette (for example
            // right after a runtime theme switch); reinstall them so native
            // widgets and dialogs match the window.
            theme::apply(ctx, self.theme_mode);
        }
        self.drain_events(ctx);
        let palette = self.palette();
        // Dialogs are shown before the main window so a click that opens one
        // cannot also be seen as a backdrop click by the new modal.
        ui::dialogs::show(self, ctx);
        let frame = egui::Frame::new()
            .fill(palette.window)
            .inner_margin(egui::Margin::ZERO);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui::main_window::show(self, ui);
        });
        let palette = self.palette();
        crate::widgets::toast::show(ctx, &mut self.toasts, &palette);
        self.show_busy(ctx);
    }
}

#[cfg(test)]
mod run_tests {
    use super::{finished_run_pending, track_run};
    use crate::model::DownloadJobStatus;
    use std::collections::HashMap;

    #[test]
    fn fast_terminal_events_from_one_batch_keep_all_its_results() {
        let mut jobs = HashMap::new();
        let mut shown = false;
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "first",
            DownloadJobStatus::Completed,
            false
        ));
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "second",
            DownloadJobStatus::Completed,
            true
        ));
        assert_eq!(jobs.len(), 2);
    }

    #[test]
    fn retrying_one_job_does_not_forget_another_active_job() {
        let mut jobs = HashMap::new();
        let mut shown = false;
        track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Downloading,
            true,
        );
        track_run(&mut jobs, &mut shown, "b", DownloadJobStatus::Failed, true);
        track_run(
            &mut jobs,
            &mut shown,
            "b",
            DownloadJobStatus::Downloading,
            true,
        );
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "b",
            DownloadJobStatus::Completed,
            true
        ));
        // "a" is still running: the finished dialog must wait for it.
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Completed,
            true
        ));
    }

    #[test]
    fn a_cancelled_job_does_not_block_the_next_finished_dialog() {
        let mut jobs = HashMap::from([("old".to_owned(), DownloadJobStatus::Downloading)]);
        assert!(!finished_run_pending(&jobs, false, true));
        jobs.remove("old");
        jobs.insert("retry".to_owned(), DownloadJobStatus::Completed);
        assert!(finished_run_pending(&jobs, false, true));
    }

    #[test]
    fn retrying_the_same_job_starts_a_fresh_run() {
        let mut jobs = HashMap::new();
        let mut shown = false;
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Downloading,
            true,
        ));
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Completed,
            true,
        ));
        // The same history id is retried: it must reopen the finished dialog.
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Downloading,
            true,
        ));
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Completed,
            true,
        ));
    }

    #[test]
    fn opens_once_when_the_run_drains_and_ignores_old_rows() {
        let mut jobs = HashMap::new();
        let mut shown = false;
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "old",
            DownloadJobStatus::Downloading,
            true,
        ));
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "old",
            DownloadJobStatus::Failed,
            true,
        ));
        assert!(shown);
        // A new run drops the retained old row and does not inherit its failure.
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "new",
            DownloadJobStatus::Downloading,
            true,
        ));
        assert_eq!(jobs.len(), 1);
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "new",
            DownloadJobStatus::Completed,
            true,
        ));
        // ...and a duplicate terminal event does not reopen the dialog.
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "new",
            DownloadJobStatus::Completed,
            true,
        ));
    }

    #[test]
    fn a_new_run_after_the_previous_one_resets_the_state() {
        let mut jobs = HashMap::new();
        let mut shown = false;
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Downloading,
            true,
        ));
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Completed,
            true,
        ));
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "b",
            DownloadJobStatus::Downloading,
            true,
        ));
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "b",
            DownloadJobStatus::Failed,
            true,
        ));
    }

    #[test]
    fn waits_for_the_whole_queue_before_opening() {
        let mut jobs = HashMap::new();
        let mut shown = false;
        // One job finished, but the queue still has active rows.
        assert!(!track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Completed,
            false,
        ));
        assert!(!shown);
        // The queue drained: the pending terminal event now opens it.
        assert!(track_run(
            &mut jobs,
            &mut shown,
            "a",
            DownloadJobStatus::Completed,
            true,
        ));
        assert!(shown);
    }
}
