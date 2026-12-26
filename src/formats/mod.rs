pub mod access_reader;
pub mod archive_reader;
pub mod arrow_ipc_reader;
pub mod avro_reader;
pub mod bson_reader;
pub mod charset;
pub mod compression;
pub mod csv_reader;
pub mod damage;
pub mod dbf_reader;
pub mod decrypt;
pub(crate) mod doc_tables;
pub mod docx_reader;
mod duckdb_nested;
pub mod duckdb_reader;
pub mod einvoice;
pub mod emptied;
pub mod encrypt;
pub mod epub_reader;
pub mod excel_layout;
pub mod excel_reader;
pub mod follow;
pub mod fwf_reader;
pub mod fwf_writer;
pub mod geojson_reader;
pub mod gpkg_reader;
pub mod gpx_reader;
pub mod hdf5_reader;
pub mod html_reader;
pub mod image_reader;
pub mod json_reader;
pub mod jupyter_reader;
pub mod kml_reader;
pub mod lakehouse_history;
pub mod lakehouse_reader;
pub mod lance_reader;
pub mod large;
pub mod log;
pub mod mail;
pub mod markdown_reader;
pub mod mat_reader;
pub mod msgpack_reader;
pub mod netcdf_reader;
pub mod numpy_reader;
pub mod ocr;
pub mod ods_reader;
pub mod odt_reader;
pub mod orc_reader;
pub mod parquet_reader;
pub mod partial_reads;
pub mod pdf_reader;
pub mod qvd_reader;
pub mod rds_reader;
pub mod sas_reader;
pub mod shapefile_reader;
pub mod sheet_tables;
pub mod sniff;
pub mod spss_reader;
pub mod sql_dump_reader;
pub mod sqlite_reader;
pub mod stata_reader;
pub mod text_reader;
pub mod toml_reader;
pub mod write_options;
mod xlsx_cell_formats;
pub mod xlsx_patch;
pub mod xlsx_pivot;
pub mod xlsx_style;
mod xlsx_table_columns;
pub mod xml_reader;
pub mod xpt_reader;
mod xpt_writer;
pub mod yaml_reader;

use crate::data::{ColumnInfo, DataTable};
use anyhow::Result;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Write through a sibling temp file, then rename it over `path`.
///
/// `File::create` (and every writer built on it) truncates the target before a
/// single byte is written, so a full disk, a pulled USB stick or any mid-write
/// error left a truncated file exactly where the user's data had been. A
/// rename within the same directory is atomic, so the original survives intact
/// until the replacement is complete.
///
/// The closure is handed the temp path and writes there. The temp is removed
/// on failure, and the target's permissions are carried over so replacing a
/// 0600 file does not hand it back at 0644. A link is followed first: the
/// rename would put a plain file where the link was and leave the file behind
/// it as it was.
///
/// A folder that takes no new file beside an existing one (the file is
/// writable, the folder is not) leaves only the old way, writing into the file
/// itself, and so does a name already as long as a name may be.
///
/// Every writer of a whole file goes through here
/// (`tests/round_trip_tests.rs` walks them all). The SQLite / DuckDB writers
/// deliberately do NOT - they edit the existing database in a transaction,
/// which is its own atomicity.
pub fn write_atomically<T>(
    path: &Path,
    write: impl FnOnce(&Path) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    use std::io::ErrorKind;
    let behind_link = path
        .is_symlink()
        .then(|| std::fs::canonicalize(path).ok())
        .flatten();
    let path = behind_link.as_deref().unwrap_or(path);
    let Some(name) = path.file_name() else {
        anyhow::bail!("{} is not a file path", path.display());
    };
    let tmp = {
        let mut s = std::ffi::OsString::from(".");
        s.push(name);
        s.push(format!(".octa-tmp-{}", std::process::id()));
        path.with_file_name(s)
    };
    if path.is_file()
        && let Err(e) = std::fs::File::create(&tmp)
        && matches!(
            e.kind(),
            ErrorKind::PermissionDenied | ErrorKind::InvalidFilename
        )
    {
        let done = write(path);
        emptied::written(done.is_ok().then(|| name.to_string_lossy()).as_deref());
        return done;
    }
    let value = match write(&tmp) {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            emptied::written(None);
            return Err(e);
        }
    };
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        // A file mounted on its own into a container, or one owned by somebody
        // else in a shared folder, cannot be swapped but can be written.
        let copied = matches!(
            e.kind(),
            ErrorKind::ResourceBusy | ErrorKind::PermissionDenied
        ) && std::fs::copy(&tmp, path).is_ok();
        let _ = std::fs::remove_file(&tmp);
        if !copied {
            emptied::written(None);
            return Err(anyhow::anyhow!("replacing {}: {e}", path.display()));
        }
    }
    emptied::written(Some(&name.to_string_lossy()));
    Ok(value)
}

