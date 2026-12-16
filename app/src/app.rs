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
    pub(crate) last_event: Option<AppEvent>,
    pub(crate) service: Result<AppService, String>,
    pub(crate) snapshot: Option<Snapshot>,
    pub(crate) main: MainWindowState,
    pub(crate) dialogs: Vec<ui::dialogs::Dialog>,
    pub(crate) credential: Option<ui::dialogs::credential::CredentialState>,
    pub(crate) toasts: Vec<Toast>,
    pub(crate) busy: Option<String>,
}

impl App {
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
            last_event: None,
            service,
            snapshot,
            main,
            dialogs: Vec::new(),
            credential: None,
            toasts: Vec::new(),
            busy: None,
        }
    }

    /// Queues a transient message in the bottom-right corner.
    pub fn toast(&mut self, message: impl Into<String>, error: bool) {
        self.toasts.push(Toast::new(message, error));
    }

    /// Shows the blocking indicator with `message`.
    pub fn set_busy(&mut self, message: Option<String>) {
        self.busy = message;
    }

    fn show_busy(&self, ctx: &egui::Context) {
        let Some(message) = &self.busy else {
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
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.theme_mode = mode;
            snapshot.settings.theme_mode = mode;
        }
        if let Ok(service) = &self.service {
            let _ = service.set_theme_mode(mode);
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
            let cloud = crate::changed_only::changed_only_tree(
                &snapshot.cloud_tree,
                &snapshot.comparison,
                self.main.only_changed,
            );
            self.main.cloud_tree.set_data(&cloud, true, true);
            self.main
                .local_tree
                .set_data(&snapshot.local_tree, false, true);
        }
        self.main.apply_tree_options();
    }

    pub(crate) fn drain_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            self.last_event = Some(event.clone());
            match event {
                AppEvent::CredentialRequest(request) => {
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
                        let percent = progress.percent.map_or(0.0, f32::from);
                        self.main.set_status(
                            format!("{}: {percent:.0}%", progress.status),
                            Some(percent),
                        );
                    }
                    let mut finished = false;
                    for dialog in &mut self.dialogs {
                        if let crate::ui::dialogs::Dialog::SyncResults(results) = dialog {
                            results.apply_progress(&progress);
                            finished = results.all_finished();
                        }
                    }
                    if finished
                        && !self.dialogs.iter().any(|dialog| {
                            matches!(dialog, crate::ui::dialogs::Dialog::DownloadsFinished(_))
                        })
                    {
                        let state =
                            crate::ui::dialogs::downloads_finished::DownloadsFinishedState::new(
                                self,
                            );
                        self.dialogs
                            .push(crate::ui::dialogs::Dialog::DownloadsFinished(state));
                    }
                }
                AppEvent::ShareConnected { share_id, result } => {
                    self.busy = None;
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
                AppEvent::ComparisonReady(result) => {
                    self.busy = None;
                    self.main.comparing = false;
                    match result {
                        Ok(rows) => {
                            if let Some(snapshot) = &mut self.snapshot {
                                snapshot.comparison.clone_from(&rows);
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
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.system_dark = ctx.style().visuals.dark_mode;
        self.drain_events();
        let palette = self.palette();
        // Dialogs are shown before the main window so a click that opens one
        // cannot also be seen as a backdrop click by the new modal.
        ui::dialogs::show(self, ctx);
        let frame = egui::Frame::new().fill(palette.window);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui::main_window::show(self, ui);
        });
        let palette = self.palette();
        crate::widgets::toast::show(ctx, &mut self.toasts, &palette);
        self.show_busy(ctx);
    }
}
