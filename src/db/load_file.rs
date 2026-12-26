//! A file into a database table: **Load into database...** on a cloud object,
//! after it is downloaded.
//!
//! Every file goes through Parquet: a Parquet file as it is, anything else
//! read by Octa's own reader first (so its columns get the types Open shows,
//! a postcode `01067` stays text) and written to a temporary Parquet file.
//! From there one of two lanes, as for a copy between connections:
//!
//! - **Fast** (a Postgres family or MySQL target, not an update): one
//!   in-memory DuckDB attaches the target and runs `INSERT INTO .. SELECT *
//!   FROM read_parquet(..)`, the statements of a fast copy. The rows never
//!   enter Octa's table model.
//! - **Universal** (every other engine, and updates): DuckDB reads the Parquet
//!   file lazily, and every 50,000 rows go through `write_table`, the first
//!   with the chosen mode, the rest appended.
//!
//! ponytail: a file of another format is held whole in memory once, while it
//! is turned into Parquet, as Open holds it. Stream that reader if loading big
//! CSV files ever matters.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};

use super::copy::{
    DbCopyEnd, DbCopyReport, attach_end, copy_statements, qualified, run_statements, write_parts,
};
use super::{DbConnector, DbWriteMode, DbWriteReport, ensure_write_allowed};
use crate::data::{CellValue, ColumnInfo, DataTable};

/// Rows per `write_table` call on the universal lane, as a copy's.
const BATCH_ROWS: usize = 50_000;

/// Write the file at `path` into `target.schema.table` with `mode`. `secret`
/// is the target's keyring password. `progress` gets the rows written so far
/// (the universal lane only: the fast lane is one statement). `cancel` stops
/// between batches, and interrupts the fast lane's statement; the report then
/// says [`DbCopyReport::stopped`].
pub fn load_file(
    path: &Path,
    target: &DbCopyEnd,
    secret: Option<&str>,
    mode: DbWriteMode,
    progress: &dyn Fn(usize),
    cancel: &AtomicBool,
) -> anyhow::Result<DbCopyReport> {
    ensure_write_allowed(&target.conn, None)?;
    if target.schema.trim().is_empty() || target.table.trim().is_empty() {
        bail!("the target needs a schema and a table name");
    }
    let (parquet, temporary) = match as_parquet(path, cancel) {
        // Given up while the file was read: nothing was written yet.
        Err(_) if cancel.load(Ordering::Relaxed) => {
            return Ok(DbCopyReport {
                stopped: true,
                ..Default::default()
            });
        }
        done => done?,
    };
    let created = matches!(mode, DbWriteMode::Create | DbWriteMode::Replace);
    let fast = target.conn.engine.duckdb_attachable()
        && target.catalog.is_none()
        && !matches!(mode, DbWriteMode::Update(_));
    let outcome = if fast {
        load_fast(&parquet, target, secret, &mode, cancel)
    } else {
        super::connect(&target.conn, secret, target.ssh_secret.as_deref())
            .and_then(|mut c| write_batches(&parquet, c.as_mut(), target, mode, progress, cancel))
            .map(|(total, stopped)| DbCopyReport {
                rows_copied: total.rows_written,
                created: created && (!stopped || total.rows_written > 0),
                stopped,
                updated: total.updated,
                inserted: total.inserted,
                unchanged: total.unchanged,
            })
    };
    if temporary {
        let _ = std::fs::remove_file(&parquet);
    }
    outcome
}

/// The file as Parquet, and whether that is a temporary file to remove.
fn as_parquet(path: &Path, cancel: &AtomicBool) -> anyhow::Result<(PathBuf, bool)> {
    let is_parquet = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("parquet"));
    if is_parquet {
        return Ok((path.to_path_buf(), false));
    }
    let out = crate::formats::large::convert_to_temp_parquet(path, &|_| {}, cancel)
        .with_context(|| format!("reading {}", path.display()))?;
    Ok((out, true))
}

/// `read_parquet('<path>')`, quotes doubled.
fn scan(parquet: &Path) -> String {
    format!(
        "read_parquet('{}')",
        parquet.to_string_lossy().replace('\'', "''")
    )
}

