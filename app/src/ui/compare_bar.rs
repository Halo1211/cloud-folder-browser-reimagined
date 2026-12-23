//! Compare / status bar (`MainForm.BuildCompareBar`).

use eframe::egui::{self, RichText};

use crate::{
    app::App,
    ui::{place, place_widget, place_with_layout},
};

fn lerp_color(from: egui::Color32, to: egui::Color32, amount: f32) -> egui::Color32 {
    let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - amount) + f32::from(b) * amount).round() as u8;
    egui::Color32::from_rgb(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
    )
}

/// The compare bar buttons use Segoe UI Semibold (9.5F Bold in the designer).
fn compare_primary(text: &str, p: &crate::theme::Palette) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text)
            .family(crate::theme::fonts::semibold_family())
            .color(p.accent_text),
    )
    .fill(p.accent)
    .stroke(egui::Stroke::new(1.0_f32, p.accent_hover))
}

fn compare_subtle(text: &str, p: &crate::theme::Palette) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text)
            .family(crate::theme::fonts::semibold_family())
            .color(p.muted),
    )
    .fill(p.surface_raised)
    .stroke(egui::Stroke::new(1.0_f32, p.border))
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let row_height = (ui.available_height() - 4.0).clamp(24.0, 56.0);
    let inner_width = ui.available_width();
    let (row, _) =
        ui.allocate_exact_size(egui::vec2(inner_width, row_height), egui::Sense::hover());
    // Measured from the reference screenshot: the status keeps the rest,
    // then the two checkbox columns (190, 194) sit edge to edge, followed by
    // the three buttons 212/136/174 with 8 px between them.
    let design = [190.0_f32, 194.0, 212.0, 8.0, 136.0, 8.0, 174.0];
    let fixed: f32 = design.iter().sum();
    // Keep the whole status message visible when it can be: the fixed columns
    // shrink a little instead of truncating it right next to the checkbox.
    let status_min =
        (crate::ui::text_width(ui, &app.main.status, 13.0) + 30.0).min(inner_width * 0.45);
    let scale = if inner_width >= fixed + status_min {
        1.0
    } else {
        ((inner_width - status_min).max(0.0) / fixed).min(1.0)
    };
    let mut x = row.left();
    let mut cell = |width: f32| {
        let rect =
            egui::Rect::from_min_size(egui::pos2(x, row.top()), egui::vec2(width, row.height()));
        x += width;
        rect
    };
    let status = cell((inner_width - fixed * scale).max(0.0));
    let overlay_cell = cell(design[0] * scale);
    let changed_cell = cell(design[1] * scale);
    let download_cell = cell(design[2] * scale);
    let _gap = cell(design[3] * scale);
    let results_cell = cell(design[4] * scale);
    let _gap = cell(design[5] * scale);
    let compare_cell = cell(design[6] * scale);

    let centered = egui::Layout::left_to_right(egui::Align::Center);
    // A little breathing room before the checkbox: the status line truncates
    // with an ellipsis and must not touch the next control.
    let status_text = egui::Rect::from_min_max(
        status.min + egui::vec2(7.0, 0.0),
        status.max - egui::vec2(10.0, 0.0),
    );
    place_with_layout(ui, status_text, centered, |ui| {
        ui.add(egui::Label::new(RichText::new(&app.main.status).color(p.muted)).truncate());
    });
    let overlay = crate::ui::win_checkbox(
        ui,
        overlay_cell,
        &mut app.main.progress_overlay,
        "Progress overlay",
        crate::ui::CheckboxStyle::Themed,
        &p,
    );
    let only_changed = crate::ui::win_checkbox(
        ui,
        changed_cell,
        &mut app.main.only_changed,
        "Only changed files",
        crate::ui::CheckboxStyle::Themed,
        &p,
    );
    if place_widget(ui, download_cell, compare_primary("Download history", &p)).clicked() {
        let dialog = crate::ui::dialogs::Dialog::DownloadHistory(
            crate::ui::dialogs::download_history::DownloadHistoryState::new(app),
        );
        app.dialogs.push(dialog);
    }
    if place_widget(ui, results_cell, compare_subtle("Open results", &p)).clicked() {
        let dialog = crate::ui::dialogs::Dialog::SyncResults(
            crate::ui::dialogs::sync_results::SyncResultsState::new(app),
        );
        app.dialogs.push(dialog);
    }
    let comparing = app.main.comparing;
    // The reference disables Compare folders while nothing is checked and
    // while a share is still loading (the old tree is still on screen, so a
    // comparison could run against the previous share).
    // `selected_files` is maintained when checks change, so the tree does not
    // have to be walked on every frame just to know whether it is empty.
    let can_compare = app.main.selected_files > 0 && !app.main.share_loading;
    if can_compare && !comparing {
        if place_widget(ui, compare_cell, compare_primary("Compare folders", &p)).clicked() {
            compare_folders(app);
        }
    } else {
        place(ui, compare_cell, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(compare_cell.size(), egui::Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, false, "Compare folders")
            });
            response.on_hover_text("Check files to compare");
            let painter = ui.painter();
            // The reference keeps the accent fill, only dimmed; parity wins
            // over the usual "disabled looks neutral" rule here.
            painter.rect_filled(rect, 6.0, lerp_color(p.accent, p.surface, 0.26));
            painter.rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(1.0_f32, p.border),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Compare folders",
                egui::FontId::new(13.0, crate::theme::fonts::semibold_family()),
                p.accent_text,
            );
        });
    }
    if overlay.changed() {
        app.main.overlay_dirty = true;
        save_progress_overlay(app);
    }
    if only_changed.changed() {
        app.refresh_trees();
    }

    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, p.surface_raised);
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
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
            service.spawn_compare_folders(paths, app.main.only_changed, token);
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
        Ok(settings) => {
            snapshot.settings = settings;
            app.main.overlay_dirty = false;
        }
        Err(error) => app
            .main
            .set_status(format!("Could not save the setting: {error}"), Some(0.0)),
    }
}
