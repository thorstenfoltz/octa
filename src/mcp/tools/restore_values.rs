//! MCP tool: `restore_values` - turn the codes `pseudonymize` wrote back into
//! the real values. A write tool: the answer says where the file is and how
//! many cells changed, never what the values are.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::transform::{apply_pseudonyms, read_pseudo_key, restore_pseudonyms};

use crate::mcp::OctaMcpServer;

use super::ToolContext;
use super::pseudonymize::{key_password, whole_table};

pub const DESCRIPTION: &str = "Turn the codes `pseudonymize` wrote back into the real values, with \
the key file it kept, and write the result. Cells holding no code from this key stay as they are \
and are counted as `unknown_cells`. The password of `key_file` comes from the environment variable \
named in `password_env`, never from the conversation; leave it out in Octa's own assistant when \
the user had it remembered. Never ask for the password. The answer names the written file, not \
the values. Database files are not valid sources or targets.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the file holding the codes. It is not changed unless `output_path` names it.
    pub path: PathBuf,
    /// Names of the columns holding codes.
    pub columns: Vec<String>,
    /// The key file `pseudonymize` wrote.
    pub key_file: PathBuf,
    /// Name of the environment variable holding the key file's password. Never the password itself.
    #[serde(default)]
    pub password_env: Option<String>,
    /// Where to write the table with the real values; the format follows its extension.
    pub output_path: PathBuf,
    /// Lift the streaming initial-load cap so every row is read.
    #[serde(default)]
    pub unlimited: bool,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));
    // The key lies where `pseudonymize` put it, so it is found the same way.
    let key_file = ctx.resolve_write_path(&p.key_file)?;
    let password = key_password(ctx, &key_file, p.password_env.as_deref())?;
    let key = read_pseudo_key(&key_file, &password)?;
    let (mut table, cols) = whole_table(ctx, &p.path, &p.columns)?;
    let restored = restore_pseudonyms(&table, &cols, &key);
    let unknown = restored.unknown;
    let cells = apply_pseudonyms(&mut table, restored.columns);
    let output = ctx.write_transformed(&p.output_path, &table)?;
    Ok(json!({
        "rows_written": table.row_count(),
        "cells_restored": cells,
        "unknown_cells": unknown,
        "output": output,
    }))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("restore_values failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
