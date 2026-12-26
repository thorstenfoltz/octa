//! Undo/redo for [`DataTable`]: the [`UndoAction`] log entry and the
//! `undo`/`redo`/`coalesce_undo_since` methods. Split out of `data/mod.rs`.
//! The structural mutations that *push* these actions (insert/delete/move/
//! reorder rows and columns, `apply_order`/`invert_order`) stay in the core
//! module; this file only reverses/replays them.

use super::{CellValue, ColumnInfo, DataTable, MarkColor, MarkKey};

/// A row that was taken out, with everything its undo puts back.
#[derive(Debug, Clone)]
pub struct DeletedRow {
    /// Where it stood in the table before any row was taken out.
    pub index: usize,
    pub data: Vec<CellValue>,
    /// Source-row identity if this row came from a DB-backed table or a sheet.
    /// Restored alongside the row data on undo so subsequent saves don't
    /// mistake the resurrected row for a fresh INSERT, until a save takes the
    /// row out of the file ([`DataTable::forget_deleted_places`]).
    pub db_tag: Option<i64>,
    /// The row's own marks and those of its cells, put back by the undo.
    pub marks: Vec<(MarkKey, MarkColor)>,
}

/// An undoable action on the data table.
#[derive(Debug, Clone)]
pub enum UndoAction {
    CellEdit {
        row: usize,
        col: usize,
        old_value: CellValue,
        new_value: CellValue,
        /// The column's type before this edit widened it to keep every digit
        /// of the new value (see [`DataTable::widen_to_hold`]), put back with
        /// the old value.
        type_before: Option<String>,
    },
    InsertRow {
        index: usize,
    },
    /// One row or many, lowest first.
    DeleteRows(Vec<DeletedRow>),
    InsertColumn {
        index: usize,
        name: String,
        data_type: String,
    },
    DeleteColumn {
        index: usize,
        name: String,
        data_type: String,
        data: Vec<CellValue>,
        /// The column's sheet column, put back by the undo.
        col_tag: Option<u32>,
        /// The column's own marks and those of its cells, put back too.
        marks: Vec<(MarkKey, MarkColor)>,
    },
    MoveRow {
        from: usize,
        to: usize,
    },
    MoveColumn {
        from: usize,
        to: usize,
    },
    /// Bulk column reorder via permutation: `order[new_pos] = old_pos`.
    /// Stored as the *forward* mapping; undo reorders by the inverse.
    ReorderColumns {
        order: Vec<usize>,
    },
    /// Bulk row reorder (a sort) via permutation: `order[new_pos] = old_pos`.
    /// Same forward-mapping convention as [`Self::ReorderColumns`].
    ReorderRows {
        order: Vec<usize>,
    },
    SetMark {
        key: MarkKey,
        old_color: Option<MarkColor>,
        new_color: Option<MarkColor>,
    },
    ConvertColumn {
        col_idx: usize,
        old_type: String,
        new_type: String,
        old_values: Vec<CellValue>,
        new_values: Vec<CellValue>,
    },
    /// A column title change (from bulk rename-from-mapping). Undo restores the
    /// old name, redo re-applies the new one.
    RenameColumn {
        index: usize,
        old: String,
        new: String,
    },
    /// A group of actions applied as one logical operation, so a single
    /// undo/redo reverts/replays all of them (e.g. anonymising a column writes
    /// one cell edit per row but should undo in one step).
    Batch(Vec<UndoAction>),
}

impl UndoAction {
    /// Whether taking it back, or doing it again, makes the table differ from
    /// its file in a way the edits do not show. The action's own change may
    /// have been saved meanwhile.
    fn changes_structure(&self) -> bool {
        !matches!(self, Self::CellEdit { .. } | Self::SetMark { .. })
    }
}