/// How [`write_slices`] writes: the two formats whose writers take rows a
/// batch at a time.
#[derive(Clone)]
pub enum SliceFormat {
    /// CSV or TSV. `delimiter` is the separator the format implies, settled
    /// against `opts` as [`csv_reader::write_delimited_with`] explains.
    Delimited {
        opts: write_options::CsvOptions,
        delimiter: u8,
    },
    Parquet(write_options::ParquetOptions),
}

/// Write `columns` and the rows of every slice to `path`, through a temp and a
/// rename, so a failed or abandoned write leaves the old file as it was. An
/// `Err` from `slices` stops the write with that error. Every CSV, TSV and
/// Parquet save goes through here, a whole table being one slice; the GUI
/// feeds a big table to a worker a slice at a time.
pub fn write_slices<T: std::borrow::Borrow<DataTable>>(
    path: &Path,
    format: &SliceFormat,
    columns: &[ColumnInfo],
    slices: impl IntoIterator<Item = Result<T>>,
) -> Result<()> {
    write_atomically(path, |tmp| match format {
        SliceFormat::Delimited { opts, delimiter } => {
            csv_reader::write_delimited_slices(tmp, columns, slices, opts, *delimiter)
        }
        SliceFormat::Parquet(opts) => {
            let mut writer = parquet_reader::ParquetStreamWriter::create(tmp, columns, opts)?;
            for slice in slices {
                writer.write(slice?.borrow())?;
            }
            writer.finish()
        }
    })
}

/// A changed row is written over the one it was read from. `rows` is how many
/// the file had for it: none when another program removed it meanwhile, and
/// the change would be lost with a success message. `row` counts from 0.
pub(crate) fn refuse_unless_one_row(rows: usize, row: usize) -> anyhow::Result<()> {
    if rows == 1 {
        return Ok(());
    }
    anyhow::bail!(
        "row {} was changed here, but the file has {rows} rows in its place: another program \
         changed the file since it was opened. Nothing was written. Save as another file, or \
         open this one again.",
        row + 1
    )
}

/// Refuse two columns of one name, for a format that finds a value by its
/// column's name: one of the two would be lost. `file` reads as "a JSON".
pub(crate) fn refuse_repeated_names(
    columns: &[crate::data::ColumnInfo],
    file: &str,
) -> anyhow::Result<()> {
    let mut seen = std::collections::HashSet::new();
    match columns.iter().find(|c| !seen.insert(c.name.as_str())) {
        Some(c) => anyhow::bail!("{file} file cannot hold two columns named '{}'", c.name),
        None => Ok(()),
    }
}

/// Whether a format whose numbers are all floats (SPSS, Stata) holds every
/// value of a number or true/false column exactly. Otherwise (text typed into
/// it, the digits of a long number) the column goes out as text, where a number
/// column could only drop or round them.
pub(crate) fn fits_floats(table: &DataTable, col: usize) -> bool {
    use crate::data::CellValue;
    (0..table.row_count()).all(|r| match table.get(r, col) {
        None | Some(CellValue::Null | CellValue::Bool(_) | CellValue::Float(_)) => true,
        Some(CellValue::Int(i)) => crate::data::float_holds(*i),
        Some(_) => false,
    })
}

/// Whether `reader` can write a file with `path`'s ending. False only when the
/// ending is one the reader reads (`extensions()`) but does not write
/// (`write_extensions()`), such as Excel's `.xls`. An ending the reader does not
/// list at all (matched by name, by content, or the Text fallback) is the
/// format's own business.
pub fn writes_ending(reader: &dyn FormatReader, path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return true;
    };
    let has = |list: &[&str]| list.iter().any(|e| e.eq_ignore_ascii_case(ext));
    !has(reader.extensions()) || has(reader.write_extensions())
}

/// Copy an existing file to a timestamped sidecar `<path>.bak-YYYYMMDD-HHMMSS`
/// before it is modified in place. Returns the backup path, or `Ok(None)` when
/// `path` does not exist yet (nothing to back up). Names are made unique with a
/// numeric suffix so two backups within the same second do not collide.
///
/// Callers invoke this only when `AppSettings.backup_before_modify` is on; a
/// failure here must abort the modifying save (do not touch a file we could not
/// back up).
pub fn backup_existing_file(path: &std::path::Path) -> anyhow::Result<Option<std::path::PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    // Only a Lance dataset is written as a folder, and a write to one leaves the
    // version it replaces in that folder: it is its own way back.
    if path.is_dir() {
        return Ok(None);
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = {
        let mut s = path.as_os_str().to_os_string();
        s.push(format!(".bak-{stamp}"));
        std::path::PathBuf::from(s)
    };
    let mut candidate = base.clone();
    let mut n = 1u32;
    while candidate.exists() {
        let mut s = base.as_os_str().to_os_string();
        s.push(format!("-{n}"));
        candidate = std::path::PathBuf::from(s);
        n += 1;
    }
    std::fs::copy(path, &candidate).map_err(|e| {
        anyhow::anyhow!(
            "backing up {} -> {}: {e}",
            path.display(),
            candidate.display()
        )
    })?;
    Ok(Some(candidate))
}

