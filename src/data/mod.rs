pub mod bands;
pub mod batch_convert;
pub mod benford;
pub mod binary_kind;
pub mod calculated;
pub mod calendar_coverage;
pub mod cell_history;
pub mod chart;
pub mod chart_export;
pub mod cleanup;
pub mod cohort;
pub mod column_list;
pub mod compare;
pub mod compare_schemas;
pub mod conditional_format;
pub mod copy_formats;
pub mod correlation;
pub mod country_match;
pub mod custom_order;
pub mod date_infer;
pub mod decimal;
pub mod dedupe;
pub mod describe;
pub mod diff;
pub mod distribution_compare;
pub mod drift;
pub mod duplicates;
pub mod edit_audit;
pub mod encoding;
pub mod file_internals;
pub mod fill_series;
pub mod folder_compare;
pub mod forecast;
pub mod formulas;
pub mod funnel;
pub mod fuzzy_duplicates;
pub mod fuzzy_join;
pub mod geo_detect;
pub mod harmonise;
pub mod header_rows;
mod hidden_rows;
pub mod id_checks;
pub mod impute;
pub mod in_list;
pub mod inventory;
pub mod join;
pub mod join_diag;
pub mod join_keys;
pub mod json_util;
pub mod links;
pub mod lookups;
pub mod mark_filter;
pub mod merge_duplicates;
pub mod merge_versions;
pub mod mermaid;
pub mod missingness;
pub mod mojibake;
pub mod multi_search;
pub mod natural_sort;
pub mod normalise_folder;
pub mod num_format;
pub mod num_parse;
pub mod number_gaps;
pub mod outliers;
pub mod partition;
pub mod pdf_export;
pub mod pdf_markdown;
pub mod pii;
pub mod pii_map;
pub mod pivot;
pub mod predicate_filter;
pub mod problem_nav;
pub mod quality;
pub mod recipe;
pub mod reference;
pub mod referential;
pub mod rel_map;
pub mod rel_map_export;
pub mod rename_map;
pub mod report;
pub mod retype;
pub mod rfm;
pub mod row_compare;
pub mod sample;
pub mod schema_drift;
pub mod schema_export;
pub mod search;
pub mod seasonality;
pub mod sepa;
pub mod shapes;
pub mod sheet_origin;
pub mod source_search;
pub mod sources;
pub mod spatial_join;
pub mod summary;
pub mod tab_memory;
pub mod table_edits;
pub mod test_data;
pub mod time_calc;
pub mod timeline;
pub mod times;
pub mod timeseries;
pub mod transform;
pub mod transpose;
pub mod trim;
pub mod union;
pub mod unique_columns;
pub mod unit_convert;
pub mod units;
pub mod validate_schema;
pub mod validation;
pub mod value_frequency;
pub mod zone_save;

pub use formulas::{
    FormulaBadCell, FormulaOutcome, evaluate_formula, evaluate_formula_with_diagnostics,
};
pub use sheet_origin::SheetOrigin;
pub use table_edits::{EditColRef, EditOp, apply_edit_ops, compute_column_values};

use std::collections::HashMap;

mod cell_value;
mod marks;
mod undo;
mod view_enums;

pub use cell_value::{
    BinaryDisplayMode, CellValue, TextOrder, can_convert_value, canonical_datetime,
    cmp_cell_values, cmp_cell_values_in, column_type_from_cells, convert_value, hex_decode,
    is_numeric_data_type, is_right_aligned_type, is_variant_type, timestamp_timezone, type_label,
    whole_numbers, wildcard_to_regex,
};
pub use custom_order::SortSpec;
pub use marks::{MarkColor, MarkKey};
pub use undo::UndoAction;
pub use view_enums::{
    CompareMode, MapMode, MarkdownLayout, SearchMode, SearchResultMode, ViewMode,
};

/// `base`, else `base_2`, `base_3`, ...: the first name `taken` says is free.
/// The caller decides what counts as taken (exact, case-folded, a set).
pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|c| !taken(c))
        .expect("an unbounded range always finds a free name")
}

/// Column metadata
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
}

/// Metadata associating rows of a `DataTable` with rows in a source database
/// table. Set by the SQLite / DuckDB readers and consumed by their writers to
/// produce INSERT / UPDATE / DELETE statements rather than overwriting.
#[derive(Debug, Clone)]
pub struct DbRowMeta {
    /// Name of the source table.
    pub table_name: String,
    /// Source schema for DuckDB (e.g. `Some("analytics")`); `None` for SQLite
    /// (no schema concept) and for DuckDB's default `main` schema. Read-time
    /// readers and the diff-save writers both consult this so a table loaded
    /// from `analytics.q4_sales` is written back to the same schema rather
    /// than `main`.
    pub schema: Option<String>,
    /// Per-row source identity, parallel to `DataTable.rows`.
    /// `None` = inserted by the user since load (becomes an INSERT on save).
    /// `Some(tag)` = original row from the DB (rowid for SQLite, sequential for DuckDB).
    pub row_tags: Vec<Option<i64>>,
    /// Snapshot of original row values keyed by tag, used to detect cell-level
    /// changes for UPDATE statements.
    pub original: HashMap<i64, Vec<CellValue>>,
    /// Original column names at load time. Save fails if columns no longer
    /// match - schema-altering edits aren't supported on DB-backed tables.
    pub original_columns: Vec<String>,
}

