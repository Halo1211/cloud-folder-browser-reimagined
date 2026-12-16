//! Filter bar (`MainForm.BuildFilterBar`): search, date range, flat list and
//! the selected-files label.

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    ui::{place_widget, row_cells, text_width},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let selected = app.main.selected_label();
    let from_label = text_width(ui, "From", 13.5);
    let to_label = text_width(ui, "To", 13.5);
    let flat_width = text_width(ui, "Flat list", 13.5) + 24.0;
    let selected_width = text_width(ui, &selected, 12.0) + 2.0;
    let cells = row_cells(
        ui,
        28.0,
        &[from_label, 88.0, to_label, 88.0, flat_width, selected_width],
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
        egui::Label::new(RichText::new("From").color(p.text)),
    );
    let from = place_widget(ui, cells[2], TextEdit::singleline(&mut app.main.from_date));
    let _ = place_widget(
        ui,
        cells[3],
        egui::Label::new(RichText::new("To").color(p.text)),
    );
    let to = place_widget(ui, cells[4], TextEdit::singleline(&mut app.main.to_date));
    let flat = place_widget(
        ui,
        cells[5],
        egui::Checkbox::new(&mut app.main.flat, "Flat list"),
    );
    let _ = place_widget(
        ui,
        cells[6],
        egui::Label::new(RichText::new(selected).color(p.muted).size(12.0)),
    );
    if search.changed() || from.changed() || to.changed() || flat.changed() {
        app.main.apply_tree_options();
    }
}
