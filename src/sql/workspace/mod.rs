//! Persistent multi-table SQL workspace.
//!
//! `run_query` is a one-shot affair: open a fresh in-memory DuckDB
//! connection, register the caller's `DataTable` as the table `data`,
//! execute one statement, tear the connection down. That model has no place
//! for JOINs across multiple sources, ATTACH-ed databases, schema-qualified
//! queries, or write-back to a real DB file.
//!
//! `SqlWorkspace` keeps the same DuckDB connection alive for the lifetime of
//! the workspace and exposes a small mutation surface:
//!
//! - [`SqlWorkspace::set_active_table`] (re)registers the caller's
//!   `DataTable` as `data` (or whatever name the caller chose).
//! - [`SqlWorkspace::add_table_from_file`] loads any supported format via
//!   [`crate::formats::FormatRegistry`] and registers it under a SQL
//!   identifier so JOINs across heterogeneous sources work natively.
//! - [`SqlWorkspace::attach`] runs `ATTACH 'file' AS alias` for DuckDB
//!   files (and, when the bundled DuckDB ships the `sqlite` extension, for
//!   SQLite files too; otherwise the workspace falls back to per-table
//!   loading via rusqlite).
//! - [`SqlWorkspace::execute`] runs a query against the assembled context
//!   and returns the same [`QueryOutcome`] shape as today's `run_query`.
//! - [`SqlWorkspace::write_result_to_db`] writes the result of a SELECT
//!   back into a DuckDB or SQLite file (target schema + table + mode). For
//!   DuckDB targets the workspace ATTACHes the file and runs
//!   `CREATE TABLE AS` / `INSERT INTO`; for SQLite targets it materialises
//!   the result and uses `rusqlite` directly so the DuckDB SQLite extension
//!   never has to be present for writes to succeed.
//!
//! `src/sql/mod.rs::run_query` is now a one-line delegator over this
//! workspace, so every existing caller (GUI legacy path, CLI single-file
//! `--sql`, MCP `run_sql` single-file mode) keeps working unchanged.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use duckdb::Connection;

use crate::data::DataTable;
use crate::formats::FormatRegistry;

use super::engine::{
    QueryOutcome, create_table_for, execute_query, quote_ident, register_table_into,
};

mod attach;
mod libraries;
mod session;
mod write;

pub use attach::{
    AttachKind, AttachedTable, Attachment, FileAttached, ImportSink, ImportedTable, attach_live,
    duckdb_attach,
};
pub use libraries::{LibrariesUsed, LibraryUse, notes as library_notes, pushed as library_pushed};
use session::Session;
pub use session::{DataFeed, JobQuery, JobStop, PagedResult, RunDone};
pub use write::{WriteMode, WriteReport, WriteTarget};

/// Origin of a registered workspace table. Recorded so the panel and the
/// MCP / CLI surfaces can show users where each table came from.
#[derive(Debug, Clone)]
pub enum TableOrigin {
    /// Current tab's active table (always registered, conventionally as `data`).
    ActiveTab,
    /// File loaded via [`FormatRegistry`]. `inner_table` is set for multi-table
    /// sources (DuckDB / SQLite / Excel / ODS).
    File {
        path: PathBuf,
        inner_table: Option<String>,
    },
    /// In-memory clone of another tab. The string is the source description
    /// shown in the panel (file stem or "untitled").
    TabClone(String),
    /// Snapshot imported from a live database connection (the SQL Server
    /// attach fallback). The string is "conn-name schema.table".
    Db(String),
}

