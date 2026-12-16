//! MCP tool: `read_table` - load a file and return schema + rows.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::Value;

use octa::db::pushdown::ServerSource;
use octa::db::pushdown::view::{ServerView, SortKey, is_text_type, page_sql};

use crate::mcp::OctaMcpServer;

use super::{TableSnapshot, ToolContext, server_table_to_json, source_from, table_to_json};

/// LLM-facing description used by the in-GUI chat tool registry. The MCP
/// server keeps its own string literal at the `#[tool(description = ...)]`
/// site (rmcp's macro only accepts a literal there); keep the two roughly in
/// sync when editing.
pub const DESCRIPTION: &str = "Read a tabular data file (or an open tab) and return its column schema and rows. \
Supports Parquet, CSV, TSV, JSON, JSONL, Excel, SQLite, DuckDB, GeoPackage, ORC, Avro, \
Arrow, text formats, and the tables in PDFs and pictures (scanned pages and pictures need the \
text recognition models: `octa --download-ocr-models`). Returns `schema`, `rows`, `row_count`, and `truncated`. Use \
`limit` to cap response rows (0 = unlimited). `sort` ([{column, descending, order}]) and `natural` sort the rows first.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Absolute or working-directory-relative path to the file. Omit when
    /// `open_tab` is set.
    #[serde(default)]
    pub path: PathBuf,

    /// Operate on an open GUI tab instead of a file. Pass the tab's name, or
    /// `@active` for the currently active tab. Has no effect under `--mcp`
    /// (there are no open tabs there).
    #[serde(default)]
    pub open_tab: Option<String>,

    /// Maximum rows to return. Omit to use the configured default; pass 0 for
    /// unlimited.
    /// Note: this only slices the *response*. The file is still read with
    /// the streaming initial-load cap (2 M rows by default). Set `unlimited`
    /// to lift the file-loader cap as well.
    #[serde(default)]
    pub limit: Option<usize>,

    /// For multi-table sources (SQLite, DuckDB, GeoPackage), the specific
    /// table to load. Omit for single-table formats.
    #[serde(default)]
    pub table: Option<String>,

    /// Lift the streaming initial-load cap for this call so every row in the
    /// file is read from disk. Combine with `limit: 0` to actually return
    /// every row in the response. Default `false`.
    #[serde(default)]
    pub unlimited: bool,

    /// Sort the rows before `limit` takes the first ones, first key first.
    /// On an open tab only the response is sorted, never the tab.
    #[serde(default)]
    pub sort: Vec<super::SortParam>,

    /// Sort text naturally (file2 before file10) instead of letter by letter.
    #[serde(default)]
    pub natural: bool,
}

/// Shared sync implementation called by both the MCP `handle` wrapper and the
/// in-GUI chat agent.
/// The first rows of a database tab's table, read from the server.
fn on_server(
    ctx: &ToolContext,
    snap: &TableSnapshot,
    src: &ServerSource,
    limit: Option<usize>,
    sort: Option<&octa::data::recipe::Sort>,
) -> anyhow::Result<Value> {
    let n = ctx.db_tab_row_cap(limit, snap);
    let is_text = |name: &str| {
        let col = snap.table.columns.iter().find(|c| c.name == name);
        col.is_some_and(|c| is_text_type(&c.data_type))
    };
    let order = sort.map_or_else(Vec::new, |step| {
        step.by
            .iter()
            .map(|key| SortKey {
                column: key.column.clone(),
                ascending: !key.descending,
                text: is_text(&key.column),
            })
            .collect()
    });
    let view = ServerView {
        order,
        ..Default::default()
    };
    let sql = page_sql(src.engine(), &view, &src.from_sql(), &[], n, 0);
    let table = ctx.db_tab_connect(src)?.query(&sql)?;
    Ok(server_table_to_json(
        &table,
        table.row_count() >= n,
        ctx.cell_byte_cap,
    ))
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let source = source_from(&p.open_tab, &p.path, &p.table);
    let cap = ctx.resolve_row_cap(p.limit);
    let sort = super::sort_step(&p.sort, p.natural);
    // A big file is paged rather than loaded: returning a hundred rows should
    // not cost two million. `unlimited` is refused here rather than honoured,
    // because the whole point is that this file does not fit.
    if let Some(scan) = ctx.scan_for(&source) {
        let want = match cap {
            Some(0) | None => scan.row_count(),
            Some(n) => n,
        };
        // Ordered by the first column unless asked otherwise, so a page is
        // reproducible: DuckDB parallelises a scan, and an unordered LIMIT
        // would return a different hundred rows each call. DuckDB sorts one
        // column letter by letter here; anything more needs the rows loaded.
        let order = match &sort {
            None => Some((0, true)),
            Some(step) => {
                let [key] = step.by.as_slice() else {
                    anyhow::bail!(STREAMED_SORT);
                };
                if step.needs_octa() {
                    anyhow::bail!(STREAMED_SORT);
                }
                let col = scan
                    .columns()
                    .iter()
                    .position(|c| c.name == key.column)
                    .ok_or_else(|| anyhow::anyhow!("column `{}` not found", key.column))?;
                Some((col, !key.descending))
            }
        };
        let page = scan.page(0, want, order, None)?;
        let mut out = table_to_json(&page, cap, ctx.cell_byte_cap);
        if let Some(m) = out.as_object_mut() {
            m.insert("streamed".to_string(), Value::Bool(true));
            m.insert(
                "total_rows_available".to_string(),
                Value::from(scan.row_count()),
            );
        }
        return Ok(out);
    }
    // A database tab holding part of its table: the server pages and sorts, and
    // only the rows the response returns are fetched. Natural order and an own
    // order are Octa's, so those stay on the loaded rows, which then say so.
    if let Some((snap, src)) = ctx.db_tab(&source)
        && !sort.as_ref().is_some_and(|step| step.needs_octa())
    {
        return on_server(ctx, snap, src, p.limit, sort.as_ref());
    }
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));
    let mut dt = ctx.resolve(&source)?;
    if let Some(step) = sort {
        step.apply(&mut dt)?;
    }
    Ok(table_to_json(&dt, cap, ctx.cell_byte_cap))
}

const STREAMED_SORT: &str = "this file is read page by page, so it sorts by one column, letter by \
     letter, in the usual order; for more, query it with run_sql";

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("read_table failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
