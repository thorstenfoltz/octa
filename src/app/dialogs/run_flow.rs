//! The steps every run over chosen places goes through: Where (tick places),
//! the plan job, Before running (the summary and Start), the run job, its
//! result. Three kinds: the Database overview, a search across sources and
//! the personal data map. One flow at a time.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::app::cloud_browser::root_prefix;
use crate::app::pushdown::{ServerTask, spawn_local_fallible};
use crate::app::state::{OctaApp, TabState};
use octa::cloud::CloudConnection;
use octa::data::folder_compare::scan::{Root, open_root};
use octa::data::pii_map::{self, PiiMap};
use octa::data::source_search::{self, SearchDone};
use octa::data::sources::{
    self, CancelSlot, DbPick, FileLimits, Find, FolderPick, Reach, RunPlan, Watch, Work,
    known_extensions, stop_on,
};
use octa::data::{CellValue, DataTable, SearchMode};
use octa::db::overview::{self, Overview};
use octa::db::{DbConnection, DbConnector};
use octa::i18n::t;
use octa::ui::settings::AppSettings;
use octa::ui::status_bar::format_number;

/// One tick in the Where window: a whole connection, one catalog, or one
/// schema.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Tick {
    pub(crate) conn_id: String,
    pub(crate) catalog: Option<String>,
    pub(crate) schema: Option<String>,
}

impl Tick {
    pub(crate) fn root(conn_id: &str) -> Self {
        Self {
            conn_id: conn_id.to_string(),
            catalog: None,
            schema: None,
        }
    }

    pub(crate) fn catalog(conn_id: &str, catalog: &str) -> Self {
        Self {
            catalog: Some(catalog.to_string()),
            ..Self::root(conn_id)
        }
    }

    pub(crate) fn schema(conn_id: &str, catalog: Option<&str>, schema: &str) -> Self {
        Self {
            catalog: catalog.map(str::to_string),
            schema: Some(schema.to_string()),
            ..Self::root(conn_id)
        }
    }

    /// Whether `self` lies inside `other`, and is not `other`.
    fn is_below(&self, other: &Tick) -> bool {
        self.conn_id == other.conn_id
            && self != other
            && match (&other.catalog, &other.schema) {
                (None, None) => true,
                (Some(c), None) => self.catalog.as_ref() == Some(c),
                _ => false,
            }
    }
}

/// Whether a tick above `place` already includes it.
pub(crate) fn covered(ticks: &BTreeSet<Tick>, place: &Tick) -> bool {
    ticks.iter().any(|o| place.is_below(o))
}

/// Tick or untick `place`. Ticking drops the ticks inside it: they are
/// included anyway.
pub(crate) fn set_tick(ticks: &mut BTreeSet<Tick>, place: Tick, on: bool) {
    if on {
        ticks.retain(|o| !o.is_below(&place));
        ticks.insert(place);
    } else {
        ticks.remove(&place);
    }
}

/// The ticks as picks, connection by connection in Settings order. A
/// covered tick is left out; the schemas of one catalog share a pick; a
/// tick whose connection was deleted is dropped.
pub(crate) fn picks(ticks: &BTreeSet<Tick>, conns: &[DbConnection]) -> Vec<DbPick> {
    let mut out: Vec<DbPick> = Vec::new();
    for conn in conns {
        for place in ticks
            .iter()
            .filter(|p| p.conn_id == conn.id && !covered(ticks, p))
        {
            let Some(schema) = &place.schema else {
                out.push(DbPick {
                    conn: conn.clone(),
                    catalog: place.catalog.clone(),
                    schemas: Vec::new(),
                });
                continue;
            };
            match out.iter_mut().find(|p| {
                p.conn.id == conn.id && p.catalog == place.catalog && !p.schemas.is_empty()
            }) {
                Some(p) => p.schemas.push(schema.clone()),
                None => out.push(DbPick {
                    conn: conn.clone(),
                    catalog: place.catalog.clone(),
                    schemas: vec![schema.clone()],
                }),
            }
        }
    }
    out
}

