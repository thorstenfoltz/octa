//! Copy / move / delete a cloud object or folder, from the cloud sidebar's
//! context menu.
//!
//! All three share one dialog because they share one decision: which object,
//! and (for copy/move) where to. The work itself is
//! [`octa::cloud::ops`], the same code the MCP tools and `octa --cloud-copy`
//! run, so the three surfaces cannot drift apart.
//!
//! The transfer runs on a worker thread (network, and credential resolution
//! may shell out to a cloud CLI); the dialog polls a result slot per frame,
//! like the database copy dialog next door.

use std::sync::{Arc, Mutex};

use eframe::egui;
use egui::RichText;

use octa::cloud::ops::{TransferPlan, Watch};
use octa::cloud::{self, CloudConnection, TransferReport};
use octa::i18n::t;
use octa::ui::settings::{
    DialogSize, dialog_header, draw_result_message, remember_dialog_rect, size_dialog_window,
};
use octa::ui::status_bar::human_size;

use super::super::cloud_browser::CloudSelection;
use super::super::cloud_tree::CloudObjOp;
use super::super::state::OctaApp;
use super::big_copy;

/// Where a copy lands by default on `target`, a connection other than the
/// source's: its start folder, with the source's own name, so an S3 key is
/// not taken as a path on an SFTP server. A folder or several sources go
/// into that folder. An account-level target keeps `fallback`, since only
/// the user knows which of its buckets is meant.
fn suggest_target_key(
    target: &octa::cloud::CloudConnection,
    first_key: &str,
    folder: bool,
    batch: bool,
    fallback: &str,
) -> String {
    if target.account_level {
        return fallback.to_string();
    }
    let root = super::super::cloud_browser::root_prefix(target);
    let root = match root.trim_matches('/') {
        "" => String::new(),
        r => format!("{r}/"),
    };
    if batch {
        return root;
    }
    let name = first_key
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    format!("{root}{name}{}", if folder { "/" } else { "" })
}

/// Shared slot the worker writes its outcome into.
type TransferSlot = Arc<Mutex<Option<TransferEnd>>>;

pub(crate) struct TransferEnd {
    /// How many sources, from the first, are finished.
    pub(crate) finished: usize,
    pub(crate) outcome: Result<TransferReport, String>,
}

pub(crate) struct CloudTransferState {
    pub(crate) size: DialogSize,
    pub(crate) op: CloudObjOp,
    /// What the operation applies to: one object, one folder, or the whole
    /// batch the user had selected when they right-clicked.
    pub(crate) srcs: Vec<CloudSelection>,
    /// The name each source gets in the destination folder of a batch. Fixed
    /// when the window opens, so a batch that stopped and is run again gives
    /// the rest the names they would have had.
    pub(crate) names: Vec<String>,
    /// Several sources were picked, which forces the destination to be a
    /// folder, also once only one of them is left to do.
    pub(crate) batch: bool,
    /// Human-readable source: the URL for one, a count for several.
    pub(crate) src_label: String,
    /// Destination connection (copy / move only).
    pub(crate) tgt_conn_id: String,
    /// Destination key, pre-filled with the source's.
    pub(crate) tgt_key: String,
    /// The pre-fill for the source's own connection, restored when the user
    /// picks it again.
    pub(crate) src_prefill: String,
    /// The user typed into the destination: picking another connection no
    /// longer replaces it.
    pub(crate) tgt_key_edited: bool,
    /// Looking at both sides before the start.
    pub(crate) check: Option<Check>,
    /// The summary waiting for a yes, and the target it was made for.
    pub(crate) plan: Option<(TransferPlan, Target)>,
    pub(crate) job: Option<Job>,
    pub(crate) result_msg: Option<(bool, String)>,
}

/// Work running for a window.
pub(crate) struct Job {
    slot: TransferSlot,
    watch: Arc<Watch>,
    started: std::time::Instant,
    /// What there is to do in all; a delete is not looked at before.
    plan: Option<TransferPlan>,
}

impl Job {
    /// Since when it runs, once that is long and nobody has stopped it.
    pub(crate) fn long_since(&self) -> Option<std::time::Instant> {
        (!self.watch.stopping() && big_copy::ran_long(self.started)).then_some(self.started)
    }
}

/// The connection and the path a summary was made for.
type Target = (String, String);
type CheckSlot = Arc<Mutex<Option<Result<TransferPlan, String>>>>;

pub(crate) struct Check {
    target: Target,
    slot: CheckSlot,
}

