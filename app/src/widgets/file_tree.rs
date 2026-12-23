//! Replica of Aga.Controls TreeViewAdv as used by the WinForms app:
//! sortable columns Name/Created/Modified/Size, an optional leading tri-state
//! checkbox column, expand/collapse glyphs, filtering and per-tree context
//! menus.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Align2, RichText};

use crate::{
    format::{format_short_date, format_size},
    model::{CheckState, FileNode, NodeKind},
    theme::Palette,
};

#[derive(Debug, Clone, Default)]
pub struct FileTreeOptions {
    /// `flatList_checkBox`: render every node at depth 0, no expanders.
    pub flat: bool,
    /// `filter_textBox` content (already lower-cased by the caller).
    pub filter: String,
    /// `yyyy-MM-dd` bounds from the From/To date pickers; empty = unbounded.
    pub from_date: String,
    pub to_date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeMenu {
    None,
    Cloud,
    Local,
}

#[derive(Debug, Default)]
pub struct TreeResponse {
    pub check_changed: bool,
    pub open_folder: bool,
    pub refresh_folder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeRow {
    id: String,
    name: String,
    kind: NodeKind,
    depth: usize,
    created_utc: String,
    modified_utc: String,
    size: u64,
    check_state: CheckState,
    expanded: bool,
    has_children: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortKey {
    Name,
    Created,
    Modified,
    Size,
}

pub struct FileTree {
    options: FileTreeOptions,
    checkboxes: bool,
    data: Vec<FileNode>,
    expanded: HashSet<String>,
    remembered_checks: HashMap<String, (CheckState, Vec<String>)>,
    sizes: HashMap<String, u64>,
    rows: Vec<TreeRow>,
    sort_key: Option<SortKey>,
    sort_ascending: bool,
    initialized: bool,
    root_id: Option<String>,
    /// Share currently shown; remembered checks belong to it alone.
    share_key: String,
    selected: Option<String>,
    pending_check: Option<(String, CheckState)>,
    pending_expand: Option<String>,
    pending_select: Option<String>,
    pending_menu: Option<MenuAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    CheckAll,
    CheckNone,
    ExpandAll,
    CollapseAll,
    RefreshFolder,
    OpenFolder,
}

impl FileTree {
    pub fn new(checkboxes: bool) -> Self {
        Self {
            options: FileTreeOptions::default(),
            checkboxes,
            data: Vec::new(),
            expanded: HashSet::new(),
            remembered_checks: HashMap::new(),
            sizes: HashMap::new(),
            rows: Vec::new(),
            sort_key: None,
            sort_ascending: true,
            initialized: false,
            root_id: None,
            share_key: String::new(),
            selected: None,
            pending_check: None,
            pending_expand: None,
            pending_select: None,
            pending_menu: None,
        }
    }

    pub fn set_options(&mut self, options: FileTreeOptions) {
        self.options = options;
        self.rebuild_rows();
    }

    pub fn options(&self) -> &FileTreeOptions {
        &self.options
    }

    /// Number of rows currently laid out (after filtering).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Height the tree wants for its current rows: header plus every row.
    pub fn preferred_height(&self, ui: &egui::Ui) -> f32 {
        let header = if crate::ui::main_window::compact(ui) {
            26.0
        } else {
            31.0
        };
        header + self.row_count() as f32 * row_height(ui)
    }

    /// Tells the tree which share it will show next. A different share is a
    /// different tree: remembered checks, expansion and selection belong to
    /// the old one and must not leak - cloud node ids are share-relative
    /// paths, so two shares can name the same file.
    pub fn set_share(&mut self, key: &str) {
        if self.share_key != key {
            self.share_key = key.to_owned();
            self.remembered_checks.clear();
            self.expanded.clear();
            self.selected = None;
            self.root_id = None;
            self.initialized = false;
        }
    }

    /// Replaces the tree data. `preserve_checks` keeps user check state by
    /// node id and `preserve_expanded` keeps the expand/collapse state.
    pub fn set_data(&mut self, nodes: &[FileNode], preserve_checks: bool, preserve_expanded: bool) {
        if !preserve_checks {
            self.remembered_checks.clear();
        }
        // A new root is a different share (or folder): start fresh so the
        // first fill of that tree expands every folder.
        let root_id = nodes.first().map(|node| node.id.clone());
        if self.root_id != root_id {
            self.root_id = root_id;
            self.initialized = false;
            self.expanded.clear();
            self.selected = None;
        }
        let previous_expanded = if preserve_expanded {
            self.expanded.clone()
        } else {
            HashSet::new()
        };
        // The first fill expands every folder (the TreeViewAdv default);
        // later refreshes keep exactly what the user had open.
        let expand_all = !preserve_expanded || !self.initialized;
        self.data = nodes.to_vec();
        self.expanded.clear();
        let mut has_folders = false;
        walk_mut(&mut self.data, &mut |node| {
            if node.kind == NodeKind::Folder {
                has_folders = true;
                if expand_all || previous_expanded.contains(&node.id) {
                    self.expanded.insert(node.id.clone());
                }
            }
            if node.check_state.is_none() && self.checkboxes {
                node.check_state = Some(CheckState::Unchecked);
            }
        });
        if has_folders {
            self.initialized = true;
        }
        if preserve_checks {
            let remembered = self.remembered_checks.clone();
            walk_mut(&mut self.data, &mut |node| {
                if let Some((state, _)) = remembered.get(&node.id) {
                    node.check_state = Some(*state);
                }
            });
        }
        refresh_all_checks(&mut self.data);
        self.remember_checks();
        self.measure_sizes();
        self.rebuild_rows();
    }

    pub fn checked_file_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        walk(&self.data, &mut |node| {
            if node.kind == NodeKind::File && node.check_state == Some(CheckState::Checked) {
                paths.push(node.id.clone());
            }
        });
        paths
    }

    /// Checked files and their aggregate size (`checkedFiles_label` content).
    pub fn checked_totals(&self) -> (usize, u64) {
        let mut files = 0;
        let mut bytes = 0;
        walk(&self.data, &mut |node| {
            if node.kind == NodeKind::File && node.check_state == Some(CheckState::Checked) {
                files += 1;
                bytes += node.size_bytes;
            }
        });
        (files, bytes)
    }

    pub fn visible_row_count(&self) -> usize {
        self.rows.len()
    }

    /// Visible rows as `(name, depth)`; used by tests and by callers that
    /// need the flattened view without rendering.
    pub fn visible_rows(&self) -> Vec<(String, usize)> {
        self.rows
            .iter()
            .map(|row| (row.name.clone(), row.depth))
            .collect()
    }

    // ---- internals ----

    fn measure_sizes(&mut self) {
        self.sizes.clear();
        for node in &self.data {
            measure(node, &mut self.sizes);
        }
    }

    fn remember_checks(&mut self) {
        fn collect(
            nodes: &[FileNode],
            ancestors: &mut Vec<String>,
            remembered: &mut HashMap<String, (CheckState, Vec<String>)>,
        ) {
            for node in nodes {
                if node.kind == NodeKind::Folder {
                    ancestors.push(node.id.clone());
                    collect(&node.children, ancestors, remembered);
                    ancestors.pop();
                } else {
                    remembered.insert(
                        node.id.clone(),
                        (
                            node.check_state.unwrap_or(CheckState::Unchecked),
                            ancestors.clone(),
                        ),
                    );
                }
            }
        }
        let mut remembered = std::mem::take(&mut self.remembered_checks);
        collect(&self.data, &mut Vec::new(), &mut remembered);
        self.remembered_checks = remembered;
    }

    fn apply_check(&mut self, id: &str, state: CheckState) {
        let is_folder = find(&self.data, id).is_some_and(|node| node.kind == NodeKind::Folder);
        if let Some(node) = find_mut(&mut self.data, id) {
            set_check(node, state);
        }
        refresh_all_checks(&mut self.data);
        self.remember_checks();
        if is_folder {
            // Files hidden by the only-changed filter are not in `data`, but
            // their remembered state must follow the folder they belong to;
            // otherwise they reappear with the old check.
            for (remembered, ancestors) in self.remembered_checks.values_mut() {
                if ancestors.iter().any(|ancestor| ancestor == id) {
                    *remembered = state;
                }
            }
        }
    }

    fn set_all_checked(&mut self, state: CheckState) {
        for node in &mut self.data {
            set_check(node, state);
        }
        for (remembered, _) in self.remembered_checks.values_mut() {
            *remembered = state;
        }
        self.remember_checks();
    }

    fn set_all_expanded(&mut self, expanded: bool) {
        self.expanded.clear();
        if expanded {
            walk(&self.data, &mut |node| {
                if node.kind == NodeKind::Folder {
                    self.expanded.insert(node.id.clone());
                }
            });
        }
    }

    fn toggle_expanded(&mut self, id: &str) {
        if self.expanded.contains(id) {
            self.expanded.remove(id);
        } else {
            self.expanded.insert(id.to_owned());
        }
    }

    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        {
            let options = &self.options;
            let expanded = &self.expanded;
            let sizes = &self.sizes;
            let sort = self.sort_key;
            let ascending = self.sort_ascending;
            visit(
                &self.data, 0, false, options, expanded, sizes, sort, ascending, &mut rows,
            );
        }
        self.rows = rows;
    }