/// Read any supported file, transparently decompressing `.gz` / `.zst` first
/// (bounded by `max_decompressed` bytes; see `compression`). Honours `table`
/// on multi-table sources. This is the shared read path behind the CLI's
/// `read_table` helper and the MCP server's `read_with_registry`; the GUI has
/// its own hook in `load_file` because it keeps the temp file alive for the
/// tab's lifetime.
pub fn read_table_auto(
    path: &Path,
    table: Option<&str>,
    max_decompressed: u64,
) -> anyhow::Result<DataTable> {
    let mut t = read_table_unpacked(path, table, max_decompressed)?;
    partial_reads::note(path, &t);
    // European-formatted numbers (1.234,56) are text to every reader, because
    // Rust's f64 parser only accepts the bare English form. Promote the columns
    // whose convention is unambiguous; ambiguous ones stay text, since there is
    // nobody to ask on a headless surface (the GUI prompts instead).
    // Clock times and durations come first, so `14:30` is never offered to
    // the number pass (or, in the GUI, as a date layout).
    crate::data::times::promote_columns(&mut t);
    crate::data::num_parse::promote_certain_columns(&mut t);
    crate::data::decimal::type_text_columns(&mut t);
    Ok(t)
}

/// [`read_table_auto`] without its type passes: the reader's own table,
/// through one `.gz` / `.zst` layer. Libraries keep a file's types as its
/// reader gives them.
pub fn read_table_unpacked(
    path: &Path,
    table: Option<&str>,
    max_decompressed: u64,
) -> anyhow::Result<DataTable> {
    let table = read_unpacked(path, table, max_decompressed).map_err(damage::explained)?;
    partial_reads::note_damage(path, &table);
    Ok(table)
}

fn read_unpacked(
    path: &Path,
    table: Option<&str>,
    max_decompressed: u64,
) -> anyhow::Result<DataTable> {
    // Each reader says this in its own words, some misleading: Parquet blamed
    // the row groups, DuckDB made an empty database. Say it once, by name.
    if !path.exists() {
        anyhow::bail!("{} does not exist", path.display());
    }
    let registry = FormatRegistry::new();
    // A folder is a Delta, Iceberg or Lance table or a folder of data files,
    // read the way the GUI opens one; any other folder holds no table.
    if path.is_dir() {
        let mut t = match lakehouse_reader::detect(path) {
            Some(lakehouse_reader::LakehouseKind::Lance) => {
                let reader = registry
                    .reader_by_name("Lance")
                    .ok_or_else(|| anyhow::anyhow!("no Lance reader"))?;
                match table {
                    Some(name) => reader.read_table(path, name)?,
                    None => reader.read_file(path)?,
                }
            }
            Some(kind) => {
                let (t, skipped) = lakehouse_reader::read_dir_report(path, kind)?;
                partial_reads::note_left_out(path, skipped);
                t
            }
            None => anyhow::bail!(
                "{} is a folder with no table in it: not a Delta, Iceberg or Lance table, \
                 nor a folder of Parquet, CSV or JSON Lines files",
                path.display()
            ),
        };
        t.source_path = Some(path.to_string_lossy().to_string());
        return Ok(t);
    }
    let mut _tmp = None;
    let read_path = if let Some(codec) = compression::detect_codec(path) {
        let tmp = compression::decompress_to_temp(path, codec, max_decompressed)?;
        let p = tmp.path().to_path_buf();
        _tmp = Some(tmp);
        p
    } else {
        path.to_path_buf()
    };
    let reader = registry
        .reader_for_path(&read_path)
        .ok_or_else(|| anyhow::anyhow!("no reader available for {}", path.display()))?;
    let mut t = match table {
        Some(name) => reader.read_table(&read_path, name)?,
        None => reader.read_file(&read_path)?,
    };
    if let Some(note) = ocr::note(&read_path) {
        partial_reads::note_pages(path, &note);
    }
    // What Excel hides in the sheet read: a whole sheet is noted under its
    // own name, a table found on one under the name asked for.
    let read_as = table
        .map(str::to_string)
        .or_else(|| t.sheet_origin.as_ref().map(|o| o.sheet.clone()));
    if let Some(note) = read_as
        .and_then(|name| excel_reader::layout_in_sheet(&read_path, &name))
        .and_then(|n| n.text())
    {
        partial_reads::note_layout(path, &note);
    }
    if let Some(note) = csv_reader::longer_rows_note(&t) {
        partial_reads::note_layout(path, &note);
    }
    // Point provenance at the file the user named, not the temp.
    t.source_path = Some(path.to_string_lossy().to_string());
    Ok(t)
}

