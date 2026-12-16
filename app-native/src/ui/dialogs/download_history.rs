//! `DownloadManagerForm`: persistent download history.
//!
//! Placeholder wired into the dialog host; the grid, filters and recovery
//! actions are ported from `app/src/views/downloadHistory.ts` and
//! `old/CloudFolderBrowser/FormsMain/DownloadManagerForm.cs`.

use eframe::egui;

use crate::{app::App, ui::dialogs::Dialog};

pub struct DownloadHistoryState {
    pub entries: Vec<crate::model::HistoryEntry>,
    pub status: String,
    pub query: String,
    pub selected: std::collections::HashSet<String>,
}

impl DownloadHistoryState {
    pub fn new(app: &App) -> Self {
        let entries = match &app.service {
            Ok(service) => service.list_history().unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        Self {
            entries,
            status: "All".into(),
            query: String::new(),
            selected: std::collections::HashSet::new(),
        }
    }
}

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut DownloadHistoryState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let _ = (ctx, app, state, opened);
    true
}
