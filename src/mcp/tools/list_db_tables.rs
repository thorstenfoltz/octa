//! MCP tool: `list_db_tables` - list the schemas and tables of one saved
//! live-database connection. Read-only.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::OctaMcpServer;

use super::ToolContext;

pub const DESCRIPTION: &str = "List the schemas and tables of a saved live-database connection \
(see `list_db_connections` for the names). Pass `schema` to list only that schema's tables. \
Returns `tables` as an array of `{schema, table}`; a view also carries `kind: \"view\"`. On Snowflake, Databricks and BigQuery there \
is a catalog level above the schema: calling this without `catalog` returns `kind: \"catalogs\"` \
and the catalog list, so call it again with `catalog` set to drill down. Query a listed table \
with `query_db` (e.g. SELECT * FROM schema.table). Read-only.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Saved connection name (or id) from Settings -> Databases.
    pub connection: String,
    /// Restrict the listing to one schema. Absent: every schema.
    #[serde(default)]
    pub schema: Option<String>,
    /// Catalog (top namespace level) on Snowflake, Databricks or BigQuery.
    /// Absent on those engines: the catalogs themselves are listed. An error
    /// on any other engine, which has no catalog level.
    #[serde(default)]
    pub catalog: Option<String>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let conn = ctx.find_db_connection(&p.connection)?;
    octa::db::reject_catalog(conn.engine, p.catalog.as_deref())?;
    let mut c = ctx.db_connect(&conn)?;

    // A catalog engine with no catalog chosen: hand back the catalogs rather
    // than an empty listing. A model that receives an empty result concludes
    // the database is empty and stops, instead of drilling down.
    if conn.engine.has_catalogs() && p.catalog.is_none() {
        let catalogs = c.list_catalogs()?;
        return Ok(json!({
            "connection": conn.name,
            "kind": "catalogs",
            "count": catalogs.len(),
            "catalogs": catalogs,
            "note": "This engine has a catalog level. Call list_db_tables again \
                     with `catalog` set to one of these to list its tables.",
        }));
    }

    let catalog = p.catalog.as_deref();
    let schemas = match &p.schema {
        Some(s) => vec![s.clone()],
        None => c.list_schemas(catalog)?,
    };
    let mut tables: Vec<Value> = Vec::new();
    // A schema the server will not list (BigQuery refuses an unlinked dataset
    // of bigquery-public-data) is reported, and the rest still listed.
    let mut skipped: Vec<Value> = Vec::new();
    for schema in &schemas {
        let listed = match c.list_tables_with_kind(catalog, schema) {
            Ok(listed) => listed,
            Err(e) => {
                skipped.push(json!({ "schema": schema, "error": format!("{e:#}") }));
                continue;
            }
        };
        for (table, kind) in listed {
            let mut entry = json!({ "schema": schema, "table": table });
            if let Some(cat) = catalog {
                entry["catalog"] = json!(cat);
            }
            // Views only: most entries are tables, and a long listing costs
            // the model tokens.
            if kind == octa::db::overview::TableKind::View {
                entry["kind"] = json!(kind.word());
            }
            tables.push(entry);
        }
    }
    let mut answer = json!({
        "connection": conn.name,
        "kind": "tables",
        "count": tables.len(),
        "tables": tables,
    });
    if !skipped.is_empty() {
        answer["skipped_schemas"] = Value::Array(skipped);
    }
    Ok(answer)
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("list_db_tables failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "list_db_tables_tests.rs"]
mod tests;
