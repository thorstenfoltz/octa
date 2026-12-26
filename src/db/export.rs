//! Export database tables to files: the tables of one schema (all, or a
//! chosen few) into a folder, one file per table. Every table is streamed page
//! by page through [`DbConnector::fetch_batches`] into a writer that takes one
//! batch at a time, so a table of any size never sits in memory whole. Hence
//! the formats on offer: the ones that can be written that way.
//!
//! The GUI dialog, `--db-export` and the MCP tool `export_db_tables` all call
//! [`export_tables`].

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};

use super::{DbConnector, paged_sql};
use crate::data::{ColumnInfo, DataTable};
use crate::formats::write_options::WriteOptions;

/// Rows per page fetched from the server.
const BATCH_ROWS: usize = 50_000;

/// What the files are written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Parquet,
    Csv,
    Tsv,
    Jsonl,
}

impl ExportFormat {
    /// In picker order.
    pub const ALL: [ExportFormat; 4] = [Self::Parquet, Self::Csv, Self::Tsv, Self::Jsonl];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Parquet => "parquet",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Jsonl => "jsonl",
        }
    }

    /// The `[fmtname]` stem of this format, for its hover sentence.
    pub fn name_stem(self) -> &'static str {
        match self {
            Self::Parquet => "parquet",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Jsonl => "jsonl",
        }
    }

    /// What the picker shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Parquet => "Parquet",
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Jsonl => "JSON Lines",
        }
    }

    /// From an extension or name as typed on the command line or over MCP
    /// (`parquet`, `.csv`, `ndjson`, ...).
    pub fn parse(name: &str) -> Option<Self> {
        match name
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "parquet" | "pq" => Some(Self::Parquet),
            "csv" => Some(Self::Csv),
            "tsv" | "tab" => Some(Self::Tsv),
            "jsonl" | "ndjson" | "json lines" | "jsonlines" => Some(Self::Jsonl),
            _ => None,
        }
    }
}

/// One export run.
#[derive(Debug, Clone)]
pub struct ExportRequest {
    /// Catalog for a three-level engine (Snowflake, Databricks, BigQuery).
    pub catalog: Option<String>,
    pub schema: String,
    /// The tables to export, in order.
    pub tables: Vec<String>,
    /// Created when missing.
    pub dir: PathBuf,
    pub format: ExportFormat,
    /// Replace files that are already there. Off: such a table is skipped.
    pub overwrite: bool,
    /// Parquet codec and CSV knobs, as Settings or the command line say.
    pub options: WriteOptions,
}

/// What happened to one table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableOutcome {
    Written {
        table: String,
        path: PathBuf,
        rows: usize,
    },
    /// The file was there and `overwrite` was off.
    Skipped {
        table: String,
        path: PathBuf,
    },
    Failed {
        table: String,
        error: String,
    },
}

impl TableOutcome {
    pub fn table(&self) -> &str {
        match self {
            Self::Written { table, .. }
            | Self::Skipped { table, .. }
            | Self::Failed { table, .. } => table,
        }
    }
}

/// Where a run is, for a progress line: table `index` of `count`, and the rows
/// written of it so far.
#[derive(Debug, Clone, Copy)]
pub struct Progress<'a> {
    pub index: usize,
    pub count: usize,
    pub table: &'a str,
    pub rows: usize,
}

/// Export `req.tables` through `conn`. One table failing does not stop the
/// others; `cancel` does (checked between pages), and the table it caught
/// mid-way is reported as failed with nothing left on disk.
pub fn export_tables(
    conn: &mut dyn DbConnector,
    req: &ExportRequest,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> anyhow::Result<Vec<TableOutcome>> {
    std::fs::create_dir_all(&req.dir)?;
    export_each(
        conn,
        req,
        &req.dir,
        &|path| Ok(path.exists().then(|| path.to_path_buf())),
        &|path| Ok(path.to_path_buf()),
        progress,
        cancel,
    )
}

/// A cloud folder as an export's destination: `prefix` inside `provider`
/// (ending in `/`, or empty for the top), and `url` the same folder as an
/// address, which the outcomes name.
pub struct CloudFolder<'a> {
    pub provider: &'a dyn crate::cloud::CloudProvider,
    pub prefix: String,
    pub url: String,
    /// Blocks of one file uploaded at once.
    pub parallel: usize,
}

