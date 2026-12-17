//! `FogLinkForm`: server address + URL encryption.

use eframe::egui::{self, RichText, TextEdit};

use crate::app::App;

pub const DEFAULT_FOGLINK_SERVER: &str = "https://foglink.onrender.com/";

/// `FogLinkForm.encrypt_button_Click` only encrypts an absolute URL; returns
/// the trimmed URL, or `None` when the input is blank or not a valid URL.
pub fn fog_link_encrypt_source(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    url::Url::parse(trimmed).ok().map(|_| trimmed.to_owned())
}

/// `FogLinkForm.saveServerAddress_button_Click`: an empty address means the
/// default server and only HTTP(S) addresses are accepted.
pub fn normalize_fog_link_server(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let candidate = if trimmed.is_empty() {
        DEFAULT_FOGLINK_SERVER
    } else {
        trimmed
    };
    let parsed = url::Url::parse(candidate).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| candidate.to_owned())
}

pub struct FogLinkState {
    pub server: String,
    pub source: String,
    pub result: String,
    pub busy: bool,
    /// Id of the encrypt request; 0 when nothing is running.
    pub request_id: u64,
}

impl FogLinkState {
    pub fn new(app: &App) -> Self {
        let saved = app
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.settings.fog_link_address.trim().to_owned())
            .unwrap_or_default();
        Self {
            server: if saved.is_empty() {
                DEFAULT_FOGLINK_SERVER.to_owned()
            } else {
                saved
            },
            source: String::new(),
            result: String::new(),
            busy: false,
            request_id: 0,
        }
    }
}

pub fn show(ctx: &egui::Context, app: &mut App, state: &mut FogLinkState) -> bool {
    let p = app.palette();
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new("fog-link")).show(ctx, |ui| {
        ui.set_width(460.0);
        if crate::ui::dialogs::dialog_header(ui, "FogLink", &p, !state.busy) {
            keep = false;
        }
        ui.separator();
        // Designer label keeps the original "adress" spelling.
        ui.label(RichText::new("FogLink server adress").color(p.text));
        let _ = ui.add_sized(
            [ui.available_width(), 24.0],
            TextEdit::singleline(&mut state.server),
        );
        ui.add_space(4.0);
        ui.label(RichText::new("URL encryption").color(p.text));
        let _ = ui.add_sized(
            [ui.available_width(), 24.0],
            TextEdit::singleline(&mut state.source).hint_text("Paste a FogLink URL to encrypt"),
        );
        ui.add_space(4.0);
        ui.label(RichText::new(&state.result).color(p.muted));
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(!state.busy, crate::ui::primary_button("save", &p))
                .clicked()
                && save(app, state)
            {
                keep = false;
            }
            if ui
                .add_enabled(!state.busy, crate::ui::subtle_button("encrypt", &p))
                .clicked()
            {
                encrypt(app, state);
            }
            if ui
                .add_enabled(state.busy, crate::ui::subtle_button("Cancel", &p))
                .clicked()
            {
                state.busy = false;
                state.request_id = 0;
                state.result = "Cancelled.".into();
            }
        });
    });
    // A backdrop click must not discard a pasted URL; Escape, X and Cancel
    // close the form.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    if modal.should_close() && escape && !state.busy {
        keep = false;
    }
    keep
}

fn encrypt(app: &mut App, state: &mut FogLinkState) {
    let Some(source_url) = fog_link_encrypt_source(&state.source) else {
        state.result = "Enter a valid URL to encrypt.".into();
        return;
    };
    let Some(server) = normalize_fog_link_server(&state.server) else {
        state.result = "Enter a valid HTTP or HTTPS FogLink server address.".into();
        return;
    };
    state.busy = true;
    state.result = "Encrypting…".into();
    match &app.service {
        Ok(service) => state.request_id = service.spawn_fog_link_encrypt(server, source_url),
        Err(error) => {
            state.busy = false;
            state.result = error.clone();
        }
    }
}

fn save(app: &mut App, state: &mut FogLinkState) -> bool {
    let Some(server_address) = normalize_fog_link_server(&state.server) else {
        state.result = "Enter a valid HTTP or HTTPS FogLink server address.".into();
        return false;
    };
    let Some(snapshot) = &mut app.snapshot else {
        return false;
    };
    let mut settings = snapshot.settings.clone();
    settings.fog_link_address.clone_from(&server_address);
    let result = match &app.service {
        Ok(service) => service.save_settings(settings),
        Err(error) => Err(crate::error::AppError::Validation(error.clone())),
    };
    match result {
        Ok(saved) => {
            snapshot.settings = saved;
            state.server.clone_from(&server_address);
            app.toast(format!("FogLink server saved: {server_address}"), false);
            true
        }
        Err(error) => {
            let message = error.to_string();
            state.result.clone_from(&message);
            app.toast(message, true);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_FOGLINK_SERVER, fog_link_encrypt_source, normalize_fog_link_server};

    #[test]
    fn encrypt_source_rejects_blank_and_relative_input() {
        assert_eq!(fog_link_encrypt_source(""), None);
        assert_eq!(fog_link_encrypt_source("   "), None);
        assert_eq!(fog_link_encrypt_source("mega.nz/folder/x"), None);
    }

    #[test]
    fn encrypt_source_returns_the_trimmed_absolute_url() {
        assert_eq!(
            fog_link_encrypt_source("  https://mega.nz/folder/aB3d#key  ").as_deref(),
            Some("https://mega.nz/folder/aB3d#key")
        );
    }

    #[test]
    fn server_falls_back_to_the_default_for_an_empty_value() {
        assert_eq!(
            normalize_fog_link_server("").as_deref(),
            Some(DEFAULT_FOGLINK_SERVER)
        );
        assert_eq!(
            normalize_fog_link_server("   ").as_deref(),
            Some(DEFAULT_FOGLINK_SERVER)
        );
    }

    #[test]
    fn server_accepts_http_and_https() {
        assert_eq!(
            normalize_fog_link_server(" http://127.0.0.1:8191 ").as_deref(),
            Some("http://127.0.0.1:8191")
        );
        assert_eq!(
            normalize_fog_link_server("https://foglink.example/").as_deref(),
            Some("https://foglink.example/")
        );
    }

    #[test]
    fn server_rejects_non_http_schemes_and_malformed_addresses() {
        assert_eq!(normalize_fog_link_server("ftp://foglink.example/"), None);
        assert_eq!(normalize_fog_link_server("foglink.example"), None);
    }
}
