//! MCP tool: `convert` - read a file in one format, write in another.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Map, Value};

use octa::formats::FormatRegistry;

use crate::mcp::OctaMcpServer;

use super::{ToolContext, source_from};

pub const DESCRIPTION: &str = "Convert a tabular source (file or open tab) to another format. The output extension picks \
the writer; read-only formats (SAS, RDS, HDF5, MATLAB, NetCDF) cannot be a target. Returns the \
row/column count and the output path. `sort` ([{column, descending, order}]) and `natural` sort the rows first.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the input file. Extension determines the read format. Omit
    /// when `open_tab` is set.
    #[serde(default)]
    pub input: PathBuf,

    /// Convert an open GUI tab instead of an input file. Pass the tab's name,
    /// or `@active` for the currently active tab.
    #[serde(default)]
    pub open_tab: Option<String>,

    /// Path to the output file. Extension determines the write format.
    pub output: PathBuf,

    /// For multi-table input sources, load this specific table.
    #[serde(default)]
    pub table: Option<String>,

    /// Lift the streaming initial-load cap on the input read so the entire
    /// source file is converted. Without this, conversion is bounded by
    /// the default cap. Default `false`.
    #[serde(default)]
    pub unlimited: bool,

    /// Sort the rows before writing them, first key first.
    #[serde(default)]
    pub sort: Vec<super::SortParam>,

    /// Sort text naturally (file2 before file10) instead of letter by letter.
    #[serde(default)]
    pub natural: bool,

    /// Character set for a CSV, TSV, text or fixed-width output: utf-8
    /// (default), utf-8-bom, utf-16le, utf-16be, windows-1252,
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

    /// What becomes of a time zone the output format cannot hold (Excel,
    /// CSV, JSON, ...): `lose` writes the clock alone (default), `text` writes
    /// the date and time as text with its zone, `column` adds a text column
    /// with the zone. The columns that lost theirs come back as
    /// `time_zones_lost`.
    #[serde(default)]
    pub time_zones: Option<String>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));
    let mut table = ctx.resolve(&source_from(&p.open_tab, &p.input, &p.table))?;
    if let Some(step) = super::sort_step(&p.sort, p.natural) {
        step.apply(&mut table)?;
    }
    // Confine chat writes to the export dir (no-op for MCP / CLI); a cloud URL
    // resolves to a temp file uploaded on `finish`.
    let dest = ctx.resolve_write_dest(&p.output)?;
    let output = dest.path();
    // The file by the name it was asked for and by the name it resolved to, and an
    // open tab's own file, since an open tab has no `input`.
    let tab_file = table.source_path.clone().map(std::path::PathBuf::from);
    for source in std::iter::once(&p.input).chain(tab_file.as_ref()) {
        table.refuse_partial_overwrite(source, &p.output)?;
        table.refuse_partial_overwrite(source, output)?;
    }
    let registry = FormatRegistry::new();
    let out_reader = registry.reader_for_path(output).ok_or_else(|| {
        anyhow::anyhow!(
            "no reader available for output extension on {}",
            output.display()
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
    let zones = super::zone_options(p.time_zones.as_deref())?;
    let zones_lost =
        octa::data::zone_save::settle(&mut table, out_reader.keeps_time_zones(), &zones);
    if ctx.backup_before_modify && !dest.is_cloud() && output.exists() {
        octa::formats::backup_existing_file(output)?;
    }
    out_reader.write_file_schema_aware(
        output,
        &table,
        ctx.allow_schema_changes,
        &super::text_write_options(
            p.encoding.as_deref(),
            p.replace_unstorable,
            octa::formats::fwf_writer::FwfOptions::from_flags(
                p.fwf_widths.as_deref(),
                p.fwf_header.unwrap_or(true),
                p.fwf_gap.unwrap_or(true),
                p.fwf_cut,
            ),
        ),
    )?;
    let target = dest.finish()?;

    let mut out = Map::new();
    out.insert("rows_written".to_string(), Value::from(table.row_count()));
    out.insert("cols_written".to_string(), Value::from(table.col_count()));
    out.insert("output".to_string(), Value::String(target));
    if !zones_lost.is_empty() {
        out.insert("time_zones_lost".to_string(), Value::from(zones_lost));
    }
    Ok(Value::Object(out))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("convert failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
