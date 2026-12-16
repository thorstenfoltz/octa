//! MCP tool: `pseudonymize` - swap the values of chosen columns for codes and
//! keep the key that turns them back (`restore_values`). A write tool (dropped
//! under `--mcp-read-only`). Same engine as the GUI dialog and
//! `octa --pseudonymize`.
//!
//! The password never passes through the model: it comes from an environment
//! variable the caller names, or, in the app's assistant, from the keyring
//! where the user had the key file's passphrase remembered. It is never
//! returned and never named in an error.

use std::path::{Path, PathBuf};

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::DataTable;
use octa::data::transform::{PSEUDO_DEFAULT_PREFIX, code_columns};

use crate::mcp::OctaMcpServer;

use super::{ToolContext, read_with_registry};

pub const DESCRIPTION: &str = "Replace the values of chosen columns by codes such as \
TDZAFJ-04817 and write the result, keeping a key file that turns the codes back with \
`restore_values`. All columns share one key, so one value gets one code everywhere. `key_file` is \
a zip protected with AES-256; an existing one is refused unless `extend_key` is true, which keeps \
its codes and adds new ones. The key's password comes from the environment variable named in \
`password_env`, never from the conversation; leave it out in Octa's own assistant when the user \
had the key file's password remembered. Never ask for the password. Use `anonymize` when nobody \
needs the real values back. Database files are not valid sources or targets.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the source file. It is not changed unless `output_path` names it.
    pub path: PathBuf,
    /// Names of the columns whose values become codes.
    pub columns: Vec<String>,
    /// Where the key is written (and read, with `extend_key`), e.g. `people-key.csv.zip`.
    pub key_file: PathBuf,
    /// Name of the environment variable holding the key file's password. Never the password itself.
    #[serde(default)]
    pub password_env: Option<String>,
    /// What the codes start with. Default `TDZAFJ`. `extend_key` keeps the key's own.
    #[serde(default)]
    pub prefix: Option<String>,
    /// Keep the codes of the existing `key_file` and add new ones to it.
    #[serde(default)]
    pub extend_key: bool,
    /// Where to write the table with the codes; the format follows its extension.
    pub output_path: PathBuf,
    /// Lift the streaming initial-load cap so every row is read and coded.
    #[serde(default)]
    pub unlimited: bool,
}

/// The password of `key_file`: from the variable the caller named, else, in
/// the app's assistant only, from the keyring.
pub(super) fn key_password(
    ctx: &ToolContext,
    key_file: &Path,
    password_env: Option<&str>,
) -> anyhow::Result<String> {
    if let Some(var) = password_env {
        return std::env::var(var)
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow::anyhow!("environment variable {var} is not set or is empty"));
    }
    ctx.cloud_settings
        .as_ref()
        .and_then(|s| {
            let id = octa::formats::decrypt::keyring_id(key_file);
            octa::ui::settings::secrets::get_key_for(&id, None, s)
        })
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no password for {}. Name the environment variable that holds it in password_env, \
                 or have the user remember it in Octa (Data > Pseudonymise, Remember)",
                key_file.display()
            )
        })
}

/// The file, read whole, and the indices of `columns`.
pub(super) fn whole_table(
    ctx: &ToolContext,
    path: &Path,
    columns: &[String],
) -> anyhow::Result<(DataTable, Vec<usize>)> {
    anyhow::ensure!(!columns.is_empty(), "columns must not be empty");
    ctx.ensure_readable(path)?;
    let table = read_with_registry(path, None)?;
    anyhow::ensure!(
        table.db_meta.is_none(),
        "database files (SQLite/DuckDB/GeoPackage) are not valid sources"
    );
    // A capped read would write a file holding only the rows that were read.
    anyhow::ensure!(
        !table.is_partial(),
        "only part of {} was read; pass unlimited: true to take every row",
        path.display()
    );
    let cols = columns
        .iter()
        .map(|c| table.column_index(c))
        .collect::<anyhow::Result<_>>()?;
    Ok((table, cols))
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));
    let key_file = ctx.resolve_write_path(&p.key_file)?;
    let password = key_password(ctx, &key_file, p.password_env.as_deref())?;
    let (mut table, cols) = whole_table(ctx, &p.path, &p.columns)?;
    let coded = code_columns(
        &mut table,
        &cols,
        p.prefix.as_deref().unwrap_or(PSEUDO_DEFAULT_PREFIX),
        &key_file,
        &password,
        p.extend_key,
    )?;
    let output = ctx.write_transformed(&p.output_path, &table)?;
    Ok(json!({
        "rows_written": table.row_count(),
        "cells_coded": coded.cells,
        "new_codes": coded.new_codes,
        "key_file": key_file.display().to_string(),
        "output": output,
    }))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("pseudonymize failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "pseudonymize_tests.rs"]
mod tests;
