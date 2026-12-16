//! **Update matching rows** in the two dialogs that write a table into a
//! database: what to match on ([`KeyPick`]), and for Save to database the
//! steps of one update ([`Update`]): the rows are compared on a worker, the
//! counts shown, and only a click on Write writes. The engine is
//! `octa::db::upsert`.

use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::data::DataTable;
use octa::db::upsert::{TargetKeys, UpsertCounts, count_upsert, target_keys};
use octa::db::{DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport};
use octa::i18n::t;
use octa::ui::control_row::{control_grid, control_line};
use octa::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};
use octa::ui::status_bar::format_number;

use super::widgets::column_ticks;
use crate::app::state::OctaApp;

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

fn taken<T>(slot: &Slot<T>) -> Option<Result<T, String>> {
    slot.lock().ok()?.take()
}

/// Why a write mode cannot be used on `engine`, `None` when it can.
pub(crate) fn mode_blocked(engine: Option<DbEngine>, mode: &DbWriteMode) -> Option<String> {
    let engine = engine?;
    let key = match mode {
        DbWriteMode::Create | DbWriteMode::Replace if !engine.creates_tables() => {
            "greyed.append_only"
        }
        DbWriteMode::Update(_) if !engine.supports_upsert() => "greyed.no_upsert_engine",
        _ => return None,
    };
    Some(t(key).replace("{engine}", engine.label()))
}

/// A write mode's name, and what it does where the name does not say.
pub(crate) fn mode_text(mode: &DbWriteMode) -> (String, String) {
    match mode {
        DbWriteMode::Create => (t("dialog.swb_mode_create"), String::new()),
        DbWriteMode::Append => (t("dialog.swb_mode_append"), String::new()),
        DbWriteMode::Replace => (t("dialog.swb_mode_replace"), String::new()),
        DbWriteMode::Update(_) => (
            t("dialog.swb_mode_update"),
            t("dialog.swb_mode_update_hint"),
        ),
    }
}

/// The columns an update matches on. The target is asked for its own key once
/// per table, and those columns are ticked.
#[derive(Default)]
pub(crate) struct KeyPick {
    /// Connection, schema and table the answer is for.
    asked: Option<[String; 3]>,
    slot: Option<Slot<TargetKeys>>,
    keys: TargetKeys,
    ticked: Vec<usize>,
    error: Option<String>,
}

impl KeyPick {
    /// The columns the target lists, see [`TargetKeys::columns`].
    pub(crate) fn columns(&self) -> &[String] {
        &self.keys.columns
    }

