//! MCP tool: `list_objects` - list one folder level of a cloud bucket
//! (S3/Azure/GCS) by URL. Read-only.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::OctaMcpServer;

use super::ToolContext;

pub const DESCRIPTION: &str = "List a cloud object store by URL: \
`s3://bucket/prefix`, `az://container/prefix`, or `gs://bucket/prefix` (an empty/absent prefix \
lists the bucket root). Default: one folder level. Pass `recursive: true` to flatten everything \
under the prefix (no folder entries; capped at 100,000 objects, `truncated: true` when hit). \
Returns `objects` as an array of `{name, key, url, is_folder, size, modified, etag, version}`; \
folders (common prefixes) have `is_folder: true`. Pass `versions: true` with the URL of one file \
to list the versions its bucket keeps instead (S3, Azure, Google Cloud with versioning on), newest \
first, as `versions: [{id, modified, size, current}]`; copy one back with `copy_object`'s \
`version`. Open a listed file with `read_table` \
(or any read tool) by passing its `url` as the `path`. Credentials: the MCP/CLI server uses ambient \
credentials (AWS_* env, a cached SSO session, Azure CLI login, or Google application-default \
credentials); the in-app assistant uses your saved cloud connections.";

/// Recursive-listing cap, mirroring the GUI inventory's.
const RECURSIVE_CAP: usize = 100_000;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Cloud URL to list, e.g. `s3://my-bucket/data/` or `gs://bucket` for the
    /// root. Schemes: `s3://`, `az://`, `gs://`.
    pub url: String,
    /// When true, list everything under the prefix recursively (flat, files
    /// only, capped at 100,000 objects). Default false: one folder level.
    #[serde(default)]
    pub recursive: Option<bool>,
    /// When true, `url` names one file and the answer lists the versions
    /// its bucket keeps of it, newest first.
    #[serde(default)]
    pub versions: Option<bool>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if p.url.trim().is_empty() {
        anyhow::bail!("`url` is required (e.g. s3://bucket/prefix)");
    }
    let (provider, loc) = ctx.cloud_provider_for(&p.url)?;
    if p.versions == Some(true) {
        if loc.key.is_empty() || loc.key.ends_with('/') {
            anyhow::bail!(
                "`versions` lists the versions of one file; {} is a folder",
                p.url
            );
        }
        let versions: Vec<Value> = provider
            .versions(&loc.key)?
            .into_iter()
            .map(|v| {
                json!({
                    "id": v.id,
                    "modified": v.modified.map(|m| m.to_rfc3339()),
                    "size": v.size,
                    "current": v.is_latest,
                })
            })
            .collect();
        return Ok(json!({ "url": p.url, "count": versions.len(), "versions": versions }));
    }
    let (entries, truncated) = if p.recursive == Some(true) {
        provider.list_recursive(&loc.key, RECURSIVE_CAP)?
    } else {
        (provider.list(&loc.key)?, false)
    };
    let objects: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "name": e.name,
                "key": e.key,
                "url": loc.url_for(&e.key),
                "is_folder": e.is_prefix,
                "size": e.size,
                "modified": e.modified.map(|m| m.to_rfc3339()),
                "etag": e.etag,
                "version": e.version,
            })
        })
        .collect();
    Ok(json!({
        "url": p.url,
        "count": objects.len(),
        "truncated": truncated,
        "objects": objects,
    }))
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("list_objects failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "list_objects_tests.rs"]
mod tests;