/// Run a reader whose library goes by the places and lengths the file states and
/// panics on a damaged one (seen in `tests/malformed_files_tests.rs`): that must
/// be an error, not a closed window.
pub fn guarded<T>(format: &str, read: impl FnOnce() -> Result<T>) -> Result<T> {
    crate::diagnostics::crash::caught(read)
        .unwrap_or_else(|e| Err(anyhow::anyhow!("the {format} file is damaged ({e})")))
}

/// Initial-load row cap shared by the streaming readers (Parquet, CSV, TSV).
/// Mutable at runtime via `set_initial_load_rows` so `AppSettings` can override
/// the 2 M default without each reader having to know about the settings type.
/// Background row streaming uses the same value as its per-chunk size.
/// Setting to `usize::MAX` effectively disables the cap (Settings -> Performance
/// -> "Unlimited" checkbox, CLI `--rows all`, MCP `unlimited: true`).
static INITIAL_LOAD_ROWS: AtomicUsize = AtomicUsize::new(2_000_000);

thread_local! {
    /// See [`ThreadRowCap`].
    static THREAD_ROW_CAP: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Returns the current first-load row cap. Streaming readers consult this
/// instead of a hardcoded constant.
pub fn initial_load_rows() -> usize {
    let cap = INITIAL_LOAD_ROWS.load(Ordering::Relaxed);
    THREAD_ROW_CAP
        .with(std::cell::Cell::get)
        .map_or(cap, |n| n.min(cap))
}

/// Lowers the cap for reads on this thread only, for as long as it lives: a worker
/// that wants a few rows while the GUI loads a file behind it, which
/// [`InitialLoadRowsGuard`] cannot do, being one number for the whole process.
/// Every database connector reads the cap on the calling thread when `query`
/// starts, then stops reading rows there.
pub struct ThreadRowCap(());

impl ThreadRowCap {
    pub fn new(rows: usize) -> Self {
        THREAD_ROW_CAP.with(|cap| cap.set(Some(rows.max(1))));
        Self(())
    }
}

impl Drop for ThreadRowCap {
    fn drop(&mut self) {
        THREAD_ROW_CAP.with(|cap| cap.set(None));
    }
}

/// Updates the first-load row cap. Called from `OctaApp` after `AppSettings`
/// loads or whenever the user applies a new value in the Settings dialog.
/// Lower-bounded at 1 so a corrupt setting can't disable loads entirely.
pub fn set_initial_load_rows(n: usize) {
    INITIAL_LOAD_ROWS.store(n.max(1), Ordering::Relaxed);
}

/// RAII override for [`INITIAL_LOAD_ROWS`]. Constructing the guard swaps in a
/// new cap; dropping it restores the previous value. Used by the CLI (`--rows`)
/// and MCP (`unlimited: true`) to lift the cap for a single read without
/// permanently mutating process-wide state.
///
/// **Concurrency**: the swap/restore is *not* safe under concurrent reads with
/// different caps. The CLI is single-threaded; the MCP server uses a
/// current-thread tokio runtime, which serialises tool dispatch. As long as
/// the guard is held inside `spawn_blocking` for the duration of a single
/// reader call, no other guarded read can race.
pub struct InitialLoadRowsGuard {
    previous: usize,
}

impl InitialLoadRowsGuard {
    /// Temporarily set the initial-load cap for the lifetime of this guard.
    /// `temporary` is lower-bounded at 1 (matches [`set_initial_load_rows`]).
    pub fn new(temporary: usize) -> Self {
        let previous = INITIAL_LOAD_ROWS.swap(temporary.max(1), Ordering::SeqCst);
        Self { previous }
    }
}

impl Drop for InitialLoadRowsGuard {
    fn drop(&mut self) {
        INITIAL_LOAD_ROWS.store(self.previous, Ordering::SeqCst);
    }
}

/// Schema description of a single table inside a multi-table source (DB file).
///
/// `schema` is `None` for formats with no schema concept (SQLite, GeoPackage,
/// Excel, ODS, HDF5, NetCDF, ...) and `Some(schema_name)` for DuckDB files whose
/// `information_schema.tables` exposes schemas. The default DuckDB schema is
/// `main`; the picker renders `main.*` entries unqualified to match the way
/// SQL itself resolves them.
#[derive(Debug, Clone)]
pub struct TableInfo {
    pub name: String,
    pub schema: Option<String>,
    pub columns: Vec<ColumnInfo>,
    pub row_count: Option<usize>,
}

impl TableInfo {
    /// `schema.name` for non-default schemas, bare `name` otherwise. Used as
    /// both the display label and the identifier handed to
    /// [`FormatReader::read_table`]. Readers that care about schemas split on
    /// the first `.` to recover the pair.
    pub fn qualified_name(&self) -> String {
        match &self.schema {
            Some(s) if s != "main" => format!("{}.{}", s, self.name),
            _ => self.name.clone(),
        }
    }
}

/// Trait that every format reader must implement.
/// To add a new format, create a struct that implements this trait
/// and register it in `FormatRegistry::default()`.
pub trait FormatReader: Send + Sync {
    /// Human-readable name of the format (e.g., "Parquet", "CSV").
    fn name(&self) -> &str;

    /// File extensions this reader handles (lowercase, without dot).
    fn extensions(&self) -> &[&str];

    /// The endings this format can really write. Defaults to every ending it
    /// reads; Excel reads five and writes only `.xlsx`, whatever the name says.
    fn write_extensions(&self) -> &[&str] {
        self.extensions()
    }

    /// Read a file into a DataTable.
    fn read_file(&self, path: &Path) -> Result<DataTable>;

    /// The column list without materialising rows.
    ///
    /// The default body reads the file and takes its columns, so a reader that
    /// does not override this keeps working unchanged. Formats carrying a
    /// schema in a footer or header override it and read only that, which is
    /// what makes a scan over hundreds of files affordable.
    ///
    /// An override must produce exactly what `read_file` would report,
    /// including any columns that reader hides. `tests/read_schema_tests.rs`
    /// pins the two together.
    fn read_schema(&self, path: &Path) -> Result<Vec<ColumnInfo>> {
        Ok(self.read_file(path)?.columns)
    }

    /// Optionally write a DataTable back to a file.
    /// Returns an error by default (read-only format).
    fn write_file(&self, _path: &Path, _table: &DataTable) -> Result<()> {
        anyhow::bail!("Writing is not supported for this format")
    }

    /// Write `table` back to `path`, permitting column-set / type changes when
    /// `allow_schema_changes` is true. The diff-based DB writers (DuckDB /
    /// SQLite) override this to reconcile the on-disk schema first; every other
    /// writer rewrites the whole file, so for them column changes already work
    /// and the default just calls `write_file`.
    fn write_file_schema_aware(
        &self,
        path: &std::path::Path,
        table: &crate::data::DataTable,
        _allow_schema_changes: bool,
        opts: &write_options::WriteOptions,
    ) -> anyhow::Result<()> {
        self.write_file_with_options(path, table, opts)
    }

    /// Whether a save changes the file in place by diffing it against the
    /// table's row identity (`db_meta`), the formats that override
    /// [`write_file_retagged`](Self::write_file_retagged). Such a write needs
    /// the live table, so the GUI never hands it to a background save.
    fn writes_in_place(&self) -> bool {
        false
    }

    /// Write like [`write_file_schema_aware`](Self::write_file_schema_aware),
    /// reporting the row identity the file now holds (parallel to
    /// `table.rows`).
    ///
    /// The diff-based writers assign a fresh id to every row the user added
    /// this session (`db_meta.row_tags[i] == None`). Without those ids back in
    /// `db_meta`, the *next* save still sees `None` and INSERTs the same rows
    /// again - a duplicate that stays invisible until the file is reopened.
    /// `None` means the format keeps no row identity, so there is nothing to
    /// re-tag.
    fn write_file_retagged(
        &self,
        path: &std::path::Path,
        table: &crate::data::DataTable,
        allow_schema_changes: bool,
        opts: &write_options::WriteOptions,
    ) -> anyhow::Result<Option<Vec<Option<i64>>>> {
        self.write_file_schema_aware(path, table, allow_schema_changes, opts)
            .map(|()| None)
    }

    /// Write `table` to `path` honouring `opts`. The default ignores the
    /// options and calls `write_file`, so only the formats with knobs worth
    /// turning (Parquet, CSV) override this and the other thirty readers are
    /// untouched.
    fn write_file_with_options(
        &self,
        path: &std::path::Path,
        table: &crate::data::DataTable,
        _opts: &write_options::WriteOptions,
    ) -> anyhow::Result<()> {
        self.write_file(path, table)
    }

    /// Whether this reader supports writing.
    fn supports_write(&self) -> bool {
        false
    }

    /// Whether a column's time zone survives a write. The rest write the clock
    /// alone, so a save asks what becomes of the zone (`data::zone_save`).
    fn keeps_time_zones(&self) -> bool {
        false
    }

    /// The values of `table` a write would leave empty, as they do not fit the
    /// type of their column. A save asks about them first. Most formats write
    /// such a column as text and lose nothing.
    fn emptied(&self, _table: &crate::data::DataTable) -> Vec<emptied::Emptied> {
        Vec::new()
    }

    /// Whether a date and time is stored as one. The rest store the text the
    /// cell holds, an offset included (`2020-07-01T09:35:48+02:00`); these have
    /// nowhere to put it, so a save settles such columns first
    /// (`data::zone_save::OffsetFix`).
    fn types_dates(&self) -> bool {
        self.keeps_time_zones()
    }

    /// Whether what this format writes is a folder, not a file. Whatever goes on
    /// to treat the written path as one file (a zip, an upload, stdout, a size
    /// limit) refuses such a format.
    fn writes_a_folder(&self) -> bool {
        false
    }

    /// For container formats (DBs) that hold multiple tables, list the
    /// available tables with their schemas. Returns `Ok(None)` when the
    /// format is single-table (the default), so callers can decide whether
    /// to show a picker dialog.
    fn list_tables(&self, _path: &Path) -> Result<Option<Vec<TableInfo>>> {
        Ok(None)
    }

    /// The views of a database file, which [`Self::list_tables`] leaves out:
    /// what goes through every table of a file would run each one's query.
    /// [`Self::read_table`] reads them by name.
    fn list_views(&self, _path: &Path) -> Result<Vec<TableInfo>> {
        Ok(Vec::new())
    }

    /// Read a specific named table from a multi-table source. Default
    /// implementation falls back to `read_file` and ignores the table name.
    fn read_table(&self, path: &Path, _table: &str) -> Result<DataTable> {
        self.read_file(path)
    }

    /// The tables [`Self::list_tables`] lists, as the names
    /// [`Self::read_table`] takes, without columns or row counts. A reader
    /// whose listing reads every table to its end (Excel counts each sheet's
    /// rows) overrides this for callers that need only the names.
    fn table_names(&self, path: &Path) -> Result<Option<Vec<String>>> {
        Ok(self
            .list_tables(path)?
            .map(|tables| tables.iter().map(TableInfo::qualified_name).collect()))
    }

    /// Read several named tables, one result each, in order. The default
    /// opens the source once per table; a reader whose open is itself costly
    /// (Excel reads the text all sheets share) overrides it to open once.
    fn read_tables(&self, path: &Path, names: &[String]) -> Vec<Result<DataTable>> {
        names
            .iter()
            .map(|name| self.read_table(path, name))
            .collect()
    }

    /// Whether a multi-table source should open *all* its tables at once
    /// (each in its own tab) rather than prompting the user to pick a single
    /// one. Excel workbooks set this so every sheet opens; DB readers keep the
    /// default `false` (single-select picker). The app still caps the
    /// auto-open count and shows a multi-select picker above that cap.
    fn opens_all_tables(&self) -> bool {
        false
    }
}

/// Bare filenames (no useful extension) that should open as text. Matched on
/// the part before the first `.` (case-insensitive), so `Dockerfile`,
/// `Dockerfile.dev`, `Containerfile`, and `Containerfile.prod` all match.
pub fn filename_reader_name(file_name: &str) -> Option<&'static str> {
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or(&lower);
    match stem {
        "dockerfile" | "containerfile" => Some("Text"),
        "syslog" | "messages" | "access_log" | "error_log" => Some(log::LOG_READER),
        _ if lower.contains(".log.") => Some(log::LOG_READER),
        _ => None,
    }
}

