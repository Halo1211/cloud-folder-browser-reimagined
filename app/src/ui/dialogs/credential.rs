//! Credential prompt raised by providers while loading a share.

use cfb_providers::Credentials;
use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    events::{CredentialKindView, CredentialRequest},
};

pub struct CredentialState {
    pub request: CredentialRequest,
    pub username: String,
    pub password: String,
    pub remember: bool,
    pub error: Option<&'static str>,
    /// The first field takes keyboard focus once, on the frame it opens; the
    /// prompt can appear on its own while a share loads.
    focused: bool,
}

impl CredentialState {
    pub fn new(request: CredentialRequest) -> Self {
        Self {
            request,
            username: String::new(),
            password: String::new(),
            remember: false,
            error: None,
            focused: false,
        }
    }

    /// First missing field, or `None` when the credentials are complete.
    pub fn problem(&self) -> Option<&'static str> {
        match self.request.kind {
            CredentialKindView::Password => self
                .password
                .is_empty()
                .then_some("Enter the share password."),
            CredentialKindView::Login => {
                if self.username.trim().is_empty() {
                    Some("Enter the account email or username.")
                } else if self.password.is_empty() {
                    Some("Enter the account password.")
                } else {
                    None
                }
            }
        }
    }

    pub fn credentials(&self) -> Credentials {
        Credentials {
            username: self.username.trim().to_owned(),
            password: self.password.clone(),
            remember: self.remember,
        }
    }
}

/// Draws the credential prompt on top of every dialog.
pub fn show(ctx: &egui::Context, app: &mut App) -> bool {
    let Some(mut state) = app.credential.take() else {
        return false;
    };
    let p = app.palette();
    let mut keep = true;
    let mut answer: Option<Option<Credentials>> = None;
    // One prompt exists at a time (a new one replaces the old), so a fixed id
    // is enough; a per-request id would leak egui state for every prompt.
    let modal = egui::Modal::new(egui::Id::new("credential")).show(ctx, |ui| {
        ui.set_width(420.0);
        if crate::ui::dialogs::dialog_header(
            ui,
            &format!("Sign in to {}", state.request.provider),
            &p,
            true,
        ) {
            // Closing with X must cancel the pending broker request,
            // exactly like the Cancel button.
            answer = Some(None);
            keep = false;
        }
        ui.label(RichText::new(format!("Share: {}", state.request.share)).color(p.muted));
        ui.add_space(6.0);
        if state.request.kind == CredentialKindView::Login {
            ui.label(RichText::new("Email / username").color(p.text));
            let username = ui.add_sized(
                [ui.available_width(), 24.0],
                TextEdit::singleline(&mut state.username),
            );
            if !state.focused {
                username.request_focus();
                state.focused = true;
            }
        }
        ui.label(RichText::new("Password").color(p.text));
        let password = ui.add_sized(
            [ui.available_width(), 24.0],
            TextEdit::singleline(&mut state.password).password(true),
        );
        if !state.focused {
            password.request_focus();
            state.focused = true;
        }
        if password.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            match state.problem() {
                None => answer = Some(Some(state.credentials())),
                Some(problem) => state.error = Some(problem),
            }
        }
        ui.checkbox(&mut state.remember, "Remember for this session");
        if let Some(error) = state.error {
            ui.colored_label(p.danger, error);
        }
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(crate::ui::primary_button("OK", &p)).clicked() {
                match state.problem() {
                    None => answer = Some(Some(state.credentials())),
                    Some(problem) => state.error = Some(problem),
                }
            }
            if ui.add(crate::ui::subtle_button("Cancel", &p)).clicked() {
                answer = Some(None);
            }
        });
    });
    // A backdrop click must not throw away a typed password; Escape and the
    // X/Cancel buttons close the prompt.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    if modal.should_close() && escape {
        answer = Some(None);
    }
    if let Some(answer) = answer {
        let had_credentials = answer.is_some();
        let answered = if let Ok(service) = &app.service {
            service.answer_credential_request(&state.request.id, answer)
        } else {
            false
        };
        if !answered && had_credentials {
            app.toast(
                "The credential request is no longer active. Load the link again.",
                true,
            );
        }
        keep = false;
    }
    if keep {
        app.credential = Some(state);
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::CredentialState;
    use crate::events::{CredentialKindView, CredentialRequest};

    fn state(kind: CredentialKindView) -> CredentialState {
        CredentialState::new(CredentialRequest {
            id: "request-1".into(),
            provider: "Allsync".into(),
            share: "share".into(),
            kind,
        })
    }

    #[test]
    fn requires_a_password_for_a_protected_link() {
        let state = state(CredentialKindView::Password);
        assert_eq!(state.problem(), Some("Enter the share password."));
    }

    #[test]
    fn requires_both_fields_for_a_provider_login() {
        let mut state = state(CredentialKindView::Login);
        state.username = "  ".into();
        state.password = "secret".into();
        assert_eq!(
            state.problem(),
            Some("Enter the account email or username.")
        );
        state.username = "user@example.com".into();
        state.password.clear();
        assert_eq!(state.problem(), Some("Enter the account password."));
    }

    #[test]
    fn accepts_complete_credentials() {
        let mut state = state(CredentialKindView::Login);
        state.username = "user".into();
        state.password = "secret".into();
        state.remember = true;
        assert_eq!(state.problem(), None);
        let credentials = state.credentials();
        assert_eq!(credentials.username, "user");
        assert!(credentials.remember);
    }
}
