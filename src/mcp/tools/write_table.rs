//! MCP tool: `write_table` - write model-supplied rows to a file in any
//! writable format. The inverse of `read_table`: rows come in as an
//! array-of-arrays matching `columns`, and the output extension picks the
//! writer (CSV, Parquet, JSON, Excel, ...). Three modes: `create` (refuse to
//! clobber), `overwrite` (replace the whole file), and `append` (read the
//! existing file, validate the schema, and rewrite it with the extra rows).
//!
//! Database targets (`.sqlite` / `.duckdb`) are out of scope - their writers
//! require a table loaded from the database (diff-based save). Use `edit_table`
//! or `run_sql` with `write_to` for those.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Map, Value};

use octa::formats::FormatRegistry;

use crate::mcp::OctaMcpServer;

use super::{ToolContext, build_data_table, cell_from_json, read_with_registry};

pub const DESCRIPTION: &str = "Write model-supplied rows to a file in any writable format - the inverse of `read_table`. \
The output extension picks the format. Supply `columns` (name + optional Arrow `type`, default \
`Utf8`) and `rows` (array-of-arrays). `mode` is `create` (default), `overwrite`, or `append`. \
Database files are not valid targets - use `edit_table` or `run_sql` with `write_to`.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the output file. Extension determines the write format.
    pub path: PathBuf,

    /// Reserved: writing back into an open GUI tab is not supported in v1.
    /// Setting this returns an error - save to a file path instead.
    #[serde(default)]
    pub open_tab: Option<String>,

    /// Column definitions, in order. `type` is an Arrow type name (e.g.
    /// `Int64`, `Float64`, `Boolean`, `Date32`, `Timestamp(Microsecond, None)`,
    /// `Utf8`) and defaults to `Utf8` when omitted.
    pub columns: Vec<ColumnSpec>,

    /// Rows as an array-of-arrays: each inner array is one row whose cells line
    /// up positionally with `columns`. Same shape `read_table` returns, so a
    /// read result round-trips straight back in.
    #[serde(default)]
    pub rows: Vec<Vec<Value>>,

    /// `create` (default): error if the file already exists. `overwrite`:
    /// replace the whole file. `append`: the file must exist; its columns must
    /// match `columns` by name, and the new rows are added to the end.
    #[serde(default = "default_mode")]
    pub mode: String,

    /// Lift the streaming initial-load cap when reading the existing file for
    /// `append`, so every existing row is preserved. Default `false`.
    #[serde(default)]
    pub unlimited: bool,

    /// Character set for a CSV, TSV, text or fixed-width output: utf-8 (default,
    /// while `append` keeps the file's own), utf-8-bom, utf-16le, utf-16be, windows-1252,
    /// iso-8859-15, windows-1250, windows-1251, windows-1253, windows-1254,
    /// windows-1257, shift_jis, gb18030, big5, euc-kr, or any WHATWG label. Refused for
    /// any other output.
    #[serde(default)]
    pub encoding: Option<String>,

    /// Write the closest plain letter for characters `encoding` cannot store.
    /// Without it such a write fails and lists them. Default `false`.
    #[serde(default)]
    pub replace_unstorable: bool,

    /// Column widths for a fixed-width output (.fwf, .prn), one per column.
    /// Omit for widths from the longest value.
    #[serde(default)]
    pub fwf_widths: Option<Vec<usize>>,

    /// Write the column names as the first line of a fixed-width output.
    /// Default `true`.
    #[serde(default)]
    pub fwf_header: Option<bool>,

    /// One space between fixed-width columns. Default `true`; `false` gives an
    /// exact layout that Octa cannot split again when reading.
    #[serde(default)]
    pub fwf_gap: Option<bool>,

    /// Cut fixed-width values longer than their column instead of failing.
    /// Default `false`.
    #[serde(default)]
    pub fwf_cut: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ColumnSpec {
    /// Column name.
    pub name: String,
    /// Arrow type name. Defaults to `Utf8`.
    #[serde(default)]
    pub r#type: Option<String>,
}

