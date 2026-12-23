//! Cloud share and local folder source cards (`MainForm.BuildSourceBar`).

use eframe::egui::{self, RichText, TextEdit};

use crate::{
    app::App,
    ui::{place_widget, primary_button, section_box, subtle_button},
};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let compact = crate::ui::main_window::compact(ui);
    let height = ui.available_height();
    let width = (ui.available_width() - 16.0) / 2.0;
    // WinForms paddings: the cloud card is (12, 8, 12, 10); the local card
    // balances its single field with (12, 17, 12, 1).
    let cloud_padding = egui::Margin::symmetric(12, 8);
    let local_padding = egui::Margin {
        left: 12,
        right: 12,
        top: 17,
        bottom: 1,
    };
    ui.horizontal(|ui| {
        section_box(ui, egui::vec2(width, height), &p, cloud_padding, |ui| {
            cloud_section(app, ui, compact)
        });
        ui.add_space(16.0);
        section_box(ui, egui::vec2(width, height), &p, local_padding, |ui| {
            local_section(app, ui, compact)
        });
    });
}

fn section_title(ui: &mut egui::Ui, p: &crate::theme::Palette, title: &str, compact: bool) {
    let height = if compact { 22.0 } else { 24.0 };
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    crate::ui::place_with_layout(
        ui,
        rect,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                RichText::new(title)
                    .size(14.0)
                    .family(crate::theme::fonts::semibold_family())
                    .color(p.text),
            );
        },
    );
}

fn cloud_section(app: &mut App, ui: &mut egui::Ui, compact: bool) {
    let p = app.palette();
    section_title(ui, &p, "Cloud share", compact);
    ui.add_space(1.0);

    let selected_name = app
        .snapshot
        .as_ref()
        .and_then(|snapshot| {
            snapshot
                .shares
                .iter()
                .find(|share| share.id == app.main.selected_share_id)
        })
        .map(|share| share.name.clone())
        .unwrap_or_default();
    let selected_id = app.main.selected_share_id.clone();

    // Row 1 (reference 38 px): share combo 422x30, then Add/Edit/Delete
    // columns 72/72/92 whose buttons are 66/66/86 with a 6 px right margin.
    let row1 = if compact { 28.0 } else { 38.0 };
    let (row, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row1), egui::Sense::hover());
    let scale = ((row.width() - 140.0) / 236.0).clamp(0.45, 1.0);
    let combo_cell = (row.width() - 236.0 * scale).max(60.0);
    let combo_height = (row1 - 8.0).max(20.0);
    let combo_rect = egui::Rect::from_min_size(row.min, egui::vec2(combo_cell - 8.0, combo_height));
    let add_rect = egui::Rect::from_min_size(
        egui::pos2(row.left() + combo_cell, row.top()),
        egui::vec2(66.0 * scale, row1),
    );
    let edit_rect = egui::Rect::from_min_size(
        egui::pos2(add_rect.right() + 6.0, row.top()),
        egui::vec2(66.0 * scale, row1),
    );
    let delete_rect = egui::Rect::from_min_size(
        egui::pos2(edit_rect.right() + 6.0, row.top()),
        egui::vec2(86.0 * scale, row1),
    );

    let enabled = !app.main.share_loading;
    let mut picked: Option<(String, String)> = None;
    if let Some(snapshot) = &app.snapshot {
        crate::ui::place_with_layout(
            ui,
            combo_rect,
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().interact_size.y = combo_height;
                {
                    let widgets = &mut ui.style_mut().visuals.widgets;
                    for widget in [
                        &mut widgets.inactive,
                        &mut widgets.hovered,
                        &mut widgets.active,
                        &mut widgets.open,
                    ] {
                        widget.weak_bg_fill = p.input;
                        widget.bg_fill = p.input;
                        widget.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
                    }
                }
                let combo = ui
                    .add_enabled_ui(enabled, |ui| {
                        egui::ComboBox::from_id_salt("share-select")
                            .width(combo_rect.width())
                            .selected_text(RichText::new(selected_name.clone()).color(p.text))
                            .show_ui(ui, |ui| {
                                for share in &snapshot.shares {
                                    if ui
                                        .selectable_label(selected_id == share.id, &share.name)
                                        .clicked()
                                    {
                                        picked = Some((share.id.clone(), share.key.clone()));
                                    }
                                }
                            })
                    })
                    .inner;
                combo.response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, enabled, "Share selector")
                });
                // WinForms highlights the selected item in a focused DropDownList.
                if combo.response.has_focus() {
                    let text_width = crate::ui::text_width(ui, &selected_name, 13.0);
                    let selection = egui::Rect::from_min_size(
                        egui::pos2(combo_rect.left() + 3.0, combo_rect.top() + 3.0),
                        egui::vec2((text_width + 6.0).min(combo_rect.width() - 30.0), 23.0),
                    );
                    ui.painter().rect_filled(
                        selection,
                        0.0,
                        egui::Color32::from_rgb(0x00, 0x78, 0xd7),
                    );
                    ui.painter().text(
                        selection.left_center() + egui::vec2(3.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        &selected_name,
                        egui::FontId::proportional(13.0),
                        egui::Color32::WHITE,
                    );
                }
                crate::ui::combo_arrow_field(
                    ui,
                    combo_rect,
                    25.0,
                    egui::Color32::from_rgb(0xf0, 0xf0, 0xf0),
                    egui::Color32::BLACK,
                );
            },
        );
    }
    if let Some((id, key)) = picked {
        app.main.selected_share_id = id;
        app.main.share_key = key;
        app.main.share_dirty = true;
    }
    let share_loading = app.main.share_loading;
    let add_clicked = ui
        .add_enabled_ui(!share_loading, |ui| {
            place_widget(ui, add_rect, subtle_button("Add", &p))
        })
        .inner
        .clicked();
    if add_clicked {
        app.dialogs.push(crate::ui::dialogs::Dialog::ShareEditor(
            crate::ui::dialogs::share_editor::ShareEditorState::new(None),
        ));
    }
    let shares = app
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.shares.as_slice())
        .unwrap_or_default();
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
    let selected_share = shares
        .iter()
        .find(|share| share.id == app.main.selected_share_id)
        .cloned();
    let edit_clicked = crate::ui::place_with_layout(
        ui,
        edit_rect,
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.add_enabled_ui(!share_loading && edit_target.is_some(), |ui| {
                ui.add_sized(edit_rect.size(), subtle_button(edit_label, &p))
            })
            .inner
            .on_hover_text(if edit_target.is_some() {
                "Edit the selected share"
            } else {
                "Select a share first"
            })
            .clicked()
        },
    );
    if edit_clicked && let Some(target) = edit_target {
        app.dialogs.push(crate::ui::dialogs::Dialog::ShareEditor(
            crate::ui::dialogs::share_editor::ShareEditorState::new(Some(target)),
        ));
    }
    let delete_clicked = crate::ui::place_with_layout(
        ui,
        delete_rect,
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.add_enabled_ui(!share_loading && selected_share.is_some(), |ui| {
                ui.add_sized(delete_rect.size(), subtle_button("Delete", &p))
            })
            .inner
            .on_hover_text(if selected_share.is_some() {
                "Delete the selected share"
            } else {
                "Select a share first"
            })
            .clicked()
        },
    );
    if delete_clicked && let Some(share) = selected_share {
        app.dialogs.push(crate::ui::dialogs::Dialog::DeleteShare(
            crate::ui::dialogs::share_editor::DeleteShareState { share },
        ));
    }

    ui.add_space(8.0);

    // Row 2: same height as row 1; Connect and Browse share one width.
    let row2 = row1;
    let (row, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row2), egui::Sense::hover());
    let connect_width = (112.0 * scale).max(60.0);
    let input_rect = egui::Rect::from_min_size(
        row.min,
        egui::vec2(
            (row.width() - connect_width - 8.0).max(60.0),
            (row2 - 7.0).max(20.0),
        ),
    );
    let connect_rect = egui::Rect::from_min_size(
        egui::pos2(input_rect.right() + 8.0, row.top()),
        egui::vec2(connect_width, row2),
    );
    let mut key = app.main.share_key.clone();
    path_input(ui, input_rect, &mut key, p.surface_raised, &p);
    let enabled = !app.main.share_loading;
    crate::ui::place_with_layout(
        ui,
        connect_rect,
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            let clicked = ui
                .add_enabled_ui(enabled, |ui| {
                    ui.add_sized(connect_rect.size(), primary_button("Connect", &p))
                })
                .inner
                .clicked();
            if clicked {
                connect_share(app);
            }
        },
    );
}

