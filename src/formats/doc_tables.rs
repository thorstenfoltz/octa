//! Tables pulled out of word-processor documents (Word `.docx`, Writer
//! `.odt`): the grid both readers fill, and what turns it into tables.
//! Cells are typed like a CSV column (`csv_reader::type_text_columns`).

use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::TableInfo;
use anyhow::{Context, Result};
use std::io::Read;
use std::path::Path;

/// One table as found in the document.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DocTable {
    pub(crate) caption: Option<String>,
    /// Leading rows marked as header rows (0 = use the first row).
    pub(crate) header_rows: usize,
    pub(crate) rows: Vec<Vec<String>>,
    /// Some cell holds text of its own, not only another table. A table
    /// without is a wrapper and is dropped.
    pub(crate) has_own_text: bool,
}

/// Builds a rectangular grid from cells with spans. A position covered by a
/// span holds the spanning cell's value.
#[derive(Debug, Default)]
pub(crate) struct GridBuilder {
    rows: Vec<Vec<Option<String>>>,
    /// The row being filled; `None` before the first `new_row`.
    row: Option<usize>,
    col: usize,
}

impl GridBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn new_row(&mut self) {
        let r = self.row.map_or(0, |r| r + 1);
        while self.rows.len() <= r {
            self.rows.push(Vec::new());
        }
        self.row = Some(r);
        self.col = 0;
    }

    /// Forget the current row (a deleted row in tracked changes). Values a
    /// row span carried into later rows stay.
    pub(crate) fn drop_row(&mut self) {
        if let Some(r) = self.row {
            self.rows.remove(r);
            self.row = r.checked_sub(1);
        }
    }

    fn slot(&mut self, r: usize, c: usize) -> &mut Option<String> {
        while self.rows.len() <= r {
            self.rows.push(Vec::new());
        }
        let row = &mut self.rows[r];
        if row.len() <= c {
            row.resize(c + 1, None);
        }
        &mut row[c]
    }

    /// The next position of the current row no row span has filled.
    fn skip_covered(&mut self) {
        let Some(r) = self.row else { return };
        while self.rows[r].get(self.col).is_some_and(Option::is_some) {
            self.col += 1;
        }
    }

    /// A cell at the next free position, spanning `col_span` x `row_span`.
    pub(crate) fn place(&mut self, text: String, col_span: usize, row_span: usize) {
        let Some(r) = self.row else { return };
        self.skip_covered();
        for dr in 0..row_span.max(1) {
            for dc in 0..col_span.max(1) {
                *self.slot(r + dr, self.col + dc) = Some(text.clone());
            }
        }
        self.col += col_span.max(1);
    }

    /// A Word cell continuing a vertical merge: the values above, again.
    pub(crate) fn continue_above(&mut self, col_span: usize) {
        let Some(r) = self.row else { return };
        self.skip_covered();
        for dc in 0..col_span.max(1) {
            let c = self.col + dc;
            let above = r
                .checked_sub(1)
                .and_then(|a| self.rows[a].get(c).cloned().flatten())
                .unwrap_or_default();
            *self.slot(r, c) = Some(above);
        }
        self.col += col_span.max(1);
    }

    /// The grid, every row as wide as the widest, gaps empty.
    pub(crate) fn finish(self) -> Vec<Vec<String>> {
        let width = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        self.rows
            .into_iter()
            .filter(|r| !r.is_empty())
            .map(|r| {
                let mut out: Vec<String> = r.into_iter().map(Option::unwrap_or_default).collect();
                out.resize(width, String::new());
                out
            })
            .collect()
    }
}

/// Tables worth listing: not a pure wrapper, not empty.
pub(crate) fn keep_real(tables: Vec<DocTable>) -> Vec<DocTable> {
    tables
        .into_iter()
        .filter(|t| t.has_own_text && !t.rows.is_empty())
        .collect()
}

