//! File -> Earlier versions on a cloud file, and the cloud tree's file menu:
//! the versions a bucket keeps when versioning is on (S3 versions, Azure
//! blob versions, Google Cloud generations). `file_versions.rs` owns the
//! window and hands this file the footer and the list.
//!
//! Everything that touches the network runs on a worker. The listing lands
//! in this dialog's own slot; Open, Compare and Restore hand their result to
//! the cloud browser's queue (`drain_cloud_pending_open`), which opens tabs
//! on the main thread already.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;
use egui::RichText;

use octa::cloud::{CloudConnection, ObjectVersion};
use octa::i18n::t;

use super::file_versions::FileVersionsState;
use crate::app::cloud_browser::{
    CloudOpenResult, bytes_to_temp, fetch_object_to_temp, parent_folder, provider_for_key,
};
use crate::app::state::OctaApp;

/// What the listing worker hands back: the versions, newest first, or why
/// there are none (shown selectable).
type Listing = Arc<Mutex<Option<Result<Vec<ObjectVersion>, String>>>>;

pub(crate) struct CloudVersions {
    pub(crate) conn: CloudConnection,
    /// The key as the tree spells it (bucket first on an account-level
    /// connection).
    pub(crate) key: String,
    listing: Listing,
}

/// What the cloud footer asked for this frame.
pub(crate) enum CloudAct {
    Open(ObjectVersion),
    Compare(ObjectVersion),
    Restore(ObjectVersion),
}

impl CloudVersions {
    /// The versions once listed; empty while listing or after a failure.
    fn versions(&self) -> Vec<ObjectVersion> {
        match self.listing.lock().ok().as_deref() {
            Some(Some(Ok(v))) => v.clone(),
            _ => Vec::new(),
        }
    }

    fn name(&self) -> String {
        file_name(&self.key)
    }
}

fn file_name(key: &str) -> String {
    key.rsplit('/').next().unwrap_or(key).to_string()
}