/// A folder on this computer in the Where window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalFolder {
    pub(crate) path: PathBuf,
    pub(crate) subfolders: bool,
}

/// Everything ticked in the Where window.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Places {
    pub(crate) ticks: BTreeSet<Tick>,
    /// Ticked cloud folders as (connection id, key as the sidebar names it).
    /// The connection's root key ticks the whole connection.
    pub(crate) cloud: BTreeSet<(String, String)>,
    pub(crate) cloud_subfolders: bool,
    pub(crate) folders: Vec<LocalFolder>,
}

impl Places {
    pub(crate) fn is_empty(&self) -> bool {
        self.ticks.is_empty() && self.cloud.is_empty() && self.folders.is_empty()
    }
}

/// Whether `key` lies inside the ticked root of `conn`.
pub(crate) fn cloud_covered(
    cloud: &BTreeSet<(String, String)>,
    conn: &CloudConnection,
    key: &str,
) -> bool {
    let root = root_prefix(conn);
    key != root && cloud.contains(&(conn.id.clone(), root))
}

/// The ticked folders as picks: cloud connections in Settings order, then
/// the local folders in the order they were added. A tick inside a ticked
/// root is left out; a tick whose connection was deleted is dropped.
pub(crate) fn folder_picks(places: &Places, settings: &AppSettings) -> Vec<FolderPick> {
    let mut out = Vec::new();
    for conn in &settings.cloud_connections {
        let root = root_prefix(conn);
        for (_, key) in places
            .cloud
            .iter()
            .filter(|(id, key)| *id == conn.id && !cloud_covered(&places.cloud, conn, key))
        {
            let label = if *key == root {
                conn.name.clone()
            } else {
                format!("{}/{}", conn.name, key.trim_end_matches('/'))
            };
            out.push(FolderPick {
                root: Root::Saved {
                    conn_id: conn.id.clone(),
                    key: key.clone(),
                },
                label,
                subfolders: places.cloud_subfolders,
            });
        }
    }
    out.extend(places.folders.iter().map(|f| FolderPick {
        root: Root::Local(f.path.clone()),
        label: f.path.display().to_string(),
        subfolders: f.subfolders,
    }));
    out
}

/// What a finished run hands back.
pub(crate) enum RunResult {
    Overview(Overview),
    Search(SearchDone),
    PiiMap(PiiMap),
}

/// The long-task label of a run.
fn task_key(work: Work) -> &'static str {
    match work {
        Work::Overview => "db_overview.task",
        Work::Search => "source_search.task",
        Work::PiiMap => "pii_map.task",
    }
}

/// Call `f` with everything a run needs to reach its places, built from
/// `settings` on the worker.
fn with_reach<R>(settings: &AppSettings, f: impl FnOnce(&Reach) -> R) -> R {
    let connect = connector(settings.clone());
    let open = |root: &Root| open_root(root, settings);
    f(&Reach {
        connect: &connect,
        open: &open,
        known: known_extensions(settings),
        limits: FileLimits::from_settings(settings),
    })
}

pub(crate) enum Stage {
    Where,
    Planning {
        task: ServerTask<RunPlan>,
        cancel: Arc<AtomicBool>,
    },
    Confirm(RunPlan),
    Running {
        /// (places done, places in all, the place being read).
        progress: Arc<Mutex<(usize, usize, String)>>,
        task: ServerTask<RunResult>,
        cancel: Arc<AtomicBool>,
        handle: CancelSlot,
    },
}

pub(crate) struct RunFlow {
    pub(crate) work: Work,
    pub(crate) places: Places,
    /// What a search looks for, taken from the panel when Next is pressed.
    pub(crate) find: Option<Find>,
    pub(crate) stage: Stage,
    /// Why the last job failed, shown in the Where window.
    pub(crate) error: Option<String>,
}

impl RunFlow {
    pub(crate) fn new(work: Work) -> Self {
        Self {
            work,
            places: Places::default(),
            find: None,
            stage: Stage::Where,
            error: None,
        }
    }

