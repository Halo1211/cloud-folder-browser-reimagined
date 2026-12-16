//! Cloud share and local folder source cards (`MainForm.BuildSourceBar`).

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    ui::{place, place_widget, primary_button, row_cells, section_box, subtle_button},
};

const GAP: f32 = 8.0;

fn row_height(ui: &egui::Ui) -> f32 {
    if crate::ui::main_window::compact(ui) {
        28.0
    } else {
        36.0
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let height = ui.available_height();
    let width = (ui.available_width() - 16.0) / 2.0;
    ui.horizontal(|ui| {
        section_box(
            ui,
            egui::vec2(width, height),
            &p,
            egui::vec2(12.0, 8.0),
            |ui| cloud_section(app, ui),
        );
        ui.add_space(16.0);
        section_box(
            ui,
            egui::vec2(width, height),
            &p,
            egui::vec2(12.0, 8.0),
            |ui| local_section(app, ui),
        );
    });
}

fn section_title(ui: &mut egui::Ui, p: &crate::theme::Palette, title: &str) {
    let height = if crate::ui::main_window::compact(ui) {
        22.0
    } else {
        24.0
    };
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    place(ui, rect, |ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(RichText::new(title).size(14.0).strong().color(p.text));
        });
    });
}

fn cloud_section(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    section_title(ui, &p, "Cloud share");
    ui.add_space(8.0);

    let shares = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.shares.clone())
        .unwrap_or_default();
    let selected_name = shares
        .iter()
        .find(|share| share.id == app.main.selected_share_id)
        .map(|share| share.name.clone())
        .unwrap_or_default();

    let cells = row_cells(ui, row_height(ui), &[72.0, 72.0, 92.0], GAP);
    let enabled = !app.main.share_loading;
    place(ui, cells[0], |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            egui::ComboBox::from_id_salt("share-select")
                .width(cells[0].width() - 4.0)
                .selected_text(RichText::new(selected_name).color(p.text))
                .show_ui(ui, |ui| {
                    for share in &shares {
                        if ui
                            .selectable_label(share.id == app.main.selected_share_id, &share.name)
                            .clicked()
                        {
                            app.main.selected_share_id.clone_from(&share.id);
                            app.main.share_key.clone_from(&share.key);
                        }
                    }
                });
        });
    });
    if place_widget(ui, cells[1], subtle_button("Add", &p)).clicked() {
        app.dialogs.push(crate::ui::dialogs::Dialog::ShareEditor(
            crate::ui::dialogs::share_editor::ShareEditorState::new(None),
        ));
    }
    let edit_target = app
        .main
        .pending_share_edit
        .as_ref()
        .and_then(|id| shares.iter().find(|share| &share.id == id))
        .or_else(|| {
            shares
                .iter()
                .find(|share| share.id == app.main.selected_share_id)
        })
        .cloned();
    let edit_label = if app.main.pending_share_edit.is_some() {
        "Fix link"
    } else {
        "Edit"
    };
    if place_widget(ui, cells[2], subtle_button(edit_label, &p)).clicked() {
        app.dialogs.push(crate::ui::dialogs::Dialog::ShareEditor(
            crate::ui::dialogs::share_editor::ShareEditorState::new(edit_target),
        ));
    }
    place(ui, cells[3], |ui| {
        if ui
            .add_enabled(shares.len() > 1, subtle_button("Delete", &p))
            .clicked()
            && let Some(share) = shares
                .iter()
                .find(|share| share.id == app.main.selected_share_id)
                .cloned()
        {
            app.dialogs.push(crate::ui::dialogs::Dialog::DeleteShare(
                crate::ui::dialogs::share_editor::DeleteShareState { share },
            ));
        }
    });
    ui.add_space(8.0);

    let cells = row_cells(ui, row_height(ui), &[104.0], GAP);
    let mut key = app.main.share_key.clone();
    let _ = place_widget(
        ui,
        cells[0],
        TextEdit::singleline(&mut key).interactive(false),
    );
    let enabled = !app.main.share_loading;
    place(ui, cells[1], |ui| {
        if ui
            .add_enabled(enabled, primary_button("Connect", &p))
            .clicked()
        {
            connect_share(app);
        }
    });
}

fn connect_share(app: &mut App) {
    let id = app.main.selected_share_id.clone();
    if id.is_empty() {
        app.main.set_status("Choose a cloud share first", Some(0.0));
        return;
    }
    let token = app.share_request + 1;
    let error = match &app.service {
        Ok(service) => {
            service.spawn_connect_share(id, token);
            None
        }
        Err(error) => Some(error.clone()),
    };
    match error {
        Some(error) => app.main.set_status(error, Some(0.0)),
        None => {
            app.share_request = token;
            app.main.share_loading = true;
            app.main.set_status("Loading cloud folder…", None);
        }
    }
}

fn local_section(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    section_title(ui, &p, "Local folder");
    // `.local-section .section-body` centers its single field row.
    let height = row_height(ui);
    ui.add_space(((ui.available_height() - height) / 2.0).max(0.0));
    let cells = row_cells(ui, height, &[112.0], GAP);
    let mut path = app.main.local_path.clone();
    let _ = place_widget(
        ui,
        cells[0],
        TextEdit::singleline(&mut path).interactive(false),
    );
    if place_widget(ui, cells[1], primary_button("Browse", &p)).clicked() {
        browse_local_folder(app);
    }
}

fn browse_local_folder(app: &mut App) {
    let mut dialog = rfd::FileDialog::new();
    if !app.main.local_path.is_empty() {
        dialog = dialog.set_directory(&app.main.local_path);
    }
    let Some(folder) = dialog.pick_folder() else {
        return;
    };
    let path = folder.to_string_lossy().to_string();
    let request = match &app.service {
        Ok(service) => Ok(service.spawn_select_local_folder(path.clone())),
        Err(error) => Err(error.clone()),
    };
    match request {
        Ok(request_id) => {
            app.local_folder_request = request_id;
            app.main.set_status(format!("Scanning {path}…"), None);
        }
        Err(error) => app.main.set_status(error, Some(0.0)),
    }
}
