//! `AccountManagerForm` ("Cloud accounts") + `CloudAccountEditorForm`.
//!
//! Secrets stay in the editor input and are sent separately from the account
//! view model to the encrypted account store.

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    model::{Account, AccountProvider},
    ui::dialogs::Dialog,
    ui::{open_external, place},
};

pub const PROVIDERS: [AccountProvider; 10] = [
    AccountProvider::Mega,
    AccountProvider::YandexDisk,
    AccountProvider::WebDav,
    AccountProvider::Dropbox,
    AccountProvider::GoogleDrive,
    AccountProvider::AllDebrid,
    AccountProvider::RealDebrid,
    AccountProvider::DebridLink,
    AccountProvider::Premiumize,
    AccountProvider::TorBox,
];

pub fn provider_name(provider: AccountProvider) -> &'static str {
    match provider {
        AccountProvider::Mega => "MEGA",
        AccountProvider::YandexDisk => "Yandex Disk",
        AccountProvider::WebDav => "WebDAV / Nextcloud / ownCloud",
        AccountProvider::Dropbox => "Dropbox",
        AccountProvider::GoogleDrive => "Google Drive",
        AccountProvider::AllDebrid => "AllDebrid",
        AccountProvider::RealDebrid => "Real-Debrid",
        AccountProvider::DebridLink => "Debrid-Link",
        AccountProvider::Premiumize => "Premiumize.me",
        AccountProvider::TorBox => "TorBox",
    }
}

pub fn is_debrid(provider: AccountProvider) -> bool {
    matches!(
        provider,
        AccountProvider::AllDebrid
            | AccountProvider::RealDebrid
            | AccountProvider::DebridLink
            | AccountProvider::Premiumize
            | AccountProvider::TorBox
    )
}

fn api_key_url(provider: AccountProvider) -> Option<&'static str> {
    match provider {
        AccountProvider::AllDebrid => Some("https://alldebrid.com/apikeys"),
        AccountProvider::RealDebrid => Some("https://real-debrid.com/apitoken"),
        AccountProvider::DebridLink => Some("https://debrid-link.com/webapp/apikey"),
        AccountProvider::Premiumize => Some("https://www.premiumize.me/account"),
        AccountProvider::TorBox => Some("https://torbox.app/settings"),
        _ => None,
    }
}

pub fn help_text(provider: AccountProvider) -> &'static str {
    match provider {
        AccountProvider::Mega => {
            "The password is exchanged for a MEGA session. Only the encrypted session is saved."
        }
        AccountProvider::YandexDisk => {
            "Paste a Yandex OAuth token. The connection is verified before saving."
        }
        AccountProvider::WebDav => {
            "Works with standards-compatible servers, including Nextcloud and ownCloud WebDAV endpoints."
        }
        AccountProvider::Dropbox => {
            "Public Dropbox links work without an account. Account access uses an OAuth access token."
        }
        AccountProvider::GoogleDrive => {
            "Public Google Drive file links work without an account. Account access uses an OAuth access token."
        }
        AccountProvider::AllDebrid => {
            "Paste an AllDebrid API key to resolve supported MEGA and hoster links into temporary direct links."
        }
        AccountProvider::RealDebrid => {
            "Paste a Real-Debrid API token. It is verified with the official account endpoint before saving."
        }
        AccountProvider::DebridLink => {
            "Paste a Debrid-Link API key or access token. Its downloader supports MEGA and other hosters."
        }
        AccountProvider::Premiumize => {
            "Paste a Premiumize.me API key. Direct-download support is checked by Premiumize for each submitted hoster link."
        }
        AccountProvider::TorBox => {
            "Paste a TorBox API token. Web Downloads can prepare supported hoster links, including TeraBox when the host is available."
        }
    }
}

pub fn secret_label(provider: AccountProvider, is_new: bool) -> &'static str {
    match provider {
        AccountProvider::Mega => {
            if is_new {
                "MEGA password"
            } else {
                "New password (leave blank to keep session)"
            }
        }
        AccountProvider::WebDav => {
            if is_new {
                "Password"
            } else {
                "New password (leave blank to keep current)"
            }
        }
        _ if is_debrid(provider) => {
            if is_new {
                "API key / access token"
            } else {
                "New API key / token (leave blank to keep current)"
            }
        }
        _ => {
            if is_new {
                "OAuth access token"
            } else {
                "New access token (leave blank to keep current)"
            }
        }
    }
}

