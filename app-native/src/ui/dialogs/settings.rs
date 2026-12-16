//! `SyncSettingsForm` / the settings dialog.
//!
//! Placeholder wired into the dialog host; the sections are ported from
//! `app/src/views/settings.ts` and `old/CloudFolderBrowser/FormsSecondary/SyncSettingsForm*.cs`.

use eframe::egui;

use crate::{app::App, model::Settings, ui::dialogs::Dialog};

pub struct SettingsState {
    pub draft: Settings,
    pub error: Option<String>,
}

impl SettingsState {
    pub fn new(app: &App) -> Self {
        let draft = app
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.settings.clone())
            .unwrap_or_default();
        Self { draft, error: None }
    }
}

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut SettingsState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let _ = (ctx, app, state, opened);
    true
}