/// When the version was written, in local time; its id when the storage
/// gave no time.
pub(crate) fn version_when(v: &ObjectVersion) -> String {
    v.modified
        .map(|m| {
            m.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| v.id.clone())
}

impl OctaApp {
    /// Open the dialog on `key` of connection `conn_id` and list its
    /// versions on a worker.
    pub(crate) fn open_cloud_versions(&mut self, conn_id: &str, key: String) {
        let Some(conn) = self.find_cloud_conn(conn_id) else {
            return;
        };
        let listing: Listing = Arc::new(Mutex::new(None));
        let (worker_conn, worker_key, slot) = (conn.clone(), key.clone(), listing.clone());
        let settings = self.settings.clone();
        let repaint = self.cloud_browser.repaint.clone();
        let task = self.long_tasks.start(t("notify.task_cloud_download"));
        std::thread::spawn(move || {
            let _task = task;
            let result = provider_for_key(&worker_conn, &worker_key, &settings)
                .and_then(|(p, real_key)| p.versions(&real_key))
                .map_err(|e| format!("{e:#}"));
            if let Ok(mut s) = slot.lock() {
                *s = Some(result);
            }
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
        });
        self.file_versions_dialog = Some(FileVersionsState {
            size: octa::ui::settings::DialogSize::default(),
            tab_idx: self.active_tab,
            file: PathBuf::from(file_name(&key)),
            versions: Vec::new(),
            selected: None,
            lake: None,
            cloud: Some(CloudVersions { conn, key, listing }),
        });
    }

    /// Why Restore is off for `cv` right now, beyond the picked version:
    /// the connection's write switch, or unsaved edits in a tab on the file.
    pub(crate) fn cloud_restore_blocked(&self, cv: &CloudVersions) -> Option<String> {
        if let Some(why) = self.cloud_op_blocked(&cv.conn.id) {
            return Some(why);
        }
        self.tabs
            .iter()
            .any(|tab| {
                tab.is_modified()
                    && tab
                        .cloud_origin
                        .as_ref()
                        .is_some_and(|o| o.conn_id == cv.conn.id && o.key == cv.key)
            })
            .then(|| t("dialog.versions_restore_modified"))
    }

    /// Run `act` on a worker; its result arrives through the cloud
    /// browser's queue.
    pub(crate) fn run_cloud_version_act(&mut self, cv: &CloudVersions, act: CloudAct) {
        let (conn, key, name) = (cv.conn.clone(), cv.key.clone(), cv.name());
        let settings = self.settings.clone();
        let pending = self.cloud_browser.pending_open.clone();
        let uploaded = self.cloud_browser.uploaded.clone();
        let repaint = self.cloud_browser.repaint.clone();
        let task = self.long_tasks.start(t("notify.task_cloud_download"));
        let open = self.begin_open("");
        self.status_message = Some((
            format!("{} {name}", t("cloud.opening")),
            std::time::Instant::now(),
        ));
        std::thread::spawn(move || {
            let _task = task;
            let item = match act {
                CloudAct::Open(v) => {
                    let when = version_when(&v);
                    provider_for_key(&conn, &key, &settings)
                        .and_then(|(p, real_key)| p.get_version(&real_key, &v.id))
                        .and_then(|bytes| bytes_to_temp(&bytes, &name))
                        .map(|path| CloudOpenResult::CopyReady {
                            path,
                            label: format!("{name} @ {when}"),
                            open,
                        })
                        .unwrap_or_else(|e| {
                            CloudOpenResult::Failed(format!(
                                "{} {name}: {e:#}",
                                t("cloud.open_failed")
                            ))
                        })
                }
                CloudAct::Compare(v) => {
                    let when = version_when(&v);
                    let pair = provider_for_key(&conn, &key, &settings)
                        .and_then(|(p, real_key)| p.get_version(&real_key, &v.id))
                        .and_then(|bytes| bytes_to_temp(&bytes, &name))
                        .and_then(|old| {
                            Ok((old, fetch_object_to_temp(&conn, &key, &name, &settings)?))
                        });
                    match pair {
                        Ok((left, right)) => CloudOpenResult::PairReady {
                            left,
                            right,
                            label: format!("{name} @ {when}"),
                        },
                        Err(e) => CloudOpenResult::Failed(format!(
                            "{} {name}: {e:#}",
                            t("cloud.open_failed")
                        )),
                    }
                }
                CloudAct::Restore(v) => {
                    let when = version_when(&v);
                    let done =
                        provider_for_key(&conn, &key, &settings).and_then(|(p, real_key)| {
                            octa::cloud::copy_version(
                                p.as_ref(),
                                &real_key,
                                &v.id,
                                p.as_ref(),
                                &real_key,
                            )
                        });
                    match done {
                        Ok(_) => {
                            if let Ok(mut u) = uploaded.lock() {
                                u.push((conn.id.clone(), parent_folder(&key)));
                            }
                            CloudOpenResult::Restored {
                                conn_id: conn.id.clone(),
                                key,
                                message: t("dialog.versions_restored").replace("{time}", &when),
                            }
                        }
                        Err(e) => CloudOpenResult::Failed(format!(
                            "{}: {e:#}",
                            t("dialog.versions_cloud_restore_failed").replace("{time}", &when)
                        )),
                    }
                }
            };
            if let Ok(mut p) = pending.lock() {
                p.push(item);
            }
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
        });
    }

    /// A version was put back: every unmodified tab on that file reads it
    /// again, so what it shows is what the storage now holds.
    pub(crate) fn after_cloud_restore(&mut self, conn_id: &str, key: &str, ctx: &egui::Context) {
        let tabs: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| {
                !tab.is_modified()
                    && tab
                        .cloud_origin
                        .as_ref()
                        .is_some_and(|o| o.conn_id == conn_id && o.key == key)
            })
            .map(|(i, _)| i)
            .collect();
        for idx in tabs {
            self.refresh_tab(idx, true, ctx);
        }
    }
}

