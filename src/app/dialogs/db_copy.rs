//! "Copy table to another connection" dialog: server-to-server copy through
//! DuckDB (`octa::db::copy`). Opened from the sidebar Databases tree's table
//! context menu. The copy runs on a worker thread (token auth can shell out
//! to a cloud CLI, and the copy itself is a network job); the dialog polls
//! the result slot per frame, like the Settings "Test connection" button.
//!
//! **Load into database...** on a cloud file opens the same dialog with the
//! file as its source (`DbCopyState.file`): the worker downloads it and
//! hands it to `octa::db::load_file`, so targets, modes, update keys and the
//! write gate are shared.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;
use egui::RichText;

use octa::db::copy::{CopyLane, DbCopyEnd, DbCopyReport, Steer, choose_lane, copy_table};
use octa::db::pushdown::{ServerSource, row_estimate};
use octa::db::upsert::UpsertCounts;
use octa::db::{DbEngine, DbWriteMode};
use octa::i18n::t;
use octa::ui::settings::{
    DialogSize, dialog_header, draw_result_message, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;
use super::big_copy::{self, SourceSize, TablePlan};
use super::db_update::{KeyPick, done_text, mode_blocked, mode_text};

/// Shared slot the copy worker writes its outcome into: what it did, or why
/// not.
type CopySlot = Arc<Mutex<Option<Result<String, String>>>>;

pub(crate) struct DbCopyState {
    pub(crate) size: DialogSize,
    /// Fixed source (the right-clicked table).
    pub(crate) src_conn_id: String,
    pub(crate) src_label: String,
    /// Catalog for a three-level source engine, else None.
    pub(crate) src_catalog: Option<String>,
    pub(crate) src_schema: String,
    pub(crate) src_table: String,
    /// A cloud file as the source instead of a table: (connection id, key).
    pub(crate) file: Option<(String, String)>,
    /// Target picks.
    pub(crate) tgt_conn_id: String,
    pub(crate) tgt_schema: String,
    pub(crate) tgt_table: String,
    /// An update's key columns are in `keys`, not in here.
    pub(crate) mode: DbWriteMode,
    keys: KeyPick,
    /// In-flight worker slot; `Some` while a copy runs.
    pub(crate) job: Option<Job>,
    /// Looking at both tables before the start.
    check: Option<Check>,
    /// The summary waiting for a yes, and the target it was made for.
    plan: Option<(TablePlan, Target)>,
    /// Last finished outcome (ok flag + message).
    pub(crate) result_msg: Option<(bool, String)>,
}

/// A copy running for a window.
pub(crate) struct Job {
    slot: CopySlot,
    stop: Arc<AtomicBool>,
    /// Rows written so far; the fast lane reports none on the way.
    rows: Arc<AtomicUsize>,
    started: Instant,
}

impl Job {
    /// Since when it runs, once that is long and nobody has stopped it.
    pub(crate) fn long_since(&self) -> Option<Instant> {
        let stopping = self.stop.load(Ordering::Relaxed);
        (!stopping && big_copy::ran_long(self.started)).then_some(self.started)
    }

    fn start() -> Job {
        Job {
            slot: Arc::default(),
            stop: Arc::default(),
            rows: Arc::default(),
            started: Instant::now(),
        }
    }
}

/// Connection, schema, table and mode a summary was made for.
type Target = (String, String, String, DbWriteMode);

struct Check {
    target: Target,
    slot: Arc<Mutex<Option<Result<TablePlan, String>>>>,
}

impl DbCopyState {
    fn target(&self) -> Target {
        (
            self.tgt_conn_id.clone(),
            self.tgt_schema.trim().to_string(),
            self.tgt_table.trim().to_string(),
            self.mode.clone(),
        )
    }

    /// Move a finished worker's outcome into the window. False while it runs.
    fn take_result(&mut self) -> bool {
        let done = self
            .job
            .as_ref()
            .and_then(|job| job.slot.lock().ok().and_then(|mut g| g.take()));
        let Some(done) = done else {
            return false;
        };
        self.job = None;
        self.result_msg = Some(match done {
            Ok(done) => (true, done),
            Err(e) => (false, e),
        });
        true
    }
}

/// The sensible default schema on a target engine: Postgres tables usually
/// live in `public`; a MySQL "schema" is a database, so the connection's own.
fn default_schema(engine: DbEngine, database: &str) -> String {
    match engine {
        DbEngine::Postgres | DbEngine::CockroachDb | DbEngine::YugabyteDb => "public".to_string(),
        // A file's Database field is its path.
        DbEngine::DuckDb | DbEngine::Sqlite => "main".to_string(),
        // Elasticsearch, OpenSearch and DynamoDB have one level of tables, listed
        // under `main` as a SQLite file's are; Firestore's usual database.
        DbEngine::Elasticsearch | DbEngine::OpenSearch | DbEngine::DynamoDb => "main".to_string(),
        DbEngine::Firestore => "(default)".to_string(),
        _ => database.to_string(),
    }
}

impl OctaApp {
    /// Entry from the sidebar tree's context menu.
    pub(crate) fn open_db_copy_dialog(
        &mut self,
        conn_id: String,
        catalog: Option<String>,
        schema: String,
        table: String,
    ) {
        if self.db_copy_runs() {
            return;
        }
        let src_name = self
            .settings
            .db_connections
            .iter()
            .find(|c| c.id == conn_id)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let src_qual = match &catalog {
            Some(c) => format!("{c}.{schema}.{table}"),
            None => format!("{schema}.{table}"),
        };
        // Pre-pick the first target that isn't the source (any engine: the
        // universal lane copies to anything).
        let tgt = self
            .settings
            .db_connections
            .iter()
            .find(|c| c.id != conn_id);
        self.db_copy_dialog = Some(DbCopyState {
            size: DialogSize::Normal,
            src_label: format!("{src_qual} @ {src_name}"),
            src_conn_id: conn_id,
            src_catalog: catalog,
            src_schema: schema,
            src_table: table.clone(),
            tgt_conn_id: tgt.map(|c| c.id.clone()).unwrap_or_default(),
            tgt_schema: tgt
                .map(|c| default_schema(c.engine, &c.database))
                .unwrap_or_default(),
            file: None,
            tgt_table: table,
            mode: DbWriteMode::Create,
            keys: KeyPick::default(),
            job: None,
            check: None,
            plan: None,
            result_msg: None,
        });
    }

    /// **Load into database...** on a cloud file: the copy dialog with the
    /// file as its source, the table named after the file.
    pub(crate) fn open_cloud_load_dialog(&mut self, conn_id: String, key: String) {
        if self.db_copy_runs() {
            return;
        }
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        let (bound, real) = super::super::cloud_browser::bind_bucket(&conn, &key);
        let url = format!("{}://{}/{real}", bound.kind.scheme(), bound.bucket);
        let tgt = self.settings.db_connections.iter().find(|c| c.allow_writes);
        self.db_copy_dialog = Some(DbCopyState {
            size: DialogSize::Normal,
            src_label: url,
            src_conn_id: String::new(),
            src_catalog: None,
            src_schema: String::new(),
            src_table: String::new(),
            file: Some((conn_id, key.clone())),
            tgt_conn_id: tgt.map(|c| c.id.clone()).unwrap_or_default(),
            tgt_schema: tgt
                .map(|c| default_schema(c.engine, &c.database))
                .unwrap_or_default(),
            tgt_table: table_name_for(&key),
            mode: DbWriteMode::Create,
            keys: KeyPick::default(),
            job: None,
            check: None,
            plan: None,
            result_msg: None,
        });
    }

    /// The shortcut: load the cloud file the active tab was opened from.
    pub(crate) fn open_cloud_load_for_active_tab(&mut self) {
        match self.tabs[self.active_tab].cloud_origin.clone() {
            Some(o) => self.open_cloud_load_dialog(o.conn_id, o.key),
            None => {
                self.status_message = Some((t("dialog.dbl_need_file"), std::time::Instant::now()));
            }
        }
    }

    fn spawn_db_copy(&self, st: &mut DbCopyState, ctx: &egui::Context) {
        if st.file.is_some() {
            return self.spawn_cloud_load(st, ctx);
        }
        let (Some(src_conn), Some(tgt_conn)) = (
            self.settings
                .db_connections
                .iter()
                .find(|c| c.id == st.src_conn_id)
                .cloned(),
            self.settings
                .db_connections
                .iter()
                .find(|c| c.id == st.tgt_conn_id)
                .cloned(),
        ) else {
            st.result_msg = Some((false, t("dialog.dbc_need_target")));
            return;
        };
        let source_ssh_secret =
            octa::ui::settings::db_secrets::get_ssh_secret(&src_conn.id, &self.settings);
        let target_ssh_secret =
            octa::ui::settings::db_secrets::get_ssh_secret(&tgt_conn.id, &self.settings);
        let source = DbCopyEnd {
            ssh_secret: source_ssh_secret,
            conn: src_conn,
            catalog: st.src_catalog.clone(),
            schema: st.src_schema.clone(),
            table: st.src_table.clone(),
        };
        let target = DbCopyEnd {
            ssh_secret: target_ssh_secret,
            conn: tgt_conn,
            // Targets are addressed by the dialog's schema/table; catalog
            // engines are never fast-lane targets and write to their default
            // catalog on the universal lane.
            catalog: None,
            schema: st.tgt_schema.trim().to_string(),
            table: st.tgt_table.trim().to_string(),
        };
        if target.schema.is_empty() || target.table.is_empty() {
            st.result_msg = Some((false, t("dialog.dbc_need_target")));
            return;
        }
        let job = Job::start();
        let (slot, stop, rows) = (job.slot.clone(), job.stop.clone(), job.rows.clone());
        st.job = Some(job);
        st.plan = None;
        st.result_msg = None;
        let mode = match &st.mode {
            DbWriteMode::Update(_) => DbWriteMode::Update(st.keys.names(st.keys.columns())),
            other => other.clone(),
        };
        let settings = self.settings.clone();
        let ctx = ctx.clone();
        let updates = matches!(mode, DbWriteMode::Update(_));
        let replaces = mode == DbWriteMode::Replace;
        std::thread::spawn(move || {
            let src_secret =
                octa::ui::settings::db_secrets::get_db_secret(&source.conn.id, &settings);
            let tgt_secret =
                octa::ui::settings::db_secrets::get_db_secret(&target.conn.id, &settings);
            let outcome = copy_table(
                &source,
                src_secret.as_deref(),
                &target,
                tgt_secret.as_deref(),
                mode,
                Steer {
                    progress: &|n| rows.store(n, Ordering::Relaxed),
                    stop: &stop,
                },
            )
            .map(|report| done_message(&target, updates, replaces, &report, false))
            .map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            ctx.request_repaint();
        });
    }
}

impl OctaApp {
    /// The file source's worker: download the object, then load it.
    fn spawn_cloud_load(&self, st: &mut DbCopyState, ctx: &egui::Context) {
        let Some((cloud_id, key)) = st.file.clone() else {
            return;
        };
        let (Some(cloud), Some(tgt_conn)) = (
            self.find_cloud_conn(&cloud_id),
            self.find_db_conn(&st.tgt_conn_id),
        ) else {
            st.result_msg = Some((false, t("dialog.dbc_need_target")));
            return;
        };
        let target = DbCopyEnd {
            ssh_secret: octa::ui::settings::db_secrets::get_ssh_secret(
                &tgt_conn.id,
                &self.settings,
            ),
            conn: tgt_conn,
            catalog: None,
            schema: st.tgt_schema.trim().to_string(),
            table: st.tgt_table.trim().to_string(),
        };
        if target.schema.is_empty() || target.table.is_empty() {
            st.result_msg = Some((false, t("dialog.dbc_need_target")));
            return;
        }
        let job = Job::start();
        let (slot, stop, rows) = (job.slot.clone(), job.stop.clone(), job.rows.clone());
        st.job = Some(job);
        st.plan = None;
        st.result_msg = None;
        let mode = match &st.mode {
            DbWriteMode::Update(_) => DbWriteMode::Update(st.keys.names(st.keys.columns())),
            other => other.clone(),
        };
        let updates = matches!(mode, DbWriteMode::Update(_));
        let replaces = mode == DbWriteMode::Replace;
        let settings = self.settings.clone();
        let ctx = ctx.clone();
        let task = self.long_tasks.start(t("dialog.dbl_title"));
        std::thread::spawn(move || {
            let _task = task;
            let secret = octa::ui::settings::db_secrets::get_db_secret(&target.conn.id, &settings);
            let name = key.rsplit('/').next().unwrap_or(&key).to_string();
            let load = || -> anyhow::Result<DbCopyReport> {
                let (provider, real) =
                    super::super::cloud_browser::provider_for_key(&cloud, &key, &settings)?;
                let path = octa::cloud::download_until(provider.as_ref(), &real, &name, &stop)?;
                let Some(path) = path else {
                    return Ok(DbCopyReport {
                        stopped: true,
                        ..Default::default()
                    });
                };
                let loaded = octa::db::load_file::load_file(
                    &path,
                    &target,
                    secret.as_deref(),
                    mode,
                    &|n| rows.store(n, Ordering::Relaxed),
                    &stop,
                );
                let _ = std::fs::remove_file(&path);
                loaded
            };
            let outcome = load()
                .map(|report| done_message(&target, updates, replaces, &report, true))
                .map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            ctx.request_repaint();
        });
    }
}

impl OctaApp {
    /// Look at the source's size and at the target table first. What comes
    /// back starts the copy, or shows the summary when there is something to
    /// know before.
    fn spawn_copy_check(&self, st: &mut DbCopyState, ctx: &egui::Context) {
        let target = st.target();
        let (_, schema, table, mode) = target.clone();
        let tgt = self.find_db_conn(&st.tgt_conn_id);
        let file = st.file.clone();
        let cloud = file.as_ref().and_then(|(id, _)| self.find_cloud_conn(id));
        let src = self.find_db_conn(&st.src_conn_id);
        let (Some(tgt), false, false, true) = (
            tgt,
            schema.is_empty(),
            table.is_empty(),
            src.is_some() || cloud.is_some(),
        ) else {
            st.result_msg = Some((false, t("dialog.dbc_need_target")));
            return;
        };
        let source = src.map(|conn| ServerSource {
            conn,
            catalog: st.src_catalog.clone(),
            schema: st.src_schema.clone(),
            table: st.src_table.clone(),
            filter: None,
            derived: Vec::new(),
        });
        let slot = Arc::new(Mutex::new(None));
        st.result_msg = None;
        st.check = Some(Check {
            target,
            slot: slot.clone(),
        });
        let settings = self.settings.clone();
        let cache = self.db_conn_cache.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            use octa::ui::settings::db_secrets::{get_db_secret, get_ssh_secret};
            let ask = |conn: &octa::db::DbConnection,
                       f: &mut dyn FnMut(
                &mut dyn octa::db::DbConnector,
            ) -> anyhow::Result<Option<usize>>| {
                let secret = get_db_secret(&conn.id, &settings);
                let ssh = get_ssh_secret(&conn.id, &settings);
                cache.with_conn(conn, secret.as_deref(), ssh.as_deref(), f)
            };
            let look = || -> anyhow::Result<TablePlan> {
                octa::db::ensure_write_allowed(&tgt, None)?;
                let size = match (&source, &cloud, &file) {
                    (_, Some(cloud), Some((_, key))) => {
                        let (provider, real) =
                            super::super::cloud_browser::provider_for_key(cloud, key, &settings)?;
                        SourceSize::File(provider.find(&real)?.and_then(|e| e.size))
                    }
                    (Some(source), ..) => {
                        SourceSize::Rows(source_rows(source, |f| ask(&source.conn, f))?)
                    }
                    _ => SourceSize::Rows(None),
                };
                // A table that cannot be looked up counts as there.
                let there = mode == DbWriteMode::Replace
                    && ask(&tgt, &mut |c| {
                        use DbEngine::*;
                        let any_case =
                            matches!(tgt.engine, MySql | Mssql | Databricks | DuckDb | Sqlite);
                        let there = c
                            .list_tables(None, &schema)?
                            .iter()
                            .any(|t| *t == table || (any_case && t.eq_ignore_ascii_case(&table)));
                        Ok(there.then_some(1))
                    })
                    .map_or(true, |found| found.is_some());
                Ok(TablePlan {
                    size,
                    replaces: there.then(|| format!("{schema}.{table}")),
                    billed: source
                        .as_ref()
                        .is_some_and(|s| s.conn.engine.charge().is_some()),
                })
            };
            let outcome = look().map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            ctx.request_repaint();
        });
    }

    /// Stop a window's copy, and `close` it or leave it open.
    pub(crate) fn end_db_copy(&mut self, st: DbCopyState, close: bool) {
        if close {
            self.cancel_db_copy(st);
            return;
        }
        if let Some(job) = &st.job {
            job.stop.store(true, Ordering::Relaxed);
        }
        self.db_copy_dialog = Some(st);
    }

    /// Close a window, which stops its copy. It is kept until the worker is
    /// done, for its outcome.
    pub(crate) fn cancel_db_copy(&mut self, st: DbCopyState) {
        if let Some(job) = &st.job {
            job.stop.store(true, Ordering::Relaxed);
            self.status_message = Some((t("big_copy.stopping"), Instant::now()));
            self.closed_db_copies.push(st);
        }
    }

    /// One copy at a time: whether one runs, which then comes into view.
    fn db_copy_runs(&mut self) -> bool {
        let running = self.db_copy_dialog.as_mut().filter(|st| st.job.is_some());
        running.map(|st| st.size = DialogSize::Normal).is_some()
    }

    /// Take the closed windows whose copy has come to its end: what became of it
    /// goes into the status bar.
    pub(crate) fn poll_closed_db_copies(&mut self) {
        let mut ended = Vec::new();
        self.closed_db_copies.retain_mut(|st| {
            let running = !st.take_result();
            if !running {
                ended.extend(st.result_msg.take());
            }
            running
        });
        for (_, msg) in ended {
            self.status_message = Some((msg, Instant::now()));
        }
    }
}