    fn header(&mut self, ui: &mut egui::Ui, p: &Palette) {
        /// Aga.Controls grid line between header cells.
        const SEPARATOR: egui::Color32 = egui::Color32::from_rgb(0x0e, 0x0e, 0x0c);
        let width = ui.available_width();
        let header_height = if crate::ui::main_window::compact(ui) {
            26.0
        } else {
            31.0
        };
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(width, header_height), egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, p.surface_raised);
        // Reserve the scrollbar width only when the rows actually scroll, so
        // the header lines up with the rows in both cases. The header itself
        // is already allocated, so the remaining height is exactly what the
        // ScrollArea gets.
        let scrolling = self.rows.len() as f32 * row_height(ui)
            > ui.available_height() - ui.spacing().scroll.allocated_width();
        let inner_width = if scrolling {
            (width - ui.spacing().scroll.allocated_width()).max(80.0)
        } else {
            width
        };
        let inner = egui::Rect::from_min_size(rect.min, egui::vec2(inner_width, rect.height()));
        let cells = tree_columns(inner);
        for boundary in [
            Some(cells.name.right()),
            cells.created.map(|cell| cell.right()),
            Some(cells.modified.right()),
            Some(cells.size.right()),
        ]
        .into_iter()
        .flatten()
        {
            let x = boundary - 0.5;
            ui.painter().line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.0_f32, SEPARATOR),
            );
        }
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            egui::Stroke::new(1.0_f32, p.border),
        );
        let columns = [
            ("Name", SortKey::Name, Some(cells.name), false),
            ("Created", SortKey::Created, cells.created, false),
            ("Modified", SortKey::Modified, Some(cells.modified), false),
            ("Size", SortKey::Size, Some(cells.size), true),
        ];
        for (label, key, cell, right_aligned) in columns {
            let Some(cell) = cell else { continue };
            let marker = if self.sort_key == Some(key) {
                if self.sort_ascending { " ▲" } else { " ▼" }
            } else {
                ""
            };
            // Measured: header labels sit 6 px inside their cell (the Name
            // column 10); Size is right-aligned to the same inset.
            let inset = 6.0;
            let (label_rect, layout) = if right_aligned {
                (
                    cell.with_max_x(cell.right() - 6.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                )
            } else {
                (
                    cell.with_min_x(cell.left() + inset),
                    egui::Layout::left_to_right(egui::Align::Center),
                )
            };
            let mut child =
                ui.new_child(egui::UiBuilder::new().max_rect(label_rect).layout(layout));
            let response = child.add(
                egui::Label::new(RichText::new(format!("{label}{marker}")).size(13.0))
                    .truncate()
                    .sense(egui::Sense::click()),
            );
            if response.clicked() {
                if self.sort_key == Some(key) {
                    self.sort_ascending = !self.sort_ascending;
                } else {
                    self.sort_key = Some(key);
                    self.sort_ascending = true;
                }
                self.rebuild_rows();
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, menu: TreeMenu) -> TreeResponse {
        self.pending_check = None;
        self.pending_expand = None;
        self.pending_select = None;
        self.pending_menu = None;
        self.header(ui, p);

        let row_height = row_height(ui);
        let rows = &self.rows;
        let selected = self.selected.clone();
        let checkboxes = self.checkboxes;
        let flat = self.options.flat;
        egui::ScrollArea::vertical()
            // Both panes sit in identically-shaped child UIs, so the automatic
            // id would collide between the cloud and local trees.
            .id_salt(("file-tree", self.checkboxes))
            .auto_shrink([false, false])
            .show_rows(ui, row_height, rows.len(), |ui, range| {
                if rows.is_empty() {
                    // An empty tree explains itself instead of showing a
                    // blank pane. No hint at all when nothing is filtered:
                    // the reference panes are blank before a share connects.
                    if !self.options.filter.is_empty() {
                        ui.add_space(12.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("No files match the filter.").color(p.muted),
                            );
                        });
                    }
                    return;
                }
                for index in range {
                    let Some(row) = rows.get(index) else { continue };
                    draw_row(
                        ui,
                        p,
                        row,
                        row_height,
                        selected.as_deref(),
                        checkboxes,
                        flat,
                        menu,
                        &mut self.pending_check,
                        &mut self.pending_expand,
                        &mut self.pending_select,
                        &mut self.pending_menu,
                    );
                }
            });

        let mut response = TreeResponse::default();
        if let Some((id, state)) = self.pending_check.take() {
            self.apply_check(&id, state);
            self.rebuild_rows();
            response.check_changed = true;
        }
        if let Some(id) = self.pending_expand.take() {
            self.toggle_expanded(&id);
            self.rebuild_rows();
        }
        if let Some(id) = self.pending_select.take() {
            self.selected = Some(id);
        }
        match self.pending_menu.take() {
            Some(MenuAction::CheckAll) => {
                self.set_all_checked(CheckState::Checked);
                self.rebuild_rows();
                response.check_changed = true;
            }
            Some(MenuAction::CheckNone) => {
                self.set_all_checked(CheckState::Unchecked);
                self.rebuild_rows();
                response.check_changed = true;
            }
            Some(MenuAction::ExpandAll) => {
                self.set_all_expanded(true);
                self.rebuild_rows();
            }
            Some(MenuAction::CollapseAll) => {
                self.set_all_expanded(false);
                self.rebuild_rows();
            }
            Some(MenuAction::RefreshFolder) => response.refresh_folder = true,
            Some(MenuAction::OpenFolder) => response.open_folder = true,
            None => {}
        }
        response
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    ui: &mut egui::Ui,
    p: &Palette,
    row: &TreeRow,
    height: f32,
    selected: Option<&str>,
    checkboxes: bool,
    flat: bool,
    menu: TreeMenu,
    pending_check: &mut Option<(String, CheckState)>,
    pending_expand: &mut Option<String>,
    pending_select: &mut Option<String>,
    pending_menu: &mut Option<MenuAction>,
) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    if selected == Some(row.id.as_str()) {
        ui.painter().rect_filled(rect, 0.0, p.selection);
    }
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0_f32, p.border.gamma_multiply(0.45)),
    );
    let columns = tree_columns(rect);
    // Register the row target before the checkbox, expander and label: egui
    // gives a click to the widget registered last, so a row-wide target added
    // afterwards would swallow checkbox clicks.
    let row_response = ui.interact(
        rect,
        ui.id().with(("tree-row", row.id.as_str())),
        egui::Sense::click(),
    );
    row_response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, row.name.as_str())
    });
    if row_response.has_focus() {
        // A focusable target must show where the keyboard is.
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }

    let mut x = columns.name.left() + 6.0 + row_indent(row.depth, columns.name.width());
    if row.kind == NodeKind::Folder && row.has_children && !flat {
        let glyph_rect = egui::Rect::from_center_size(
            egui::pos2(x + 7.0, rect.center().y),
            egui::vec2(14.0, 14.0),
        );
        let glyph = if row.expanded { "▾" } else { "▸" };
        // The row range changes while scrolling, so a draw-order id would
        // follow whatever row lands in the same slot; key it by the node.
        let expander = ui
            .new_child(
                egui::UiBuilder::new()
                    .max_rect(glyph_rect)
                    .id_salt(("tree-expand", row.id.as_str())),
            )
            .add_sized(
                glyph_rect.size(),
                egui::Button::new(glyph).frame(false).small(),
            );
        // The glyph alone is meaningless when read out loud.
        expander.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                if row.expanded {
                    format!("Collapse {}", row.name)
                } else {
                    format!("Expand {}", row.name)
                },
            )
        });
        if expander.clicked() {
            *pending_expand = Some(row.id.clone());
        }
        x += 16.0;
    } else {
        x += 16.0;
    }
    if checkboxes {
        let box_rect = egui::Rect::from_center_size(
            egui::pos2(x + 7.0, rect.center().y),
            egui::vec2(13.0, 13.0),
        );
        if checkbox(ui, box_rect, row.check_state, p, &row.id, &row.name) {
            let next = match row.check_state {
                CheckState::Checked => CheckState::Unchecked,
                _ => CheckState::Checked,
            };
            *pending_check = Some((row.id.clone(), next));
        }
        x += 18.0;
    }
    let icon_rect =
        egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), egui::vec2(14.0, 14.0));
    draw_icon(ui, icon_rect, row.kind, p);
    x += 18.0;

    let label_left = x.min(columns.name.right());
    let label_rect = egui::Rect::from_min_max(
        egui::pos2(label_left, rect.top()),
        columns.name.right_bottom(),
    );
    if label_rect.width() >= 12.0 {
        let _ = place_widget(
            ui,
            label_rect,
            egui::Label::new(RichText::new(&row.name).size(12.0).color(p.text))
                .truncate()
                .halign(egui::Align::LEFT)
                // Text selection would steal clicks from the row target.
                .selectable(false),
        );
    }

    if row_response.clicked() {
        *pending_select = Some(row.id.clone());
    }
    if row_response.double_clicked() && row.kind == NodeKind::Folder && row.has_children && !flat {
        *pending_expand = Some(row.id.clone());
    }
    row_response.context_menu(|ui| {
        match menu {
            TreeMenu::Cloud => {
                if ui.button("Check all").clicked() {
                    *pending_menu = Some(MenuAction::CheckAll);
                    ui.close();
                }
                if ui.button("Check none").clicked() {
                    *pending_menu = Some(MenuAction::CheckNone);
                    ui.close();
                }
                if ui.button("Expand all").clicked() {
                    *pending_menu = Some(MenuAction::ExpandAll);
                    ui.close();
                }
                if ui.button("Collapse all").clicked() {
                    *pending_menu = Some(MenuAction::CollapseAll);
                    ui.close();
                }
            }
            TreeMenu::Local => {
                // "Open in exporer" keeps the designer's spelling.
                if ui.button("Refresh folder").clicked() {
                    *pending_menu = Some(MenuAction::RefreshFolder);
                    ui.close();
                }
                if ui.button("Open in exporer").clicked() {
                    *pending_menu = Some(MenuAction::OpenFolder);
                    ui.close();
                }
            }
            TreeMenu::None => {}
        }
    });

    if let Some(created) = columns.created {
        date_cell(ui, created, &row.created_utc, p);
    }
    date_cell(ui, columns.modified, &row.modified_utc, p);
    // Clip to the column: a narrow pane must not let the size run into the
    // date beside it.
    ui.painter()
        .with_clip_rect(columns.size.intersect(ui.clip_rect()))
        .text(
            egui::pos2(columns.size.right() - 6.0, columns.size.center().y),
            Align2::RIGHT_CENTER,
            format_size(row.size),
            egui::FontId::proportional(12.0),
            p.muted,
        );
}

