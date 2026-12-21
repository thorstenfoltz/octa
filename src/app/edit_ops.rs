//! Per-cell / per-row / per-column operations triggered from the toolbar,
//! context menu, or keyboard shortcuts.

use octa::data;
use octa::data::{MarkColor, MarkKey};

use std::collections::BTreeSet;

use super::state::{OctaApp, TabState};

impl OctaApp {
    /// Apply a text transformation to every selected cell. The target cells are
    /// the intersection of `selected_rows` × `selected_cols` when both are set;
    /// otherwise every cell in the selected rows or columns; otherwise the
    /// single selected cell. Non-string cells are skipped.
    pub(crate) fn transform_selected_cells(&mut self, transform: fn(&str) -> String) {
        if self.is_readonly() {
            return;
        }
        let tab = &mut self.tabs[self.active_tab];
        if tab.table.col_count() == 0 {
            return;
        }
        let state = &tab.table_state;
        let row_count = tab.table.row_count();
        let col_count = tab.table.col_count();

        let targets: Vec<(usize, usize)> = match (
            !state.selected_rows.is_empty(),
            !state.selected_cols.is_empty(),
            state.selected_cell,
        ) {
            (true, true, _) => state
                .selected_rows
                .iter()
                .flat_map(|&r| state.selected_cols.iter().map(move |&c| (r, c)))
                .collect(),
            (true, false, _) => state
                .selected_rows
                .iter()
                .flat_map(|&r| (0..col_count).map(move |c| (r, c)))
                .collect(),
            (false, true, _) => state
                .selected_cols
                .iter()
                .flat_map(|&c| (0..row_count).map(move |r| (r, c)))
                .collect(),
            (false, false, Some(rc)) => vec![rc],
            _ => Vec::new(),
        };

        for (r, c) in targets {
            if r >= row_count || c >= col_count {
                continue;
            }
            if let Some(cv) = tab.table.get(r, c).cloned()
                && let data::CellValue::String(s) = cv
            {
                let new_val = transform(&s);
                if new_val != s {
                    tab.table.set(r, c, data::CellValue::String(new_val));
                }
            }
        }
    }

    /// Edit > Auto-fit All Rows: every row of the active table takes the
    /// height its content needs, the row-side twin of Auto-fit All Columns.
    /// Fitting means wrapping, so cell line breaks go on if they are off.
    pub(crate) fn fit_all_rows(&mut self) {
        self.enable_cell_line_breaks();
        self.tabs[self.active_tab].table_state.fit_all_rows();
    }

    /// Switch Settings > Table > cell line breaks on (persisted, like the
    /// checkbox) and re-measure every tab, since each one's cached row
    /// offsets assumed single-line cells. No-op when already on. Says so in
    /// the status bar, since a setting changed without the user opening
    /// Settings.
    pub(crate) fn enable_cell_line_breaks(&mut self) {
        if self.settings.cell_line_breaks {
            return;
        }
        self.settings.cell_line_breaks = true;
        self.settings.save();
        self.status_message = Some((
            octa::i18n::t("settings.line_breaks_auto_status"),
            std::time::Instant::now(),
        ));
        for tab in &mut self.tabs {
            tab.table_state.invalidate_row_heights();
        }
    }

    pub(crate) fn duplicate_selected_rows(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        if tab.table.col_count() == 0 {
            return;
        }
        let mut rows: Vec<usize> = if !tab.table_state.selected_rows.is_empty() {
            tab.table_state.selected_rows.iter().copied().collect()
        } else if let Some((r, _)) = tab.table_state.selected_cell {
            vec![r]
        } else {
            return;
        };
        // Insert from highest index to lowest so earlier insertions don't shift later targets.
        rows.sort_unstable_by(|a, b| b.cmp(a));
        let col_count = tab.table.col_count();
        for r in rows {
            if r >= tab.table.row_count() {
                continue;
            }
            let values: Vec<data::CellValue> = (0..col_count)
                .map(|c| {
                    tab.table
                        .get(r, c)
                        .cloned()
                        .unwrap_or(data::CellValue::Null)
                })
                .collect();
            tab.table.insert_row(r + 1);
            for (c, v) in values.into_iter().enumerate() {
                tab.table.set(r + 1, c, v);
            }
        }
        tab.filter_dirty = true;
    }

    pub(crate) fn delete_selected_rows(&mut self) {
        self.tabs[self.active_tab].delete_rows_from(None);
    }

    /// Undo the last change on the active tab. Resets caches that depend on
    /// table contents so the view reflects the rolled-back state immediately.
    pub(crate) fn do_undo(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        if tab.table.undo() {
            tab.recipe_after_undo();
            tab.filter_dirty = true;
            tab.table_state.widths_initialized = false;
        }
    }