/// [`export_tables`] into a cloud folder (`req.dir` is not used). Each table
/// is written to a temp folder first, as into a folder on this computer, and
/// uploaded as soon as it is complete, then deleted here: the computer holds
/// one table at a time, and the folder in the cloud only ever sees complete
/// files.
pub fn export_tables_to_cloud(
    conn: &mut dyn DbConnector,
    req: &ExportRequest,
    dest: &CloudFolder<'_>,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> anyhow::Result<Vec<TableOutcome>> {
    let temp = tempfile::tempdir()?;
    let key = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        (
            format!("{}{name}", dest.prefix),
            format!("{}{name}", dest.url),
        )
    };
    export_each(
        conn,
        req,
        temp.path(),
        &|path| {
            let (key, url) = key(path);
            let there = dest
                .provider
                .exists(&key)
                .with_context(|| format!("checking whether {url} is already there"))?;
            Ok(there.then(|| PathBuf::from(url)))
        },
        &|path| {
            let (key, url) = key(path);
            let sent = crate::cloud::upload_file(dest.provider, path, &key, dest.parallel);
            let _ = std::fs::remove_file(path);
            sent.with_context(|| format!("uploading to {url}"))?;
            Ok(PathBuf::from(url))
        },
        progress,
        cancel,
    )
}

/// The loop of both: each table into `dir`, then `place`d where it belongs,
/// which names it for the outcome. `there` names the file of that name
/// already where it would go; when it cannot tell, the table fails, since
/// writing on might replace a file the user wanted kept.
fn export_each(
    conn: &mut dyn DbConnector,
    req: &ExportRequest,
    dir: &Path,
    there: &dyn Fn(&Path) -> anyhow::Result<Option<PathBuf>>,
    place: &dyn Fn(&Path) -> anyhow::Result<PathBuf>,
    progress: &dyn Fn(Progress),
    cancel: &AtomicBool,
) -> anyhow::Result<Vec<TableOutcome>> {
    let mut used = HashSet::new();
    let mut out = Vec::with_capacity(req.tables.len());
    for (index, table) in req.tables.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let path = dir.join(file_name(table, req.format, &mut used));
        if !req.overwrite {
            let kept = match there(&path) {
                Ok(None) => None,
                Ok(Some(path)) => Some(TableOutcome::Skipped {
                    table: table.clone(),
                    path,
                }),
                Err(e) => Some(TableOutcome::Failed {
                    table: table.clone(),
                    error: format!("{e:#}"),
                }),
            };
            if let Some(outcome) = kept {
                out.push(outcome);
                continue;
            }
        }
        let report = |rows| {
            progress(Progress {
                index,
                count: req.tables.len(),
                table,
                rows,
            })
        };
        report(0);
        out.push(
            match export_one(conn, req, table, &path, &report, cancel)
                .and_then(|rows| Ok((rows, place(&path)?)))
            {
                Ok((rows, path)) => TableOutcome::Written {
                    table: table.clone(),
                    path,
                    rows,
                },
                Err(e) => TableOutcome::Failed {
                    table: table.clone(),
                    error: format!("{e:#}"),
                },
            },
        );
    }
    Ok(out)
}

/// Stream one table into `path` (through a temp, so a failure leaves
/// nothing half-written under the real name). Returns the rows written.
fn export_one(
    conn: &mut dyn DbConnector,
    req: &ExportRequest,
    table: &str,
    path: &Path,
    progress: &dyn Fn(usize),
    cancel: &AtomicBool,
) -> anyhow::Result<usize> {
    let engine = conn.engine();
    let q = |s: &str| engine.quote_ident(s);
    let name = match &req.catalog {
        Some(c) => format!("{}.{}.{}", q(c), q(&req.schema), q(table)),
        None => format!("{}.{}", q(&req.schema), q(table)),
    };
    let select = format!("SELECT * FROM {name}");
    let job = SelectExport {
        select: &select,
        path,
        format: req.format,
        options: &req.options,
        max_rows: usize::MAX,
    };
    let done = export_select(conn, &job, cancel, progress, &mut |conn| {
        catalog_columns(conn, req.catalog.as_deref(), &req.schema, table)
    })?;
    Ok(done.rows)
}