fn date_cell(ui: &mut egui::Ui, rect: egui::Rect, iso: &str, p: &Palette) {
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .text(
            egui::pos2(rect.left() + 2.0, rect.center().y),
            Align2::LEFT_CENTER,
            format_short_date(iso),
            egui::FontId::proportional(12.0),
            p.muted,
        );
}

fn draw_icon(ui: &mut egui::Ui, rect: egui::Rect, kind: NodeKind, p: &Palette) {
    match kind {
        NodeKind::Folder => {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(0.0, 3.0),
                    egui::vec2(rect.width(), rect.height() - 4.0),
                ),
                1.0,
                p.accent,
            );
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.left_top(), egui::vec2(7.0, 5.0)),
                1.0,
                p.accent,
            );
        }
        NodeKind::File => {
            // A page with a folded top-right corner, like the old SVG icon.
            let body = egui::Rect::from_min_size(
                rect.left_top() + egui::vec2(1.0, 1.0),
                egui::vec2(rect.width() - 2.0, rect.height() - 2.0),
            );
            let fold = 4.0;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(body.min, egui::pos2(body.right() - fold, body.bottom())),
                1.0,
                p.muted,
            );
            ui.painter().rect_filled(
                egui::Rect::from_min_max(egui::pos2(body.left(), body.top() + fold), body.max),
                1.0,
                p.muted,
            );
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(body.right() - fold, body.top()),
                    egui::pos2(body.right(), body.top() + fold),
                    egui::pos2(body.right() - fold, body.top() + fold),
                ],
                p.muted,
                egui::Stroke::NONE,
            ));
        }
    }
}