    /// Redo the last undone change.
    pub(crate) fn do_redo(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        if tab.table.redo() {
            tab.recipe_after_redo();
            tab.filter_dirty = true;
            tab.table_state.widths_initialized = false;
        }
    }

    /// Apply the configured default mark color to the current selection.
    /// Precedence (matches the toolbar Mark menu): selected rows > selected
    /// columns > free multi-cell selection > single selected cell.
    pub(crate) fn mark_selection_default(&mut self, color: MarkColor) {
        let tab = &mut self.tabs[self.active_tab];
        let state = &tab.table_state;
        let keys: Vec<MarkKey> = if !state.selected_rows.is_empty() {
            let mut rs: Vec<usize> = state.selected_rows.iter().copied().collect();
            rs.sort();
            rs.into_iter().map(MarkKey::Row).collect()
        } else if !state.selected_cols.is_empty() {
            let mut cs: Vec<usize> = state.selected_cols.iter().copied().collect();
            cs.sort();
            cs.into_iter().map(MarkKey::Column).collect()
        } else if !state.selected_cells.is_empty() {
            let mut cs: Vec<(usize, usize)> = state.selected_cells.iter().copied().collect();
            cs.sort();
            cs.into_iter().map(|(r, c)| MarkKey::Cell(r, c)).collect()
        } else if let Some((r, c)) = state.selected_cell {
            vec![MarkKey::Cell(r, c)]
        } else {
            return;
        };
        for k in keys {
            tab.table.set_mark(k, color);
        }
    }

    /// Read the active tab's file again into the same tab, dropping its edits.
    pub(crate) fn reload_active_file(&mut self) {
        let Some(path) = self.tabs[self.active_tab].table.source_path.clone() else {
            return;
        };
        // Back into this tab, not a new one beside it.
        self.reload_target = Some(super::refresh::ReloadTarget {
            tab: self.active_tab,
            source: path.clone(),
            discard_edits: false,
        });
        let tab = &mut self.tabs[self.active_tab];
        tab.table.discard_edits();
        tab.table.clear_modified();
        tab.raw_content_modified = false;
        self.reread_file(self.active_tab, std::path::PathBuf::from(path));
    }

    /// Read tab `idx`'s file again. A tab holding one sheet of a workbook or
    /// one table of a database file reads just that table: reading the whole
    /// file would reopen every sheet, and the first one would land in this tab.
    pub(crate) fn reread_file(&mut self, idx: usize, path: std::path::PathBuf) {
        let tab = &self.tabs[idx];
        match tab.sheet_name.clone() {
            Some(name) => {
                let format = tab.table.format_name.clone();
                self.load_tables(path, vec![name], format.as_deref());
            }
            None => self.load_file(path),
        }
    }

    /// Open the "Delete Columns" dialog, initializing checkboxes.
    pub(crate) fn open_delete_columns_dialog(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        tab.delete_col_selection = vec![false; tab.table.col_count()];
        if let Some((_, col)) = tab.table_state.selected_cell
            && col < tab.delete_col_selection.len()
        {
            tab.delete_col_selection[col] = true;
        }
        tab.show_delete_columns_dialog = true;
    }

    /// Delete `cols` from the active tab, keep the selection on a column that
    /// still exists and record the step for the recipe. Shared by the Delete
    /// columns dialog and the column context menu, which deletes at once.
    /// Callers check `is_readonly()` first.
    pub(crate) fn delete_columns(&mut self, cols: &[usize]) {
        let columns = self.column_names(cols);
        let tab = &mut self.tabs[self.active_tab];
        let mut sorted = cols.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let undo_start = tab.table.undo_stack.len();
        // Highest first, so the lower indices stay valid.
        for &col in sorted.iter().rev() {
            tab.table.delete_column(col);
        }
        // One Ctrl+Z brings every one of them back.
        tab.table.coalesce_undo_since(undo_start);
        tab.table_state.editing_cell = None;
        if tab.table.col_count() == 0 {
            tab.table_state.selected_cell = None;
        } else if let Some((row, col)) = tab.table_state.selected_cell {
            tab.table_state.selected_cell = Some((row, col.min(tab.table.col_count() - 1)));
        }
        tab.table_state.widths_initialized = false;
        tab.filter_dirty = true;
        if !columns.is_empty() {
            self.record_step(octa::data::recipe::RecipeStep::DeleteColumns(
                octa::data::recipe::DeleteColumns { columns },
            ));
        }
    }

