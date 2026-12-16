//! `DownloadsFinishedForm`: "Close" / "Open folder" after the queue drains.

use eframe::egui::{self, RichText};

use crate::app::App;

pub struct DownloadsFinishedState {
    pub directory: String,
    pub message: String,
}

impl DownloadsFinishedState {
    pub fn new(app: &App) -> Self {
        Self {
            directory: app.main.local_path.clone(),
            message: "All downloads are finished.".into(),
        }
    }
}

pub fn show(ctx: &egui::Context, app: &mut App, state: &mut DownloadsFinishedState) -> bool {
    let p = app.palette();
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new("downloads-finished")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(&state.message).color(p.text));
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(crate::ui::subtle_button("Close", &p)).clicked() {
                keep = false;
            }
            if ui
                .add(crate::ui::primary_button("Open folder", &p))
                .clicked()
            {
                crate::ui::open_external(&state.directory);
                keep = false;
            }
        });
    });
    if modal.should_close() {
        keep = false;
    }
    keep
}
