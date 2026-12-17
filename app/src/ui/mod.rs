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
        .stroke(Stroke::new(1.0_f32, p.accent_hover))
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
    padding: egui::Margin,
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
    let inner = egui::Rect::from_min_max(
        rect.min + egui::vec2(f32::from(padding.left), f32::from(padding.top)),
        rect.max - egui::vec2(f32::from(padding.right), f32::from(padding.bottom)),
    );
    place(ui, inner, add);
}

/// Splits `rect` into one flexible cell followed by fixed cells that never
/// overflow it. Covered by unit tests at the end of this module.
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
    split_cells(rect, fixed, gap)
}

/// Splits `rect` into one flexible cell followed by fixed cells that never
/// overflow it, even on very narrow windows (150% zoom, minimum size).
pub fn split_cells(rect: egui::Rect, fixed: &[f32], gap: f32) -> Vec<egui::Rect> {
    let mut widths = fixed.to_vec();
    let gap_total = gap * fixed.len() as f32;
    let available_for_cells = (rect.width() - gap_total).max(0.0);
    let widths_sum: f32 = widths.iter().sum();
    if widths_sum > available_for_cells && widths_sum > 0.0 {
        let scale = available_for_cells / widths_sum;
        for width in &mut widths {
            *width *= scale;
        }
    }
    let fixed_total: f32 = widths.iter().sum::<f32>() + gap_total;
    let flex = (rect.width() - fixed_total).max(0.0);
    let mut cells = Vec::with_capacity(fixed.len() + 1);
    let mut x = rect.left();
    cells.push(egui::Rect::from_min_size(
        egui::pos2(x, rect.top()),
        egui::vec2(flex, rect.height()),
    ));
    x += flex;
    for &width in &widths {
        x += gap;
        cells.push(egui::Rect::from_min_size(
            egui::pos2(x, rect.top()),
            egui::vec2(width, rect.height()),
        ));
        x += width;
    }
    cells
}

/// Splits `rect` into a flexible first cell followed by fixed cells with
/// explicit gaps, shrinking the fixed run when the row is narrower than
/// `min_flex` + the design. Returns the flex cell first.
pub fn flex_row(rect: egui::Rect, cells: &[(f32, f32)], min_flex: f32) -> Vec<egui::Rect> {
    let total: f32 = cells.iter().map(|(gap, width)| gap + width).sum();
    let scale = if rect.width() - min_flex >= total || total <= 0.0 {
        1.0
    } else {
        ((rect.width() - min_flex).max(0.0) / total).min(1.0)
    };
    let flex = (rect.width() - total * scale).max(0.0);
    let mut out = Vec::with_capacity(cells.len() + 1);
    out.push(egui::Rect::from_min_size(
        rect.min,
        egui::vec2(flex, rect.height()),
    ));
    let mut x = rect.left() + flex;
    for (gap, width) in cells {
        x += gap * scale;
        out.push(egui::Rect::from_min_size(
            egui::pos2(x, rect.top()),
            egui::vec2(width * scale, rect.height()),
        ));
        x += width * scale;
    }
    out
}

/// Checkbox look of the reference screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckboxStyle {
    /// Windows 11 themed control (compare bar): 20 px rounded box, accent
    /// blue when checked.
    Themed,
    /// Classic `FlatStyle.Flat` control (filter bar): white 14 px box.
    Flat,
}

/// Accent of the native Windows checkbox in the reference screenshot.
const WINDOWS_CHECKBOX_ACCENT: Color32 = Color32::from_rgb(0x00, 0x5f, 0xb8);

/// WinForms-looking checkbox drawn inside `rect`: the box is vertically
/// centred and the label follows it with the reference gap.
pub fn win_checkbox(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    checked: &mut bool,
    label: &str,
    style: CheckboxStyle,
    p: &Palette,
) -> egui::Response {
    let (box_size, gap) = match style {
        CheckboxStyle::Themed => (20.0, 11.0),
        CheckboxStyle::Flat => (14.0, 19.0),
    };
    let mut response = ui.interact(
        rect,
        ui.id().with(("bar-check", label)),
        egui::Sense::click(),
    );
    if response.clicked() {
        *checked = !*checked;
        // Callers watch `.changed()` to persist the setting / refresh views.
        response.mark_changed();
    }
    // Report the real state: egui announces a Checkbox without `selected`
    // as mixed, which would hide the difference between on and off.
    let checked_now = *checked;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, checked_now, label)
    });
    let box_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + box_size / 2.0, rect.center().y - 2.0),
        egui::vec2(box_size, box_size),
    );
    let painter = ui.painter();
    match style {
        CheckboxStyle::Themed => {
            if *checked {
                painter.rect_filled(box_rect, 4.0, WINDOWS_CHECKBOX_ACCENT);
                check_mark(painter, box_rect, Color32::WHITE);
            } else {
                painter.rect(
                    box_rect,
                    4.0,
                    p.surface,
                    egui::Stroke::new(1.0_f32, p.frame_border),
                    egui::StrokeKind::Inside,
                );
            }
        }
        CheckboxStyle::Flat => {
            painter.rect(
                box_rect,
                0.0,
                Color32::WHITE,
                egui::Stroke::new(1.0_f32, p.frame_border),
                egui::StrokeKind::Inside,
            );
            if *checked {
                check_mark(painter, box_rect, p.text);
            }
        }
    }
    // The label must stay inside the cell: with a narrow bar the columns are
    // scaled down and full-width text would run into the next control.
    let label_left = box_rect.right() + gap;
    let label = ellipsize(ui, label, 13.0, (rect.right() - label_left).max(0.0));
    painter.text(
        egui::pos2(label_left, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        p.text,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            box_rect.expand(2.0),
            2.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Middle,
        );
    }
    response
}

