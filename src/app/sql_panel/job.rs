//! Local SQL off the window thread: copying the tab into `data` and running a
//! query both happen on a worker holding the workspace's second connection
//! (`SqlWorkspace::run_job`). A query over a few million rows, or the copy of
//! them (~1.3 s per 1M rows), used to freeze the window until it returned.
//!
//! The copy is fed a slice per frame from the window thread, as a background
//! save is (`SliceFeed`), so no whole copy of the table is ever made. While a
//! copy runs, or a statement that writes, the tab holds its rows
//! (`TabState::holds_rows`): read-only, no sorting, no rows streamed in, so
//! the copy is of one table and a write folds back over the table it read.
//! A plain SELECT leaves the tab alone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::app::pushdown::{ServerTask, TaskPoll, spawn_local_task};
use crate::app::slice_feed::{RowsStamp, SliceFeed, slice_rows};
use octa::sql::{DataFeed, JobQuery, RunDone};

/// A copy of `data` and/or a query running for one tab.
pub(crate) struct SqlJob {
    /// The editor that asked for the query; `None` for a copy alone.
    pane_id: Option<u64>,
    query: Option<String>,
    started: std::time::Instant,
    /// The tab was read-only when the query started, so a write it made is
    /// not folded back.
    readonly: bool,
    /// The copy being fed, the table it is of, and the stamp `data` gets
    /// once it landed. `None` when `data` was current already.
    feed: Option<(SliceFeed, DataStamp)>,
    task: ServerTask<RunDone>,
    interrupt: Arc<duckdb::InterruptHandle>,
    /// Explain this query in that editor once the copy landed: Explain
    /// found `data` out of date.
    pub(super) then_explain: Option<(u64, String)>,
    /// The table this job read went away under it (its tab closed or read
    /// again), and the job moved on with its editor: a copy stops, and a
    /// write has nothing to fold back into.
    table_gone: bool,
    /// The query names libraries: the prepare's stop flag and what it is
    /// doing now, which the status bar shows beside its Cancel.
    prepare: Option<(Arc<AtomicBool>, Arc<Mutex<String>>)>,
}

impl SqlJob {
    /// Whether the tab must keep its rows as they are until this lands.
    pub(crate) fn holds_rows(&self) -> bool {
        !self.table_gone
            && (self.feed.is_some() || self.query.as_deref().is_some_and(octa::sql::is_mutation))
    }

    /// See the field. The query itself runs on: it reads the workspace.
    pub(crate) fn table_gone(&mut self) {
        self.table_gone = true;
        if let Some((feed, ..)) = self.feed.as_mut() {
            feed.tx = None;
        }
    }

    /// Whether this is a query (not just a copy), for the Cancel button.
    pub(crate) fn runs_query(&self) -> bool {
        self.query.is_some()
    }

    /// Stop it: no more rows for the copy, the libraries' fetches stopped,
    /// and the query interrupted.
    pub(crate) fn cancel(&mut self) {
        if let Some((feed, ..)) = self.feed.as_mut() {
            feed.tx = None;
        }
        if let Some((stop, _)) = &self.prepare {
            stop.store(true, Ordering::Relaxed);
        }
        self.interrupt.interrupt();
    }

    /// The status bar's entry, for a job that reaches libraries: those can
    /// take long (a connection, a fetch), unlike a local query.
    pub(crate) fn library_task(&self) -> Option<&crate::app::state::DbLoadJob> {
        self.prepare.as_ref().map(|_| &self.task.load)
    }
}

impl Drop for SqlJob {
    /// The tab closed or Octa is exiting. An interrupt reaching an idle
    /// connection could stop its next query, so only a running one is.
    fn drop(&mut self) {
        if !self
            .task
            .load
            .finished
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.interrupt.interrupt();
        }
    }
}

