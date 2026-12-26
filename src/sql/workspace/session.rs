//! Running statements on either of a workspace's two connections: its own,
//! on the window thread, or the runner a worker holds while a query runs or
//! `data` is copied ([`SqlWorkspace::run_job`]). Paged results live here too,
//! since both connections page through the same tables.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use anyhow::{Context, Result, bail};
use duckdb::Connection;

use super::SqlWorkspace;
use crate::data::DataTable;
use crate::sql::engine::{
    QueryKind, QueryOutcome, append_rows, create_table_for, execute_query, execute_query_cut,
    is_create, is_mutation, quote_ident,
};

/// Table a paged SELECT is materialised into. The `__octa_` prefix keeps
/// it out of the way of user tables; it is replaced on every paged run and
/// never registered in `tables`, so it stays out of the workspace listing and
/// out of autocomplete.
/// Where a paged result is materialised, one table per result slot: the GUI
/// passes its editor pane's id, so side-by-side editors each keep their own
/// result to page through and export. A single shared table meant the second
/// editor's run replaced the first editor's rows behind its back.
fn result_table(slot: u64) -> String {
    format!("__octa_result_{slot}")
}

/// Ordering key added to that table. Without it a page is a LIMIT/OFFSET over
/// a parallel scan with no promised order, which can repeat or skip rows
/// between pages.
const RESULT_ORDER_COL: &str = "__octa_rn";

/// A statement run for paged display: the first page, plus the exact total
/// when the statement could be paged.
pub struct PagedResult {
    pub outcome: QueryOutcome,
    /// Rows in the whole result. `None` when the statement was not paged (a
    /// mutation, or several statements at once), in which case
    /// `outcome.table` already holds everything there is.
    pub total_rows: Option<usize>,
}

/// The inner query of a statement that can safely be wrapped in
/// `SELECT * FROM (...)`, or `None` when it cannot be.
///
/// Refusing is always safe: the caller falls back to the unpaged path. Only
/// single SELECT-shaped statements qualify - a mutation changes state, and
/// several statements separated by `;` cannot be a subquery.
fn pageable_select(trimmed: &str) -> Option<&str> {
    if trimmed.is_empty() || is_mutation(trimmed) {
        return None;
    }
    let inner = trimmed.trim_end().trim_end_matches(';').trim_end();
    (!inner.is_empty() && !has_bare_semicolon(inner)).then_some(inner)
}

/// Is there a `;` outside a string or quoted identifier? Comments are not
/// tracked, so a `;` inside one reads as bare and the query falls back to the
/// unpaged path - the harmless direction to be wrong in.
fn has_bare_semicolon(s: &str) -> bool {
    let (mut in_single, mut in_double) = (false, false);
    for ch in s.chars() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ';' if !in_single && !in_double => return true,
            _ => {}
        }
    }
    false
}

/// Rows handed to [`SqlWorkspace::run_job`] for `data`, a slice at a time;
/// `None` is the end. A dropped sender stops the copy, `data` untouched.
pub struct DataFeed {
    pub columns: Vec<crate::data::ColumnInfo>,
    pub rows: Receiver<Option<DataTable>>,
}

/// A query for [`SqlWorkspace::run_job`], as [`SqlWorkspace::execute_paged`]
/// takes it.
pub struct JobQuery {
    pub sql: String,
    pub page_rows: usize,
    pub slot: u64,
}

/// What a [`SqlWorkspace::run_job`] did.
pub struct RunDone {
    /// Rows now in `data`, or why the copy failed. `None`: no copy asked.
    pub copied: Option<std::result::Result<usize, String>>,
    /// The query's outcome. `None`: no query asked, or the copy failed and
    /// the query was not run.
    pub query: Option<std::result::Result<PagedResult, String>>,
    /// What the prepare did for each library the query names, for
    /// [`SqlWorkspace::note_libraries`]. Empty when it named none.
    pub libraries: Vec<crate::sql::library::LibraryLanded>,
    /// What DuckDB ran in place of the query, when parts of it ran on their
    /// servers: a later Explain or Write result to DB runs this too.
    pub ran: Option<String>,
    /// The workspace tables holding those servers' answers; the caller
    /// drops them once nothing reads them ([`SqlWorkspace::drop_pushed`]).
    pub pushed: Vec<String>,
}