/// The core data model: an unbounded table of cells.
/// Rows and columns are stored as a flat Vec-of-Vecs (row-major).
/// Edits are tracked separately so the original data is preserved.
#[derive(Debug, Clone)]
pub struct DataTable {
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<CellValue>>,
    /// Tracks edited cells: (row, col) -> new value
    pub edits: HashMap<(usize, usize), CellValue>,
    /// Source file path (if any)
    pub source_path: Option<String>,
    /// Format name that produced this table
    pub format_name: Option<String>,
    /// The character set the source file was read in, when it was not UTF-8:
    /// a WHATWG name such as `"windows-1252"` or `"UTF-16LE"`. A plain Save of
    /// a text format writes it back in this character set. `Some("UTF-8")`
    /// is a UTF-8 file with damaged bytes (detected, or forced UTF-8), read
    /// through a UTF-8 copy with those bytes replaced by U+FFFD. `None` = valid UTF-8,
    /// or a format that is not text.
    pub source_charset: Option<&'static str>,
    /// Whether structural changes have been made (add/delete/move rows/cols)
    pub structural_changes: bool,
    /// Total row count in the source file (when loading was truncated)
    pub total_rows: Option<usize>,
    /// File-level index of the first loaded row (for windowed loading)
    pub row_offset: usize,
    /// Color marks on cells, rows, and columns
    pub marks: HashMap<MarkKey, MarkColor>,
    /// Rows hidden from view, see `hidden_rows.rs`. Display only.
    pub hidden_rows: std::collections::HashSet<usize>,
    /// Undo stack
    pub undo_stack: Vec<UndoAction>,
    /// Redo stack (cleared on new action)
    pub redo_stack: Vec<UndoAction>,
    /// Per-row identity for tables loaded from a database.
    /// Kept aligned with `rows` by structural row operations.
    pub db_meta: Option<DbRowMeta>,
    /// Spreadsheet formulas behind the values, `(row, col) -> "=B2*C2"`.
    ///
    /// Sparse on purpose: a sheet with three formulas costs three entries, not
    /// a second grid the size of the first. Only the Excel reader fills it.
    /// Read it through [`DataTable::formula`], never directly - the accessor is
    /// where the two rules live that keep a stale formula off the screen and
    /// out of a saved file.
    pub formulas: HashMap<(usize, usize), String>,
    /// Where a table read from a worksheet sits on its sheet, for a save that
    /// writes only the changed cells back (`sheet_origin.rs`). Set by the
    /// Excel reader, `None` for every other source.
    pub sheet_origin: Option<SheetOrigin>,
}

/// Whether two paths name one file, by any spelling. A file that does not exist yet
/// is only the same as its own spelling.
pub fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b
        || matches!(
            (a.canonicalize(), b.canonicalize()),
            (Ok(a), Ok(b)) if a == b
        )
}

impl DataTable {
    pub fn empty() -> Self {
        Self {
            columns: Vec::new(),
            rows: Vec::new(),
            edits: HashMap::new(),
            source_path: None,
            format_name: None,
            source_charset: None,
            structural_changes: false,
            total_rows: None,
            row_offset: 0,
            marks: HashMap::new(),
            hidden_rows: std::collections::HashSet::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            db_meta: None,
            formulas: std::collections::HashMap::new(),
            sheet_origin: None,
        }
    }