/// The caption, cut to tab-title length, else `Table N`; a repeated name
/// gets ` (2)`, ` (3)`. The name is also what `pick` is handed back.
pub(crate) fn table_names(tables: &[DocTable]) -> Vec<String> {
    let mut used: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    tables
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let base = match t
                .caption
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
            {
                Some(c) => crate::formats::html_reader::shorten(c),
                None => format!("Table {}", i + 1),
            };
            let seen = used.entry(base.clone()).or_insert(0);
            *seen += 1;
            if *seen == 1 {
                base
            } else {
                format!("{base} ({seen})")
            }
        })
        .collect()
}

/// Header rows joined per column (a value repeated by a merge counts once),
/// `Column N` for an empty name, ` (2)` for a repeated one; then the rows.
pub(crate) fn to_data_table(t: &DocTable, format_name: &str) -> DataTable {
    let head = t.header_rows.max(1).min(t.rows.len());
    let width = t.rows.first().map_or(0, Vec::len);
    let mut used: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let columns: Vec<ColumnInfo> = (0..width)
        .map(|c| {
            let mut parts: Vec<&str> = Vec::new();
            for row in &t.rows[..head] {
                let p = row[c].trim();
                if !p.is_empty() && parts.last() != Some(&p) {
                    parts.push(p);
                }
            }
            let base = if parts.is_empty() {
                format!("Column {}", c + 1)
            } else {
                parts.join(" ")
            };
            let seen = used.entry(base.clone()).or_insert(0);
            *seen += 1;
            let name = if *seen == 1 {
                base
            } else {
                format!("{base} ({seen})")
            };
            ColumnInfo {
                name,
                data_type: "Utf8".to_string(),
            }
        })
        .collect();
    let rows: Vec<Vec<CellValue>> = t.rows[head..]
        .iter()
        .take(crate::formats::initial_load_rows())
        .map(|r| {
            r.iter()
                .map(|v| match v.as_str() {
                    "" => CellValue::Null,
                    v => CellValue::String(v.to_string()),
                })
                .collect()
        })
        .collect();
    let mut table = DataTable {
        columns,
        rows,
        format_name: Some(format_name.to_string()),
        ..DataTable::empty()
    };
    crate::formats::csv_reader::type_text_columns(&mut table);
    table
}

/// One entry of a zip (a `.docx` or `.odt`) as text, no larger than the
/// decompression limit.
pub(crate) fn read_zip_text(path: &Path, entry: &str) -> Result<String> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file)).with_context(|| {
        format!(
            "{} is not a Word or Writer file (no zip inside)",
            path.display()
        )
    })?;
    let cap = crate::formats::compression::max_decompressed();
    let mut bytes = Vec::new();
    archive
        .by_name(entry)
        .with_context(|| format!("{} has no {entry}", path.display()))?
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("unpacking {entry}"))?;
    anyhow::ensure!(
        bytes.len() as u64 <= cap,
        "{entry} unpacks to more than the decompression limit of {cap} bytes"
    );
    String::from_utf8(bytes).with_context(|| format!("{entry} is not UTF-8 text"))
}

/// The picker's list: names, columns and row counts.
pub(crate) fn infos(tables: &[DocTable]) -> Vec<TableInfo> {
    tables
        .iter()
        .zip(table_names(tables))
        .map(|(t, name)| {
            let dt = to_data_table(t, "");
            let row_count = Some(dt.row_count());
            TableInfo {
                name,
                schema: None,
                columns: dt.columns,
                row_count,
            }
        })
        .collect()
}

/// The table called `name`.
pub(crate) fn pick(
    tables: &[DocTable],
    name: &str,
    path: &Path,
    format_name: &str,
) -> Result<DataTable> {
    match table_names(tables).iter().position(|n| n == name) {
        Some(i) => Ok(to_data_table(&tables[i], format_name)),
        None => anyhow::bail!("{} has no table called '{name}'", path.display()),
    }
}

#[cfg(test)]
#[path = "doc_tables_tests.rs"]
mod tests;