impl CloudTransferState {
    fn target(&self) -> Target {
        (self.tgt_conn_id.clone(), self.tgt_key.clone())
    }

    /// Move a finished worker's outcome into the window, naming the
    /// connections to list again. False while it runs.
    fn take_result(&mut self, refresh: &mut Vec<String>) -> bool {
        let end = self
            .job
            .as_ref()
            .and_then(|job| job.slot.lock().ok().and_then(|mut g| g.take()));
        let Some(end) = end else {
            return false;
        };
        self.job = None;
        let touched = match &end.outcome {
            Ok(report) => !report.stopped || report.objects > 0,
            Err(_) => end.finished > 0,
        };
        // Both ends can have changed (a move empties the source folder), and
        // a batch can span connections.
        if touched {
            let ids = self.srcs.iter().map(|s| &s.conn_id);
            for id in std::iter::once(&self.tgt_conn_id).chain(ids) {
                if !refresh.contains(id) {
                    refresh.push(id.clone());
                }
            }
        }
        if end.outcome.as_ref().map_or(true, |r| r.stopped) {
            self.drop_finished(end.finished);
            if self.batch {
                self.src_label = format!("{} {}", self.srcs.len(), t("dialog.selected"));
            }
        }
        let count = |key: &str, n: usize| t(key).replace("{n}", &n.to_string());
        self.result_msg = Some(match end.outcome {
            Ok(report) if report.stopped => (true, count("big_copy.stopped_files", report.objects)),
            Ok(report) => {
                let mut msg = count("dialog.clt_done", report.objects);
                if report.skipped > 0 {
                    msg.push(' ');
                    msg.push_str(&count("dialog.clt_skipped", report.skipped));
                }
                (true, msg)
            }
            Err(e) => (false, e),
        });
        true
    }

    /// True when the single source is a folder (a batch is always files:
    /// folders are never part of the tree's selection).
    fn is_folder(&self) -> bool {
        !self.batch && cloud::is_prefix(&self.srcs[0].key)
    }

    /// Take the sources already done off the list. A move has deleted them,
    /// so running the rest again would stop at the first of them.
    fn drop_finished(&mut self, finished: usize) {
        self.srcs.drain(..finished);
        self.names.drain(..finished);
    }
}

impl OctaApp {
    /// Entry from the cloud tree's context menu. `srcs` is one object, one
    /// folder, or the whole selection the user had highlighted.
    pub(crate) fn open_cloud_transfer(&mut self, srcs: Vec<CloudSelection>, op: CloudObjOp) {
        let Some(first) = srcs.first().cloned() else {
            return;
        };
        // One at a time: the running one stays, and comes into view.
        if let Some(open) = &mut self.cloud_transfer_dialog
            && open.job.is_some()
        {
            open.size = DialogSize::Normal;
            return;
        }
        let Some(conn) = self.find_cloud_conn(&first.conn_id) else {
            return;
        };
        // An account-level connection has no fixed bucket: the tree qualifies
        // its keys as `<bucket>/<key>`, so the label (and later the provider)
        // has to be derived through `bind_bucket` rather than from `conn`
        // directly, whose `bucket` is empty.
        let (bound, sub) = super::super::cloud_browser::bind_bucket(&conn, &first.key);
        let src_label = if srcs.len() > 1 {
            format!("{} {}", srcs.len(), t("dialog.selected"))
        } else {
            format!("{}://{}/{}", bound.kind.scheme(), bound.bucket, sub)
        };
        // Prefill the destination: the source key for a single object, its
        // parent folder for a batch (which must land in a folder anyway).
        let tgt_key = if srcs.len() > 1 {
            super::super::cloud_browser::parent_folder(&first.key)
        } else {
            first.key.clone()
        };
        // Default target is the connection the sources came from: "copy this
        // next to itself" is the common case, and the combo makes another one
        // one click away.
        self.cloud_transfer_dialog = Some(CloudTransferState {
            size: DialogSize::Normal,
            op,
            tgt_conn_id: first.conn_id.clone(),
            src_prefill: tgt_key.clone(),
            tgt_key,
            tgt_key_edited: false,
            names: cloud::ops::names_in_folder(srcs.iter().map(|s| s.key.as_str())),
            batch: srcs.len() > 1,
            check: None,
            plan: None,
            srcs,
            src_label,
            job: None,
            result_msg: None,
        });
    }

