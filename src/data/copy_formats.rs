//! The selection as clipboard text: tab-separated for a plain copy (and back,
//! for a paste), JSON or SQL `INSERT` statements for **Copy as**. Pure: the
//! app resolves the selection into a [`Block`] with the rule every copy
//! shares, then puts the text on the clipboard. The Markdown table also
//! serves the Markdown writer; the IN list keeps its own builder
//! (`data::in_list`). No HTML: egui can put only text on the clipboard.

use std::collections::HashSet;

use super::times::{DurationStyle, format_duration, format_time};
use super::{CellValue, DataTable};

/// The Copy as submenu's entries, shared by the Edit menu, both cell menus
/// and the shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyAs {
    Markdown,
    InList,
    Json,
    Insert,
}

impl CopyAs {
    pub const ALL: [CopyAs; 4] = [
        CopyAs::Markdown,
        CopyAs::InList,
        CopyAs::Json,
        CopyAs::Insert,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            CopyAs::Markdown => "copy_as.markdown",
            CopyAs::InList => "copy_as.in_list",
            CopyAs::Json => "copy_as.json",
            CopyAs::Insert => "copy_as.insert",
        }
    }

    pub fn hint_key(self) -> &'static str {
        match self {
            CopyAs::Markdown => "copy_as.markdown_hint",
            CopyAs::InList => "copy_as.in_list_hint",
            CopyAs::Json => "copy_as.json_hint",
            CopyAs::Insert => "copy_as.insert_hint",
        }
    }
}

/// These columns of these rows. `only`, when set, is a disjoint cell
/// selection: a cell outside it counts as empty.
pub struct Block<'a> {
    pub table: &'a DataTable,
    pub cols: Vec<usize>,
    pub rows: Vec<usize>,
    pub only: Option<&'a HashSet<(usize, usize)>>,
}

static NULL: CellValue = CellValue::Null;

impl Block<'_> {
    fn cell(&self, r: usize, c: usize) -> &CellValue {
        if self.only.is_some_and(|s| !s.contains(&(r, c))) {
            return &NULL;
        }
        self.table.get(r, c).unwrap_or(&NULL)
    }

    /// The column names, a repeat numbered `name_2` so every key is unique.
    /// Only the output is renamed, never the table.
    fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(self.cols.len());
        for &c in &self.cols {
            let base = self.table.columns.get(c).map_or("", |ci| ci.name.as_str());
            let name = super::unique_name(base, |n| out.iter().any(|o| o == n));
            out.push(name);
        }
        out
    }
}

/// The block as tab-separated text, the way a spreadsheet copies it: a tab
/// between cells, a line break between rows, cells a paste would misread in
/// quotes ([`tsv_field`]).
pub fn to_tsv(b: &Block) -> String {
    let lone = b.rows.len() == 1 && b.cols.len() == 1;
    let lines: Vec<String> = b
        .rows
        .iter()
        .map(|&r| {
            let cells: Vec<String> = b
                .cols
                .iter()
                .map(|&c| tsv_field(&b.cell(r, c).to_string(), lone).into_owned())
                .collect();
            cells.join("\t")
        })
        .collect();
    lines.join("\n")
}

/// One cell of copied text, quoted (with `"` doubled) when [`parse_tsv`] would
/// otherwise misread it: it holds a tab or a line break, or it starts with a
/// quote and is not `lone`, the only cell copied, which pastes as written.
/// Every copy of tab-separated text goes through here, so whatever Octa
/// copies pastes back into the cells it came from.
pub fn tsv_field(text: &str, lone: bool) -> std::borrow::Cow<'_, str> {
    if text.contains(['\t', '\n', '\r']) || (!lone && text.starts_with('"')) {
        format!("\"{}\"", text.replace('"', "\"\"")).into()
    } else {
        text.into()
    }
}

/// Clipboard text as rows of cells: a tab between cells, a line break (`\n`
/// or `\r\n`) between rows, a closing line break ignored. A cell starting
/// with `"` is read as quoted, the way a spreadsheet writes one holding a tab
/// or line break (`""` inside is one quote); quotes that do not close right
/// before a tab, a line break or the end are plain text. Text with no tab or
/// line break is one cell exactly as written.
pub fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let text = text
        .strip_suffix('\n')
        .map_or(text, |t| t.strip_suffix('\r').unwrap_or(t));
    if text.is_empty() {
        return Vec::new();
    }
    if !text.contains(['\t', '\n', '\r']) {
        return vec![vec![text.to_string()]];
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut rest = text;
    loop {
        let (cell, after) = take_cell(rest);
        row.push(cell);
        if let Some(next) = after.strip_prefix('\t') {
            rest = next;
        } else if let Some(next) = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
        {
            rows.push(std::mem::take(&mut row));
            rest = next;
        } else {
            rows.push(row);
            return rows;
        }
    }
}