    /// The Before running lines for `plan`.
    pub(crate) fn summary(&self, plan: &RunPlan) -> Vec<String> {
        match &self.find {
            Some(find) if self.work == Work::Search => source_search::summary(plan, find),
            _ => sources::summary_lines(plan),
        }
    }

    pub(crate) fn busy(&self) -> bool {
        matches!(self.stage, Stage::Planning { .. } | Stage::Running { .. })
    }

    /// Stop a job: the flag stops it between places, the engine's own cancel
    /// stops the statement in flight.
    pub(crate) fn stop(&self) {
        match &self.stage {
            Stage::Planning { cancel, .. } => cancel.store(true, Ordering::Relaxed),
            Stage::Running { cancel, handle, .. } => {
                cancel.store(true, Ordering::Relaxed);
                if let Some(f) = handle.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                    f();
                }
            }
            Stage::Where | Stage::Confirm(_) => {}
        }
    }
}

/// A connection of the run's own, never the sidebar's shared one, with the
/// saved password and SSH secret.
fn connector(
    settings: AppSettings,
) -> impl Fn(&DbConnection) -> anyhow::Result<Box<dyn DbConnector>> {
    move |conn| {
        let secret = octa::ui::settings::db_secrets::get_db_secret(&conn.id, &settings);
        let ssh = octa::ui::settings::db_secrets::get_ssh_secret(&conn.id, &settings);
        octa::db::connect(conn, secret.as_deref(), ssh.as_deref())
    }
}

impl OctaApp {
    /// Analyse -> Database overview..., or a tree row's Overview as
    /// table... (`preset` ticks that row). A flow that is planning or
    /// running keeps its window.
    pub(crate) fn open_db_overview(&mut self, preset: Option<Tick>) {
        if self.run_flow.as_ref().is_some_and(RunFlow::busy) {
            return;
        }
        let mut flow = RunFlow::new(Work::Overview);
        if let Some(place) = preset {
            set_tick(&mut flow.places.ticks, place, true);
        }
        self.run_flow = Some(flow);
    }

    /// The multi-search panel's Chosen places...: the Where window with the
    /// places of the last search ticked.
    pub(crate) fn open_source_search(&mut self) {
        if self.run_flow.as_ref().is_some_and(RunFlow::busy) {
            return;
        }
        let mut flow = RunFlow::new(Work::Search);
        if let Some(places) = &self.multi_search.last_places {
            flow.places = places.clone();
        }
        self.run_flow = Some(flow);
    }

    /// Analyse -> Personal data map...
    pub(crate) fn open_pii_map(&mut self) {
        if self.run_flow.as_ref().is_some_and(RunFlow::busy) {
            return;
        }
        self.run_flow = Some(RunFlow::new(Work::PiiMap));
    }

