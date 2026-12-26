//! MCP tool: `copy_db_table` - table copy between two saved live-database
//! connections (`octa::db::copy`), any engine to any engine. Removed under
//! `--mcp-read-only`; always gated on the target connection's allow-writes
//! switch. Postgres<->MySQL/Redshift use the fast DuckDB lane; every other pair
//! streams through Octa.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::db::DbWriteMode;
use octa::db::upsert::UpsertCounts;

use crate::mcp::OctaMcpServer;

use super::ToolContext;

pub const DESCRIPTION: &str = "Copy a table from one saved live-database connection to another \
(see `list_db_connections`), any engine to any engine. Postgres/MySQL/Redshift/YugabyteDB pairs stream \
server-to-server through DuckDB (fast, no row cap); every other pair (the warehouses, SQL \
Server) is streamed through Octa in batches. The target connection's \"Allow writes\" switch \
must be on. `mode` is `create` (default, error if the target table exists), `append`, \
`replace` (DROP + CREATE), or `update` (change the rows whose `key` is in the target, add the \
others, see `write_db_table`). Target schema/table default to the source's. Returns \
`{rows_copied, created}`, for `update` also `{updated, inserted, unchanged}`. On Snowflake, Databricks and BigQuery pass `source_catalog` / \
`target_catalog` for the top namespace level. A Cassandra target takes `append` and `update`, into a \
table that exists; a document store source (MongoDB, Elasticsearch, OpenSearch, Amazon \
DynamoDB, Azure Cosmos DB, Google Firestore) is read whole, its top-level fields becoming \
columns.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Source connection name (or id) from Settings -> Databases.
    pub source_connection: String,
    /// Source schema (the database name on MySQL).
    pub source_schema: String,
    /// Source table name.
    pub source_table: String,
    /// Target connection name (or id).
    pub target_connection: String,
    /// Target schema; defaults to `public` on Postgres/Redshift, the
    /// connection's own database otherwise.
    #[serde(default)]
    pub target_schema: Option<String>,
    /// Target table name; defaults to the source table name.
    #[serde(default)]
    pub target_table: Option<String>,
    /// `create` (default) | `append` | `replace` | `update`.
    #[serde(default)]
    pub mode: Option<String>,
    /// The columns `update` matches rows on. Default: the target table's
    /// primary key.
    #[serde(default)]
    pub key: Vec<String>,
    /// Source catalog on Snowflake, Databricks or BigQuery.
    #[serde(default)]
    pub source_catalog: Option<String>,
    /// Target catalog on Snowflake, Databricks or BigQuery.
    #[serde(default)]
    pub target_catalog: Option<String>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if ctx.read_only {
        anyhow::bail!(
            "database mutations are disabled for this session (read-only MCP server or a chat \
             profile without \"Allow writes\")"
        );
    }
    let src_conn = ctx.find_db_connection(&p.source_connection)?;
    let tgt_conn = ctx.find_db_connection(&p.target_connection)?;
    octa::db::reject_catalog(src_conn.engine, p.source_catalog.as_deref())?;
    octa::db::reject_catalog(tgt_conn.engine, p.target_catalog.as_deref())?;
    let mode = DbWriteMode::parse(p.mode.as_deref(), &p.key)?;
    let update = matches!(mode, DbWriteMode::Update(_));
    let target_schema = match &p.target_schema {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => match tgt_conn.engine {
            octa::db::DbEngine::Postgres
            | octa::db::DbEngine::Redshift
            | octa::db::DbEngine::CockroachDb
            | octa::db::DbEngine::YugabyteDb => "public".to_string(),
            octa::db::DbEngine::DuckDb | octa::db::DbEngine::Sqlite => "main".to_string(),
            // One level of tables, listed under `main` as a SQLite file's are.
            octa::db::DbEngine::Elasticsearch
            | octa::db::DbEngine::OpenSearch
            | octa::db::DbEngine::DynamoDb => "main".to_string(),
            octa::db::DbEngine::Firestore => "(default)".to_string(),
            _ => tgt_conn.database.clone(),
        },
    };
    let target_table = match &p.target_table {
        Some(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => p.source_table.clone(),
    };

    let src_secret = ctx.db_secret(&src_conn);
    let tgt_secret = ctx.db_secret(&tgt_conn);
    let source = octa::db::copy::DbCopyEnd {
        ssh_secret: ctx.db_ssh_secret(&src_conn),
        conn: src_conn,
        catalog: p.source_catalog.clone(),
        schema: p.source_schema.clone(),
        table: p.source_table.clone(),
    };
    let target = octa::db::copy::DbCopyEnd {
        ssh_secret: ctx.db_ssh_secret(&tgt_conn),
        conn: tgt_conn,
        catalog: p.target_catalog.clone(),
        schema: target_schema.clone(),
        table: target_table.clone(),
    };
    let report = octa::db::copy::copy_table(
        &source,
        src_secret.as_deref(),
        &target,
        tgt_secret.as_deref(),
        mode,
        // No terminal to report into: the tool answers with the row count.
        octa::db::copy::Steer::NONE,
    )?;
    let mut answer = json!({
        "source": format!("{}.{} @ {}", source.schema, source.table, source.conn.name),
        "target": format!("{target_schema}.{target_table} @ {}", target.conn.name),
        "rows_copied": report.rows_copied,
        "created": report.created,
    });
    if update {
        let (updated, added) = (report.updated, report.inserted);
        let engine = target.conn.engine;
        let counts = UpsertCounts::done(engine, updated, added, report.unchanged);
        super::write_db_table::add_counts(&mut answer, &counts);
    }
    Ok(answer)
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("copy_db_table failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "copy_db_table_tests.rs"]
mod tests;