/// Minimal tri-state checkbox matching the WinForms `NodeCheckBox`.
fn checkbox(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    state: CheckState,
    p: &Palette,
    id: &str,
    label: &str,
) -> bool {
    let response = ui.interact(rect, ui.id().with(("tree-check", id)), egui::Sense::click());
    // A Checkbox without `selected` is announced as mixed; map the tri-state
    // so checked/unchecked are announced correctly.
    response.widget_info(|| match state {
        CheckState::Indeterminate => {
            egui::WidgetInfo::labeled(egui::WidgetType::Checkbox, true, label)
        }
        _ => egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            true,
            state == CheckState::Checked,
            label,
        ),
    });
    let fill = match state {
        CheckState::Checked | CheckState::Indeterminate => p.accent,
        CheckState::Unchecked => p.input,
    };
    let stroke = if matches!(state, CheckState::Unchecked) {
        egui::Stroke::new(1.0_f32, p.frame_border)
    } else {
        egui::Stroke::new(1.0_f32, p.accent)
    };
    ui.painter()
        .rect(rect, 1.0, fill, stroke, egui::StrokeKind::Inside);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            2.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Middle,
        );
    }
    match state {
        CheckState::Checked => {
            ui.painter().line_segment(
                [
                    rect.left_center() + egui::vec2(2.5, 0.0),
                    rect.center_bottom() + egui::vec2(-1.0, -3.0),
                ],
                egui::Stroke::new(1.8_f32, p.accent_text),
            );
            ui.painter().line_segment(
                [
                    rect.center_bottom() + egui::vec2(-1.0, -3.0),
                    rect.right_top() + egui::vec2(-2.0, 3.0),
                ],
                egui::Stroke::new(1.8_f32, p.accent_text),
            );
        }
        CheckState::Indeterminate => {
            ui.painter().line_segment(
                [
                    rect.left_center() + egui::vec2(3.0, 0.0),
                    rect.right_center() - egui::vec2(3.0, 0.0),
                ],
                egui::Stroke::new(1.8_f32, p.accent_text),
            );
        }
        CheckState::Unchecked => {}
    }
    response.clicked()
}

