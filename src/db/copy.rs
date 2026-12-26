//! Server-to-server table copy, any engine to any engine, via two lanes
//! ([`choose_lane`]):
//!
//! - **Fast** (both engines DuckDB-attachable, i.e. Postgres/Redshift/MySQL):
//!   ATTACH source read-only + target writable in one in-memory DuckDB and
//!   `INSERT INTO tgt SELECT * FROM src`. The data streams server-to-server
//!   without ever materialising in Octa's table model, the postgres extension
//!   writes via binary COPY, and it is unaffected by the initial-load row cap.
//!   The DuckDB extensions install over the network on first use (then cached).
//! - **Universal** (any other pair, incl. the warehouses and SQL Server): pull
//!   batches from the source through [`DbConnector::fetch_batches`] and write
//!   each to the target via [`DbConnector::write_table`]. Slower (data passes
//!   through Octa) but works for every engine.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};

use crate::data::DataTable;
use crate::sql::duckdb_attach;

use super::{
    DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, auth, ensure_write_allowed,
    paged_sql,
};

/// Which copy strategy a source->target pair uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyLane {
    /// Both engines are DuckDB-attachable: stream server-to-server through an
    /// in-memory DuckDB (binary COPY, uncapped, fastest).
    Fast,
    /// At least one engine is not attachable: pull batches from the source and
    /// write them to the target through Octa (works for any pair).
    Universal,
}

/// Rows per batch on the universal lane.
const COPY_BATCH_ROWS: usize = 50_000;

/// `batch` as what one `write_table` call may take: whole, except on Oracle,
/// where the driver leaves a cursor open per statement and the server hangs up
/// after 300. Such a call is one transaction, so it is kept to about 800 KB of
/// text, 200 statements of 8 KB at most, half of each unused at worst.
pub(crate) fn write_parts(engine: DbEngine, batch: DataTable) -> Vec<DataTable> {
    const MOST_BYTES: usize = 800_000;
    if engine != DbEngine::Oracle || batch.rows.is_empty() {
        return vec![batch];
    }
    // The statement repeats the table and its columns for every row.
    let names: usize = batch.columns.iter().map(|c| c.name.len() + 4).sum();
    let mut parts: Vec<DataTable> = Vec::new();
    let mut bytes = usize::MAX;
    for row in batch.rows {
        let cost = 100 + names + row.iter().map(|c| c.to_string().len() + 8).sum::<usize>();
        // A row past half a statement gets one of its own.
        let cost = cost.max(if cost > 4_000 { 8_000 } else { 0 });
        if bytes.saturating_add(cost) > MOST_BYTES {
            parts.push(DataTable {
                columns: batch.columns.clone(),
                ..DataTable::empty()
            });
            bytes = 0;
        }
        bytes += cost;
        parts.last_mut().expect("one was pushed").rows.push(row);
    }
    parts
}

/// Pick the copy lane for an engine pair: [`CopyLane::Fast`] only when both
/// sides are DuckDB-attachable, else [`CopyLane::Universal`].
pub fn choose_lane(src: DbEngine, tgt: DbEngine) -> CopyLane {
    if src.duckdb_attachable() && tgt.duckdb_attachable() {
        CopyLane::Fast
    } else {
        CopyLane::Universal
    }
}

/// Outcome of a [`copy_table`] run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbCopyReport {
    /// Rows written: on an update the changed and the new ones.
    pub rows_copied: usize,
    /// Whether the target table was created by this copy.
    pub created: bool,
    /// How an update split the rows, see [`super::DbWriteReport`].
    pub updated: usize,
    pub inserted: usize,
    pub unchanged: usize,
    /// It was asked to stop and did. `rows_copied` are in the target, and
    /// `created` says whether the table was already made (anew).
    pub stopped: bool,
}

/// One side of the copy.
#[derive(Debug, Clone)]
pub struct DbCopyEnd {
    pub conn: DbConnection,
    /// Keyring credential for this end's SSH tunnel, when it has one. Lives
    /// here rather than as another positional argument: `copy_table` already
    /// takes two secrets and a third pair would be easy to cross over.
    pub ssh_secret: Option<String>,
    /// Catalog for a three-level engine (Snowflake/Databricks/BigQuery), else
    /// None. Only meaningful for the source on the universal lane.
    pub catalog: Option<String>,
    pub schema: String,
    pub table: String,
}

