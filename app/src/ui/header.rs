//! Header bar (`MainForm.BuildHeader`).

use eframe::egui::{self, Align, Layout, RichText};

use crate::{
    app::App,
    model::{Share, ThemeMode},
    theme::Palette,
    ui::{ghost_button, open_external, primary_button},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let compact = crate::ui::main_window::compact(ui);
    let (header_btn, accounts_btn, button_height, theme_width, theme_height) = if compact {
        (84.0, 118.0, 30.0, 110.0, 26.0)
    } else {
        (96.0, 142.0, 38.0, 124.0, 30.0)
    };
    let repository = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.repository_url.clone())
        .unwrap_or_default();
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        if app.icon.is_none()
            && let Some(icon) = App::icon_data()
        {
            app.icon = Some(ui.ctx().load_texture(
                "app-icon",
                egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                ),
                egui::TextureOptions::LINEAR,
            ));
        }
        if let Some(texture) = &app.icon {
            ui.add(egui::Image::new(egui::load::SizedTexture::new(
                texture.id(),
                egui::vec2(20.0, 20.0),
            )));
            ui.add_space(2.0);
        }
        ui.label(
            RichText::new("Cloud Folder Browser")
                .size(17.0)
                .strong()
                .color(p.text),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme_select(app, ui, &p, theme_width, theme_height);
            let account_count = app
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.accounts.len())
                .unwrap_or(0);
            // MainForm.UpdateAccountButtonState: "Accounts (n)".
            let accounts_label = if account_count > 0 {
                format!("Accounts ({account_count})")
            } else {
                "Accounts".to_owned()
            };
            if ui
                .add_sized(
                    [accounts_btn, button_height],
                    primary_button(&accounts_label, &p),
                )
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::Accounts(
                    crate::ui::dialogs::accounts::AccountsState::new(app),
                );
                app.dialogs.push(dialog);
            }
            if ui
                .add_sized([header_btn, button_height], ghost_button("Settings", &p))
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::Settings(
                    crate::ui::dialogs::settings::SettingsState::new(app),
                );
                app.dialogs.push(dialog);
            }
            if ui
                .add_sized([header_btn, button_height], ghost_button("FogLink", &p))
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::FogLink(
                    crate::ui::dialogs::fog_link::FogLinkState::new(app),
                );
                app.dialogs.push(dialog);
            }
            if ui
                .add_sized([header_btn, button_height], ghost_button("Save list", &p))
                .clicked()
            {
                save_share_list(app);
            }
            if ui
                .add_sized([header_btn, button_height], ghost_button("Open list", &p))
                .clicked()
            {
                open_share_list(app);
            }
            let link = ui.add(egui::Link::new(
                RichText::new(format!("v {}", env!("CARGO_PKG_VERSION")))
                    .size(12.0)
                    .strong()
                    .color(p.accent),
            ));
            if link.clicked() && !repository.is_empty() {
                open_external(&repository);
            }
        });
    });
}

fn theme_select(app: &mut App, ui: &mut egui::Ui, p: &Palette, width: f32, height: f32) {
    let mut mode = app.theme_mode;
    let label = match mode {
        ThemeMode::System => "System",
        ThemeMode::Light => "Light",
        ThemeMode::Dark => "Dark",
    };
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = height;
        egui::ComboBox::from_id_salt("theme-select")
            .width(width)
            .selected_text(RichText::new(label).color(p.text))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut mode, ThemeMode::System, "System");
                ui.selectable_value(&mut mode, ThemeMode::Light, "Light");
                ui.selectable_value(&mut mode, ThemeMode::Dark, "Dark");
            });
    });
    if mode != app.theme_mode {
        app.set_theme_mode(ui.ctx(), mode);
    }
}