    /// The formula behind a cell, if it still stands for what is shown.
    ///
    /// Two things retract one, and both would otherwise put a lie on the
    /// screen and into a saved workbook:
    ///
    /// - **The cell was edited.** The typed value is what the user means; a
    ///   formula that would recompute over it is no longer the truth.
    /// - **The table was restructured.** A formula says `=B2*C2`, and inserting
    ///   a row moves what `B2` refers to. Octa cannot rewrite the references,
    ///   so it drops every formula rather than keep ones that now point
    ///   somewhere else.
    pub fn formula(&self, row: usize, col: usize) -> Option<&str> {
        if self.structural_changes || self.edits.contains_key(&(row, col)) {
            return None;
        }
        self.formulas.get(&(row, col)).map(String::as_str)
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Does the source hold rows this table does not?
    ///
    /// `total_rows` is set by every reader that stopped at a cap, by the
    /// live-database page fetch, and by nothing else. Read it through here
    /// rather than directly: the answer drives whether a result computed from
    /// these rows can be presented as an answer about the file.
    pub fn is_partial(&self) -> bool {
        self.total_rows.is_some_and(|t| t > self.rows.len())
    }

    /// Refuses to write this table over `target` when it was read from that same
    /// file and holds only part of it. Written back, a capped read shortens the file
    /// and still reports success, so everything that can overwrite its own input
    /// asks here first. Writing part of a file somewhere else is not refused: the
    /// input stays whole, and that is a warning's job.
    pub fn refuse_partial_overwrite(
        &self,
        source: &std::path::Path,
        target: &std::path::Path,
    ) -> anyhow::Result<()> {
        if self.is_partial() && same_file(source, target) {
            anyhow::bail!(
                "only part of {} was read, so writing it back would cut the file short. Nothing \
                 was written. Read every row first: `unlimited: true` on a tool, --rows all on \
                 the command line.",
                source.display()
            );
        }
        Ok(())
    }

    /// Whether column `col` belongs to the database table behind these rows and
    /// holds [`VARIANT`](is_variant_type) values, which cannot be written back.
    /// Giving it another type unlocks it: it then saves as that type.
    pub fn column_is_locked(&self, col: usize) -> bool {
        self.columns.get(col).is_some_and(|c| {
            is_variant_type(&c.data_type)
                && self
                    .db_meta
                    .as_ref()
                    .is_some_and(|m| m.original_columns.contains(&c.name))
        })
    }

    /// Refuses when a save of these rows (edits applied) would have to write a
    /// `VARIANT` value: a changed cell, a filled cell of a new row, or a column
    /// the table does not have under that name. Asked before anything is written.
    /// `on_server` names columns that are one whatever type they have here: a
    /// retype in a connection's tab changes nothing on the other side.
    pub fn refuse_variant_changes(&self, on_server: &[String]) -> anyhow::Result<()> {
        let Some(meta) = &self.db_meta else {
            return Ok(());
        };
        for (c, column) in self.columns.iter().enumerate() {
            let on_server = on_server.contains(&column.name);
            if !on_server && !is_variant_type(&column.data_type) {
                continue;
            }
            let Some(base) = meta.original_columns.iter().position(|n| *n == column.name) else {
                anyhow::bail!(
                    "Column \"{}\" is a VARIANT, which Octa can only read, so it cannot be added \
                     or renamed. Nothing was saved. Change its type to Text to save it as text.",
                    column.name
                );
            };
            let changed = (0..self.row_count())
                .filter(|&r| {
                    let now = self.get(r, c).unwrap_or(&CellValue::Null);
                    let before = meta
                        .row_tags
                        .get(r)
                        .copied()
                        .flatten()
                        .and_then(|tag| meta.original.get(&tag)?.get(base))
                        .unwrap_or(&CellValue::Null);
                    now != before
                })
                .count();
            if changed > 0 {
                anyhow::bail!(
                    "Column \"{}\" is a VARIANT, which Octa can only read, and {changed} of its \
                     cells were changed. Nothing was saved. Undo those changes{}.",
                    column.name,
                    if on_server {
                        ""
                    } else {
                        ", or change the column's type to Text to save it as text"
                    }
                );
            }
        }
        Ok(())
    }

    /// Rows in the source, when that is actually known.
    ///
    /// Readers that can say exactly (Parquet from its footer, fixed-width from
    /// the line count) store the real number. CSV cannot know without reading
    /// the whole file, so it stores `usize::MAX` as "there is more, I cannot
    /// say how much" - a sentinel that must never reach a user, which is the
    /// reason this returns an `Option` instead of the field.
    pub fn known_total(&self) -> Option<usize> {
        match self.total_rows {
            Some(t) if t != usize::MAX && t > self.rows.len() => Some(t),
            _ => None,
        }
    }

    /// `(loaded rows, total when known)` for a partial table, `None` for a
    /// complete one: the shape every "this is only part of the data" note
    /// takes, so a result tab or a search bar can carry it in one field.
    pub fn partial_note(&self) -> Option<(usize, Option<usize>)> {
        self.is_partial()
            .then(|| (self.rows.len(), self.known_total()))
    }

    pub fn col_count(&self) -> usize {
        self.columns.len()
    }

    /// `base`, or `base_2`, `base_3`, ... when a column already has the name.
    pub fn unique_column_name(&self, base: &str) -> String {
        unique_name(base, |c| self.columns.iter().any(|col| col.name == c))
    }

    /// Index of the column called exactly `name`, or an error naming the
    /// columns the table does have.
    pub fn column_index(&self, name: &str) -> anyhow::Result<usize> {
        self.columns
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| {
                let have: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
                anyhow::anyhow!(
                    "no column named \"{name}\", the table has {}",
                    have.join(", ")
                )
            })
    }

    /// Get a cell value, respecting edits.
    pub fn get(&self, row: usize, col: usize) -> Option<&CellValue> {
        if let Some(edited) = self.edits.get(&(row, col)) {
            return Some(edited);
        }
        self.rows.get(row).and_then(|r| r.get(col))
    }

    /// Get the original cell value, ignoring the edit overlay.
    /// Returns `None` if the cell is out of bounds.
    pub fn original_value(&self, row: usize, col: usize) -> Option<&CellValue> {
        self.rows.get(row).and_then(|r| r.get(col))
    }

    /// Set a cell value (tracked as an edit), with undo support.
    pub fn set(&mut self, row: usize, col: usize, value: CellValue) {
        if row < self.rows.len() && col < self.columns.len() {
            let old_value = self.get(row, col).cloned().unwrap_or(CellValue::Null);
            self.undo_stack.push(UndoAction::CellEdit {
                row,
                col,
                old_value,
                new_value: value.clone(),
            });
            self.redo_stack.clear();
            self.edits.insert((row, col), value);
        }
    }

    /// Check if a cell has been edited.
    pub fn is_edited(&self, row: usize, col: usize) -> bool {
        self.edits.contains_key(&(row, col))
    }

    /// Discard all edits.
    pub fn discard_edits(&mut self) {
        self.edits.clear();
    }

    /// The per-row identity of rows read from a database or a worksheet: the
    /// one list structural row edits keep in step with `rows`. A table has one
    /// or the other, never both.
    pub(crate) fn row_tags_mut(&mut self) -> Option<&mut Vec<Option<i64>>> {
        match (&mut self.db_meta, &mut self.sheet_origin) {
            (Some(m), _) => Some(&mut m.row_tags),
            (None, Some(o)) => Some(&mut o.row_tags),
            (None, None) => None,
        }
    }