/// `"alias"."schema"."table"` with DuckDB double-quote quoting.
pub(crate) fn qualified(alias: &str, schema: &str, table: &str) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    format!("{}.{}.{}", q(alias), q(schema), q(table))
}

/// The statements run after both ATTACHes, in order. Pure for unit tests.
/// Create/Replace build the target's schema from the source via a LIMIT 0
/// CTAS, then a separate INSERT..SELECT carries the rows (its execute()
/// return is the row count, which a plain CTAS would not report). Append goes
/// by column name, as `write_table` does: by position, a source headed
/// `last_name, first_name` filled `first_name` with last names.
pub(crate) fn copy_statements(mode: &DbWriteMode, src: &str, tgt: &str) -> Vec<String> {
    let mut out = Vec::new();
    if matches!(mode, DbWriteMode::Replace) {
        out.push(format!("DROP TABLE IF EXISTS {tgt}"));
    }
    if matches!(mode, DbWriteMode::Create | DbWriteMode::Replace) {
        out.push(format!("CREATE TABLE {tgt} AS SELECT * FROM {src} LIMIT 0"));
    }
    let by_name = match mode {
        DbWriteMode::Append => " BY NAME",
        _ => "",
    };
    out.push(format!("INSERT INTO {tgt}{by_name} SELECT * FROM {src}"));
    out
}

/// Whether both ends are the same database, also through two saved connections
/// that write its address differently. Asked for both lanes: a Replace of a
/// table with itself drops it before (fast) or while (universal) it is read.
///
/// Errs towards "no" where nothing tells: two jump hosts, or two host names of
/// one address, which a cloud gateway gives to servers of different people.
fn one_database(a: &DbCopyEnd, b: &DbCopyEnd) -> bool {
    use DbEngine::*;
    let catalog = |e: &DbCopyEnd| {
        let named = e.catalog.as_deref().unwrap_or(&e.conn.database);
        named.trim().to_string()
    };
    if a.conn.id == b.conn.id {
        return catalog(a) == catalog(b);
    }
    let (x, y) = (&a.conn, &b.conn);
    let postgres = |e| matches!(e, Postgres | Redshift | YugabyteDb | CockroachDb);
    if x.engine != y.engine && !(postgres(x.engine) && postgres(y.engine)) {
        return false;
    }
    if x.engine.is_file() {
        let file = |c: &DbConnection| std::fs::canonicalize(c.database.trim()).ok();
        return file(x).is_some() && file(x) == file(y);
    }
    // The schema is the database there, and Database only where one starts.
    let schema_names_it = matches!(x.engine, MySql | ClickHouse | MongoDb | Cassandra);
    if !schema_names_it && catalog(a) != catalog(b) {
        return false;
    }
    if x.engine == BigQuery {
        // A project's name is the same for everybody.
        return true;
    }
    let jump = |c: &DbConnection| {
        let ssh = c.ssh.as_ref()?;
        Some((ssh.host.trim().to_lowercase(), ssh.port))
    };
    if x.port != y.port || jump(x) != jump(y) {
        return false;
    }
    let (h, i) = (x.host.trim(), y.host.trim());
    if h.is_empty() && i.is_empty() {
        // A cloud service found by its sign-in: another one, another account.
        return x.username == y.username;
    }
    h.eq_ignore_ascii_case(i) || (x.ssh.is_none() && one_address(h, i, x.port))
}

/// Whether two hosts are one computer, when at least one of them is written as
/// an address or as `localhost`.
fn one_address(a: &str, b: &str, port: u16) -> bool {
    use std::net::{IpAddr, ToSocketAddrs};
    let literal = |h: &str| h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().is_ok();
    if !literal(a) && !literal(b) {
        return false;
    }
    let addresses = |h: &str| -> Vec<IpAddr> {
        let found = (h, port).to_socket_addrs();
        found.map_or(Vec::new(), |all| all.map(|s| s.ip()).collect())
    };
    let (a, b) = (addresses(a), addresses(b));
    a.iter().any(|x| {
        b.iter()
            .any(|y| x == y || (x.is_loopback() && y.is_loopback()))
    })
}