impl OctaApp {
    /// Copy tab `tab_idx` into `data` when it is not there as it is now,
    /// then run `query` when given, in the background. The query's result
    /// lands in the editor that is active now.
    pub(crate) fn start_sql_job(&mut self, tab_idx: usize, query: Option<String>) {
        self.start_sql_job_with(tab_idx, query, None);
    }

    /// [`Self::start_sql_job`], and with `explain` the plan of that query in
    /// the active editor once `data` and the libraries it names are ready.
    /// The libraries of `query` (else of `explain`) are made reachable on the
    /// worker first: this is the one place the GUI connects them, and only
    /// because a query that names them was run or explained.
    pub(super) fn start_sql_job_with(
        &mut self,
        tab_idx: usize,
        query: Option<String>,
        explain: Option<String>,
    ) {
        self.start_sql_job_asked(tab_idx, query, explain, false);
    }

    /// [`Self::start_sql_job_with`]. `asked`: the same-source question was
    /// answered with Run anyway, so it is not asked again.
    pub(crate) fn start_sql_job_asked(
        &mut self,
        tab_idx: usize,
        query: Option<String>,
        explain: Option<String>,
        asked: bool,
    ) {
        // Library names work only with the Libraries button on, and Run asks
        // before joining libraries of one source (user, 2026-11-27). Both
        // here, where every GUI Run and Explain passes, instead of letting
        // DuckDB answer "Catalog does not exist".
        let named = query.clone().or_else(|| explain.clone());
        if let Some(q) = named.as_deref()
            && let Some(tab) = self.tabs.get(tab_idx)
        {
            let env = octa::sql::library::LibraryEnv::for_query(&self.settings, q, true, &[]);
            let refs = env.refs(q);
            if let Some(first) = refs.first() {
                if !tab.sql_libraries {
                    let msg = octa::i18n::t("library.off_error").replace("{name}", &first.library);
                    let tab = &mut self.tabs[tab_idx];
                    tab.sql.running_since = None;
                    tab.sql.error = Some(msg);
                    return;
                }
                if !asked && self.settings.confirm_same_source_libraries {
                    let groups = octa::sql::library::same_source::same_source_groups(&env, &refs);
                    if !groups.is_empty() {
                        let pane_id = tab.sql.id;
                        self.tabs[tab_idx].sql.running_since = None;
                        self.pending_same_source = Some(
                            crate::app::dialogs::library_same_source::PendingSameSource {
                                tab_idx,
                                pane_id,
                                query,
                                explain,
                                groups,
                            },
                        );
                        return;
                    }
                }
            }
        }
        let page_rows = self.settings.sql_result_page_rows;
        let readonly = self.is_readonly();
        let prepare = query.as_deref().or(explain.as_deref()).and_then(|q| {
            let env = octa::sql::library::LibraryEnv::for_query(&self.settings, q, true, &[]);
            octa::sql::library::Prepare::new(env, q)
        });
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        if tab.sql_job.is_some() {
            if query.is_some() {
                tab.sql.running_since = None;
                tab.sql.error = Some(octa::i18n::t("sql.busy"));
            }
            return;
        }
        ensure_workspace(tab);
        // A large tab's `data` is a view over its file: nothing to copy.
        let copy = if tab.large.is_some() {
            if let Err(e) = register_active_data(tab) {
                tab.sql.running_since = None;
                tab.sql.error = Some(format!("{e:#}"));
                return;
            }
            false
        } else {
            data_is_stale(tab)
        };
        if !copy && query.is_none() && prepare.is_none() {
            return;
        }
        let Some(ws) = tab.sql_workspace.as_ref() else {
            // `ensure_workspace` put the reason in the pane.
            tab.sql.running_since = None;
            return;
        };
        let (feed, data_feed) = if copy {
            let rows = slice_rows(tab.table.col_count());
            let (feed, rx) = SliceFeed::new(&tab.table, None, Default::default(), rows);
            let data_feed = DataFeed {
                columns: tab.table.columns.clone(),
                rows: rx,
            };
            (Some((feed, DataStamp::of(&tab.table))), Some(data_feed))
        } else {
            (None, None)
        };
        let job_query = query.as_ref().map(|sql| JobQuery {
            sql: sql.clone(),
            page_rows,
            slot: tab.sql.id,
        });
        let handles = prepare
            .as_ref()
            .map(|p| (p.stop.clone(), p.progress.clone()));
        match ws.run_job(data_feed, prepare, job_query) {
            Ok((work, interrupt)) => {
                if copy {
                    tab.sql_data_stamp = None;
                }
                let task = spawn_local_task(work);
                // The status bar's Cancel stops the fetches and the query,
                // as the result area's does.
                if let (Some((stop, _)), Ok(mut slot)) = (&handles, task.load.cancel.lock()) {
                    let stop = stop.clone();
                    let interrupt = interrupt.clone();
                    *slot = Some(Box::new(move || {
                        stop.store(true, Ordering::Relaxed);
                        interrupt.interrupt();
                    }));
                }
                let pane_id = tab.sql.id;
                tab.sql_job = Some(SqlJob {
                    pane_id: query.is_some().then_some(tab.sql.id),
                    query,
                    started: std::time::Instant::now(),
                    readonly,
                    feed,
                    task,
                    interrupt,
                    then_explain: explain.map(|q| (pane_id, q)),
                    table_gone: false,
                    prepare: handles,
                });
            }
            Err(e) => {
                tab.sql.running_since = None;
                tab.sql.error = Some(format!("{e:#}"));
            }
        }
    }

