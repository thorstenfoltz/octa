//! Opening a saved API endpoint as a tab.
//!
//! The same shape as `DbOpenResult::MetadataReady`: a worker thread produces a
//! whole `DataTable`, pushes it onto a slot, and the UI thread drains the slot
//! once per frame and builds a detached tab from it. No path, no reader, no
//! format registry - `FormatReader` takes a `&Path`, and an endpoint is not one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use octa::api::{ApiConnection, client};
use octa::i18n::t;
use octa::ui::settings::api_secrets;

use super::file_io::open_order::Open;
use super::state::OctaApp;

/// Which endpoint a tab came from, so Refresh knows what to re-run. The
/// two-field mirror of `CloudOrigin`.
#[derive(Debug, Clone)]
pub(crate) struct ApiOrigin {
    pub(crate) conn_id: String,
    pub(crate) path: Option<String>,
}

/// An endpoint being read, for the status bar to name and to stop.
pub(crate) struct ApiRead {
    pub(crate) hint: String,
    source: String,
    cancel: Arc<AtomicBool>,
    /// The worker's task token, gone once its thread ends.
    alive: Weak<()>,
}

/// A finished fetch, waiting for the UI thread.
pub(crate) enum ApiOpenResult {
    Ready {
        table: Box<octa::data::DataTable>,
        label: String,
        origin: ApiOrigin,
        /// Set when the read stopped on a limit rather than the last page.
        note: Option<String>,
        open: Open,
    },
    Failed {
        source: String,
        message: String,
    },
}

/// Each result with the flag Cancel sets, so one that arrives after all is
/// thrown away.
pub(crate) type ApiOpenSlot = Arc<Mutex<Vec<(Arc<AtomicBool>, ApiOpenResult)>>>;

impl OctaApp {
    /// Fetch `conn` on a worker thread and open the result as a tab.
    pub(crate) fn start_api_fetch(
        &mut self,
        conn: ApiConnection,
        path: Option<String>,
        ctx: &egui::Context,
    ) {
        let secret = api_secrets::get_api_secret(&conn.id, &self.settings);
        let slot = self.api_pending_open.clone();
        let ctx = ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let label = conn.tab_label(path.as_deref());
        let origin = ApiOrigin {
            conn_id: conn.id.clone(),
            path: path.clone(),
        };
        let source = super::refresh::api_source(&conn.id, path.as_deref());
        let task = self
            .long_tasks
            .start(octa::i18n::t("notify.task_api_fetch"));
        self.api_reads.retain(|r| r.alive.strong_count() > 0);
        self.api_reads.push(ApiRead {
            hint: t("api.fetching").replace("{name}", &conn.name),
            source: source.clone(),
            cancel: cancel.clone(),
            alive: Arc::downgrade(&task),
        });
        let open = self.begin_open(&source);
        std::thread::spawn(move || {
            let _task = task;
            let opts = client::FetchOptions {
                path,
                max_rows: None,
                max_pages: None,
            };
            let item = match client::fetch_table(&conn, secret.as_deref(), &opts, &cancel) {
                Ok(out) => {
                    let note = out.capped.then(|| {
                        t("api.capped")
                            .replace("{pages}", &out.pages.to_string())
                            .replace("{rows}", &out.table.row_count().to_string())
                    });
                    ApiOpenResult::Ready {
                        table: Box::new(out.table),
                        label,
                        origin,
                        note,
                        open,
                    }
                }
                // `{e:#}` not `{e}`: anyhow's plain Display shows only the
                // outermost context, which would drop the server's own reason.
                Err(e) => ApiOpenResult::Failed {
                    source,
                    message: t("api.fetch_failed").replace("{error}", &format!("{e:#}")),
                },
            };
            if let Ok(mut q) = slot.lock() {
                q.push((cancel, item));
            }
            ctx.request_repaint();
        });
    }

    /// The first endpoint still being read.
    pub(crate) fn busy_api_read(&self) -> Option<&ApiRead> {
        self.api_reads
            .iter()
            .find(|r| r.alive.strong_count() > 0 && !r.cancel.load(Ordering::Relaxed))
    }

    /// Stop the read the status bar names. Nothing of it is placed: a refresh
    /// that stopped halfway must not replace the rows the tab has. The worker
    /// ends on its own, after the request it is waiting for.
    pub(crate) fn cancel_api_read(&mut self) {
        let Some(read) = self.busy_api_read() else {
            return;
        };
        read.cancel.store(true, Ordering::Relaxed);
        let source = read.source.clone();
        self.fail_reload(&source);
    }

    /// Place any finished fetch. Called once per frame from the update loop.
    pub(crate) fn drain_api_pending_open(&mut self) {
        let drained = {
            let Ok(mut q) = self.api_pending_open.lock() else {
                return;
            };
            if q.is_empty() {
                return;
            }
            std::mem::take(&mut *q)
        };
        for (cancel, item) in drained {
            if cancel.load(Ordering::Relaxed) {
                continue;
            }
            match item {
                ApiOpenResult::Ready {
                    table,
                    label,
                    origin,
                    note,
                    open,
                } => self.place_open(open, |app| {
                    let mut new_tab = super::state::TabState::new(app.settings.default_search_mode);
                    new_tab.table = *table;
                    new_tab.custom_tab_label = Some(label);
                    if app.take_reload_slot(&super::refresh::api_source(
                        &origin.conn_id,
                        origin.path.as_deref(),
                    )) == super::refresh::ReloadSlot::Dropped
                    {
                        return;
                    }
                    new_tab.api_origin = Some(origin);
                    app.push_result_tab(new_tab);
                    // A partial read says so: a truncated table that looks
                    // complete is the failure mode worth shouting about.
                    if let Some(note) = note {
                        app.status_message = Some((note, std::time::Instant::now()));
                    }
                }),
                ApiOpenResult::Failed { source, message } => {
                    self.fail_reload(&source);
                    self.status_message = Some((message, std::time::Instant::now()));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "api_browser_tests.rs"]
mod tests;
