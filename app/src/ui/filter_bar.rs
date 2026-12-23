//! Filter bar (`MainForm.BuildFilterBar`): search, date range, flat list and
//! the selected-files label.

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    ui::{CheckboxStyle, flex_row, place_with_layout, text_width, win_checkbox},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let compact = crate::ui::main_window::compact(ui);
    let row_height = if compact { 28.0 } else { 31.0 };
    let selected = app.main.selected_label();
    let from_label = text_width(ui, "From", 13.5);
    let to_label = text_width(ui, "To", 13.5);
    let selected_width = if compact { 120.0 } else { 182.0 };
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_height),
        egui::Sense::hover(),
    );
    // Measured from the reference screenshot at 1440: the search field ends
    // 16 px before its cell, then 34 px, "From", 11, picker 142, 18, "To", 13,
    // picker 142, 13, flat list, 5, selected label.
    let cells = flex_row(
        row,
        &[
            (34.0, from_label),
            (11.0, 142.0),
            (18.0, to_label),
            (13.0, 142.0),
            (13.0, if compact { 96.0 } else { 116.0 }),
            (5.0, selected_width),
        ],
        90.0,
    );
    let search_rect = cells[0].with_max_x((cells[0].right() - 16.0).max(cells[0].left()));
    let search = place_with_layout(
        ui,
        search_rect,
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.add_sized(
                search_rect.size(),
                TextEdit::singleline(&mut app.main.filter).hint_text("Search cloud files by name"),
            )
        },
    );
    let centered = egui::Layout::left_to_right(egui::Align::Center);
    place_with_layout(ui, cells[1], centered, |ui| {
        ui.add(egui::Label::new(RichText::new("From").color(p.muted)));
    });
    let mut filter_changed = search.changed();
    let mut from = date_or_today(&app.main.from_date);
    if date_picker(ui, cells[2], &mut from, "from-date").changed() {
        app.main.from_date = from.format("%Y-%m-%d").to_string();
        filter_changed = true;
    }
    place_with_layout(ui, cells[3], centered, |ui| {
        ui.add(egui::Label::new(RichText::new("To").color(p.muted)));
    });
    let mut to = date_or_today(&app.main.to_date);
    if date_picker(ui, cells[4], &mut to, "to-date").changed() {
        app.main.to_date = to.format("%Y-%m-%d").to_string();
        filter_changed = true;
    }
    let flat = win_checkbox(
        ui,
        cells[5],
        &mut app.main.flat,
        "Flat list",
        CheckboxStyle::Flat,
        &p,
    );
    filter_changed |= flat.clicked();
    place_with_layout(ui, cells[6], centered, |ui| {
        ui.add(egui::Label::new(RichText::new(selected).color(p.muted).size(12.0)).truncate());
    });
    if filter_changed {
        app.main.apply_tree_options();
    }
}

/// The WinForms DateTimePicker stayed light in dark mode, so the reference
/// shows a white field with dark text and a grey dropdown mark.
fn date_picker(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    date: &mut chrono::NaiveDate,
    id_salt: &str,
) -> egui::Response {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x8d, 0x8d, 0x8d)),
        egui::StrokeKind::Inside,
    );
    // The dropdown mark at the right edge: the reference shows a thin mark
    // there, but a bare vertical line reads as a rendering artifact (and it
    // poked past the field's bottom border), so draw the chevron the mark
    // stands for - fully inside the field.
    let mark = egui::pos2(rect.right() - 9.0, rect.center().y);
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(mark.x - 3.5, mark.y - 2.0),
            egui::pos2(mark.x + 3.5, mark.y - 2.0),
            egui::pos2(mark.x, mark.y + 2.5),
        ],
        egui::Color32::from_rgb(0x33, 0x33, 0x33),
        egui::Stroke::NONE,
    ));
    let inner = rect.shrink2(egui::vec2(2.0, 0.0));
    place_with_layout(
        ui,
        inner,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // The theme forces a text colour on every widget; the picker is a
            // white native-style field, so it needs dark text of its own.
            // The popup inherits this scope style, so its frame is made light
            // too - otherwise black text would sit on a dark popup.
            ui.visuals_mut().override_text_color = Some(egui::Color32::BLACK);
            ui.visuals_mut().window_fill = egui::Color32::WHITE;
            ui.visuals_mut().panel_fill = egui::Color32::WHITE;
            ui.visuals_mut().extreme_bg_color = egui::Color32::WHITE;
            let widgets = &mut ui.style_mut().visuals.widgets;
            for visuals in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
                &mut widgets.open,
            ] {
                visuals.bg_fill = egui::Color32::TRANSPARENT;
                visuals.weak_bg_fill = egui::Color32::TRANSPARENT;
                visuals.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
                visuals.bg_stroke = egui::Stroke::NONE;
            }
            ui.style_mut()
                .text_styles
                .insert(egui::TextStyle::Button, egui::FontId::proportional(11.0));
            ui.add_sized(
                ui.available_size(),
                egui_extras::DatePickerButton::new(date)
                    // Both pickers live in identically shaped child UIs, so
                    // they need distinct persistent ids.
                    .id_salt(id_salt)
                    // The reference picker has no leading calendar icon.
                    .show_icon(false),
            )
        },
    )
}

fn date_or_today(value: &str) -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .unwrap_or_else(|_| chrono::Local::now().date_naive())
}