pub struct AccountEditorState {
    pub existing: Option<Account>,
    pub provider: AccountProvider,
    pub name: String,
    pub user: String,
    pub server: String,
    pub secret: String,
    pub busy: bool,
    pub error: Option<String>,
    /// Id of the in-flight background save; 0 when idle.
    pub(crate) save_request: u64,
    /// Account id being saved, to report its provider when the result lands.
    pub(crate) pending_id: String,
    /// The click that opened the editor is still in egui's input queue on the
    /// first frame; it must not be read as a backdrop click.
    just_opened: bool,
}

impl AccountEditorState {
    pub fn new(existing: Option<&Account>) -> Self {
        Self {
            existing: existing.cloned(),
            provider: existing.map_or(AccountProvider::Mega, |account| account.provider),
            name: existing
                .map(|account| account.display_name.clone())
                .unwrap_or_default(),
            user: existing
                .map(|account| account.user_name.clone())
                .unwrap_or_default(),
            server: existing
                .map(|account| account.server_url.clone())
                .unwrap_or_default(),
            secret: String::new(),
            busy: false,
            error: None,
            save_request: 0,
            pending_id: String::new(),
            just_opened: true,
        }
    }
}

pub struct AccountsState {
    pub accounts: Vec<Account>,
    pub selected_id: Option<String>,
    pub editor: Option<AccountEditorState>,
    pub confirm_remove: Option<Account>,
    pub confirm_just_opened: bool,
    pub busy: bool,
    /// In-flight activation: request id and the account it targets.
    pub(crate) activation_request: u64,
    pub(crate) activation_id: Option<String>,
}

impl AccountsState {
    pub fn new(app: &App) -> Self {
        Self {
            accounts: app
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.accounts.clone())
                .unwrap_or_default(),
            selected_id: None,
            editor: None,
            confirm_remove: None,
            confirm_just_opened: false,
            busy: false,
            activation_request: 0,
            activation_id: None,
        }
    }

    pub fn selected(&self) -> Option<&Account> {
        self.selected_id
            .as_ref()
            .and_then(|id| self.accounts.iter().find(|account| &account.id == id))
    }

    /// Text under the grid (`updateSelection` in the reference).
    pub fn info(&self) -> String {
        let Some(selected) = self.selected() else {
            return "Select an account to activate, edit, or remove it.".into();
        };
        let endpoint =
            if selected.provider == AccountProvider::WebDav && !selected.server_url.is_empty() {
                format!("\n{}", selected.server_url)
            } else {
                String::new()
            };
        if selected.is_active {
            format!(
                "{} — active — credentials are encrypted for this Windows user.{endpoint}",
                selected.provider_name
            )
        } else {
            format!(
                "{} — saved — activate it to use it.{endpoint}",
                selected.provider_name
            )
        }
    }

    pub fn sorted_accounts(&self) -> Vec<&Account> {
        let mut sorted: Vec<&Account> = self.accounts.iter().collect();
        sorted.sort_by(|a, b| {
            a.provider_name
                .cmp(&b.provider_name)
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        sorted
    }
}

fn account_columns(width: f32) -> [f32; 4] {
    // The status/provider/name columns keep the designer's 20/34/38 ratio;
    // the account/server column gets the remainder, with a readable minimum.
    let last = (width * 0.3).clamp(140.0, 260.0);
    let rest = (width - last).max(0.0);
    [
        rest * 20.0 / 92.0,
        rest * 34.0 / 92.0,
        rest * 38.0 / 92.0,
        last,
    ]
}

fn set_accounts(app: &mut App, state: &mut AccountsState, accounts: Vec<Account>) {
    let routes = match &app.service {
        Ok(service) => service.list_routes().ok(),
        Err(_) => None,
    };
    if let Some(snapshot) = &mut app.snapshot {
        snapshot.accounts.clone_from(&accounts);
        if let Some(routes) = routes {
            snapshot.routes = routes;
        }
    }
    state.accounts = accounts;
}

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut AccountsState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let _ = opened;
    let p = app.palette();
    let mut keep = true;
    // Sub-dialogs that already existed at the start of the frame are drawn
    // this frame; ones opened by a click are deferred so the click cannot
    // also hit the freshly drawn dialog.
    let mut editor = state.editor.take();
    let mut confirm = state.confirm_remove.take();
    let modal = egui::Modal::new(egui::Id::new("accounts")).show(ctx, |ui| {
        ui.set_width(760.0);
        if crate::ui::dialogs::dialog_header(ui, "Cloud accounts", &p, !state.busy) {
            keep = false;
        }
        ui.label(
            RichText::new(
                "Cloud storage and debrid accounts stay separate, encrypted, and easy to switch.",
            )
            .color(p.muted),
        );
        ui.add_space(6.0);

        account_grid(ui, &p, state, app);

        ui.add_space(6.0);
        ui.label(RichText::new(state.info()).color(p.muted));
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(crate::ui::subtle_button("Close", &p)).clicked() {
                keep = false;
            }
            let selected = state.selected().cloned();
            let remove_enabled = selected.is_some() && !state.busy;
            if ui
                .add_enabled(remove_enabled, crate::ui::subtle_button("Remove", &p))
                .clicked()
                && let Some(account) = selected.clone()
            {
                state.confirm_remove = Some(account);
                state.confirm_just_opened = true;
            }
            let activate_enabled =
                selected.as_ref().is_some_and(|account| !account.is_active) && !state.busy;
            if ui
                .add_enabled(activate_enabled, crate::ui::primary_button("Activate", &p))
                .clicked()
                && let Some(id) = state.selected_id.clone()
            {
                activate(app, state, &id);
            }
            if ui
                .add_enabled(
                    selected.is_some() && !state.busy,
                    crate::ui::subtle_button("Edit", &p),
                )
                .clicked()
                && let Some(account) = selected
            {
                state.editor = Some(AccountEditorState::new(Some(&account)));
            }
            if ui
                .add_enabled(!state.busy, crate::ui::primary_button("Add account", &p))
                .clicked()
            {
                state.editor = Some(AccountEditorState::new(None));
            }
        });
    });
    let accounts_should_close = modal.should_close();
    if accounts_should_close {
        keep = false;
    }
    let opened_editor = state.editor.take();
    let editor_was_opened = opened_editor.is_some();
    if let Some(editor_state) = &mut editor
        && !editor_modal(ctx, app, state, editor_state)
    {
        editor = None;
    }
    state.editor = editor.or(opened_editor);
    let opened_confirm = state.confirm_remove.take();
    let confirm_was_opened = opened_confirm.is_some();
    if let Some(account) = &confirm
        && confirm_remove_modal(ctx, app, state, account)
    {
        confirm = None;
    }
    state.confirm_remove = confirm.or(opened_confirm);
    if editor_was_opened || confirm_was_opened {
        ctx.request_repaint();
    }
    keep
}