type Ask<'a> = &'a mut dyn FnMut(&mut dyn octa::db::DbConnector) -> anyhow::Result<Option<usize>>;

/// How many rows the source has, as its server's own figures say. Never a
/// `COUNT(*)` there, which reads the table and may be billed; a file on this
/// computer keeps no figure and is counted.
fn source_rows(
    source: &ServerSource,
    ask: impl FnOnce(Ask) -> anyhow::Result<Option<usize>>,
) -> anyhow::Result<Option<row_estimate::RowCount>> {
    let engine = source.conn.engine;
    let counts = engine.is_file();
    let sql = row_estimate::estimate_sql(source);
    if sql.is_none() && !counts {
        return Ok(None);
    }
    let rows = ask(&mut |c| {
        if counts {
            let never = AtomicBool::new(false);
            return Ok(Some(row_estimate::row_count(c, source, &never)?.rows));
        }
        // Statistics the user may not read are no reason not to copy.
        let answer = sql.as_deref().and_then(|sql| c.query(sql).ok());
        Ok(answer.and_then(|t| row_estimate::read_estimate(engine, &t)))
    })?;
    Ok(rows.map(|rows| row_estimate::RowCount {
        rows,
        estimate: !counts && !row_estimate::exact_metadata(engine),
    }))
}

