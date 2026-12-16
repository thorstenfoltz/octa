//! MCP tool: `write_db_table` - write a file or open tab into a table on a
//! saved live-database connection. Removed under `--mcp-read-only`; always
//! gated on the connection's allow-writes switch.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::db::DbWriteMode;
use octa::db::upsert::UpsertCounts;

use crate::mcp::OctaMcpServer;

use super::{ToolContext, source_from};

pub const DESCRIPTION: &str = "Write a table into a saved live-database connection (see \
`list_db_connections`): source rows come from `path` (any readable file, cloud URLs included) \
or `open_tab` (in-GUI assistant only). Target is `schema` + `table`; `mode` is `create` \
(default, error if the table exists), `append`, `replace` (DROP + CREATE), or `update`: rows \
whose `key` is in the table are changed where they differ, the others added, columns only the \
table has keep their values. `update` writes nothing when a key is empty, repeated, or matches \
several rows; the document stores and Cassandra match on their own id, not on `key`; ClickHouse \
has no `update`. Refused unless the connection's \"Allow writes\" switch is on. Returns \
`{rows_written, created}`, for `update` also `{updated, inserted, unchanged}`. \
On Snowflake, Databricks and BigQuery pass `catalog` for the top namespace level. \
MongoDB writes a collection (the schema is the database); a JSON-text cell is stored as a \
document and a 24-hex `_id` as an ObjectId. Cassandra takes `append` and `update`, into a \
table that exists: a new table needs a primary key, which Octa cannot choose. Elasticsearch and \
OpenSearch write an index (an `_id` column is the document id). Amazon DynamoDB keys a new \
table on the column `id`, else the first column, and replaces an item whose key exists. Azure \
Cosmos DB upserts into a container partitioned on `/id` (the `id` is stored as text). Google \
Firestore writes a collection (an `_id` column is the document id); `replace` deletes its \
documents first.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Saved connection name (or id) from Settings -> Databases.
    pub connection: String,
    /// Target schema on the server (e.g. `public`, `dbo`, or the database
    /// name on MySQL).
    pub schema: String,
    /// Target table name.
    pub table: String,
    /// `create` (default) | `append` | `replace` | `update`.
    #[serde(default)]
    pub mode: Option<String>,
    /// The columns `update` matches rows on. Default: the table's primary key.
    #[serde(default)]
    pub key: Vec<String>,
    /// Source file to read (any supported format).
    #[serde(default)]
    pub path: Option<String>,
    /// Source open tab (in-GUI assistant only): `@active`, a tab name, or a
    /// handle like `#2`.
    #[serde(default)]
    pub open_tab: Option<String>,
    /// Catalog (top namespace level) on Snowflake, Databricks or BigQuery.
    /// An error on any other engine.
    #[serde(default)]
    pub catalog: Option<String>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let conn = ctx.find_db_connection(&p.connection)?;
    octa::db::ensure_write_allowed(&conn, None)?;
    octa::db::reject_catalog(conn.engine, p.catalog.as_deref())?;
    let mode = DbWriteMode::parse(p.mode.as_deref(), &p.key)?;
    let update = matches!(mode, DbWriteMode::Update(_));
    let path = PathBuf::from(p.path.clone().unwrap_or_default());
    let source = source_from(&p.open_tab, &path, &None);
    let data = ctx.resolve(&source)?;
    let mut c = ctx.db_connect(&conn)?;
    let report = c.write_table(p.catalog.as_deref(), &p.schema, &p.table, mode, &data)?;
    let target = match &p.catalog {
        Some(cat) => format!("{cat}.{}.{}", p.schema, p.table),
        None => format!("{}.{}", p.schema, p.table),
    };
    let mut answer = json!({
        "connection": conn.name,
        "target": target,
        "rows_written": report.rows_written,
        "created": report.created,
    });
    if update {
        let (updated, added) = (report.updated, report.inserted);
        let counts = UpsertCounts::done(conn.engine, updated, added, report.unchanged);
        add_counts(&mut answer, &counts);
    }
    Ok(answer)
}

/// How an update split the rows. `unchanged` is left out where rows are not
/// compared.
pub(super) fn add_counts(answer: &mut Value, counts: &UpsertCounts) {
    answer["updated"] = json!(counts.updated);
    answer["inserted"] = json!(counts.inserted);
    if let Some(n) = counts.unchanged {
        answer["unchanged"] = json!(n);
    }
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("write_db_table failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "write_db_table_tests.rs"]
mod tests;
