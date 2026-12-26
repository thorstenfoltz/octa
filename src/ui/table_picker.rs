use std::path::{Path, PathBuf};

use eframe::egui;

use crate::formats::{FormatReader, TableInfo};
use crate::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};

/// Modal state for picking which table to open from a multi-table source
/// (DuckDB / SQLite). When `Some`, the main app renders a blocking dialog.
pub struct TablePickerState {
    pub path: PathBuf,
    pub format_name: String,
    /// The tables, and after them the views.
    pub tables: Vec<TableInfo>,
    /// Where the views start in `tables`.
    pub first_view: usize,
    /// The highlighted table, whose columns show on the right.
    pub selected: usize,
    /// Ticked tables (indices into `tables`): Open opens each in its own tab,
    /// or the highlighted one when none is ticked.
    pub ticked: std::collections::BTreeSet<usize>,
    /// How many table rows the dialog should fit vertically at its default
    /// size, sourced from `AppSettings::table_picker_visible_rows`. The user
    /// can still drag the window taller after it opens.
    pub visible_rows: usize,
}

impl TablePickerState {
    /// A picker for what `reader` lists in `path`, nothing ticked yet.
    pub fn new(path: PathBuf, reader: &str, listed: Listed, visible_rows: usize) -> Self {
        let first_view = listed.tables.len();
        Self {
            path,
            format_name: reader.to_string(),
            tables: listed.tables.into_iter().chain(listed.views).collect(),
            first_view,
            selected: 0,
            ticked: Default::default(),
            visible_rows,
        }
    }
}

/// The tables and the views of a file.
pub struct Listed {
    pub tables: Vec<TableInfo>,
    pub views: Vec<TableInfo>,
}

impl Listed {
    /// What `reader` finds in `path`; `None` for a format that holds one table.
    pub fn of(reader: &dyn FormatReader, path: &Path) -> anyhow::Result<Option<Self>> {
        let Some(tables) = reader.list_tables(path)? else {
            return Ok(None);
        };
        let views = reader.list_views(path)?;
        Ok(Some(Self { tables, views }))
    }

    pub fn count(&self) -> usize {
        self.tables.len() + self.views.len()
    }

    /// The name `read_table` takes, when there is nothing to pick from.
    pub fn only(&self) -> Option<String> {
        let first = self.tables.first().or(self.views.first())?;
        (self.count() == 1).then(|| first.qualified_name())
    }
}

/// What the user did with the picker on this frame.
#[derive(Debug, Clone)]
pub enum TablePickerAction {
    /// Still showing - leave state untouched.
    None,
    /// User confirmed; load each named table of `path`, one tab each.
    Open(PathBuf, Vec<String>),
    /// User cancelled.
    Cancel,
}

