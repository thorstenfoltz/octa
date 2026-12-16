//! MCP tool: `convert_units` - a column of measurements in another unit, as
//! a new column beside it. Read-only; the same engine as the GUI's
//! Columns > Convert units... and `octa --convert-units`.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::DataTable;
use octa::data::unit_convert::{add_converted_column, resolve};

use crate::mcp::OctaMcpServer;

use super::{ToolContext, source_from, table_to_json};

pub const DESCRIPTION: &str = "Convert units. Converts the values of `column` into the unit \
`to` and adds them as a new column `<column>_<unit>` right after it. Units are given by symbol \
or name in English or the UI language (`kg`, `pounds`, `°F`, `km/h`, `MiB`); lengths, areas, \
volumes (US and imperial), weights, temperatures, speeds, data sizes (decimal and binary) and \
energy. Where the source unit comes from: `from` (every value is in that unit), `unit_column` \
(a column naming each row's unit), or neither (each cell names its own, such as `12 kg` or \
`5 lb`); a cell naming its own unit always keeps it. Decimal commas and thousands separators are \
settled over the whole column. Values without a readable number or unit, or in a unit of another \
kind, stay empty and are counted. Returns `{column, converted, unreadable, other_quantity, \
table}`: the source column and the new one. Changes no file.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the file. Omit when `open_tab` is set.
    #[serde(default)]
    pub path: PathBuf,
    /// An open GUI tab (name, or `@active`) instead of a file.
    #[serde(default)]
    pub open_tab: Option<String>,
    /// For multi-table sources, the table to read.
    #[serde(default)]
    pub table: Option<String>,
    /// The column holding the values.
    pub column: String,
    /// The unit to convert into.
    pub to: String,
    /// The unit every value is in. Leave out with `unit_column` or when the
    /// cells name their own unit.
    #[serde(default)]
    pub from: Option<String>,
    /// A column naming the unit of each row.
    #[serde(default)]
    pub unit_column: Option<String>,
    /// At most this many rows in the answer; 0 for all.
    #[serde(default)]
    pub limit: Option<usize>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let mut data = ctx.resolve(&source_from(&p.open_tab, &p.path, &p.table))?;
    let spec = resolve(
        &data,
        &p.column,
        &p.to,
        p.from.as_deref(),
        p.unit_column.as_deref(),
    )?;
    let out = add_converted_column(&mut data, &spec)
        .map_err(|e| anyhow::anyhow!("{}", octa::i18n::t(e.key())))?;
    data.apply_edits();
    let col = spec.column;
    let pair = DataTable {
        columns: data.columns[col..=col + 1].to_vec(),
        rows: data
            .rows
            .iter()
            .map(|r| r[col..=col + 1].to_vec())
            .collect(),
        ..DataTable::empty()
    };
    Ok(json!({
        "column": out.name,
        "converted": out.converted,
        "unreadable": out.unreadable,
        "other_quantity": out.other_quantity,
        "table": table_to_json(&pair, ctx.resolve_row_cap(p.limit), ctx.cell_byte_cap),
    }))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("convert_units failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