    /// Sort columns alphabetically by name, ascending or descending. Wired to
    /// the Edit menu's "Sort Columns A -> Z" / "Sort Columns Z -> A" entries.
    pub(crate) fn sort_columns_alphabetically(&mut self, ascending: bool) {
        let tab = &mut self.tabs[self.active_tab];
        let col_count = tab.table.col_count();
        if col_count <= 1 {
            return;
        }

        let mut order: Vec<usize> = (0..col_count).collect();
        order.sort_by(|&a, &b| {
            let cmp = tab.table.columns[a]
                .name
                .to_lowercase()
                .cmp(&tab.table.columns[b].name.to_lowercase());
            if ascending { cmp } else { cmp.reverse() }
        });

        let old_widths = tab.table_state.col_widths.clone();
        tab.table_state.col_widths = order
            .iter()
            .map(|&orig| old_widths.get(orig).copied().unwrap_or(120.0))
            .collect();

        if let Some((row, col)) = tab.table_state.selected_cell
            && let Some(new_col) = order.iter().position(|&orig| orig == col)
        {
            tab.table_state.selected_cell = Some((row, new_col));
        }

        tab.table.reorder_columns(&order);
        tab.filter_dirty = true;
    }

    /// Move the selection to the next (or previous) cell flagged by validation
    /// or outlier detection, wrapping, and report the position in the status
    /// bar. Both sets are already cached on the tab and rebuilt by
    /// `recompute_filter`, so this costs one ordering pass and no scanning.
    pub(crate) fn jump_to_problem(&mut self, forward: bool) {
        let row_height =
            (self.settings.font_size * self.zoom_percent as f32 / 100.0 * 2.0).max(26.0);
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let mut problems = tab.validation_violations.clone();
        problems.extend(tab.outlier_cells.iter().copied());
        problems.extend(tab.retype_kept_as_text.iter().copied());
        if problems.is_empty() {
            self.status_message = Some((
                octa::i18n::t("problems.none_flagged"),
                std::time::Instant::now(),
            ));
            return;
        }
        let current = tab.table_state.selected_cell;
        let Some(next) = octa::data::problem_nav::next_problem_cell(
            &problems,
            &tab.filtered_rows,
            current,
            forward,
        ) else {
            self.status_message = Some((
                octa::i18n::t("problems.none_visible"),
                std::time::Instant::now(),
            ));
            return;
        };

        tab.view_mode = octa::data::ViewMode::Table;
        tab.table_state.selected_cell = Some(next);
        tab.table_state.selected_rows.clear();
        tab.table_state.selected_cols.clear();
        // Scroll by display position, not data row, so the view follows the
        // filter the same way the multi-search jump does.
        let display = tab
            .filtered_rows
            .iter()
            .position(|&r| r == next.0)
            .unwrap_or(next.0);
        tab.table_state.set_scroll_y(display as f32 * row_height);
        if next.1 < tab.table_state.col_widths.len() {
            let col_left: f32 = tab.table_state.col_widths[..next.1].iter().sum();
            tab.table_state.set_scroll_x(col_left);
        }

        let total = octa::data::problem_nav::visible_problem_count(&problems, &tab.filtered_rows);
        let pos = octa::data::problem_nav::problem_position(&problems, &tab.filtered_rows, next)
            .unwrap_or(1);
        self.status_message = Some((
            octa::i18n::t("problems.counter")
                .replace("{n}", &pos.to_string())
                .replace("{total}", &total.to_string()),
            std::time::Instant::now(),
        ));
    }
}

impl TabState {
    /// Delete the selected rows, the same rows **Hide rows** would take: a
    /// right-click (`clicked`) on a row outside the selection deletes only
    /// that row. One undo step brings them all back, and the cursor stays
    /// where the first deleted row was.
    pub(crate) fn delete_rows_from(&mut self, clicked: Option<usize>) {
        let targets: BTreeSet<usize> = match clicked {
            Some(r) if !self.table_state.selected_rows.contains(&r) => [r].into(),
            _ => self.hide_row_targets(),
        };
        let row_count = self.table.row_count();
        let Some(&first) = targets.iter().find(|&&r| r < row_count) else {
            return;
        };
        let undo_start = self.table.undo_stack.len();
        for &r in targets.iter().rev().filter(|&&r| r < row_count) {
            self.table.delete_row(r);
        }
        self.table.coalesce_undo_since(undo_start);
        let col = self.table_state.selected_cell.map_or(0, |(_, c)| c);
        let left = self.table.row_count();
        self.table_state.selected_cell = (left > 0).then(|| (first.min(left - 1), col));
        self.table_state.selected_rows.clear();
        self.table_state.selected_cells.clear();
        self.table_state.editing_cell = None;
        self.filter_dirty = true;
    }
}

#[cfg(test)]
#[path = "edit_ops_tests.rs"]
mod tests;