fn account_grid(
    ui: &mut egui::Ui,
    p: &crate::theme::Palette,
    state: &mut AccountsState,
    app: &mut App,
) {
    let (header, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::hover());
    ui.painter().rect_filled(header, 0.0, p.surface_raised);
    let columns = ["Status", "Provider", "Account name", "Account / server"];
    let widths = account_columns(header.width());
    let mut x = header.left();
    for (index, label) in columns.iter().enumerate() {
        let width = widths[index];
        let cell = egui::Rect::from_min_size(
            egui::pos2(x, header.top()),
            egui::vec2(width, header.height()),
        );
        place(ui, cell.shrink2(egui::vec2(6.0, 0.0)), |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(*label).strong().color(p.text)).truncate());
            });
        });
        x += width;
    }

    // Borrow the rows instead of cloning every account each frame; the
    // selection is read through a copy so `state` stays free for later
    // mutations.
    let selected_id = state.selected_id.clone();
    let accounts = state.sorted_accounts();
    let mut clicked = None;
    let mut double_clicked = None;
    egui::ScrollArea::vertical()
        .max_height(300.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if accounts.is_empty() {
                ui.add_space(8.0);
                ui.label(egui::RichText::new("No accounts yet - use Add account.").color(p.muted));
            }
            for account in &accounts {
                let selected = selected_id.as_deref() == Some(account.id.as_str());
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 26.0),
                    egui::Sense::click(),
                );
                if selected {
                    ui.painter().rect_filled(rect, 0.0, p.selection);
                }
                let location = if account.provider == AccountProvider::WebDav
                    && !account.server_url.is_empty()
                {
                    // CloudAccountEditorForm.GetServerDisplay shows the host.
                    url::Url::parse(&account.server_url)
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_owned))
                        .unwrap_or_else(|| account.server_url.clone())
                } else if account.user_name.is_empty() {
                    "-".into()
                } else {
                    account.user_name.clone()
                };
                let values = [
                    if account.is_active { "Active" } else { "Saved" }.to_owned(),
                    account.provider_name.clone(),
                    account.display_name.clone(),
                    location,
                ];
                let mut x = rect.left();
                for (index, value) in values.iter().enumerate() {
                    let width = widths[index];
                    let cell = egui::Rect::from_min_size(
                        egui::pos2(x, rect.top()),
                        egui::vec2(width, rect.height()),
                    );
                    place(ui, cell.shrink2(egui::vec2(6.0, 0.0)), |ui| {
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let text = if index == 0 && account.is_active {
                                RichText::new(value).color(p.success)
                            } else {
                                RichText::new(value).color(p.text)
                            };
                            ui.add(egui::Label::new(text).truncate().selectable(false));
                        });
                    });
                    x += width;
                }
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Other,
                        true,
                        account.display_name.as_str(),
                    )
                });
                if response.has_focus() {
                    ui.painter().rect_stroke(
                        rect.shrink(1.0),
                        0.0,
                        ui.visuals().selection.stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                if response.clicked() {
                    clicked = Some(account.id.clone());
                }
                if response.double_clicked() {
                    double_clicked = Some(account.id.clone());
                }
            }
        });
    if let Some(id) = clicked {
        state.selected_id = Some(id);
    }
    if let Some(id) = double_clicked {
        state.selected_id = Some(id.clone());
        if state
            .accounts
            .iter()
            .find(|account| account.id == id)
            .is_some_and(|account| !account.is_active)
        {
            activate(app, state, &id);
        }
    }
}

