//! Where a table read from a worksheet sits on its sheet, so a save can write
//! only what changed back into the workbook (`formats::xlsx_patch` writes it).
//!
//! The row tags work like `DbRowMeta.row_tags`: one per table row, kept in
//! step by every structural edit, `None` for a row added in Octa. Columns get
//! the same, so moving a column changes nothing in the file. Positions are
//! 0-based sheet rows and columns.

use super::zone_save::zoned_text;
use super::{CellValue, DataTable, timestamp_timezone};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SheetOrigin {
    pub sheet: String,
    /// Sheet row holding the column names; `None` once they are no longer a
    /// row of the sheet (Edit > First row is data).
    pub header_row: Option<u32>,
    /// Sheet row of each table row, parallel to `DataTable.rows`.
    pub row_tags: Vec<Option<i64>>,
    /// Sheet column of each table column, parallel to `DataTable.columns`.
    pub col_tags: Vec<Option<u32>>,
    /// The values the sheet holds, by sheet row, in `base_cols` order. Taken
    /// after the load passes, so a trim or number promotion is not a change.
    pub original: HashMap<i64, Vec<CellValue>>,
    /// Sheet columns of `original`'s values, and their names then.
    pub base_cols: Vec<u32>,
    pub base_names: Vec<String>,
    /// Whether each of `base_cols` named a time zone then. A sheet holds one
    /// only as text, so such a column's values are kept as that text.
    pub base_zoned: Vec<bool>,
    /// Sheet cells that hold a formula, by row and column.
    pub formulas: HashSet<(i64, u32)>,
    /// Whether `original` was taken. The CLI and MCP never take it: they never
    /// write into a workbook, and it is a second copy of every value.
    pub has_baseline: bool,
}

impl SheetOrigin {
    /// A table read with its header cell at sheet position `header` and
    /// `rows` data rows and `cols` columns below and beside it, no gaps.
    pub fn at(sheet: &str, header: (usize, usize), rows: usize, cols: usize) -> Self {
        let (row, col) = header;
        Self {
            sheet: sheet.to_string(),
            header_row: Some(row as u32),
            row_tags: (0..rows).map(|i| Some((row + 1 + i) as i64)).collect(),
            col_tags: (0..cols).map(|j| Some((col + j) as u32)).collect(),
            ..Self::default()
        }
    }
}

impl DataTable {
    /// Insert column `idx`'s sheet column, `None` for a column added in Octa.
    pub(crate) fn col_tag_insert(&mut self, idx: usize, tag: Option<u32>) {
        if let Some(o) = self.sheet_origin.as_mut() {
            let idx = idx.min(o.col_tags.len());
            o.col_tags.insert(idx, tag);
        }
    }

    /// Remove column `idx`'s sheet column, handing it back for the undo.
    pub(crate) fn col_tag_remove(&mut self, idx: usize) -> Option<u32> {
        let o = self.sheet_origin.as_mut()?;
        (idx < o.col_tags.len())
            .then(|| o.col_tags.remove(idx))
            .flatten()
    }

    /// Reorder the sheet columns like the columns, `order[new] = old`.
    pub(crate) fn col_tags_permute(&mut self, order: &[usize]) {
        if let Some(o) = self.sheet_origin.as_mut()
            && o.col_tags.len() == order.len()
            && order.iter().all(|&i| i < order.len())
        {
            let old = std::mem::take(&mut o.col_tags);
            o.col_tags = order.iter().map(|&i| old[i]).collect();
        }
    }

    /// Take the values and names as they are now as what the sheet holds.
    /// Called after the load passes and after a save into the workbook; a
    /// cell differing from this baseline is a cell the next save writes.
    pub fn snapshot_sheet_origin(&mut self) {
        let Some(mut o) = self.sheet_origin.take() else {
            return;
        };
        let cols: Vec<(usize, u32)> = o
            .col_tags
            .iter()
            .enumerate()
            .filter_map(|(c, tag)| tag.map(|k| (c, k)))
            .collect();
        // Only the first time: `formulas` is keyed by the rows as they were read.
        if !o.has_baseline {
            let at = |(r, c): &(usize, usize)| {
                Some((o.row_tags.get(*r).copied()??, o.col_tags.get(*c).copied()??))
            };
            o.formulas = self.formulas.keys().filter_map(at).collect();
        }
        o.original.clear();
        for (r, tag) in o.row_tags.iter().enumerate() {
            if let Some(t) = tag {
                let values = cols.iter().map(|&(c, _)| sheet_value(self, r, c)).collect();
                o.original.insert(*t, values);
            }
        }
        o.base_cols = cols.iter().map(|&(_, k)| k).collect();
        o.base_names = cols
            .iter()
            .map(|&(c, _)| self.columns[c].name.clone())
            .collect();
        o.base_zoned = cols
            .iter()
            .map(|&(c, _)| timestamp_timezone(&self.columns[c].data_type).is_some())
            .collect();
        o.has_baseline = true;
        self.sheet_origin = Some(o);
    }