/// Registry of all available format readers.
/// New formats are added here.
pub struct FormatRegistry {
    readers: Vec<Box<dyn FormatReader>>,
}

/// The order of the save picker and of every format list in Octa: reader
/// name, then the stem of its i18n keys under `[fmtname]` (`<stem>` is the
/// name, `<stem>_hint` the one sentence). Everyday formats first, then data
/// tools, databases, statistics programs, text and documents, dBASE last.
/// The OS picker has no headings, so the order carries the groups. A reader
/// that writes and is missing here fails
/// `every_writable_format_has_a_name_and_an_explanation`.
pub const SAVE_ORDER: &[(&str, &str)] = &[
    ("Excel", "excel"),
    ("CSV", "csv"),
    ("ODS", "ods"),
    ("TSV", "tsv"),
    ("JSON", "json"),
    ("Parquet", "parquet"),
    ("Arrow IPC", "arrow"),
    ("Avro", "avro"),
    ("ORC", "orc"),
    ("Lance", "lance"),
    ("JSON Lines", "jsonl"),
    ("SQLite", "sqlite"),
    ("DuckDB", "duckdb"),
    ("GeoPackage", "gpkg"),
    ("SPSS", "spss"),
    ("Stata", "stata"),
    ("SAS transport", "xpt"),
    ("Text", "text"),
    ("Markdown", "markdown"),
    ("XML", "xml"),
    ("YAML", "yaml"),
    ("TOML", "toml"),
    ("Fixed-Width", "fwf"),
    ("Jupyter Notebook", "notebook"),
    ("DBF", "dbf"),
];