fn activate(app: &mut App, state: &mut AccountsState, id: &str) {
    if state.busy {
        return;
    }
    let service = match &app.service {
        Ok(service) => service,
        Err(error) => {
            app.toast(error.clone(), true);
            return;
        }
    };
    state.busy = true;
    state.activation_id = Some(id.to_owned());
    state.activation_request = service.spawn_activate_account(id.to_owned());
}

fn editor_modal(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut AccountsState,
    editor: &mut AccountEditorState,
) -> bool {
    let p = app.palette();
    let mut keep = true;
    let title = if editor.existing.is_some() {
        "Edit cloud account"
    } else {
        "Add cloud account"
    };
    let modal = egui::Modal::new(egui::Id::new("account-editor")).show(ctx, |ui| {
        ui.set_width(520.0);
        if crate::ui::dialogs::dialog_header(ui, title, &p, !editor.busy) {
            keep = false;
        }
        ui.separator();
        ui.label(RichText::new("Provider").color(p.text));
        // CloudAccountEditorForm.LoadValues disables the provider when
        // editing an existing account.
        ui.add_enabled_ui(editor.existing.is_none(), |ui| {
            egui::ComboBox::from_id_salt("account-provider")
                .width(ui.available_width())
                .selected_text(provider_name(editor.provider))
                .show_ui(ui, |ui| {
                    for provider in PROVIDERS {
                        ui.selectable_value(
                            &mut editor.provider,
                            provider,
                            provider_name(provider),
                        );
                    }
                });
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Account name").color(p.text));
        let _ = ui.add_sized(
            [ui.available_width(), 24.0],
            TextEdit::singleline(&mut editor.name).id_salt("account-name"),
        );
        if matches!(
            editor.provider,
            AccountProvider::Mega | AccountProvider::WebDav
        ) {
            ui.label(
                RichText::new(if editor.provider == AccountProvider::Mega {
                    "MEGA email"
                } else {
                    "Username"
                })
                .color(p.text),
            );
            let _ = ui.add_sized(
                [ui.available_width(), 24.0],
                TextEdit::singleline(&mut editor.user).id_salt("account-user"),
            );
        }
        if editor.provider == AccountProvider::WebDav {
            ui.label(RichText::new("Server URL").color(p.text));
            let _ = ui.add_sized(
                [ui.available_width(), 24.0],
                TextEdit::singleline(&mut editor.server).id_salt("account-server"),
            );
        }
        ui.label(
            RichText::new(secret_label(editor.provider, editor.existing.is_none())).color(p.text),
        );
        let _ = ui.add_sized(
            [ui.available_width(), 24.0],
            TextEdit::singleline(&mut editor.secret)
                .password(true)
                .id_salt("account-secret"),
        );
        ui.add_space(6.0);
        ui.label(RichText::new(help_text(editor.provider)).color(p.muted));
        if let Some(error) = &editor.error {
            ui.colored_label(p.danger, error);
        }
        if editor.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Connecting to the provider…").color(p.muted));
            });
        }
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(
                    !editor.busy,
                    crate::ui::primary_button("Save & connect", &p),
                )
                .clicked()
                && save_account(app, state, editor)
            {
                keep = false;
            }
            if ui
                .add_enabled(!editor.busy, crate::ui::subtle_button("Cancel", &p))
                .clicked()
            {
                keep = false;
            }
            if let Some(url) = api_key_url(editor.provider)
                && ui
                    .add_enabled(!editor.busy, crate::ui::subtle_button("Get API key", &p))
                    .clicked()
            {
                open_external(url);
            }
        });
    });
    // A backdrop click must not discard a typed secret; Escape, X and Cancel
    // close the editor.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    let should_close = modal.should_close() && escape;
    let just_opened = editor.just_opened;
    editor.just_opened = false;
    if should_close && !just_opened && !editor.busy {
        keep = false;
    }
    keep
}