    /// Take an answer that came in, `columns` being those to tick from, or
    /// `None` for the target's own.
    pub(crate) fn drain(&mut self, columns: Option<&[String]>) {
        let Some(answer) = self.slot.as_ref().and_then(taken) else {
            return;
        };
        self.slot = None;
        match answer {
            Ok(keys) => {
                let from = columns.unwrap_or(&keys.columns);
                self.ticked = ticks_for(&keys.own, from);
                self.keys = keys;
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The ticked columns; none on an engine that takes only its own key.
    pub(crate) fn names(&self, columns: &[String]) -> Vec<String> {
        let name = |i: &usize| columns.get(*i).cloned();
        self.ticked.iter().filter_map(name).collect()
    }

    /// Why an update cannot start yet.
    pub(crate) fn blocked(&self, engine: Option<DbEngine>) -> Option<String> {
        let ticks = !engine.is_some_and(DbEngine::updates_by_own_key);
        (ticks && self.ticked.is_empty()).then(|| t("greyed.need_key_columns"))
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        engine: Option<DbEngine>,
        columns: &[String],
    ) {
        if self.slot.is_some() {
            control_line(ui, |ui| {
                ui.spinner();
                ui.label(t("dialog.swu_looking"));
            });
        }
        match engine {
            Some(e) if e.updates_by_own_key() => {
                if !self.keys.own.is_empty() {
                    let text = t("dialog.swu_own_key")
                        .replace("{engine}", e.label())
                        .replace("{key}", &self.keys.own.join(", "));
                    ui.label(text);
                }
            }
            _ => column_ticks(ui, id, &mut self.ticked, columns, &t("dialog.swu_key_hint")),
        }
        if let Some(e) = &self.error {
            octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, e);
        }
    }
}

/// The places of `own` among `columns`, all of them or none: half a key names
/// no single row.
fn ticks_for(own: &[String], columns: &[String]) -> Vec<usize> {
    let at = |k: &String| {
        let name = octa::db::relationships::server_name(columns, k)?;
        columns.iter().position(|c| c == name)
    };
    own.iter()
        .map(at)
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// One update out of Save to database, from its first look to its last row.
pub(crate) struct Update {
    pub(crate) conn: DbConnection,
    pub(crate) schema: String,
    pub(crate) table: String,
    key: Vec<String>,
    /// The same rows are counted and written.
    data: Arc<DataTable>,
    step: Step,
}

enum Step {
    Counting(Slot<UpsertCounts>),
    Ask(UpsertCounts),
    Writing(Slot<DbWriteReport>, UpsertCounts),
}

/// What [`Update::advance`] came to.
pub(crate) enum Outcome {
    Open(Box<Update>),
    /// Cancelled: back to the form.
    Back,
    Done {
        message: String,
        rows: usize,
    },
    Failed(String),
}

impl Update {
    pub(crate) fn start(
        app: &OctaApp,
        ctx: &egui::Context,
        conn: DbConnection,
        (schema, table): (String, String),
        key: Vec<String>,
        data: DataTable,
    ) -> Self {
        let data = Arc::new(data);
        let (s, t, k, d) = (schema.clone(), table.clone(), key.clone(), data.clone());
        let slot = app.on_connection(ctx, &conn, move |c| count_upsert(c, None, &s, &t, &d, &k));
        Self {
            conn,
            schema,
            table,
            key,
            data,
            step: Step::Counting(slot),
        }
    }

    /// Whether the rows are still being compared, which happens behind the
    /// form; the steps after it have a window of their own.
    pub(crate) fn counting(&self) -> bool {
        matches!(self.step, Step::Counting(_))
    }

    /// Take what the worker gave, and show the question when it is due.
    pub(crate) fn advance(mut self, app: &OctaApp, ctx: &egui::Context) -> Outcome {
        match &self.step {
            Step::Counting(slot) => match taken(slot) {
                None => return Outcome::Open(Box::new(self)),
                Some(Ok(counts)) => self.step = Step::Ask(counts),
                Some(Err(e)) => return Outcome::Failed(e),
            },
            Step::Writing(slot, _) => match taken(slot) {
                None => {}
                Some(Ok(report)) => {
                    let done = UpsertCounts::done(
                        self.conn.engine,
                        report.updated,
                        report.inserted,
                        report.unchanged,
                    );
                    let target = self.target();
                    return Outcome::Done {
                        message: done_text(&target, &done),
                        rows: self.data.row_count(),
                    };
                }
                Some(Err(e)) => return Outcome::Failed(e),
            },
            Step::Ask(_) => {}
        }
        match self.ask(ctx) {
            None => Outcome::Open(Box::new(self)),
            Some(false) => Outcome::Back,
            Some(true) => {
                if let Step::Ask(counts) = self.step {
                    let (s, t, d) = (self.schema.clone(), self.table.clone(), self.data.clone());
                    let mode = DbWriteMode::Update(self.key.clone());
                    let slot = app.on_connection(ctx, &self.conn, move |c| {
                        c.write_table(None, &s, &t, mode.clone(), &d)
                    });
                    self.step = Step::Writing(slot, counts);
                }
                Outcome::Open(Box::new(self))
            }
        }
    }

    fn target(&self) -> String {
        match self.conn.engine {
            DbEngine::Sqlite => format!("{} @ {}", self.table, self.conn.name),
            _ => format!("{}.{} @ {}", self.schema, self.table, self.conn.name),
        }
    }

    /// The counts with Write and Cancel: the answer, or `None` for none yet.
    fn ask(&self, ctx: &egui::Context) -> Option<bool> {
        let (counts, writing) = match &self.step {
            Step::Ask(counts) => (counts, false),
            Step::Writing(_, counts) => (counts, true),
            Step::Counting(_) => return None,
        };
        let mut answer = None;
        let dialog_id = egui::Id::new("octa_db_update_dialog");
        let size_key = dialog_id.with("octa_dlg_size");
        let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
        let minimized = size == DialogSize::Minimized;
        let window = egui::Window::new("octa_db_update")
            .id(dialog_id)
            .title_bar(false)
            .collapsible(false);
        let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
            w.resizable(true)
                .default_width(480.0)
                .default_height(280.0)
                .min_width(360.0)
                .min_height(200.0)
        });
        let inner = window.show(ctx, |ui| {
            let title = egui::RichText::new(t("dialog.swb_mode_update"));
            if dialog_header(ui, "db_update_header", title, &mut size) && !writing {
                answer = Some(false);
            }
            if minimized {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.label(t("dialog.swu_intro").replace("{target}", &self.target()));
                ui.add_space(6.0);
                control_grid(ui, "db_update_counts", |ui| {
                    for (label, n) in count_lines(counts) {
                        ui.label(label);
                        ui.monospace(format_number(n));
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                let nothing = counts.updated + counts.inserted == 0;
                if counts.unchanged.is_none() {
                    ui.label(t("dialog.swu_store_note"));
                } else if nothing {
                    ui.label(t("dialog.swu_nothing"));
                }
                if !self.conn.engine.is_file() && !nothing {
                    let warn = egui::RichText::new(t("dialog.dwb_warn"));
                    ui.label(warn.color(ui.visuals().warn_fg_color));
                }
                ui.add_space(8.0);
                control_line(ui, |ui| {
                    if ui
                        .add_enabled(
                            !writing && !nothing,
                            egui::Button::new(t("dialog.swb_write")),
                        )
                        .on_hover_text(t("dialog.swu_write_hint"))
                        .on_disabled_hover_text(t(match writing {
                            true => "dialog.swu_writing",
                            false => "dialog.swu_nothing",
                        }))
                        .clicked()
                    {
                        answer = Some(true);
                    }
                    // Once it writes, the outcome is worth waiting for.
                    if ui
                        .add_enabled(!writing, egui::Button::new(t("common.cancel")))
                        .on_disabled_hover_text(t("dialog.swu_writing"))
                        .clicked()
                    {
                        answer = Some(false);
                    }
                    if writing {
                        ui.spinner();
                        ui.label(t("dialog.swu_writing"));
                    }
                });
            });
        });
        if let Some(inner) = inner {
            remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
        }
        ctx.data_mut(|d| d.insert_temp(size_key, size));
        answer
    }
}

/// The counts with their labels. Where rows are not compared, one that is
/// there is not known to have changed.
fn count_lines(counts: &UpsertCounts) -> Vec<(String, usize)> {
    let found = match counts.unchanged {
        Some(_) => "dialog.swu_changed",
        None => "dialog.swu_there",
    };
    let mut lines = vec![
        (t(found), counts.updated),
        (t("dialog.swu_new"), counts.inserted),
    ];
    lines.extend(counts.unchanged.map(|n| (t("dialog.swu_unchanged"), n)));
    lines
}

/// `Updated shop.items. Changed: 3, New: 5, Unchanged: 100`
pub(crate) fn done_text(target: &str, counts: &UpsertCounts) -> String {
    let counts = count_lines(counts)
        .into_iter()
        .map(|(label, n)| format!("{label} {}", format_number(n)));
    format!(
        "{} {}",
        t("dialog.swu_done").replace("{target}", target),
        counts.collect::<Vec<_>>().join(", ")
    )
}

impl OctaApp {
    /// Ask the target for its key columns, once per table.
    pub(crate) fn look_up_keys(
        &self,
        ctx: &egui::Context,
        pick: &mut KeyPick,
        conn: &DbConnection,
        schema: &str,
        table: &str,
    ) {
        let target = [&conn.id, schema, table].map(str::to_string);
        if pick.asked.as_ref() == Some(&target) {
            return;
        }
        *pick = KeyPick {
            asked: Some(target),
            ..Default::default()
        };
        // Read-only: the write is refused anyway, with the reason.
        if table.is_empty() || !conn.allow_writes || !conn.engine.supports_upsert() {
            return;
        }
        let (schema, table) = (schema.to_string(), table.to_string());
        pick.slot = Some(self.on_connection(ctx, conn, move |c| target_keys(c, &schema, &table)));
    }

    /// Run `work` on a worker, on the saved connection `conn` or the file it
    /// names.
    fn on_connection<T: Send + 'static>(
        &self,
        ctx: &egui::Context,
        conn: &DbConnection,
        work: impl Fn(&mut dyn DbConnector) -> anyhow::Result<T> + Send + 'static,
    ) -> Slot<T> {
        let slot: Slot<T> = Arc::default();
        let (out, ctx, conn) = (slot.clone(), ctx.clone(), conn.clone());
        let saved = self.settings.db_connections.iter().any(|c| c.id == conn.id);
        let (settings, cache) = (self.settings.clone(), self.db_conn_cache.clone());
        let task = self.long_tasks.start(t("dialog.swb_mode_update"));
        std::thread::spawn(move || {
            let _task = task;
            let answer = if saved {
                use octa::ui::settings::db_secrets::{get_db_secret, get_ssh_secret};
                let secret = get_db_secret(&conn.id, &settings);
                let ssh = get_ssh_secret(&conn.id, &settings);
                cache.with_conn(&conn, secret.as_deref(), ssh.as_deref(), |c| work(c))
            } else {
                // Not kept: an open DuckDB file is locked for everyone else.
                octa::db::connect(&conn, None, None).and_then(|mut c| work(c.as_mut()))
            };
            if let Ok(mut slot) = out.lock() {
                *slot = Some(answer.map_err(|e| format!("{e:#}")));
            }
            ctx.request_repaint();
        });
        slot
    }
}

#[cfg(test)]
#[path = "db_update_tests.rs"]
mod tests;