/// Read-only path field painted in the colours the reference uses for that
/// control (the share path is a plain surface, the local path is raised).
fn path_input(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    text: &mut String,
    fill: egui::Color32,
    p: &crate::theme::Palette,
) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, fill);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, p.frame_border),
        egui::StrokeKind::Inside,
    );
    let inner = egui::Rect::from_min_max(
        rect.min + egui::vec2(4.0, 0.0),
        rect.max - egui::vec2(2.0, 0.0),
    );
    // Centre the text vertically: a text edit stretched to the full field
    // height draws its text against the top edge.
    let text_rect = egui::Rect::from_center_size(
        inner.center(),
        egui::vec2(inner.width(), 20.0_f32.min(inner.height())),
    );
    crate::ui::place_with_layout(
        ui,
        text_rect,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let response = ui.add_sized(
                text_rect.size(),
                TextEdit::singleline(text).frame(false).interactive(false),
            );
            // The field cannot be focused or scrolled, so long paths are only
            // readable from the tooltip.
            response.on_hover_text(text.as_str());
        },
    );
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

fn local_section(app: &mut App, ui: &mut egui::Ui, compact: bool) {
    let p = app.palette();
    section_title(ui, &p, "Local folder", compact);
    // `.local-section .section-body` centers its single field row.
    let row_height = if compact { 28.0 } else { 38.0 };
    let body = ui.available_rect_before_wrap();
    let row = egui::Rect::from_center_size(
        egui::pos2(body.center().x, body.center().y),
        egui::vec2(body.width(), row_height),
    );
    let browse_width = (112.0_f32.min(row.width() * 0.4)).max(52.0);
    let input_rect = egui::Rect::from_min_size(
        row.min,
        egui::vec2(
            (row.width() - browse_width - 8.0).max(60.0),
            (row_height - 7.0).max(20.0),
        ),
    );
    let browse_rect = egui::Rect::from_min_size(
        egui::pos2(input_rect.right() + 8.0, row.top()),
        egui::vec2(browse_width, row.height()),
    );
    let mut path = app.main.local_path.clone();
    path_input(ui, input_rect, &mut path, p.surface_raised, &p);
    if place_widget(ui, browse_rect, primary_button("Browse", &p)).clicked() {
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