    /// Tab `idx` took over a closed tab's editors, and with them a workspace
    /// still set up for that tab: its `data` and its copies of the other tabs
    /// are brought into line with where it is now.
    pub(crate) fn rehome_sql_workspace(&mut self, idx: usize) {
        let tab = &mut self.tabs[idx];
        tab.sql_other_tabs = None;
        // Matches no set of tabs, so the panel registers the others anew.
        tab.sql_auto_register_sig = "moved".to_string();
        if tab.table.col_count() > 0 {
            self.start_sql_job(idx, None);
        } else if let Some(ws) = tab.sql_workspace.as_mut() {
            // No table here: the closed one must not linger as `data`.
            let _ = ws.remove_table("data");
            Self::prune_inspector_cache(tab);
        }
    }

    /// Stop the active tab's local query or copy.
    pub(super) fn cancel_local_sql(&mut self) {
        if let Some(job) = self.tabs[self.active_tab].sql_job.as_mut() {
            job.cancel();
        }
    }

    /// Once per frame: feed every copy and land every finished job.
    pub(crate) fn drive_sql_jobs(&mut self, ctx: &egui::Context) {
        for idx in 0..self.tabs.len() {
            let tab = &mut self.tabs[idx];
            let Some(job) = tab.sql_job.as_mut() else {
                continue;
            };
            if let Some((_, progress)) = &job.prepare {
                let now = progress.lock().map(|p| p.clone()).unwrap_or_default();
                job.task.load.hint = if now.is_empty() {
                    octa::i18n::t("sql.running")
                        .trim_end_matches(':')
                        .to_string()
                } else {
                    now
                };
            }
            if let Some((feed, stamp)) = job.feed.as_mut() {
                if *stamp.rows() == RowsStamp::of(&tab.table) {
                    feed.feed(&tab.table);
                } else {
                    // Another table now: stop, `data` stays as it was.
                    feed.tx = None;
                }
            }
            let done = match job.task.poll() {
                TaskPoll::Pending => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                    continue;
                }
                TaskPoll::Ready(done) => done,
                // The worker panicked.
                TaskPoll::Failed(e) => RunDone {
                    copied: job.feed.as_ref().map(|_| Err(e.clone())),
                    query: job.query.as_ref().map(|_| Err(e)),
                    libraries: Vec::new(),
                    ran: None,
                    pushed: Vec::new(),
                },
                TaskPoll::Cancelled => RunDone {
                    copied: None,
                    query: job
                        .query
                        .as_ref()
                        .map(|_| Err(octa::i18n::t("pushdown.stopped"))),
                    libraries: Vec::new(),
                    ran: None,
                    pushed: Vec::new(),
                },
            };
            let job = tab.sql_job.take().expect("borrowed above");
            let table_gone = job.table_gone;
            self.land_sql_job(ctx, idx, job, done);
            if table_gone {
                // It moved with its editor and kept the workspace busy, so
                // the hand-over could not bring `data` into line. Now it can.
                self.rehome_sql_workspace(idx);
            }
        }
    }

    fn land_sql_job(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        mut job: SqlJob,
        mut done: RunDone,
    ) {
        if let Some(Ok(_)) = &done.copied {
            let notes = super::renamed_notes("data", &self.tabs[idx].table.columns);
            super::say_notes(&mut self.status_message, &notes);
        }
        let tab = &mut self.tabs[idx];
        let feed = job.feed.take();
        let grouped = octa::sql::library_pushed(&done.libraries);
        let notes = land_libraries(tab, std::mem::take(&mut done.libraries));
        let stopped = job
            .prepare
            .as_ref()
            .is_some_and(|(stop, _)| stop.load(Ordering::Relaxed));
        if let Some((pane_id, query)) = job.then_explain.take() {
            let copied = match &done.copied {
                Some(Err(e)) => Err(anyhow::anyhow!("{e}")),
                _ if stopped => Err(anyhow::anyhow!(octa::i18n::t("pushdown.stopped"))),
                _ => Ok(()),
            };
            if copied.is_ok()
                && let (Some(ws), Some((_, stamp))) = (tab.sql_workspace.as_mut(), feed.as_ref())
                && let Some(Ok(rows)) = &done.copied
            {
                ws.note_active_table(*rows);
                tab.sql_data_stamp = Some(stamp.clone());
            }
            // Parts that ran on their servers are planned as DuckDB reads
            // their answers.
            let planned = copied
                .and_then(|()| match tab.sql_workspace.as_mut() {
                    Some(ws) => {
                        let plan = ws.explain(done.ran.as_deref().unwrap_or(&query));
                        ws.drop_pushed(&done.pushed);
                        plan
                    }
                    None => Err(anyhow::anyhow!(octa::i18n::t("errs.ws_gone"))),
                })
                .map_err(|e| with_notes(e, &notes));
            if let Some(pane) = tab.sql_pane_by_id_mut(pane_id) {
                super::explain::show_planned(pane, planned);
            }
            return;
        }
        match done.copied {
            Some(Ok(rows)) => {
                if let Some(ws) = tab.sql_workspace.as_mut() {
                    ws.note_active_table(rows);
                }
                tab.sql_data_stamp = feed.map(|(_, stamp)| stamp);
            }
            Some(Err(e)) => {
                // A copy stopped because the table changed is no error: the
                // next Run copies the table as it is then.
                let changed =
                    feed.is_some_and(|(_, stamp)| *stamp.rows() != RowsStamp::of(&tab.table));
                let message = if changed {
                    // Only a Run is told: the copy on panel open just waits
                    // for the next one.
                    job.pane_id.map(|_| octa::i18n::t("sql.copy_changed"))
                } else {
                    Some(e)
                };
                let id = job.pane_id.unwrap_or(tab.sql.id);
                if let (Some(message), Some(pane)) = (message, tab.sql_pane_by_id_mut(id)) {
                    pane.running_since = None;
                    pane.error = Some(message);
                }
            }
            None => {}
        }
        let (Some(pane_id), Some(query), Some(mut outcome)) =
            (job.pane_id, job.query.take(), done.query)
        else {
            if let Some(ws) = self.tabs[idx].sql_workspace.as_ref() {
                ws.drop_pushed(&done.pushed);
            }
            return;
        };
        // A library that could not be used is why the query cannot find its
        // table: say that first.
        if let Err(e) = &mut outcome
            && !notes.is_empty()
        {
            *e = format!("{}\n{e}", notes.join("\n"));
        }
        // The result goes to the editor that ran it, wherever it is now.
        let tab = &mut self.tabs[idx];
        let active = tab.sql_active_pane;
        let slot = if tab.sql.id == pane_id {
            Some(active)
        } else {
            (0..tab.sql_panes.len()).find(|&i| i != active && tab.sql_panes[i].id == pane_id)
        };
        let Some(slot) = slot else {
            if let Some(ws) = tab.sql_workspace.as_ref() {
                ws.drop_pushed(&done.pushed);
            }
            return;
        };
        tab.activate_sql_pane(slot);
        // A result replaces the one a write-back would write, and the
        // answers that one read go. A failed run leaves both as they were
        // and needs its own answers no more.
        let gone = if outcome.is_ok() {
            tab.sql.ran_as = done.ran.take();
            std::mem::replace(&mut tab.sql.pushed, std::mem::take(&mut done.pushed))
        } else {
            std::mem::take(&mut done.pushed)
        };
        if let Some(ws) = tab.sql_workspace.as_ref() {
            ws.drop_pushed(&gone);
        }
        if !grouped.is_empty() && outcome.is_ok() {
            self.status_message = Some((
                grouped
                    .iter()
                    .map(|t| octa::i18n::t("library.pushed").replace("{table}", t))
                    .collect::<Vec<_>>()
                    .join("\n"),
                std::time::Instant::now(),
            ));
        }
        let tab = &mut self.tabs[idx];
        tab.sql.running_since = None;
        tab.sql.last_duration_ms = Some(job.started.elapsed().as_millis() as u64);
        let refuse_write = if job.table_gone {
            Some(octa::i18n::t("sql.write_table_gone"))
        } else {
            job.readonly.then(|| octa::i18n::t("db.tab_readonly_note"))
        };
        self.land_sql_query(ctx, idx, query, job.started, refuse_write, outcome);
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.activate_sql_pane(active);
        }
    }
}

