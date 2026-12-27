//! `SyncPreviewForm`: "Review synchronization actions" with editable Action
//! and Target name per comparison row.

use eframe::egui::{self, Align, Layout, RichText, TextEdit};

use crate::{
    app::App,
    model::{ComparisonRow, SyncDifference, SyncPlanAction},
    ui::dialogs::Dialog,
};

const ACTIONS: [SyncPlanAction; 4] = [
    SyncPlanAction::Download,
    SyncPlanAction::Overwrite,
    SyncPlanAction::Skip,
    SyncPlanAction::Rename,
];

fn target_path_key(row: &ComparisonRow) -> Result<std::path::PathBuf, cfb_model::ModelError> {
    use cfb_model::paths::{apply_file_name_override, destination_key, get_safe_download_path};
    let cloud_path = if row.action == SyncPlanAction::Rename {
        apply_file_name_override(&row.cloud_path, &row.target_name)
    } else {
        row.cloud_path.clone()
    };
    get_safe_download_path(std::path::Path::new("."), &cloud_path)
        .map(|path| destination_key(&path))
}

/// Port of the checks in `SyncPreviewForm.Apply_Click`: a renamed file needs
/// a target name, and two transfers must not map to the same download path.
pub fn validate_preview_rows(rows: &[ComparisonRow]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        if row.action == SyncPlanAction::Skip {
            continue;
        }
        if row.difference == SyncDifference::PathConflict && row.action != SyncPlanAction::Rename {
            return Some(format!(
                "Choose Rename or Skip for {} because its local path is occupied.",
                row.file_name
            ));
        }
        let target_name = if row.action == SyncPlanAction::Rename {
            row.target_name.trim()
        } else {
            row.file_name.trim()
        };
        if row.action == SyncPlanAction::Rename && target_name.is_empty() {
            return Some("A renamed file must have a target name.".into());
        }
        let key = match target_path_key(row) {
            Ok(key) => key,
            Err(error) => return Some(error.to_string()),
        };
        if !seen.insert(key) {
            return Some(format!(
                "Multiple files map to the same download target: {target_name}"
            ));
        }
    }
    None
}

pub fn action_label(action: SyncPlanAction) -> &'static str {
    match action {
        SyncPlanAction::Download => "Download",
        SyncPlanAction::Overwrite => "Overwrite",
        SyncPlanAction::Skip => "Skip",
        SyncPlanAction::Rename => "Rename",
    }
}

pub fn difference_label(difference: SyncDifference) -> &'static str {
    // The WinForms grid binds the enum directly, so it shows the C# name.
    match difference {
        SyncDifference::Missing => "Missing",
        SyncDifference::UpToDate => "UpToDate",
        SyncDifference::SizeMismatch => "SizeMismatch",
        SyncDifference::ModifiedMismatch => "ModifiedMismatch",
        SyncDifference::ChecksumMismatch => "ChecksumMismatch",
        SyncDifference::Unverified => "Unverified",
        SyncDifference::PathConflict => "Path conflict",
    }
}

pub struct SyncPreviewState {
    /// Distinguishes stacked instances of this dialog (they share one id
    /// otherwise, and a click would reach both).
    pub instance_id: u64,
    pub working: Vec<ComparisonRow>,
    pub suggested: Vec<ComparisonRow>,
    pub busy: bool,
}

impl SyncPreviewState {
    pub fn new(rows: &[ComparisonRow]) -> Self {
        Self {
            instance_id: crate::ui::dialogs::next_dialog_instance(),
            working: rows.to_vec(),
            suggested: rows.to_vec(),
            busy: false,
        }
    }
}

pub fn show(
    ctx: &egui::Context,
    app: &mut App,
    state: &mut SyncPreviewState,
    opened: &mut Vec<Dialog>,
) -> bool {
    let p = app.palette();
    let mut keep = true;
    let width = (ctx.available_rect().width() - 80.0).min(1080.0);
    let modal =
        egui::Modal::new(egui::Id::new(("sync-preview", state.instance_id))).show(ctx, |ui| {
            ui.set_width(width);
            if crate::ui::dialogs::dialog_header(
                ui,
                "Review synchronization actions",
                &p,
                !state.busy,
            ) {
                keep = false;
            }
            ui.add_space(4.0);

            let selected: Vec<&ComparisonRow> = state
                .working
                .iter()
                .filter(|row| row.action != SyncPlanAction::Skip)
                .collect();
            let bytes = selected
                .iter()
                .map(|row| row.size_bytes)
                .fold(0_u64, u64::saturating_add);
            let skipped = state.working.len() - selected.len();
            ui.label(
                RichText::new(format!(
                    "{} transfer(s), {skipped} skipped, {:.2} MB selected",
                    selected.len(),
                    bytes as f64 / 1_048_576.0
                ))
                .color(p.muted),
            );
            ui.add_space(6.0);

            let table_height = (ctx.available_rect().height() - 280.0).max(160.0);
            table(ui, &p, state, table_height);

            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let continue_button =
                    ui.add_enabled(!state.busy, crate::ui::primary_button("Continue", &p));
                if ui
                    .add_enabled(!state.busy, crate::ui::subtle_button("Cancel", &p))
                    .clicked()
                {
                    keep = false;
                }
                if ui
                    .add_enabled(!state.busy, crate::ui::subtle_button("Reset suggested", &p))
                    .clicked()
                {
                    state.working.clone_from(&state.suggested);
                }
                if ui
                    .add_enabled(!state.busy, crate::ui::subtle_button("Transfer all", &p))
                    .clicked()
                {
                    for row in &mut state.working {
                        row.action = match row.difference {
                            SyncDifference::Missing => SyncPlanAction::Download,
                            SyncDifference::PathConflict => row.action,
                            _ => SyncPlanAction::Overwrite,
                        };
                    }
                }
                if continue_button.clicked() && continue_clicked(app, state, opened) {
                    keep = false;
                }
            });
        });
    // A backdrop click must not discard edited actions; Escape, X and Cancel
    // close the dialog.
    let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    if modal.should_close() && escape && !state.busy {
        keep = false;
    }
    keep
}