fn default_mode() -> String {
    "create".to_string()
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if p.open_tab.is_some() {
        anyhow::bail!(
            "writing back to an open tab is not supported yet; save to a file path instead"
        );
    }
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));

    let columns: Vec<(String, String)> = p
        .columns
        .iter()
        .map(|c| {
            (
                c.name.clone(),
                c.r#type.clone().unwrap_or_else(|| "Utf8".to_string()),
            )
        })
        .collect();
    let rows = &p.rows;
    // Confine chat writes to the export dir (no-op for MCP / CLI); a cloud URL
    // resolves to a temp file uploaded on `finish`.
    let dest = ctx.resolve_write_dest(&p.path)?;
    let path = dest.path();

    let registry = FormatRegistry::new();
    let out_reader = registry.reader_for_path(path).ok_or_else(|| {
        anyhow::anyhow!(
            "no reader available for output extension on {}",
            path.display()
        )
    })?;
    // A character set belongs to a text file: JSON, Excel or Parquet have
    // none, so naming one for them is refused rather than dropped.
    if p.encoding.is_some() && !octa::formats::charset::reopens_in_charset(out_reader.name()) {
        anyhow::bail!(
            "`encoding` works with a CSV, TSV, text or fixed-width output, not {}",
            out_reader.name()
        );
    }
    if !out_reader.supports_write() {
        anyhow::bail!(
            "format {} does not support writing - pick a different output extension",
            out_reader.name()
        );
    }
    // The cloud target is a fresh temp file, so the create/append existence
    // checks below don't apply; only overwrite (replace the object) makes sense.
    if dest.is_cloud() && p.mode != "overwrite" {
        anyhow::bail!(
            "writing to a cloud URL supports only mode \"overwrite\" (the object is replaced). \
To add rows, read the object first, then write the combined table."
        );
    }

    let table = match p.mode.as_str() {
        "create" => {
            if path.exists() {
                anyhow::bail!(
                    "{} already exists - use mode \"overwrite\" to replace it or \
                     \"append\" to add rows",
                    path.display()
                );
            }
            build_data_table(&columns, rows)?
        }
        "overwrite" => build_data_table(&columns, rows)?,
        "append" => {
            if !path.exists() {
                anyhow::bail!(
                    "{} does not exist - use mode \"create\" to make it",
                    path.display()
                );
            }
            let mut existing = read_with_registry(path, None)?;
            existing.refuse_partial_overwrite(path, path)?;
            let existing_names: Vec<&str> =
                existing.columns.iter().map(|c| c.name.as_str()).collect();
            let requested_names: Vec<&str> = columns.iter().map(|(n, _)| n.as_str()).collect();
            if existing_names != requested_names {
                anyhow::bail!(
                    "append column mismatch: file has [{}] but request has [{}]",
                    existing_names.join(", "),
                    requested_names.join(", ")
                );
            }
            for (i, row) in rows.iter().enumerate() {
                if row.len() != existing.columns.len() {
                    anyhow::bail!(
                        "row {i} has {} cell(s) but the table has {} column(s)",
                        row.len(),
                        existing.columns.len()
                    );
                }
                let cells = row
                    .iter()
                    .enumerate()
                    .map(|(c, v)| cell_from_json(v, &existing.columns[c].data_type))
                    .collect();
                existing.rows.push(cells);
            }
            existing.widen_decimal_columns();
            existing
        }
        other => anyhow::bail!(
            "unknown mode \"{other}\" - expected \"create\", \"overwrite\", or \"append\""
        ),
    };

    if ctx.backup_before_modify && !dest.is_cloud() && path.exists() {
        octa::formats::backup_existing_file(path)?;
    }
    let mut opts = super::text_write_options(
        p.encoding.as_deref(),
        p.replace_unstorable,
        octa::formats::fwf_writer::FwfOptions::from_flags(
            p.fwf_widths.as_deref(),
            p.fwf_header.unwrap_or(true),
            p.fwf_gap.unwrap_or(true),
            p.fwf_cut,
        ),
    );
    // Appended rows are written the way the file's own are.
    let own = octa::formats::write_options::WriteOptions::over_source(&table, path).csv;
    opts.csv.delimiter = own.delimiter;
    opts.csv.decimal_comma = own.decimal_comma;
    if p.encoding.is_none() {
        opts.csv.encoding = own.encoding;
        opts.csv.bom = own.bom;
    }
    out_reader.write_file_schema_aware(path, &table, ctx.allow_schema_changes, &opts)?;
    let row_count = table.row_count();
    let col_count = table.col_count();
    let target = dest.finish()?;

    let mut out = Map::new();
    out.insert("rows_written".to_string(), Value::from(row_count));
    out.insert("cols_written".to_string(), Value::from(col_count));
    out.insert("output".to_string(), Value::String(target));
    out.insert("mode".to_string(), Value::String(p.mode.clone()));
    Ok(Value::Object(out))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("write_table failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