/// One statement's rows into one file: what [`export_select`] writes.
pub struct SelectExport<'a> {
    /// Any statement that returns rows.
    pub select: &'a str,
    pub path: &'a Path,
    pub format: ExportFormat,
    pub options: &'a WriteOptions,
    /// Stop after this many rows; `usize::MAX` takes them all.
    pub max_rows: usize,
}

/// What [`export_select`] wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectExported {
    pub rows: usize,
    /// The statement had more rows than `max_rows`, so the file holds part of
    /// them. Found by reading on into the next row, so a result of exactly
    /// `max_rows` is not called cut.
    pub cut: bool,
}

/// Stream the rows of `job.select` into `job.path` one page at a time,
/// through a temp file so a failure or a cancel leaves nothing under the
/// real name. `cancel` is checked between pages. `empty_columns` names the
/// columns of a result with no rows, which the drivers name none of.
pub fn export_select(
    conn: &mut dyn DbConnector,
    job: &SelectExport,
    cancel: &AtomicBool,
    progress: &dyn Fn(usize),
    empty_columns: &mut dyn FnMut(&mut dyn DbConnector) -> anyhow::Result<Vec<ColumnInfo>>,
) -> anyhow::Result<SelectExported> {
    let engine = conn.engine();
    crate::formats::write_atomically(job.path, |tmp| {
        let mut sink: Option<Sink> = None;
        let mut rows = 0usize;
        let mut cut = false;
        let fetched = conn.fetch_batches(job.select, BATCH_ROWS, &mut |batch| {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let room = job.max_rows - rows;
            let batch = if batch.row_count() > room {
                // One row past the cap says there are more; stop the read
                // there instead of paging through the rest.
                cut = true;
                batch.clone_with_rows(&(0..room).collect::<Vec<_>>())
            } else {
                batch
            };
            if sink.is_none() {
                sink = Some(Sink::create(tmp, job.format, job.options, &batch)?);
            }
            if let Some(sink) = sink.as_mut() {
                sink.write(&batch)?;
            }
            rows += batch.row_count();
            progress(rows);
            if cut {
                bail!("enough rows");
            }
            Ok(())
        });
        // The stop above is how a cut read ends, not a failure.
        if !cut {
            fetched?;
        }
        // An empty table hands over no page at all, so the file's header and
        // schema have to come from somewhere else.
        let sink = match sink {
            Some(sink) => sink,
            None => {
                let mut empty = conn.query(&paged_sql(engine, job.select, 1, 0))?;
                if empty.columns.is_empty() {
                    empty.columns = empty_columns(conn)?;
                }
                if empty.columns.is_empty() {
                    bail!("the table is empty and the server does not list its columns");
                }
                let mut sink = Sink::create(tmp, job.format, job.options, &empty)?;
                sink.write(&empty)?;
                rows = empty.row_count();
                sink
            }
        };
        sink.finish()?;
        Ok(SelectExported { rows, cut })
    })
}

/// The columns of an empty table, from the server's catalog: the drivers name
/// a result's columns from the rows it returns, and an empty table returns
/// none. Their types are unknown there, so they are written as text.
pub fn catalog_columns(
    conn: &mut dyn DbConnector,
    catalog: Option<&str>,
    schema: &str,
    table: &str,
) -> anyhow::Result<Vec<ColumnInfo>> {
    let all =
        super::relationships::scan_columns(conn, catalog, &[schema.to_string()], Some(table))?;
    let names = super::relationships::table_columns(&all, table)
        .map(|(_, columns)| columns)
        .unwrap_or_default();
    Ok(names
        .into_iter()
        .map(|name| ColumnInfo {
            name,
            data_type: "Utf8".into(),
        })
        .collect())
}