/// A table name from a file key: the file name without its extensions,
/// anything but letters, digits and `_` turned into `_`.
fn table_name_for(key: &str) -> String {
    let file = key.trim_end_matches('/').rsplit('/').next().unwrap_or(key);
    let stem = file.split('.').next().unwrap_or(file);
    let name: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() { "data".into() } else { name }
}

pub(crate) fn render_db_copy_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.db_copy_dialog.is_none() {
        return;
    }
    let mut stop = false;
    let mut close = false;
    let mut run = false;
    let mut st = app.db_copy_dialog.take().unwrap();
    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;

    st.take_result();
    // A summary holds for the target it was made for.
    let picked = st.target();
    if st.plan.as_ref().is_some_and(|(_, of)| *of != picked) {
        st.plan = None;
    }
    let mut start = false;
    let looked = st
        .check
        .as_ref()
        .and_then(|c| Some((c.slot.lock().ok()?.take()?, c.target == picked)));
    if let Some((outcome, current)) = looked {
        st.check = None;
        match outcome {
            Err(e) => st.result_msg = Some((false, e)),
            Ok(_) if !current => {}
            Ok(plan) => {
                start = !big_copy::asks_table(&plan, &app.settings);
                st.plan = Some((plan, picked));
            }
        }
    }
    let checking = st.check.is_some();
    let running = st.job.is_some();
    st.keys.drain(None);
    let target = app
        .settings
        .db_connections
        .iter()
        .find(|c| c.id == st.tgt_conn_id)
        .cloned();
    let tgt_engine = target.as_ref().map(|c| c.engine);
    let updating = matches!(st.mode, DbWriteMode::Update(_));
    let loading = st.file.is_some();
    // A name still being typed is no table to ask about.
    let mut typing = false;

    let dialog_id = egui::Id::new("octa_db_copy_dialog");
    let window = egui::Window::new("octa_db_copy")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(440.0)
            .default_height(280.0)
            .min_width(360.0)
            .min_height(200.0)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "db_copy_header",
            RichText::new(t(if loading {
                "dialog.dbl_title"
            } else {
                "dialog.dbc_title"
            })),
            &mut size,
        ) {
            close = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("db_copy_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                // Outcome above the buttons, on its own wrapped row: a driver
                // error is long and would otherwise run off the edge.
                if let Some((ok, msg)) = &st.result_msg {
                    draw_result_message(ui, *ok, msg);
                    ui.add_space(4.0);
                }
                if let Some(job) = &st.job {
                    let rows = job.rows.load(Ordering::Relaxed);
                    let mut line = big_copy::time_so_far(job.started);
                    if rows > 0 {
                        let rows = octa::ui::status_bar::format_number(rows);
                        let rows = t("big_copy.rows_done").replace("{n}", &rows);
                        line = format!("{rows}   {line}");
                    }
                    ui.label(line);
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(500));
                } else if let Some((plan, _)) = &st.plan {
                    let limit = big_copy::table_limit(plan, &app.settings);
                    big_copy::draw_summary(ui, &big_copy::table_lines(plan), &limit);
                }
                octa::ui::control_row::control_line(ui, |ui| {
                    let why = match updating {
                        true => st.keys.blocked(tgt_engine),
                        false => None,
                    };
                    let copy = egui::Button::new(t(if st.plan.is_some() {
                        "big_copy.start"
                    } else if loading {
                        "dialog.dbl_load"
                    } else {
                        "dialog.dbc_copy"
                    }));
                    let copy = ui.add_enabled(!running && !checking && why.is_none(), copy);
                    let copy = match why {
                        Some(why) => copy.on_disabled_hover_text(why),
                        None if st.plan.is_some() => copy.on_hover_text(t("big_copy.start_hint")),
                        None if loading => copy.on_hover_text(t("dialog.dbl_load_hint")),
                        None => copy,
                    };
                    if copy.clicked() {
                        run = true;
                    }
                    if running || checking {
                        ui.spinner();
                        ui.label(t(if checking {
                            "big_copy.checking"
                        } else if loading {
                            "dialog.dbl_running"
                        } else {
                            "dialog.dbc_running"
                        }));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(job) = &st.job {
                            let stopping = job.stop.load(Ordering::Relaxed);
                            if big_copy::stop_button(ui, stopping, "big_copy.stop_rows_hint") {
                                stop = true;
                            }
                            return;
                        }
                        let label = match st.result_msg {
                            Some((true, _)) => "common.done",
                            _ => "common.cancel",
                        };
                        if ui.button(t(label)).clicked() {
                            close = true;
                        }
                    });
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(
                RichText::new(t(if loading {
                    "dialog.dbl_intro"
                } else {
                    "dialog.dbc_intro"
                }))
                .size(10.0)
                .color(ui.visuals().weak_text_color()),
            );
            ui.add_space(6.0);
            egui::Grid::new("db_copy_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    octa::ui::control_row::pin_control_height(ui);
                    ui.label(t("dialog.dbc_source"));
                    ui.monospace(&st.src_label);
                    ui.end_row();

                    ui.label(t("dialog.dbc_target"));
                    let selected = app
                        .settings
                        .db_connections
                        .iter()
                        .find(|c| c.id == st.tgt_conn_id)
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| t("dialog.dbc_pick"));
                    egui::ComboBox::from_id_salt("db_copy_target")
                        .selected_text(selected)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            // Any connection may be a target: the universal lane
                            // copies to any engine.
                            for c in app.settings.db_connections.iter() {
                                let mut label = format!("{} ({})", c.name, c.engine.label());
                                if !c.allow_writes {
                                    label.push_str(&format!("  [{}]", t("db.copy_writes_off")));
                                }
                                if ui.selectable_label(st.tgt_conn_id == c.id, label).clicked() {
                                    st.tgt_conn_id = c.id.clone();
                                    st.tgt_schema = default_schema(c.engine, &c.database);
                                    if mode_blocked(Some(c.engine), &st.mode).is_some() {
                                        st.mode = DbWriteMode::Append;
                                    }
                                }
                            }
                        });
                    ui.end_row();

                    // Show which lane the current source->target pair will use.
                    let src_engine = app
                        .settings
                        .db_connections
                        .iter()
                        .find(|c| c.id == st.src_conn_id)
                        .map(|c| c.engine);
                    if loading && let Some(g) = tgt_engine {
                        // A file takes the fast lane into any attachable engine.
                        ui.label(t("dialog.dbc_lane"));
                        let fast = g.duckdb_attachable() && !updating;
                        ui.label(t(if fast {
                            "dialog.dbl_lane_fast"
                        } else {
                            "db.copy_lane_universal"
                        }));
                        ui.end_row();
                    } else if let (Some(s), Some(g)) = (src_engine, tgt_engine) {
                        ui.label(t("dialog.dbc_lane"));
                        let lane = match updating {
                            true => CopyLane::Universal,
                            false => choose_lane(s, g),
                        };
                        ui.label(t(lane_note_key(lane)));
                        ui.end_row();
                    }

                    ui.label(t("dialog.dbc_schema"));
                    let field = egui::TextEdit::singleline(&mut st.tgt_schema);
                    typing |= ui.add(field.desired_width(220.0)).has_focus();
                    ui.end_row();

                    ui.label(t("dialog.dbc_table"));
                    let field = egui::TextEdit::singleline(&mut st.tgt_table);
                    typing |= ui.add(field.desired_width(220.0)).has_focus();
                    ui.end_row();

                    ui.label(t("dialog.swb_mode"));
                    egui::ComboBox::from_id_salt("db_copy_mode")
                        .selected_text(mode_text(&st.mode).0)
                        .show_ui(ui, |ui| {
                            for mode in [
                                DbWriteMode::Create,
                                DbWriteMode::Append,
                                DbWriteMode::Replace,
                                DbWriteMode::Update(Vec::new()),
                            ] {
                                let why = mode_blocked(tgt_engine, &mode);
                                let (label, hint) = mode_text(&mode);
                                ui.add_enabled_ui(why.is_none(), |ui| {
                                    let entry = ui.selectable_value(&mut st.mode, mode, label);
                                    match why {
                                        Some(why) => {
                                            entry.on_disabled_hover_text(why);
                                        }
                                        None if !hint.is_empty() => {
                                            entry.on_hover_text(hint);
                                        }
                                        None => {}
                                    }
                                });
                            }
                        });
                    ui.end_row();
                });
            if updating {
                ui.add_space(6.0);
                let columns = st.keys.columns().to_vec();
                st.keys.show(ui, "db_copy_keys", tgt_engine, &columns);
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(t("dialog.dbc_hint"))
                    .size(10.0)
                    .color(ui.visuals().weak_text_color()),
            );
        });
    });

    if let Some(inner) = inner.as_ref() {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;

    if updating
        && !typing
        && let Some(conn) = &target
    {
        let (schema, table) = (st.tgt_schema.trim(), st.tgt_table.trim());
        app.look_up_keys(ctx, &mut st.keys, conn, schema, table);
    }
    if start || (run && st.plan.is_some()) {
        app.spawn_db_copy(&mut st, ctx);
    } else if run {
        app.spawn_copy_check(&mut st, ctx);
    }
    if !close && !stop {
        app.db_copy_dialog = Some(st);
    } else if st.job.as_ref().is_some_and(|j| j.long_since().is_some()) {
        app.stop_ask = Some(big_copy::StopAsk::Rows { close });
        app.db_copy_dialog = Some(st);
    } else {
        app.end_db_copy(st, close);
    }
}

