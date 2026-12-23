//! `EditLinkForm` / `Add link` and the delete-share confirmation.

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    model::Share,
    ui::dialogs::{Dialog, FooterAction, footer},
};

pub struct ShareEditorState {
    pub existing: Option<Share>,
    pub name: String,
    pub key: String,
    pub busy: bool,
    pub error: Option<String>,
    /// The name field takes keyboard focus once, on the frame it opens.
    focused: bool,
}

impl ShareEditorState {
    pub fn new(existing: Option<Share>) -> Self {
        Self {
            name: existing
                .as_ref()
                .map(|share| share.name.clone())
                .unwrap_or_default(),
            key: existing
                .as_ref()
                .map(|share| share.key.clone())
                .unwrap_or_default(),
            existing,
            busy: false,
            error: None,
            focused: false,
        }
    }
}

pub struct DeleteShareState {
    pub share: Share,
}

pub fn show_editor(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut ShareEditorState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let _ = opened;
    let p = app.palette();
    let title = if state.existing.is_some() {
        "Edit link"
    } else {
        "Add link"
    };
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new("share-editor")).show(ctx, |ui| {
        ui.set_width(420.0);
        if crate::ui::dialogs::dialog_header(ui, title, &p, !state.busy) {
            keep = false;
        }
        ui.separator();
        ui.label(RichText::new("Name").color(p.text));
        let name = ui.add_sized(
            [ui.available_width(), 26.0],
            TextEdit::singleline(&mut state.name),
        );
        if !state.focused {
            name.request_focus();
            state.focused = true;
        }
        ui.add_space(6.0);
        ui.label(RichText::new("URL").color(p.text));
        let _ = ui.add_sized(
            [ui.available_width(), 26.0],
            TextEdit::singleline(&mut state.key),
        );
        if state.key.trim().to_ascii_lowercase().starts_with("http://") {
            ui.add_space(4.0);
            ui.colored_label(
                p.danger,
                "This link uses http:// - traffic and share passwords are sent unencrypted. Prefer https://.",
            );
        }
        if let Some(error) = &state.error {
            ui.add_space(6.0);
            ui.colored_label(p.danger, error);
        }
        ui.add_space(10.0);
        let mut save_now = ui.input(|input| input.key_pressed(egui::Key::Enter));
        match footer(ui, &p, state.busy) {
            Some(FooterAction::Save) => save_now = true,
            Some(FooterAction::Cancel) => keep = false,
            None => {}
        }
        // Enter is the default button, like the reference form's AcceptButton.
        if save_now && !state.busy && save(app, state) {
            keep = false;
        }
    });
    // A backdrop click must not discard a pasted URL; Escape, X and Cancel
    // close the form.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    if modal.should_close() && escape && !state.busy {
        keep = false;
    }
    keep
}

fn save(app: &mut App, state: &mut ShareEditorState) -> bool {
    if state.name.trim().is_empty() || state.key.trim().is_empty() {
        state.error = Some("Name and URL are required.".into());
        return false;
    }
    let share = Share {
        id: state
            .existing
            .as_ref()
            .map(|share| share.id.clone())
            .unwrap_or_else(|| format!("share-{}", uuid::Uuid::new_v4())),
        name: state.name.trim().to_owned(),
        provider: state
            .existing
            .as_ref()
            .map(|share| share.provider.clone())
            .unwrap_or_default(),
        key: state.key.trim().to_owned(),
        created_utc: state
            .existing
            .as_ref()
            .map(|share| share.created_utc.clone())
            .unwrap_or_else(|| {
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            }),
    };
    state.busy = true;
    let share_id = share.id.clone();
    let result = match &app.service {
        Ok(service) => service
            .save_share(share)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    state.busy = false;
    match result {
        Ok(()) => {
            if app.main.pending_share_edit.as_deref() == Some(share_id.as_str()) {
                app.main.pending_share_edit = None;
            }
            refresh_snapshot(app);
            true
        }
        Err(error) => {
            state.error = Some(error);
            false
        }
    }
}

pub fn show_delete(ctx: &egui::Context, app: &mut App, state: &mut DeleteShareState) -> bool {
    let p = app.palette();
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new("delete-share")).show(ctx, |ui| {
        ui.set_width(380.0);
        crate::ui::dialogs::right_aligned_row(ui, |ui| {
            if crate::ui::dialogs::close_button(ui, &p) {
                keep = false;
            }
        });
        ui.label(
            RichText::new(format!(
                "Delete \"{}\"? The saved public folder key will be removed.",
                state.share.name
            ))
            .color(p.text),
        );
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(crate::ui::subtle_button("Cancel", &p)).clicked() {
                keep = false;
            }
            if ui
                .add(egui::Button::new(RichText::new("Delete").color(p.accent_text)).fill(p.danger))
                .clicked()
            {
                let result = match &app.service {
                    Ok(service) => service
                        .delete_share(&state.share.id)
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error.clone()),
                };
                match result {
                    Ok(()) => {
                        if app.main.pending_share_edit.as_deref() == Some(state.share.id.as_str()) {
                            app.main.pending_share_edit = None;
                        }
                        refresh_snapshot(app);
                        keep = false;
                    }
                    Err(error) => app.toast(error, true),
                }
            }
        });
    });
    if modal.should_close() {
        keep = false;
    }
    keep
}

/// Re-reads the snapshot after a backend mutation.
pub fn refresh_snapshot(app: &mut App) {
    let result = match &app.service {
        Ok(service) => service.get_snapshot().map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    match result {
        Ok(snapshot) => app.set_snapshot(snapshot),
        Err(error) => app.toast(error, true),
    }
}
