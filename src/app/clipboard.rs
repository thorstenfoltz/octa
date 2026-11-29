//! Clipboard plumbing: copy current selection to tab-separated text, paste
//! tab-separated text back, and bridge to the OS clipboard.

use eframe::egui;

use octa::data;
use octa::ui;

use super::state::OctaApp;

impl OctaApp {
    /// The current selection as tab-separated text, cells outside a disjoint
    /// selection empty and awkward cells quoted (`copy_formats::to_tsv`).
    pub(crate) fn copy_selection_to_string(&self) -> Option<String> {
        let (cols, rows, masked) = self.selection_block()?;
        let tab = &self.tabs[self.active_tab];
        Some(data::copy_formats::to_tsv(&data::copy_formats::Block {
            table: &tab.table,
            cols,
            rows,
            only: masked.then_some(&tab.table_state.selected_cells),
        }))
    }

    /// A copy reads `filtered_rows`, which an edit earlier in the frame may
    /// have left stale.
    fn filter_up_to_date(&mut self) {
        if self.tabs[self.active_tab].filter_dirty {
            self.recompute_filter();
        }
    }

    /// The columns and rows a copy or cut takes, in screen order, and whether
    /// it is a disjoint cell selection (cells outside it count as empty).
    /// Rows > columns > cells > cell, over what the grid shows: rows a filter
    /// or Hide rows took away (both are out of `filtered_rows`) stay behind,
    /// so no copy carries rows nobody could see. Hidden columns come along,
    /// as in a spreadsheet, unless Settings say otherwise
    /// (`copy_hidden_columns`). A cell range spans the rows on screen between
    /// its first and last row.
    pub(crate) fn selection_block(&self) -> Option<(Vec<usize>, Vec<usize>, bool)> {
        let tab = &self.tabs[self.active_tab];
        let state = &tab.table_state;
        let table = &tab.table;
        let with_hidden = self.settings.copy_hidden_columns;
        let shown_col =
            |c: &usize| *c < table.col_count() && (with_hidden || !tab.hidden_columns.contains(c));
        let shown_rows = tab
            .filtered_rows
            .iter()
            .copied()
            .filter(|&r| r < table.row_count());
        let (cols, rows, masked): (Vec<usize>, Vec<usize>, bool) =
            if !state.selected_rows.is_empty() {
                let rows = shown_rows
                    .filter(|r| state.selected_rows.contains(r))
                    .collect();
                (
                    (0..table.col_count()).filter(shown_col).collect(),
                    rows,
                    false,
                )
            } else if !state.selected_cols.is_empty() {
                let mut cols: Vec<usize> = state
                    .selected_cols
                    .iter()
                    .copied()
                    .filter(shown_col)
                    .collect();
                cols.sort_unstable();
                (cols, shown_rows.collect(), false)
            } else if !state.selected_cells.is_empty() {
                let picked: std::collections::HashSet<usize> =
                    state.selected_cells.iter().map(|&(r, _)| r).collect();
                let shown: Vec<usize> = shown_rows.collect();
                let first = shown.iter().position(|r| picked.contains(r))?;
                let last = shown.iter().rposition(|r| picked.contains(r))?;
                let span = &shown[first..=last];
                // A cell in a row off screen must not widen the block either.
                let on_screen: std::collections::HashSet<usize> = span
                    .iter()
                    .copied()
                    .filter(|r| picked.contains(r))
                    .collect();
                let picked_cols = state
                    .selected_cells
                    .iter()
                    .filter(|(r, c)| shown_col(c) && on_screen.contains(r))
                    .map(|&(_, c)| c);
                let (lo, hi) =
                    picked_cols.fold((usize::MAX, 0), |(lo, hi), c| (lo.min(c), hi.max(c)));
                ((lo..=hi).filter(shown_col).collect(), span.to_vec(), true)
            } else if let Some((row, col)) = state.selected_cell {
                (vec![col], vec![row], false)
            } else {
                return None;
            };
        (!cols.is_empty() && !rows.is_empty()).then_some((cols, rows, masked))
    }