    /// Insert a new empty row at the given index.
    /// If index >= row_count, appends at the end.
    pub fn insert_row(&mut self, index: usize) {
        self.structural_changes = true;
        let row = vec![CellValue::Null; self.columns.len()];
        let idx = index.min(self.rows.len());
        self.undo_stack.push(UndoAction::InsertRow { index: idx });
        self.redo_stack.clear();
        self.hidden_rows_after_insert(idx);
        self.rows.insert(idx, row);
        if let Some(tags) = self.row_tags_mut() {
            tags.insert(idx.min(tags.len()), None);
        }
        // Shift edits at or after the insertion point down by 1
        let mut new_edits = HashMap::new();
        for (&(r, c), v) in &self.edits {
            if r < idx {
                new_edits.insert((r, c), v.clone());
            } else {
                new_edits.insert((r + 1, c), v.clone());
            }
        }
        self.edits = new_edits;
        // Shift row marks
        let mark_keys: Vec<MarkKey> = self.marks.keys().cloned().collect();
        let mut new_marks = HashMap::new();
        for key in mark_keys {
            let color = self.marks.remove(&key).unwrap();
            let new_key = match key {
                MarkKey::Row(r) if r >= idx => MarkKey::Row(r + 1),
                MarkKey::Cell(r, c) if r >= idx => MarkKey::Cell(r + 1, c),
                other => other,
            };
            new_marks.insert(new_key, color);
        }
        self.marks = new_marks;
    }

    /// Delete a row by index.
    pub fn delete_row(&mut self, index: usize) {
        self.structural_changes = true;
        if index < self.rows.len() {
            self.hidden_rows_after_remove(index);
            // Build the full row data (with edits applied) for undo
            let row_data: Vec<CellValue> = (0..self.columns.len())
                .map(|c| self.get(index, c).cloned().unwrap_or(CellValue::Null))
                .collect();
            let db_tag = self
                .db_meta
                .as_ref()
                .map(|m| &m.row_tags)
                .or(self.sheet_origin.as_ref().map(|o| &o.row_tags))
                .and_then(|tags| tags.get(index).copied())
                .flatten();
            self.undo_stack.push(UndoAction::DeleteRow {
                index,
                data: row_data,
                db_tag,
            });
            self.redo_stack.clear();
            self.rows.remove(index);
            if let Some(tags) = self.row_tags_mut()
                && index < tags.len()
            {
                tags.remove(index);
            }
            // Clean up edits referencing this row or higher
            let mut new_edits = HashMap::new();
            for (&(r, c), v) in &self.edits {
                if r < index {
                    new_edits.insert((r, c), v.clone());
                } else if r > index {
                    new_edits.insert((r - 1, c), v.clone());
                }
            }
            self.edits = new_edits;
            // Shift row marks
            let mark_keys: Vec<MarkKey> = self.marks.keys().cloned().collect();
            let mut new_marks = HashMap::new();
            for key in mark_keys {
                let color = self.marks.remove(&key).unwrap();
                match key {
                    MarkKey::Row(r) if r == index => continue,
                    MarkKey::Cell(r, _) if r == index => continue,
                    MarkKey::Row(r) if r > index => {
                        new_marks.insert(MarkKey::Row(r - 1), color);
                    }
                    MarkKey::Cell(r, c) if r > index => {
                        new_marks.insert(MarkKey::Cell(r - 1, c), color);
                    }
                    other => {
                        new_marks.insert(other, color);
                    }
                }
            }
            self.marks = new_marks;
        }
    }

    /// Insert a text column already holding `values`. They go straight into the
    /// rows, with one `ConvertColumn` undo entry carrying them, so redo restores
    /// them and no cell counts as hand-edited. Two undo entries: the caller
    /// folds them into its own step.
    pub(crate) fn insert_text_column(
        &mut self,
        index: usize,
        name: String,
        values: Vec<CellValue>,
    ) {
        let idx = index.min(self.columns.len());
        self.insert_column(idx, name, "Utf8".into());
        for (row, value) in self.rows.iter_mut().zip(&values) {
            row[idx] = value.clone();
        }
        self.undo_stack.push(UndoAction::ConvertColumn {
            col_idx: idx,
            old_type: "Utf8".into(),
            new_type: "Utf8".into(),
            old_values: vec![CellValue::Null; values.len()],
            new_values: values,
        });
    }

    /// Insert a new column at the given index with a given name and data type.
    /// If index >= col_count, appends at the end.
    pub fn insert_column(&mut self, index: usize, name: String, data_type: String) {
        self.structural_changes = true;
        let idx = index.min(self.columns.len());
        self.undo_stack.push(UndoAction::InsertColumn {
            index: idx,
            name: name.clone(),
            data_type: data_type.clone(),
        });
        self.redo_stack.clear();
        self.columns.insert(idx, ColumnInfo { name, data_type });
        self.col_tag_insert(idx, None);
        for row in &mut self.rows {
            row.insert(idx, CellValue::Null);
        }
        // Shift edits at or after the insertion point right by 1
        let mut new_edits = HashMap::new();
        for (&(r, c), v) in &self.edits {
            if c < idx {
                new_edits.insert((r, c), v.clone());
            } else {
                new_edits.insert((r, c + 1), v.clone());
            }
        }
        self.edits = new_edits;
        // Shift column marks
        let mark_keys: Vec<MarkKey> = self.marks.keys().cloned().collect();
        let mut new_marks = HashMap::new();
        for key in mark_keys {
            let color = self.marks.remove(&key).unwrap();
            let new_key = match key {
                MarkKey::Column(c) if c >= idx => MarkKey::Column(c + 1),
                MarkKey::Cell(r, c) if c >= idx => MarkKey::Cell(r, c + 1),
                other => other,
            };
            new_marks.insert(new_key, color);
        }
        self.marks = new_marks;
    }