    /// The write gate, checked before anything is spawned: the connection's own
    /// `allow_writes`. Same rule as saving back to a cloud tab and as the
    /// assistant's cloud writes, so one switch per connection governs every
    /// surface.
    pub(crate) fn cloud_op_blocked(&self, conn_id: &str) -> Option<String> {
        match self.find_cloud_conn(conn_id) {
            Some(c) if !c.kind.writable() => Some(t("greyed.hf_read_only")),
            Some(c) if c.allow_writes => None,
            Some(c) => Some(t("cloud.conn_writes_off").replace("{name}", &c.name)),
            None => Some(t("cloud.open_failed")),
        }
    }

    /// What the window asks for, checked and with every connection resolved.
    /// `None` leaves the reason in the window. Done on the UI thread, so a
    /// worker only carries owned data.
    fn transfer_request(&self, st: &mut CloudTransferState) -> Option<Request> {
        let first = st.srcs.first().cloned()?;
        // The destination is what gets written; for a delete that is the
        // sources' own connection.
        let write_conn = if st.op == CloudObjOp::Delete {
            first.conn_id.clone()
        } else {
            st.tgt_conn_id.clone()
        };
        // A move deletes at its sources, and a batch can span connections.
        let blocked = self.cloud_op_blocked(&write_conn).or_else(|| {
            (st.op != CloudObjOp::Copy)
                .then(|| {
                    st.srcs
                        .iter()
                        .find_map(|s| self.cloud_op_blocked(&s.conn_id))
                })
                .flatten()
        });
        if let Some(msg) = blocked {
            st.result_msg = Some((false, msg));
            return None;
        }
        let Some(tgt_conn) = self.find_cloud_conn(&write_conn) else {
            st.result_msg = Some((false, t("cloud.open_failed")));
            return None;
        };
        let tgt_key_raw = st.tgt_key.trim().to_string();
        if st.op != CloudObjOp::Delete {
            if tgt_key_raw.is_empty() {
                st.result_msg = Some((false, t("dialog.clt_need_key")));
                return None;
            }
            // A folder source, or several sources at once, needs a folder
            // destination: otherwise every object would be written onto the
            // same single key.
            if (st.is_folder() || st.batch) && !tgt_key_raw.ends_with('/') {
                st.result_msg = Some((false, t("dialog.clt_need_folder_target")));
                return None;
            }
        }
        // `bind_bucket` because an account-level connection has an empty
        // `bucket` while its keys carry the bucket name: without it the
        // provider addresses nothing.
        let mut sources: Vec<(CloudConnection, String, String)> = Vec::new();
        for (s, name) in st.srcs.iter().zip(&st.names) {
            let Some(conn) = self.find_cloud_conn(&s.conn_id) else {
                st.result_msg = Some((false, t("cloud.open_failed")));
                return None;
            };
            let (bound, key) = super::super::cloud_browser::bind_bucket(&conn, &s.key);
            sources.push((bound, key, name.clone()));
        }
        let (tgt_conn, tgt_key) = super::super::cloud_browser::bind_bucket(&tgt_conn, &tgt_key_raw);
        st.result_msg = None;
        Some(Request {
            op: st.op,
            batch: st.batch,
            sources,
            tgt_conn,
            tgt_key,
            settings: self.settings.clone(),
        })
    }

    /// Look at both sides first. What comes back starts the work, or shows
    /// the summary when there is something to know before.
    fn spawn_transfer_check(&self, st: &mut CloudTransferState, ctx: &egui::Context) {
        let Some(request) = self.transfer_request(st) else {
            return;
        };
        let slot: CheckSlot = Arc::new(Mutex::new(None));
        st.check = Some(Check {
            target: st.target(),
            slot: slot.clone(),
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut total = TransferPlan::default();
            let moving = request.op == CloudObjOp::Move;
            let outcome = request
                .each(|job| {
                    if let Some((dst, dest)) = job.to {
                        total.add(&cloud::ops::plan(job.src, job.key, dst, dest, moving)?);
                    }
                    Ok(true)
                })
                .map(|()| total)
                .map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            ctx.request_repaint();
        });
    }