/// Render the modal picker. Returns the user's action for this frame.
pub fn render_table_picker(ctx: &egui::Context, state: &mut TablePickerState) -> TablePickerAction {
    let mut action = TablePickerAction::None;
    let mut close = false;

    // Fit-to-content up to `visible_rows`: with 5 tables and a cap of 10 the
    // dialog only reserves height for 5 rows. The user can still drag the
    // window taller after it opens.
    // Each row holds a tick box, so it is a control row, button tall.
    let row_height_approx = 28.0_f32;
    let rows_to_show = state.tables.len().min(state.visible_rows.max(1)).max(1) as f32;
    // 56 px ≈ "contains N tables..." line + spacing.
    // 32 px ≈ the All / None row above the list.
    // 56 px ≈ footer separator + Cancel/Open row + padding.
    let chrome_h = 56.0 + 32.0 + 56.0;
    let raw_default_h = chrome_h + rows_to_show * row_height_approx;
    let screen_h = ctx.content_rect().height();
    let default_h = raw_default_h.min((screen_h - 80.0).max(220.0));
    let default_w = 480.0_f32;
    let min_h = 200.0_f32.min(default_h);
    let center = ctx.content_rect().center();

    // Use an explicit, stable Window id rather than the title-derived default.
    // Bumping the suffix here forces egui to discard any size/position
    // persisted under the old key (yesterday's WIP saved a much larger box)
    // and start from the new `default_*` numbers on first open.
    let window_id = egui::Id::new("octa_table_picker_dialog_v2");
    let size_key = window_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let window = egui::Window::new("octa_table_picker")
        .id(window_id)
        .title_bar(false)
        .collapsible(false)
        .default_pos(center - egui::vec2(default_w / 2.0, default_h / 2.0));
    let window = size_dialog_window(ctx, window_id, size, window, |w| {
        w.resizable([true, true])
            .default_width(default_w)
            .default_height(default_h)
            .min_width(380.0)
            .min_height(min_h)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "table_picker_header",
            egui::RichText::new(format!(
                "{} - {}",
                crate::i18n::t("table_picker.title"),
                state.format_name
            )),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        // Footer goes in a bottom panel so egui - not us - works out the
        // exact pixel split between body and footer. Doing the math by
        // hand (a fixed `footer_h` literal) was off by a few pixels per
        // frame; the `Resize` widget then auto-grew the window until it
        // filled the screen.
        egui::Panel::bottom("table_picker_footer")
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                crate::ui::control_row::control_line(ui, |ui| {
                    if ui.button(crate::i18n::t("common.cancel")).clicked() {
                        action = TablePickerAction::Cancel;
                    }
                    let chosen = chosen_tables(state);
                    let label = if state.ticked.is_empty() {
                        crate::i18n::t("table_picker.open_btn")
                    } else {
                        crate::i18n::t("table_picker.open_ticked")
                    };
                    let open_resp = ui
                        .add_enabled(!chosen.is_empty(), egui::Button::new(label))
                        .on_hover_text(crate::i18n::t("table_picker.open_ticked_hint"));
                    if open_resp.clicked() && !chosen.is_empty() {
                        action = TablePickerAction::Open(state.path.clone(), chosen);
                    }
                });
                ui.add_space(2.0);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if let Some(name) = render_picker_body(ui, state) {
                    action = TablePickerAction::Open(state.path.clone(), vec![name]);
                }
            });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, window_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| d.insert_temp(size_key, if close { DialogSize::Normal } else { size }));

    if close {
        action = TablePickerAction::Cancel;
    }
    action
}

/// The tables Open would load: the ticked ones in list order, else the
/// highlighted one. Qualified names, so a DuckDB `analytics.q4_sales` reaches
/// `read_table`'s schema path; bare names (SQLite, the default schema) are
/// unchanged.
pub fn chosen_tables(state: &TablePickerState) -> Vec<String> {
    let picked: Vec<usize> = if state.ticked.is_empty() {
        vec![state.selected]
    } else {
        state.ticked.iter().copied().collect()
    };
    picked
        .into_iter()
        .filter_map(|i| state.tables.get(i))
        .map(|t| t.qualified_name())
        .collect()
}

