//! Cloud files / Local files panes with the draggable separator
//! (`MainForm.BuildFileWorkspace` + `panelResize.ts`).

use eframe::egui::{self, RichText};

use crate::{
    app::App,
    theme::Palette,
    ui::{open_external, place, section_box},
    widgets::{
        file_tree::{TreeMenu, TreeResponse},
        splitter::{clamp_split_percent, split_percent_for_keyboard},
    },
};

const SEPARATOR_WIDTH: f32 = 16.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.palette();
    let width = ui.available_width();
    let height = ui.available_height();
    let available = (width - SEPARATOR_WIDTH).max(1.0);
    let split = clamp_split_percent(app.main.split_percent, available);
    let cloud_width = available * split / 100.0;
    let local_width = available - cloud_width;

    let (workspace, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let cloud_rect =
        egui::Rect::from_min_size(workspace.min, egui::vec2(cloud_width, workspace.height()));
    let separator_rect = egui::Rect::from_min_size(
        egui::pos2(cloud_rect.right(), workspace.top()),
        egui::vec2(SEPARATOR_WIDTH, workspace.height()),
    );
    let local_rect = egui::Rect::from_min_size(
        egui::pos2(separator_rect.right(), workspace.top()),
        egui::vec2(local_width, workspace.height()),
    );

    handle_separator(app, ui, separator_rect, available, &p);

    let mut cloud_response = TreeResponse::default();
    place(ui, cloud_rect, |ui| {
        section_box(ui, cloud_rect.size(), &p, egui::Margin::ZERO, |ui| {
            pane_title(ui, &p, "Cloud folder");
            let body = ui.available_rect_before_wrap();
            place(ui, body, |ui| {
                cloud_response = app.main.cloud_tree.show(ui, &p, TreeMenu::Cloud);
            });
        });
    });
    if cloud_response.check_changed {
        app.main.update_selected();
    }

    let mut local_response = TreeResponse::default();
    place(ui, local_rect, |ui| {
        section_box(ui, local_rect.size(), &p, egui::Margin::ZERO, |ui| {
            pane_title(ui, &p, "Local folder");
            let body = ui.available_rect_before_wrap();
            place(ui, body, |ui| {
                local_response = app.main.local_tree.show(ui, &p, TreeMenu::Local);
            });
        });
    });
    if local_response.open_folder {
        open_external(&app.main.local_path);
    }
    if local_response.refresh_folder {
        refresh_local_folder(app);
    }
}

fn refresh_local_folder(app: &mut App) {
    let request = match &app.service {
        Ok(service) => Ok(service.spawn_refresh_local_folder()),
        Err(error) => Err(error.clone()),
    };
    match request {
        Ok(request_id) => {
            app.local_folder_request = request_id;
            app.main.set_status("Refreshing local folder…", None);
        }
        Err(error) => app.main.set_status(error, Some(0.0)),
    }
}

fn handle_separator(
    app: &mut App,
    ui: &mut egui::Ui,
    rect: egui::Rect,
    available: f32,
    p: &Palette,
) {
    let response = ui.interact(
        rect,
        ui.id().with("file-separator"),
        egui::Sense::click_and_drag(),
    );
    // The splitter is focusable and mouse-only otherwise; name it for
    // assistive tech.
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Resize panes"));
    let hovered = response.hovered() || response.dragged();
    let show_grip = hovered || response.has_focus();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let mut persist = false;
    if response.dragged() {
        let delta = response.drag_delta().x / available * 100.0;
        app.main.split_percent = clamp_split_percent(app.main.split_percent + delta, available);
        app.main.split_dirty = true;
    }
    if response.drag_stopped() {
        persist = true;
    }
    if response.double_clicked() {
        app.main.split_percent = 50.0;
        app.main.split_dirty = true;
        persist = true;
    }
    if response.has_focus() {
        let mut requested = None;
        ui.input(|input| {
            for key in [
                "ArrowLeft",
                "ArrowRight",
                "ArrowUp",
                "ArrowDown",
                "PageUp",
                "PageDown",
                "Home",
                "End",
            ] {
                if input.key_pressed(match key {
                    "ArrowLeft" => egui::Key::ArrowLeft,
                    "ArrowRight" => egui::Key::ArrowRight,
                    "ArrowUp" => egui::Key::ArrowUp,
                    "ArrowDown" => egui::Key::ArrowDown,
                    "PageUp" => egui::Key::PageUp,
                    "PageDown" => egui::Key::PageDown,
                    "Home" => egui::Key::Home,
                    _ => egui::Key::End,
                }) {
                    requested = split_percent_for_keyboard(
                        app.main.split_percent,
                        key,
                        available,
                        input.modifiers.shift,
                    );
                }
            }
        });
        if let Some(next) = requested {
            app.main.split_percent = next;
            app.main.split_dirty = true;
            persist = true;
        }
    }
    if persist {
        save_split(app);
    }
    let color = if hovered { p.accent } else { p.border };
    let x = rect.center().x;
    // Dotted grip, like `.panel-separator::before` in the old stylesheet;
    // at rest the reference separator is a plain strip, so only show it on
    // hover, while dragging or when the splitter has keyboard focus.
    if show_grip {
        let mut y = rect.center().y - 9.0;
        while y <= rect.center().y + 9.0 {
            ui.painter().circle_filled(egui::pos2(x, y), 1.0, color);
            y += 4.0;
        }
    }
}

fn save_split(app: &mut App) {
    let Some(snapshot) = &mut app.snapshot else {
        return;
    };
    let mut settings = snapshot.settings.clone();
    settings.file_split_percent = app.main.split_percent;
    let result = match &app.service {
        Ok(service) => service.save_settings(settings),
        Err(_) => return,
    };
    match result {
        Ok(saved) => {
            snapshot.settings = saved;
            app.main.split_dirty = false;
        }
        Err(error) => app.toast(error.to_string(), true),
    }
}

fn pane_title(ui: &mut egui::Ui, p: &Palette, title: &str) {
    let height = if crate::ui::main_window::compact(ui) {
        26.0
    } else {
        38.0
    };
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0.0, p.surface);
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0_f32, p.border),
    );
    place(ui, rect.shrink2(egui::vec2(18.0, 0.0)), |ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(title)
                    .size(17.0)
                    .family(crate::theme::fonts::semibold_family())
                    .color(p.text),
            );
        });
    });
}