// ---- data helpers ----

/// Height of one tree row; shared by the header's scrollbar estimate and the
/// ScrollArea so they cannot drift apart.
fn row_height(ui: &egui::Ui) -> f32 {
    if crate::ui::main_window::compact(ui) {
        26.0
    } else {
        30.0
    }
}

struct TreeColumns {
    name: egui::Rect,
    /// Hidden when the pane is too narrow (`@container (max-width: 390px)`).
    created: Option<egui::Rect>,
    modified: egui::Rect,
    size: egui::Rect,
}

/// One column layout shared by the header and every row, so the boundaries
/// can never drift apart. Mirrors the container queries in the old stylesheet.
fn tree_columns(rect: egui::Rect) -> TreeColumns {
    let width = rect.width();
    // Measured at the reference: Name 300, Created 112, Modified 112, Size 90
    // (the rest of the strip stays empty), matching the designer widths.
    let design = [300.0_f32, 112.0, 112.0, 90.0];
    let design_total: f32 = design.iter().sum();
    let scale = (width / design_total).min(1.0);
    let column = |index: usize| design[index] * scale;
    if width <= 390.0 {
        // Narrow pane: keep Name, Modified and Size only.
        let modified = column(2);
        let size = column(3);
        let name = (width - modified - size).max(40.0);
        let name_rect = egui::Rect::from_min_size(rect.min, egui::vec2(name, rect.height()));
        let modified_rect = egui::Rect::from_min_size(
            egui::pos2(name_rect.right(), rect.top()),
            egui::vec2(modified, rect.height()),
        );
        let size_rect = egui::Rect::from_min_size(
            egui::pos2(modified_rect.right(), rect.top()),
            egui::vec2(size, rect.height()),
        );
        return TreeColumns {
            name: name_rect,
            created: None,
            modified: modified_rect,
            size: size_rect,
        };
    }
    let name = egui::Rect::from_min_size(rect.min, egui::vec2(column(0), rect.height()));
    let created = egui::Rect::from_min_size(
        egui::pos2(name.right(), rect.top()),
        egui::vec2(column(1), rect.height()),
    );
    let modified = egui::Rect::from_min_size(
        egui::pos2(created.right(), rect.top()),
        egui::vec2(column(2), rect.height()),
    );
    let size = egui::Rect::from_min_size(
        egui::pos2(modified.right(), rect.top()),
        egui::vec2(column(3), rect.height()),
    );
    TreeColumns {
        name,
        created: Some(created),
        modified,
        size,
    }
}

/// Indentation capped so a deep tree cannot push the name out of its column.
/// Sorts timestamps by instant, not by the raw ISO text (offsets differ).
fn date_sort_key(value: &str) -> (i64, &str) {
    match chrono::DateTime::parse_from_rfc3339(value) {
        Ok(parsed) => (parsed.timestamp(), value),
        Err(_) => (i64::MIN, value),
    }
}

fn row_indent(depth: usize, name_width: f32) -> f32 {
    (depth as f32 * 18.0).min((name_width - 120.0).max(0.0))
}

fn place_widget(ui: &mut egui::Ui, rect: egui::Rect, widget: impl egui::Widget) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.add_sized(rect.size(), widget)
}

fn walk(nodes: &[FileNode], visit: &mut impl FnMut(&FileNode)) {
    for node in nodes {
        visit(node);
        walk(&node.children, visit);
    }
}