/// The fast lane: the target attached to an in-memory DuckDB, which writes
/// the file into it.
fn load_fast(
    parquet: &Path,
    target: &DbCopyEnd,
    secret: Option<&str>,
    mode: &DbWriteMode,
    cancel: &AtomicBool,
) -> anyhow::Result<DbCopyReport> {
    let duck = duckdb::Connection::open_in_memory().context("opening in-memory DuckDB")?;
    attach_end(&duck, target, secret, "tgt", false, None)?;
    let tgt = qualified("tgt", &target.schema, &target.table);
    let created = matches!(mode, DbWriteMode::Create | DbWriteMode::Replace);
    let statements = copy_statements(mode, &scan(parquet), &tgt);
    run_statements(&duck, &statements, created, cancel, || {})
}

/// The universal lane: the file read a batch at a time, each written to
/// `target` through its connector. An empty file still sends one empty batch,
/// so Create makes the table with its columns.
fn write_batches(
    parquet: &Path,
    conn: &mut dyn DbConnector,
    target: &DbCopyEnd,
    mode: DbWriteMode,
    progress: &dyn Fn(usize),
    cancel: &AtomicBool,
) -> anyhow::Result<(DbWriteReport, bool)> {
    use crate::formats::parquet_reader::{arrow_type_name, arrow_value_to_cell};
    let duck = duckdb::Connection::open_in_memory().context("opening in-memory DuckDB")?;
    let mut stmt = duck.prepare(&format!("SELECT * FROM {}", scan(parquet)))?;
    let stream = stmt.stream_arrow([])?;
    let columns: Vec<ColumnInfo> = stream
        .get_schema()
        .fields()
        .iter()
        .map(|f| ColumnInfo {
            name: f.name().clone(),
            data_type: arrow_type_name(f.data_type()),
        })
        .collect();
    let mut total = DbWriteReport::default();
    let mut mode = Some(mode);
    let sent = std::cell::Cell::new(false);
    let engine = conn.engine();
    let stopped = std::cell::Cell::new(false);
    let mut send_part = |table: DataTable| -> anyhow::Result<()> {
        if cancel.load(Ordering::Relaxed) {
            stopped.set(true);
        }
        if stopped.get() {
            return Ok(());
        }
        // The first batch decides (create, replace, append, update); the rest
        // add to what it made. An update looks every batch's keys up.
        let this = match &mode {
            Some(DbWriteMode::Update(k)) => DbWriteMode::Update(k.clone()),
            _ => mode.take().unwrap_or(DbWriteMode::Append),
        };
        let report = conn.write_table(
            target.catalog.as_deref(),
            &target.schema,
            &target.table,
            this,
            &table,
        )?;
        total.rows_written += report.rows_written;
        total.updated += report.updated;
        total.inserted += report.inserted;
        total.unchanged += report.unchanged;
        sent.set(true);
        progress(total.rows_written);
        Ok(())
    };
    let mut send = |rows: Vec<Vec<CellValue>>| -> anyhow::Result<()> {
        let table = DataTable {
            columns: columns.clone(),
            rows,
            ..DataTable::empty()
        };
        write_parts(engine, table)
            .into_iter()
            .try_for_each(&mut send_part)
    };
    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    for batch in stream {
        let batch = batch.context("reading the Parquet file")?;
        for r in 0..batch.num_rows() {
            rows.push(
                batch
                    .columns()
                    .iter()
                    .map(|a| arrow_value_to_cell(a.as_ref(), r))
                    .collect(),
            );
        }
        while rows.len() >= BATCH_ROWS {
            let rest = rows.split_off(BATCH_ROWS);
            send(std::mem::replace(&mut rows, rest))?;
        }
        if stopped.get() {
            break;
        }
    }
    if !stopped.get() && (!rows.is_empty() || !sent.get()) {
        send(rows)?;
    }
    Ok((total, stopped.get()))
}

#[cfg(test)]
#[path = "load_file_tests.rs"]
mod tests;