impl DataTable {
    /// Undo the last action. Returns true if something was undone.
    pub fn undo(&mut self) -> bool {
        // Batch: undo each child via the normal single-action path (reverse
        // order), then record one Batch on the redo stack.
        if matches!(self.undo_stack.last(), Some(UndoAction::Batch(_))) {
            let Some(UndoAction::Batch(children)) = self.undo_stack.pop() else {
                unreachable!()
            };
            let mut redone: Vec<UndoAction> = Vec::with_capacity(children.len());
            for child in children.into_iter().rev() {
                self.undo_stack.push(child);
                self.undo();
                if let Some(done) = self.redo_stack.pop() {
                    redone.push(done);
                }
            }
            redone.reverse();
            self.redo_stack.push(UndoAction::Batch(redone));
            return true;
        }
        if let Some(action) = self.undo_stack.pop() {
            self.structural_changes |= action.changes_structure();
            match action.clone() {
                UndoAction::CellEdit {
                    row,
                    col,
                    old_value,
                    type_before,
                    ..
                } => {
                    self.edits.insert((row, col), old_value);
                    if let Some(data_type) = type_before
                        && let Some(column) = self.columns.get_mut(col)
                    {
                        column.data_type = data_type;
                    }
                }
                UndoAction::InsertRow { index } => self.rows_out(&[index]),
                UndoAction::DeleteRows(rows) => self.rows_in(rows),
                UndoAction::InsertColumn { index, .. } => {
                    self.column_out(index);
                }
                UndoAction::DeleteColumn {
                    index,
                    name,
                    data_type,
                    data,
                    col_tag,
                    marks,
                } => {
                    self.column_in(index, ColumnInfo { name, data_type }, data, col_tag);
                    self.marks.extend(marks);
                }
                UndoAction::MoveRow { from, to } => {
                    // Reverse the move. Goes through the same helper the
                    // forward move uses, so row tags, edits and marks come
                    // back with the row instead of staying where they were.
                    self.move_row_raw(to, from);
                }
                UndoAction::MoveColumn { from, to } => {
                    self.move_column_raw(to, from);
                }
                UndoAction::ReorderColumns { ref order } => {
                    let inv = Self::invert_order(order);
                    self.apply_order(&inv);
                }
                UndoAction::ReorderRows { ref order } => {
                    let inv = Self::invert_order(order);
                    self.apply_row_order(&inv);
                }
                UndoAction::SetMark { key, old_color, .. } => match old_color {
                    Some(c) => {
                        self.marks.insert(key, c);
                    }
                    None => {
                        self.marks.remove(&key);
                    }
                },
                UndoAction::ConvertColumn {
                    col_idx,
                    ref old_type,
                    ref old_values,
                    ..
                } => {
                    if col_idx < self.columns.len() {
                        self.columns[col_idx].data_type = old_type.clone();
                        for (row_idx, row) in self.rows.iter_mut().enumerate() {
                            if col_idx < row.len()
                                && let Some(val) = old_values.get(row_idx)
                            {
                                row[col_idx] = val.clone();
                            }
                        }
                        // Restore edits for this column from old values
                        let edit_keys: Vec<(usize, usize)> = self
                            .edits
                            .keys()
                            .filter(|(_, c)| *c == col_idx)
                            .copied()
                            .collect();
                        for key in edit_keys {
                            if let Some(val) = old_values.get(key.0) {
                                self.edits.insert(key, val.clone());
                            }
                        }
                    }
                }
                UndoAction::RenameColumn { index, ref old, .. } => {
                    if index < self.columns.len() {
                        self.columns[index].name = old.clone();
                    }
                }
                UndoAction::Batch(_) => {}
            }
            self.redo_stack.push(action);
            true
        } else {
            false
        }
    }

