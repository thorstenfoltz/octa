//! Shared helpers for MCP tool handlers. Each tool lives in its own
//! submodule so adding one is a drop-in (write the file, add it to the
//! `mod` list here, add a wrapper method to `OctaMcpServer`).

pub mod anonymize;
pub mod apply_recipe;
pub mod bands;
pub mod batch_convert;
pub mod calculate_column;
pub mod cell_history;
pub mod check_references;
pub mod check_rules;
pub mod classify_rows;
pub mod cohort_table;
pub mod compare_distributions;
pub mod compare_folders;
pub mod compare_schemas;
pub mod consent;
pub mod convert;
pub mod convert_units;
pub mod copy_db_table;
pub mod copy_object;
pub mod correlation;
pub mod count_rows;
/// Chat-only (rendered from chat dispatch, not registered with the MCP server).
pub mod create_chart;
pub mod create_report;
pub mod data_drift;
pub mod database_overview;
pub mod db_relationships;
pub mod dedupe;
pub mod delete_object;
pub mod describe_file;
pub mod diagnose_join;
pub mod diff_tables;
/// Chat-only (rendered from chat dispatch, not registered with the MCP server).
pub mod edit_open_tab;
pub mod edit_table;
pub mod export_db_tables;
pub mod export_schema;
pub mod find_duplicates;
pub mod find_lookups;
pub mod find_overlaps;
pub mod forecast;
pub mod funnel;
pub mod fuzzy_duplicates;
pub mod fuzzy_join;
pub mod generate_test_data;
pub mod grep_files;
pub mod harmonise_schemas;
pub mod hash_columns;
pub mod impute;
pub mod join;
pub mod list_api_connections;
pub mod list_db_connections;
pub mod list_db_tables;
pub mod list_libraries;
pub mod list_objects;
pub mod list_tables;
pub mod merge_tables;
pub mod move_object;
pub mod outliers;
pub mod partition;
pub mod personal_data_map;
pub mod pii;
pub mod pivot;
pub mod places;
pub mod profile;
pub mod pseudonymize;
pub mod quality_report;
pub mod query_api;
pub mod query_db;
pub mod read_table;
/// Chat-only (rendered from chat dispatch, not registered with the MCP server).
pub mod read_text;
pub mod reference_data;
pub mod resample;
pub mod restore_values;
pub mod rfm;
pub mod rolling_window;
pub mod run_gate;
pub mod run_sql;
pub mod sample;
pub mod schema;
pub mod schema_drift;
pub mod search;
pub mod search_sources;
pub mod seasonality;
pub mod sepa_transfer;
pub mod spatial_join;
pub mod suggest_join_keys;
pub mod sync_sql;
pub mod tail;
pub mod transform_columns;
pub mod union;
pub mod unique_columns;
pub mod validate_schema;
pub mod value_frequency;
pub mod value_shapes;
pub mod write_db_table;
pub mod write_table;
/// Chat-only (rendered from chat dispatch, not registered with the MCP server).
pub mod write_text;
pub mod write_workbook;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use octa::data::{CellValue, ColumnInfo, DataTable, hex_decode};

/// A snapshot of an open GUI tab's table. Handed to the in-GUI chat agent so
/// tools can read in-memory (possibly edited) data from a worker thread
/// without borrowing `TabState`. The MCP server always builds an empty list,
/// so its behaviour is unchanged.
#[derive(Clone)]
pub struct TableSnapshot {
    /// Stable handle for this tab within a turn (e.g. `"#1"`), so tabs that
    /// share a display name are still unambiguously addressable.
    pub handle: String,
    /// Tab title shown in the GUI (used to address the tab by name).
    pub display_name: String,
    /// The file the tab was loaded from, if any (unsaved tabs have none).
    pub source_path: Option<String>,
    /// A clone of the tab's table with edits already materialised.
    pub table: DataTable,
    /// Set when the tab is in **large-file mode**, where `table` holds one
    /// page read from disk rather than the file. See [`SnapshotWindow`].
    pub window: Option<SnapshotWindow>,
    /// The GUI would turn an edit to this tab down right now (`tab_is_readonly`).
    pub read_only: bool,
    /// Set when the tab holds only part of a database table. See [`SnapshotDb`].
    pub db: Option<SnapshotDb>,
}

/// The server table a database tab holds the first pages of.
///
/// Such a tab loads a page at a time, and its `total_rows` is only a "more may
/// exist" flag, so `is_partial` says no. Handing its rows to a tool as the table
/// answered "what is the average" from the first 100 rows and said nothing about
/// it. The table can be billions of rows on a warehouse, so it is never fetched:
/// the tools that can run as SQL on the server do ([`ToolContext::db_tab`]), and
/// the rest answer from the loaded rows and say so.
#[derive(Clone, Debug)]
pub struct SnapshotDb {
    /// `schema.table`, for the model to read.
    pub table: String,
    /// The saved connection's name, for the model to pass to `query_db`.
    pub connection: String,
    /// What the server can be asked about. `None` keeps tools on the loaded rows:
    /// unsaved edits, Run analyses on the database off, an engine that does not
    /// take them (SQLite), or the connection is gone.
    pub source: Option<octa::db::pushdown::ServerSource>,
    /// The tab has unsaved edits, so its rows are ones the server does not have.
    /// Tools then stay on those rows, or an edit would vanish from every answer.
    pub edited: bool,
}

/// Which slice of a file a large-file tab currently holds.
///
/// A large-file tab's `DataTable` is one `LARGE_PAGE_ROWS` window that moves as
/// the user scrolls, so handing it to a tool as if it were the table made
/// "explain this file" describe 2,000 rows of a billion-row file and say
/// nothing about it. Every reader of a snapshot has to decide what to do with a
/// window; `ToolContext::resolve` reads the file instead, and
/// `open_tab_summaries` reports the real size.
#[derive(Clone, Copy, Debug)]
pub struct SnapshotWindow {
    /// Index of the window's first row within the file.
    pub offset: usize,
    /// Rows in the window (`table.row_count()` unless the file ends sooner).
    pub len: usize,
    /// Rows in the whole file.
    pub total: usize,
}

/// A resolved live-tab edit op: values are already computed/literal so the UI
/// thread applies it without touching DuckDB or the model.
#[derive(Debug, Clone)]
pub enum ResolvedOp {
    AddColumn {
        name: String,
        type_name: String,
        values: Vec<CellValue>,
    },
    InsertRows {
        at: Option<usize>,
        rows: Vec<Vec<CellValue>>,
    },
    SetCells(Vec<(usize, usize, CellValue)>),
    DeleteRows(Vec<usize>),
    /// Drop columns by (already-resolved) index. Applied highest-index-first.
    DropColumns(Vec<usize>),
    /// Reorder rows by `(column index, ascending)` keys, most significant
    /// first. Queued last within a batch, because it permutes rows and every
    /// other op addresses them by index.
    SortRows(Vec<(usize, bool)>),
}

impl ResolvedOp {
    /// Apply this op to `table` through the normal undoable mutators.
    ///
    /// The one place an op turns into table mutations: the assistant's
    /// auto-apply drain and the Plan-mode apply both call this, so a plan can
    /// never diverge from what applying the same ops directly would do. Each
    /// mutator pushes its own undo action; callers group them with
    /// [`DataTable::coalesce_undo_since`].
    pub fn apply_to(&self, table: &mut DataTable, order: octa::data::TextOrder) {
        match self {
            ResolvedOp::AddColumn {
                name,
                type_name,
                values,
            } => {
                let idx = table.col_count();
                table.insert_column(idx, name.clone(), type_name.clone());
                for (r, v) in values.iter().enumerate() {
                    if r < table.row_count() {
                        table.set(r, idx, v.clone());
                    }
                }
            }
            ResolvedOp::InsertRows { at, rows } => {
                for row in rows {
                    let at_i = at
                        .unwrap_or_else(|| table.row_count())
                        .min(table.row_count());
                    table.insert_row(at_i);
                    for (c, v) in row.iter().enumerate() {
                        table.set(at_i, c, v.clone());
                    }
                }
            }
            ResolvedOp::SetCells(cells) => {
                for (r, c, v) in cells {
                    table.set(*r, *c, v.clone());
                }
            }
            ResolvedOp::DeleteRows(idxs) => {
                let mut sorted = idxs.clone();
                sorted.sort_unstable();
                sorted.dedup();
                for &i in sorted.iter().rev() {
                    if i < table.row_count() {
                        table.delete_row(i);
                    }
                }
            }
            ResolvedOp::DropColumns(idxs) => {
                let mut sorted = idxs.clone();
                sorted.sort_unstable();
                sorted.dedup();
                for &c in sorted.iter().rev() {
                    if c < table.col_count() {
                        table.delete_column(c);
                    }
                }
            }
            ResolvedOp::SortRows(keys) => {
                // The same call the Ask filter's sort makes, so a sort asked
                // for in prose and one asked for in chat land in the same
                // place. Marks and row tags travel with their rows;
                // `edit_open_tab` queues this last.
                table.sort_rows_by_columns(keys, order);
            }
        }
    }
}