    /// Build a GitHub-flavoured Markdown table from the current selection,
    /// including the column header row. Same selection as
    /// [`copy_selection_to_string`](Self::copy_selection_to_string). Returns
    /// `None` when nothing is selected.
    pub(crate) fn copy_selection_as_markdown(&self) -> Option<String> {
        let (cols, rows, mask) = self.selection_block()?;
        let tab = &self.tabs[self.active_tab];
        let state = &tab.table_state;
        let table = &tab.table;

        // Only with a disjoint multi-cell selection do out-of-set cells render
        // blank; otherwise every cell in the rectangle is included.
        let cell = |r: usize, c: usize| -> String {
            if mask && !state.selected_cells.contains(&(r, c)) {
                return String::new();
            }
            md_escape(&table.get(r, c).map(|v| v.to_string()).unwrap_or_default())
        };

        let mut out = String::new();
        // Header.
        let headers: Vec<String> = cols
            .iter()
            .map(|&c| {
                md_escape(
                    table
                        .columns
                        .get(c)
                        .map(|ci| ci.name.as_str())
                        .unwrap_or(""),
                )
            })
            .collect();
        out.push_str("| ");
        out.push_str(&headers.join(" | "));
        out.push_str(" |\n|");
        for _ in &cols {
            out.push_str(" --- |");
        }
        out.push('\n');
        // Body.
        for &r in &rows {
            out.push_str("| ");
            let row_cells: Vec<String> = cols.iter().map(|&c| cell(r, c)).collect();
            out.push_str(&row_cells.join(" | "));
            out.push_str(" |\n");
        }
        Some(out)
    }

    /// Copy the current selection to the OS clipboard as a Markdown table.
    pub(crate) fn do_copy_markdown(&mut self, ctx: &egui::Context) {
        self.filter_up_to_date();
        if let Some(text) = self.copy_selection_as_markdown() {
            ctx.copy_text(text);
        }
    }

    /// The Copy as submenu and its shortcuts.
    pub(crate) fn do_copy_as(&mut self, ctx: &egui::Context, how: data::copy_formats::CopyAs) {
        use data::copy_formats::{Block, CopyAs, insert_table_name, to_insert, to_json};
        match how {
            CopyAs::Markdown => self.do_copy_markdown(ctx),
            CopyAs::InList => self.do_copy_in_list(ctx),
            CopyAs::Json | CopyAs::Insert => {
                self.filter_up_to_date();
                let Some((cols, rows, masked)) = self.selection_block() else {
                    return;
                };
                let tab = &self.tabs[self.active_tab];
                let block = Block {
                    table: &tab.table,
                    cols,
                    rows,
                    only: masked.then_some(&tab.table_state.selected_cells),
                };
                let text = if how == CopyAs::Json {
                    to_json(&block)
                } else {
                    let db_table = tab.db_origin.as_ref().map(|o| o.table.as_str()).or(tab
                        .table
                        .db_meta
                        .as_ref()
                        .map(|m| m.table_name.as_str()));
                    to_insert(
                        &block,
                        &insert_table_name(db_table, tab.table.source_path.as_deref()),
                    )
                };
                ctx.copy_text(text);
                self.status_message = Some((
                    octa::i18n::t("copy_as.copied")
                        .replace("{format}", &octa::i18n::t(how.label_key())),
                    std::time::Instant::now(),
                ));
            }
        }
    }

    /// Every cell [`selection_block`](Self::selection_block) takes, row by
    /// row: the cells a disjoint selection holds, else the whole block.
    fn selected_block_cells(&self) -> Vec<(usize, usize)> {
        let Some((cols, rows, masked)) = self.selection_block() else {
            return Vec::new();
        };
        let selected = &self.tabs[self.active_tab].table_state.selected_cells;
        rows.iter()
            .flat_map(|&r| cols.iter().map(move |&c| (r, c)))
            .filter(|cell| !masked || selected.contains(cell))
            .collect()
    }

    /// Copy the selected cells as a SQL `IN` list, over the same cells as
    /// every other copy: the rows a filter hides are not the user's pick.
    pub(crate) fn do_copy_in_list(&mut self, ctx: &egui::Context) {
        self.filter_up_to_date();
        let cells = self.selected_block_cells();
        if cells.is_empty() {
            return;
        }
        let table = &self.tabs[self.active_tab].table;
        match data::in_list::sql_in_list(cells.iter().filter_map(|&(r, c)| table.get(r, c))) {
            Some(text) => {
                ctx.copy_text(text);
                self.status_message = Some((
                    octa::i18n::t("context_menu.copied_in_list"),
                    std::time::Instant::now(),
                ));
            }
            None => {
                self.status_message = Some((
                    octa::i18n::t("context_menu.copy_in_list_empty"),
                    std::time::Instant::now(),
                ));
            }
        }
    }