/// The tables a [`SqlWorkspace::copy_tables_job`] has still to land, so a
/// query that names one waits for it instead of failing on a missing table.
#[derive(Default)]
pub(super) struct Copying {
    names: Mutex<Vec<String>>,
    landed: Condvar,
}

impl Copying {
    fn left(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.names.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn land(&self, name: Option<&str>) {
        self.left().retain(|n| name.is_some_and(|done| n != done));
        self.landed.notify_all();
    }

    /// Wait until no table `sql` may name is on its way, or `stop` is raised.
    fn wait_for(&self, sql: &str, stop: &AtomicBool) {
        let sql = sql.to_lowercase();
        let mut left = self.left();
        while !stop.load(Ordering::Relaxed) && left.iter().any(|n| sql.contains(&n.to_lowercase()))
        {
            // The timeout is for `stop`, which wakes nobody.
            left = self
                .landed
                .wait_timeout(left, std::time::Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Empties a [`Copying`] when its job ends, however it ends: a job dropped
/// before it ran lands nothing, and nobody may wait for it.
struct CopyingEnds(Arc<Copying>);

impl Drop for CopyingEnds {
    fn drop(&mut self) {
        self.0.land(None);
    }
}

/// Stops the query of a [`SqlWorkspace::run_job`], also while it still waits
/// for another tab's copy.
pub struct JobStop {
    raised: AtomicBool,
    running: Arc<duckdb::InterruptHandle>,
}

impl JobStop {
    pub fn interrupt(&self) {
        self.raised.store(true, Ordering::Relaxed);
        self.running.interrupt();
    }
}

impl SqlWorkspace {
    /// Copy each of `feeds` into the workspace table it names, as a job for
    /// a worker: the other open tabs, registered so a query can join them.
    /// One failing (its tab changed, or closed) does not stop the rest. Each
    /// copied table is listed afterwards with [`Self::note_table`].
    ///
    /// It has a connection of its own. On the runner it held that lock while
    /// waiting for the window's next rows, and the window, asking for the
    /// same lock, never sent them: opening the SQL panel beside three tabs
    /// froze Octa (0.23.0 and 0.23.1).
    pub fn copy_tables_job(
        &mut self,
        feeds: Vec<(String, DataFeed)>,
    ) -> impl FnOnce() -> Vec<(String, std::result::Result<usize, String>)> + Send + use<> {
        let conn = self.copy_connection().map_err(|e| format!("{e:#}"));
        let by_moment = self.by_moment;
        self.copying = Arc::new(Copying {
            names: Mutex::new(feeds.iter().map(|(name, _)| name.clone()).collect()),
            landed: Condvar::new(),
        });
        let copying = CopyingEnds(self.copying.clone());
        move || {
            feeds
                .into_iter()
                .map(|(name, feed)| {
                    let copied = conn.as_ref().map_err(String::clone).and_then(|conn| {
                        Session(conn)
                            .copy_into(&name, feed, by_moment)
                            .map_err(|e| format!("{e:#}"))
                    });
                    copying.0.land(Some(&name));
                    (name, copied)
                })
                .collect()
        }
    }

    /// One more connection to this database, set up as the other two are.
    fn copy_connection(&self) -> Result<Connection> {
        let conn = self
            .conn
            .try_clone()
            .context("opening another DuckDB connection")?;
        crate::formats::duckdb_reader::warm_session_timezone(&conn);
        if self.by_moment {
            conn.execute_batch("SET TimeZone = 'UTC'")?;
        }
        Ok(conn)
    }

    /// Copy `data` from `feed`, make the query's libraries reachable
    /// (`prepare`), then run `query`, each optional, as a job for a worker on
    /// the runner connection, so none holds up the window. The copy builds
    /// the new `data` beside the old one and swaps it in whole, so a query on
    /// the window's connection meanwhile sees the old rows, never half of the
    /// new. The [`JobStop`] stops the query; the prepare's own `stop` stops
    /// it. Once a copy landed, the caller calls [`Self::note_active_table`],
    /// and [`Self::note_libraries`] with what the prepare did.
    pub fn run_job(
        &self,
        feed: Option<DataFeed>,
        prepare: Option<crate::sql::library::Prepare>,
        query: Option<JobQuery>,
    ) -> (impl FnOnce() -> RunDone + Send + use<>, Arc<JobStop>) {
        let runner = self.runner.clone();
        let by_moment = self.by_moment;
        let copying = self.copying.clone();
        let stop = Arc::new(JobStop {
            raised: AtomicBool::new(false),
            running: self.runner_interrupt.clone(),
        });
        let stopped_by = stop.clone();
        (
            move || {
                let Ok(conn) = runner.lock() else {
                    return RunDone {
                        copied: feed.map(|_| Err("the SQL worker stopped".to_string())),
                        query: None,
                        libraries: Vec::new(),
                        ran: None,
                        pushed: Vec::new(),
                    };
                };
                let session = Session(&conn);
                let copied = feed.map(|f| {
                    session
                        .copy_into("data", f, by_moment)
                        .map_err(|e| format!("{e:#}"))
                });
                // Only a prepare that was stopped fails: a library that could
                // not be used says so in its own entry, and the others work.
                let prepared = match (&copied, prepare) {
                    (Some(Err(_)), _) | (_, None) => Ok(None),
                    (_, Some(p)) => p.run(&conn).map(Some).map_err(|e| format!("{e:#}")),
                };
                let (prepared, stopped) = match prepared {
                    Ok(p) => (p, None),
                    Err(e) => (None, Some(e)),
                };
                let (libraries, ran, pushed) = match prepared {
                    Some(p) => (p.landed, p.query, p.pushed),
                    None => (Vec::new(), None, Vec::new()),
                };
                let query = match (&copied, stopped, query) {
                    (Some(Err(_)), _, _) | (_, _, None) => None,
                    (_, Some(e), Some(_)) => Some(Err(e)),
                    (_, None, Some(q)) => {
                        copying.wait_for(&q.sql, &stopped_by.raised);
                        // An interrupt before the query starts is forgotten
                        // by DuckDB when it does.
                        Some(if stopped_by.raised.load(Ordering::Relaxed) {
                            Err("INTERRUPT Error: Interrupted!".to_string())
                        } else {
                            session
                                .execute_paged(
                                    ran.as_deref().unwrap_or(&q.sql),
                                    q.page_rows,
                                    q.slot,
                                )
                                .map_err(|e| format!("{e:#}"))
                        })
                    }
                };
                RunDone {
                    copied,
                    query,
                    libraries,
                    ran,
                    pushed,
                }
            },
            stop,
        )
    }
}

/// The statements a workspace runs, on whichever of its two connections runs
/// them: its own, on the window thread, or the runner a worker holds
/// ([`SqlWorkspace::run_job`]). `data`, the registered tables and the paged
/// results live in the main catalog, which both connections share.
pub(super) struct Session<'a>(pub(super) &'a Connection);

impl Session<'_> {
    /// Build table `target` from `feed` beside any old one, then swap it in,
    /// so a query meanwhile sees the old rows, never half of the new. A
    /// dropped feed leaves the old table as it was. Returns the rows copied.
    pub(super) fn copy_into(&self, target: &str, feed: DataFeed, by_moment: bool) -> Result<usize> {
        let next = format!("__octa_next_{target}");
        let next_q = quote_ident(&next);
        self.0
            .execute(&format!("DROP TABLE IF EXISTS {next_q}"), [])?;
        create_table_for(self.0, &next, &feed.columns, by_moment)?;
        let mut rows = 0;
        let filled = (|| -> Result<()> {
            loop {
                match feed.rows.recv() {
                    Ok(Some(slice)) => {
                        rows += slice.row_count();
                        append_rows(self.0, &next, &slice, &feed.columns, by_moment)?;
                    }
                    Ok(None) => return Ok(()),
                    Err(_) => bail!("copying the table into SQL was stopped"),
                }
            }
        })();
        if let Err(e) = filled {
            let _ = self
                .0
                .execute(&format!("DROP TABLE IF EXISTS {next_q}"), []);
            return Err(e);
        }
        self.0.execute_batch("BEGIN TRANSACTION")?;
        let swapped = self.drop_relation(target).and_then(|()| {
            self.0
                .execute(
                    &format!("ALTER TABLE {next_q} RENAME TO {}", quote_ident(target)),
                    [],
                )
                .map(|_| ())
                .context("putting the copied table in place")
        });
        match swapped {
            Ok(()) => self.0.execute_batch("COMMIT")?,
            Err(e) => {
                let _ = self.0.execute_batch("ROLLBACK");
                return Err(e);
            }
        }
        Ok(rows)
    }

    /// Run `query` for paged display: materialise the whole result inside
    /// DuckDB once, hand back the first `page_rows` rows and the **exact**
    /// total.
    ///
    /// The unpaged path pulls every row into a Rust `Vec` and stops at the
    /// file-open cap, so a bare `SELECT * FROM data` cost millions of rows of
    /// memory and reported "2,000,000 (capped)" rather than a real count.
    /// Here the rows stay in DuckDB and only a page crosses into Rust.
    ///
    /// `page_rows` of 0 means "no paging". Anything this cannot safely wrap in
    /// a subquery (a mutation, several statements at once)
    /// falls through to [`Self::execute`] with `total_rows: None`.
    pub fn execute_paged(&self, query: &str, page_rows: usize, slot: u64) -> Result<PagedResult> {
        let inner = match pageable_select(query.trim()) {
            Some(inner) if page_rows > 0 => inner.to_string(),
            _ => {
                return Ok(PagedResult {
                    outcome: self.execute(query)?,
                    total_rows: None,
                });
            }
        };
        let result_table = result_table(slot);
        self.0
            .execute(&format!("DROP TABLE IF EXISTS {result_table}"), [])?;
        // `row_number() OVER ()` over the already-ordered subquery, so a page
        // boundary cannot repeat or skip a row: a plain LIMIT/OFFSET over a
        // parallel table scan has no promised order to page through.
        self.0.execute(
            &format!(
                "CREATE TABLE {result_table} AS \
                 SELECT row_number() OVER () AS {RESULT_ORDER_COL}, * FROM ({inner})"
            ),
            [],
        )?;
        let total: i64 =
            self.0
                .query_row(&format!("SELECT count(*) FROM {result_table}"), [], |r| {
                    r.get(0)
                })?;
        let table = self.result_page(slot, 0, page_rows)?;
        Ok(PagedResult {
            outcome: QueryOutcome {
                kind: QueryKind::Select,
                affected: None,
                table,
                created: None,
                cut: false,
            },
            total_rows: Some(total.max(0) as usize),
        })
    }

    /// One page of the result [`Self::execute_paged`] last materialised.
    /// Errors when the last statement was not paged.
    pub fn result_page(&self, slot: u64, offset: usize, len: usize) -> Result<DataTable> {
        let result_table = result_table(slot);
        execute_query(
            self.0,
            &format!(
                "SELECT * EXCLUDE ({RESULT_ORDER_COL}) FROM {result_table} \
                 ORDER BY {RESULT_ORDER_COL} LIMIT {len} OFFSET {offset}"
            ),
        )
    }

    /// The whole materialised result of `slot`.
    pub fn result_all(&self, slot: u64) -> Result<DataTable> {
        let result_table = result_table(slot);
        execute_query(
            self.0,
            &format!(
                "SELECT * EXCLUDE ({RESULT_ORDER_COL}) FROM {result_table} \
                 ORDER BY {RESULT_ORDER_COL}"
            ),
        )
    }

    /// Free `slot`'s materialised result.
    pub fn drop_result(&self, slot: u64) {
        let _ = self
            .0
            .execute(&format!("DROP TABLE IF EXISTS {}", result_table(slot)), []);
    }

    /// Execute a statement against the workspace's persistent connection.
    /// Same shape as `run_query`. Mutations re-select `data` (preserves the
    /// existing single-table behaviour for the GUI's mutation flow).
    pub fn execute(&self, query: &str) -> Result<QueryOutcome> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            bail!("Query is empty");
        }
        if is_mutation(trimmed) {
            // A CREATE that adds one table or view to the workspace's own
            // catalog hands that table to the caller instead of re-selecting
            // `data`: the catalog diff, not a parser, says what appeared, so
            // CTAS, views, quoted and TEMP names all count. A CREATE inside an
            // attached database is not in this catalog and stays put there.
            let creating = is_create(trimmed);
            let before = if creating {
                self.own_relations()?
            } else {
                BTreeMap::new()
            };
            let affected = self.0.execute(trimmed, [])?;
            if creating {
                let after = self.own_relations()?;
                let mut fresh = after.iter().filter(|(k, _)| !before.contains_key(*k));
                if let (Some(((schema, name), kind)), None) = (fresh.next(), fresh.next()) {
                    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(name));
                    let (table, cut) = self.read_typed(&qualified)?;
                    self.0.execute(&format!("DROP {kind} {qualified}"), [])?;
                    return Ok(QueryOutcome {
                        kind: QueryKind::Mutation,
                        affected: Some(affected),
                        table,
                        created: Some(name.clone()),
                        cut,
                    });
                }
            }
            // Re-select `data` so the GUI mutation path sees the post-state.
            // If `data` no longer exists (the user dropped it), return an
            // empty result rather than erroring.
            let (mutated, cut) =
                execute_query_cut(self.0, "SELECT * FROM data").unwrap_or_else(|_| {
                    let empty = DataTable {
                        columns: Vec::new(),
                        rows: Vec::new(),
                        format_name: Some("SQL Result".to_string()),
                        ..DataTable::empty()
                    };
                    (empty, false)
                });
            return Ok(QueryOutcome {
                kind: QueryKind::Mutation,
                affected: Some(affected),
                table: mutated,
                created: None,
                cut,
            });
        }
        let (result, cut) = execute_query_cut(self.0, trimmed)?;
        Ok(QueryOutcome {
            kind: QueryKind::Select,
            affected: None,
            table: result,
            created: None,
            cut,
        })
    }