/// One entry of a format list: which reader, its i18n stem, the endings it
/// writes (the first is the one a choice saves with).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveChoice {
    pub reader: &'static str,
    pub stem: &'static str,
    pub exts: Vec<String>,
}

impl SaveChoice {
    /// `Excel workbook (.xlsx)`, in the UI language.
    pub fn label(&self) -> String {
        label_with(
            &crate::i18n::t(&format!("fmtname.{}", self.stem)),
            &self.exts,
        )
    }

    /// The one sentence shown on hover.
    pub fn hint(&self) -> String {
        crate::i18n::t(&format!("fmtname.{}_hint", self.stem))
    }

    /// The ending a save with this choice gets.
    pub fn ext(&self) -> &str {
        &self.exts[0]
    }
}

/// `Name (.a, .b, .c, ...)`: at most three endings, so the Text entry's
/// sixty do not run off the OS picker. The filter itself carries them all.
pub fn label_with(name: &str, exts: &[String]) -> String {
    let mut shown: Vec<String> = exts.iter().take(3).map(|e| format!(".{e}")).collect();
    if exts.len() > 3 {
        shown.push("...".to_string());
    }
    format!("{name} ({})", shown.join(", "))
}

impl FormatRegistry {
    /// Create a registry with all built-in readers.
    pub fn new() -> Self {
        let mut registry = Self {
            readers: Vec::new(),
        };
        // Register built-in formats
        registry.register(Box::new(parquet_reader::ParquetReader));
        registry.register(Box::new(csv_reader::CsvReader));
        registry.register(Box::new(csv_reader::TsvReader));
        registry.register(Box::new(json_reader::JsonReader));
        registry.register(Box::new(json_reader::JsonlReader));
        registry.register(Box::new(excel_reader::ExcelReader));
        registry.register(Box::new(ods_reader::OdsReader));
        registry.register(Box::new(avro_reader::AvroReader));
        registry.register(Box::new(arrow_ipc_reader::ArrowIpcReader));
        registry.register(Box::new(xml_reader::XmlFormatReader));
        registry.register(Box::new(toml_reader::TomlReader));
        registry.register(Box::new(yaml_reader::YamlReader));
        registry.register(Box::new(jupyter_reader::JupyterReader));
        registry.register(Box::new(orc_reader::OrcReader));
        registry.register(Box::new(pdf_reader::PdfReader));
        registry.register(Box::new(image_reader::ImageReader));
        registry.register(Box::new(hdf5_reader::Hdf5Reader));
        registry.register(Box::new(mat_reader::MatReader));
        registry.register(Box::new(markdown_reader::MarkdownReader));
        registry.register(Box::new(html_reader::HtmlReader));
        registry.register(Box::new(docx_reader::DocxReader));
        registry.register(Box::new(odt_reader::OdtReader));
        registry.register(Box::new(epub_reader::EpubReader));
        registry.register(Box::new(geojson_reader::GeoJsonReader));
        registry.register(Box::new(gpx_reader::GpxReader));
        registry.register(Box::new(kml_reader::KmlReader));
        registry.register(Box::new(archive_reader::ArchiveReader));
        registry.register(Box::new(sqlite_reader::SqliteReader));
        registry.register(Box::new(gpkg_reader::GeoPackageReader));
        registry.register(Box::new(duckdb_reader::DuckDbReader));
        registry.register(Box::new(lance_reader::LanceReader));
        registry.register(Box::new(access_reader::AccessReader));
        registry.register(Box::new(qvd_reader::QvdReader));
        registry.register(Box::new(sas_reader::SasFormatReader));
        registry.register(Box::new(xpt_reader::XptReader));
        registry.register(Box::new(spss_reader::SpssReader));
        registry.register(Box::new(stata_reader::StataReader));
        registry.register(Box::new(dbf_reader::DbfReader));
        registry.register(Box::new(rds_reader::RdsReader));
        registry.register(Box::new(netcdf_reader::NetCdfReader));
        registry.register(Box::new(fwf_reader::FwfReader));
        registry.register(Box::new(numpy_reader::NumpyReader));
        registry.register(Box::new(msgpack_reader::MsgpackReader));
        registry.register(Box::new(bson_reader::BsonReader));
        registry.register(Box::new(shapefile_reader::ShapefileReader));
        registry.register(Box::new(mail::ics_reader::IcsReader));
        registry.register(Box::new(mail::vcf_reader::VcfReader));
        registry.register(Box::new(mail::eml_reader::EmlReader));
        registry.register(Box::new(mail::mbox_reader::MboxReader));
        registry.register(Box::new(mail::msg_reader::MsgReader));
        registry.register(Box::new(mail::pst_reader::PstReader));
        registry.register(Box::new(mail::olm_reader::OlmReader));
        // Reached by name only (`extensions()` is empty): a `.sql` file
        // still opens as text unless the user asks for the dump reader.
        registry.register(Box::new(sql_dump_reader::SqlDumpReader));
        // Reached through `einvoice::is_invoice_xml` (an `.xml` whose root is
        // an invoice), so the XML reader never flattens or rewrites one.
        registry.register(Box::new(einvoice::EInvoiceReader));
        registry.register(Box::new(log::LogReader { forced: true }));
        registry.register(Box::new(log::LogReader { forced: false }));
        registry.register(Box::new(text_reader::TextReader));
        registry
    }

