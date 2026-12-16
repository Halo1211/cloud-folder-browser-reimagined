//! Modal dialog host.
//!
//! One regular dialog is open at a time; the credential prompt is drawn on
//! top of it because a provider can ask for a password at any moment.

use eframe::egui;

use crate::app::App;

pub mod share_editor;

pub enum Dialog {
    ShareEditor(share_editor::ShareEditorState),
    DeleteShare(share_editor::DeleteShareState),
}

pub enum DialogOutcome {
    Keep,
    Close,
    Open(Box<Dialog>),
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };
    let outcome = match &mut dialog {
        Dialog::ShareEditor(state) => share_editor::show_editor(ctx, app, state),
        Dialog::DeleteShare(state) => share_editor::show_delete(ctx, app, state),
    };
    match outcome {
        DialogOutcome::Keep => app.dialog = Some(dialog),
        DialogOutcome::Close => {}
        DialogOutcome::Open(next) => app.dialog = Some(*next),
    }
}

/// Standard right-aligned footer. Returns true when the dialog should close.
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
