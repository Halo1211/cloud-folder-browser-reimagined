//! Compare / status bar (`MainForm.BuildCompareBar`).

use eframe::egui::{self, RichText};

use crate::{
    app::App,
    ui::{place, place_widget, primary_button, row_cells, subtle_button, text_width},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let row_height = (ui.available_height() - 8.0).clamp(24.0, 42.0);
    let overlay_width = text_width(ui, "Progress overlay", 13.5) + 24.0;
    let changed_width = text_width(ui, "Only changed files", 13.5) + 24.0;
    // Keep a readable status line: shrink the three buttons proportionally
    // instead of letting the status label collapse to a few characters.
    let inner = ui.available_width();
    let gap_total = 8.0 * 5.0;
    let status_min = 180.0_f32.min(inner * 0.3);
    let design = [220.0_f32, 144.0, 174.0];
    let design_total: f32 = design.iter().sum();
    let button_space = (inner - overlay_width - changed_width - gap_total - status_min).max(0.0);
    let scale = (button_space / design_total).min(1.0);
    let buttons = design.map(|width| width * scale);
    let cells = row_cells(
        ui,
        row_height,
        &[
            overlay_width,
            changed_width,
            buttons[0],
            buttons[1],
            buttons[2],
        ],
        8.0,
    );
    let _ = place_widget(
        ui,
        cells[0],
        egui::Label::new(RichText::new(&app.main.status).color(p.muted)).truncate(),
    );
    let overlay = place_widget(
        ui,
        cells[1],
        egui::Checkbox::new(&mut app.main.progress_overlay, "Progress overlay"),
    );
    let only_changed = place_widget(
        ui,
        cells[2],
        egui::Checkbox::new(&mut app.main.only_changed, "Only changed files"),
    );
    if place_widget(ui, cells[3], primary_button("Download history", &p)).clicked() {
        let dialog = crate::ui::dialogs::Dialog::DownloadHistory(
            crate::ui::dialogs::download_history::DownloadHistoryState::new(app),
        );
        app.dialogs.push(dialog);
    }
    if place_widget(ui, cells[4], subtle_button("Open results", &p)).clicked() {
        let dialog = crate::ui::dialogs::Dialog::SyncResults(
            crate::ui::dialogs::sync_results::SyncResultsState::new(app),
        );
        app.dialogs.push(dialog);
    }
    let comparing = app.main.comparing;
    place(ui, cells[5], |ui| {
        if ui
            .add_enabled(!comparing, primary_button("Compare folders", &p))
            .clicked()
        {
            compare_folders(app);
        }
    });
    if overlay.changed() {
        save_progress_overlay(app);
    }
    if only_changed.changed() {
        app.refresh_trees();
    }

    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, p.surface_raised);
    if let Some(percent) = app.main.status_percent {
        let mut fill = rect;
        fill.set_width(rect.width() * (percent.clamp(0.0, 100.0) / 100.0));
        ui.painter().rect_filled(fill, 2.0, p.accent);
    }
}

fn compare_folders(app: &mut App) {
    let paths = app.main.cloud_tree.checked_file_paths();
    if paths.is_empty() {
        app.main.set_status("No files selected", Some(100.0));
        return;
    }
    let token = app.comparison_request + 1;
    let error = match &app.service {
        Ok(service) => {
            service.spawn_compare_folders(paths, token);
            None
        }
        Err(error) => Some(error.clone()),
    };
    match error {
        Some(error) => app.main.set_status(error, Some(0.0)),
        None => {
            app.comparison_request = token;
            app.main.comparing = true;
            app.main.set_status("Preparing comparison.", Some(0.0));
        }
    }
}

fn save_progress_overlay(app: &mut App) {
    let Some(snapshot) = &mut app.snapshot else {
        return;
    };
    let mut settings = snapshot.settings.clone();
    settings.use_progress_bar = app.main.progress_overlay;
    let result = match &app.service {
        Ok(service) => service.save_settings(settings),
        Err(error) => Err(crate::error::AppError::Validation(error.clone())),
    };
    match result {
        Ok(settings) => snapshot.settings = settings,
        Err(error) => app
            .main
            .set_status(format!("Could not save the setting: {error}"), Some(0.0)),
    }
}
