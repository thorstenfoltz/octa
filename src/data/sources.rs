//! Where a run goes, what it will touch, and the loop that visits it.
//!
//! The person ticks places (databases, catalogs and schemas, cloud folders,
//! folders on this computer). The plan, built from listings only, says what
//! a run will touch and how the services there bill; its summary is what
//! every surface shows before it asks "Start?".
//! [`each_schema`] then visits every planned schema on a connection of its
//! own per database (never the sidebar's shared one), with a cancel checked
//! between schemas and the engine's own cancel for the statement in flight,
//! and gives an outcome per place. A failure never stops the run.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::data::DataTable;
use crate::data::folder_compare::FileEntry;
use crate::data::folder_compare::scan::{FolderSource, Root, cloud_prefix, list};
use crate::db::{Charge, DbConnection, DbConnector, DbEngine};
use crate::formats::damage;
use crate::i18n::t;
use crate::ui::settings::AppSettings;
use crate::ui::status_bar::{format_number, human_size};

/// One ticked part of a saved connection. Empty `schemas`: every schema the
/// connection (or the catalog) lists.
#[derive(Debug, Clone, PartialEq)]
pub struct DbPick {
    pub conn: DbConnection,
    pub catalog: Option<String>,
    pub schemas: Vec<String>,
}

/// What a run does at each place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// The Database overview: catalogue metadata only.
    Overview,
    /// Search across sources: the search text in every table and file.
    Search,
    /// The personal data map: the first rows of every table and file.
    PiiMap,
}

