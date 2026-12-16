//! MCP tool: `search_sources` - search databases, cloud folders and local
//! folders at once. Answers with the plan unless confirmed; in the
//! Assistant the user confirms in a window. Read-only.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::source_search;
use octa::data::sources::{CancelSlot, Find, Watch, stop_on};

use crate::mcp::OctaMcpServer;

use super::places::{self, DbPlace};
use super::{ToolContext, table_to_json};

pub const DESCRIPTION: &str = "Search many places at once for text, in every column of every \
table: saved database connections (`databases`), cloud folders (`cloud`, as s3://, az:// or \
gs:// URLs) and folders on this computer (`folders`), with `subfolders` to go deeper. `mode` \
is `plain` (default, ignores case), `wildcard` (`*`, `?`) or `regex`, which cannot run on a \
database server and is refused with `databases`. Databases that can search on their server \
do; the others, and files, are read up to the row cap (`unlimited` lifts it) and searched \
here, and `problems` names everything searched only in part. At most 1,000 hits per table or \
file and 10,000 in all. Without `confirm: true` nothing runs: the answer is the plan. Show it \
to the user and call again with `confirm: true` once they agree. In the Octa app the user is \
asked in a window instead. For one file use `search`. Read-only.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// The text to look for.
    pub query: String,
    /// How to match.
    #[serde(default)]
    pub mode: super::search::Mode,
    /// Saved database connections, catalogs and schemas.
    #[serde(default)]
    pub databases: Vec<DbPlace>,
    /// Cloud folders as URLs.
    #[serde(default)]
    pub cloud: Vec<String>,
    /// Folders on this computer.
    #[serde(default)]
    pub folders: Vec<String>,
    /// Read the subfolders of every cloud and local folder too.
    #[serde(default)]
    pub subfolders: bool,
    /// Run it. Without it the answer is only the plan.
    #[serde(default)]
    pub confirm: bool,
    /// Hits in the answer; 0 for all. Default: the server's row limit.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Read every row of tables and files that are searched here, not only
    /// the first `initial_load_rows`.
    #[serde(default)]
    pub unlimited: bool,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    let _g = p
        .unlimited
        .then(|| octa::formats::InitialLoadRowsGuard::new(usize::MAX));
    if p.query.trim().is_empty() {
        anyhow::bail!("query must not be empty");
    }
    if p.databases.is_empty() && p.cloud.is_empty() && p.folders.is_empty() {
        anyhow::bail!("name at least one place in `databases`, `cloud` or `folders`");
    }
    let find = Find {
        text: p.query.clone(),
        mode: p.mode.to_search_mode(),
    };
    let dbs = places::db_picks(ctx, &p.databases)?;
    let folders = places::folder_picks(&p.cloud, &p.folders, p.subfolders);
    let cancel = places::cancel(ctx);
    places::with_reach(ctx, |reach| {
        let plan = source_search::plan(&find, &dbs, &folders, reach, &cancel)?;
        let lines = source_search::summary(&plan, &find);
        if let Some(answer) = places::refused(ctx, &plan, lines, p.confirm)? {
            return Ok(answer);
        }
        let slot = CancelSlot::default();
        let stop = stop_on(&cancel);
        let watch = Watch {
            progress: &|_, _, _| {},
            stop: &stop,
            slot: &slot,
        };
        let mut hits = Vec::new();
        let done = source_search::run(&plan, &find, reach, &watch, &mut |h| hits.extend(h));
        // The run's own notes say what was searched in part.
        octa::formats::partial_reads::take();
        Ok(json!({
            "ran": true,
            "hit_count": done.hits,
            "capped": done.capped,
            "hits": table_to_json(
                &source_search::hits_table(&hits),
                ctx.resolve_row_cap(p.limit),
                ctx.cell_byte_cap,
            ),
            "problems": done.problems(),
        }))
    })
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("search_sources failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "search_sources_tests.rs"]
mod tests;