    /// Delete a column by index.
    pub fn delete_column(&mut self, col_idx: usize) {
        self.structural_changes = true;
        if col_idx < self.columns.len() {
            let col_tag = self.col_tag_remove(col_idx);
            let col_info = &self.columns[col_idx];
            let col_data: Vec<CellValue> = (0..self.rows.len())
                .map(|r| self.get(r, col_idx).cloned().unwrap_or(CellValue::Null))
                .collect();
            self.undo_stack.push(UndoAction::DeleteColumn {
                index: col_idx,
                name: col_info.name.clone(),
                data_type: col_info.data_type.clone(),
                data: col_data,
                col_tag,
            });
            self.redo_stack.clear();
            self.columns.remove(col_idx);
            for row in &mut self.rows {
                if col_idx < row.len() {
                    row.remove(col_idx);
                }
            }
            let mut new_edits = HashMap::new();
            for (&(r, c), v) in &self.edits {
                if c < col_idx {
                    new_edits.insert((r, c), v.clone());
                } else if c > col_idx {
                    new_edits.insert((r, c - 1), v.clone());
                }
            }
            self.edits = new_edits;
            // Shift column marks
            let mark_keys: Vec<MarkKey> = self.marks.keys().cloned().collect();
            let mut new_marks = HashMap::new();
            for key in mark_keys {
                let color = self.marks.remove(&key).unwrap();
                match key {
                    MarkKey::Column(c) if c == col_idx => continue,
                    MarkKey::Cell(_, c) if c == col_idx => continue,
                    MarkKey::Column(c) if c > col_idx => {
                        new_marks.insert(MarkKey::Column(c - 1), color);
                    }
                    MarkKey::Cell(r, c) if c > col_idx => {
                        new_marks.insert(MarkKey::Cell(r, c - 1), color);
                    }
                    other => {
                        new_marks.insert(other, color);
                    }
                }
            }
            self.marks = new_marks;
        }
    }