fn walk_mut(nodes: &mut [FileNode], visit: &mut impl FnMut(&mut FileNode)) {
    for node in nodes {
        visit(node);
        walk_mut(&mut node.children, visit);
    }
}

fn measure(node: &FileNode, sizes: &mut HashMap<String, u64>) -> u64 {
    let total = if node.kind == NodeKind::File {
        node.size_bytes
    } else {
        // A pruned tree (only-changed) loses children but keeps the folder's
        // aggregate; never shrink the folder below it.
        let children_total = node
            .children
            .iter()
            .map(|child| measure(child, sizes))
            .fold(0, u64::saturating_add);
        children_total.max(node.size_bytes)
    };
    sizes.insert(node.id.clone(), total);
    total
}

fn set_check(node: &mut FileNode, state: CheckState) {
    node.check_state = Some(state);
    for child in &mut node.children {
        set_check(child, state);
    }
}

fn refresh_check(node: &mut FileNode) -> CheckState {
    if node.kind == NodeKind::File || node.children.is_empty() {
        return node.check_state.unwrap_or(CheckState::Unchecked);
    }
    let states: Vec<CheckState> = node.children.iter_mut().map(refresh_check).collect();
    let state = if states.iter().all(|state| *state == CheckState::Checked) {
        CheckState::Checked
    } else if states.iter().all(|state| *state == CheckState::Unchecked) {
        CheckState::Unchecked
    } else {
        CheckState::Indeterminate
    };
    node.check_state = Some(state);
    state
}

fn refresh_all_checks(nodes: &mut [FileNode]) {
    for node in nodes {
        refresh_check(node);
    }
}

fn find<'a>(nodes: &'a [FileNode], id: &str) -> Option<&'a FileNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = find(&node.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_mut<'a>(nodes: &'a mut [FileNode], id: &str) -> Option<&'a mut FileNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = find_mut(&mut node.children, id) {
            return Some(found);
        }
    }
    None
}

fn date_in_range(iso: &str, from_date: &str, to_date: &str) -> bool {
    date_in_range_at(iso, from_date, to_date, *chrono::Local::now().offset())
}

/// Compares the calendar date as displayed (local time), not the UTC prefix
/// of the ISO text.
fn date_in_range_at(
    iso: &str,
    from_date: &str,
    to_date: &str,
    offset: chrono::FixedOffset,
) -> bool {
    let date = chrono::DateTime::parse_from_rfc3339(iso)
        .map(|parsed| parsed.with_timezone(&offset).date_naive())
        .or_else(|_| chrono::NaiveDate::parse_from_str(iso.get(..10).unwrap_or(iso), "%Y-%m-%d"));
    // Unknown or unparseable dates are treated as in range, like the C#
    // reference which ignores DateTime.MinValue/unparseable values.
    let Ok(date) = date else {
        return true;
    };
    let from = chrono::NaiveDate::parse_from_str(from_date, "%Y-%m-%d").ok();
    let to = chrono::NaiveDate::parse_from_str(to_date, "%Y-%m-%d").ok();
    from.is_none_or(|from| date >= from) && to.is_none_or(|to| date <= to)
}

fn node_visible(node: &FileNode, filter: &str, from_date: &str, to_date: &str) -> bool {
    let self_matches = date_in_range(&node.modified_utc, from_date, to_date);
    // The reference's name predicate includes descendants for folders, and
    // the date range applies to each node independently.
    let name_matches = filter.is_empty()
        || node.name.to_lowercase().contains(filter)
        || node
            .children
            .iter()
            .any(|child| node_visible(child, filter, from_date, to_date));
    name_matches && self_matches
}