/// Parses the share list file written by "Save list": either one
/// `name<TAB>key` line per share or a JSON snapshot with a `shares` array.
pub fn parse_share_list(content: &str) -> Result<Vec<Share>, String> {
    let trimmed = content.trim();
    let created_utc = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if trimmed.starts_with('{') {
        #[derive(serde::Deserialize)]
        struct ListFile {
            #[serde(default)]
            shares: Vec<Share>,
        }
        let parsed: ListFile = serde_json::from_str(trimmed).map_err(|error| error.to_string())?;
        let mut shares = Vec::new();
        for share in parsed.shares {
            if share.key.trim().is_empty() {
                return Err("The share list contains an entry without a link.".into());
            }
            shares.push(share);
        }
        return Ok(shares);
    }
    let mut shares = Vec::new();
    for line in trimmed.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let tab = line.find('\t');
        shares.push(Share {
            id: format!("share-{}", uuid::Uuid::new_v4()),
            name: tab.map_or_else(|| line.trim().to_owned(), |index| line[..index].to_owned()),
            provider: String::new(),
            key: tab.map_or_else(
                || line.trim().to_owned(),
                |index| line[index + 1..].trim().to_owned(),
            ),
            created_utc: created_utc.clone(),
        });
    }
    Ok(shares)
}

fn open_share_list(app: &mut App) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Share list", &["txt", "json"])
        .pick_file()
    else {
        return;
    };
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) => {
            app.toast(format!("Could not read the list: {error}"), true);
            return;
        }
    };
    let shares = match parse_share_list(&content) {
        Ok(shares) => shares,
        Err(error) => {
            app.toast(error, true);
            return;
        }
    };
    let mut imported = 0_usize;
    let mut error = None;
    for share in &shares {
        match &app.service {
            Ok(service) => match service.save_share(share.clone()) {
                Ok(_) => imported += 1,
                Err(cause) => {
                    error = Some(cause.to_string());
                    break;
                }
            },
            Err(cause) => {
                error = Some(cause.clone());
                break;
            }
        }
    }
    if imported > 0
        && let Ok(service) = &app.service
        && let Ok(snapshot) = service.get_snapshot()
    {
        app.set_snapshot(snapshot);
    }
    match error {
        Some(error) => app.toast(error, true),
        None => app.toast(
            format!("Opened list with {} share(s).", shares.len()),
            false,
        ),
    }
}

fn save_share_list(app: &mut App) {
    let lines: Vec<String> = app
        .snapshot
        .as_ref()
        .map(|snapshot| {
            snapshot
                .shares
                .iter()
                .map(|share| format!("{}\t{}", share.name, share.key))
                .collect()
        })
        .unwrap_or_default();
    let Some(path) = rfd::FileDialog::new()
        .set_file_name("cloud-folder-browser-shares.txt")
        .add_filter("Text", &["txt"])
        .save_file()
    else {
        return;
    };
    match std::fs::write(&path, lines.join("\n")) {
        Ok(()) => app.toast("Share list saved.", false),
        Err(error) => app.toast(format!("Could not save the list: {error}"), true),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_share_list;

    #[test]
    fn parses_the_text_share_list() -> Result<(), Box<dyn std::error::Error>> {
        let shares = parse_share_list("MEGA / Family\thttps://mega.nz/folder/abc#def\n")?;
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0].name, "MEGA / Family");
        assert_eq!(shares[0].key, "https://mega.nz/folder/abc#def");
        Ok(())
    }

    #[test]
    fn parses_a_json_snapshot_and_rejects_a_share_without_a_link()
    -> Result<(), Box<dyn std::error::Error>> {
        let json = r#"{"shares":[{"id":"s1","name":"One","provider":"","key":"https://example/1","createdUtc":"2024-01-01T00:00:00Z"}]}"#;
        let shares = parse_share_list(json)?;
        assert_eq!(shares.len(), 1);
        let invalid = r#"{"shares":[{"id":"s1","name":"One","provider":"","key":"  ","createdUtc":"2024-01-01T00:00:00Z"}]}"#;
        assert!(parse_share_list(invalid).is_err());
        Ok(())
    }
}