/// One batched edit the chat agent wants applied to a live GUI tab. Pushed by
/// `edit_open_tab` (worker thread) and drained by `OctaApp` once per frame.
#[derive(Debug, Clone)]
pub struct PendingTabEdit {
    /// The tab's stable handle (`#1`, ...) at compute time.
    pub tab_handle: String,
    /// Row count of the snapshot the ops were computed against; the apply aborts
    /// if the live tab's row count no longer matches.
    pub snapshot_rows: usize,
    pub ops: Vec<ResolvedOp>,
}

/// Where a tool should read its primary table from. File sources go through
/// the format registry; tab sources clone an in-memory [`TableSnapshot`].
pub enum Source {
    /// A file on disk (optionally a named inner table for multi-table sources).
    Path {
        path: PathBuf,
        table: Option<String>,
    },
    /// A specific open tab, addressed by its display name.
    OpenTab(String),
    /// Whichever tab is currently active.
    ActiveTab,
}

/// Execution context shared by the MCP handlers and the in-GUI chat agent.
/// Carries the open-tab snapshots (empty for MCP) plus the row / cell caps a
/// tool applies to its response.
pub struct ToolContext {
    /// Snapshots of the open GUI tabs (empty when running under `--mcp`).
    pub open_tabs: Vec<TableSnapshot>,
    /// Index into `open_tabs` of the active tab, if any.
    pub active_tab: Option<usize>,
    /// Left by `resolve_snapshot` when a tool got only a database tab's loaded
    /// rows; the chat's `dispatch` puts it on that tool's result, whatever shape
    /// the result has.
    pub loaded_rows_note: std::sync::Mutex<Option<String>>,
    /// Default response row cap when a call omits `limit` (None = unlimited).
    pub default_row_limit: Option<usize>,
    /// Local files at least this big are **scanned in place** by the few tools
    /// that can answer without the rows, rather than materialised. `0` never
    /// streams. See [`ToolContext::scan_for`].
    pub large_file_min_bytes: usize,
    /// Per-cell byte cap for serialised responses (0 = unlimited).
    pub cell_byte_cap: usize,
    /// When set (the in-GUI chat agent), file access is sandboxed: reads are
    /// limited to [`Self::allowed_read_paths`] and writes are routed through
    /// [`Self::resolve_write_path`]. The MCP server / CLI leave this `false`.
    pub restrict_filesystem: bool,
    /// Canonicalised paths the chat agent may read from (the open tabs' source
    /// files). Ignored unless `restrict_filesystem`.
    pub allowed_read_paths: Vec<PathBuf>,
    /// Directory the chat agent writes exports into when the caller gives a
    /// bare/relative filename. `None` for MCP / CLI (no confinement).
    pub export_dir: Option<PathBuf>,
    /// Chat-only: when true (the profile's Allow writes on), `resolve_write_path` stops
    /// confining *absolute* paths to `export_dir` and `edit_table`/`edit_open_tab`
    /// may modify existing files. Bare/relative names still land in `export_dir`.
    /// MCP leaves this `false` (it has no sandbox).
    pub allow_existing_writes: bool,
    /// Permit schema-changing DuckDB/SQLite/GeoPackage saves (passed straight to
    /// `write_file_schema_aware`). Chat: the profile's Allow writes. MCP: read once at
    /// startup.
    pub allow_schema_changes: bool,
    /// Back up an existing file before modifying it in place.
    pub backup_before_modify: bool,
    /// Chat-only write-back channel: the live-tab edit tool pushes one batched
    /// `PendingTabEdit`; `OctaApp` drains it per frame. `None` for MCP.
    pub pending_tab_edits: Option<std::sync::Arc<std::sync::Mutex<Vec<PendingTabEdit>>>>,
    /// Chat-only cloud config: the live settings, used to match a cloud URL to a
    /// saved connection and resolve its credentials. `None` for MCP/CLI, which
    /// fall back to ambient credentials + an ephemeral connection from the URL.
    /// Held whole (not just the connections) so credential resolution - which
    /// can shell out to the cloud CLI - runs lazily on the worker, not the UI
    /// thread.
    pub cloud_settings: Option<octa::ui::settings::AppSettings>,
    /// Saved live-database connections (Settings -> Databases). Loaded once
    /// at server startup for MCP, from live settings for chat.
    pub db_connections: Vec<octa::db::DbConnection>,
    /// Saved REST/JSON API endpoints (Settings -> API endpoints). Tools may
    /// invoke one **by name**; they can never be handed a raw URL, so the set
    /// of hosts reachable from here is exactly the set a human saved.
    pub api_connections: Vec<octa::api::ApiConnection>,
    /// Saved libraries (Settings -> Libraries), named in `run_sql` queries.
    /// Loaded once at server startup for MCP, from live settings for chat.
    /// Nothing connects until a query names one.
    pub libraries: Vec<octa::sql::library::Library>,
    /// `--mcp-read-only`: refuse database mutations in `query_db` even when
    /// the connection itself allows writes. Chat leaves this `false`.
    pub read_only: bool,
    /// Chat only: asks the user before a saved connection is used (see
    /// `consent.rs`). `None` for the MCP server and the CLI.
    pub consent: Option<consent::ConsentGate>,
    /// Chat only: asks the user before a run over several places starts
    /// (`run_gate.rs`). `None` for the MCP server, where `confirm` decides.
    pub run_gate: Option<run_gate::RunGate>,
}

impl ToolContext {
    /// The user's answer before `target` is used; `Ok` without a gate.
    fn ask(&self, target: impl FnOnce() -> consent::ConsentTarget) -> anyhow::Result<()> {
        match &self.consent {
            Some(gate) => gate.check(target()),
            None => Ok(()),
        }
    }

    /// Context for the MCP server: no open tabs, caps from `AppSettings`, no
    /// filesystem sandbox (the CLI / MCP client is trusted).
    pub fn for_mcp(
        default_row_limit: Option<usize>,
        cell_byte_cap: usize,
        allow_schema_changes: bool,
        backup_before_modify: bool,
        db_connections: Vec<octa::db::DbConnection>,
        read_only: bool,
        large_file_min_bytes: usize,
    ) -> Self {
        Self {
            open_tabs: Vec::new(),
            active_tab: None,
            loaded_rows_note: Default::default(),
            default_row_limit,
            large_file_min_bytes,
            cell_byte_cap,
            restrict_filesystem: false,
            allowed_read_paths: Vec::new(),
            export_dir: None,
            allow_existing_writes: false,
            allow_schema_changes,
            backup_before_modify,
            pending_tab_edits: None,
            cloud_settings: None,
            db_connections,
            // Set by the caller that has them; `for_mcp`'s signature is
            // already long, and every existing call site would change.
            api_connections: Vec::new(),
            libraries: Vec::new(),
            read_only,
            consent: None,
            run_gate: None,
        }
    }

    /// What `query`'s library work needs: the saved libraries with the
    /// secrets of those `query` names, less any name in `exclude` (a one-off
    /// table of this call). `None` when there are no libraries, so a call
    /// that cannot name one reads no settings.
    pub fn libraries_env(
        &self,
        query: &str,
        exclude: &[&str],
    ) -> anyhow::Result<Option<octa::sql::library::LibraryEnv>> {
        if self.libraries.is_empty() {
            return Ok(None);
        }
        // Chat: the live settings. MCP: a fresh load, as `db_secret` does,
        // for the connections and secrets; the libraries stay the context's.
        let mut settings = self
            .cloud_settings
            .clone()
            .unwrap_or_else(octa::ui::settings::AppSettings::load);
        settings.libraries = self.libraries.clone();
        let env = octa::sql::library::LibraryEnv::for_query(&settings, query, false, exclude);
        // A library asks about the connection under it; a local folder or
        // file asks nothing.
        for r in env.refs(query) {
            let Some(lib) = env.library(&r.library) else {
                continue;
            };
            match &lib.source {
                octa::sql::library::LibrarySource::Db { connection, .. } => {
                    if let Some(c) = env.db_conn(connection) {
                        self.ask(|| consent::ConsentTarget::database(c))?;
                    }
                }
                octa::sql::library::LibrarySource::Cloud { connection, .. } => {
                    if let Some(c) = env.cloud_conn(connection) {
                        self.ask(|| consent::ConsentTarget::cloud(c))?;
                    }
                }
                octa::sql::library::LibrarySource::Local { .. } => {}
            }
        }
        Ok(Some(env))
    }

