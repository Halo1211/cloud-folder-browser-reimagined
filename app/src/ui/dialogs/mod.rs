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
    let _ = credential::show(ctx, app);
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
