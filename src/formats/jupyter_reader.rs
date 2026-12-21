use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::formats::FormatReader;
use anyhow::Result;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// Reader for Jupyter Notebook files (.ipynb).
/// Each cell becomes a row with columns: cell_number, cell_type, source, and outputs.
pub struct JupyterReader;

impl FormatReader for JupyterReader {
    fn name(&self) -> &str {
        "Jupyter Notebook"
    }

    fn extensions(&self) -> &[&str] {
        &["ipynb"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let content = crate::data::encoding::read_to_string_detected(path)?;
        let notebook: Value = serde_json::from_str(&content)?;
        parse_notebook(&notebook, path)
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        write_notebook(path, table, None)
    }

    fn write_file_with_options(
        &self,
        path: &Path,
        table: &DataTable,
        opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<()> {
        write_notebook(path, table, opts.notebook.as_deref())
    }
}

fn parse_notebook(notebook: &Value, path: &Path) -> Result<DataTable> {
    let cells = notebook
        .get("cells")
        .and_then(|c| c.as_array())
        .ok_or_else(|| anyhow::anyhow!("Invalid notebook: missing 'cells' array"))?;

    let columns = vec![
        ColumnInfo {
            name: "Cell".to_string(),
            data_type: "Int64".to_string(),
        },
        ColumnInfo {
            name: "Type".to_string(),
            data_type: "Utf8".to_string(),
        },
        ColumnInfo {
            name: "Source".to_string(),
            data_type: "Utf8".to_string(),
        },
        ColumnInfo {
            name: "Output".to_string(),
            data_type: "Utf8".to_string(),
        },
    ];

    let mut rows = Vec::new();

    for (idx, cell) in cells.iter().enumerate() {
        let cell_type = cell
            .get("cell_type")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");

        let source = extract_multiline(cell.get("source"));
        let output = extract_outputs(cell.get("outputs"));

        rows.push(vec![
            CellValue::Int((idx + 1) as i64),
            CellValue::String(cell_type.to_string()),
            CellValue::String(source),
            CellValue::String(output),
        ]);
    }

    let mut table = DataTable::empty();
    table.columns = columns;
    table.rows = rows;
    table.source_path = Some(path.to_string_lossy().to_string());
    table.format_name = Some("Jupyter Notebook".to_string());
    Ok(table)
}

/// Extract text from a notebook multiline field (string or array of strings).
fn extract_multiline(value: Option<&Value>) -> String {
    match value {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(""),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Extract text output from a cell's outputs array: every part's text, a
/// picture by its `text/plain` or a placeholder like `[image/png 640x480]`.
fn extract_outputs(value: Option<&Value>) -> String {
    output_parts(value)
        .iter()
        .map(OutputPart::text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// One output of a code cell, as the Notebook view shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputPart {
    Text(String),
    /// A picture: its file bytes, and the text that stands for it in the
    /// Output column.
    Picture {
        bytes: Vec<u8>,
        alt: String,
    },
}

impl OutputPart {
    /// What the part reads as in the Output column.
    pub fn text(&self) -> &str {
        match self {
            OutputPart::Text(t) => t,
            OutputPart::Picture { alt, .. } => alt,
        }
    }
}

/// Picture types a notebook output may carry, in the order one is picked when
/// an output has several. Raster first: an SVG's text needs fonts to draw.
const PICTURE_MIMES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/svg+xml",
];

/// A cell's outputs in order, empty ones left out. A result or display with a
/// picture becomes that picture, the way Jupyter shows it.
fn output_parts(value: Option<&Value>) -> Vec<OutputPart> {
    let Some(Value::Array(outputs)) = value else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    let push_text = |parts: &mut Vec<OutputPart>, text: String| {
        if !text.is_empty() {
            parts.push(OutputPart::Text(text));
        }
    };
    for output in outputs {
        match output
            .get("output_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
        {
            "stream" => push_text(&mut parts, extract_multiline(output.get("text"))),
            "execute_result" | "display_data" => {
                let Some(data) = output.get("data") else {
                    continue;
                };
                let text = extract_multiline(data.get("text/plain"));
                match picture(data) {
                    Some((mime, bytes)) => {
                        let alt = if text.is_empty() {
                            placeholder(mime, &bytes)
                        } else {
                            text
                        };
                        parts.push(OutputPart::Picture { bytes, alt });
                    }
                    None => push_text(&mut parts, text),
                }
            }
            "error" => {
                let ename = output
                    .get("ename")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Error");
                let evalue = output.get("evalue").and_then(|v| v.as_str()).unwrap_or("");
                parts.push(OutputPart::Text(format!("{}: {}", ename, evalue)));
            }
            _ => {}
        }
    }
    parts
}

/// The first picture in an output's `data` that decodes. Raster types are
/// base64, possibly broken over lines; SVG is plain text.
fn picture(data: &Value) -> Option<(&'static str, Vec<u8>)> {
    use base64::Engine as _;
    PICTURE_MIMES.iter().find_map(|&mime| {
        let raw = extract_multiline(data.get(mime));
        if raw.is_empty() {
            return None;
        }
        if mime == "image/svg+xml" {
            return Some((mime, raw.into_bytes()));
        }
        let clean: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean)
            .ok()?;
        Some((mime, bytes))
    })
}

/// `[image/png 640x480]`; just the type when the header gives no size.
fn placeholder(mime: &str, bytes: &[u8]) -> String {
    match image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
    {
        Some((w, h)) => format!("[{mime} {w}x{h}]"),
        None => format!("[{mime}]"),
    }
}

/// The outputs of every cell holding a picture, keyed by the cell's number
/// (the Cell column), so a picture stays with its cell when rows move.
/// Cells without one are left out: their Output text says it all.
pub fn read_output_parts(path: &Path) -> Result<HashMap<i64, Vec<OutputPart>>> {
    let notebook: Value =
        serde_json::from_str(&crate::data::encoding::read_to_string_detected(path)?)?;
    let cells = notebook
        .get("cells")
        .and_then(|c| c.as_array())
        .ok_or_else(|| anyhow::anyhow!("Invalid notebook: missing 'cells' array"))?;
    Ok(cells
        .iter()
        .enumerate()
        .filter_map(|(idx, cell)| {
            let parts = output_parts(cell.get("outputs"));
            parts
                .iter()
                .any(|p| matches!(p, OutputPart::Picture { .. }))
                .then_some(((idx + 1) as i64, parts))
        })
        .collect())
}

/// Encode a cell's source text as the notebook multiline form: one
/// `"line\n"` string per line, with no trailing newline on the last line
/// unless the source itself ended with one.
fn source_to_array(source: &str) -> Value {
    let mut lines: Vec<Value> = source
        .lines()
        .map(|l| Value::String(format!("{}\n", l)))
        .collect();
    if lines.is_empty() {
        return Value::Array(vec![]);
    }
    if !source.ends_with('\n')
        && let Some(Value::String(s)) = lines.last_mut()
    {
        s.pop(); // drop the trailing \n we added to the final line
    }
    Value::Array(lines)
}

/// Build a fresh cell object from scratch (used for tables not backed by an
/// original notebook, and for rows appended past the original cell count).
/// Code cells get an empty `outputs` + null `execution_count`.
fn fresh_cell(cell_type: &str, source: &str) -> Value {
    let mut cell_obj = serde_json::Map::new();
    cell_obj.insert(
        "cell_type".to_string(),
        Value::String(cell_type.to_string()),
    );
    cell_obj.insert(
        "metadata".to_string(),
        Value::Object(serde_json::Map::new()),
    );
    cell_obj.insert("source".to_string(), source_to_array(source));
    if cell_type == "code" {
        cell_obj.insert("execution_count".to_string(), Value::Null);
        cell_obj.insert("outputs".to_string(), Value::Array(vec![]));
    }
    Value::Object(cell_obj)
}

/// Where the table holds the two columns a notebook is written from. Any other
/// table is refused: its values have no place in a notebook, and were dropped
/// without a word.
fn cell_columns(table: &DataTable) -> Result<(usize, usize)> {
    let find = |name: &str| {
        table
            .columns
            .iter()
            .position(|c| c.name == name)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "a notebook holds cells, not a table: it is written from the columns Type \
                     and Source, and this table has no column '{name}'"
                )
            })
    };
    Ok((find("Type")?, find("Source")?))
}

/// Read the `cell_type` and `source` for one table row.
fn row_type_and_source(
    table: &DataTable,
    row: usize,
    (type_col, source_col): (usize, usize),
) -> (String, String) {
    let cell_type = match table.get(row, type_col) {
        Some(CellValue::String(s)) => s.clone(),
        _ => "code".to_string(),
    };
    let source = match table.get(row, source_col) {
        Some(CellValue::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    (cell_type, source)
}

/// Write a DataTable back to a Jupyter Notebook (.ipynb) file.
///
/// When the table came from an `.ipynb` (`template`, or else the file at its
/// `source_path`, parses as a notebook), that notebook is reused: only each
/// cell's `source` (and `cell_type`) is overwritten from the table, so cell
/// **outputs**, `execution_count`, per-cell `metadata`, and the top-level
/// `nbformat` / `metadata` survive the round trip. An edited cell keeps its
/// prior (now-stale) output, matching Jupyter's behaviour when a cell is
/// changed but not re-run. Tables not backed by a notebook (built from
/// scratch, parse-in-new-tab) fall through to a from-scratch emit.
fn write_notebook(path: &Path, table: &DataTable, template: Option<&str>) -> Result<()> {
    let cols = cell_columns(table)?;
    let original = template
        .map(str::to_owned)
        .or_else(|| {
            table.source_path.as_ref().and_then(|p| {
                crate::data::encoding::read_to_string_detected(std::path::Path::new(p)).ok()
            })
        })
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v.get("cells").map(Value::is_array).unwrap_or(false));

    let notebook = match original {
        Some(orig) => merge_into_original(orig, table, cols),
        None => fresh_notebook(table, cols),
    };

    let content = serde_json::to_string_pretty(&notebook)?;
    crate::formats::write_atomically(path, |tmp| Ok(std::fs::write(tmp, content)?))
}

/// Overwrite each original cell's source/type from the table, preserving
/// everything else; append fresh cells for extra rows and truncate to the
/// table's row count for deletions.
fn merge_into_original(mut notebook: Value, table: &DataTable, cols: (usize, usize)) -> Value {
    let cells = notebook
        .get("cells")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out_cells: Vec<Value> = Vec::with_capacity(table.row_count());

    for row in 0..table.row_count() {
        let (cell_type, source) = row_type_and_source(table, row, cols);
        match cells.get(row) {
            Some(Value::Object(orig)) => {
                let mut cell = orig.clone();
                cell.insert("cell_type".to_string(), Value::String(cell_type.clone()));
                cell.insert("source".to_string(), source_to_array(&source));
                // Reconcile output-related keys with the (possibly changed)
                // cell type: markdown cells must not carry code-only keys, and
                // code cells need them present.
                if cell_type == "code" {
                    cell.entry("outputs")
                        .or_insert_with(|| Value::Array(vec![]));
                    cell.entry("execution_count").or_insert(Value::Null);
                } else {
                    cell.remove("outputs");
                    cell.remove("execution_count");
                }
                out_cells.push(Value::Object(cell));
            }
            // Original entry missing or non-object: emit a fresh cell.
            _ => out_cells.push(fresh_cell(&cell_type, &source)),
        }
    }

    if let Some(obj) = notebook.as_object_mut() {
        obj.insert("cells".to_string(), Value::Array(out_cells));
    }
    notebook
}

/// Emit a complete notebook from scratch (no original to preserve).
fn fresh_notebook(table: &DataTable, cols: (usize, usize)) -> Value {
    let cells: Vec<Value> = (0..table.row_count())
        .map(|row| {
            let (cell_type, source) = row_type_and_source(table, row, cols);
            fresh_cell(&cell_type, &source)
        })
        .collect();

    serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {
            "kernelspec": {
                "display_name": "Python 3",
                "language": "python",
                "name": "python3"
            },
            "language_info": {
                "name": "python",
                "version": "3.10.0"
            }
        },
        "cells": cells
    })
}

#[cfg(test)]
#[path = "jupyter_reader_tests.rs"]
mod tests;