    /// Look a saved API endpoint up by name or id, as `query_api` names it.
    pub fn find_api_connection(&self, name: &str) -> anyhow::Result<octa::api::ApiConnection> {
        let c = octa::api::find_connection(&self.api_connections, name)?;
        self.ask(|| consent::ConsentTarget::api(&c))?;
        Ok(c)
    }

    /// Look a saved database connection up by name (case-insensitive) or id.
    /// The error lists what exists so the model can self-correct.
    pub fn find_db_connection(&self, name: &str) -> anyhow::Result<octa::db::DbConnection> {
        use octa::ui::settings::named::{Named, describe_ambiguous, find_named};
        match find_named(&self.db_connections, name) {
            Named::Found(c) => {
                self.ask(|| consent::ConsentTarget::database(c))?;
                return Ok(c.clone());
            }
            Named::Ambiguous(found) => {
                anyhow::bail!(
                    "{}",
                    describe_ambiguous("database connection", name, &found)
                )
            }
            Named::Missing => {}
        }
        let names: Vec<&str> = self
            .db_connections
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        if names.is_empty() {
            anyhow::bail!(
                "no saved database connection named '{name}' \
                 (none exist - add one in Settings -> Databases)"
            );
        }
        anyhow::bail!(
            "no saved database connection named '{name}'. Available: {}",
            names.join(", ")
        );
    }

    /// Open a connector for a saved connection, resolving its stored secret
    /// (keyring, or the plaintext settings fallback).
    /// The stored secret for a connection (keyring / plaintext fallback).
    pub fn db_secret(&self, conn: &octa::db::DbConnection) -> Option<String> {
        use octa::ui::settings::db_secrets::get_db_secret;
        match &self.cloud_settings {
            Some(s) => get_db_secret(&conn.id, s),
            // MCP/CLI: no live settings on the context; a fresh load is a
            // small TOML read ahead of a network connect.
            None => get_db_secret(&conn.id, &octa::ui::settings::AppSettings::load()),
        }
    }

    /// The stored SSH-tunnel credential for a connection, resolved exactly
    /// like [`Self::db_secret`]. Empty for a connection with no jump host.
    pub fn db_ssh_secret(&self, conn: &octa::db::DbConnection) -> Option<String> {
        use octa::ui::settings::db_secrets::get_ssh_secret;
        match &self.cloud_settings {
            Some(s) => get_ssh_secret(&conn.id, s),
            None => get_ssh_secret(&conn.id, &octa::ui::settings::AppSettings::load()),
        }
    }

    pub fn db_connect(
        &self,
        conn: &octa::db::DbConnection,
    ) -> anyhow::Result<Box<dyn octa::db::DbConnector>> {
        let secret = self.db_secret(conn);
        let ssh_secret = self.db_ssh_secret(conn);
        // A read-only session is read-only on the server too, whatever the
        // connection's own switch says.
        let conn = octa::db::DbConnection {
            allow_writes: conn.allow_writes && !self.read_only,
            ..conn.clone()
        };
        // The same rule as `run_sql`'s seal.
        if self.read_only || self.restrict_filesystem {
            octa::db::connect_sandboxed(&conn, secret.as_deref(), ssh_secret.as_deref())
        } else {
            octa::db::connect_for_agent(&conn, secret.as_deref(), ssh_secret.as_deref())
        }
    }

    /// Resolve a [`Source`] into a concrete [`DataTable`]. File sources read
    /// through the format registry; tab sources clone the snapshot.
    pub fn resolve(&self, source: &Source) -> anyhow::Result<DataTable> {
        match source {
            Source::Path { path, table } => {
                if path.as_os_str().is_empty() {
                    anyhow::bail!("no `path` or `open_tab` was provided");
                }
                // The model often addresses an open tab via `path` (its handle
                // `#2`, its name, or its file name) instead of `open_tab`. When
                // no specific inner table is requested, honor that and use the
                // in-memory snapshot. (With an inner `table` we fall through so
                // sibling sheets/tables of an open file still read from disk.)
                if table.is_none()
                    && let Some(snap) = self.snapshot_for_pathish(&path.to_string_lossy())
                {
                    return self.resolve_snapshot(snap);
                }
                // Cloud URL (s3://, az://, gs://): download to a temp file and
                // read it as usual. Credentials come from a saved connection
                // (chat) or ambient creds (MCP/CLI); see `resolve_cloud`.
                let path_str = path.to_string_lossy();
                // A plain http(s) URL is not a filesystem path, so
                // `ensure_readable` does not apply: that gate governs the local
                // disk. The network needs its own gate, because a sandboxed
                // profile reaching arbitrary URLs would be a way straight out
                // of the sandbox - hence `AgentSupplied`, which confines the
                // request to public hosts.
                if octa::cloud::is_http_url(&path_str) {
                    let fetched = octa::cloud::fetch_http_to_temp(
                        &path_str,
                        octa::cloud::UrlTrust::AgentSupplied,
                    )?;
                    // Every hop was already checked, so this is not a safety
                    // refusal: it is that nobody is here to be asked. Naming
                    // the destination lets the caller request it deliberately,
                    // which is then judged on its own merits.
                    if let Some(final_url) = fetched.redirected_to {
                        anyhow::bail!(
                            "{path_str} redirects to {final_url}. Request that address \
                             directly if it is the one you want."
                        );
                    }
                    return read_with_registry(&fetched.path, table.as_deref());
                }
                if octa::cloud::parse_cloud_url(&path_str).is_some() {
                    let temp = self.cloud_fetch_to_temp(&path_str)?;
                    return read_with_registry(&temp, table.as_deref());
                }
                self.ensure_readable(path)?;
                read_with_registry(path, table.as_deref())
            }
            Source::ActiveTab => {
                let idx = self
                    .active_tab
                    .ok_or_else(|| anyhow::anyhow!("there is no active tab"))?;
                let snap = self
                    .open_tabs
                    .get(idx)
                    .ok_or_else(|| anyhow::anyhow!("active tab index is out of range"))?;
                self.resolve_snapshot(snap)
            }
            Source::OpenTab(name) => {
                // Prefer the stable handle (e.g. "#2"), so tabs that share a
                // display name stay addressable; fall back to a name match.
                let snap = self
                    .open_tabs
                    .iter()
                    .find(|t| t.handle == *name)
                    .or_else(|| self.open_tabs.iter().find(|t| &t.display_name == name))
                    .ok_or_else(|| anyhow::anyhow!("no open tab named \"{name}\""))?;
                self.resolve_snapshot(snap)
            }
        }
    }

    /// Turn a tab snapshot into the table the caller actually asked for.
    ///
    /// Normally that is the snapshot itself. For a **windowed** snapshot
    /// (large-file mode) it is the file on disk: the snapshot holds one page,
    /// and answering "how many rows / what is in this file" from a page is
    /// wrong in a way nothing downstream can detect. The path is already in
    /// `allowed_read_paths` (the tab is open), and `large_file_min_bytes` means
    /// the tools that can stream still stream, so this costs no more than
    /// reading the file the user opened.
    ///
    /// A windowed snapshot with no `source_path` cannot happen today (large-file
    /// mode always sets one) but falls back to the page rather than failing.
    ///
    /// A database tab holding part of its table is never fetched for this: it
    /// could be billions of rows. The tool gets the loaded rows, and its result
    /// says so through [`Self::take_loaded_rows_note`].
    pub fn resolve_snapshot(&self, snap: &TableSnapshot) -> anyhow::Result<DataTable> {
        if snap.window.is_some()
            && let Some(sp) = snap.source_path.as_deref()
        {
            let path = PathBuf::from(sp);
            self.ensure_readable(&path)?;
            return read_with_registry(&path, None);
        }
        if let Some(db) = &snap.db {
            let loaded = snap.table.row_count();
            let mut note = format!(
                "This result covers only the {loaded} rows the database tab {} has loaded, not \
                 the whole of {}, so say that in your answer.",
                snap.handle, db.table
            );
            note.push_str(if db.edited {
                " The tab has unsaved edits, so the tools stay on its rows. query_db reads the \
                 table as the server has it."
            } else if db.source.is_some() {
                " For the whole table use run_sql, which runs on the server."
            } else {
                " query_db runs SQL on the server."
            });
            *self.loaded_rows_note.lock().unwrap() = Some(note);
        }
        octa::formats::partial_reads::note(Path::new(&snap.display_name), &snap.table);
        Ok(snap.table.clone())
    }

    /// The note a tool that read a database tab's loaded rows left behind.
    pub fn take_loaded_rows_note(&self) -> Option<String> {
        self.loaded_rows_note.lock().unwrap().take()
    }