    /// The permutation that moves item `from` to position `to` in a list of
    /// `len` items, in `order[new_pos] = old_pos` form.
    fn move_order(len: usize, from: usize, to: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..len).collect();
        let moved = order.remove(from);
        order.insert(to.min(order.len()), moved);
        order
    }

    /// Move a row from `from` to `to`, without touching the undo/redo stacks.
    pub(crate) fn move_row_raw(&mut self, from: usize, to: usize) {
        if from == to || from >= self.rows.len() || to >= self.rows.len() {
            return;
        }
        let order = Self::move_order(self.rows.len(), from, to);
        self.apply_row_order(&order);
    }

    /// Move a column from `from` to `to`, without touching the undo/redo stacks.
    pub(crate) fn move_column_raw(&mut self, from: usize, to: usize) {
        if from == to || from >= self.columns.len() || to >= self.columns.len() {
            return;
        }
        let order = Self::move_order(self.columns.len(), from, to);
        self.apply_order(&order);
    }

    /// Move a row from `from` to `to`. Both must be valid indices.
    pub fn move_row(&mut self, from: usize, to: usize) {
        if from == to || from >= self.rows.len() || to >= self.rows.len() {
            return;
        }
        self.structural_changes = true;
        self.undo_stack.push(UndoAction::MoveRow { from, to });
        self.redo_stack.clear();
        self.move_row_raw(from, to);
    }

    /// Move a column from `from` to `to`. Both must be valid indices.
    pub fn move_column(&mut self, from: usize, to: usize) {
        if from == to || from >= self.columns.len() || to >= self.columns.len() {
            return;
        }
        self.structural_changes = true;
        self.undo_stack.push(UndoAction::MoveColumn { from, to });
        self.redo_stack.clear();
        self.move_column_raw(from, to);
    }

    /// Reorder all columns according to a permutation.
    /// `order[new_pos] = old_pos` - i.e. the column that was at `old_pos` moves to `new_pos`.
    /// The `order` slice must be a valid permutation of `0..col_count`.
    pub fn reorder_columns(&mut self, order: &[usize]) {
        let n = self.columns.len();
        if order.len() != n {
            return;
        }
        self.structural_changes = true;
        self.undo_stack.push(UndoAction::ReorderColumns {
            order: order.to_vec(),
        });
        self.redo_stack.clear();

        self.apply_order(order);
    }

    /// Apply a column permutation without touching the undo/redo stacks.
    /// `order[new_pos] = old_pos`.
    fn apply_order(&mut self, order: &[usize]) {
        let n = self.columns.len();
        if order.len() != n {
            return;
        }

        self.col_tags_permute(order);

        // Reorder column metadata
        let old_cols = self.columns.clone();
        for (new_pos, &old_pos) in order.iter().enumerate() {
            self.columns[new_pos] = old_cols[old_pos].clone();
        }

        // Reorder each row's cell data. Indices are checked because a row can
        // be shorter than the column list (a ragged import); the old
        // `move_column` tolerated that and this is now its only path.
        for row in &mut self.rows {
            let old_row = row.clone();
            for (new_pos, &old_pos) in order.iter().enumerate() {
                if new_pos < row.len() && old_pos < old_row.len() {
                    row[new_pos] = old_row[old_pos].clone();
                }
            }
        }

        // Remap edits: build reverse mapping (old_pos -> new_pos)
        let mut old_to_new = vec![0usize; n];
        for (new_pos, &old_pos) in order.iter().enumerate() {
            old_to_new[old_pos] = new_pos;
        }
        let mut new_edits = HashMap::new();
        for (&(r, c), v) in &self.edits {
            if c < n {
                new_edits.insert((r, old_to_new[c]), v.clone());
            }
        }
        self.edits = new_edits;

        // Marks travel with their column. Insert and delete already shift
        // them; reordering used not to, so a marked cell kept the colour of
        // whatever column landed on its index.
        if !self.marks.is_empty() {
            let mut new_marks = HashMap::new();
            for (key, color) in std::mem::take(&mut self.marks) {
                let new_key = match key {
                    MarkKey::Column(c) if c < n => MarkKey::Column(old_to_new[c]),
                    MarkKey::Cell(r, c) if c < n => MarkKey::Cell(r, old_to_new[c]),
                    other => other,
                };
                new_marks.insert(new_key, color);
            }
            self.marks = new_marks;
        }
    }

    /// Apply a row permutation (`order[new_pos] = old_pos`) to everything
    /// keyed by row index: the cells, the DB row tags, the edit overlay and
    /// the marks.
    ///
    /// They are four views of the same row. Moving only `rows` is what made a
    /// sorted database table save every row's values onto a different row's
    /// primary key: the writers pair `rows[i]` with `db_meta.row_tags[i]`
    /// positionally.
    fn apply_row_order(&mut self, order: &[usize]) {
        let n = self.rows.len();
        if order.len() != n || order.iter().any(|&i| i >= n) {
            return;
        }
        let mut old_to_new = vec![0usize; n];
        for (new_pos, &old_pos) in order.iter().enumerate() {
            old_to_new[old_pos] = new_pos;
        }

        let mut old_rows = std::mem::take(&mut self.rows);
        self.rows = order
            .iter()
            .map(|&old| std::mem::take(&mut old_rows[old]))
            .collect();

        if let Some(tags) = self.row_tags_mut()
            && tags.len() == n
        {
            let old_tags = std::mem::take(tags);
            *tags = order.iter().map(|&old| old_tags[old]).collect();
        }

        if !self.edits.is_empty() {
            let mut new_edits = HashMap::new();
            for (&(r, c), v) in &self.edits {
                if r < n {
                    new_edits.insert((old_to_new[r], c), v.clone());
                }
            }
            self.edits = new_edits;
        }

        if !self.marks.is_empty() {
            let mut new_marks = HashMap::new();
            for (key, color) in std::mem::take(&mut self.marks) {
                let new_key = match key {
                    MarkKey::Row(r) if r < n => MarkKey::Row(old_to_new[r]),
                    MarkKey::Cell(r, c) if r < n => MarkKey::Cell(old_to_new[r], c),
                    other => other,
                };
                new_marks.insert(new_key, color);
            }
            self.marks = new_marks;
        }
        self.hidden_rows_after_reorder(&old_to_new);
    }

    /// Compute the inverse of a column permutation (`inv[order[i]] = i`).
    fn invert_order(order: &[usize]) -> Vec<usize> {
        let mut inv = vec![0usize; order.len()];
        for (new_pos, &old_pos) in order.iter().enumerate() {
            if old_pos < inv.len() {
                inv[old_pos] = new_pos;
            }
        }
        inv
    }

    /// Sort rows by several columns at once. `keys` lists `(col_idx, ascending)`
    /// in priority order: the first key is the primary sort, later keys break
    /// ties. Out-of-range columns and an empty key list are ignored. A single
    /// stable sort keeps the relative order of rows that are equal on every key.
    /// `text_order` decides how text compares; see [`TextOrder`].
    pub fn sort_rows_by_columns(&mut self, keys: &[(usize, bool)], text_order: TextOrder) {
        let keys: Vec<SortSpec> = keys.iter().map(|&(c, asc)| SortSpec::new(c, asc)).collect();
        self.sort_rows_by(&keys, text_order);
    }

    /// [`Self::sort_rows_by_columns`] where a key may carry its own order of
    /// values (see [`custom_order`]).
    pub fn sort_rows_by(&mut self, keys: &[SortSpec], text_order: TextOrder) {
        let valid: Vec<&SortSpec> = keys.iter().filter(|k| k.col < self.columns.len()).collect();
        if valid.is_empty() || self.rows.is_empty() {
            return;
        }
        // Merge pending edits so we sort on the actual visible values.
        self.apply_edits();
        self.structural_changes = true;

        // A decimal's cells can be text, and text order puts 10.00 before 9.00.
        let is_decimal: Vec<bool> = valid
            .iter()
            .map(|k| decimal::decimal_parts(&self.columns[k.col].data_type).is_some())
            .collect();
        let ranks: Vec<Option<Vec<Option<usize>>>> = valid
            .iter()
            .map(|k| (!k.order.is_empty()).then(|| custom_order::ranks(self, k.col, &k.order)))
            .collect();
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        order.sort_by(|&a, &b| {
            for ((k, &is_decimal), ranks) in valid.iter().zip(&is_decimal).zip(&ranks) {
                let listed = ranks
                    .as_ref()
                    .and_then(|r| custom_order::cmp_ranks(r[a], r[b], k.ascending));
                let cmp = listed.unwrap_or_else(|| {
                    let va = self.rows[a].get(k.col).unwrap_or(&CellValue::Null);
                    let vb = self.rows[b].get(k.col).unwrap_or(&CellValue::Null);
                    let cmp = is_decimal
                        .then(|| decimal::cmp_decimal(va, vb))
                        .flatten()
                        .unwrap_or_else(|| cmp_cell_values_in(va, vb, text_order));
                    if k.ascending { cmp } else { cmp.reverse() }
                });
                if cmp != std::cmp::Ordering::Equal {
                    return cmp;
                }
            }
            std::cmp::Ordering::Equal
        });
        self.record_row_order(&order);
        self.apply_row_order(&order);
    }

    /// Push the undo entry for a row permutation.
    ///
    /// Both sort entry points call this immediately before
    /// [`Self::apply_row_order`], which is deliberately silent so the undo and
    /// redo arms can reuse it without recording themselves. Without this a
    /// sort was simply not reversible: it permuted rows, tags, edits and marks
    /// correctly and recorded nothing, so an assistant batch containing one
    /// could not be undone even though every other op in it could.
    fn record_row_order(&mut self, order: &[usize]) {
        if order.len() != self.rows.len() {
            return;
        }
        self.undo_stack.push(UndoAction::ReorderRows {
            order: order.to_vec(),
        });
        self.redo_stack.clear();
    }

    /// Merge the edits into the rows like [`apply_edits`](Self::apply_edits),
    /// but hand the overlay back so a caller whose write can fail is able to
    /// put it back.
    ///
    /// `is_modified()` reads the overlay, so clearing it before the write
    /// means a failed save leaves the tab looking clean: the dirty marker
    /// disappears, closing it asks nothing, and the edits are gone. Restoring
    /// the returned map is a no-op for the displayed values (they are already
    /// in `rows`) and puts the tab back in its unsaved state.
    pub fn apply_edits_recoverable(&mut self) -> HashMap<(usize, usize), CellValue> {
        let overlay = self.edits.clone();
        self.apply_edits();
        overlay
    }

    /// Apply all edits to the underlying data (merges edits into rows).
    /// Call this before saving to produce a clean DataTable.
    ///
    /// A merged cell also **loses its spreadsheet formula**, permanently. The
    /// typed value has replaced the computed one, so a formula that would
    /// recompute over it is no longer true - and the save path applies edits
    /// before it calls the writer, so leaving the formula here would resurrect
    /// it at exactly the moment it matters.
    pub fn apply_edits(&mut self) {
        for (&(r, c), v) in &self.edits {
            if r < self.rows.len() && c < self.columns.len() {
                self.rows[r][c] = v.clone();
                self.formulas.remove(&(r, c));
            }
        }
        self.edits.clear();
    }

    /// Return a fresh `DataTable` containing the same columns but only the
    /// rows whose indices appear in `row_indices`, in the order given.
    ///
    /// Used by **Save As** when the user has an active row filter (text
    /// search and/or column filters): the on-disk file should reflect what
    /// is visible, not the full unfiltered table. Edits are applied as part
    /// of the clone so the writer sees committed values. The returned table
    /// has `db_meta: None` (rowids no longer line up) and inherits no marks /
    /// undo state (irrelevant to the writer).
    pub fn clone_with_rows(&self, row_indices: &[usize]) -> Self {
        let mut rows: Vec<Vec<CellValue>> = Vec::with_capacity(row_indices.len());
        for &src in row_indices {
            if src >= self.rows.len() {
                continue;
            }
            let mut row = self.rows[src].clone();
            // Apply pending edits inline (avoid mutating self).
            for (c, cell) in row.iter_mut().enumerate().take(self.columns.len()) {
                if let Some(v) = self.edits.get(&(src, c)) {
                    *cell = v.clone();
                }
            }
            rows.push(row);
        }
        Self {
            columns: self.columns.clone(),
            rows,
            source_path: self.source_path.clone(),
            format_name: self.format_name.clone(),
            source_charset: self.source_charset,
            structural_changes: true,
            ..Self::empty()
        }
    }

    /// Whether the table has been modified in any way since loading/saving.
    pub fn is_modified(&self) -> bool {
        !self.edits.is_empty() || self.structural_changes
    }

    /// Check if all values in a column can be converted to the target data type.
    /// Returns true if the conversion is safe (all non-null values are compatible).
    pub fn can_convert_column(&self, col_idx: usize, target_type: &str) -> bool {
        if col_idx >= self.columns.len() {
            return false;
        }
        for row_idx in 0..self.rows.len() {
            let val = self.get(row_idx, col_idx).unwrap_or(&CellValue::Null);
            if !can_convert_value(val, target_type) {
                return false;
            }
        }
        true
    }

    /// Convert all values in a column to a new data type.
    /// Returns true if conversion succeeded, false if validation failed.
    /// Pushes an undo action and converts both rows and pending edits.
    pub fn convert_column(&mut self, col_idx: usize, target_type: &str) -> bool {
        if col_idx >= self.columns.len() {
            return false;
        }
        let old_type = &self.columns[col_idx].data_type;
        if old_type == target_type {
            return true;
        }
        if !self.can_convert_column(col_idx, target_type) {
            return false;
        }
        // Save old values for undo
        let old_values: Vec<CellValue> = (0..self.rows.len())
            .map(|r| self.get(r, col_idx).cloned().unwrap_or(CellValue::Null))
            .collect();

        // Convert row values
        for row in &mut self.rows {
            if col_idx < row.len() {
                row[col_idx] = convert_value(&row[col_idx], target_type);
            }
        }
        // Convert pending edits for this column
        let edit_keys: Vec<(usize, usize)> = self
            .edits
            .keys()
            .filter(|(_, c)| *c == col_idx)
            .copied()
            .collect();
        for key in edit_keys {
            if let Some(val) = self.edits.get(&key) {
                let converted = convert_value(val, target_type);
                self.edits.insert(key, converted);
            }
        }

        let new_values: Vec<CellValue> = (0..self.rows.len())
            .map(|r| self.get(r, col_idx).cloned().unwrap_or(CellValue::Null))
            .collect();

        let old_type_str = self.columns[col_idx].data_type.clone();
        self.columns[col_idx].data_type = target_type.to_string();
        self.structural_changes = true;
        self.undo_stack.push(UndoAction::ConvertColumn {
            col_idx,
            old_type: old_type_str,
            new_type: target_type.to_string(),
            old_values,
            new_values,
        });
        self.redo_stack.clear();
        true
    }

    /// Evict the first `count` rows from the table, incrementing row_offset.
    /// Remaps edits: subtracts `count` from row indices, discards edits in evicted range.
    ///
    /// `db_meta` is pruned by the same count. Both halves of that matter:
    /// `build_write_back_plan` derives its DELETEs from baseline tags that are
    /// no longer in `row_tags`, so dropping the tags without also dropping
    /// their `original` entries would ask the server to delete every evicted
    /// row on the next Save.
    pub fn evict_front_rows(&mut self, count: usize) {
        let count = count.min(self.rows.len());
        if count == 0 {
            return;
        }
        self.hidden_rows_after_evict(count);
        self.rows.drain(..count);
        self.row_offset += count;
        if let Some(meta) = self.db_meta.as_mut() {
            let evicted = count.min(meta.row_tags.len());
            for tag in meta.row_tags.drain(..evicted).flatten() {
                meta.original.remove(&tag);
            }
        }
        let mut new_edits = HashMap::new();
        for (&(r, c), v) in &self.edits {
            if r >= count {
                new_edits.insert((r - count, c), v.clone());
            }
            // Edits in evicted range (r < count) are discarded
        }
        self.edits = new_edits;
        // Marks shift with their row, same as the edits above; marks on
        // evicted rows go with them.
        if !self.marks.is_empty() {
            let mut new_marks = HashMap::new();
            for (key, color) in std::mem::take(&mut self.marks) {
                match key {
                    MarkKey::Row(r) if r < count => continue,
                    MarkKey::Cell(r, _) if r < count => continue,
                    MarkKey::Row(r) => {
                        new_marks.insert(MarkKey::Row(r - count), color);
                    }
                    MarkKey::Cell(r, c) => {
                        new_marks.insert(MarkKey::Cell(r - count, c), color);
                    }
                    other => {
                        new_marks.insert(other, color);
                    }
                }
            }
            self.marks = new_marks;
        }
    }

    /// Adopt the row identity a writer just assigned, and take the current
    /// rows as the new baseline.
    ///
    /// After a diff-based save the file holds exactly these rows, so the rows
    /// the user added this session are no longer `None`: leaving them so made
    /// the next save INSERT them a second time. No-op for a table that carries
    /// no DB identity, or when the writer reported a different row count than
    /// the table has.
    pub fn retag_db_rows(&mut self, tags: Vec<Option<i64>>) {
        let Some(meta) = self.db_meta.as_mut() else {
            return;
        };
        if tags.len() != self.rows.len() {
            return;
        }
        meta.original = tags
            .iter()
            .zip(self.rows.iter())
            .filter_map(|(tag, row)| tag.map(|t| (t, row.clone())))
            .collect();
        meta.row_tags = tags;
        meta.original_columns = self.columns.iter().map(|c| c.name.clone()).collect();
    }

    /// Reset the modification tracking (call after saving).
    pub fn clear_modified(&mut self) {
        self.structural_changes = false;
        // edits are already cleared by apply_edits
    }

    /// Rename column `index` to `new`, recording an undoable action. No-op if
    /// the index is out of range or the name is unchanged. Marks the table as
    /// structurally changed (a schema change). Bulk callers wrap several of
    /// these with [`coalesce_undo_since`](Self::coalesce_undo_since).
    pub fn rename_column(&mut self, index: usize, new: String) {
        if index >= self.columns.len() || self.columns[index].name == new {
            return;
        }
        let old = self.columns[index].name.clone();
        self.undo_stack.push(UndoAction::RenameColumn {
            index,
            old,
            new: new.clone(),
        });
        self.redo_stack.clear();
        self.columns[index].name = new;
        self.structural_changes = true;
    }
}
