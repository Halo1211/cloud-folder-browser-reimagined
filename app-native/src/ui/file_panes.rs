//! Cloud files / Local files panes (`MainForm.BuildFileWorkspace`).

use eframe::egui::{self, RichText};

use crate::{
    app::App,
    theme::Palette,
    ui::{place, section_box},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let height = ui.available_height();
    let width = (ui.available_width() - 16.0) / 2.0;
    ui.horizontal(|ui| {
        section_box(
            ui,
            egui::vec2(width, height),
            &p,
            egui::vec2(0.0, 0.0),
            |ui| {
                pane(
                    ui,
                    &p,
                    "Cloud files",
                    "Connect to a cloud share to browse its files.",
                );
            },
        );
        ui.add_space(16.0);
        section_box(
            ui,
            egui::vec2(width, height),
            &p,
            egui::vec2(0.0, 0.0),
            |ui| {
                pane(
                    ui,
                    &p,
                    "Local files",
                    "Choose a local folder to compare with the cloud.",
                );
            },
        );
    });
}

fn pane(ui: &mut egui::Ui, p: &Palette, title: &str, empty: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.surface);
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0_f32, p.border),
    );
    place(ui, rect.shrink2(egui::vec2(12.0, 0.0)), |ui| {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(title).size(14.0).strong().color(p.text));
        });
    });
    let body = ui.available_rect_before_wrap();
    place(ui, body, |ui| {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(empty).size(12.5).color(p.muted));
        });
    });
}