impl Work {
    /// The statements a schema's run sends, for a dry run. A search and the
    /// map read whole tables as far as a billing service is concerned: a
    /// `WHERE` over every column and a `LIMIT` both still scan every column.
    fn statements(
        self,
        engine: DbEngine,
        catalog: Option<&str>,
        schema: &str,
        tables: &[String],
    ) -> Vec<String> {
        match self {
            Work::Overview => {
                let mut v = crate::db::overview::facts_sql(engine, catalog, schema);
                v.extend(crate::db::relationships::schema_columns_sql(
                    engine,
                    catalog,
                    &[schema.to_string()],
                    None,
                ));
                v
            }
            Work::Search | Work::PiiMap => tables
                .iter()
                .map(|t| crate::db::select_sample_sql(engine, catalog, schema, t, usize::MAX))
                .collect(),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Work::Overview => "database_overview",
            Work::Search => "search_sources",
            Work::PiiMap => "personal_data_map",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedSchema {
    pub catalog: Option<String>,
    pub schema: String,
    /// How many tables the listing found, or why it failed.
    pub tables: Result<usize, String>,
    /// The table names the listing found (empty when it failed).
    pub listed: Vec<String>,
    /// What the engine's dry run says the run will bill (BigQuery only).
    pub billed_bytes: Option<u64>,
}

impl PlannedSchema {
    /// `catalog.schema`, or the schema alone.
    pub fn location(&self) -> String {
        match &self.catalog {
            Some(c) => format!("{c}.{}", self.schema),
            None => self.schema.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedDb {
    pub conn: DbConnection,
    pub schemas: Vec<PlannedSchema>,
    /// The connection could not be reached, or a catalog not listed: the
    /// first reason. The run reports it; what could not be listed is left out.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunPlan {
    pub work: Work,
    pub databases: Vec<PlannedDb>,
    /// Local and cloud folders, in the order they were picked.
    pub folders: Vec<PlannedFolder>,
    /// Rows the run reads of each table and file: the Settings row limit for
    /// a search that cannot search on a server, the sample for the personal
    /// data map. `None`: every row, or the overview, which reads no rows.
    pub rows: Option<usize>,
}

impl RunPlan {
    pub fn schema_count(&self) -> usize {
        self.databases.iter().map(|d| d.schemas.len()).sum()
    }

    pub fn table_count(&self) -> usize {
        self.databases.iter().map(table_count).sum()
    }

    /// Schemas and files: the steps a run's progress counts.
    pub fn place_count(&self) -> usize {
        self.schema_count() + self.file_count()
    }

    pub fn file_count(&self) -> usize {
        self.folders.iter().map(|f| f.files.len()).sum()
    }
}

fn table_count(db: &PlannedDb) -> usize {
    db.schemas
        .iter()
        .filter_map(|s| s.tables.as_ref().ok())
        .sum()
}

/// The dry-run bytes of every schema of `db`, when every one has a figure.
fn billed_bytes(db: &PlannedDb) -> Option<u64> {
    db.schemas.iter().map(|s| s.billed_bytes).sum()
}

fn check(cancel: &AtomicBool) -> anyhow::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!(t("run.stopped"));
    }
    Ok(())
}

/// What a run of `work` over `picks` will touch: one connection per saved
/// connection, the schemas named (or every schema listed), each schema's
/// table count from its listing, and on BigQuery the bytes its dry run says
/// the statements would bill. Reads no table data. A connection that cannot
/// be reached is planned with its reason, not refused: the summary says so.
pub fn plan_databases(
    work: Work,
    picks: &[DbPick],
    connect: &dyn Fn(&DbConnection) -> anyhow::Result<Box<dyn DbConnector>>,
    cancel: &AtomicBool,
) -> anyhow::Result<RunPlan> {
    let mut groups: Vec<(&DbConnection, Vec<&DbPick>)> = Vec::new();
    for p in picks {
        match groups.iter_mut().find(|(c, _)| c.id == p.conn.id) {
            Some((_, v)) => v.push(p),
            None => groups.push((&p.conn, vec![p])),
        }
    }
    let mut databases = Vec::new();
    for (conn, picks) in groups {
        check(cancel)?;
        let mut db = PlannedDb {
            conn: conn.clone(),
            schemas: Vec::new(),
            error: None,
        };
        let mut c = match connect(conn) {
            Ok(c) => c,
            Err(e) => {
                db.error = Some(format!("{e:#}"));
                databases.push(db);
                continue;
            }
        };
        for p in picks {
            let catalog = p.catalog.as_deref();
            let names = if p.schemas.is_empty() {
                match c.list_schemas(catalog) {
                    Ok(s) => s,
                    Err(e) => {
                        db.error.get_or_insert_with(|| format!("{e:#}"));
                        continue;
                    }
                }
            } else {
                p.schemas.clone()
            };
            for schema in names {
                check(cancel)?;
                if db
                    .schemas
                    .iter()
                    .any(|s| s.catalog == p.catalog && s.schema == schema)
                {
                    continue;
                }
                let listing = c.list_tables(catalog, &schema);
                let listed = listing.as_ref().map(|t| t.clone()).unwrap_or_default();
                let tables = listing.map(|t| t.len()).map_err(|e| format!("{e:#}"));
                let billed_bytes = (conn.engine == DbEngine::BigQuery)
                    .then(|| {
                        work.statements(conn.engine, catalog, &schema, &listed)
                            .iter()
                            .map(|sql| c.dry_run_bytes(sql))
                            .sum::<anyhow::Result<u64>>()
                            .ok()
                    })
                    .flatten();
                db.schemas.push(PlannedSchema {
                    catalog: p.catalog.clone(),
                    schema,
                    tables,
                    listed,
                    billed_bytes,
                });
            }
        }
        databases.push(db);
    }
    Ok(RunPlan {
        work,
        databases,
        folders: Vec::new(),
        rows: None,
    })
}

/// Plan a run over databases and folders: [`plan_databases`], then
/// [`plan_folders`], with `rows` read per table.
pub fn plan_places(
    work: Work,
    rows: Option<usize>,
    dbs: &[DbPick],
    folders: &[FolderPick],
    reach: &Reach,
    cancel: &AtomicBool,
) -> anyhow::Result<RunPlan> {
    let mut plan = plan_databases(work, dbs, reach.connect, cancel)?;
    plan.rows = rows;
    plan.folders = plan_folders(folders, reach, cancel)?;
    Ok(plan)
}

/// The lines shown before a run: what it touches, every connection and
/// folder with its counts, what could not be reached, listed or opened, and
/// how each billed service charges.
pub fn summary_lines(plan: &RunPlan) -> Vec<String> {
    let reachable = plan
        .databases
        .iter()
        .filter(|d| !d.schemas.is_empty())
        .count();
    let head = match plan.work {
        Work::Overview => t("run.summary_overview"),
        Work::Search => t("source_search.summary"),
        Work::PiiMap if plan.rows.is_none() => t("pii_map.summary_all"),
        Work::PiiMap => t("pii_map.summary"),
    };
    let mut lines = vec![
        head.replace("{schemas}", &format_number(plan.schema_count()))
            .replace("{tables}", &format_number(plan.table_count()))
            .replace("{connections}", &format_number(reachable))
            .replace("{files}", &format_number(plan.file_count()))
            .replace("{folders}", &format_number(plan.folders.len()))
            .replace("{rows}", &plan.rows.map(format_number).unwrap_or_default()),
    ];
    for db in &plan.databases {
        let name = db.conn.name.as_str();
        if let Some(e) = &db.error {
            lines.push(
                t("run.unreachable")
                    .replace("{name}", name)
                    .replace("{error}", e),
            );
        }
        if db.schemas.is_empty() {
            continue;
        }
        lines.push(
            t("run.conn_line")
                .replace("{name}", name)
                .replace("{engine}", db.conn.engine.label())
                .replace("{schemas}", &format_number(db.schemas.len()))
                .replace("{tables}", &format_number(table_count(db))),
        );
        for s in &db.schemas {
            if let Err(e) = &s.tables {
                lines.push(
                    t("run.schema_unlisted")
                        .replace("{name}", name)
                        .replace("{schema}", &s.location())
                        .replace("{error}", e),
                );
            }
        }
        if plan.work == Work::Search && !db.conn.engine.pushes_down() {
            lines.push(t("source_search.local_engine").replace("{name}", name));
        }
        let billing = match db.conn.engine.charge() {
            None => continue,
            Some(Charge::BytesScanned) => match billed_bytes(db) {
                Some(b) => t("run.billed_bytes").replace("{bytes}", &human_size(b)),
                None => t("run.billed_bytes_unknown"),
            },
            Some(Charge::ComputeTime) => t("run.billed_time"),
            Some(Charge::PerRequest) => t("run.billed_requests"),
        };
        lines.push(billing.replace("{name}", name));
    }
    for f in &plan.folders {
        let label = f.pick.label.as_str();
        if let Some(e) = &f.error {
            lines.push(
                t("run.folder_failed")
                    .replace("{label}", label)
                    .replace("{error}", e),
            );
            continue;
        }
        let line = match f.pick.root {
            Root::Local(_) => t("run.folder_line"),
            Root::Saved { .. } | Root::Url(_) => t("run.folder_line_cloud"),
        };
        lines.push(
            line.replace("{label}", label)
                .replace("{files}", &format_number(f.files.len()))
                .replace("{bytes}", &human_size(f.bytes())),
        );
        if f.truncated {
            lines.push(t("run.folder_cut").replace("{label}", label));
        }
        if f.left_out > 0 {
            lines.push(
                t("run.folder_left_out")
                    .replace("{label}", label)
                    .replace("{files}", &format_number(f.left_out)),
            );
        }
        if !f.too_big.is_empty() {
            lines.push(
                t("run.folder_too_big")
                    .replace("{label}", label)
                    .replace("{files}", &format_number(f.too_big.len())),
            );
        }
    }
    lines
}

/// The plan for MCP: what the run would touch, in English keys.
pub fn summary_json(plan: &RunPlan) -> Value {
    let connections: Vec<Value> = plan
        .databases
        .iter()
        .map(|db| {
            json!({
                "connection": db.conn.name,
                "engine": db.conn.engine.label(),
                "billing": db.conn.engine.charge().map(|c| match c {
                    Charge::BytesScanned => "bytes_scanned",
                    Charge::ComputeTime => "compute_time",
                    Charge::PerRequest => "per_request",
                }),
                "billed_bytes": billed_bytes(db),
                "error": db.error,
                "schemas": db.schemas.iter().map(|s| json!({
                    "catalog": s.catalog,
                    "schema": s.schema,
                    "tables": s.tables.as_ref().ok(),
                    "error": s.tables.as_ref().err(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "work": plan.work.key(),
        "schemas": plan.schema_count(),
        "tables": plan.table_count(),
        "connections": connections,
        "rows_per_table": plan.rows,
        "folders": plan.folders.iter().map(|f| json!({
            "folder": f.pick.label,
            "files": f.files.len(),
            "bytes": f.bytes(),
            "too_big": f.too_big.iter().map(|e| &e.rel_path).collect::<Vec<_>>(),
            "left_out": f.left_out,
            "truncated": f.truncated,
            "error": f.error,
        })).collect::<Vec<_>>(),
    })
}

/// What happened at one place.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Done,
    /// Read, with something missing: the note says what.
    Partly(String),
    Failed(String),
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub connection: String,
    /// `catalog.schema`, the schema alone, or empty for the whole connection.
    pub location: String,
    pub status: Status,
}

impl Outcome {
    /// What to tell the person about this place, or `None` when it was read
    /// in full.
    pub fn line(&self) -> Option<String> {
        let place = if self.location.is_empty() {
            self.connection.clone()
        } else {
            format!("{} {}", self.connection, self.location)
        };
        let (key, field, text) = match &self.status {
            Status::Done => return None,
            Status::Partly(n) => ("run.partly", "{note}", n),
            Status::Failed(e) => ("run.failed", "{error}", e),
            Status::Skipped(r) => ("run.skipped", "{reason}", r),
        };
        Some(t(key).replace("{place}", &place).replace(field, text))
    }
}

/// The engine's cancel for the statement in flight, set while a connection
/// is open. Stop calls it from the window's thread.
pub type CancelSlot = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// The stop reason of a run the person can stop with `cancel`.
pub fn stop_on(cancel: &AtomicBool) -> impl Fn() -> Option<String> + '_ {
    move || cancel.load(Ordering::Relaxed).then(|| t("run.stopped"))
}

/// How a run reports and is stopped: progress (done, total, place), the
/// reason to stop if there is one, and the engine's own cancel for the
/// statement in flight.
pub struct Watch<'a> {
    pub progress: &'a dyn Fn(usize, usize, &str),
    pub stop: &'a dyn Fn() -> Option<String>,
    pub slot: &'a CancelSlot,
}

/// What a search looks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Find {
    pub text: String,
    pub mode: crate::data::SearchMode,
}

/// What a run does with one schema; `Ok(Some(note))` = read with something
/// missing.
pub type SchemaWork<'a> = dyn FnMut(&mut dyn DbConnector, &PlannedDb, &PlannedSchema) -> anyhow::Result<Option<String>>
    + 'a;

/// Visit every planned schema: one connection per database, `work` per
/// schema, `progress` with (done, total, place) before each schema and once
/// at the end with an empty place. Once `stop` gives a reason, every schema
/// not started is skipped with it.
pub fn each_schema(
    plan: &RunPlan,
    connect: &dyn Fn(&DbConnection) -> anyhow::Result<Box<dyn DbConnector>>,
    progress: &dyn Fn(usize, usize, &str),
    stop: &dyn Fn() -> Option<String>,
    slot: &CancelSlot,
    work: &mut SchemaWork<'_>,
) -> Vec<Outcome> {
    let total = plan.schema_count();
    let mut done = 0;
    let mut out = Vec::new();
    for db in &plan.databases {
        let name = db.conn.name.clone();
        let outcome = |s: &PlannedSchema, status| Outcome {
            connection: name.clone(),
            location: s.location(),
            status,
        };
        if let Some(e) = &db.error {
            out.push(Outcome {
                connection: name.clone(),
                location: String::new(),
                status: Status::Failed(e.clone()),
            });
        }
        if db.schemas.is_empty() {
            continue;
        }
        if let Some(r) = stop() {
            out.extend(
                db.schemas
                    .iter()
                    .map(|s| outcome(s, Status::Skipped(r.clone()))),
            );
            continue;
        }
        let mut c = match connect(&db.conn) {
            Ok(c) => c,
            Err(e) => {
                let e = format!("{e:#}");
                done += db.schemas.len();
                out.extend(
                    db.schemas
                        .iter()
                        .map(|s| outcome(s, Status::Failed(e.clone()))),
                );
                continue;
            }
        };
        *slot.lock().unwrap_or_else(|p| p.into_inner()) = c.cancel_handle();
        for s in &db.schemas {
            if let Some(r) = stop() {
                out.push(outcome(s, Status::Skipped(r)));
                continue;
            }
            progress(done, total, &format!("{name} {}", s.location()));
            let status = match work(c.as_mut(), db, s) {
                Ok(None) => Status::Done,
                Ok(Some(note)) => Status::Partly(note),
                Err(e) => match stop() {
                    Some(r) => Status::Skipped(r),
                    None => Status::Failed(format!("{e:#}")),
                },
            };
            done += 1;
            out.push(outcome(s, status));
        }
        *slot.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
    progress(done, total, "");
    out
}

/// One folder a run may read.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderPick {
    pub root: Root,
    /// How summaries and results name the folder.
    pub label: String,
    pub subfolders: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedFolder {
    pub pick: FolderPick,
    /// The files to read: Octa opens them and they are within the size limit.
    pub files: Vec<FileEntry>,
    /// Files over the size limit, skipped by name.
    pub too_big: Vec<FileEntry>,
    /// Files Octa cannot open, left out.
    pub left_out: usize,
    /// The listing stopped at the limit.
    pub truncated: bool,
    /// The folder could not be opened or listed.
    pub error: Option<String>,
}

impl PlannedFolder {
    /// Bytes of the files to read: what a cloud folder downloads.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// Folder limits, from Settings on every surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FileLimits {
    /// Files listed per folder (Compare folders' limit).
    pub list_cap: usize,
    /// Bigger files are skipped before they are read or downloaded; 0 = no
    /// limit (multi-search's file size limit).
    pub max_file_bytes: u64,
    pub max_decompressed: u64,
}

impl FileLimits {
    pub fn from_settings(s: &AppSettings) -> Self {
        Self {
            list_cap: s.folder_compare_cap(),
            max_file_bytes: s.grep_max_file_bytes(),
            max_decompressed: s.max_decompressed(),
        }
    }
}

/// What a run needs from its surface: how it reaches a database and a
/// folder, the file names Octa opens, and the folder limits.
pub struct Reach<'a> {
    pub connect: &'a dyn Fn(&DbConnection) -> anyhow::Result<Box<dyn DbConnector>>,
    pub open: &'a dyn Fn(&Root) -> anyhow::Result<FolderSource>,
    pub known: Vec<String>,
    pub limits: FileLimits,
}

/// Every extension a reader claims, plus the ones Settings opens as text.
pub fn known_extensions(settings: &AppSettings) -> Vec<String> {
    let mut known = crate::formats::FormatRegistry::new().all_extensions();
    known.extend(settings.text_mode_extensions.iter().cloned());
    known
}

/// Whether Octa opens `rel` as a table or text: its extension, looking
/// through one `.gz` or `.zst` layer, is one of `known`.
pub fn readable(rel: &str, known: &[String]) -> bool {
    let path = Path::new(rel);
    let inner = crate::formats::compression::detect_codec(path)
        .and_then(|_| crate::formats::compression::inner_file_name(path));
    Path::new(inner.as_deref().unwrap_or(rel))
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| known.iter().any(|k| k.eq_ignore_ascii_case(ext)))
}

/// List every folder: the files Octa opens within the size limit are to be
/// read. Hidden files and folders (a leading `.`) are passed over, as a
/// file manager does. A folder that cannot be listed is planned with its
/// reason.
pub fn plan_folders(
    picks: &[FolderPick],
    reach: &Reach,
    cancel: &AtomicBool,
) -> anyhow::Result<Vec<PlannedFolder>> {
    let mut out = Vec::new();
    for pick in picks {
        check(cancel)?;
        let mut folder = PlannedFolder {
            pick: pick.clone(),
            files: Vec::new(),
            too_big: Vec::new(),
            left_out: 0,
            truncated: false,
            error: None,
        };
        match (reach.open)(&pick.root)
            .and_then(|src| list(&src, pick.subfolders, reach.limits.list_cap, cancel))
        {
            Err(e) => {
                check(cancel)?;
                folder.error = Some(format!("{e:#}"));
            }
            Ok((entries, truncated)) => {
                folder.truncated = truncated;
                for e in entries {
                    if e.rel_path.split('/').any(|part| part.starts_with('.')) {
                        continue;
                    }
                    if !readable(&e.rel_path, &reach.known) {
                        folder.left_out += 1;
                    } else if reach.limits.max_file_bytes > 0
                        && e.size > reach.limits.max_file_bytes
                    {
                        folder.too_big.push(e);
                    } else {
                        folder.files.push(e);
                    }
                }
            }
        }
        out.push(folder);
    }
    Ok(out)
}

/// Every table of the file at `path`: one `(None, table)` for a file holding
/// one, `(Some(name), table)` per table otherwise. A compressed file is read
/// as one table (its inner tables are not listed).
pub fn tables_in(
    path: &Path,
    max_decompressed: u64,
) -> anyhow::Result<Vec<(Option<String>, DataTable)>> {
    let names = if crate::formats::compression::detect_codec(path).is_some() {
        None
    } else {
        crate::formats::FormatRegistry::new()
            .reader_for_path(path)
            .map(|r| r.table_names(path))
            .transpose()?
            .flatten()
    };
    match names {
        Some(names) if names.len() > 1 => names
            .into_iter()
            .map(|n| {
                let t = crate::formats::read_table_auto(path, Some(&n), max_decompressed)?;
                Ok((Some(n), t))
            })
            .collect(),
        _ => Ok(vec![(
            None,
            crate::formats::read_table_auto(path, None, max_decompressed)?,
        )]),
    }
}

/// One file of a planned folder, as the run's work sees it.
pub struct FileRef<'a> {
    pub folder: &'a PlannedFolder,
    pub entry: &'a FileEntry,
}

impl FileRef<'_> {
    /// `folder label/path inside it`.
    pub fn label(&self) -> String {
        format!(
            "{}/{}",
            self.folder.pick.label.trim_end_matches('/'),
            self.entry.rel_path
        )
    }

    /// The file on this computer, for a local folder.
    pub fn local_path(&self) -> Option<PathBuf> {
        match &self.folder.pick.root {
            Root::Local(p) => Some(p.join(&self.entry.rel_path)),
            _ => None,
        }
    }

    /// (connection id, key as the sidebar names it), for a folder of a saved
    /// cloud connection.
    pub fn cloud_key(&self) -> Option<(String, String)> {
        match &self.folder.pick.root {
            Root::Saved { conn_id, key } => Some((
                conn_id.clone(),
                format!("{}{}", cloud_prefix(key), self.entry.rel_path),
            )),
            _ => None,
        }
    }
}

/// Read one file of `src` with at most `rows` rows per table: in place on
/// this computer, through a temporary download from the cloud.
fn read_file(
    src: &FolderSource,
    e: &FileEntry,
    rows: Option<usize>,
    max_decompressed: u64,
) -> anyhow::Result<Vec<(Option<String>, DataTable)>> {
    let _cap = rows.map(crate::formats::ThreadRowCap::new);
    match src {
        FolderSource::Local(root) => tables_in(&root.join(&e.rel_path), max_decompressed),
        FolderSource::Cloud {
            provider, prefix, ..
        } => {
            use std::io::Write as _;
            let dir = tempfile::tempdir()?;
            // The object's own name, for the format it says. `\` and `:` would
            // leave the folder on Windows.
            let name = e
                .rel_path
                .rsplit('/')
                .next()
                .unwrap_or("object")
                .replace(['\\', ':'], "_");
            let path = dir.path().join(name);
            let mut file = std::fs::File::create(&path)?;
            provider.get_streaming(&format!("{prefix}{}", e.rel_path), &mut |chunk| {
                file.write_all(chunk)?;
                Ok(())
            })?;
            drop(file);
            tables_in(&path, max_decompressed)
        }
    }
}

/// What [`each_file`] does with one file's tables, named where it holds several.
pub type FileWork<'a> =
    dyn FnMut(&FileRef, Vec<(Option<String>, DataTable)>) -> anyhow::Result<Option<String>> + 'a;

/// Read every planned file and hand its tables to `work` (`Ok(Some(note))`
/// = read with something missing). A cloud folder is read in chunks of its
/// connection's parallel number; a local one file by file. `progress` gets
/// (done, total, place) before each chunk and once at the end with an empty
/// place. Once `stop` gives a reason, every file not started is skipped with
/// it. Files over the size limit are skipped by name; a folder that fails to
/// open fails each of its files.
pub fn each_file(
    plan: &RunPlan,
    reach: &Reach,
    progress: &dyn Fn(usize, usize, &str),
    stop: &dyn Fn() -> Option<String>,
    work: &mut FileWork<'_>,
) -> Vec<Outcome> {
    let total = plan.file_count();
    let rows = plan.rows;
    let max_decompressed = reach.limits.max_decompressed;
    let too_big = t("run.too_big").replace("{size}", &human_size(reach.limits.max_file_bytes));
    let mut done = 0;
    let mut out = Vec::new();
    for folder in &plan.folders {
        let label = folder.pick.label.clone();
        let at = |rel: &str, status: Status| Outcome {
            connection: label.clone(),
            location: rel.to_string(),
            status,
        };
        if let Some(e) = &folder.error {
            out.push(at("", Status::Failed(e.clone())));
        }
        out.extend(
            folder
                .too_big
                .iter()
                .map(|e| at(&e.rel_path, Status::Skipped(too_big.clone()))),
        );
        if folder.files.is_empty() {
            continue;
        }
        if let Some(r) = stop() {
            out.extend(
                folder
                    .files
                    .iter()
                    .map(|e| at(&e.rel_path, Status::Skipped(r.clone()))),
            );
            continue;
        }
        let src = match (reach.open)(&folder.pick.root) {
            Ok(s) => s,
            Err(e) => {
                let e = format!("{e:#}");
                done += folder.files.len();
                out.extend(
                    folder
                        .files
                        .iter()
                        .map(|f| at(&f.rel_path, Status::Failed(e.clone()))),
                );
                continue;
            }
        };
        let parallel = match &src {
            FolderSource::Local(_) => 1,
            FolderSource::Cloud { parallel, .. } => (*parallel).max(1),
        };
        let read = |e: &FileEntry| read_file(&src, e, rows, max_decompressed);
        for chunk in folder.files.chunks(parallel) {
            if let Some(r) = stop() {
                out.extend(
                    chunk
                        .iter()
                        .map(|e| at(&e.rel_path, Status::Skipped(r.clone()))),
                );
                continue;
            }
            progress(done, total, &format!("{label}/{}", chunk[0].rel_path));
            let results: Vec<Option<anyhow::Result<_>>> = if parallel == 1 {
                chunk.iter().map(|e| Some(read(e))).collect()
            } else {
                crate::cloud::run_in_parallel(chunk, parallel, read)
            };
            for (e, r) in chunk.iter().zip(results) {
                let status = match r {
                    None => Status::Failed(t("run.read_crashed")),
                    Some(Err(err)) => Status::Failed(format!("{err:#}")),
                    Some(Ok(tables)) => {
                        // A damaged file was read as far as it goes.
                        let damage = tables.iter().find_map(|(_, t)| damage::note(t));
                        match work(&FileRef { folder, entry: e }, tables) {
                            Ok(note) => match (damage, note) {
                                (None, None) => Status::Done,
                                (Some(damage), Some(note)) => {
                                    Status::Partly(format!("{damage} {note}"))
                                }
                                (damage, note) => {
                                    Status::Partly(damage.or(note).unwrap_or_default())
                                }
                            },
                            Err(err) => Status::Failed(format!("{err:#}")),
                        }
                    }
                };
                done += 1;
                out.push(at(&e.rel_path, status));
            }
        }
    }
    // Said per file above.
    crate::formats::partial_reads::take_damage();
    progress(done, total, "");
    out
}

#[cfg(test)]
#[path = "sources_tests.rs"]
pub(crate) mod tests;