    /// Paste tab-separated text into the table at the current selection.
    /// Quoted cells keep their tabs and line breaks (`copy_formats::parse_tsv`).
    pub(crate) fn paste_text_into_table(&mut self, text: &str) {
        let parsed_rows = data::copy_formats::parse_tsv(text);
        if parsed_rows.is_empty() {
            return;
        }

        let tab = &mut self.tabs[self.active_tab];
        let (start_row, start_col) = tab.table_state.selected_cell.unwrap_or((0, 0));
        let undo_from = tab.table.undo_stack.len();

        // A block bigger than the table grows it, as a spreadsheet does; one
        // smaller leaves the cells past it as they are.
        if tab.paste_can_grow() {
            let rows_needed = start_row + parsed_rows.len();
            let cols_needed = start_col + parsed_rows.iter().map(Vec::len).max().unwrap_or(0);
            while tab.table.col_count() < cols_needed {
                let name = tab
                    .table
                    .unique_column_name(&format!("col{}", tab.table.col_count() + 1));
                let at = tab.table.col_count();
                tab.table.insert_column(at, name, "Utf8".to_string());
            }
            // ponytail: one insert_row per row, each rebuilding the edit
            // overlay; a bulk append if pasting many thousand rows into a
            // heavily edited table ever gets slow.
            while tab.table.row_count() < rows_needed {
                tab.table.insert_row(tab.table.row_count());
            }
        }

        for (ri, row_cells) in parsed_rows.iter().enumerate() {
            let target_row = start_row + ri;
            if target_row >= tab.table.row_count() {
                break;
            }
            for (ci, cell_text) in row_cells.iter().enumerate() {
                let target_col = start_col + ci;
                if target_col >= tab.table.col_count() {
                    break;
                }
                if let Some(existing) = tab.table.get(target_row, target_col).cloned() {
                    let new_val = data::CellValue::parse_like(&existing, cell_text);
                    tab.table.set(target_row, target_col, new_val);
                }
            }
        }
        // One paste, one Ctrl+Z, rows and columns it added included.
        tab.table.coalesce_undo_since(undo_from);
        tab.filter_dirty = true;
    }

    /// Cut: copy the selection, then empty exactly the cells copied, as one
    /// undo step.
    pub(crate) fn do_cut(&mut self, ctx: &egui::Context) {
        // Ctrl+X and the right-click menu both land here.
        if self.is_readonly() {
            return;
        }
        self.do_copy(ctx);
        let targets = self.selected_block_cells();
        let table = &mut self.tabs[self.active_tab].table;
        let undo_from = table.undo_stack.len();
        for (row, col) in targets {
            table.set(row, col, data::CellValue::Null);
        }
        table.coalesce_undo_since(undo_from);
        self.tabs[self.active_tab].filter_dirty = true;
    }

    /// Copy the selection to the OS clipboard.
    ///
    /// Every clipboard write goes through egui (`ctx.copy_text`), never a
    /// clipboard library of our own: egui's windowing layer talks Wayland on
    /// Wayland and X11 on X11, and it is the same clipboard every text box
    /// pastes from. A separate `arboard` handle used to write the X11
    /// clipboard even on Wayland, so a copied cell never reached the SQL
    /// editor.
    pub(crate) fn do_copy(&mut self, ctx: &egui::Context) {
        self.filter_up_to_date();
        if let Some(text) = self.copy_selection_to_string() {
            ctx.copy_text(text);
        }
    }

    /// Paste `text` into the table. `None` (a menu click, a remapped Paste
    /// key) carries no text yet: ask the windowing layer for the clipboard,
    /// which comes back next frame as an ordinary `Event::Paste`.
    pub(crate) fn do_paste(&mut self, ctx: &egui::Context, text: Option<String>) {
        if self.is_readonly() {
            return;
        }
        match text {
            Some(text) if !text.is_empty() => self.paste_text_into_table(&text),
            Some(_) => {}
            None => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
        }
    }

    /// Zoom to `percent`, held to 25-500%, remember it for the next start and
    /// re-measure the active tab's rows. The shortcuts, the View menu and the
    /// status bar all end here.
    pub(crate) fn set_zoom(&mut self, ctx: &egui::Context, percent: u32) {
        self.remember_zoom(percent);
        self.settings.save();
        self.apply_zoom(ctx);
        self.tabs[self.active_tab]
            .table_state
            .invalidate_row_heights();
    }

    fn remember_zoom(&mut self, percent: u32) {
        self.settings.zoom_percent = percent;
        self.zoom_percent = self.settings.zoom_percent();
    }

    pub(crate) fn apply_zoom(&self, ctx: &egui::Context) {
        let base_font_size = self.settings.font_size;
        let effective_font_size = base_font_size * self.zoom_percent as f32 / 100.0;
        ui::theme::apply_theme(
            ctx,
            self.theme_mode,
            ui::theme::FontSettings {
                size: effective_font_size,
                body: self.settings.body_font,
                custom_path: Some(self.settings.custom_font_path.as_str()),
            },
        );
    }
}

/// Escape a cell value for a Markdown table cell: pipes break the column
/// structure and newlines break the row, so neutralise both.
fn md_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\r', "")
        .replace('\n', "<br>")
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod tests;
