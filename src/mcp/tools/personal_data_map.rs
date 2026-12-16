//! MCP tool: `personal_data_map` - the columns that look like personal data
//! across databases, cloud folders and local folders. Answers with the plan
//! unless confirmed; in the Assistant the user confirms in a window.
//! Read-only.

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::pii_map;
use octa::data::sources::{CancelSlot, Watch, stop_on, summary_lines};
use octa::i18n::t;
use octa::ui::settings::AppSettings;

use crate::mcp::OctaMcpServer;

use super::places::{self, DbPlace};
use super::{ToolContext, table_to_json};

pub const DESCRIPTION: &str = "Personal data map: read the first rows of every table and file \
in saved database connections (`databases`), cloud folders (`cloud`, URLs) and folders on \
this computer (`folders`), and list the columns that look like personal data. `findings` has \
one row per column (where, kind, how many sampled values matched, confidence, found by name, \
values or both); `checked` lists every table and file and whether it was read. Emails, \
phones, IP addresses, cards, IBANs, social security numbers, birth dates, postcodes and \
gender are found by name or values; names, countries and addresses by their column name \
only. `sample_rows` sets the rows per \
table (default: the user's Settings, 1,000; 0 reads every row). Without `confirm: true` \
nothing runs: the answer is the plan. Show it to the user and call again with `confirm: \
true` once they agree. In the Octa app the user is asked in a window instead. For one file \
use `detect_pii`. Read-only.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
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
    /// Rows read per table and file; 0 for every row. Default: Settings.
    #[serde(default)]
    pub sample_rows: Option<usize>,
    /// Run it. Without it the answer is only the plan.
    #[serde(default)]
    pub confirm: bool,
    /// Rows of each answer table; 0 for all. Default: the server's row limit.
    #[serde(default)]
    pub limit: Option<usize>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if p.databases.is_empty() && p.cloud.is_empty() && p.folders.is_empty() {
        anyhow::bail!("name at least one place in `databases`, `cloud` or `folders`");
    }
    let sample = match p.sample_rows {
        Some(0) => None,
        Some(n) => Some(n),
        None => ctx
            .cloud_settings
            .clone()
            .unwrap_or_else(AppSettings::load)
            .pii_map_sample(),
    };
    let dbs = places::db_picks(ctx, &p.databases)?;
    let folders = places::folder_picks(&p.cloud, &p.folders, p.subfolders);
    let cancel = places::cancel(ctx);
    places::with_reach(ctx, |reach| {
        let plan = pii_map::plan(sample, &dbs, &folders, reach, &cancel)?;
        if let Some(answer) = places::refused(ctx, &plan, summary_lines(&plan), p.confirm)? {
            return Ok(answer);
        }
        let slot = CancelSlot::default();
        let stop = stop_on(&cancel);
        let watch = Watch {
            progress: &|_, _, _| {},
            stop: &stop,
            slot: &slot,
        };
        let map = pii_map::run(&plan, reach, &watch);
        // A sample is not a file read in part; `checked` says what was read.
        octa::formats::partial_reads::take();
        let cap = ctx.resolve_row_cap(p.limit);
        Ok(json!({
            "ran": true,
            "findings": table_to_json(&map.findings, cap, ctx.cell_byte_cap),
            "checked": table_to_json(&map.checked, cap, ctx.cell_byte_cap),
            "problems": map.problems(),
            "note": t("pii_map.name_only"),
        }))
    })
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("personal_data_map failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}

#[cfg(test)]
#[path = "personal_data_map_tests.rs"]
mod tests;
