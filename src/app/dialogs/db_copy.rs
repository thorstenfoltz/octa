//! "Copy table to another connection" dialog: server-to-server copy through
//! DuckDB (`octa::db::copy`). Opened from the sidebar Databases tree's table
//! context menu. The copy runs on a worker thread (token auth can shell out
//! to a cloud CLI, and the copy itself is a network job); the dialog polls
//! the result slot per frame, like the Settings "Test connection" button.

use std::sync::{Arc, Mutex};

use eframe::egui;
use egui::RichText;

use octa::db::copy::{CopyLane, DbCopyEnd, DbCopyReport, choose_lane, copy_table};
use octa::db::upsert::UpsertCounts;
use octa::db::{DbEngine, DbWriteMode};
use octa::i18n::t;
use octa::ui::settings::{
    DialogSize, dialog_header, draw_result_message, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;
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
    /// Target picks.
    pub(crate) tgt_conn_id: String,
    pub(crate) tgt_schema: String,
    pub(crate) tgt_table: String,
    /// An update's key columns are in `keys`, not in here.
    pub(crate) mode: DbWriteMode,
    keys: KeyPick,
    /// In-flight worker slot; `Some` while a copy runs.
    pub(crate) job: Option<CopySlot>,
    /// Last finished outcome (ok flag + message).
    pub(crate) result_msg: Option<(bool, String)>,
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
            tgt_table: table,
            mode: DbWriteMode::Create,
            keys: KeyPick::default(),
            job: None,
            result_msg: None,
        });
    }

    fn spawn_db_copy(&self, st: &mut DbCopyState, ctx: &egui::Context) {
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
        let slot: CopySlot = Arc::new(Mutex::new(None));
        st.job = Some(slot.clone());
        st.result_msg = None;
        let mode = match &st.mode {
            DbWriteMode::Update(_) => DbWriteMode::Update(st.keys.names(st.keys.columns())),
            other => other.clone(),
        };
        let settings = self.settings.clone();
        let ctx = ctx.clone();
        let updates = matches!(mode, DbWriteMode::Update(_));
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
                // The dialog shows a spinner while the worker runs; a live row
                // count would need its own shared slot and a repaint per batch.
                &|_| {},
            )
            .map(|report| done_message(&target, updates, &report))
            .map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
            ctx.request_repaint();
        });
    }
}

pub(crate) fn render_db_copy_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.db_copy_dialog.is_none() {
        return;
    }
    let mut close = false;
    let mut run = false;
    let mut st = app.db_copy_dialog.take().unwrap();
    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;

    // Drain a finished worker into the result line.
    if let Some(slot) = &st.job
        && let Some(res) = slot.lock().ok().and_then(|mut g| g.take())
    {
        st.result_msg = Some(match res {
            Ok(done) => (true, done),
            Err(e) => (false, e),
        });
        st.job = None;
    }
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
            RichText::new(t("dialog.dbc_title")),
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
                octa::ui::control_row::control_line(ui, |ui| {
                    let why = match updating {
                        true => st.keys.blocked(tgt_engine),
                        false => None,
                    };
                    let copy = egui::Button::new(t("dialog.dbc_copy"));
                    let copy = ui.add_enabled(!running && why.is_none(), copy);
                    let copy = match why {
                        Some(why) => copy.on_disabled_hover_text(why),
                        None => copy,
                    };
                    if copy.clicked() {
                        run = true;
                    }
                    if running {
                        ui.spinner();
                        ui.label(t("dialog.dbc_running"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(
                RichText::new(t("dialog.dbc_intro"))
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
                    if let (Some(s), Some(g)) = (src_engine, tgt_engine) {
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
    if run {
        app.spawn_db_copy(&mut st, ctx);
    }
    // Closing mid-copy is allowed: the worker finishes (or fails) server-side
    // on its own; only the result line is discarded with the dialog.
    if !close {
        app.db_copy_dialog = Some(st);
    }
}

/// What a finished copy did, for an update how its rows split.
fn done_message(target: &DbCopyEnd, updated: bool, report: &DbCopyReport) -> String {
    if !updated {
        return t("dialog.dbc_done").replace("{n}", &report.rows_copied.to_string());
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
