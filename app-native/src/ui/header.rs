//! Header bar (`MainForm.BuildHeader`).

use eframe::egui::{self, Align, Layout, RichText};

use crate::{
    app::App,
    model::ThemeMode,
    theme::Palette,
    ui::{ghost_button, open_external, primary_button},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let repository = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.repository_url.clone())
        .unwrap_or_default();
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.label(
            RichText::new("Cloud Folder Browser")
                .size(17.0)
                .strong()
                .color(p.text),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme_select(app, ui, &p);
            if ui
                .add_sized([142.0, 38.0], primary_button("Accounts", &p))
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::Accounts(
                    crate::ui::dialogs::accounts::AccountsState::new(app),
                );
                app.dialogs.push(dialog);
            }
            if ui
                .add_sized([96.0, 38.0], ghost_button("Settings", &p))
                .clicked()
            {
                let dialog = crate::ui::dialogs::Dialog::Settings(
                    crate::ui::dialogs::settings::SettingsState::new(app),
                );
                app.dialogs.push(dialog);
            }
            let _ = ui.add_sized([96.0, 38.0], ghost_button("FogLink", &p));
            let _ = ui.add_sized([96.0, 38.0], ghost_button("Save list", &p));
            let _ = ui.add_sized([96.0, 38.0], ghost_button("Open list", &p));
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

fn theme_select(app: &mut App, ui: &mut egui::Ui, p: &Palette) {
    let mut mode = app.theme_mode;
    let label = match mode {
        ThemeMode::System => "System",
        ThemeMode::Light => "Light",
        ThemeMode::Dark => "Dark",
    };
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 30.0;
        egui::ComboBox::from_id_salt("theme-select")
            .width(124.0)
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
