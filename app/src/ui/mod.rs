//! Shared widget helpers and the main window modules.

pub mod compare_bar;
pub mod dialogs;
pub mod file_panes;
pub mod filter_bar;
pub mod header;
pub mod main_window;
pub mod source_bar;

use egui::{Button, Color32, RichText, Stroke};

use crate::theme::Palette;

/// Accent-filled button (WinForms `btn-primary`).
pub fn primary_button(text: &str, p: &Palette) -> Button<'static> {
    Button::new(RichText::new(text).color(p.accent_text))
        .fill(p.accent)
        .stroke(Stroke::new(1.0_f32, p.accent))
}

/// Raised grey button (WinForms `btn-subtle`).
pub fn subtle_button(text: &str, p: &Palette) -> Button<'static> {
    Button::new(RichText::new(text).color(p.text))
        .fill(p.surface_raised)
        .stroke(Stroke::new(1.0_f32, p.border))
}

/// Borderless header button (WinForms `btn-ghost`).
pub fn ghost_button(text: &str, p: &Palette) -> Button<'static> {
    Button::new(RichText::new(text).color(p.text))
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, Color32::TRANSPARENT))
}

/// Fixed-size surface box with the WinForms `FixedSingle` frame border.
pub fn section_box(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    p: &Palette,
    padding: egui::Vec2,
    add: impl FnOnce(&mut egui::Ui),
) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.surface);
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, p.frame_border),
        egui::StrokeKind::Inside,
    );
    let inner = egui::Rect::from_min_max(rect.min + padding, rect.max - padding);
    place(ui, inner, add);
}

/// Opens a URL or folder with the platform shell.
pub fn open_external(target: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(target).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(target).spawn();
}

/// Splits the next row of `height` into one flexible cell followed by fixed
/// cells, the way the WinForms designer lays out a row.
pub fn row_cells(ui: &mut egui::Ui, height: f32, fixed: &[f32], gap: f32) -> Vec<egui::Rect> {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let mut widths = fixed.to_vec();
    let requested: f32 = widths.iter().sum::<f32>() + gap * fixed.len() as f32;
    // Never overflow the row: on very narrow windows (150% zoom, minimum
    // size) scale the fixed cells down instead of pushing them off-screen.
    if requested > rect.width() && requested > 0.0 {
        let scale = rect.width() / requested;
        for width in &mut widths {
            *width *= scale;
        }
    }
    let fixed_total: f32 = widths.iter().sum::<f32>() + gap * fixed.len() as f32;
    let flex = (rect.width() - fixed_total).max(0.0);
    let mut cells = Vec::with_capacity(fixed.len() + 1);
    let mut x = rect.left();
    cells.push(egui::Rect::from_min_size(
        egui::pos2(x, rect.top()),
        egui::vec2(flex, height),
    ));
    x += flex;
    for &width in &widths {
        x += gap;
        cells.push(egui::Rect::from_min_size(
            egui::pos2(x, rect.top()),
            egui::vec2(width, height),
        ));
        x += width;
    }
    cells
}

/// Runs `add` inside an exact rectangle without moving the parent cursor.
pub fn place(ui: &mut egui::Ui, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    place_with_layout(ui, rect, egui::Layout::top_down(egui::Align::Min), add);
}

/// Like [`place`], with an explicit layout for the child.
pub fn place_with_layout(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    layout: egui::Layout,
    add: impl FnOnce(&mut egui::Ui),
) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    add(&mut child);
}

/// Adds `widget` at an exact rectangle without moving the parent cursor.
pub fn place_widget(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    widget: impl egui::Widget,
) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.add_sized(rect.size(), widget)
}

/// Width of `text` at `size` points, for sizing cells like the designer.
pub fn text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(size),
            egui::Color32::BLACK,
        )
        .size()
        .x
}