/// Take in what a job's prepare did for the libraries its query named. A
/// table the row cap cut raises the tab's banner, since a result built on it
/// may be short. Returns the notes of the libraries that could not be used.
pub(super) fn land_libraries(
    tab: &mut TabState,
    landed: Vec<octa::sql::library::LibraryLanded>,
) -> Vec<String> {
    if landed.is_empty() {
        return Vec::new();
    }
    let notes = octa::sql::library_notes(&landed);
    let cut: Vec<String> = landed
        .iter()
        .flat_map(|l| &l.cut)
        .map(|(table, rows)| {
            octa::i18n::t("library.cut")
                .replace("{table}", table)
                .replace("{rows}", &rows.to_string())
        })
        .collect();
    if !cut.is_empty() {
        tab.parse_error_banner = Some(cut.join("\n"));
    }
    if let Some(ws) = tab.sql_workspace.as_mut() {
        ws.note_libraries(landed);
    }
    // A library table described before its library was set up said so; now
    // it can be described.
    tab.sql_inspector_cache
        .retain(|k, _| !matches!(k, super::InspectorTarget::LibraryTable { .. }));
    notes
}

fn with_notes(e: anyhow::Error, notes: &[String]) -> anyhow::Error {
    if notes.is_empty() {
        e
    } else {
        e.context(notes.join("\n"))
    }
}

/// Whether `data` must be copied again before a query reads it: never
/// copied, removed in the workspace list, or the table changed since.
pub(super) fn data_is_stale(tab: &TabState) -> bool {
    if tab.table.col_count() == 0 {
        return false;
    }
    let registered = tab
        .sql_workspace
        .as_ref()
        .is_some_and(|ws| ws.list_tables().iter().any(|t| t.sql_name == "data"));
    !registered || tab.sql_data_stamp.as_ref() != Some(&DataStamp::of(&tab.table))
}
