//! Filter bar (`MainForm.BuildFilterBar`): search, date range, flat list and
//! the selected-files label.

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    ui::{place_widget, row_cells, text_width},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let compact = crate::ui::main_window::compact(ui);
    let row_height = if compact { 28.0 } else { 32.0 };
    let selected = app.main.selected_label();
    let from_label = text_width(ui, "From", 13.5);
    let to_label = text_width(ui, "To", 13.5);
    let flat_width = text_width(ui, "Flat list", 13.5) + 24.0;
    let selected_width = text_width(ui, &selected, 12.0) + 2.0;
    let cells = row_cells(
        ui,
        row_height,
        &[
            from_label,
            142.0,
            to_label,
            142.0,
            flat_width,
            selected_width,
        ],
        8.0,
    );
    let search = place_widget(
        ui,
        cells[0],
        TextEdit::singleline(&mut app.main.filter).hint_text("Search cloud files by name"),
    );
    let _ = place_widget(
        ui,
        cells[1],
        egui::Label::new(RichText::new("From").color(p.muted)),
    );
    let mut from = date_or_today(&app.main.from_date);
    if place_widget(ui, cells[2], egui_extras::DatePickerButton::new(&mut from)).changed() {
        app.main.from_date = from.format("%Y-%m-%d").to_string();
    }
    let _ = place_widget(
        ui,
        cells[3],
        egui::Label::new(RichText::new("To").color(p.muted)),
    );
    let mut to = date_or_today(&app.main.to_date);
    if place_widget(ui, cells[4], egui_extras::DatePickerButton::new(&mut to)).changed() {
        app.main.to_date = to.format("%Y-%m-%d").to_string();
    }
    let flat = place_widget(
        ui,
        cells[5],
        egui::Checkbox::new(&mut app.main.flat, "Flat list"),
    );
    let _ = place_widget(
        ui,
        cells[6],
        egui::Label::new(RichText::new(selected).color(p.muted).size(12.0)).truncate(),
    );
    if search.changed() || flat.changed() {
        app.main.apply_tree_options();
    }
}

fn date_or_today(value: &str) -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .unwrap_or_else(|_| chrono::Local::now().date_naive())
}
