//! What the run tools (`database_overview`, `search_sources`,
//! `personal_data_map`) share: the places they take, how they reach them,
//! and the question before they start.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Deserialize;
use serde_json::{Value, json};

use octa::data::folder_compare::scan::{FolderSource, Root, cloud_prefix};
use octa::data::sources::{
    DbPick, FileLimits, FolderPick, Reach, RunPlan, known_extensions, summary_json,
};
use octa::db::DbConnection;
use octa::ui::settings::AppSettings;

use super::ToolContext;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DbPlace {
    /// Saved connection name (or id), see `list_db_connections`.
    pub connection: String,
    /// The catalog, required on Trino, Snowflake, Databricks and BigQuery
    /// and an error elsewhere.
    #[serde(default)]
    pub catalog: Option<String>,
    /// Schemas to read. Empty: every schema of the connection or catalog.
    #[serde(default)]
    pub schemas: Vec<String>,
}

/// The databases as picks: each a saved connection the user consented to,
/// with its catalog on a catalog engine.
pub fn db_picks(ctx: &ToolContext, places: &[DbPlace]) -> anyhow::Result<Vec<DbPick>> {
    let mut picks = Vec::new();
    for place in places {
        let conn = ctx.find_db_connection(&place.connection)?;
        if conn.engine.has_catalogs() && place.catalog.is_none() {
            anyhow::bail!(
                "{} keeps its schemas in catalogs: set `catalog` \
                 (list_db_tables without a catalog lists them)",
                conn.name
            );
        }
        octa::db::reject_catalog(conn.engine, place.catalog.as_deref())?;
        picks.push(DbPick {
            conn,
            catalog: place.catalog.clone(),
            schemas: place.schemas.clone(),
        });
    }
    Ok(picks)
}

/// Cloud URLs, then local paths, as picks.
pub fn folder_picks(cloud: &[String], folders: &[String], subfolders: bool) -> Vec<FolderPick> {
    let cloud = cloud.iter().map(|u| FolderPick {
        root: Root::Url(u.clone()),
        label: u.clone(),
        subfolders,
    });
    let local = folders.iter().map(|f| FolderPick {
        root: Root::Local(PathBuf::from(f)),
        label: f.clone(),
        subfolders,
    });
    cloud.chain(local).collect()
}

/// The turn's Stop in the Assistant; over MCP a flag nobody sets.
pub fn cancel(ctx: &ToolContext) -> Arc<AtomicBool> {
    ctx.run_gate
        .as_ref()
        .map(|g| g.cancel())
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)))
}

/// Call `f` with what a run needs. Databases go through the saved,
/// consented connections; cloud folders through the sandbox-aware
/// resolver; local folders only where the sandbox admits them.
pub fn with_reach<R>(ctx: &ToolContext, f: impl FnOnce(&Reach) -> R) -> R {
    let settings = ctx.cloud_settings.clone().unwrap_or_else(AppSettings::load);
    let connect = |c: &DbConnection| ctx.db_connect(c);
    let open = |root: &Root| -> anyhow::Result<FolderSource> {
        match root {
            Root::Url(url) => {
                let (provider, loc) = ctx.cloud_provider_for(url)?;
                Ok(FolderSource::Cloud {
                    provider,
                    prefix: cloud_prefix(&loc.key),
                    parallel: ctx.cloud_parallel(&[url]),
                })
            }
            Root::Local(path) => {
                ctx.ensure_readable(path)?;
                if !path.is_dir() {
                    anyhow::bail!("{} is not a folder", path.display());
                }
                Ok(FolderSource::Local(path.clone()))
            }
            Root::Saved { .. } => anyhow::bail!("name a cloud folder by its URL"),
        }
    };
    f(&Reach {
        connect: &connect,
        open: &open,
        known: known_extensions(&settings),
        limits: FileLimits::from_settings(&settings),
    })
}

/// Whether the run may start: the Assistant's window, else `confirm`.
/// `Some` is the answer to give instead of running.
pub fn refused(
    ctx: &ToolContext,
    plan: &RunPlan,
    lines: Vec<String>,
    confirm: bool,
) -> anyhow::Result<Option<Value>> {
    let start = match &ctx.run_gate {
        Some(gate) => gate.ask(lines)?,
        None => confirm,
    };
    if start {
        return Ok(None);
    }
    let note = if ctx.run_gate.is_some() {
        "The user did not start the run. Do not ask again unless the user does."
    } else {
        "Nothing was run. Show this plan to the user and call again with confirm: true \
         once they agree."
    };
    Ok(Some(
        json!({ "ran": false, "plan": summary_json(plan), "note": note }),
    ))
}