    /// The tab `source` names and the server to ask about it, when the tab holds
    /// only part of its table and the server can be asked.
    pub fn db_tab(
        &self,
        source: &Source,
    ) -> Option<(&TableSnapshot, &octa::db::pushdown::ServerSource)> {
        let snap = match source {
            Source::Path { path, table: None } => {
                self.snapshot_for_pathish(&path.to_string_lossy())
            }
            Source::Path { .. } => None,
            Source::ActiveTab => self.active_tab.and_then(|i| self.open_tabs.get(i)),
            Source::OpenTab(name) => self.snapshot_for_open_tab(name),
        }?;
        Some((snap, snap.db.as_ref()?.source.as_ref()?))
    }

    /// How many rows to ask a database tab's server for: what the response can
    /// carry, and with no such limit what the tab holds, never "all of them".
    pub fn db_tab_row_cap(&self, limit: Option<usize>, snap: &TableSnapshot) -> usize {
        self.resolve_row_cap(limit)
            .filter(|n| *n > 0)
            .unwrap_or_else(|| snap.table.row_count())
            .max(1)
    }

    /// A connector on a database tab's server. Asking about a table needs no
    /// write access, whatever the connection allows.
    pub fn db_tab_connect(
        &self,
        src: &octa::db::pushdown::ServerSource,
    ) -> anyhow::Result<Box<dyn octa::db::DbConnector>> {
        self.db_connect(&octa::db::DbConnection {
            allow_writes: false,
            ..src.conn.clone()
        })
    }

    /// A scan handle for `source`, or `None` when it should be read normally.
    ///
    /// This is deliberately **not** wired into [`Self::resolve`]. Most tools
    /// need the rows themselves: `union_tables`, `join_tables`, `diff_tables`,
    /// `correlation`, `detect_outliers` and the rest would silently answer
    /// from a slice if `resolve` started handing out pages. Only the few tools
    /// that can answer *without* materialising anything opt in, and they say
    /// so with `"streamed": true` in their response.
    ///
    /// What it buys is not only memory. Today `count_rows` on a forty gigabyte
    /// file either answers short (bounded by the streaming cap) or, with
    /// `unlimited: true`, tries to load the whole file. Over a scan it is
    /// exact and costs nothing.
    ///
    /// Every gate `resolve` applies still applies here, the sandbox included:
    /// an open tab wins over the path, URLs are not local files, and
    /// `ensure_readable` decides.
    pub fn scan_for(&self, source: &Source) -> Option<octa::formats::large::LargeTable> {
        octa::formats::large::open(self.streams(source)?).ok()
    }

