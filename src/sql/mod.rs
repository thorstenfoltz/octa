//! In-memory SQL execution against `DataTable`s via DuckDB.
//!
//! Two surfaces live here:
//!
//! - [`run_query`] is the one-shot entry point: open a fresh in-memory
//!   DuckDB connection, register the caller's `DataTable` as the table
//!   `data`, execute one statement, tear the connection down. The CLI
//!   `--sql` action, the MCP `run_sql` single-file mode and the GUI's
//!   one-off analyses (pivot, time series, ...) call it; the SQL panel keeps
//!   a workspace per tab instead.
//!
//! - [`SqlWorkspace`] is the persistent multi-table surface: a single
//!   connection holds the user's `data` table plus any number of
//!   additional tables (loaded from any supported format via
//!   `FormatRegistry`) and zero or more ATTACH-ed DuckDB/SQLite databases.
//!   JOINs across heterogeneous sources, schema-qualified queries, and
//!   write-back to a real DB file all live on the workspace.
//!
//! Internally `run_query` is a one-line wrapper that builds a workspace,
//! registers `data`, and calls `execute`. There is no separate execution
//! path: everything goes through [`SqlWorkspace`].

mod engine;
pub mod explain;
pub mod format;
pub mod history;
pub mod library;
pub mod problems;
mod workspace;

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;

use crate::data::DataTable;

/// Settings > SQL > Compare dates and times by the moment. Process-wide, like
/// `data::times::detect_on_open`: the GUI sets it at start and on Apply, the
/// CLI and the MCP server from settings.toml. Read where SQL somebody wrote
/// gets its workspace ([`SqlWorkspace::set_by_moment`]), never by the queries
/// Octa builds itself.
static BY_MOMENT: AtomicBool = AtomicBool::new(false);

pub fn by_moment() -> bool {
    BY_MOMENT.load(Ordering::Relaxed)
}

pub fn set_by_moment(on: bool) {
    BY_MOMENT.store(on, Ordering::Relaxed);
}

pub use engine::{
    QueryKind, QueryOutcome, first_keyword, has_inner_semicolon, is_mutation, quote_ident,
    renamed_columns, renamed_note, sql_column_names, statement_start,
};
pub(crate) use engine::{cell_to_value, query_table};
pub use workspace::{
    AttachKind, AttachedTable, Attachment, ColumnInspection, DataFeed, FileAttached, ImportSink,
    ImportedTable, JobQuery, JobStop, LibrariesUsed, LibraryUse, PagedResult, RegisteredTable,
    RunDone, SqlWorkspace, TableInspection, TableOrigin, WriteMode, WriteReport, WriteTarget,
    attach_live, dedupe_sql_name, duckdb_attach, library_notes, library_pushed, sanitize_sql_name,
};

/// Keep the persistent DuckDB secrets of this computer
/// (`~/.duckdb/stored_secrets`, made with the DuckDB command line) out of a
/// session that runs SQL Octa did not write, or Octa's own private reads: an
/// agent's SQL would reach those buckets with the user's keys, past every
/// saved connection's Allow writes and Ask before the Assistant uses it.
/// Must run before anything in the session touches a secret; DuckDB refuses
/// the setting after that.
pub fn forbid_stored_secrets(conn: &duckdb::Connection) -> Result<()> {
    conn.execute_batch("SET allow_persistent_secrets = false")
        .map_err(|e| anyhow::anyhow!("keeping DuckDB's stored secrets out: {e}"))
}

/// Execute `query` against `table`, returning a classified outcome.
/// The table is exposed in SQL as `data`. Identifiers in the schema are
/// quoted, so column names with spaces or punctuation are preserved.
///
/// On mutations the returned table is re-stamped with the source table's
/// schema, `source_path`, `format_name`, and (for DB-backed sources) a
/// fresh `db_meta` snapshot so the GUI's mutation flow can replace the
/// active table and have a follow-up Save still know which DB row identity
/// to diff against.
///
/// Every analysis Octa builds its own SQL for runs here (pivot, time series,
/// Summary, cohorts), so a float column whose values fit a decimal is summed as
/// that decimal: by the digits it shows, never with float noise.
pub fn run_query(table: &DataTable, query: &str) -> Result<QueryOutcome> {
    let mut ws = SqlWorkspace::new()?;
    ws.set_active_table_summing(table)?;
    let mut outcome = ws.execute(query)?;
    if outcome.kind == QueryKind::Mutation && outcome.created.is_none() {
        if outcome.table.columns.len() == table.columns.len() {
            outcome.table.columns = table.columns.clone();
        }
        outcome.table.source_path = table.source_path.clone();
        outcome.table.format_name = table.format_name.clone();
        outcome.table.source_charset = table.source_charset;
        outcome.table.source_layout = table.source_layout;
        outcome.table.structural_changes = true;
        if let Some(meta) = table.db_meta.as_ref() {
            let row_count = outcome.table.row_count();
            outcome.table.db_meta = Some(crate::data::DbRowMeta {
                table_name: meta.table_name.clone(),
                schema: meta.schema.clone(),
                row_tags: vec![None; row_count],
                original: meta.original.clone(),
                original_columns: meta.original_columns.clone(),
                is_view: meta.is_view,
            });
        }
    }
    Ok(outcome)
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
