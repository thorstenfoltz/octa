//! MCP tool: `list_libraries` - list the saved libraries (Settings ->
//! Libraries) and how a `run_sql` query writes their tables. Read-only;
//! connects to nothing.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::OctaMcpServer;

use super::ToolContext;

pub const DESCRIPTION: &str = "List the saved libraries (Settings -> Libraries): named mappings of a \
database connection, schema or table, a local folder or file, or a cloud folder or object, which \
every `run_sql` query can read with no `path` at all. Each entry has `name`, `kind` (database, \
folder, file, cloud), `source` (what it maps), `write_as` (how a query names its tables: `sales` \
for one table, `sales.<table>`, or `sales.<schema>.<table>`), `fetch_all`, `subfolders` (how a \
folder library reads the folders below it: `off`, `files` with the folder as the schema, `folders` \
with each folder one table, `names` with files of one name one table, `one_table` for a Delta, \
Iceberg, Lance or parts folder), and `problem` when it cannot be used. Read-only; connects to nothing. A query that names a library reaches its source.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {}

pub fn run(ctx: &ToolContext, _p: &Params) -> anyhow::Result<Value> {
    if ctx.libraries.is_empty() {
        return Ok(json!({ "count": 0, "libraries": [] }));
    }
    // Connection names come from the settings; the libraries are the context's.
    let mut settings = ctx
        .cloud_settings
        .clone()
        .unwrap_or_else(octa::ui::settings::AppSettings::load);
    settings.libraries = ctx.libraries.clone();
    let libraries = octa::sql::library::env::listing(&settings);
    Ok(json!({
        "count": libraries.len(),
        "libraries": libraries,
    }))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = run(&ctx, &p)
        .map_err(|e| McpError::invalid_params(format!("list_libraries failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