    /// The file [`Self::scan_for`] would scan, without opening it: what
    /// `run_sql` asks before registering its own view, so a file in another
    /// character set is transcoded once, not twice.
    pub fn streams<'a>(&self, source: &'a Source) -> Option<&'a Path> {
        if self.large_file_min_bytes == 0 {
            return None;
        }
        let Source::Path { path, table } = source else {
            return None;
        };
        // An inner table name means a multi-table source, which no scan
        // expression addresses.
        if table.is_some() || path.as_os_str().is_empty() {
            return None;
        }
        let as_str = path.to_string_lossy();
        // `resolve` prefers an open tab addressed through `path`; so must this,
        // or the two would disagree about what the caller meant. A *windowed*
        // snapshot is the exception both agree on: `resolve` reads the file for
        // one, so scanning it here is the same answer, only cheaper.
        if self
            .snapshot_for_pathish(&as_str)
            .is_some_and(|s| s.window.is_none())
        {
            return None;
        }
        if octa::cloud::is_http_url(&as_str) || octa::cloud::parse_cloud_url(&as_str).is_some() {
            return None;
        }
        self.ensure_readable(path).ok()?;
        octa::formats::large::ScanKind::for_path(path)?;
        let len = std::fs::metadata(path).ok()?.len();
        ((len as usize) >= self.large_file_min_bytes).then_some(path.as_path())
    }

    /// Resolve a cloud URL to a provider + parsed location. Prefers a saved
    /// connection whose kind + bucket match (chat); otherwise, when the
    /// filesystem sandbox is off (MCP/CLI), builds an ephemeral connection from
    /// the URL with ambient credentials. Under the chat sandbox an unsaved
    /// bucket is rejected so the assistant can only reach buckets the user
    /// configured.
    pub fn cloud_provider_for(
        &self,
        url: &str,
    ) -> anyhow::Result<(
        Box<dyn octa::cloud::CloudProvider>,
        octa::cloud::CloudLocation,
    )> {
        let loc = octa::cloud::parse_cloud_url(url)
            .ok_or_else(|| anyhow::anyhow!("not a cloud URL: {url}"))?;
        let (conn, creds) = self.resolve_cloud(&loc)?;
        let provider = octa::cloud::build_provider(&conn, &creds)?;
        Ok((provider, loc))
    }

    /// How many objects at once for a cloud job over `urls`: each saved
    /// connection's own number, else the Settings one. The plain MCP server
    /// reads no saved connections, so it takes the Settings default.
    pub fn cloud_parallel(&self, urls: &[&str]) -> usize {
        match &self.cloud_settings {
            Some(settings) => octa::cloud::parallel_for_urls(urls, settings),
            None => octa::ui::settings::AppSettings::default().cloud_download_concurrency,
        }
    }

    /// Like [`Self::cloud_provider_for`], but for an operation that *changes*
    /// the bucket (copy / move / delete). Same gate as
    /// [`Self::resolve_write_dest`]: the chat surface needs the matched
    /// connection's own `allow_writes`; the MCP/CLI server is trusted and gated
    /// by `--mcp-read-only`, which removes the write tools outright.
    pub fn cloud_provider_for_write(
        &self,
        url: &str,
    ) -> anyhow::Result<(
        Box<dyn octa::cloud::CloudProvider>,
        octa::cloud::CloudLocation,
    )> {
        let loc = octa::cloud::parse_cloud_url(url)
            .ok_or_else(|| anyhow::anyhow!("not a cloud URL: {url}"))?;
        let (conn, creds) = self.resolve_cloud(&loc)?;
        if self.cloud_settings.is_some() && !conn.allow_writes {
            anyhow::bail!(
                "cloud connection '{}' does not allow writes; enable \"Allow writes on this \
connection\" for it in Settings > Cloud storage",
                conn.name
            );
        }
        let provider = octa::cloud::build_provider(&conn, &creds)?;
        Ok((provider, loc))
    }

    fn resolve_cloud(
        &self,
        loc: &octa::cloud::CloudLocation,
    ) -> anyhow::Result<(octa::cloud::CloudConnection, octa::cloud::ProviderCreds)> {
        use octa::cloud::{CloudConnection, CloudKind, resolve_ambient_creds};

        // The most specific saved connection that covers this URL wins (carries
        // the user's configured credentials / endpoint). `covers` matches an exact bucket,
        // a prefix-scoped connection (only keys under its prefix), or an
        // account-level connection (any bucket of the same kind). Two equally
        // specific ones are refused, never picked by list order.
        let found = match &self.cloud_settings {
            Some(settings) => octa::cloud::covering(&settings.cloud_connections, loc)
                .map_err(|tied| {
                    anyhow::anyhow!(octa::cloud::covering_tie_message(
                        &loc.url_for(&loc.key),
                        &tied
                    ))
                })?
                .map(|conn| (conn.clone(), settings)),
            None => None,
        };
        if let Some((mut conn, settings)) = found {
            // An account-level connection has no fixed bucket; bind it to the
            // bucket named in the URL so the provider targets the right one.
            if conn.account_level {
                conn.bucket = loc.bucket.clone();
            }
            // Asked before its credentials are read.
            self.ask(|| consent::ConsentTarget::cloud(&conn))?;
            let creds = octa::ui::settings::cloud_secrets::resolve_creds(&conn, settings);
            return Ok((conn, creds));
        }

        // No saved match. Under the chat sandbox, refuse unsaved buckets.
        if self.restrict_filesystem {
            anyhow::bail!(
                "The assistant can only access cloud buckets saved as a connection. Add \
\"{}://{}\" in Settings > Cloud storage (set its credentials or sign in there).",
                loc.kind.scheme(),
                loc.bucket
            );
        }

        // MCP / CLI: ephemeral connection + ambient credentials.
        let conn = match loc.kind {
            CloudKind::S3 => CloudConnection::ephemeral_s3(&loc.bucket),
            CloudKind::Gcs => CloudConnection::ephemeral_gcs(&loc.bucket),
            CloudKind::AzureBlob => {
                let account = std::env::var("AZURE_STORAGE_ACCOUNT").map_err(|_| {
                    anyhow::anyhow!(
                        "Azure needs a storage account: set AZURE_STORAGE_ACCOUNT, or add a saved \
connection (an az:// URL cannot carry the account name)"
                    )
                })?;
                CloudConnection::ephemeral_azure(account, &loc.bucket)
            }
            CloudKind::Sftp => CloudConnection::ephemeral_sftp(&loc.bucket, loc.user.clone()),
            // Public datasets read anonymously, `HF_TOKEN` opens the rest.
            CloudKind::HuggingFace => CloudConnection::ephemeral_huggingface(&loc.bucket),
            CloudKind::WebDav => anyhow::bail!(
                "no saved WebDAV connection covers {}; add a saved connection in Settings > \
Cloud storage",
                loc.bucket
            ),
        };
        let creds = resolve_ambient_creds(&conn);
        Ok((conn, creds))
    }

    /// Download a cloud object to a temp file and return its path. Used by
    /// `resolve` so cloud URLs flow through the normal format readers.
    fn cloud_fetch_to_temp(&self, url: &str) -> anyhow::Result<PathBuf> {
        use std::io::Write;
        let (provider, loc) = self.cloud_provider_for(url)?;
        let bytes = provider.get(&loc.key)?;
        let ext = Path::new(&loc.key)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin");
        let suffix = format!(".{ext}");
        let tmp = tempfile::Builder::new()
            .prefix("octa-cloud-mcp-")
            .suffix(&suffix)
            .tempfile()?;
        tmp.as_file().write_all(&bytes)?;
        let path = tmp.path().to_path_buf();
        // ponytail: leaked temp file (readers may stream from disk); OS cleans
        // /tmp. One per cloud read for the process lifetime.
        let _ = tmp.keep();
        Ok(path)
    }

    /// Map a path-ish string - a tab handle (`#2`), a tab display name, or a
    /// file name / full path - to an open tab, if one matches. Lets the agent
    /// reach open data however the model phrases the reference (e.g. when it
    /// puts the handle or filename in `path` instead of `open_tab`).
    pub fn snapshot_for_pathish(&self, s: &str) -> Option<&TableSnapshot> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        self.open_tabs.iter().find(|t| {
            if t.handle == s || t.display_name == s {
                return true;
            }
            match t.source_path.as_deref() {
                Some(sp) => {
                    sp == s
                        || Path::new(sp)
                            .file_name()
                            .map(|n| n == std::ffi::OsStr::new(s))
                            .unwrap_or(false)
                }
                None => false,
            }
        })
    }

    /// Resolve an `open_tab` reference (`@active`, a handle, a display name, or a
    /// file name) to one of the open-tab snapshots.
    pub fn snapshot_for_open_tab(&self, open_tab: &str) -> Option<&TableSnapshot> {
        if open_tab == "@active" {
            return self.active_tab.and_then(|i| self.open_tabs.get(i));
        }
        self.open_tabs
            .iter()
            .find(|t| t.handle == open_tab || t.display_name == open_tab)
            .or_else(|| self.snapshot_for_pathish(open_tab))
    }

    /// Enforce the read sandbox: when `restrict_filesystem`, a file path is
    /// only readable if it is the source of an open tab (which also unlocks the
    /// other sheets/tables of an open Excel / DuckDB / SQLite file). Returns a
    /// user-facing error otherwise.
    pub fn ensure_readable(&self, path: &Path) -> anyhow::Result<()> {
        if !self.restrict_filesystem {
            return Ok(());
        }
        let want = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if self.allowed_read_paths.iter().any(|p| p == &want) {
            return Ok(());
        }
        anyhow::bail!(
            "The assistant can only read files that are open in Octa. \"{}\" is not open. If you \
meant a tab that is open, pass it as `open_tab` (a handle like `#2`, `@active`, or the tab name), \
not `path`. Otherwise ask the user to open it in Octa (File > Open). (For another sheet or table \
of an open workbook/database, use list_tables then read_table with that open file's `path` and \
the inner table name.)",
            path.display()
        )
    }

    /// Resolve the destination for a chat write. Without the sandbox, the path
    /// is used as-is (MCP / CLI). With the sandbox, writes are confined to
    /// `export_dir`: a bare/relative name is placed there (basename only, no
    /// traversal), and an absolute path is accepted only when it already
    /// points inside the export directory. The export directory is created if
    /// missing. (In-place writes to open tabs go through `ensure_readable`
    /// instead and are unaffected.)
    ///
    /// With [`Self::allow_existing_writes`] on, confinement is lifted: an
    /// absolute path may target an existing file anywhere the agent can read.
    /// A bare/relative name still resolves under `export_dir` (kept whole, so
    /// `sub/out.csv` keeps its subdirectory) - the unlock widens where the
    /// agent may write, it does not relocate the default output directory.
    pub fn resolve_write_path(&self, requested: &Path) -> anyhow::Result<PathBuf> {
        if !self.restrict_filesystem {
            return Ok(requested.to_path_buf());
        }
        // Allow writes on: the assistant may target existing files
        // anywhere it can already read. That lifts *confinement* only - it must
        // not change where a bare or relative name lands, which is still the
        // export dir. Returning the relative name unchanged made the write
        // resolve against the process CWD (the user's home for a GUI launched
        // from the desktop), silently ignoring Settings > Chat.
        if self.allow_existing_writes {
            if requested.is_absolute() {
                return Ok(requested.to_path_buf());
            }
            let Some(dir) = self.export_dir.as_ref() else {
                // Nothing to resolve against; don't invent a directory.
                return Ok(requested.to_path_buf());
            };
            std::fs::create_dir_all(dir).map_err(|e| {
                anyhow::anyhow!("creating export directory {}: {e:#}", dir.display())
            })?;
            return Ok(dir.join(requested));
        }
        let dir = self.export_dir.as_ref().ok_or_else(|| {
            anyhow::anyhow!("no export directory is configured - set one in Settings > Chat")
        })?;
        std::fs::create_dir_all(dir)
            .map_err(|e| anyhow::anyhow!("creating export directory {}: {e:#}", dir.display()))?;
        let canon_dir = std::fs::canonicalize(dir)
            .map_err(|e| anyhow::anyhow!("resolving export directory {}: {e:#}", dir.display()))?;
        let confined_err = || {
            anyhow::anyhow!(
                "Writes are confined to the export directory \"{}\". Give a bare file name and \
Octa will write it there; the user can change the directory in Settings > Chat.",
                canon_dir.display()
            )
        };
        if requested.is_absolute() {
            // Honoured only when it already points inside the export dir.
            let parent = requested.parent().ok_or_else(confined_err)?;
            let canon_parent = std::fs::canonicalize(parent).map_err(|_| confined_err())?;
            if canon_parent != canon_dir {
                return Err(confined_err());
            }
        }
        let name = requested
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("a file name is required for the export"))?;
        let candidate = canon_dir.join(name);
        // A pre-existing symlink at the target must not redirect the write
        // outside the export directory.
        if let Ok(meta) = std::fs::symlink_metadata(&candidate)
            && meta.file_type().is_symlink()
        {
            let resolved = std::fs::canonicalize(&candidate).map_err(|_| confined_err())?;
            if !resolved.starts_with(&canon_dir) {
                return Err(confined_err());
            }
        }
        Ok(candidate)
    }

    /// Resolve a write target, supporting cloud URLs. A local path goes through
    /// [`Self::resolve_write_path`]. A cloud URL (`s3://`/`az://`/`gs://`)
    /// resolves to a temp file the tool writes to; calling [`WriteDest::finish`]
    /// after the write uploads it to the object.
    ///
    /// Gating mirrors cloud reads: the **chat** surface (has settings) requires
    /// the matched connection's own `allow_writes` (the same switch a manual
    /// Save uses) and only reaches saved connections. The **MCP/CLI** server
    /// (no settings) is trusted, like its local writes, and uses ambient
    /// credentials for any bucket; the operator gates it off with
    /// `--mcp-read-only`.
    pub fn resolve_write_dest(&self, requested: &Path) -> anyhow::Result<WriteDest> {
        if let Some(loc) = octa::cloud::parse_cloud_url(&requested.to_string_lossy()) {
            let (conn, creds) = self.resolve_cloud(&loc)?;
            // Chat only: the matched saved connection's write permission must
            // allow it (MCP resolves ephemeral connections, which default to
            // writable; its gate is `--mcp-read-only`).
            if self.cloud_settings.is_some() && !conn.allow_writes {
                anyhow::bail!(
                    "cloud connection '{}' does not allow writes; enable \"Allow writes on this \
connection\" for it in Settings > Cloud storage",
                    conn.name
                );
            }
            let provider = octa::cloud::build_provider(&conn, &creds)?;
            let ext = Path::new(&loc.key)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("bin");
            let tmp = tempfile::Builder::new()
                .prefix("octa-cloud-out-")
                .suffix(&format!(".{ext}"))
                .tempfile()?;
            let path = tmp.path().to_path_buf();
            let display = loc.url_for(&loc.key);
            return Ok(WriteDest {
                path,
                cloud: Some(CloudUpload {
                    provider,
                    key: loc.key,
                    display,
                    _tmp: tmp,
                }),
            });
        }
        Ok(WriteDest {
            path: self.resolve_write_path(requested)?,
            cloud: None,
        })
    }

    /// Write a transformed table to `requested` (a local path or a cloud URL)
    /// and return where it landed. Any writable file format, never a database
    /// file (their writer needs the row identity a transform drops), with a
    /// backup first when the setting asks for one. Shared by `anonymize`,
    /// `hash_columns` and `transform_columns`.
    pub fn write_transformed(&self, requested: &Path, table: &DataTable) -> anyhow::Result<String> {
        const DB_FORMATS: &[&str] = &["SQLite", "DuckDB", "GeoPackage"];
        let dest = self.resolve_write_dest(requested)?;
        let out_path = dest.path();
        let registry = octa::formats::FormatRegistry::new();
        let out_reader = registry.reader_for_path(out_path).ok_or_else(|| {
            anyhow::anyhow!("no reader for output extension on {}", out_path.display())
        })?;
        if DB_FORMATS.contains(&out_reader.name()) {
            anyhow::bail!(
                "database files ({}) are not valid targets",
                out_reader.name()
            );
        }
        if !out_reader.supports_write() {
            anyhow::bail!(
                "format {} does not support writing - pick a different output extension",
                out_reader.name()
            );
        }
        if self.backup_before_modify && !dest.is_cloud() && out_path.exists() {
            octa::formats::backup_existing_file(out_path)?;
        }
        write_keeping_layout(out_reader, out_path, table, self.allow_schema_changes)?;
        dest.finish()
    }

    /// Effective response row cap for one call. Precedence: caller's `Some(0)`
    /// -> unlimited; `Some(n)` -> that value; `None` -> the configured default.
    pub fn resolve_row_cap(&self, requested: Option<usize>) -> Option<usize> {
        match requested {
            Some(0) => None,
            Some(n) => Some(n),
            None => self.default_row_limit,
        }
    }

    /// One JSON summary per open tab (name, active flag, path, row count,
    /// schema) for the chat system prompt so the model knows what is loaded.
    pub fn open_tab_summaries(&self) -> Vec<Value> {
        self.open_tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let cols = columns_json(&t.table.columns);
                let mut m = Map::new();
                m.insert("handle".to_string(), Value::String(t.handle.clone()));
                m.insert(
                    "display_name".to_string(),
                    Value::String(t.display_name.clone()),
                );
                m.insert(
                    "active".to_string(),
                    Value::Bool(self.active_tab == Some(i)),
                );
                m.insert(
                    "source_path".to_string(),
                    t.source_path.clone().map_or(Value::Null, Value::String),
                );
                // A windowed tab (large-file mode) holds one page, so reporting
                // the page as `row_count` is how "explain this file" ended up
                // describing 2,000 rows of a huge file. Report the file's own
                // size and say outright that reads go to disk.
                match (&t.window, t.source_path.as_deref()) {
                    (Some(w), Some(sp)) => {
                        m.insert("row_count".to_string(), Value::from(w.total));
                        m.insert(
                            "note".to_string(),
                            Value::String(format!(
                                "Large-file mode: this tab displays rows {}-{} of {}. Reading it \
                                 returns the whole file from {sp}, not the displayed window.",
                                w.offset + 1,
                                w.offset + w.len,
                                w.total
                            )),
                        );
                    }
                    _ => {
                        m.insert("row_count".to_string(), Value::from(t.table.row_count()));
                    }
                }
                if let Some(db) = &t.db {
                    m.insert(
                        "note".to_string(),
                        Value::String(db_tab_note(db, t.table.row_count())),
                    );
                }
                m.insert("column_count".to_string(), Value::from(t.table.col_count()));
                m.insert("columns".to_string(), cols);
                Value::Object(m)
            })
            .collect()
    }
}