/// The cell at the start of `s` and what follows it: a tab, a line break or
/// nothing.
fn take_cell(s: &str) -> (String, &str) {
    if let Some(quoted) = quoted_cell(s) {
        return quoted;
    }
    let end = s.find(['\t', '\n']).unwrap_or(s.len());
    let cell = &s[..end];
    let cell = if s[end..].starts_with('\n') {
        cell.strip_suffix('\r').unwrap_or(cell)
    } else {
        cell
    };
    (cell.to_string(), &s[end..])
}

/// A cell in quotes: its text, `""` read as one quote, and what follows the
/// closing quote. `None` when it is no quoted cell after all.
fn quoted_cell(s: &str) -> Option<(String, &str)> {
    let mut rest = s.strip_prefix('"')?;
    let mut cell = String::new();
    loop {
        let at = rest.find('"')?;
        cell.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(more) = rest.strip_prefix('"') {
            cell.push('"');
            rest = more;
            continue;
        }
        let closes = rest.is_empty() || rest.starts_with(['\t', '\n']) || rest.starts_with("\r\n");
        return closes.then_some((cell, rest));
    }
}

fn json_value(v: &CellValue) -> serde_json::Value {
    use serde_json::Value;
    match v {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Bool(*b),
        CellValue::Int(i) => Value::from(*i),
        CellValue::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        CellValue::Time(ns) => Value::String(format_time(*ns)),
        CellValue::Duration(ns) => Value::String(format_duration(*ns, DurationStyle::Iso)),
        // Already JSON (a struct or list column): kept as structure, not as
        // a string holding JSON.
        CellValue::Nested(s) => {
            serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone()))
        }
        other => Value::String(other.to_string()),
    }
}

/// An array of objects keyed by column name, two-space indent.
pub fn to_json(b: &Block) -> String {
    let names = b.names();
    let rows: Vec<serde_json::Value> = b
        .rows
        .iter()
        .map(|&r| {
            let mut obj = serde_json::Map::new();
            for (name, &c) in names.iter().zip(&b.cols) {
                obj.insert(name.clone(), json_value(b.cell(r, c)));
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::Value::Array(rows)).unwrap_or_default()
}

/// A GitHub-flavoured Markdown table with a heading row, the names as the
/// table has them. Shared by Copy as and the Markdown writer.
pub fn to_markdown(b: &Block) -> String {
    let line = |cells: Vec<String>| format!("| {} |\n", cells.join(" | "));
    let names = b
        .cols
        .iter()
        .map(|&c| md_escape(b.table.columns.get(c).map_or("", |ci| ci.name.as_str())))
        .collect();
    let mut out = line(names);
    out.push('|');
    out.push_str(&" --- |".repeat(b.cols.len()));
    out.push('\n');
    for &r in &b.rows {
        out.push_str(&line(
            b.cols
                .iter()
                .map(|&c| md_escape(&b.cell(r, c).to_string()))
                .collect(),
        ));
    }
    out
}

/// A cell value inside a Markdown table cell: a pipe would end the cell and
/// a line break the row.
fn md_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\r', "")
        .replace('\n', "<br>")
}

fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn sql_value(v: &CellValue, data_type: &str) -> String {
    match v {
        // A decimal column's digits go in bare, every digit.
        CellValue::String(s)
            if crate::data::decimal::decimal_parts(data_type).is_some()
                && crate::data::decimal::Exact::parse(s).is_some() =>
        {
            s.clone()
        }
        CellValue::Null => "NULL".into(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Float(f) if f.is_finite() => f.to_string(),
        CellValue::Float(_) => "NULL".into(),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        CellValue::Duration(ns) => quote(&format_duration(*ns, DurationStyle::Iso)),
        other => quote(&other.to_string()),
    }
}

/// One `INSERT` per row, ANSI quoting (`"` doubled in names, `'` in text).
pub fn to_insert(b: &Block, table: &str) -> String {
    let cols = b
        .names()
        .iter()
        .map(|n| ident(n))
        .collect::<Vec<_>>()
        .join(", ");
    let target = ident(table);
    b.rows
        .iter()
        .map(|&r| {
            let vals = b
                .cols
                .iter()
                .map(|&c| sql_value(b.cell(r, c), &b.table.columns[c].data_type))
                .collect::<Vec<_>>()
                .join(", ");
            format!("INSERT INTO {target} ({cols}) VALUES ({vals});\n")
        })
        .collect()
}

/// The table an INSERT names: the database table, else the file stem made
/// into an identifier (letters, digits and `_`; a leading digit gets `t_`),
/// else `data`. No dialog asks.
pub fn insert_table_name(db_table: Option<&str>, path: Option<&str>) -> String {
    if let Some(t) = db_table.filter(|t| !t.is_empty()) {
        return t.to_string();
    }
    let stem = path
        .and_then(|p| std::path::Path::new(p).file_stem())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut id: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    while id.contains("__") {
        id = id.replace("__", "_");
    }
    let id = id.trim_matches('_').to_string();
    if id.is_empty() {
        return "data".into();
    }
    if id.starts_with(|c: char| c.is_ascii_digit()) {
        return format!("t_{id}");
    }
    id
}

#[cfg(test)]
#[path = "copy_formats_tests.rs"]
mod tests;
