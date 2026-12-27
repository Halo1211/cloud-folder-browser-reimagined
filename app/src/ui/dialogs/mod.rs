//! Modal dialog stack.
//!
//! Dialogs are processed bottom to top; a dialog may open another one on top
//! of itself (for example Accounts from Sync results). The credential prompt
//! is a separate overlay because a provider can ask for a password at any
//! moment, over any dialog.

use eframe::egui;

use crate::app::App;

pub mod accounts;
pub mod credential;
pub mod download_history;
pub mod downloads_finished;
pub mod fog_link;
pub mod settings;
pub mod share_editor;
pub mod sync_preview;
pub mod sync_results;

pub enum Dialog {
    ShareEditor(share_editor::ShareEditorState),
    DeleteShare(share_editor::DeleteShareState),
    SyncPreview(sync_preview::SyncPreviewState),
    SyncResults(sync_results::SyncResultsState),
    DownloadHistory(download_history::DownloadHistoryState),
    Settings(settings::SettingsState),
    Accounts(accounts::AccountsState),
    FogLink(fog_link::FogLinkState),
    DownloadsFinished(downloads_finished::DownloadsFinishedState),
}

/// Unique id per dialog instance. Dialogs are a stack and the same type can
/// be open twice (for example two Sync results); sharing one egui id would
/// deliver a click to both of them.
pub fn next_dialog_instance() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let mut current = std::mem::take(&mut app.dialogs);
    let mut next = Vec::with_capacity(current.len());
    for mut dialog in current.drain(..) {
        let mut opened = Vec::new();
        let keep = match &mut dialog {
            Dialog::ShareEditor(state) => share_editor::show_editor(ctx, app, state, &mut opened),
            Dialog::DeleteShare(state) => share_editor::show_delete(ctx, app, state),
            Dialog::SyncPreview(state) => sync_preview::show(ctx, app, state, &mut opened),
            Dialog::SyncResults(state) => sync_results::show(ctx, app, state, &mut opened),
            Dialog::DownloadHistory(state) => download_history::show(ctx, app, state, &mut opened),
            Dialog::Settings(state) => settings::show(ctx, app, state, &mut opened),
            Dialog::Accounts(state) => accounts::show(ctx, app, state, &mut opened),
            Dialog::FogLink(state) => fog_link::show(ctx, app, state),
            Dialog::DownloadsFinished(state) => downloads_finished::show(ctx, app, state),
        };
        if keep {
            next.push(dialog);
        }
        next.extend(opened);
    }
    app.dialogs = next;
    if app.credential.is_none() {
        show_overwrite_request(app, ctx);
    }
    let _ = credential::show(ctx, app);
}

fn show_overwrite_request(app: &mut App, ctx: &egui::Context) {
    app.overwrite_requests
        .retain(|request| !request.decision.is_closed());
    let Some(request) = app.overwrite_requests.front() else {
        return;
    };
    let palette = app.palette();
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("overwrite-download")).show(ctx, |ui| {
        ui.set_width(420.0);
        if dialog_header(ui, "Replace existing file?", &palette, true) {
            answer = Some(false);
        }
        ui.label(&request.destination);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(crate::ui::primary_button("Replace", &palette))
                .clicked()
            {
                answer = Some(true);
            }
            if ui.add(crate::ui::subtle_button("Skip", &palette)).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        answer = Some(false);
    }
    if let Some(answer) = answer
        && let Some(request) = app.overwrite_requests.pop_front()
    {
        let _ = request.decision.try_send(answer);
        ctx.request_repaint();
    }
}

/// Standard right-aligned footer.
pub fn footer(ui: &mut egui::Ui, p: &crate::theme::Palette, busy: bool) -> Option<FooterAction> {
    let mut action = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui
            .add_enabled(!busy, crate::ui::primary_button("Save", p))
            .clicked()
        {
            action = Some(FooterAction::Save);
        }
        if ui
            .add_enabled(!busy, crate::ui::subtle_button("Cancel", p))
            .clicked()
        {
            action = Some(FooterAction::Cancel);
        }
    });
    action
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterAction {
    Save,
    Cancel,
}

/// Title row shared by every dialog: title on the left, close (X) on the
/// right. The X is disabled while `close_enabled` is false (busy dialogs).
/// Returns true when the user asked to close.
pub fn dialog_header(
    ui: &mut egui::Ui,
    title: &str,
    p: &crate::theme::Palette,
    close_enabled: bool,
) -> bool {
    let mut close = false;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::hover());
    let title_rect = egui::Rect::from_min_max(
        rect.min,
        egui::pos2((rect.right() - 30.0).max(rect.left()), rect.bottom()),
    );
    crate::ui::place(ui, title_rect, |ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(egui::RichText::new(title).size(15.0).strong().color(p.text))
                    .truncate(),
            );
        });
    });
    let close_rect =
        egui::Rect::from_min_max(egui::pos2(rect.right() - 28.0, rect.top()), rect.max);
    crate::ui::place(ui, close_rect, |ui| {
        let response = ui.add_enabled(close_enabled, crate::ui::subtle_button("×", p));
        // The glyph is not a usable name for a screen reader.
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, close_enabled, "Close")
        });
        if response.on_hover_text("Close").clicked() {
            close = true;
        }
    });
    close
}

/// Bare close (X) button for dialogs without a title row.
pub fn close_button(ui: &mut egui::Ui, p: &crate::theme::Palette) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    let fill = if response.hovered() {
        p.selection
    } else {
        p.surface_raised
    };
    let border = if response.hovered() {
        p.accent
    } else {
        p.border
    };
    ui.painter().rect_filled(rect, 2.0, fill);
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    // Painted cross: the ✕ glyph is missing from some system fonts.
    let cross = rect.shrink(6.0);
    let stroke = egui::Stroke::new(1.4_f32, p.text);
    ui.painter()
        .line_segment([cross.left_top(), cross.right_bottom()], stroke);
    ui.painter()
        .line_segment([cross.right_top(), cross.left_bottom()], stroke);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close"));
    response.on_hover_text("Close").clicked()
}

/// A fixed-height right-aligned row for the close button.
pub fn right_aligned_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center),
        add,
    );
}