    /// Redo the last undone action. Returns true if something was redone.
    pub fn redo(&mut self) -> bool {
        // Batch: redo each child via the normal single-action path (forward
        // order), then record one Batch on the undo stack.
        if matches!(self.redo_stack.last(), Some(UndoAction::Batch(_))) {
            let Some(UndoAction::Batch(children)) = self.redo_stack.pop() else {
                unreachable!()
            };
            let mut undone: Vec<UndoAction> = Vec::with_capacity(children.len());
            for child in children.into_iter() {
                self.redo_stack.push(child);
                self.redo();
                if let Some(done) = self.undo_stack.pop() {
                    undone.push(done);
                }
            }
            self.undo_stack.push(UndoAction::Batch(undone));
            return true;
        }
        if let Some(mut action) = self.redo_stack.pop() {
            self.structural_changes |= action.changes_structure();
            match action.clone() {
                UndoAction::CellEdit {
                    row,
                    col,
                    new_value,
                    type_before,
                    ..
                } => {
                    if type_before.is_some() {
                        self.widen_to_hold(col, &new_value);
                    }
                    self.edits.insert((row, col), new_value);
                }
                UndoAction::InsertRow { index } => {
                    self.empty_row_in(index);
                }
                UndoAction::DeleteRows(rows) => {
                    // Taken afresh: a save since the undo gave them new places.
                    let places: Vec<usize> = rows.iter().map(|r| r.index).collect();
                    action = UndoAction::DeleteRows(self.take_rows(&places));
                }
                UndoAction::InsertColumn {
                    index,
                    name,
                    data_type,
                } => self.column_in(index, ColumnInfo { name, data_type }, Vec::new(), None),
                UndoAction::DeleteColumn { index, .. } => {
                    let place = self.column_out(index);
                    if let UndoAction::DeleteColumn { col_tag, .. } = &mut action {
                        *col_tag = place;
                    }
                }
                UndoAction::MoveRow { from, to } => {
                    self.move_row_raw(from, to);
                }
                UndoAction::MoveColumn { from, to } => {
                    self.move_column_raw(from, to);
                }
                UndoAction::ReorderColumns { ref order } => {
                    self.apply_order(order);
                }
                UndoAction::ReorderRows { ref order } => {
                    self.apply_row_order(order);
                }
                UndoAction::SetMark { key, new_color, .. } => match new_color {
                    Some(c) => {
                        self.marks.insert(key, c);
                    }
                    None => {
                        self.marks.remove(&key);
                    }
                },
                UndoAction::ConvertColumn {
                    col_idx,
                    ref new_type,
                    ref new_values,
                    ..
                } => {
                    if col_idx < self.columns.len() {
                        self.columns[col_idx].data_type = new_type.clone();
                        for (row_idx, row) in self.rows.iter_mut().enumerate() {
                            if col_idx < row.len()
                                && let Some(val) = new_values.get(row_idx)
                            {
                                row[col_idx] = val.clone();
                            }
                        }
                        // Restore edits for this column from new values
                        let edit_keys: Vec<(usize, usize)> = self
                            .edits
                            .keys()
                            .filter(|(_, c)| *c == col_idx)
                            .copied()
                            .collect();
                        for key in edit_keys {
                            if let Some(val) = new_values.get(key.0) {
                                self.edits.insert(key, val.clone());
                            }
                        }
                    }
                }
                UndoAction::RenameColumn { index, ref new, .. } => {
                    if index < self.columns.len() {
                        self.columns[index].name = new.clone();
                    }
                }
                UndoAction::Batch(_) => {}
            }
            self.undo_stack.push(action);
            true
        } else {
            false
        }
    }

    /// Call when a save gave the rows and columns their places in the file
    /// afresh. What the history took out is not in the file any more, so an
    /// undo brings it back as new: under its old place it would be written
    /// over the row or column that has that place now.
    pub fn forget_deleted_places(&mut self) {
        fn forget(actions: &mut [UndoAction]) {
            for action in actions {
                match action {
                    UndoAction::DeleteRows(rows) => rows.iter_mut().for_each(|r| r.db_tag = None),
                    UndoAction::DeleteColumn { col_tag, .. } => *col_tag = None,
                    UndoAction::Batch(inner) => forget(inner),
                    _ => {}
                }
            }
        }
        forget(&mut self.undo_stack);
    }

    /// Fold every undo action pushed since `start_len` into a single
    /// [`UndoAction::Batch`], so the whole operation undoes/redoes in one step.
    /// No-op when 0 or 1 actions were pushed since `start_len`.
    pub fn coalesce_undo_since(&mut self, start_len: usize) {
        if self.undo_stack.len() <= start_len + 1 {
            return;
        }
        let children: Vec<UndoAction> = self.undo_stack.split_off(start_len);
        self.undo_stack.push(UndoAction::Batch(children));
    }
}

#[cfg(test)]
#[path = "undo_tests.rs"]
mod undo_tests;

#[cfg(test)]
#[path = "undo_random_tests.rs"]
mod undo_random_tests;
