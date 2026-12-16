//! MCP tool: `sepa_transfer` - the rows of a table as a SEPA credit transfer
//! file (pain.001) for online banking. Same engine as the GUI's File > SEPA
//! transfer file... and `--sepa`.
//!
//! A **write** tool: it is in `WRITE_TOOL_NAMES`, removed under
//! `--mcp-read-only`, and bails on a read-only context.

use std::path::PathBuf;

use rmcp::ErrorData as McpError;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::reference::Pick;
use octa::data::sepa::{Debtor, SepaSpec, Version, build, format_amount};

use crate::mcp::OctaMcpServer;

use super::{ToolContext, source_from};

pub const DESCRIPTION: &str = "Write the rows of a table as payments into a SEPA credit \
transfer file (ISO 20022 pain.001, euro only) that online banking imports. One payment per row \
from the columns `name`, `iban` and `amount` (plus optional `bic`, `reference` or one \
`reference_text` for all, and `end_to_end`), paid from `debtor_iban`. Every row is checked \
first: IBAN check digits, BIC shape, amounts above zero with at most two decimals, name and \
reference lengths. With any problem nothing is written and every problem comes back with its \
row number. Rows with no name, IBAN and amount are skipped. `version` is `09` (default) or `03`.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct Params {
    /// Path to the source file. Omit when `open_tab` is set.
    #[serde(default)]
    pub path: PathBuf,

    /// Operate on an open GUI tab instead of a file. Pass the tab's name, or
    /// `@active` for the currently active tab.
    #[serde(default)]
    pub open_tab: Option<String>,

    /// For multi-table sources, the specific table to read.
    #[serde(default)]
    pub table: Option<String>,

    /// Where to write the XML file.
    pub out_path: String,

    /// The column with each payee's name.
    pub name: String,

    /// The column with each payee's IBAN.
    pub iban: String,

    /// The column with each amount, in euros.
    pub amount: String,

    /// The column with each payee's BIC, when the bank wants one.
    #[serde(default)]
    pub bic: Option<String>,

    /// The column with each payment's reference (up to 140 characters).
    #[serde(default)]
    pub reference: Option<String>,

    /// One reference for every payment, instead of `reference`.
    #[serde(default)]
    pub reference_text: Option<String>,

    /// The column with each payment's end-to-end ID (up to 35 characters).
    #[serde(default)]
    pub end_to_end: Option<String>,

    /// The account holder the money leaves.
    pub debtor_name: String,

    /// The IBAN the money leaves.
    pub debtor_iban: String,

    /// The BIC of the paying bank, when it wants one.
    #[serde(default)]
    pub debtor_bic: Option<String>,

    /// Execution date, `YYYY-MM-DD`. Default today.
    #[serde(default)]
    pub date: Option<String>,

    /// `09` (pain.001.001.09, default) or `03`.
    #[serde(default)]
    pub version: Option<String>,
}

pub fn run(ctx: &ToolContext, p: &Params) -> anyhow::Result<Value> {
    if ctx.read_only {
        anyhow::bail!("sepa_transfer writes files and this server is read-only");
    }
    let out = ctx.resolve_write_path(std::path::Path::new(&p.out_path))?;
    if p.reference.is_some() && p.reference_text.is_some() {
        anyhow::bail!("give `reference` or `reference_text`, not both");
    }
    let version = match p.version.as_deref() {
        None => Version::default(),
        Some(v) => Version::parse(v).ok_or_else(|| anyhow::anyhow!("`version` takes 09 or 03"))?,
    };
    let now = chrono::Local::now().naive_local();
    let execution = match p.date.as_deref() {
        None => now.date(),
        Some(d) => chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("`date` takes YYYY-MM-DD"))?,
    };

    // Paying part of a file would be worse than paying none of it.
    let _whole = octa::formats::InitialLoadRowsGuard::new(usize::MAX);
    let source = source_from(&p.open_tab, &p.path, &p.table);
    let table = ctx.resolve(&source)?;
    if table.is_partial() {
        anyhow::bail!("the table was read only in part, so no file was written");
    }
    let col = |name: &str| table.column_index(name).map(Pick::Column);
    let spec = SepaSpec {
        debtor: Debtor {
            name: p.debtor_name.clone(),
            iban: p.debtor_iban.clone(),
            bic: p.debtor_bic.clone().unwrap_or_default(),
        },
        execution,
        version,
        name: col(&p.name)?,
        iban: col(&p.iban)?,
        amount: col(&p.amount)?,
        bic: p.bic.as_deref().map(col).transpose()?,
        reference: match (&p.reference, &p.reference_text) {
            (Some(c), _) => Some(col(c)?),
            (None, Some(text)) => Some(Pick::Fixed(text.clone())),
            (None, None) => None,
        },
        end_to_end: p
            .end_to_end
            .as_deref()
            .map(|c| table.column_index(c))
            .transpose()?,
    };
    let rows: Vec<usize> = (0..table.row_count()).collect();
    match build(&table, &rows, &spec, now) {
        Err(problems) => Ok(json!({
            "written": false,
            "problems": problems
                .iter()
                .map(|p| json!({ "row": p.row, "problem": p.text() }))
                .collect::<Vec<_>>(),
        })),
        Ok(built) => {
            std::fs::write(&out, &built.xml)?;
            Ok(json!({
                "written": true,
                "path": out.display().to_string(),
                "version": version.id(),
                "payments": built.payments,
                "total_eur": format_amount(built.total_cents),
            }))
        }
    }
}

pub async fn handle(server: &OctaMcpServer, p: Params) -> Result<CallToolResult, McpError> {
    let ctx = server.tool_context();
    let payload = tokio::task::spawn_blocking(move || super::say_if_partial(|| run(&ctx, &p)))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e:#}"), None))?
        .map_err(|e| McpError::invalid_params(format!("sepa_transfer failed: {e:#}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(
        payload.to_string(),
    )]))
}