/// Copy `source.schema.table` into `target.schema.table` in one streaming
/// pass. `mode` follows [`DbWriteMode`]: Create (table must not exist),
/// Append (must exist, columns compatible), Replace (drop + recreate). The
/// target connection's `allow_writes` gate is enforced; secrets are the
/// resolved keyring/token passwords (token auth may shell out to a cloud
/// CLI, so call this off the UI thread).
pub fn copy_table(
    source: &DbCopyEnd,
    source_secret: Option<&str>,
    target: &DbCopyEnd,
    target_secret: Option<&str>,
    mode: DbWriteMode,
    steer: Steer<'_>,
) -> anyhow::Result<DbCopyReport> {
    ensure_write_allowed(&target.conn, None)?;
    if source.schema == target.schema
        && source.table == target.table
        && one_database(source, target)
    {
        bail!("source and target are the same table");
    }
    let lane = match mode {
        // DuckDB writes into an attached server only by INSERT.
        DbWriteMode::Update(_) => CopyLane::Universal,
        _ => choose_lane(source.conn.engine, target.conn.engine),
    };
    match lane {
        // The fast lane is a single SQL statement inside DuckDB, so there is
        // nothing to report between "started" and "done": `progress` is only
        // called by the universal lane, which moves the rows itself.
        CopyLane::Fast => copy_fast(source, source_secret, target, target_secret, mode, steer),
        CopyLane::Universal => {
            copy_universal(source, source_secret, target, target_secret, mode, steer)
        }
    }
}

/// How a running copy reports and is stopped, on either lane.
#[derive(Clone, Copy)]
pub struct Steer<'a> {
    /// Gets the rows written so far after each batch (universal lane only).
    pub progress: &'a dyn Fn(usize),
    /// Set to stop: the statement running on the source is cancelled. What
    /// was written stays, and the report says so ([`DbCopyReport::stopped`]).
    pub stop: &'a AtomicBool,
}

static NEVER: AtomicBool = AtomicBool::new(false);

impl Steer<'_> {
    /// Nobody watches and nobody stops it.
    pub const NONE: Steer<'static> = Steer {
        progress: &|_| {},
        stop: &NEVER,
    };
}

/// Run `work`, calling `halt` over and over from another thread once `stop`
/// is set: one call between two statements stops neither.
pub(crate) fn with_stop<T>(
    stop: &AtomicBool,
    halt: impl Fn() + Send,
    work: impl FnOnce() -> T,
) -> T {
    /// Ends the watching thread, also when `work` panics.
    struct Done<'a>(&'a AtomicBool);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        let done = &done;
        s.spawn(move || {
            while !done.load(Ordering::Relaxed) {
                let mut wait = 50;
                if stop.load(Ordering::Relaxed) {
                    halt();
                    // A server's cancel opens a connection each time.
                    wait = 500;
                }
                std::thread::sleep(std::time::Duration::from_millis(wait));
            }
        });
        let _done = Done(done);
        work()
    })
}

/// Run a fast lane's statements ([`copy_statements`]) one after another. A
/// stop interrupts the one running, which takes its rows back; what the ones
/// before it did (the table made anew) stays. `end_source` is called along
/// with each interrupt.
pub(crate) fn run_statements(
    duck: &duckdb::Connection,
    statements: &[String],
    created: bool,
    stop: &AtomicBool,
    end_source: impl Fn() + Send,
) -> anyhow::Result<DbCopyReport> {
    let handle = duck.interrupt_handle();
    with_stop(
        stop,
        move || {
            handle.interrupt();
            end_source();
        },
        || {
            let mut rows = 0;
            for (i, stmt) in statements.iter().enumerate() {
                let stopped = |done: usize| DbCopyReport {
                    created: created && done > 0,
                    stopped: true,
                    ..Default::default()
                };
                if stop.load(Ordering::Relaxed) {
                    return Ok(stopped(i));
                }
                match duck.execute(stmt, []) {
                    Ok(n) => rows = n,
                    Err(e) if stop.load(Ordering::Relaxed) => {
                        tracing::debug!("stopped while running {stmt}: {e}");
                        return Ok(stopped(i));
                    }
                    Err(e) => return Err(e).with_context(|| format!("running: {stmt}")),
                }
            }
            Ok(DbCopyReport {
                rows_copied: rows,
                created,
                ..Default::default()
            })
        },
    )
}