/// Footer for a cloud file: Open, Compare, Restore, Close.
pub(crate) fn render_cloud_footer(
    ui: &mut egui::Ui,
    cv: &CloudVersions,
    selected: Option<usize>,
    restore_blocked: Option<String>,
    close: &mut bool,
) -> Option<CloudAct> {
    let mut act = None;
    let versions = cv.versions();
    let picked = selected.and_then(|i| versions.get(i)).cloned();
    let pick_first = t("dialog.versions_pick");
    let current = t("dialog.versions_lake_compare_newest");
    // Comparing or restoring the current version would show or change nothing.
    let older_why = match &picked {
        None => Some(pick_first.clone()),
        Some(v) if v.is_latest => Some(current.clone()),
        Some(_) => None,
    };
    let restore_why = older_why.clone().or(restore_blocked);
    octa::ui::control_row::control_line(ui, |ui| {
        if ui
            .add_enabled(picked.is_some(), egui::Button::new(t("common.open")))
            .on_hover_text(t("dialog.versions_cloud_open_hint"))
            .on_disabled_hover_text(&pick_first)
            .clicked()
        {
            act = picked.clone().map(CloudAct::Open);
        }
        if ui
            .add_enabled(
                older_why.is_none(),
                egui::Button::new(t("dialog.versions_lake_compare")),
            )
            .on_hover_text(t("dialog.versions_cloud_compare_hint"))
            .on_disabled_hover_text(older_why.as_deref().unwrap_or_default())
            .clicked()
        {
            act = picked.clone().map(CloudAct::Compare);
        }
        if ui
            .add_enabled(
                restore_why.is_none(),
                egui::Button::new(t("dialog.versions_restore")),
            )
            .on_hover_text(t("dialog.versions_cloud_restore_hint"))
            .on_disabled_hover_text(restore_why.as_deref().unwrap_or_default())
            .clicked()
        {
            act = picked.clone().map(CloudAct::Restore);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(t("common.close")).clicked() {
                *close = true;
            }
        });
    });
    act
}

/// The listing: a spinner while asking, the reason when it failed, a note
/// when the storage keeps none, else one row per version.
pub(crate) fn render_cloud_list(
    ui: &mut egui::Ui,
    cv: &CloudVersions,
    selected: &mut Option<usize>,
) -> Option<CloudAct> {
    let listing = cv.listing.lock().ok().and_then(|l| l.clone());
    let versions = match listing {
        None => {
            octa::ui::control_row::control_line(ui, |ui| {
                ui.spinner();
                ui.label(t("dialog.versions_cloud_listing"));
            });
            return None;
        }
        Some(Err(e)) => {
            let mut text = e;
            ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY));
            return None;
        }
        Some(Ok(v)) => v,
    };
    // Only today's copy: versioning is off, or the file was never changed.
    if versions.len() <= 1 {
        ui.label(t("dialog.versions_cloud_none"));
        return None;
    }
    if selected.is_none() {
        *selected = versions.iter().position(|v| !v.is_latest);
    }
    ui.label(
        RichText::new(t("dialog.versions_cloud_intro"))
            .small()
            .weak(),
    );
    ui.add_space(6.0);
    let mut act = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, v) in versions.iter().enumerate() {
                let mut label = version_when(v);
                if let Some(size) = v.size {
                    label.push_str(&format!("    {}", octa::ui::status_bar::human_size(size)));
                }
                if v.is_latest {
                    label.push_str(&format!("    ({})", t("dialog.versions_cloud_current")));
                }
                let resp = ui
                    .selectable_label(*selected == Some(i), label)
                    .on_hover_text(format!("{}\n{}", t("dialog.versions_cloud_row_hint"), v.id));
                if resp.clicked() {
                    *selected = Some(i);
                }
                if resp.double_clicked() && !v.is_latest {
                    act = Some(CloudAct::Compare(v.clone()));
                }
            }
        });
    act
}