    fn spawn_cloud_transfer(&self, st: &mut CloudTransferState, ctx: &egui::Context) {
        let Some(request) = self.transfer_request(st) else {
            return;
        };
        let slot: TransferSlot = Arc::new(Mutex::new(None));
        let watch = Arc::new(Watch::default());
        st.job = Some(Job {
            slot: slot.clone(),
            watch: watch.clone(),
            started: std::time::Instant::now(),
            plan: st.plan.take().map(|(plan, _)| plan),
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut finished = 0;
            let mut total = TransferReport {
                server_side: true,
                ..Default::default()
            };
            let outcome = request
                .each(|job| {
                    let report = match job.to {
                        None => cloud::ops::delete_watched(job.src, job.key, job.parallel, &watch)?,
                        Some((dst, dest)) => {
                            let f = if request.op == CloudObjOp::Move {
                                cloud::ops::move_watched
                            } else {
                                cloud::ops::copy_watched
                            };
                            f(job.src, job.key, dst, dest, job.parallel, &watch)?
                        }
                    };
                    total.objects += report.objects;
                    total.bytes += report.bytes;
                    total.server_side &= report.server_side;
                    total.skipped += report.skipped;
                    total.stopped = report.stopped;
                    if !report.stopped {
                        finished += 1;
                    }
                    Ok(!report.stopped)
                })
                .map(|()| total)
                .map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(TransferEnd { finished, outcome });
            }
            ctx.request_repaint();
        });
    }

    /// Take the closed windows whose work has come to its end: what became of it
    /// goes into the status bar, and the trees are read again.
    pub(crate) fn poll_closed_transfers(&mut self, ctx: &egui::Context) {
        let mut refresh = Vec::new();
        let mut ended = Vec::new();
        self.closed_transfers.retain_mut(|st| {
            let running = !st.take_result(&mut refresh);
            if !running {
                ended.extend(st.result_msg.take());
            }
            running
        });
        for (_, msg) in ended {
            self.status_message = Some((msg, std::time::Instant::now()));
        }
        for id in refresh {
            self.refresh_cloud_conn(ctx, id);
        }
    }

    /// Stop what a window is doing, and `close` it or leave it open.
    pub(crate) fn end_transfer(&mut self, st: CloudTransferState, close: bool) {
        if close {
            self.cancel_transfer(st);
            return;
        }
        if let Some(job) = &st.job {
            job.watch.stop();
        }
        self.cloud_transfer_dialog = Some(st);
    }

    /// Close a window, which stops what it is doing. It is kept until the
    /// worker is done, for its outcome.
    pub(crate) fn cancel_transfer(&mut self, st: CloudTransferState) {
        if let Some(job) = &st.job {
            job.watch.stop();
            self.status_message = Some((t("big_copy.stopping"), std::time::Instant::now()));
            self.closed_transfers.push(st);
        }
    }
}

/// One window's work, ready for a worker thread.
struct Request {
    op: CloudObjOp,
    batch: bool,
    /// Connection, key, and the name it gets in a batch's folder.
    sources: Vec<(CloudConnection, String, String)>,
    tgt_conn: CloudConnection,
    tgt_key: String,
    settings: octa::ui::settings::AppSettings,
}

/// One source of a [`Request`].
struct SourceJob<'a> {
    src: &'a dyn cloud::CloudProvider,
    key: &'a str,
    /// Where it goes; nowhere for a delete.
    to: Option<(&'a dyn cloud::CloudProvider, &'a str)>,
    parallel: usize,
}

impl Request {
    /// Hand every source to `work`, until it says no.
    fn each(&self, mut work: impl FnMut(SourceJob) -> anyhow::Result<bool>) -> anyhow::Result<()> {
        let open = |conn: &CloudConnection| {
            let creds = octa::ui::settings::cloud_secrets::resolve_creds(conn, &self.settings);
            cloud::build_provider(conn, &creds)
        };
        // Built once and reused for every source: a batch of fifty objects
        // should not open fifty clients.
        let dst = match self.op {
            CloudObjOp::Delete => None,
            _ => Some(open(&self.tgt_conn)?),
        };
        for (src_conn, key, name) in &self.sources {
            let src = open(src_conn)?;
            // Each connection's own number, else Settings; a copy between two
            // goes at the pace of the stricter one.
            let default = self.settings.cloud_download_concurrency;
            let parallel = src_conn.parallel_or(default);
            // Several sources keep their own names side by side under the
            // target folder; a single one goes exactly where the user typed.
            let dest = match self.batch {
                true => cloud::ops::dest_in_folder(&self.tgt_key, name),
                false => self.tgt_key.clone(),
            };
            let go_on = work(SourceJob {
                src: src.as_ref(),
                key,
                to: dst.as_deref().map(|d| (d, dest.as_str())),
                parallel: match dst {
                    None => parallel,
                    Some(_) => parallel.min(self.tgt_conn.parallel_or(default)),
                },
            })?;
            if !go_on {
                break;
            }
        }
        Ok(())
    }
}