/// What the model must know about a database tab holding part of its table, or it
/// reads the row count beside it as the whole story.
fn db_tab_note(db: &SnapshotDb, loaded: usize) -> String {
    let start = format!(
        "This tab has loaded only {loaded} rows of the database table {} on the saved connection \
         \"{}\", which may hold many more.",
        db.table, db.connection
    );
    if db.edited {
        return format!(
            "{start} It has unsaved edits, so tools read those {loaded} rows with the edits, not \
             the whole table, and you must say so. query_db reads the table as the server has it."
        );
    }
    let Some(src) = &db.source else {
        return format!(
            "{start} Tools read those {loaded} rows, not the whole table, and you must say so. \
             query_db runs SQL on the server."
        );
    };
    format!(
        "{start} Octa never downloads it. run_sql, count_rows, profile, value_frequency, sample, \
         read_table, correlation, pivot, resample_timeseries, rolling_window and quality_report run \
         on the server over the whole table. In run_sql the table is called `data` and you write \
         {} SQL, not DuckDB SQL. Other tools only see the {loaded} loaded rows, and their result \
         says so, so prefer run_sql. edit_open_tab only reaches the loaded rows.",
        src.engine().label()
    )
}

/// A table a database tab's server computed, as a tool result; `more` says the
/// server has rows Octa did not fetch.
pub fn server_table_to_json(table: &DataTable, more: bool, cell_byte_cap: usize) -> Value {
    let mut out = table_to_json(table, None, cell_byte_cap);
    out["on_server"] = Value::Bool(true);
    if more {
        out["total_rows_available"] = Value::Null;
        out["note"] = Value::String(format!(
            "The first {} rows. The server has more, which Octa did not fetch: count_rows gives \
             the total of a table, and run_sql computes over all of them on the server.",
            table.row_count()
        ));
    }
    out
}

/// A SELECT's result from a server, read only as far as the response can use: the
/// model is shown `row_cap` rows, so `SELECT *` over a billion rows must not fetch
/// millions to show it two hundred. The server still runs the whole statement.
pub fn query_for_response(
    c: &mut dyn octa::db::DbConnector,
    sql: &str,
    row_cap: Option<usize>,
    cell_byte_cap: usize,
) -> anyhow::Result<Value> {
    let row_cap = row_cap.filter(|n| *n > 0);
    let engine = c.engine();
    let table = {
        // One more than is shown, which is how a cut-off result is told apart.
        let _cut = row_cap.map(|n| octa::formats::ThreadRowCap::new(n + 1));
        octa::db::with_identifier_fix(engine, sql, |s| c.query(s)).0?
    };
    let mut out = table_to_json(&table, row_cap, cell_byte_cap);
    if let Some(n) = row_cap.filter(|n| table.row_count() > *n) {
        out["total_rows_available"] = Value::Null;
        out["note"] = Value::String(format!(
            "Showing the first {n} rows of the result. It has more, which Octa did not fetch. For \
             numbers over all of them, aggregate in SQL instead of reading rows."
        ));
    }
    Ok(out)
}

/// A resolved write destination (from [`ToolContext::resolve_write_dest`]).
/// Tools write to [`Self::path`], then call [`Self::finish`]: for a local
/// target that just returns the path; for a cloud target it uploads the
/// just-written temp file to the object and returns the cloud URL.
pub struct WriteDest {
    path: PathBuf,
    cloud: Option<CloudUpload>,
}

struct CloudUpload {
    provider: Box<dyn octa::cloud::CloudProvider>,
    key: String,
    display: String,
    /// Kept alive so the temp file exists until `finish` reads it; dropped
    /// (deleted) afterwards.
    _tmp: tempfile::NamedTempFile,
}

impl WriteDest {
    /// A plain local destination (no cloud upload). For callers that already
    /// have a concrete local path (e.g. an open tab's file on disk).
    pub fn local(path: PathBuf) -> Self {
        Self { path, cloud: None }
    }

    /// Path the tool should write to (a temp file for cloud targets).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True for a cloud target (skip local-only steps like backups).
    pub fn is_cloud(&self) -> bool {
        self.cloud.is_some()
    }

    /// Finish the write: upload to the cloud object if this is a cloud target,
    /// then return the human-readable destination (cloud URL or local path).
    pub fn finish(self) -> anyhow::Result<String> {
        match self.cloud {
            None => Ok(self.path.display().to_string()),
            Some(c) => {
                let bytes = std::fs::read(&self.path)?;
                c.provider.put(&c.key, bytes)?;
                Ok(c.display)
            }
        }
    }
}

/// Build a [`Source`] from a tool's flat params. `"@active"` selects the
/// active tab; any other `open_tab` value selects that named tab; absence of
/// `open_tab` falls back to the file `path`.
pub fn source_from(open_tab: &Option<String>, path: &Path, table: &Option<String>) -> Source {
    match open_tab.as_deref() {
        Some("@active") => Source::ActiveTab,
        Some(name) => Source::OpenTab(name.to_string()),
        None => Source::Path {
            path: path.to_path_buf(),
            table: table.clone(),
        },
    }
}