fn continue_clicked(app: &mut App, state: &mut SyncPreviewState, opened: &mut Vec<Dialog>) -> bool {
    if let Some(problem) = validate_preview_rows(&state.working) {
        app.toast(problem, true);
        return false;
    }
    state.busy = true;
    let result = match &app.service {
        Ok(service) => service
            .save_comparison(state.working.clone())
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.clone()),
    };
    state.busy = false;
    match result {
        Ok(saved) => {
            if let Some(snapshot) = &mut app.snapshot {
                snapshot.comparison = saved;
            }
            app.refresh_trees();
            opened.push(Dialog::SyncResults(
                crate::ui::dialogs::sync_results::SyncResultsState::new(app),
            ));
            true
        }
        Err(error) => {
            app.toast(error, true);
            false
        }
    }
}

fn table(
    ui: &mut egui::Ui,
    p: &crate::theme::Palette,
    state: &mut SyncPreviewState,
    max_height: f32,
) {
    use egui_extras::{Column, TableBuilder};
    // Keep the columns inside the dialog at every zoom: the fixed run scales
    // down before the reason column hits its minimum.
    let available = ui.available_width();
    let scale = ((available - 140.0) / 630.0).clamp(0.5, 1.0);
    // A comparison can have tens of thousands of rows; TableBuilder lays out
    // only the visible ones and shrinks to the rows it has.
    TableBuilder::new(ui)
        .striped(true)
        .auto_shrink([false, true])
        .max_scroll_height(max_height)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(110.0 * scale))
        .column(Column::exact(220.0 * scale))
        .column(Column::exact(200.0 * scale))
        .column(Column::exact(100.0 * scale))
        .column(Column::remainder().at_least(140.0))
        .header(24.0, |mut header| {
            for label in [
                "Action",
                "Target name",
                "Cloud path",
                "Difference",
                "Reason",
            ] {
                header.col(|ui| {
                    ui.label(RichText::new(label).strong().color(p.text));
                });
            }
        })
        .body(|body| {
            body.rows(26.0, state.working.len(), |mut row_ui| {
                let index = row_ui.index();
                row_ui.col(|ui| {
                    let entry = &mut state.working[index];
                    let mut action = entry.action;
                    egui::ComboBox::from_id_salt(("preview-action", index))
                        .width(ui.available_width())
                        .selected_text(action_label(action))
                        .show_ui(ui, |ui| {
                            for value in ACTIONS {
                                ui.selectable_value(&mut action, value, action_label(value));
                            }
                        });
                    entry.action = action;
                });
                row_ui.col(|ui| {
                    let entry = &mut state.working[index];
                    let _ = ui.add_sized(
                        [ui.available_width(), 22.0],
                        TextEdit::singleline(&mut entry.target_name),
                    );
                });
                row_ui.col(|ui| {
                    let entry = &state.working[index];
                    ui.add_sized(
                        [ui.available_width(), 22.0],
                        egui::Label::new(RichText::new(&entry.cloud_path).color(p.muted))
                            .truncate(),
                    );
                });
                row_ui.col(|ui| {
                    let entry = &state.working[index];
                    ui.add_sized(
                        [ui.available_width(), 22.0],
                        egui::Label::new(difference_label(entry.difference)).truncate(),
                    );
                });
                row_ui.col(|ui| {
                    let entry = &state.working[index];
                    ui.add_sized(
                        [ui.available_width(), 22.0],
                        egui::Label::new(RichText::new(&entry.reason).color(p.muted)).truncate(),
                    );
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::validate_preview_rows;
    use crate::model::{ComparisonRow, SyncDifference, SyncPlanAction};

    #[test]
    #[cfg(not(windows))]
    fn keeps_case_distinct_for_unix_transfer_destinations() {
        assert_eq!(
            validate_preview_rows(&[
                row(|_| {}),
                row(|row| {
                    row.cloud_path = "/Photos/img_2041.jpg".to_owned();
                })
            ]),
            None
        );
    }

    fn row(overrides: impl FnOnce(&mut ComparisonRow)) -> ComparisonRow {
        let mut row = ComparisonRow {
            id: "/Photos/IMG_2041.jpg".into(),
            file_name: "IMG_2041.jpg".into(),
            cloud_path: "/Photos/IMG_2041.jpg".into(),
            target_name: "IMG_2041.jpg".into(),
            action: SyncPlanAction::Download,
            difference: SyncDifference::Missing,
            reason: "File is missing locally".into(),
            size_bytes: 1024,
            created_utc: "2024-05-18T09:12:00Z".into(),
            modified_utc: "2024-05-18T09:12:00Z".into(),
        };
        overrides(&mut row);
        row
    }

    #[test]
    fn accepts_a_plan_whose_transfer_targets_are_unique() {
        assert_eq!(
            validate_preview_rows(&[
                row(|_| {}),
                row(|row| {
                    row.id = "/Videos/walk.mp4".into();
                    row.file_name = "walk.mp4".into();
                    row.cloud_path = "/Videos/walk.mp4".into();
                    row.target_name = "walk.mp4".into();
                }),
            ]),
            None
        );
    }

    #[test]
    fn rejects_a_rename_whose_target_name_is_blank() {
        assert_eq!(
            validate_preview_rows(&[row(|row| {
                row.action = SyncPlanAction::Rename;
                row.target_name = "   ".into();
            })]),
            Some("A renamed file must have a target name.".into())
        );
    }

    #[test]
    fn rejects_two_transfers_that_write_the_same_file_in_one_folder() {
        assert_eq!(
            validate_preview_rows(&[
                row(|_| {}),
                row(|row| {
                    row.id = "/Photos/IMG_2041-copy.jpg".into();
                    row.file_name = "IMG_2041-copy.jpg".into();
                    row.cloud_path = "/Photos/IMG_2041-copy.jpg".into();
                    row.action = SyncPlanAction::Rename;
                    row.target_name = if cfg!(windows) {
                        "img_2041.JPG"
                    } else {
                        "IMG_2041.jpg"
                    }
                    .into();
                }),
            ]),
            Some(format!(
                "Multiple files map to the same download target: {}",
                if cfg!(windows) {
                    "img_2041.JPG"
                } else {
                    "IMG_2041.jpg"
                }
            ))
        );
    }

    #[test]
    fn rejects_distinct_source_names_that_sanitize_to_the_same_path() {
        assert_eq!(
            validate_preview_rows(&[
                row(|row| {
                    row.id = "/Photos/report?.bin".into();
                    row.file_name = "report?.bin".into();
                    row.cloud_path = "/Photos/report?.bin".into();
                    row.target_name = "report?.bin".into();
                }),
                row(|row| {
                    row.id = "/Photos/report_.bin".into();
                    row.file_name = "report_.bin".into();
                    row.cloud_path = "/Photos/report_.bin".into();
                    row.target_name = "report_.bin".into();
                }),
            ]),
            Some("Multiple files map to the same download target: report_.bin".into())
        );
    }

    #[test]
    fn matches_the_backend_partial_percent_decoding() {
        assert_eq!(
            validate_preview_rows(&[
                row(|row| {
                    row.id = "/Photos/%41%FF.bin".into();
                    row.file_name = "%41%FF.bin".into();
                    row.cloud_path = "/Photos/%41%FF.bin".into();
                    row.target_name = "%41%FF.bin".into();
                }),
                row(|row| {
                    row.id = "/Photos/A%FF.bin".into();
                    row.file_name = "A%FF.bin".into();
                    row.cloud_path = "/Photos/A%FF.bin".into();
                    row.target_name = "A%FF.bin".into();
                }),
            ]),
            Some("Multiple files map to the same download target: A%FF.bin".into())
        );
    }

    #[test]
    fn allows_the_same_target_name_in_different_cloud_folders() {
        assert_eq!(
            validate_preview_rows(&[
                row(|_| {}),
                row(|row| {
                    row.id = "/Videos/IMG_2041.jpg".into();
                    row.cloud_path = "/Videos/IMG_2041.jpg".into();
                }),
            ]),
            None
        );
    }

    #[test]
    fn ignores_skipped_rows_when_checking_collisions() {
        assert_eq!(
            validate_preview_rows(&[
                row(|_| {}),
                row(|row| {
                    row.id = "/Photos/skipped.jpg".into();
                    row.file_name = "skipped.jpg".into();
                    row.cloud_path = "/Photos/skipped.jpg".into();
                    row.action = SyncPlanAction::Skip;
                    row.target_name = "IMG_2041.jpg".into();
                }),
            ]),
            None
        );
    }

    #[test]
    fn rename_target_with_leading_space_is_not_trimmed() {
        assert_eq!(
            validate_preview_rows(&[
                row(|row| {
                    row.action = SyncPlanAction::Rename;
                    row.target_name = " report.bin".into();
                }),
                row(|row| {
                    row.id = "/Photos/report.bin".into();
                    row.file_name = "report.bin".into();
                    row.cloud_path = "/Photos/report.bin".into();
                    row.target_name = "report.bin".into();
                }),
            ]),
            None
        );
    }
}