/// The list and the highlighted table's columns. Returns the table whose
/// name was double-clicked, which opens alone whatever is ticked.
fn render_picker_body(ui: &mut egui::Ui, state: &mut TablePickerState) -> Option<String> {
    let mut double_clicked = None;
    ui.label(format!(
        "{} {} {} {}",
        state
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| state.path.display().to_string()),
        crate::i18n::t("table_picker.contains"),
        state.tables.len(),
        crate::i18n::t("table_picker.tables_pick"),
    ));
    ui.add_space(6.0);

    let body_h = ui.available_height();
    // Track the user-draggable split between the table list (left)
    // and the schema preview (right). Kept as a per-window memory
    // value so resizing the dialog doesn't reset it.
    let split_id = ui.id().with("table_picker_split");
    let initial_split = 240.0_f32;
    let mut split_w = ui
        .ctx()
        .data_mut(|d| *d.get_persisted_mut_or(split_id, initial_split));
    let min_left = 160.0;
    let min_right = 200.0;
    let max_left = (ui.available_width() - min_right - 16.0).max(min_left);
    split_w = split_w.clamp(min_left, max_left);

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(split_w, body_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                crate::ui::control_row::control_line(ui, |ui| {
                    if ui
                        .button(crate::i18n::t("dialog.dbx_all"))
                        .on_hover_text(crate::i18n::t("dialog.dbx_all_hint"))
                        .clicked()
                    {
                        state.ticked = (0..state.tables.len()).collect();
                    }
                    if ui
                        .button(crate::i18n::t("dialog.dbx_none"))
                        .on_hover_text(crate::i18n::t("dialog.dbx_none_hint"))
                        .clicked()
                    {
                        state.ticked.clear();
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("table_picker_list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (idx, t) in state.tables.iter().enumerate() {
                            let qualified = t.qualified_name();
                            let label = match t.row_count {
                                Some(n) => format!("{qualified}  ({n})"),
                                None => qualified,
                            };
                            crate::ui::control_row::control_line(ui, |ui| {
                                let mut on = state.ticked.contains(&idx);
                                if ui
                                    .checkbox(&mut on, "")
                                    .on_hover_text(crate::i18n::t("table_picker.tick_hint"))
                                    .changed()
                                {
                                    if on {
                                        state.ticked.insert(idx);
                                    } else {
                                        state.ticked.remove(&idx);
                                    }
                                }
                                let is_view = idx >= state.first_view;
                                let name = crate::ui::view_mark::marked(ui, is_view, |ui| {
                                    ui.selectable_label(state.selected == idx, label)
                                })
                                .on_hover_text(crate::i18n::t("table_picker.name_hint"));
                                if name.clicked() {
                                    state.selected = idx;
                                }
                                if name.double_clicked() {
                                    double_clicked = Some(t.qualified_name());
                                }
                            });
                        }
                    });
            },
        );
        // Draggable splitter - thin vertical strip the user can grab
        // to widen the left list when table names are long.
        let splitter = ui.allocate_response(egui::vec2(6.0, body_h), egui::Sense::click_and_drag());
        if splitter.hovered() || splitter.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if splitter.dragged() {
            split_w = (split_w + splitter.drag_delta().x).clamp(min_left, max_left);
        }
        let stroke_col = if splitter.hovered() || splitter.dragged() {
            ui.visuals().widgets.hovered.bg_stroke.color
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        let mid_x = splitter.rect.center().x;
        ui.painter().line_segment(
            [
                egui::pos2(mid_x, splitter.rect.top() + 4.0),
                egui::pos2(mid_x, splitter.rect.bottom() - 4.0),
            ],
            egui::Stroke::new(1.0_f32, stroke_col),
        );
        ui.ctx().data_mut(|d| d.insert_persisted(split_id, split_w));
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), body_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                if let Some(t) = state.tables.get(state.selected) {
                    ui.heading(t.qualified_name());
                    ui.add_space(4.0);
                    ui.label(format!(
                        "{} {}",
                        t.columns.len(),
                        crate::i18n::t("table_picker.columns")
                    ));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("table_picker_schema")
                        .show(ui, |ui| {
                            egui::Grid::new("schema_grid")
                                .striped(true)
                                .spacing(egui::vec2(12.0, 4.0))
                                .show(ui, |ui| {
                                    ui.strong(crate::i18n::t("table_picker.col_header"));
                                    ui.strong(crate::i18n::t("table_picker.type_header"));
                                    ui.end_row();
                                    for col in &t.columns {
                                        ui.label(&col.name);
                                        ui.label(crate::data::type_label(&col.data_type));
                                        ui.end_row();
                                    }
                                });
                        });
                }
            },
        );
    });
    double_clicked
}

#[cfg(test)]
#[path = "table_picker_tests.rs"]
mod tests;