    /// Table rows `0..=last` became the column names (Use rows as header).
    /// `gone` are the sheet rows they had; the last holds the names when the
    /// names came from one row. Call after the rows were deleted, the columns
    /// renamed and retyped.
    pub(crate) fn sheet_header_moved(&mut self, gone: &[Option<i64>], one_row: bool) {
        let names: Vec<String> = self.columns.iter().map(|c| c.name.clone()).collect();
        let Some(o) = self.sheet_origin.as_mut() else {
            return;
        };
        for t in gone.iter().flatten() {
            o.original.remove(t);
        }
        o.header_row = if one_row {
            gone.last().copied().flatten().map(|t| t as u32)
        } else {
            None
        };
        for (c, tag) in o.col_tags.iter().enumerate() {
            if let Some(p) = o.base_cols.iter().position(|k| Some(*k) == *tag) {
                o.base_names[p] = names[c].clone();
            }
        }
    }

    /// The column names became table row 0 (First row is data): that row is
    /// the sheet's header row, and the sheet no longer holds the names.
    pub(crate) fn sheet_header_became_data(&mut self) {
        let Some(mut o) = self.sheet_origin.take() else {
            return;
        };
        if let Some(h) = o.header_row.take()
            && !o.row_tags.is_empty()
        {
            let h = i64::from(h);
            o.row_tags[0] = Some(h);
            let col_of = |k: &u32| o.col_tags.iter().position(|t| *t == Some(*k));
            let placed: Vec<Option<usize>> = o.base_cols.iter().map(col_of).collect();
            let row = placed
                .iter()
                .map(|c| {
                    c.and_then(|c| self.get(0, c).cloned())
                        .unwrap_or(CellValue::Null)
                })
                .collect();
            let names = placed
                .iter()
                .map(|c| c.map(|c| self.columns[c].name.clone()).unwrap_or_default())
                .collect();
            o.original.insert(h, row);
            o.base_names = names;
        }
        self.sheet_origin = Some(o);
    }
}

/// One cell a save writes.
#[derive(Debug, Clone, PartialEq)]
pub struct CellPatch {
    pub row: u32,
    pub col: u32,
    pub value: CellValue,
    /// Copy the style of this cell (a new row takes the row above's), else the
    /// cell keeps its own.
    pub style_from: Option<(u32, u32)>,
    /// The table held a date, time or duration here before (for a new row, in
    /// the row above). Where the sheet's cell is text all the same, Octa read
    /// that text as a date on opening, so the new one is written as text too.
    pub was_temporal: bool,
    /// The cell belongs to a row or column Octa adds, so it must not land on a
    /// cell the sheet already fills.
    pub must_be_empty: bool,
}

/// Everything one save writes into one sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetPatch {
    pub sheet: String,
    /// Sorted by row, then column.
    pub cells: Vec<CellPatch>,
    /// Rows added in Octa: table row index and the sheet row it goes to.
    pub appended: Vec<(usize, i64)>,
    /// Columns added in Octa: table column index and the sheet column it goes to.
    pub added_cols: Vec<(usize, u32)>,
}

/// A change the cells of the sheet cannot carry. A save asks before it writes.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeChange {
    RowsDeleted(usize),
    /// Rows added between rows of the sheet (not after sorting).
    RowsInserted(usize),
    /// Columns added between columns of the sheet, not after the last one.
    ColumnsAdded(Vec<String>),
    ColumnsRemoved(Vec<String>),
    /// A column was renamed but the names are no longer a row of the sheet.
    NamesNotInFile,
    /// Rows that became the column names are table rows again (the choice
    /// of header rows was undone).
    HeaderChanged,
    /// The values as read were never kept, so nothing tells what changed.
    NoBaseline,
}

/// Whether a cell still says what the sheet says, held as the same kind of
/// value. `5.6` as text turned into the number 5.6 is a change: in the sheet
/// it was text Excel cannot sum. 5 and 5.0 are one number to Excel.
fn same(now: &CellValue, was: &CellValue) -> bool {
    match (now, was) {
        (CellValue::Int(i), CellValue::Float(f)) | (CellValue::Float(f), CellValue::Int(i)) => {
            *i as f64 == *f
        }
        _ => {
            now == was
                || (std::mem::discriminant(now) == std::mem::discriminant(was)
                    && now.to_string() == was.to_string())
        }
    }
}

/// What the sheet holds for a cell: the value, but a date and time of a column
/// with a time zone as text naming it, since a sheet has no other way.
fn sheet_value(table: &DataTable, row: usize, col: usize) -> CellValue {
    let Some(value) = table.get(row, col) else {
        return CellValue::Null;
    };
    zoned_text(value, &table.columns[col].data_type).unwrap_or_else(|| value.clone())
}