/// What a finished copy (or load, `loaded`) did, for an update how its rows
/// split.
fn done_message(
    target: &DbCopyEnd,
    updated: bool,
    replaced: bool,
    report: &DbCopyReport,
    loaded: bool,
) -> String {
    if report.stopped {
        let rows = octa::ui::status_bar::format_number(report.rows_copied);
        let mut msg = t("big_copy.stopped_rows").replace("{n}", &rows);
        if replaced && report.created {
            msg.push(' ');
            msg.push_str(&t("big_copy.old_table_gone"));
        }
        return msg;
    }
    if !updated {
        let key = if loaded {
            "dialog.dbl_done"
        } else {
            "dialog.dbc_done"
        };
        return t(key).replace("{n}", &report.rows_copied.to_string());
    }
    let engine = target.conn.engine;
    done_text(
        &format!("{}.{}", target.schema, target.table),
        &UpsertCounts::done(engine, report.updated, report.inserted, report.unchanged),
    )
}

/// i18n key describing a copy lane (fast server-to-server vs streamed).
fn lane_note_key(lane: CopyLane) -> &'static str {
    match lane {
        CopyLane::Fast => "db.copy_lane_fast",
        CopyLane::Universal => "db.copy_lane_universal",
    }
}

#[cfg(test)]
#[path = "db_copy_tests.rs"]
mod tests;