    /// Register a new format reader.
    pub fn register(&mut self, reader: Box<dyn FormatReader>) {
        self.readers.push(reader);
    }

    /// Find a reader that can handle the given file path based on extension.
    /// Falls back to the Text reader for unknown extensions.
    pub fn reader_for_path(&self, path: &Path) -> Option<&dyn FormatReader> {
        self.known_reader_for_path(path)
            .or_else(|| self.reader_by_name("Text"))
    }

    /// [`Self::known_reader_for_path`] through one `.gz` / `.zst` layer, as
    /// [`read_table_auto`] reads: `orders.csv.gz` is a CSV.
    pub fn known_reader_unpacked(&self, path: &Path) -> Option<&dyn FormatReader> {
        match compression::detect_codec(path).and_then(|_| compression::inner_file_name(path)) {
            Some(inner) => self.known_reader_for_path(Path::new(&inner)),
            None => self.known_reader_for_path(path),
        }
    }

    /// [`Self::reader_for_path`] without the Text fallback: `None` for a file
    /// nothing recognises by extension, name or content (a `.part` download,
    /// a lock file), so a folder listing does not turn it into a table.
    pub fn known_reader_for_path(&self, path: &Path) -> Option<&dyn FormatReader> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase());
        // An e-invoice is XML, and the XML reader would flatten it and write
        // generic XML over it on Save: its root element decides first.
        if ext.as_deref() == Some("xml") && einvoice::is_invoice_xml(path) {
            return self.reader_by_name(einvoice::READER);
        }
        if let Some(ref ext) = ext
            && let Some(reader) = self
                .readers
                .iter()
                .find(|r| r.extensions().contains(&ext.as_str()))
        {
            return Some(reader.as_ref());
        }
        // Filename match (extension-less conventions like `Dockerfile`). Runs
        // only after an extension match fails, so `Dockerfile.json` still opens
        // as JSON.
        if let Some(file_name) = path.file_name().and_then(|n| n.to_str())
            && let Some(name) = filename_reader_name(file_name)
            && let Some(reader) = self.reader_by_name(name)
        {
            return Some(reader);
        }
        // No extension match (missing or unknown extension): try to identify
        // the file by content before falling back to plain text. This catches
        // extension-less files and lets a real format (Parquet, SQLite, ...)
        // open through its proper reader.
        sniff::sniff_format(path).and_then(|name| self.reader_by_name(name))
    }

    /// Find a registered reader by its [`FormatReader::name`]. Used to map a
    /// content-sniff result back to a concrete reader.
    pub fn reader_by_name(&self, name: &str) -> Option<&dyn FormatReader> {
        self.readers
            .iter()
            .find(|r| r.name() == name)
            .map(|r| r.as_ref())
    }

    /// Get format filter labels and their extensions for file dialogs.
    /// Labels name the format, then up to three endings. Readers with no
    /// extensions are reached by name only (the SQL dump reader), so they
    /// contribute no filter: an empty label would show up in the file dialog
    /// as a nameless entry that matches nothing.
    pub fn format_descriptions(&self) -> Vec<(String, Vec<String>)> {
        self.readers
            .iter()
            .filter(|r| !r.extensions().is_empty())
            .map(|r| {
                let exts: Vec<String> = r.extensions().iter().map(|e| e.to_string()).collect();
                let name = SAVE_ORDER
                    .iter()
                    .find(|(n, _)| *n == r.name())
                    .map(|(_, stem)| crate::i18n::t(&format!("fmtname.{stem}")))
                    .unwrap_or_else(|| r.name().to_string());
                (label_with(&name, &exts), exts)
            })
            .collect()
    }

    /// The writable formats in [`SAVE_ORDER`], each with the endings it writes.
    pub fn save_choices(&self) -> Vec<SaveChoice> {
        SAVE_ORDER
            .iter()
            .filter_map(|&(name, stem)| {
                let r = self.readers.iter().find(|r| r.name() == name)?;
                let exts = r.write_extensions();
                (r.supports_write() && !exts.is_empty()).then(|| SaveChoice {
                    reader: name,
                    stem,
                    exts: exts.iter().map(|e| e.to_string()).collect(),
                })
            })
            .collect()
    }

    /// Build a combined filter string with all supported extensions.
    pub fn all_extensions(&self) -> Vec<String> {
        self.readers
            .iter()
            .flat_map(|r| r.extensions().iter().map(|e| e.to_string()))
            .collect()
    }
}

impl Default for FormatRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "mod_backup_tests.rs"]
mod backup_tests;

#[cfg(test)]
#[path = "mod_filename_reader_tests.rs"]
mod filename_reader_tests;

#[cfg(test)]
#[path = "mod_writes_ending_tests.rs"]
mod writes_ending_tests;