/// The fast lane: both engines attachable, stream through one in-memory DuckDB.
/// Guards are checked by [`copy_table`]; the lane choice guarantees both sides
/// are attachable.
fn copy_fast(
    source: &DbCopyEnd,
    source_secret: Option<&str>,
    target: &DbCopyEnd,
    target_secret: Option<&str>,
    mode: DbWriteMode,
    steer: Steer<'_>,
) -> anyhow::Result<DbCopyReport> {
    let duck = duckdb::Connection::open_in_memory().context("opening in-memory DuckDB")?;
    // Letters and digits only, and this copy's alone.
    let name = format!("octa_copy_{}", crate::db::documents::new_id());
    let postgres = source.conn.engine != DbEngine::MySql;
    let named = postgres.then_some(name.as_str());
    attach_end(&duck, source, source_secret, "src", true, named)?;
    attach_end(&duck, target, target_secret, "tgt", false, None)?;

    let src_ref = qualified("src", &source.schema, &source.table);
    let tgt_ref = qualified("tgt", &target.schema, &target.table);
    let created = matches!(mode, DbWriteMode::Create | DbWriteMode::Replace);
    let statements = copy_statements(&mode, &src_ref, &tgt_ref);
    // Interrupted, DuckDB still reads what is left of a Postgres answer before
    // it lets go, minutes for a big table. So the server is told to end it
    // too. A MySQL source ends at once.
    let end_source = || {
        if !postgres {
            return;
        }
        let sql = format!(
            "SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE application_name = '{name}'"
        );
        let told = crate::db::connect(&source.conn, source_secret, source.ssh_secret.as_deref())
            .and_then(|mut c| c.query(&sql));
        if let Err(e) = told {
            tracing::debug!("could not end the copy's query at the source: {e:#}");
        }
    };
    run_statements(&duck, &statements, created, steer.stop, end_source)
}

/// ATTACH one attachable end to `duck` as `alias`: its DuckDB extension
/// (network on first use), its SSH tunnel (the fast lane never calls
/// `db::connect`; the ATTACH string names the loopback forward through
/// `dial_target`), its password. Callers have checked it is attachable.
pub(crate) fn attach_end(
    duck: &duckdb::Connection,
    end: &DbCopyEnd,
    secret: Option<&str>,
    alias: &str,
    read_only: bool,
    app_name: Option<&str>,
) -> anyhow::Result<()> {
    let pass = auth::resolve_password(&end.conn, secret)?;
    let ext = match end.conn.engine {
        DbEngine::Postgres | DbEngine::Redshift | DbEngine::YugabyteDb => "postgres",
        DbEngine::MySql => "mysql",
        e => bail!("{} cannot be attached to DuckDB", e.label()),
    };
    duck.execute_batch(&format!("INSTALL {ext}; LOAD {ext};"))
        .with_context(|| format!("installing the DuckDB {ext} extension (network on first use)"))?;
    let conn = crate::db::ssh_tunnel::with_tunnel(&end.conn, end.ssh_secret.as_deref())
        .with_context(|| format!("opening the SSH tunnel for '{}'", end.conn.name))?;
    let what = if read_only { "source" } else { "target" };
    duckdb_attach(duck, &conn, &pass, alias, read_only, app_name)
        .with_context(|| format!("attaching {what} '{}'", end.conn.name))
}