    /// Tables and views in the workspace's own catalog (the in-memory database,
    /// where `data` and the registered tables live, plus `temp`, where a
    /// user's `CREATE TEMP` lands), keyed by
    /// (schema, name) with the DROP keyword (`TABLE` / `VIEW`) as the value.
    fn own_relations(&self) -> Result<BTreeMap<(String, String), &'static str>> {
        let mut stmt = self.0.prepare(
            "SELECT table_schema, table_name, table_type FROM information_schema.tables \
             WHERE table_catalog IN (current_database(), 'temp')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (schema, name, ty) = row?;
            let kind = if ty.eq_ignore_ascii_case("VIEW") {
                "VIEW"
            } else {
                "TABLE"
            };
            out.insert((schema, name), kind);
        }
        Ok(out)
    }

    /// `SELECT *` of `qualified`; a column `execute_query` calls `Utf8` keeps its
    /// declared type (`INTEGER[]`), which a save to a `.duckdb` file casts back to.
    fn read_typed(&self, qualified: &str) -> Result<(DataTable, bool)> {
        let (mut table, cut) = execute_query_cut(self.0, &format!("SELECT * FROM {qualified}"))?;
        let mut stmt = self.0.prepare(&format!("DESCRIBE {qualified}"))?;
        let declared: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (name, ty) in declared {
            if let Some(col) = table.columns.iter_mut().find(|c| c.name == name)
                && col.data_type == "Utf8"
            {
                col.data_type = crate::formats::duckdb_reader::duckdb_type_to_arrow(&ty, None);
            }
        }
        table.format_name = None;
        Ok((table, cut))
    }

    /// Drop `name` from the workspace's own catalogs, whether it is a table or
    /// a view there: `data` is a table for an ordinary tab and a view over
    /// the file for a large-file one, and DuckDB refuses `DROP TABLE` on a view
    /// (and the other way round). Attached databases are never touched.
    pub(super) fn drop_relation(&self, name: &str) -> Result<()> {
        let mut stmt = self.0.prepare(
            "SELECT table_catalog, table_schema, table_type FROM information_schema.tables \
             WHERE table_name = ? AND table_catalog IN (current_database(), 'temp')",
        )?;
        let found: Vec<(String, String, String)> = stmt
            .query_map([name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (catalog, schema, kind) in found {
            let what = if kind == "VIEW" { "VIEW" } else { "TABLE" };
            let qualified = format!(
                "{}.{}.{}",
                quote_ident(&catalog),
                quote_ident(&schema),
                quote_ident(name)
            );
            self.0
                .execute(&format!("DROP {what} IF EXISTS {qualified}"), [])
                .with_context(|| format!("dropping {name}"))?;
        }
        Ok(())
    }
}