    /// Next in the Where window: list what the places hold, on a worker. A
    /// search takes its text from the panel now; with a regular expression
    /// its databases are left out (the window greys them).
    pub(crate) fn start_run_plan(&mut self) {
        let Some(flow) = self.run_flow.as_mut() else {
            return;
        };
        let work = flow.work;
        let find = Find {
            text: self.multi_search.query.clone(),
            mode: self.multi_search.mode,
        };
        let sample = self.settings.pii_map_sample();
        let dbs = if work == Work::Search && find.mode == SearchMode::Regex {
            Vec::new()
        } else {
            picks(&flow.places.ticks, &self.settings.db_connections)
        };
        let folders = match work {
            Work::Overview => Vec::new(),
            Work::Search | Work::PiiMap => folder_picks(&flow.places, &self.settings),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let settings = self.settings.clone();
        let token = self.long_tasks.start(t(task_key(work)));
        flow.error = None;
        flow.find = (work == Work::Search).then(|| find.clone());
        flow.stage = Stage::Planning {
            task: spawn_local_fallible(move || {
                let _token = token;
                with_reach(&settings, |reach| match work {
                    Work::Overview => sources::plan_databases(work, &dbs, reach.connect, &stop),
                    Work::Search => source_search::plan(&find, &dbs, &folders, reach, &stop),
                    Work::PiiMap => pii_map::plan(sample, &dbs, &folders, reach, &stop),
                })
            }),
            cancel,
        };
    }

    /// Start in the Before-running window: run the plan on a worker. A
    /// search empties the panel first, and its hits arrive there as they are
    /// found.
    pub(crate) fn start_run(&mut self) {
        let Some(flow) = self.run_flow.as_mut() else {
            return;
        };
        let Stage::Confirm(plan) = std::mem::replace(&mut flow.stage, Stage::Where) else {
            return;
        };
        let work = flow.work;
        let find = flow.find.clone().unwrap_or_default();
        if work == Work::Search {
            let panel = &mut self.multi_search;
            panel.last_places = Some(flow.places.clone());
            panel.searched = Some(find.clone());
            panel.notes.clear();
            panel.scan_completed = true;
            panel
                .results
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
        }
        let progress = Arc::new(Mutex::new((0, plan.place_count(), String::new())));
        let cancel = Arc::new(AtomicBool::new(false));
        let handle = CancelSlot::default();
        let (said, stop, slot) = (progress.clone(), cancel.clone(), handle.clone());
        let hits = self.multi_search.results.clone();
        let settings = self.settings.clone();
        let token = self.long_tasks.start(t(task_key(work)));
        flow.stage = Stage::Running {
            progress,
            task: spawn_local_fallible(move || {
                let _token = token;
                let report = |done: usize, total: usize, at: &str| {
                    *said.lock().unwrap_or_else(|p| p.into_inner()) = (done, total, at.to_string());
                };
                Ok(with_reach(&settings, |reach| {
                    let watch = Watch {
                        progress: &report,
                        stop: &stop_on(&stop),
                        slot: &slot,
                    };
                    match work {
                        Work::Overview => RunResult::Overview(overview::run(
                            &plan,
                            reach.connect,
                            &report,
                            &stop,
                            &slot,
                        )),
                        Work::Search => RunResult::Search(source_search::run(
                            &plan,
                            &find,
                            reach,
                            &watch,
                            &mut |found| {
                                hits.lock().unwrap_or_else(|p| p.into_inner()).extend(found);
                            },
                        )),
                        Work::PiiMap => RunResult::PiiMap(pii_map::run(&plan, reach, &watch)),
                    }
                }))
            }),
            cancel,
            handle,
        };
    }

    /// Take a finished job: a plan goes to Before running (or back to Where
    /// with its error), a run becomes its tabs or the panel's notes.
    pub(crate) fn poll_run_flow(&mut self) {
        let Some(flow) = self.run_flow.as_mut() else {
            return;
        };
        match &flow.stage {
            Stage::Planning { task, .. } => match task.poll_result() {
                None => {}
                Some(Ok(plan)) => flow.stage = Stage::Confirm(plan),
                Some(Err(e)) => {
                    flow.error = Some(e);
                    flow.stage = Stage::Where;
                }
            },
            Stage::Running { task, .. } => match task.poll_result() {
                None => {}
                Some(Ok(out)) => {
                    self.run_flow = None;
                    match out {
                        RunResult::Overview(o) => self.push_overview_tabs(o),
                        RunResult::Search(done) => {
                            self.multi_search.notes = done.problems();
                            self.status_message = Some((
                                t("source_search.done")
                                    .replace("{hits}", &format_number(done.hits)),
                                std::time::Instant::now(),
                            ));
                        }
                        RunResult::PiiMap(map) => self.push_pii_map_tabs(map),
                    }
                }
                Some(Err(e)) => {
                    flow.error = Some(e);
                    flow.stage = Stage::Where;
                }
            },
            Stage::Where | Stage::Confirm(_) => {}
        }
    }

    /// Two result tabs with one banner above both; the first ends up in front.
    fn push_result_pair(
        &mut self,
        tabs: [(DataTable, &str); 2],
        banner: Option<String>,
        done: String,
    ) {
        let mut first = None;
        for (table, label) in tabs {
            let mut tab = TabState::new(self.settings.default_search_mode);
            tab.table = table;
            tab.custom_tab_label = Some(t(label));
            tab.parse_error_banner = banner.clone();
            tab.filter_dirty = true;
            self.push_result_tab(tab);
            first.get_or_insert(self.active_tab);
        }
        if let Some(i) = first {
            self.active_tab = i;
        }
        self.status_message = Some((done, std::time::Instant::now()));
    }

    /// The overview's Tables tab and Columns tab.
    fn push_overview_tabs(&mut self, out: Overview) {
        let problems = out.problems();
        let banner = (!problems.is_empty()).then(|| problems.join("\n"));
        let done = t("db_overview.done")
            .replace("{tables}", &format_number(out.tables.row_count()))
            .replace("{columns}", &format_number(out.columns.row_count()));
        self.push_result_pair(
            [
                (out.tables, "db_overview.tables_tab"),
                (out.columns, "db_overview.columns_tab"),
            ],
            banner,
            done,
        );
    }

    /// The map's Findings tab and Checked tab. The banner always says which
    /// kinds are found by their column name only, then what was not read.
    fn push_pii_map_tabs(&mut self, map: PiiMap) {
        let mut lines = vec![t("pii_map.name_only")];
        lines.extend(map.problems());
        let status = map
            .checked
            .columns
            .iter()
            .position(|c| c.name == "status")
            .unwrap_or(3);
        let read = map
            .checked
            .rows
            .iter()
            .filter(|r| r.get(status) == Some(&CellValue::String("checked".into())))
            .count();
        let done = t("pii_map.done")
            .replace("{findings}", &format_number(map.findings.row_count()))
            .replace("{places}", &format_number(read));
        self.push_result_pair(
            [
                (map.findings, "pii_map.findings_tab"),
                (map.checked, "pii_map.checked_tab"),
            ],
            Some(lines.join("\n")),
            done,
        );
    }
}

/// Back in Before running: the Where window again, with the ticks kept.
pub(crate) fn back_to_where(app: &mut OctaApp) {
    if let Some(flow) = app.run_flow.as_mut() {
        flow.stage = Stage::Where;
    }
}

/// Draw the window of the flow's step and act on its answer.
pub(crate) fn render_run_flow(app: &mut OctaApp, ctx: &egui::Context) {
    use super::run_confirm::{Answer, confirm_window, running_window};
    app.poll_run_flow();
    enum Show {
        Where,
        Confirm(Vec<String>),
        Running((usize, usize, String), bool),
    }
    let show = match app.run_flow.as_ref().map(|f| &f.stage) {
        None => return,
        Some(Stage::Where | Stage::Planning { .. }) => Show::Where,
        Some(Stage::Confirm(plan)) => Show::Confirm(
            app.run_flow
                .as_ref()
                .map(|f| f.summary(plan))
                .unwrap_or_default(),
        ),
        Some(Stage::Running {
            progress, cancel, ..
        }) => Show::Running(
            progress.lock().unwrap_or_else(|p| p.into_inner()).clone(),
            cancel.load(Ordering::Relaxed),
        ),
    };
    if app.run_flow.as_ref().is_some_and(RunFlow::busy) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    match show {
        Show::Where => {
            let a = super::where_picker::render_where(app, ctx);
            if a.cancel {
                if let Some(flow) = app.run_flow.take() {
                    flow.stop();
                }
            } else if a.next {
                app.start_run_plan();
            }
        }
        Show::Confirm(lines) => {
            match confirm_window(ctx, "octa_run_confirm", &t("run.title"), None, &lines, true) {
                Some(Answer::Start) => app.start_run(),
                Some(Answer::Back) => back_to_where(app),
                Some(Answer::Cancel) => app.run_flow = None,
                None => {}
            }
        }
        Show::Running(progress, stopping) => {
            if running_window(ctx, &progress, stopping)
                && let Some(flow) = app.run_flow.as_ref()
            {
                flow.stop();
            }
        }
    }
}

#[cfg(test)]
#[path = "run_flow_tests.rs"]
mod tests;