/// The universal lane: connect to both engines and stream batches from source
/// to target through Octa. Works for any pair (the only lane that reaches the
/// warehouse engines). Guards are checked by [`copy_table`].
pub(crate) fn copy_universal(
    source: &DbCopyEnd,
    source_secret: Option<&str>,
    target: &DbCopyEnd,
    target_secret: Option<&str>,
    mode: DbWriteMode,
    steer: Steer<'_>,
) -> anyhow::Result<DbCopyReport> {
    let mut src = super::connect(&source.conn, source_secret, source.ssh_secret.as_deref())
        .with_context(|| format!("connecting source '{}'", source.conn.name))?;
    let mut tgt = super::connect(&target.conn, target_secret, target.ssh_secret.as_deref())
        .with_context(|| format!("connecting target '{}'", target.conn.name))?;
    let e = source.conn.engine;
    let q = |s: &str| e.quote_ident(s);
    let src_name = match &source.catalog {
        Some(c) => format!("{}.{}.{}", q(c), q(&source.schema), q(&source.table)),
        None => format!("{}.{}", q(&source.schema), q(&source.table)),
    };
    let select = format!("SELECT * FROM {src_name}");
    let created = matches!(mode, DbWriteMode::Create | DbWriteMode::Replace);
    let total = copy_batches(
        src.as_mut(),
        tgt.as_mut(),
        &select,
        &target.schema,
        &target.table,
        mode,
        steer,
    )?;
    let (total, stopped) = total;
    Ok(DbCopyReport {
        rows_copied: total.rows_written,
        created: created && (!stopped || total.rows_written > 0),
        stopped,
        updated: total.updated,
        inserted: total.inserted,
        unchanged: total.unchanged,
    })
}

/// Pull `select_sql` from `source` in batches and write each to `target`. The
/// first batch uses `mode`; every later batch forces Append so a multi-batch
/// copy builds one table, except an update, which looks every batch's keys up.
/// Returns what all batches wrote together, and whether it was stopped before
/// the end.
///
/// An empty source sends no batch, so its columns are asked for on their own:
/// Create and Replace then make the table without rows, as the fast lane does.
///
/// ponytail: a key the source holds twice is refused within a batch only, not
/// across two, where the later row wins. Keep the keys of all batches if a
/// source without a unique key ever matters.
///
/// `progress` is called with the running row count after each batch. There is
/// no total to report against: knowing it would cost a `COUNT(*)`, a second
/// full scan of the source before the copy even starts.
pub(crate) fn copy_batches(
    source: &mut dyn DbConnector,
    target: &mut dyn DbConnector,
    select_sql: &str,
    tgt_schema: &str,
    tgt_table: &str,
    mode: DbWriteMode,
    steer: Steer<'_>,
) -> anyhow::Result<(DbWriteReport, bool)> {
    let mut total = DbWriteReport::default();
    let mut mode = mode;
    // Only the reading is cancelled: a batch being written is finished, or
    // the target would hold half of it on a server without transactions.
    let mut stopped = false;
    let cancel = source.cancel_handle();
    let halt = move || {
        if let Some(cancel) = &cancel {
            cancel();
        }
    };
    let mut sink = |batch: DataTable| -> anyhow::Result<()> {
        for part in write_parts(target.engine(), batch) {
            if steer.stop.load(Ordering::Relaxed) {
                stopped = true;
                bail!("stopped");
            }
            let next = match &mode {
                DbWriteMode::Update(_) => mode.clone(),
                _ => DbWriteMode::Append,
            };
            let this = std::mem::replace(&mut mode, next);
            let report = target.write_table(None, tgt_schema, tgt_table, this, &part)?;
            total.rows_written += report.rows_written;
            total.updated += report.updated;
            total.inserted += report.inserted;
            total.unchanged += report.unchanged;
            (steer.progress)(total.rows_written);
        }
        Ok(())
    };
    let mut writing_failed = false;
    let read = with_stop(steer.stop, halt, || {
        source.fetch_batches(select_sql, COPY_BATCH_ROWS, &mut |batch| {
            sink(batch).inspect_err(|_| writing_failed = true)
        })
    });
    if let Err(e) = read {
        // The cancelled query answers with the server's own error.
        if stopped || (!writing_failed && steer.stop.load(Ordering::Relaxed)) {
            tracing::debug!("the copy was stopped: {e:#}");
            return Ok((total, true));
        }
        return Err(e);
    }
    // Still set only when no batch came: every batch turns it into Append.
    if matches!(mode, DbWriteMode::Create | DbWriteMode::Replace) {
        let mut empty = source.query(&paged_sql(source.engine(), select_sql, 1, 0))?;
        if empty.columns.is_empty() {
            bail!("the source is empty and names no columns, so there is no table to create");
        }
        // A row added since the read above belongs to the next copy.
        empty.rows.clear();
        target.write_table(None, tgt_schema, tgt_table, mode, &empty)?;
    }
    Ok((total, false))
}

#[cfg(test)]
#[path = "copy_tests.rs"]
mod tests;