fn save_account(
    app: &mut App,
    _state: &mut AccountsState,
    editor: &mut AccountEditorState,
) -> bool {
    if editor.busy {
        return false;
    }
    let display_name = editor.name.trim();
    if display_name.is_empty() {
        app.toast("Enter an account name.", true);
        return false;
    }
    if editor.existing.is_none() && editor.secret.is_empty() {
        app.toast("Enter the password or access token.", true);
        return false;
    }
    if editor.provider == AccountProvider::Mega && editor.user.trim().is_empty() {
        app.toast("Enter the MEGA email address.", true);
        return false;
    }
    if editor.provider == AccountProvider::WebDav {
        let url = editor.server.trim();
        let valid = url.starts_with("http://") || url.starts_with("https://");
        if !valid {
            app.toast("Enter a valid HTTP or HTTPS WebDAV URL.", true);
            return false;
        }
    }
    let account = Account {
        id: editor
            .existing
            .as_ref()
            .map(|account| account.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        provider: editor.provider,
        provider_name: provider_name(editor.provider).into(),
        display_name: display_name.to_owned(),
        user_name: editor.user.trim().to_owned(),
        server_url: editor.server.trim().to_owned(),
        is_active: editor
            .existing
            .as_ref()
            .is_none_or(|account| account.is_active),
    };
    editor.busy = true;
    editor.pending_id.clone_from(&account.id);
    let request = match &app.service {
        Ok(service) => Ok(service.spawn_save_account(account, Some(editor.secret.clone()))),
        Err(error) => Err(error.clone()),
    };
    match request {
        Ok(request_id) => {
            editor.save_request = request_id;
            // The editor stays open until AppEvent::AccountSaved arrives.
            false
        }
        Err(error) => {
            editor.busy = false;
            editor.error = Some(error.clone());
            app.toast(error, true);
            false
        }
    }
}

fn confirm_remove_modal(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut AccountsState,
    account: &Account,
) -> bool {
    let p = app.palette();
    let mut keep = true;
    let modal = egui::Modal::new(egui::Id::new("remove-account")).show(ctx, |ui| {
        ui.set_width(380.0);
        crate::ui::dialogs::right_aligned_row(ui, |ui| {
            if crate::ui::dialogs::close_button(ui, &p) {
                keep = false;
            }
        });
        ui.label(
            RichText::new(format!(
                "Remove {}? The encrypted credential will also be deleted.",
                account.display_name
            ))
            .color(p.text),
        );
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(crate::ui::subtle_button("Cancel", &p)).clicked() {
                keep = false;
            }
            if ui
                .add_enabled(
                    !state.busy,
                    egui::Button::new(RichText::new("Remove").color(p.accent_text)).fill(p.danger),
                )
                .clicked()
            {
                state.busy = true;
                let result = match &app.service {
                    Ok(service) => service.remove_account(&account.id),
                    Err(error) => Err(crate::error::AppError::Validation(error.clone())),
                };
                state.busy = false;
                match result {
                    Ok(accounts) => {
                        set_accounts(app, state, accounts);
                        state.selected_id = None;
                        keep = false;
                    }
                    Err(error) => app.toast(error.to_string(), true),
                }
            }
        });
    });
    let should_close = modal.should_close();
    let just_opened = state.confirm_just_opened;
    state.confirm_just_opened = false;
    if should_close && !just_opened {
        keep = false;
    }
    !keep
}

#[cfg(test)]
mod tests {
    use super::{help_text, is_debrid, secret_label};
    use crate::model::AccountProvider;

    #[test]
    fn debrid_providers_get_the_token_labels() {
        for provider in [
            AccountProvider::AllDebrid,
            AccountProvider::RealDebrid,
            AccountProvider::DebridLink,
            AccountProvider::Premiumize,
            AccountProvider::TorBox,
        ] {
            assert!(is_debrid(provider));
            assert_eq!(secret_label(provider, true), "API key / access token");
        }
        assert!(!is_debrid(AccountProvider::Mega));
    }

    #[test]
    fn every_provider_has_help_text() {
        for provider in super::PROVIDERS {
            assert!(!help_text(provider).is_empty());
        }
    }
}