impl TableOrigin {
    pub fn display(&self) -> String {
        match self {
            TableOrigin::ActiveTab => "active tab".to_string(),
            TableOrigin::File { path, inner_table } => {
                let stem = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                match inner_table {
                    Some(t) => format!("{stem} | {t}"),
                    None => stem,
                }
            }
            TableOrigin::TabClone(label) => format!("tab: {label}"),
            TableOrigin::Db(label) => format!("db: {label}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegisteredTable {
    pub sql_name: String,
    pub origin: TableOrigin,
    pub row_count: usize,
}

/// Single-column entry in a [`TableInspection`]: name + DuckDB-formatted type.
#[derive(Debug, Clone)]
pub struct ColumnInspection {
    pub name: String,
    pub data_type: String,
}

/// One-shot snapshot of a workspace or attached table: qualified name,
/// row count, column list, and a small row sample. Produced on demand by
/// [`SqlWorkspace::inspect_registered_table`] and
/// [`SqlWorkspace::inspect_attached_table`] so the UI can show users what's
/// inside an attachment without re-running queries every frame.
#[derive(Debug, Clone)]
pub struct TableInspection {
    /// Fully qualified name the user would type in SQL (e.g. `customers`,
    /// `wh.main.orders`). The inspector copies / inserts this verbatim.
    pub qualified_name: String,
    pub row_count: Option<usize>,
    pub columns: Vec<ColumnInspection>,
    /// First N rows as displayable strings; one row per outer Vec.
    pub sample_rows: Vec<Vec<String>>,
}

/// Cross-format SQL workspace. See the module docstring for the model.
pub struct SqlWorkspace {
    conn: Connection,
    tables: BTreeMap<String, RegisteredTable>,
    attachments: BTreeMap<String, Attachment>,
    /// Per-alias cache of [`Self::list_attached_tables`] (interior mutability
    /// so the `&self` listing keeps its signature). See that method for why
    /// this must exist.
    attached_tables_cache: std::cell::RefCell<BTreeMap<String, Vec<AttachedTable>>>,
    /// `Some(true)` once `INSTALL sqlite; LOAD sqlite;` has succeeded;
    /// `Some(false)` once it has failed (we skip retrying); `None` until the
    /// first SQLite attach attempt.
    sqlite_extension: Option<bool>,
    /// A second connection to the same database, for [`Self::run_job`]: a
    /// worker holds it while a query runs or `data` is copied, and the
    /// window keeps `conn`. Kept rather than cloned per run, so a `SET` or a
    /// macro from one run is still there for the next. **The window thread
    /// never waits for this lock**: its holder can itself be waiting for rows
    /// only the window hands over, and both then stand still for good.
    runner: Arc<Mutex<Connection>>,
    /// Interrupts what `runner` is running, taken once so that asking for it
    /// needs no lock.
    runner_interrupt: Arc<duckdb::InterruptHandle>,
    /// The other tabs a [`Self::copy_tables_job`] has still to land.
    copying: Arc<session::Copying>,
    /// The libraries this workspace's queries used (see `libraries.rs`).
    libraries: BTreeMap<String, LibraryUse>,
    /// Tables holding servers' answers the last [`Self::use_libraries`]
    /// made, dropped by the next.
    pushed: Vec<String>,
    /// The UTF-8 copies streamed views read, by view name, for files in
    /// another character set (see [`Self::add_view_from_scan`]).
    scan_copies: BTreeMap<String, tempfile::TempPath>,
    /// Whether zoned columns enter as moments, see [`Self::set_by_moment`].
    by_moment: bool,
    /// Per registered table, the columns SQL knows by another name, see
    /// [`Self::renamed_columns`].
    renamed: BTreeMap<String, Vec<(String, String)>>,
}

impl SqlWorkspace {
    pub fn new() -> Result<Self> {
        Self::open(true)
    }

    /// A workspace for SQL an agent writes (the assistant, the MCP server):
    /// the computer's stored DuckDB secrets are never loaded into it, see
    /// [`crate::sql::forbid_stored_secrets`].
    pub fn new_for_agent() -> Result<Self> {
        Self::open(false)
    }

    fn open(stored_secrets: bool) -> Result<Self> {
        let conn = Connection::open_in_memory().context("opening in-memory DuckDB")?;
        if !stored_secrets {
            crate::sql::forbid_stored_secrets(&conn)?;
        }
        crate::formats::duckdb_reader::warm_session_timezone(&conn);
        let runner = conn
            .try_clone()
            .context("opening a second DuckDB connection")?;
        crate::formats::duckdb_reader::warm_session_timezone(&runner);
        Ok(Self {
            conn,
            tables: BTreeMap::new(),
            attachments: BTreeMap::new(),
            attached_tables_cache: std::cell::RefCell::new(BTreeMap::new()),
            sqlite_extension: None,
            runner_interrupt: runner.interrupt_handle(),
            runner: Arc::new(Mutex::new(runner)),
            copying: Arc::default(),
            libraries: BTreeMap::new(),
            pushed: Vec::new(),
            scan_copies: BTreeMap::new(),
            by_moment: false,
            renamed: BTreeMap::new(),
        })
    }

    /// Compare dates and times by the moment, whatever zone each column is
    /// in, instead of by the clocks shown: from now on a column that names a
    /// zone is registered as a TIMESTAMPTZ, and both connections work and
    /// answer in UTC, where a file DuckDB reads itself joins in. Only for SQL
    /// somebody wrote (it follows [`crate::sql::by_moment`]): Octa's own
    /// queries move their columns to one clock themselves. Returns whether
    /// anything changed, and then the tables registered before are to be
    /// registered again. While a worker holds the runner nothing changes: ask
    /// again.
    pub fn set_by_moment(&mut self, on: bool) -> Result<bool> {
        if self.by_moment == on {
            return Ok(false);
        }
        let zone = if on {
            "SET TimeZone = 'UTC'"
        } else {
            "RESET TimeZone"
        };
        let runner = match self.runner.try_lock() {
            Ok(runner) => runner,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(false),
            Err(_) => return Err(anyhow!("the SQL worker stopped")),
        };
        self.conn.execute_batch(zone)?;
        runner.execute_batch(zone)?;
        drop(runner);
        self.by_moment = on;
        Ok(true)
    }

    /// Whether DuckDB would accept `query` over tables shaped like these,
    /// found out without any of their rows: an empty copy of each is made in
    /// a database of its own, with no access to files or the network, and the
    /// query is prepared there and never run.
    ///
    /// `data` are the active table's columns, in Octa's types. `tables` are
    /// the others, in DuckDB's. `Ok` also when the shapes could not be copied:
    /// nothing is known against the query then.
    pub fn check_query(
        data: &[crate::data::ColumnInfo],
        tables: &[(String, Vec<(String, String)>)],
        query: &str,
    ) -> Result<(), String> {
        let shaped = || -> Result<Self> {
            let ws = Self::new()?;
            for (name, columns) in tables {
                let columns: Vec<String> = columns
                    .iter()
                    .map(|(column, ty)| format!("{} {ty}", quote_ident(column)))
                    .collect();
                ws.conn.execute_batch(&format!(
                    "CREATE TABLE {} ({})",
                    quote_ident(name),
                    columns.join(", ")
                ))?;
            }
            if !data.is_empty() && !tables.iter().any(|(name, _)| name == "data") {
                create_table_for(&ws.conn, "data", data, crate::sql::by_moment())?;
            }
            ws.conn
                .execute_batch("SET enable_external_access = false")?;
            Ok(ws)
        };
        let Ok(ws) = shaped() else {
            return Ok(());
        };
        match ws.conn.prepare(query) {
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// List `data` as the active tab's, `rows` long, after a
    /// [`Self::run_job`] copied it.
    pub fn note_active_table(&mut self, rows: usize) {
        self.note_table("data", TableOrigin::ActiveTab, rows);
    }

    /// List `name`, `rows` long, as a workspace table after a worker copied
    /// it (see [`Self::copy_tables_job`]).
    pub fn note_table(&mut self, name: &str, origin: TableOrigin, rows: usize) {
        self.tables.insert(
            name.to_string(),
            RegisteredTable {
                sql_name: name.to_string(),
                origin,
                row_count: rows,
            },
        );
    }

    /// Register or replace the conventional `data` table. The caller passes
    /// the active tab's `DataTable`; we drop any prior `data` registration
    /// and recreate it. This is the single-table fast path that mirrors the
    /// old `run_query` behaviour.
    pub fn set_active_table(&mut self, table: &DataTable) -> Result<()> {
        self.register_or_replace("data", table, TableOrigin::ActiveTab)
    }

    /// [`set_active_table`](Self::set_active_table) for Octa's own sums and
    /// averages: a float column whose values all fit a decimal is registered
    /// as that decimal, so DuckDB adds the digits each value shows and 0.1 +
    /// 0.2 + 0.3 is 0.6. A query the user writes keeps the column's own type.
    pub fn set_active_table_summing(&mut self, table: &DataTable) -> Result<()> {
        self.drop_relation("data")?;
        let columns = crate::data::decimal::summing_columns(table);
        super::engine::register_table_as(&self.conn, "data", table, &columns, self.by_moment)?;
        self.tables.insert(
            "data".to_string(),
            RegisteredTable {
                sql_name: "data".to_string(),
                origin: TableOrigin::ActiveTab,
                row_count: table.row_count(),
            },
        );
        Ok(())
    }

    /// Register `data` as a view that scans `path` in place, for a tab whose
    /// rows stay on disk (large-file mode): its table is only the page on
    /// screen, and copying that would answer every query about 2,000 rows of
    /// a file of millions. Listed like any active table, with the file's
    /// `row_count`, so the inspector never has to count the file.
    pub fn set_active_scan(&mut self, path: &Path, row_count: usize) -> Result<()> {
        self.drop_relation("data")?;
        self.add_view_from_scan("data", path)?;
        self.tables.insert(
            "data".to_string(),
            RegisteredTable {
                sql_name: "data".to_string(),
                origin: TableOrigin::ActiveTab,
                row_count,
            },
        );
        Ok(())
    }

    /// Register a file as a DuckDB **view** that scans it in place, so a
    /// query never materialises its rows. Only the formats DuckDB can scan
    /// qualify; the caller checks that with
    /// [`ScanKind::for_path`](crate::formats::large::ScanKind::for_path).
    ///
    /// This is what makes `--sql --stream` able to aggregate a file far larger
    /// than memory: the rows are DuckDB's problem, not ours. DuckDB scans
    /// UTF-8 only, so a file in another character set is read through a
    /// UTF-8 copy kept as long as the view. Returns the path the view reads,
    /// which a [`Self::seal`] has to allow.
    pub fn add_view_from_scan(&mut self, sql_name: &str, path: &Path) -> Result<PathBuf> {
        let kind = crate::formats::large::ScanKind::for_path(path)
            .ok_or_else(|| anyhow!("{} cannot be scanned in place", path.display()))?;
        let name = sanitize_sql_name(sql_name);
        let copy = crate::formats::large::utf8_copy(path)?;
        let scanned = copy.as_deref().unwrap_or(path).to_path_buf();
        let (scan, _) = kind.exact_scan_expr(&self.conn, &scanned)?;
        self.conn.execute_batch(&format!(
            "CREATE OR REPLACE VIEW {name} AS SELECT * FROM {scan}"
        ))?;
        match copy {
            Some(copy) => self.scan_copies.insert(name, copy),
            None => self.scan_copies.remove(&name),
        };
        Ok(scanned)
    }

    /// Cut this workspace off from everything outside it, for SQL Octa did not
    /// write: no file read or written, no `ATTACH`, no extension, and no statement
    /// can turn that back on. DuckDB itself holds this, so it does not matter what
    /// a statement looks like. Registered tables and attached databases keep
    /// working, and `scanned` stays readable: the file a view reads its rows from.
    pub fn seal(&self, scanned: Option<&Path>) -> Result<()> {
        let mut settings = String::new();
        // The files the workspace's own libraries read stay readable too:
        // the user set those up.
        let allowed: Vec<String> = scanned
            .map(Path::to_path_buf)
            .into_iter()
            .chain(self.library_files())
            .map(|p| format!("'{}'", p.to_string_lossy().replace('\'', "''")))
            .collect();
        if !allowed.is_empty() {
            settings.push_str(&format!("SET allowed_paths = [{}];", allowed.join(", ")));
        }
        settings.push_str("SET enable_external_access = false; SET lock_configuration = true;");
        self.conn
            .execute_batch(&settings)
            .context("sealing the SQL workspace")
    }

    /// Register a `DataTable` under `sql_name`. Returns the row count for
    /// the caller's UI. Replaces any existing registration with the same name.
    pub fn add_table(
        &mut self,
        sql_name: &str,
        table: &DataTable,
        origin: TableOrigin,
    ) -> Result<RegisteredTable> {
        self.register_or_replace(sql_name, table, origin.clone())?;
        Ok(self
            .tables
            .get(sql_name)
            .cloned()
            .unwrap_or(RegisteredTable {
                sql_name: sql_name.to_string(),
                origin,
                row_count: table.row_count(),
            }))
    }

    /// Read `path` via [`FormatRegistry`] and register the result under
    /// `sql_name`. For multi-table sources `inner_table` picks which inner
    /// table to load (qualified `schema.table` form for DuckDB).
    pub fn add_table_from_file(
        &mut self,
        path: &Path,
        inner_table: Option<&str>,
        sql_name: &str,
    ) -> Result<RegisteredTable> {
        let registry = FormatRegistry::new();
        let reader = registry
            .reader_for_path(path)
            .ok_or_else(|| anyhow!("no reader for {}", path.display()))?;
        let table = match inner_table {
            Some(t) => reader.read_table(path, t),
            None => reader.read_file(path),
        }
        .map_err(crate::formats::damage::explained)?;
        crate::formats::partial_reads::note_damage(path, &table);
        let origin = TableOrigin::File {
            path: path.to_path_buf(),
            inner_table: inner_table.map(|s| s.to_string()),
        };
        self.add_table(sql_name, &table, origin)
    }

    /// The columns of the registered tables that SQL knows by another name,
    /// as (table, own name, name in SQL): a later column whose name differs
    /// from an earlier one's only in capitals, see
    /// [`crate::sql::sql_column_names`].
    pub fn renamed_columns(&self) -> Vec<(String, String, String)> {
        self.renamed
            .iter()
            .flat_map(|(table, cols)| {
                cols.iter()
                    .map(|(own, sql)| (table.clone(), own.clone(), sql.clone()))
            })
            .collect()
    }

    /// [`Self::renamed_columns`] as English sentences, for the CLI.
    pub fn renamed_notes(&self) -> Vec<String> {
        self.renamed_columns()
            .into_iter()
            .map(|(table, column, sql)| super::engine::renamed_note(&table, &column, &sql, true))
            .collect()
    }

    pub fn remove_table(&mut self, sql_name: &str) -> Result<()> {
        self.renamed.remove(sql_name);
        if self.tables.remove(sql_name).is_none() {
            bail!("no table named '{sql_name}' in workspace");
        }
        // Table or view: a large tab's `data` is a view over its file.
        self.drop_relation(sql_name)
            .with_context(|| format!("dropping table {sql_name}"))
    }

    /// Rename a registered workspace table, in DuckDB and in the registry, so
    /// the user picks what a `FROM` clause says. The name is sanitised the
    /// same way an import's is, so it never needs quoting.
    ///
    /// The active tab's table is refused here rather than only in the UI: the
    /// mutation path, the refresh button and the SQL job all address it by
    /// the name it was registered under.
    pub fn rename_table(&mut self, from: &str, to: &str) -> Result<()> {
        // Checked before sanitising: an empty name sanitises to "table", so
        // clearing the field and pressing Enter would silently rename to that.
        if to.trim().is_empty() {
            bail!("a table name cannot be empty");
        }
        let to = sanitize_sql_name(to);
        if from == to {
            return Ok(());
        }
        let Some(entry) = self.tables.get(from) else {
            bail!("no table named '{from}' in workspace");
        };
        if matches!(entry.origin, TableOrigin::ActiveTab) {
            bail!("'{from}' is the active tab's own table and keeps its name");
        }
        if self.tables.contains_key(&to) {
            bail!("the workspace already has a table named '{to}'");
        }
        self.conn
            .execute(
                &format!(
                    "ALTER TABLE {} RENAME TO {}",
                    quote_ident(from),
                    quote_ident(&to)
                ),
                [],
            )
            .with_context(|| format!("renaming {from} to {to}"))?;
        let mut entry = self.tables.remove(from).expect("present, checked above");
        entry.sql_name = to.clone();
        self.tables.insert(to, entry);
        Ok(())
    }

    pub fn list_tables(&self) -> Vec<&RegisteredTable> {
        self.tables.values().collect()
    }

    pub fn list_attached(&self) -> Vec<&Attachment> {
        self.attachments.values().collect()
    }

    /// Run `sql` and push the first column of every returned row into `out`,
    /// silently ignoring failures. Used by
    /// [`SqlWorkspace::collect_autocomplete_identifiers`] so the editor's
    /// autocomplete keeps working even if `information_schema` queries fail
    /// after a corrupt attachment.
    fn push_first_column(conn: &Connection, sql: &str, out: &mut Vec<String>) {
        let Ok(mut stmt) = conn.prepare(sql) else {
            return;
        };
        let Ok(mut rows) = stmt.query([]) else {
            return;
        };
        while let Ok(Some(r)) = rows.next() {
            if let Ok(name) = r.get::<_, String>(0) {
                out.push(name);
            }
        }
    }

    /// Flat list of identifiers visible to the SQL editor's autocomplete:
    /// registered workspace table names, attachment aliases, table names in
    /// every attached database, and column names from every visible table.
    /// Sorted, deduplicated. One `information_schema` round-trip - cheap
    /// enough to call per frame for typical workspaces.
    pub fn collect_autocomplete_identifiers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for alias in self.attachments.keys() {
            out.push(alias.clone());
        }
        for name in self.tables.keys() {
            out.push(name.clone());
        }
        // Catalogs and schemas too, so `alias.schema.table` completes at
        // every part. One statement, one round trip to an attached server.
        Self::push_first_column(
            &self.conn,
            "SELECT table_catalog FROM information_schema.tables \
             WHERE table_schema NOT IN ('information_schema', 'pg_catalog') \
             UNION SELECT table_schema FROM information_schema.tables \
             WHERE table_schema NOT IN ('information_schema', 'pg_catalog') \
             UNION SELECT table_name FROM information_schema.tables \
             WHERE table_schema NOT IN ('information_schema', 'pg_catalog')",
            &mut out,
        );
        Self::push_first_column(
            &self.conn,
            "SELECT column_name FROM information_schema.columns \
             WHERE table_schema NOT IN ('information_schema', 'pg_catalog')",
            &mut out,
        );
        // The paged-result tables and their ordering key live in the same
        // catalog, so information_schema hands them over too. They are
        // Octa's plumbing, not something to suggest to the user.
        out.retain(|n| !n.starts_with("__octa"));
        out.sort();
        out.dedup();
        out
    }

    /// Inspect a registered workspace table by its SQL name. Returns column
    /// list, row count, and up to `sample_rows` rows formatted as strings.
    /// Errors propagate as Err; the panel surfaces the message inline.
    pub fn inspect_registered_table(
        &self,
        sql_name: &str,
        sample_rows: usize,
    ) -> Result<TableInspection> {
        let Some(entry) = self.tables.get(sql_name) else {
            bail!("no registered workspace table '{sql_name}'");
        };
        // The count is known from the registration. Asking DuckDB again
        // would scan the whole file when `data` is a view over one.
        let rows = Some(entry.row_count);
        self.inspect_by_qualified_name(sql_name, sql_name, sample_rows, rows)
    }

    /// Inspect a table inside an ATTACH-ed (native) database. `schema` and
    /// `table` are unquoted; this function quotes them safely. Fallback
    /// attachments aren't supported here because their tables are already
    /// surfaced as regular workspace entries (use
    /// [`inspect_registered_table`] for those).
    pub fn inspect_attached_table(
        &self,
        alias: &str,
        schema: &str,
        table: &str,
        sample_rows: usize,
    ) -> Result<TableInspection> {
        let attachment = self
            .attachments
            .get(alias)
            .ok_or_else(|| anyhow!("no attachment '{alias}'"))?;
        if !attachment.native {
            bail!(
                "attachment '{alias}' is a fallback-loaded SQLite; inspect via the registered \
                 workspace table instead"
            );
        }
        let qualified = format!(
            "{}.{}.{}",
            quote_ident(alias),
            quote_ident(schema),
            quote_ident(table)
        );
        let display = format!("{alias}.{schema}.{table}");
        self.inspect_by_qualified_name(&qualified, &display, sample_rows, None)
    }

    /// [`Self::inspect_attached_table`] for a library's table, by the parts
    /// a query writes. A table no query of this workspace set up yet is not
    /// there to describe: the error says to run one, since describing it
    /// would have to reach its source.
    pub fn inspect_library_table(
        &self,
        parts: &[String],
        sample_rows: usize,
    ) -> Result<TableInspection> {
        let lib = parts.first().map(String::as_str).unwrap_or_default();
        if !self.libraries.contains_key(lib) {
            bail!(crate::i18n::t("library.inspect_after_query"));
        }
        let qualified = parts
            .iter()
            .map(|p| quote_ident(p))
            .collect::<Vec<_>>()
            .join(".");
        self.inspect_by_qualified_name(&qualified, &parts.join("."), sample_rows, None)
    }

    /// Column names + types of anything the workspace connection can address.
    /// A `DESCRIBE`, so it is metadata only - no `COUNT(*)`, no rows - which is
    /// what makes it safe to call for every table when building a prompt.
    fn columns_of(&self, qualified_sql: &str, display_name: &str) -> Result<Vec<ColumnInspection>> {
        let mut columns: Vec<ColumnInspection> = Vec::new();
        let describe_sql = format!("DESCRIBE {qualified_sql}");
        let mut stmt = self
            .conn
            .prepare(&describe_sql)
            .with_context(|| format!("DESCRIBE {display_name}"))?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(0)?;
            let data_type: String = r.get(1)?;
            columns.push(ColumnInspection { name, data_type });
        }
        Ok(columns)
    }

    /// Every table this workspace can query, with its columns, as
    /// `(name the user would type, columns)` - registered workspace tables
    /// first, then the tables inside each native attachment.
    ///
    /// For the Ask box: a question about an ATTACHed server can only be
    /// answered if the model is told what is in it, and inventing column names
    /// is the failure mode this exists to prevent. Metadata only (see
    /// [`Self::columns_of`]); the attachment listing comes from the same cache
    /// the panel already fills every frame. `max_tables` is a token budget, not
    /// a correctness limit, so tables past it are simply not described. Only
    /// the names `wanted` accepts count, and the others cost no query.
    pub fn schema_overview(
        &self,
        max_tables: usize,
        wanted: impl Fn(&str) -> bool,
    ) -> Vec<(String, Vec<ColumnInspection>)> {
        let mut out: Vec<(String, Vec<ColumnInspection>)> = Vec::new();
        for name in self.tables.keys().filter(|n| wanted(n)) {
            if out.len() >= max_tables {
                return out;
            }
            if let Ok(cols) = self.columns_of(name, name) {
                out.push((name.clone(), cols));
            }
        }
        for (alias, attachment) in &self.attachments {
            if !attachment.native {
                continue; // its tables are already registered workspace entries
            }
            for t in self.list_attached_tables(alias).unwrap_or_default() {
                if out.len() >= max_tables {
                    return out;
                }
                let qualified = format!(
                    "{}.{}.{}",
                    quote_ident(alias),
                    quote_ident(&t.schema),
                    quote_ident(&t.table)
                );
                let display = format!("{alias}.{}.{}", t.schema, t.table);
                if wanted(&display)
                    && let Ok(cols) = self.columns_of(&qualified, &display)
                {
                    out.push((display, cols));
                }
            }
        }
        // Library tables a query of this workspace already set up; one not
        // set up yet has nothing to describe and is left out.
        for parts in self.library_tables() {
            if out.len() >= max_tables {
                return out;
            }
            let display = parts.join(".");
            let qualified = parts
                .iter()
                .map(|p| quote_ident(p))
                .collect::<Vec<_>>()
                .join(".");
            if wanted(&display)
                && let Ok(cols) = self.columns_of(&qualified, &display)
            {
                out.push((display, cols));
            }
        }
        out
    }

    /// `known_rows` skips the `COUNT(*)` when the caller already has it.
    fn inspect_by_qualified_name(
        &self,
        qualified_sql: &str,
        display_name: &str,
        sample_rows: usize,
        known_rows: Option<usize>,
    ) -> Result<TableInspection> {
        let columns = self.columns_of(qualified_sql, display_name)?;

        let count_sql = format!("SELECT COUNT(*) FROM {qualified_sql}");
        let row_count: Option<usize> = known_rows.or_else(|| {
            self.conn
                .query_row(&count_sql, [], |r| r.get::<_, i64>(0))
                .ok()
                .map(|n| n as usize)
        });

        let mut sample: Vec<Vec<String>> = Vec::new();
        if sample_rows > 0 {
            let preview_sql = format!("SELECT * FROM {qualified_sql} LIMIT {sample_rows}");
            if let Ok(table) = execute_query(&self.conn, &preview_sql) {
                for r in 0..table.row_count() {
                    let mut row: Vec<String> = Vec::with_capacity(table.col_count());
                    for c in 0..table.col_count() {
                        row.push(table.get(r, c).map(|v| v.to_string()).unwrap_or_default());
                    }
                    sample.push(row);
                }
            }
        }

        Ok(TableInspection {
            qualified_name: display_name.to_string(),
            row_count,
            columns,
            sample_rows: sample,
        })
    }

    /// Run `query`, paging a plain SELECT; see [`Session::execute_paged`].
    /// The GUI runs it on the runner connection through [`Self::run_job`];
    /// this is the same call on the workspace's own connection.
    pub fn execute_paged(
        &mut self,
        query: &str,
        page_rows: usize,
        slot: u64,
    ) -> Result<PagedResult> {
        Session(&self.conn).execute_paged(query, page_rows, slot)
    }

    /// One page of the result [`Self::execute_paged`] last materialised.
    /// Errors when the last statement was not paged.
    pub fn result_page(&self, slot: u64, offset: usize, len: usize) -> Result<DataTable> {
        Session(&self.conn).result_page(slot, offset, len)
    }

    /// The whole materialised result, for Export and Write result to DB -
    /// neither may ship only the page that happens to be on screen.
    pub fn result_all(&self, slot: u64) -> Result<DataTable> {
        Session(&self.conn).result_all(slot)
    }

    /// Free a slot's materialised result (its editor was closed).
    pub fn drop_result(&self, slot: u64) {
        Session(&self.conn).drop_result(slot);
    }

    /// Execute a statement; see [`Session::execute`].
    pub fn execute(&mut self, query: &str) -> Result<QueryOutcome> {
        Session(&self.conn).execute(query)
    }

    /// The plan DuckDB would run for `query`, without running it: the JSON
    /// plan for the steps and the plain `EXPLAIN` text for the server's own
    /// view. Planning only, so a DELETE explained here deletes nothing.
    pub fn explain(&mut self, query: &str) -> Result<crate::sql::explain::Plan> {
        let q = crate::sql::explain::single_statement(query)?;
        let json = self.explain_value(&format!("EXPLAIN (FORMAT JSON) {q}"))?;
        let text = self.explain_value(&format!("EXPLAIN {q}"))?;
        Ok(crate::sql::explain::Plan {
            steps: crate::sql::explain::duckdb::parse(&json)?,
            server_text: crate::sql::explain::ascii_server_text(&text),
            bytes_scanned: None,
        })
    }

    /// The `explain_value` cell of an EXPLAIN statement's single row.
    fn explain_value(&mut self, sql: &str) -> Result<String> {
        let out = self.execute(sql)?;
        let col = out
            .table
            .columns
            .iter()
            .position(|c| c.name == "explain_value")
            .context("DuckDB returned no plan")?;
        out.table
            .rows
            .first()
            .and_then(|r| r.get(col))
            .map(|v| v.to_string())
            .context("DuckDB returned no plan")
    }

    // --- internal helpers ---

    fn register_or_replace(
        &mut self,
        sql_name: &str,
        table: &DataTable,
        origin: TableOrigin,
    ) -> Result<()> {
        // DROP first so re-registering `data` after an edit doesn't error.
        self.drop_relation(sql_name)?;
        register_table_into(&self.conn, sql_name, table, self.by_moment)?;
        let renamed = super::engine::renamed_columns(&table.columns);
        if renamed.is_empty() {
            self.renamed.remove(sql_name);
        } else {
            self.renamed.insert(sql_name.to_string(), renamed);
        }
        self.tables.insert(
            sql_name.to_string(),
            RegisteredTable {
                sql_name: sql_name.to_string(),
                origin,
                row_count: table.row_count(),
            },
        );
        Ok(())
    }

    fn drop_relation(&self, name: &str) -> Result<()> {
        Session(&self.conn).drop_relation(name)
    }
}

/// Build a unique SQL name from `base` by appending `_2`, `_3`, ... until it
/// no longer collides with `existing`. Caller passes the registry's keys.
pub fn dedupe_sql_name<F: Fn(&str) -> bool>(base: &str, exists: F) -> String {
    crate::data::unique_name(&sanitize_sql_name(base), exists)
}

/// Sanitise a free-form string into a friendly SQL identifier. Lowercases,
/// replaces non-alphanumeric (and non-underscore) chars with `_`, and prefixes
/// with `t_` if the result starts with a digit. Empty input becomes `table`.
pub fn sanitize_sql_name(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        return "table".to_string();
    }
    if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("t_{trimmed}")
    } else {
        trimmed
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
