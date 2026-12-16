//! A native Excel pivot table over the data sheet of a workbook.
//!
//! Octa's own Pivot computes the numbers. This writes the *pivot*: Excel
//! builds it from the data sheet when the file opens, so the recipient can
//! drag fields around like in any pivot they made themselves. The field
//! layout is the one the Pivot dialog shows: the grouping columns become row
//! fields, the column whose values spread out becomes the column field, and
//! the value column with its aggregate becomes the value field.
//!
//! rust_xlsxwriter stores no pivot results in the file (no cache records,
//! `refreshOnLoad`). Excel fills them in on open; LibreOffice set not to
//! refresh, file previewers and Octa's own reader show an empty pivot. The
//! data sheet therefore comes first, so a reader of the first sheet gets the
//! rows, and the pivot sheet is marked active, so Excel opens on it.

use anyhow::{Result, bail};
use rust_xlsxwriter::{PivotTable, PivotTableFunction, PivotTableValueField, Workbook};

use crate::data::DataTable;
use crate::data::pivot::PivotAgg;

/// Name of the worksheet that holds the pivot table.
pub const PIVOT_SHEET: &str = "Pivot";

/// Excel's last row is 1,048,576, and the data sheet spends one on the header.
pub const MAX_DATA_ROWS: usize = 1_048_575;

/// What the pivot shows, by column name: the same three answers the Pivot
/// dialog and the MCP `pivot` tool take.
#[derive(Debug, Clone, PartialEq)]
pub struct ExcelPivot {
    /// The column whose values become the pivot's columns.
    pub on: String,
    /// The column that is aggregated.
    pub value: String,
    pub agg: PivotAgg,
    /// Row fields. Empty means every column except `on` and `value`, which is
    /// how DuckDB's PIVOT groups when no GROUP BY is given.
    pub group: Vec<String>,
}

impl ExcelPivot {
    /// The row fields for a table with these column names.
    pub fn row_fields(&self, columns: &[String]) -> Vec<String> {
        if !self.group.is_empty() {
            return self.group.clone();
        }
        columns
            .iter()
            .filter(|c| **c != self.on && **c != self.value)
            .cloned()
            .collect()
    }

    /// [`Self::problem`] in English, as an error: the CLI, MCP and the writer.
    pub fn check(&self, table: &DataTable) -> Result<()> {
        match self.problem(table, crate::i18n::t_english) {
            Some(why) => bail!(why),
            None => Ok(()),
        }
    }

    /// Say, in words, what Excel would refuse or what would come out wrong:
    /// a column that is not in the table, a pivot with nothing to spread or
    /// aggregate, more rows than a sheet holds, and header names Excel cannot
    /// tell apart (a pivot field is found by its header, ignoring case).
    /// `tr` picks the language: `i18n::t` for the window, so the Pivot dialog
    /// can grey its button with the reason before any file is picked.
    pub fn problem(&self, table: &DataTable, tr: fn(&str) -> String) -> Option<String> {
        let names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
        let missing: Vec<&str> = std::iter::once(&self.on)
            .chain(std::iter::once(&self.value))
            .chain(self.group.iter())
            .filter(|c| !names.contains(c))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            return Some(tr("dialog.pv_excel_missing").replace("{names}", &missing.join(", ")));
        }
        if self.on == self.value {
            return Some(tr("dialog.pv_excel_same"));
        }
        if self.group.contains(&self.on) || self.group.contains(&self.value) {
            return Some(tr("dialog.pv_excel_group_reused"));
        }
        if table.row_count() == 0 {
            return Some(tr("dialog.pv_excel_no_rows"));
        }
        if table.row_count() > MAX_DATA_ROWS {
            return Some(
                tr("dialog.pv_excel_too_many")
                    .replace("{max}", &MAX_DATA_ROWS.to_string())
                    .replace("{rows}", &table.row_count().to_string()),
            );
        }
        let mut seen: Vec<(String, &str)> = Vec::new();
        for name in &names {
            if name.trim().is_empty() {
                return Some(tr("dialog.pv_excel_unnamed"));
            }
            let folded = name.to_lowercase();
            if let Some((_, first)) = seen.iter().find(|(f, _)| *f == folded) {
                return Some(
                    tr("dialog.pv_excel_same_name")
                        .replace("{first}", first)
                        .replace("{name}", name),
                );
            }
            seen.push((folded, name));
        }
        None
    }
}

/// Excel's name for each of Octa's aggregates. Exhaustive on purpose: a new
/// `PivotAgg` must decide its Excel function here.
fn function(agg: PivotAgg) -> PivotTableFunction {
    match agg {
        PivotAgg::Sum => PivotTableFunction::Sum,
        PivotAgg::Count => PivotTableFunction::Count,
        PivotAgg::Avg => PivotTableFunction::Average,
        PivotAgg::Min => PivotTableFunction::Min,
        PivotAgg::Max => PivotTableFunction::Max,
    }
}

/// Add a sheet named [`PIVOT_SHEET`] (numbered when a data sheet already has
/// that name) holding the pivot over `data_sheet`, which must already hold
/// `table` with its header in row 1. `taken` holds the sheet names in use.
pub(crate) fn add_pivot(
    workbook: &mut Workbook,
    data_sheet: &str,
    taken: &mut Vec<String>,
    table: &DataTable,
    pivot: &ExcelPivot,
) -> Result<()> {
    pivot.check(table)?;
    let names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
    let last_row = table.row_count() as u32;
    let last_col = (names.len() - 1) as u16;
    // The field names are always given: a data sheet past 500,000 rows is
    // written in constant-memory mode, whose header the pivot cannot read back.
    let mut excel = PivotTable::new()
        .set_data_source((data_sheet, 0, 0, last_row, last_col))
        .set_field_names(&names);
    for field in pivot.row_fields(&names) {
        excel = excel.add_row_field(&field);
    }
    excel = excel.add_column_field(&pivot.on).add_value_field(
        &PivotTableValueField::new(&pivot.value).set_function(function(pivot.agg)),
    );
    let name = crate::formats::xlsx_style::sanitize_sheet_name(PIVOT_SHEET, taken);
    let sheet = workbook.add_worksheet();
    sheet.set_name(&name)?;
    sheet.add_pivot_table(0, 0, &excel)?;
    sheet.set_active(true);
    Ok(())
}

#[cfg(test)]
#[path = "xlsx_pivot_tests.rs"]
mod tests;
