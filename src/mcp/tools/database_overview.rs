//! MCP tool: `database_overview` - every table and column of the places
//! named, from the catalogue. Answers with the plan unless confirmed; in the
//! Assistant the user confirms in a window. Read-only.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::sources::{CancelSlot, Work, plan_databases, summary_lines};
use octa::db::{DbConnection, overview};

use crate::mcp::OctaMcpServer;

use super::places::{self, DbPlace};
use super::{ToolContext, table_to_json};

pub const DESCRIPTION: &str = "Overview of whole databases: every table (kind, rows, size in \
bytes, column count, last change) and every column (position, type, nullable) of the saved \
connections, catalogs and schemas named in `databases`, read from the database's catalogue \
only, never from table data. Row counts are the catalogue's figures (`rows_exact` says whether \
they are exact). Without `confirm: true` nothing runs: the answer is the plan (what would be \
read, and how each service there bills). Show it to the user and call again with `confirm: \
true` once they agree. In the Octa app the user is asked in a window instead. On Trino, \
Snowflake, Databricks and BigQuery each place needs its `catalog`. Read-only.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// The places to read.
    pub databases: Vec<DbPlace>,
    /// Run it. Without it the answer is only the plan.
    #[serde(default)]
    pub confirm: bool,
    /// Rows of each answer table; 0 for all. Default: the server's row limit.
    #[serde(default)]
    pub limit: Option<usize>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if p.databases.is_empty() {
        anyhow::bail!("name at least one place in `databases`");
    }
    let picks = places::db_picks(ctx, &p.databases)?;
    let connect = |c: &DbConnection| ctx.db_connect(c);
    let cancel = places::cancel(ctx);
    let plan = plan_databases(Work::Overview, &picks, &connect, &cancel)?;
    if let Some(answer) = places::refused(ctx, &plan, summary_lines(&plan), p.confirm)? {
        return Ok(answer);
    }
    let out = overview::run(
        &plan,
        &connect,
        &|_, _, _| {},
        &cancel,
        &CancelSlot::default(),
    );
    let cap = ctx.resolve_row_cap(p.limit);
    Ok(json!({
        "ran": true,
        "tables": table_to_json(&out.tables, cap, ctx.cell_byte_cap),
        "columns": table_to_json(&out.columns, cap, ctx.cell_byte_cap),
        "problems": out.problems(),
        "cut": out.cut,
    }))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("database_overview failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "database_overview_tests.rs"]
mod tests;