/// Read a file with the registry. Honours `table` when the source supports
/// multi-table dispatch (SQLite, DuckDB, GeoPackage), otherwise falls back
/// to `read_file`. Returns a friendly error when no reader claims the path.
/// Transparently decompresses `.gz` / `.zst` inputs.
/// Runs a tool and says so when it read only part of a file. Here and not in each
/// tool, as most build their own JSON and would answer from the rows they got
/// without a word: `check_rules` would report a pass over the first rows of a file
/// that breaks the rule further down. The same two fields `table_to_json` uses.
pub fn say_if_partial<E>(run: impl FnOnce() -> Result<Value, E>) -> Result<Value, E> {
    // Worker threads are reused, and a tool may have failed before anyone took these.
    octa::formats::partial_reads::take();
    octa::formats::partial_reads::take_left_out();
    octa::formats::partial_reads::take_pages();
    octa::formats::partial_reads::take_layout();
    octa::formats::emptied::take();
    let mut answer = run();
    let emptied = octa::formats::emptied::take();
    let reads = octa::formats::partial_reads::take();
    let left_out = octa::formats::partial_reads::take_left_out();
    let pages = octa::formats::partial_reads::take_pages();
    let layout = octa::formats::partial_reads::take_layout();
    // A folder read as one table leaves out the files of another format
    // than most of them; the GUI names them in a banner, the answer here.
    if let (Ok(Value::Object(out)), false) = (&mut answer, left_out.is_empty()) {
        let files: Vec<String> = left_out
            .iter()
            .flat_map(|l| l.files.iter().map(|f| l.dir.join(f).display().to_string()))
            .collect();
        out.entry("files_left_out_note").or_insert_with(|| {
            Value::String(format!(
                "Read as one table, the folder left out {} file(s) of another format than \
                 most of its files; this answer does not cover them.",
                files.len()
            ))
        });
        out.entry("files_left_out")
            .or_insert_with(|| Value::Array(files.into_iter().map(Value::String).collect()));
    }
    if let (Ok(Value::Object(out)), false) = (&mut answer, pages.is_empty()) {
        out.entry("scanned_pages_note")
            .or_insert_with(|| pages.join(" ").into());
    }
    // Excel hides rows, columns or sheets the answer holds all the same, or
    // a CSV's longer rows got columns of their own.
    if let (Ok(Value::Object(out)), false) = (&mut answer, layout.is_empty()) {
        out.entry("layout_note")
            .or_insert_with(|| layout.join(" ").into());
    }
    // A written file has no place for a value that does not fit its column.
    if let (Ok(Value::Object(out)), false) = (&mut answer, emptied.is_empty()) {
        let lost: Vec<String> = emptied.iter().map(|e| e.to_string()).collect();
        out.entry("cells_left_empty").or_insert_with(|| lost.into());
    }
    if let (Ok(Value::Object(out)), Some(first)) = (&mut answer, reads.first()) {
        let files = reads
            .iter()
            .map(|r| r.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        out.entry("initial_load_capped")
            .or_insert(Value::Bool(true));
        out.entry("initial_load_note").or_insert_with(|| {
            Value::String(format!(
                "Only part of {files} was read: the initial-load row cap stopped it at {} rows, \
                 so this answer covers those rows only. Pass `unlimited: true` if this tool takes \
                 it, else raise the cap in Settings.",
                first.rows
            ))
        });
    }
    answer
}

pub fn read_with_registry(path: &Path, table: Option<&str>) -> anyhow::Result<DataTable> {
    octa::formats::read_table_auto(path, table, octa::formats::compression::max_decompressed())
}

/// Serialise a `DataTable` into MCP-friendly JSON, capping the number of
/// rows at `row_cap` (None = unlimited) and the on-wire size of each cell
/// at `cell_byte_cap` (0 = unlimited). The shape is:
/// ```json
/// {
///   "schema": [{"name": "...", "type": "..."}, ...],
///   "rows":   [[v, v, ...], ...],
///   "row_count": N,
///   "truncated": false,
///   "total_rows_available": null,
///   "cell_truncated": false
/// }
/// ```
/// `truncated` is true when the table held more rows than `row_cap` and the
/// returned `rows` were shortened. `cell_truncated` is true when at least
/// one cell was replaced with a marker because it exceeded `cell_byte_cap`.
/// `total_rows_available` is only populated when we know it cheaply (i.e.
/// the table is already fully materialised in memory).
pub fn table_to_json(table: &DataTable, row_cap: Option<usize>, cell_byte_cap: usize) -> Value {
    let total = table.row_count();
    let emit = match row_cap {
        None => total,
        Some(0) => total,
        Some(n) => n.min(total),
    };
    let truncated = emit < total;

    let schema = columns_json(&table.columns);

    let mut cell_truncated = false;
    let mut rows: Vec<Value> = Vec::with_capacity(emit);
    for r in 0..emit {
        let mut row: Vec<Value> = Vec::with_capacity(table.col_count());
        for c in 0..table.col_count() {
            let (v, was_truncated) =
                cell_to_json(table.get(r, c).unwrap_or(&CellValue::Null), cell_byte_cap);
            if was_truncated {
                cell_truncated = true;
            }
            row.push(v);
        }
        rows.push(Value::Array(row));
    }

    let mut out = Map::new();
    out.insert("schema".to_string(), schema);
    out.insert("rows".to_string(), Value::Array(rows));
    out.insert("row_count".to_string(), Value::from(emit));
    out.insert("truncated".to_string(), Value::Bool(truncated));
    out.insert("total_rows_available".to_string(), Value::from(total));
    out.insert("cell_truncated".to_string(), Value::Bool(cell_truncated));
    if truncated {
        // The full result was computed but only the first `emit` rows are
        // returned (the result-row limit keeps a big result out of the
        // conversation). Tell the model what to do for the complete output.
        out.insert(
            "note".to_string(),
            Value::String(format!(
                "Showing the first {emit} of {total} rows; the result-row limit \
omitted the rest. The query still ran over every row. To get the complete output, \
write the full result to a file or a new tab (for example run_sql with `write_to`), \
or narrow the query. Do not add a SQL LIMIT yourself."
            )),
        );
    }
    // Two different truncations, and conflating them is how a model comes
    // to state a wrong total. `truncated` above is the *response* cap: the
    // query ran over every row, only some are being shown. This one is the
    // *load* cap: the table itself never held the whole source, so even
    // `total_rows_available` is only what was read.
    if table.is_partial() {
        out.insert("initial_load_capped".to_string(), Value::Bool(true));
        let known = match table.known_total() {
            Some(t) => format!("{t}"),
            None => "an unknown number of".to_string(),
        };
        out.insert(
            "initial_load_note".to_string(),
            Value::String(format!(
                "The source was only read up to the initial-load row cap: this table holds {} rows out of {known} in the source, so every number here describes that slice, not the whole source. Pass `unlimited: true` to read all of it.",
                table.row_count()
            )),
        );
    }
    Value::Object(out)
}

/// Convert a single cell to JSON, honouring `cell_byte_cap` (0 = unlimited).
/// Returns `(value, was_truncated)`.
fn cell_to_json(cell: &CellValue, cell_byte_cap: usize) -> (Value, bool) {
    let v = match cell {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Bool(*b),
        CellValue::Int(i) => Value::from(*i),
        CellValue::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        CellValue::String(s)
        | CellValue::Date(s)
        | CellValue::DateTime(s)
        | CellValue::Nested(s) => Value::String(s.clone()),
        CellValue::Time(_) | CellValue::Duration(_) => Value::String(cell.to_string()),
        CellValue::Binary(b) => {
            // Hex-encoded; ASCII so byte length == char length.
            let mut s = String::with_capacity(b.len() * 2);
            for byte in b {
                use std::fmt::Write;
                let _ = write!(&mut s, "{byte:02x}");
            }
            Value::String(s)
        }
    };
    if cell_byte_cap == 0 {
        return (v, false);
    }
    let Value::String(s) = &v else {
        return (v, false);
    };
    if s.len() <= cell_byte_cap {
        return (v, false);
    }
    let marker = format!(
        "[truncated: {} bytes; cap {} bytes. Slice the value with --sql / run_sql to fetch the rest.]",
        s.len(),
        cell_byte_cap
    );
    (Value::String(marker), true)
}

/// Convert a JSON value into a [`CellValue`], biased by the column's Arrow
/// type string. Inverse of [`cell_to_json`]. JSON arrays / objects are stored
/// verbatim as `Nested` (their serialized text). A string targeting a `Binary`
/// column is hex-decoded when it is valid hex; otherwise it stays a `String`.
pub fn cell_from_json(value: &Value, data_type: &str) -> CellValue {
    match value {
        Value::Null => CellValue::Null,
        Value::Bool(b) => CellValue::Bool(*b),
        Value::Number(n) => {
            let digits = n.to_string();
            let float = || n.as_f64().map(CellValue::Float);
            // A text column takes the digits as they came: 5 is "5", not "5.0".
            let cell = if !octa::data::is_numeric_data_type(data_type) {
                None
            } else if data_type.starts_with("Float") {
                float()
            } else if let Some(i) = n.as_i64() {
                Some(CellValue::Int(i))
            } else {
                octa::data::decimal::number_cell(&digits).or_else(float)
            };
            cell.unwrap_or(CellValue::String(digits))
        }
        Value::String(s) => {
            if let Some(kind) = octa::data::times::TimeKind::of_type(data_type) {
                octa::data::times::text_to_cell(kind, s)
                    .unwrap_or_else(|| CellValue::String(s.clone()))
            } else if data_type == "Date32" || data_type == "Date64" {
                CellValue::Date(s.clone())
            } else if data_type.starts_with("Timestamp") {
                CellValue::DateTime(s.clone())
            } else if data_type == "Binary" {
                match hex_decode(s) {
                    Some(bytes) => CellValue::Binary(bytes),
                    None => CellValue::String(s.clone()),
                }
            } else {
                CellValue::String(s.clone())
            }
        }
        Value::Array(_) | Value::Object(_) => CellValue::Nested(value.to_string()),
    }
}

/// Build a fresh [`DataTable`] from a column spec (name + Arrow type) and
/// positional rows (array-of-arrays, matching the shape `table_to_json`
/// emits). Every row must have exactly `columns.len()` cells. `source_path`
/// and `format_name` are left unset for the caller to fill if desired.
pub fn build_data_table(
    columns: &[(String, String)],
    rows: &[Vec<Value>],
) -> anyhow::Result<DataTable> {
    if columns.is_empty() {
        anyhow::bail!("at least one column is required");
    }
    let col_count = columns.len();
    // `time` / `duration` name Octa's own types.
    let columns: Vec<(String, String)> = columns
        .iter()
        .map(|(name, t)| {
            let t = octa::data::times::type_from_name(t).map_or_else(|| t.clone(), String::from);
            (name.clone(), t)
        })
        .collect();
    let column_infos: Vec<ColumnInfo> = columns
        .iter()
        .map(|(name, data_type)| ColumnInfo {
            name: name.clone(),
            data_type: data_type.clone(),
        })
        .collect();

    let mut table_rows: Vec<Vec<CellValue>> = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        if row.len() != col_count {
            anyhow::bail!(
                "row {i} has {} cell(s) but the table has {col_count} column(s)",
                row.len()
            );
        }
        let cells: Vec<CellValue> = row
            .iter()
            .enumerate()
            .map(|(c, v)| cell_from_json(v, &columns[c].1))
            .collect();
        table_rows.push(cells);
    }

    let mut table = DataTable::empty();
    table.columns = column_infos;
    table.rows = table_rows;
    // A declared `Decimal128(3, 2)` keeps every digit of 7.777 rather than
    // writing 7.78.
    table.widen_decimal_columns();
    Ok(table)
}

