//! `DownloadsFinishedForm`: "Close" / "Open folder" after the queue drains.

use eframe::egui::{self, RichText};

use crate::app::App;

pub struct DownloadsFinishedState {
    /// Distinguishes stacked instances of this dialog (they share one id
    /// otherwise, and a click would reach both).
    pub instance_id: u64,
    pub directory: String,
    pub message: String,
}

impl DownloadsFinishedState {
    pub fn new(directory: String, message: String) -> Self {
        Self {
            instance_id: crate::ui::dialogs::next_dialog_instance(),
            directory,
            message,
        }
    }
}

pub fn show(ctx: &egui::Context, app: &mut App, state: &mut DownloadsFinishedState) -> bool {
    let p = app.palette();
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new(("downloads-finished", state.instance_id))).show(
        ctx,
        |ui| {
            ui.set_width(380.0);
            crate::ui::dialogs::right_aligned_row(ui, |ui| {
                if crate::ui::dialogs::close_button(ui, &p) {
                    keep = false;
                }
            });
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
        },
    );
    if modal.should_close() {
        keep = false;
    }
    keep
}