pub(crate) fn render_cloud_transfer_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.cloud_transfer_dialog.is_none() {
        return;
    }
    let mut stop = false;
    let mut close = false;
    let mut run = false;
    let mut refresh: Vec<String> = Vec::new();
    let mut st = app.cloud_transfer_dialog.take().unwrap();
    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;

    st.take_result(&mut refresh);
    // A summary holds for the target it was made for.
    let target = st.target();
    if st.plan.as_ref().is_some_and(|(_, of)| *of != target) {
        st.plan = None;
    }
    let mut start = false;
    let looked = st
        .check
        .as_ref()
        .and_then(|c| Some((c.slot.lock().ok()?.take()?, c.target == target)));
    if let Some((outcome, current)) = looked {
        st.check = None;
        match outcome {
            Err(e) => st.result_msg = Some((false, e)),
            Ok(_) if !current => {}
            Ok(plan) => {
                start = !big_copy::asks_files(&plan, &app.settings);
                st.plan = Some((plan, target));
            }
        }
    }
    let checking = st.check.is_some();
    let running = st.job.is_some();
    let deleting = st.op == CloudObjOp::Delete;

    let dialog_id = egui::Id::new("octa_cloud_transfer_dialog");
    let window = egui::Window::new("octa_cloud_transfer")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(460.0)
            .default_height(240.0)
            .min_width(360.0)
            .min_height(180.0)
    });

    let inner = window.show(ctx, |ui| {
        let title = match st.op {
            CloudObjOp::Copy => "dialog.clt_title_copy",
            CloudObjOp::Move => "dialog.clt_title_move",
            CloudObjOp::Delete => "dialog.clt_title_delete",
        };
        if dialog_header(
            ui,
            "cloud_transfer_header",
            RichText::new(t(title)),
            &mut size,
        ) {
            close = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("cloud_transfer_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                // Outcome above the buttons, on its own row: a provider error
                // is long, and inside the horizontal row below it would run off
                // the edge unwrapped.
                if let Some((ok, msg)) = &st.result_msg {
                    draw_result_message(ui, *ok, msg);
                    ui.add_space(4.0);
                }
                if let Some(job) = &st.job {
                    let (files, bytes) = job.watch.so_far();
                    let n = |n: usize| octa::ui::status_bar::format_number(n);
                    ui.label(match &job.plan {
                        // Listed a moment earlier, so what is done can be a
                        // little more than there was.
                        Some(p) => t("big_copy.files_done")
                            .replace("{n}", &n(files.min(p.objects)))
                            .replace("{total}", &n(p.objects))
                            .replace("{size}", &human_size(bytes.min(p.bytes)))
                            .replace("{total_size}", &human_size(p.bytes)),
                        None => t("big_copy.files_count").replace("{n}", &n(files)),
                    });
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(250));
                } else if let Some((plan, _)) = &st.plan {
                    let limit = big_copy::files_limit(&app.settings);
                    big_copy::draw_summary(ui, &big_copy::file_lines(plan), &limit);
                }
                octa::ui::control_row::control_line(ui, |ui| {
                    let go = match st.op {
                        _ if st.plan.is_some() => t("big_copy.start"),
                        CloudObjOp::Copy => t("cloud.copy_to"),
                        CloudObjOp::Move => t("cloud.move_to"),
                        CloudObjOp::Delete => t("common.delete"),
                    };
                    let btn = egui::Button::new(if deleting {
                        RichText::new(go).color(egui::Color32::from_rgb(0xd9, 0x53, 0x4f))
                    } else {
                        RichText::new(go)
                    });
                    let mut btn = ui.add_enabled(!running && !checking, btn);
                    if st.plan.is_some() {
                        btn = btn.on_hover_text(t("big_copy.start_hint"));
                    }
                    if btn.clicked() {
                        run = true;
                    }
                    if running || checking {
                        ui.spinner();
                        ui.label(match checking {
                            true => t("big_copy.checking"),
                            false => t("dialog.dbc_running"),
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(job) = &st.job {
                            let stopping = job.watch.stopping();
                            if big_copy::stop_button(ui, stopping, "big_copy.stop_files_hint") {
                                stop = true;
                            }
                            return;
                        }
                        // "Cancel" means "I changed my mind"; once the copy
                        // has actually run there is nothing left to cancel, so
                        // the same button becomes "Done".
                        let label = if st.result_msg.is_some() {
                            t("common.done")
                        } else {
                            t("common.cancel")
                        };
                        if ui.button(label).clicked() {
                            close = true;
                        }
                    });
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::Grid::new("cloud_transfer_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    octa::ui::control_row::pin_control_height(ui);
                    ui.label(t("dialog.clt_source"));
                    ui.monospace(&st.src_label);
                    ui.end_row();

                    if st.is_folder() || st.batch {
                        ui.label("");
                        // A batch and a folder share the same consequence for
                        // the destination: it has to be a folder, and every
                        // object goes into it.
                        ui.label(
                            RichText::new(if st.batch {
                                t("dialog.clt_need_folder_target")
                            } else {
                                t("dialog.clt_folder_note")
                            })
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                        );
                        ui.end_row();
                    }

                    if !deleting {
                        ui.label(t("dialog.clt_target_conn"));
                        let selected = app
                            .settings
                            .cloud_connections
                            .iter()
                            .find(|c| c.id == st.tgt_conn_id)
                            .map(|c| c.name.clone())
                            .unwrap_or_else(|| t("dialog.dbc_pick"));
                        egui::ComboBox::from_id_salt("cloud_transfer_target")
                            .selected_text(selected)
                            .width(240.0)
                            .show_ui(ui, |ui| {
                                for c in app.settings.cloud_connections.iter() {
                                    let mut label = format!("{} ({})", c.name, c.kind.scheme());
                                    if !c.allow_writes {
                                        label.push_str(&format!("  [{}]", t("db.copy_writes_off")));
                                    }
                                    if ui.selectable_label(st.tgt_conn_id == c.id, label).clicked()
                                        && st.tgt_conn_id != c.id
                                    {
                                        st.tgt_conn_id = c.id.clone();
                                        if !st.tgt_key_edited {
                                            st.tgt_key = if st.srcs[0].conn_id == c.id {
                                                st.src_prefill.clone()
                                            } else {
                                                suggest_target_key(
                                                    c,
                                                    &st.srcs[0].key,
                                                    st.is_folder(),
                                                    st.batch,
                                                    &st.src_prefill,
                                                )
                                            };
                                        }
                                    }
                                }
                            });
                        ui.end_row();

                        ui.label(t("dialog.clt_target_key"));
                        ui.vertical(|ui| {
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut st.tgt_key)
                                        .desired_width(280.0)
                                        .font(egui::TextStyle::Monospace),
                                )
                                .changed()
                            {
                                st.tgt_key_edited = true;
                            }
                            // Where that actually lands, resolved the same way
                            // the transfer will resolve it. An account-level
                            // connection expects `<bucket>/<key>` while a
                            // bucket-scoped one does not, and the prefill comes
                            // from the source: showing the result is cheaper
                            // than explaining the rule, and needs no wording.
                            if let Some(c) = app
                                .settings
                                .cloud_connections
                                .iter()
                                .find(|c| c.id == st.tgt_conn_id)
                            {
                                let (bound, key) =
                                    super::super::cloud_browser::bind_bucket(c, st.tgt_key.trim());
                                ui.label(
                                    RichText::new(format!(
                                        "{}://{}/{key}",
                                        bound.kind.scheme(),
                                        bound.bucket
                                    ))
                                    .monospace()
                                    .size(10.0)
                                    .color(ui.visuals().weak_text_color()),
                                );
                            }
                        });
                        ui.end_row();
                    }
                });

            if deleting {
                ui.add_space(8.0);
                ui.colored_label(
                    egui::Color32::from_rgb(0xd9, 0x53, 0x4f),
                    t(if st.is_folder() {
                        "dialog.clt_delete_folder_warn"
                    } else {
                        "dialog.clt_delete_warn"
                    }),
                );
            }
        });
    });

    if let Some(r) = &inner {
        remember_dialog_rect(ctx, dialog_id, size, r.response.rect);
    }
    st.size = size;

    if start || (run && (deleting || st.plan.is_some())) {
        app.spawn_cloud_transfer(&mut st, ctx);
    } else if run {
        app.spawn_transfer_check(&mut st, ctx);
    }
    for id in refresh {
        app.refresh_cloud_conn(ctx, id);
    }
    if !close && !stop {
        app.cloud_transfer_dialog = Some(st);
    } else if st.job.as_ref().is_some_and(|j| j.long_since().is_some()) {
        app.stop_ask = Some(big_copy::StopAsk::Files { close });
        app.cloud_transfer_dialog = Some(st);
    } else {
        app.end_transfer(st, close);
    }
}

#[cfg(test)]
#[path = "cloud_transfer_tests.rs"]
mod tests;