/// Write `table` to `path`. Over the text file it came from that file keeps its
/// separator, decimal mark, byte order mark and character set.
pub fn write_keeping_layout(
    writer: &dyn octa::formats::FormatReader,
    path: &Path,
    table: &DataTable,
    allow_schema_changes: bool,
) -> anyhow::Result<()> {
    let opts = octa::formats::write_options::WriteOptions::over_source(table, path);
    writer
        .write_file_schema_aware(path, table, allow_schema_changes, &opts)
        .map_err(|e| {
            if e.chain()
                .any(|c| c.is::<octa::formats::charset::Unstorable>())
            {
                e.context(
                    "the file keeps its own character set, and some of the new text does not fit \
                     it. Write the file as UTF-8 first (`convert` with encoding \"utf-8\" to a \
                     new file), then change that one",
                )
            } else {
                e
            }
        })
}

/// Write options for a tool's `encoding` and `replace_unstorable` (a CSV,
/// TSV, text or fixed-width output in that character set) and its
/// fixed-width layout; the rest as built in.
pub fn text_write_options(
    encoding: Option<&str>,
    replace_unstorable: bool,
    fwf: octa::formats::fwf_writer::FwfOptions,
) -> octa::formats::write_options::WriteOptions {
    let mut opts = octa::formats::write_options::WriteOptions {
        fwf,
        ..Default::default()
    };
    if let Some(name) = encoding {
        let (encoding, bom) =
            octa::formats::charset::from_choice(&name.trim().to_ascii_lowercase());
        opts.csv.encoding = encoding;
        opts.csv.bom = bom;
    }
    opts.csv.replace_unstorable = replace_unstorable;
    opts
}

/// A tool's `time_zones`: what becomes of a zone the output cannot hold.
pub fn zone_options(way: Option<&str>) -> anyhow::Result<octa::data::zone_save::ZoneOptions> {
    use octa::data::zone_save::{ZoneOptions, ZoneSave};
    let save = match way {
        Some(word) => ZoneSave::parse(word)
            .ok_or_else(|| anyhow::anyhow!("`time_zones` is lose, text or column, not {word:?}"))?,
        None => ZoneSave::Lose,
    };
    Ok(ZoneOptions {
        save,
        ..Default::default()
    })
}

/// The `[{name, type}, ...]` array every tool uses to describe columns.
pub fn columns_json(columns: &[ColumnInfo]) -> Value {
    Value::Array(
        columns
            .iter()
            .map(|c| {
                let mut m = Map::new();
                m.insert("name".to_string(), Value::String(c.name.clone()));
                m.insert("type".to_string(), Value::String(c.data_type.clone()));
                Value::Object(m)
            })
            .collect(),
    )
}

/// Serialise a `DataTable`'s schema only (no rows).
pub fn schema_to_json(table: &DataTable) -> Value {
    let mut out = Map::new();
    out.insert("columns".to_string(), columns_json(&table.columns));
    out.insert("column_count".to_string(), Value::from(table.col_count()));
    Value::Object(out)
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mod_consent_tests.rs"]
mod consent_door_tests;

#[cfg(test)]
#[path = "mod_db_tab_tests.rs"]
mod db_tab_tests;

#[cfg(test)]
#[path = "mod_overwrite_tests.rs"]
mod overwrite_tests;

#[cfg(test)]
#[path = "mod_partial_tests.rs"]
mod partial_tests;

#[cfg(test)]
#[path = "mod_db_tab_live_tests.rs"]
mod db_tab_live_tests;

/// The MCP shape of a plan: stable step ids for programs, plain labels for
/// people, the text tree and the server's own text.
pub(crate) fn plan_json(plan: &octa::sql::explain::Plan) -> serde_json::Value {
    let steps: Vec<serde_json::Value> = plan
        .steps
        .iter()
        .map(|s| {
            serde_json::json!({
                "depth": s.depth,
                "step": s.kind.id(),
                "label": s.label(),
                "table": s.table,
                "estimated_rows": s.estimated_rows,
                "detail": s.detail,
                "server_name": s.server_name,
            })
        })
        .collect();
    let mut out = serde_json::json!({
        "kind": "explain",
        "steps": steps,
        "plain": octa::sql::explain::plain_text(plan),
        "server_text": plan.server_text,
    });
    if let Some(bytes) = plan.bytes_scanned {
        out["bytes_scanned"] = serde_json::json!(bytes);
    }
    out
}

/// One sort key for `read_table` and `convert`.
#[derive(Debug, Clone, serde::Deserialize, schemars::JsonSchema)]
pub struct SortParam {
    /// Column name.
    pub column: String,
    /// Sort high to low. Default false.
    #[serde(default)]
    pub descending: bool,
    /// The column's values in the order wanted (`["Low","Medium","High"]`),
    /// matched ignoring case; values not listed come after them, in the usual
    /// order. `descending` reverses the list. Default: the usual order.
    #[serde(default)]
    pub order: Vec<String>,
}

/// The recipe sort step for a tool's `sort` and `natural`, the same one a
/// recipe replays, so an agent and a recipe cannot order rows differently.
pub(crate) fn sort_step(sort: &[SortParam], natural: bool) -> Option<octa::data::recipe::Sort> {
    (!sort.is_empty()).then(|| octa::data::recipe::Sort {
        by: sort
            .iter()
            .map(|k| octa::data::recipe::SortKey {
                column: k.column.clone(),
                descending: k.descending,
                order: k.order.clone(),
            })
            .collect(),
        natural,
    })
}