/// The columns whose time zone a save has to settle: those that name one and
/// were given it in Octa or hold changed values. An untouched one stays the
/// text with the zone the sheet has.
pub fn zones_to_settle(table: &DataTable) -> Vec<usize> {
    let zoned = super::zone_save::zoned_columns(&table.columns);
    let Some(o) = table.sheet_origin.as_ref().filter(|o| o.has_baseline) else {
        return zoned;
    };
    let untouched = |c: usize| {
        let Some(p) = o.col_tags[c].and_then(|k| o.base_cols.iter().position(|b| *b == k)) else {
            return false;
        };
        o.base_zoned[p]
            && o.row_tags.iter().enumerate().all(|(r, tag)| {
                tag.and_then(|t| o.original.get(&t))
                    .is_some_and(|base| same(&sheet_value(table, r, c), &base[p]))
            })
    };
    zoned.into_iter().filter(|&c| !untouched(c)).collect()
}

fn is_temporal(v: &CellValue) -> bool {
    matches!(
        v,
        CellValue::Date(_) | CellValue::DateTime(_) | CellValue::Time(_) | CellValue::Duration(_)
    )
}

/// What saving `table` into its sheet writes, or why it cannot. `None` when
/// the table was not read from a sheet.
pub fn plan(table: &DataTable) -> Option<Result<SheetPatch, Vec<ShapeChange>>> {
    let o = table.sheet_origin.as_ref()?;
    if !o.has_baseline {
        return Some(Err(vec![ShapeChange::NoBaseline]));
    }
    let mut changes = Vec::new();

    // Columns added after the last one go beside the table, as new rows go
    // below it. In between there is no room without moving the sheet's own.
    let first_new = o
        .col_tags
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |i| i + 1);
    let beside = o.base_cols.iter().max().map(|k| k + 1);
    let added_cols: Vec<(usize, u32)> = match beside {
        Some(k) => (first_new..o.col_tags.len()).zip(k..).collect(),
        None => Vec::new(),
    };
    let stuck: Vec<String> = o
        .col_tags
        .iter()
        .zip(&table.columns)
        .enumerate()
        .filter(|(c, (tag, _))| tag.is_none() && (beside.is_none() || *c < first_new))
        .map(|(_, (_, c))| c.name.clone())
        .collect();
    if !stuck.is_empty() {
        changes.push(ShapeChange::ColumnsAdded(stuck));
    }
    let now: HashSet<u32> = o.col_tags.iter().flatten().copied().collect();
    let removed: Vec<String> = o
        .base_cols
        .iter()
        .zip(&o.base_names)
        .filter(|(k, _)| !now.contains(k))
        .map(|(_, n)| n.clone())
        .collect();
    if !removed.is_empty() {
        changes.push(ShapeChange::ColumnsRemoved(removed));
    }

    let present: HashSet<i64> = o.row_tags.iter().flatten().copied().collect();
    let deleted = o.original.keys().filter(|t| !present.contains(t)).count();
    if deleted > 0 {
        changes.push(ShapeChange::RowsDeleted(deleted));
    }
    let tagged: Vec<(usize, i64)> = o
        .row_tags
        .iter()
        .enumerate()
        .filter_map(|(i, t)| t.map(|t| (i, t)))
        .collect();
    // While the rows are still in sheet order a new row's place means
    // something; once they were sorted it says nothing, and it goes to the end.
    let in_sheet_order = tagged.windows(2).all(|w| w[0].1 < w[1].1);
    if in_sheet_order && let Some(&(last_idx, _)) = tagged.last() {
        let inside = o.row_tags[..last_idx]
            .iter()
            .filter(|t| t.is_none())
            .count();
        if inside > 0 {
            changes.push(ShapeChange::RowsInserted(inside));
        }
    }
    // A sheet row the baseline does not hold is back in the table: the choice
    // of header rows was undone.
    if tagged.iter().any(|(_, t)| !o.original.contains_key(t)) {
        changes.push(ShapeChange::HeaderChanged);
    }

    let pos: HashMap<u32, usize> = o
        .base_cols
        .iter()
        .enumerate()
        .map(|(i, k)| (*k, i))
        .collect();
    let renamed: Vec<(u32, String)> = o
        .col_tags
        .iter()
        .zip(&table.columns)
        .filter_map(|(tag, c)| {
            let k = (*tag)?;
            let p = *pos.get(&k)?;
            (o.base_names[p] != c.name).then(|| (k, c.name.clone()))
        })
        .collect();
    if o.header_row.is_none() && !(renamed.is_empty() && added_cols.is_empty()) {
        changes.push(ShapeChange::NamesNotInFile);
    }
    if !changes.is_empty() {
        return Some(Err(changes));
    }

    let mut cells = Vec::new();
    if let Some(h) = o.header_row {
        for (k, name) in renamed {
            cells.push(CellPatch {
                row: h,
                col: k,
                value: CellValue::String(name),
                style_from: None,
                was_temporal: false,
                must_be_empty: false,
            });
        }
        // A new name looks like its neighbours.
        for &(c, k) in &added_cols {
            cells.push(CellPatch {
                row: h,
                col: k,
                value: CellValue::String(table.columns[c].name.clone()),
                style_from: o.base_cols.iter().max().map(|last| (h, *last)),
                was_temporal: false,
                must_be_empty: true,
            });
        }
    }
    let table_cols: Vec<(usize, u32, usize)> = o
        .col_tags
        .iter()
        .enumerate()
        .filter_map(|(c, tag)| {
            let k = (*tag)?;
            Some((c, k, *pos.get(&k)?))
        })
        .collect();
    for &(r, t) in &tagged {
        let Some(base) = o.original.get(&t) else {
            continue;
        };
        for &(c, k, p) in &table_cols {
            let now = sheet_value(table, r, c);
            // A formula whose result only got another type stays a formula.
            let retyped_formula =
                o.formulas.contains(&(t, k)) && now.to_string() == base[p].to_string();
            if !same(&now, &base[p]) && !retyped_formula {
                cells.push(CellPatch {
                    row: t as u32,
                    col: k,
                    was_temporal: is_temporal(&base[p]),
                    value: now,
                    style_from: None,
                    must_be_empty: false,
                });
            }
        }
        cells.extend(added_cells(table, &added_cols, r, t as u32));
    }

    // New rows go below the last row the table had, styled like it.
    let last_data = o.original.keys().copied().max();
    let mut next = last_data
        .or(o.header_row.map(i64::from))
        .map_or(0, |l| l + 1);
    let mut appended = Vec::new();
    for (r, tag) in o.row_tags.iter().enumerate() {
        if tag.is_some() {
            continue;
        }
        for &(c, k, p) in &table_cols {
            let now = sheet_value(table, r, c);
            if now == CellValue::Null {
                continue;
            }
            let above = last_data.and_then(|l| o.original.get(&l)).map(|b| &b[p]);
            cells.push(CellPatch {
                row: next as u32,
                col: k,
                was_temporal: above.is_some_and(is_temporal),
                value: now,
                style_from: last_data.map(|l| (l as u32, k)),
                must_be_empty: true,
            });
        }
        cells.extend(added_cells(table, &added_cols, r, next as u32));
        appended.push((r, next));
        next += 1;
    }
    cells.sort_by_key(|c| (c.row, c.col));
    Some(Ok(SheetPatch {
        sheet: o.sheet.clone(),
        cells,
        appended,
        added_cols,
    }))
}