/// The file a table is written to: its name with anything a file system would
/// refuse replaced, and a number added when two tables would land on the same
/// file (`Users` and `users` on a case-insensitive disk).
fn file_name(table: &str, format: ExportFormat, used: &mut HashSet<String>) -> String {
    let mut stem: String = table
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    stem = stem.trim().trim_matches('.').to_string();
    if stem.is_empty() {
        stem = "table".to_string();
    }
    let candidate = crate::data::unique_name(&stem, |c| used.contains(&c.to_lowercase()));
    used.insert(candidate.to_lowercase());
    format!("{candidate}.{}", format.extension())
}

/// A file being written one batch at a time.
enum Sink {
    Delimited {
        writer:
            csv::Writer<crate::formats::charset::EncodingWriter<std::io::BufWriter<std::fs::File>>>,
        decimal_comma: bool,
        /// What the character set cannot store, over the whole table.
        fitter: crate::formats::charset::Fitter,
        /// The written row number of the next batch's first row.
        next_row: usize,
    },
    Parquet(crate::formats::parquet_reader::ParquetStreamWriter),
    Jsonl(std::io::BufWriter<std::fs::File>),
}

impl Sink {
    /// Open `path`, taking the columns (and for CSV the header) from `first`.
    fn create(
        path: &Path,
        format: ExportFormat,
        options: &WriteOptions,
        first: &DataTable,
    ) -> anyhow::Result<Self> {
        let file =
            || -> anyhow::Result<_> { Ok(std::io::BufWriter::new(std::fs::File::create(path)?)) };
        Ok(match format {
            ExportFormat::Parquet => {
                Self::Parquet(crate::formats::parquet_reader::ParquetStreamWriter::create(
                    path,
                    &first.columns,
                    &options.parquet,
                )?)
            }
            ExportFormat::Csv | ExportFormat::Tsv => {
                let csv = &options.csv;
                let delimiter = if format == ExportFormat::Tsv {
                    b'\t'
                } else {
                    csv.delimiter
                };
                let mut fitter =
                    crate::formats::charset::Fitter::new(csv.target()?, csv.replace_unstorable);
                let mut writer =
                    crate::formats::csv_reader::delimited_writer(file()?, csv, delimiter)?;
                if csv.write_header {
                    crate::formats::csv_reader::write_delimited_header(
                        &mut writer,
                        &first.columns,
                        &mut fitter,
                    )?;
                }
                Self::Delimited {
                    writer,
                    decimal_comma: csv.decimal_comma,
                    fitter,
                    next_row: 1,
                }
            }
            ExportFormat::Jsonl => Self::Jsonl(file()?),
        })
    }

    fn write(&mut self, batch: &DataTable) -> anyhow::Result<()> {
        match self {
            Self::Delimited {
                writer,
                decimal_comma,
                fitter,
                next_row,
            } => {
                crate::formats::csv_reader::write_delimited_rows(
                    writer,
                    batch,
                    *decimal_comma,
                    fitter,
                    *next_row,
                )?;
                *next_row += batch.row_count();
                Ok(())
            }
            Self::Parquet(writer) => writer.write(batch),
            Self::Jsonl(out) => {
                let rows = crate::formats::json_reader::table_to_json_marked(batch);
                for row in rows.as_array().into_iter().flatten() {
                    let line = serde_json::to_string(row)?;
                    out.write_all(
                        crate::formats::json_reader::restore_long_numbers(&line).as_bytes(),
                    )?;
                    out.write_all(b"\n")?;
                }
                Ok(())
            }
        }
    }

    fn finish(self) -> anyhow::Result<()> {
        match self {
            Self::Delimited {
                mut writer, fitter, ..
            } => {
                writer.flush()?;
                fitter.finish()?;
            }
            Self::Parquet(writer) => writer.finish()?,
            Self::Jsonl(mut out) => out.flush()?,
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