#[allow(clippy::too_many_arguments)]
fn visit(
    nodes: &[FileNode],
    depth: usize,
    force_open: bool,
    options: &FileTreeOptions,
    expanded: &HashSet<String>,
    sizes: &HashMap<String, u64>,
    sort: Option<SortKey>,
    ascending: bool,
    rows: &mut Vec<TreeRow>,
) {
    let mut sorted: Vec<&FileNode> = nodes.iter().collect();
    if let Some(key) = sort {
        sorted.sort_by(|a, b| {
            // The WinForms sorter always puts folders first, in both
            // directions, before applying the column key.
            let kind = match (a.kind, b.kind) {
                (NodeKind::Folder, NodeKind::File) => std::cmp::Ordering::Less,
                (NodeKind::File, NodeKind::Folder) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            };
            if kind != std::cmp::Ordering::Equal {
                return kind;
            }
            let ordering = match key {
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Created => {
                    date_sort_key(&a.created_utc).cmp(&date_sort_key(&b.created_utc))
                }
                SortKey::Modified => {
                    date_sort_key(&a.modified_utc).cmp(&date_sort_key(&b.modified_utc))
                }
                SortKey::Size => sizes
                    .get(&a.id)
                    .unwrap_or(&a.size_bytes)
                    .cmp(sizes.get(&b.id).unwrap_or(&b.size_bytes)),
            };
            if ascending {
                ordering
            } else {
                ordering.reverse()
            }
        });
    }
    for node in sorted {
        let visible = node_visible(node, &options.filter, &options.from_date, &options.to_date);
        if visible {
            rows.push(TreeRow {
                id: node.id.clone(),
                name: node.name.clone(),
                kind: node.kind,
                depth: if options.flat { 0 } else { depth },
                created_utc: node.created_utc.clone(),
                modified_utc: node.modified_utc.clone(),
                size: sizes.get(&node.id).copied().unwrap_or(node.size_bytes),
                check_state: node.check_state.unwrap_or(CheckState::Unchecked),
                expanded: expanded.contains(&node.id),
                has_children: !node.children.is_empty(),
            });
        }
        // A hidden folder row still lets its (independently filtered) children
        // show, like Aga.Controls' row map.
        let open = options.flat || force_open || expanded.contains(&node.id);
        if open && !node.children.is_empty() {
            visit(
                &node.children,
                depth + 1,
                force_open && options.flat,
                options,
                expanded,
                sizes,
                sort,
                ascending,
                rows,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FileTree, FileTreeOptions, date_in_range_at};
    use crate::model::{CheckState, FileNode, NodeKind};

    fn node(id: &str, name: &str, kind: NodeKind, children: Vec<FileNode>) -> FileNode {
        FileNode {
            id: id.into(),
            name: name.into(),
            kind,
            created_utc: "2024-01-01T00:00:00Z".into(),
            modified_utc: "2024-06-01T00:00:00Z".into(),
            size_bytes: 10,
            check_state: None,
            children,
        }
    }

    fn sample() -> Vec<FileNode> {
        vec![
            node(
                "folder-a",
                "Photos",
                NodeKind::Folder,
                vec![
                    node("file-1", "beach.jpg", NodeKind::File, vec![]),
                    node("file-2", "mountain.jpg", NodeKind::File, vec![]),
                ],
            ),
            node("file-3", "notes.txt", NodeKind::File, vec![]),
        ]
    }

    #[test]
    fn filtering_matches_names_case_insensitively() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.set_options(FileTreeOptions {
            filter: "mountain".into(),
            ..FileTreeOptions::default()
        });
        let rows = tree.visible_rows();
        assert!(rows.iter().any(|(name, _)| name == "mountain.jpg"));
        assert!(!rows.iter().any(|(name, _)| name == "beach.jpg"));
        // The parent folder stays visible because a descendant matches.
        assert!(rows.iter().any(|(name, _)| name == "Photos"));
    }

    #[test]
    fn flat_mode_puts_every_row_at_depth_zero() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.set_options(FileTreeOptions {
            flat: true,
            ..FileTreeOptions::default()
        });
        assert!(tree.visible_rows().iter().all(|(_, depth)| *depth == 0));
        assert_eq!(tree.visible_row_count(), 4);
    }

    #[test]
    fn date_range_filters_files_but_keeps_unknown_dates() {
        let utc =
            chrono::FixedOffset::east_opt(0).unwrap_or_else(|| panic!("zero offset is valid"));
        assert!(date_in_range_at(
            "2024-06-01T00:00:00Z",
            "2024-06-01",
            "2024-06-30",
            utc
        ));
        assert!(!date_in_range_at(
            "2024-05-31T00:00:00Z",
            "2024-06-01",
            "",
            utc
        ));
        assert!(date_in_range_at("", "2024-06-01", "", utc));
        // The filter matches the locally displayed date, not the UTC prefix.
        let jakarta = chrono::FixedOffset::east_opt(7 * 3600)
            .unwrap_or_else(|| panic!("Jakarta offset is valid"));
        assert!(date_in_range_at(
            "2024-06-02T20:00:00Z",
            "2024-06-03",
            "2024-06-03",
            jakarta
        ));
        assert!(!date_in_range_at(
            "2024-06-02T20:00:00Z",
            "2024-06-02",
            "2024-06-02",
            jakarta
        ));
    }

    #[test]
    fn date_range_hides_a_folder_row_but_keeps_its_matching_children() {
        let mut tree = FileTree::new(true);
        let mut old_folder = node(
            "folder-old",
            "Old",
            NodeKind::Folder,
            vec![node("file-new", "new.txt", NodeKind::File, vec![])],
        );
        old_folder.modified_utc = "2020-01-01T00:00:00Z".into();
        tree.set_data(&[old_folder], false, false);
        tree.set_options(FileTreeOptions {
            from_date: "2024-01-01".into(),
            ..FileTreeOptions::default()
        });
        // Aga.Controls hides only the folder row; children are filtered
        // independently and stay visible.
        let rows = tree.visible_rows();
        assert!(!rows.iter().any(|(name, _)| name == "Old"));
        assert!(rows.iter().any(|(name, _)| name == "new.txt"));
    }

    #[test]
    fn checking_a_folder_checks_its_descendants() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.apply_check("folder-a", CheckState::Checked);
        assert_eq!(
            tree.checked_file_paths(),
            vec!["file-1".to_owned(), "file-2".to_owned()]
        );
        let (files, bytes) = tree.checked_totals();
        assert_eq!(files, 2);
        assert_eq!(bytes, 20);
    }

    #[test]
    fn partial_selection_makes_the_parent_indeterminate() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.apply_check("file-1", CheckState::Checked);
        let folder = tree
            .data
            .iter()
            .find(|node| node.id == "folder-a")
            .map(|node| node.check_state);
        assert_eq!(folder, Some(Some(CheckState::Indeterminate)));
    }

    #[test]
    fn sorting_keeps_folders_before_files_in_both_directions() {
        let mut tree = FileTree::new(true);
        tree.set_data(
            &[
                node("file", "a-file", NodeKind::File, vec![]),
                node("folder", "z-folder", NodeKind::Folder, vec![]),
            ],
            false,
            false,
        );
        tree.sort_key = Some(super::SortKey::Name);
        tree.sort_ascending = true;
        tree.rebuild_rows();
        assert_eq!(tree.rows[0].id, "folder");

        tree.sort_ascending = false;
        tree.rebuild_rows();
        assert_eq!(tree.rows[0].id, "folder");
    }

    #[test]
    fn date_sort_compares_instants_not_iso_text() {
        let mut with_offset = node("a", "a.bin", NodeKind::File, vec![]);
        with_offset.modified_utc = "2024-01-01T10:00:00+07:00".into();
        let mut utc = node("b", "b.bin", NodeKind::File, vec![]);
        utc.modified_utc = "2024-01-01T05:00:00Z".into();
        let mut tree = FileTree::new(true);
        tree.set_data(&[with_offset, utc], false, false);
        tree.sort_key = Some(super::SortKey::Modified);
        tree.sort_ascending = true;
        tree.rebuild_rows();

        // 10:00+07:00 is 03:00Z, earlier than 05:00Z, despite the text order.
        assert_eq!(tree.rows[0].id, "a");
    }

    #[test]
    fn folder_size_keeps_its_aggregate_when_children_are_filtered() {
        let mut first = node("a", "a.bin", NodeKind::File, vec![]);
        first.size_bytes = 10;
        let mut second = node("b", "b.bin", NodeKind::File, vec![]);
        second.size_bytes = 20;
        let mut folder = node("f", "Folder", NodeKind::Folder, vec![first, second]);
        folder.size_bytes = 30;

        let mut tree = FileTree::new(true);
        tree.set_data(&[folder.clone()], false, false);
        assert_eq!(
            tree.rows
                .iter()
                .find(|row| row.id == "f")
                .map(|row| row.size),
            Some(30)
        );

        // The only-changed filter drops a child but keeps the folder total.
        folder.children.retain(|child| child.id == "a");
        tree.set_data(&[folder], true, true);
        assert_eq!(
            tree.rows
                .iter()
                .find(|row| row.id == "f")
                .map(|row| row.size),
            Some(30)
        );
    }

    #[test]
    fn unchecking_a_folder_also_clears_checks_hidden_by_a_filter() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.apply_check("folder-a", CheckState::Checked);

        // The only-changed filter hands the tree a pruned copy: file-2 is gone.
        let mut pruned = sample();
        pruned[0].children.retain(|child| child.id == "file-1");
        tree.set_data(&pruned, true, true);
        tree.apply_check("folder-a", CheckState::Unchecked);

        tree.set_data(&sample(), true, true);
        assert!(tree.checked_file_paths().is_empty());
    }

    #[test]
    fn checks_and_expansion_survive_a_data_refresh() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.apply_check("file-1", CheckState::Checked);
        tree.toggle_expanded("folder-a");
        tree.rebuild_rows();
        assert!(
            !tree
                .visible_rows()
                .iter()
                .any(|(name, _)| name == "beach.jpg")
        );
        tree.set_data(&sample(), true, true);
        assert_eq!(tree.checked_file_paths(), vec!["file-1".to_owned()]);
        // The collapsed folder stays collapsed after the refresh.
        assert!(
            !tree
                .visible_rows()
                .iter()
                .any(|(name, _)| name == "beach.jpg")
        );
        assert_eq!(
            tree.data
                .iter()
                .find(|node| node.id == "folder-a")
                .map(|node| node.check_state),
            Some(Some(CheckState::Indeterminate))
        );
    }

    #[test]
    fn deep_rows_cap_the_indentation_and_columns_stay_ordered() {
        assert_eq!(super::row_indent(2, 500.0), 36.0);
        assert!(super::row_indent(30, 500.0) <= 380.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 24.0));
        let columns = super::tree_columns(rect);
        assert_eq!(columns.name.left(), 0.0);
        let created = columns
            .created
            .unwrap_or_else(|| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::ZERO));
        assert_eq!(created.left(), columns.name.right());
        assert_eq!(columns.modified.left(), created.right());
        assert_eq!(columns.size.left(), columns.modified.right());
        assert!(columns.size.right() <= rect.right());
    }

    #[test]
    fn first_non_empty_fill_expands_every_folder() {
        let mut tree = FileTree::new(true);
        tree.set_data(&[], true, true);
        tree.set_data(&sample(), true, true);
        assert!(tree.expanded.contains("folder-a"));
        assert!(
            tree.visible_rows()
                .iter()
                .any(|(name, _)| name == "beach.jpg")
        );
    }

    #[test]
    fn checks_do_not_leak_between_shares_with_the_same_root_path() {
        let mut tree = FileTree::new(true);
        tree.set_share("share-a");
        tree.set_data(&sample(), true, true);
        tree.apply_check("file-1", CheckState::Checked);
        assert_eq!(tree.checked_file_paths(), vec!["file-1".to_owned()]);
        // The next share has the same root path and the same file path.
        tree.set_share("share-b");
        tree.set_data(&sample(), true, true);
        assert!(tree.checked_file_paths().is_empty());
    }

    #[test]
    fn switching_to_another_share_resets_expansion() {
        let mut tree = FileTree::new(true);
        tree.set_data(&sample(), false, false);
        tree.toggle_expanded("folder-a");
        tree.rebuild_rows();
        let other = vec![node(
            "folder-b",
            "Other share",
            NodeKind::Folder,
            vec![node("file-9", "x.jpg", NodeKind::File, vec![])],
        )];
        tree.set_data(&other, true, true);
        assert!(tree.expanded.contains("folder-b"));
        assert!(tree.visible_rows().iter().any(|(name, _)| name == "x.jpg"));
    }
}