/// Table row `r`'s cells in the columns added in Octa, for sheet row `row`.
/// Empty ones are in, so a value already standing there stops the save.
fn added_cells<'a>(
    table: &'a DataTable,
    added: &'a [(usize, u32)],
    r: usize,
    row: u32,
) -> impl Iterator<Item = CellPatch> + 'a {
    added.iter().map(move |&(c, k)| CellPatch {
        row,
        col: k,
        value: sheet_value(table, r, c),
        style_from: None,
        was_temporal: false,
        must_be_empty: true,
    })
}

/// After `patch` was written: the new rows and columns have their place on the
/// sheet now, and the table as it is becomes the baseline. Call after `apply_edits`.
pub fn commit(table: &mut DataTable, patch: &SheetPatch) {
    if let Some(o) = table.sheet_origin.as_mut() {
        for cell in &patch.cells {
            o.formulas.remove(&(i64::from(cell.row), cell.col));
        }
        for &(r, t) in &patch.appended {
            if let Some(slot) = o.row_tags.get_mut(r) {
                *slot = Some(t);
            }
        }
        for &(c, k) in &patch.added_cols {
            if let Some(slot) = o.col_tags.get_mut(c) {
                *slot = Some(k);
            }
        }
    }
    table.snapshot_sheet_origin();
}

/// After the whole-workbook writer wrote `table` to `path`: an `.xlsx` is one
/// sheet `Sheet1` with the names in row 1 from column A, so the next Save
/// writes into it. Any other file has no sheet.
pub fn rebase_after_whole_write(table: &mut DataTable, path: &std::path::Path) {
    let xlsx = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
    table.sheet_origin =
        xlsx.then(|| SheetOrigin::at("Sheet1", (0, 0), table.row_count(), table.col_count()));
    table.snapshot_sheet_origin();
    table.forget_deleted_places();
}

#[cfg(test)]
#[path = "sheet_origin_tests.rs"]
mod tests;