fn check_mark(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let at = |x: f32, y: f32| rect.left_top() + egui::vec2(rect.width() * x, rect.height() * y);
    painter.add(egui::Shape::line(
        vec![at(0.2, 0.52), at(0.42, 0.74), at(0.8, 0.26)],
        egui::Stroke::new(2.0_f32, color),
    ));
}

/// Paints the WinForms combo arrow field (light square with a dark triangle)
/// over a combo button.
pub fn combo_arrow_field(
    ui: &egui::Ui,
    combo: egui::Rect,
    field_width: f32,
    field_fill: Color32,
    arrow: Color32,
) {
    let field = egui::Rect::from_min_max(
        egui::pos2(combo.right() - field_width - 1.0, combo.top() + 1.0),
        egui::pos2(combo.right() - 1.0, combo.bottom() - 1.0),
    );
    ui.painter().rect_filled(field, 0.0, field_fill);
    let center = egui::pos2(field.right() - 7.0, field.center().y);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(center.x - 4.0, center.y - 2.0),
            egui::pos2(center.x + 4.0, center.y - 2.0),
            egui::pos2(center.x, center.y + 3.0),
        ],
        arrow,
        egui::Stroke::NONE,
    ));
}

/// Runs `add` inside an exact rectangle without moving the parent cursor.
pub fn place(ui: &mut egui::Ui, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    place_with_layout(ui, rect, egui::Layout::top_down(egui::Align::Min), add);
}

/// Like [`place`], with an explicit layout for the child.
pub fn place_with_layout<R>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    layout: egui::Layout,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    add(&mut child)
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

/// Shortens `text` with an ellipsis so it fits `max_width` at `size`.
pub fn ellipsize(ui: &egui::Ui, text: &str, size: f32, max_width: f32) -> String {
    if text_width(ui, text, size) <= max_width {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate = format!("{}…", chars.iter().collect::<String>());
        if text_width(ui, &candidate, size) <= max_width {
            return candidate;
        }
    }
    String::new()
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

#[cfg(test)]
mod tests {
    use super::split_cells;

    #[test]
    fn cells_never_overflow_a_narrow_row() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 28.0));
        let cells = split_cells(rect, &[72.0, 72.0, 92.0], 8.0);
        assert_eq!(cells.len(), 4);
        let last = cells.last().map(|cell| cell.right()).unwrap_or(0.0);
        assert!(
            last <= rect.right() + 0.01,
            "last cell ends at {last}, row ends at {}",
            rect.right()
        );
    }

    #[test]
    fn cells_keep_their_width_when_there_is_room() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 28.0));
        let cells = split_cells(rect, &[72.0, 72.0, 92.0], 8.0);
        assert!((cells[1].width() - 72.0).abs() < 0.01);
        assert!((cells[3].width() - 92.0).abs() < 0.01);
        assert!(cells[0].width() > 300.0);
    }

    #[test]
    fn flex_row_keeps_the_design_when_there_is_room() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 28.0));
        let cells = super::flex_row(rect, &[(10.0, 50.0), (5.0, 100.0)], 90.0);
        assert_eq!(cells.len(), 3);
        assert!((cells[0].width() - 435.0).abs() < 0.01);
        assert!((cells[1].left() - 445.0).abs() < 0.01);
        assert!((cells[2].left() - 500.0).abs() < 0.01);
    }

    #[test]
    fn flex_row_shrinks_the_fixed_run_on_narrow_rows() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 28.0));
        let cells = super::flex_row(rect, &[(10.0, 50.0), (5.0, 100.0)], 90.0);
        assert!((cells[0].width() - 90.0).abs() < 0.01);
        let last = cells.last().map(|cell| cell.right()).unwrap_or(f32::MAX);
        assert!(last <= rect.right() + 0.01);
    }
}
