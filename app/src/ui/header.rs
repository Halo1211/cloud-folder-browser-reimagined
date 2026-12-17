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
    let (header_btn, open_btn, accounts_btn, button_height, theme_width, theme_height) = if compact
    {
        (84.0, 84.0, 118.0, 30.0, 110.0, 26.0)
    } else {
        (96.0, 112.0, 142.0, 38.0, 124.0, 30.0)
    };
    let repository = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.repository_url.clone())
        .unwrap_or_default();
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        // Measured: the title ink starts 7 px inside the 20 px header padding.
        ui.add_space(7.0);
        ui.label(
            RichText::new("Cloud Folder Browser")
                .size(if compact { 20.0 } else { 26.0 })
                .family(crate::theme::fonts::semibold_family())
                .color(p.text),
        );
        // MainForm numbers its columns left to right: title, version link,
        // Open list (112), the three ghost buttons, Accounts (142), theme.
        // In this right-to-left group the calls below run right to left, with
        // the designer's margins between them.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            theme_select(app, ui, &p, theme_width, theme_height);
            ui.add_space(if compact { 6.0 } else { 10.0 });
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
            ui.add_space(6.0);
            if ui
                .add_sized([header_btn, button_height], ghost_button("Settings", &p))
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::Settings(
                    crate::ui::dialogs::settings::SettingsState::new(app),
                );
                app.dialogs.push(dialog);
            }
            ui.add_space(6.0);
            if ui
                .add_sized([header_btn, button_height], ghost_button("FogLink", &p))
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::FogLink(
                    crate::ui::dialogs::fog_link::FogLinkState::new(app),
                );
                app.dialogs.push(dialog);
            }
            ui.add_space(6.0);
            if ui
                .add_sized([header_btn, button_height], ghost_button("Save list", &p))
                .clicked()
            {
                save_share_list(app);
            }
            ui.add_space(6.0);
            if ui
                .add_sized([open_btn, button_height], ghost_button("Open list", &p))
                .clicked()
            {
                open_share_list(app);
            }
            ui.add_space(2.0);
            let link = ui.add(egui::Link::new(
                RichText::new(format!("v {}", env!("CARGO_PKG_VERSION")))
                    .size(12.0)
                    .strong()
                    .color(p.accent),
            ));
            // The reference link is underlined.
            ui.painter().line_segment(
                [link.rect.left_bottom(), link.rect.right_bottom()],
                egui::Stroke::new(1.0_f32, p.accent),
            );
            if link.clicked() && !repository.is_empty() {
                open_external(&repository);
            }
            ui.add_space(8.0);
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
    // Four extra pixels of height nudge the frame 2 px up, matching the
    // measured reference position (17..47).
    let (allocated, response) =
        ui.allocate_exact_size(egui::vec2(width, height + 4.0), egui::Sense::click());
    let rect = allocated.with_max_y(allocated.top() + height);
    let painter = ui.painter();
    // WinForms DropDownList combo: dark field inside a 1 px #8d8d8d frame and
    // a white arrow field, as measured in the reference screenshot.
    painter.rect_filled(rect, 0.0, p.input);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x8d, 0x8d, 0x8d)),
        egui::StrokeKind::Inside,
    );
    crate::ui::combo_arrow_field(
        ui,
        rect,
        28.0,
        egui::Color32::WHITE,
        egui::Color32::from_rgb(0x30, 0x30, 0x30),
    );
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        p.text,
    );
    // The combo is hand-painted, so it must register its own accessibility
    // node and focus ring.
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, format!("Theme: {label}"))
    });
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Outside,
        );
    }
    egui::Popup::menu(&response).width(width).show(|ui| {
        ui.selectable_value(&mut mode, ThemeMode::System, "System");
        ui.selectable_value(&mut mode, ThemeMode::Light, "Light");
        ui.selectable_value(&mut mode, ThemeMode::Dark, "Dark");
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
