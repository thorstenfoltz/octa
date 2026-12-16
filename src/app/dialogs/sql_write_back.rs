//! Write-back dialog for the SQL panel.
//!
//! Pre-fills its target with the active tab's source path when that tab is
//! DuckDB- or SQLite-backed, so the user can `CREATE TABLE` a new table
//! inside the open file in one click. For any other target the user
//! browses to a file. The dialog composes the `WriteTarget`, calls
//! `SqlWorkspace::write_result_to_db`, and surfaces the result via the
//! status bar.

use std::path::{Path, PathBuf};

use eframe::egui;

use octa::db::{DbConnection, DbEngine, DbWriteMode};
use octa::sql::{AttachKind, WriteMode, WriteTarget};
use octa::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};

use super::db_update::{KeyPick, Outcome, Update, mode_blocked, mode_text};
use crate::app::state::OctaApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteBackKind {
    DuckDb,
    Sqlite,
}

impl WriteBackKind {
    fn from_path(p: &Path) -> Self {
        match AttachKind::from_path(p) {
            AttachKind::DuckDb => WriteBackKind::DuckDb,
            // from_path only ever yields the two file kinds.
            _ => WriteBackKind::Sqlite,
        }
    }
    fn to_attach(self) -> AttachKind {
        match self {
            WriteBackKind::DuckDb => AttachKind::DuckDb,
            WriteBackKind::Sqlite => AttachKind::Sqlite,
        }
    }
}

/// Which table the dialog is about to persist.
///
/// The dialog serves two entry points. The SQL panel's **Write result to
/// DB...** persists the result of the SELECT the user just ran; File > **Save
/// to database...** persists the open table itself, with no SQL involved. The
/// target picker, the modes and the whole form are identical, so only the
/// source of the rows differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteBackSource {
    /// The SQL panel's last result (`tab.sql.result`).
    SqlResult,
    /// The open table itself (`tab.table`, with pending cell edits applied).
    ActiveTable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteBackMode {
    Create,
    Replace,
    Append,
    /// Change the rows whose key is there, add the others, see
    /// `super::db_update`.
    Update,
}

impl WriteBackMode {
    fn for_db(self, key: Vec<String>) -> DbWriteMode {
        match self {
            Self::Create => DbWriteMode::Create,
            Self::Replace => DbWriteMode::Replace,
            Self::Append => DbWriteMode::Append,
            Self::Update => DbWriteMode::Update(key),
        }
    }
}

pub struct SqlWriteBackState {
    pub source: WriteBackSource,
    pub target_path: PathBuf,
    pub kind: WriteBackKind,
    /// `Some(id)` targets a saved live-database connection instead of a
    /// file; the path/format rows are ignored then.
    pub db_conn_id: Option<String>,
    pub schema: String,
    pub table: String,
    pub mode: WriteBackMode,
    pub create_schema_if_missing: bool,
    pub error: Option<String>,
    keys: KeyPick,
    /// An update under way: the rows are compared, asked about, then written.
    update: Option<Update>,
}

impl SqlWriteBackState {
    pub fn for_active_tab(tab_source: Option<&str>, default_table_hint: &str) -> Self {
        Self::new(WriteBackSource::SqlResult, tab_source, default_table_hint)
    }

    pub fn new(
        source: WriteBackSource,
        tab_source: Option<&str>,
        default_table_hint: &str,
    ) -> Self {
        // Pre-fill with the tab's source file when it looks like a real DB
        // file; otherwise leave the path blank so the user picks one.
        let (target_path, kind) = match tab_source.map(PathBuf::from) {
            Some(p)
                if matches!(
                    p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()),
                    Some(ref ext) if matches!(ext.as_str(), "duckdb" | "ddb" | "sqlite" | "db" | "sqlite3")
                ) =>
            {
                let k = WriteBackKind::from_path(&p);
                (p, k)
            }
            _ => (PathBuf::new(), WriteBackKind::DuckDb),
        };
        Self {
            source,
            target_path,
            kind,
            db_conn_id: None,
            schema: "main".to_string(),
            table: default_table_hint.to_string(),
            mode: WriteBackMode::Create,
            create_schema_if_missing: true,
            error: None,
            keys: KeyPick::default(),
            update: None,
        }
    }
}

impl OctaApp {
    pub(crate) fn open_sql_write_back_dialog(&mut self) {
        let tab = &mut self.tabs[self.active_tab];
        // Require a successful prior SELECT so we have a source query.
        if tab.sql.last_query.trim().is_empty() {
            tab.sql.error = Some(octa::i18n::t("dialog.swb_run_select_first"));
            return;
        }
        let hint = default_table_name_hint(&tab.sql.query);
        let source = tab.table.source_path.clone();
        tab.sql_write_back = Some(SqlWriteBackState::for_active_tab(source.as_deref(), &hint));
    }

    /// File > Save to database...: persist the **open table** as a new table,
    /// in a saved live-database connection or a DuckDB/SQLite file. Same
    /// dialog as the SQL panel's write-back, sourced from the tab instead of
    /// from a query, so the user does not have to write `SELECT *` first.
    pub(crate) fn open_table_to_db_dialog(&mut self) {
        // A large-file tab holds one page of a much bigger file. Writing that
        // would put a 2,000-row slice into the database under the file's name
        // and report success, so it is refused rather than silently truncated.
        if self.tabs[self.active_tab].large.is_some() {
            self.status_message = Some((
                octa::i18n::t("dialog.swb_err_large_tab"),
                std::time::Instant::now(),
            ));
            return;
        }
        let tab = &mut self.tabs[self.active_tab];
        if tab.table.col_count() == 0 {
            self.status_message = Some((
                octa::i18n::t("dialog.swb_err_no_table"),
                std::time::Instant::now(),
            ));
            return;
        }
        let source = tab.table.source_path.clone();
        // The file's own stem is the obvious table name; `sanitize_sql_name`
        // is what the SQL workspace uses for the same job.
        let hint = source
            .as_deref()
            .map(Path::new)
            .and_then(|p| p.file_stem())
            .map(|s| octa::sql::sanitize_sql_name(&s.to_string_lossy()))
            .unwrap_or_else(|| "data".to_string());
        tab.sql_write_back = Some(SqlWriteBackState::new(
            WriteBackSource::ActiveTable,
            source.as_deref(),
            &hint,
        ));
    }

    /// The rows the dialog is about to write, per its source, or why there
    /// are none. A paged result holds only the pages scrolled to, so the
    /// whole one comes back out of DuckDB first, as Export does.
    fn write_back_rows(&self, state: &SqlWriteBackState) -> Result<octa::data::DataTable, String> {
        let tab = &self.tabs[self.active_tab];
        match state.source {
            WriteBackSource::SqlResult => {
                let loaded = tab
                    .sql
                    .result
                    .as_ref()
                    .ok_or_else(|| octa::i18n::t("dialog.swb_run_select_first"))?;
                match tab.sql.result_total {
                    Some(total) if loaded.row_count() < total => tab
                        .sql_workspace
                        .as_ref()
                        .ok_or_else(|| octa::i18n::t("dialog.swb_err_no_ws"))?
                        .result_all(tab.sql.id)
                        .map_err(|e| format!("{e:#}")),
                    _ => Ok(loaded.clone()),
                }
            }
            WriteBackSource::ActiveTable => {
                let mut snap = tab.table.clone();
                snap.apply_edits();
                Ok(snap)
            }
        }
    }

    /// The banner a finished write needs when rows stayed behind, `None` when it
    /// wrote everything. A banner and not the status line: that fades and the
    /// dialog has closed, but the short table stays. Ask before a reload changes
    /// the tab.
    fn write_back_warning(
        &self,
        state: &SqlWriteBackState,
        rows_written: usize,
        cut: bool,
    ) -> Option<String> {
        let tab = &self.tabs[self.active_tab];
        let n = rows_written.to_string();
        // The same test as the SQL panel's row counter: a connector stops at the
        // cap and cannot look one row further.
        let server_capped = state.source == WriteBackSource::SqlResult
            && tab.sql.last_query_on_server
            && rows_written >= octa::formats::initial_load_rows();
        if state.source == WriteBackSource::ActiveTable && tab.source_has_more() {
            Some(octa::i18n::t("dialog.swb_partial").replace("{n}", &n))
        } else if cut || server_capped {
            Some(octa::i18n::t("dialog.swb_cut").replace("{n}", &n))
        } else {
            None
        }
    }

    /// The names of the columns the dialog is about to write.
    fn write_back_columns(&self, source: WriteBackSource) -> Vec<String> {
        let tab = &self.tabs[self.active_tab];
        let table = match source {
            WriteBackSource::SqlResult => tab.sql.result.as_ref(),
            WriteBackSource::ActiveTable => Some(&tab.table),
        };
        let columns = table.into_iter().flat_map(|t| &t.columns);
        columns.map(|c| c.name.clone()).collect()
    }

    /// Where the dialog writes: a saved connection, or the file as one.
    /// `None` when the connection is gone or no file is named yet.
    fn write_back_conn(&self, state: &SqlWriteBackState) -> Option<DbConnection> {
        if let Some(id) = &state.db_conn_id {
            let saved = self.settings.db_connections.iter();
            return saved.into_iter().find(|c| &c.id == id).cloned();
        }
        let path = state.target_path.to_string_lossy();
        let name = state.target_path.file_name()?.to_string_lossy();
        let engine = match state.kind {
            WriteBackKind::DuckDb => DbEngine::DuckDb,
            WriteBackKind::Sqlite => DbEngine::Sqlite,
        };
        let id = format!("file:{path}");
        Some(DbConnection::file(id, &name, engine, &path, true))
    }

    /// Whether the dialog would write over the table the tab itself shows,
    /// which is what Save is for.
    fn writes_over_own_table(&self, state: &SqlWriteBackState) -> bool {
        let table = &self.tabs[self.active_tab].table;
        state.db_conn_id.is_none()
            && state.mode != WriteBackMode::Create
            && table.source_path.as_deref().map(Path::new) == Some(&state.target_path)
            && table
                .db_meta
                .as_ref()
                .is_some_and(|meta| meta.table_name == state.table)
    }

    /// Set an update going: its rows are compared first.
    fn start_update(
        &self,
        ctx: &egui::Context,
        state: &mut SqlWriteBackState,
        columns: &[String],
    ) -> Result<(), String> {
        let conn = self
            .write_back_conn(state)
            .ok_or_else(|| octa::i18n::t("sql.server_conn_gone"))?;
        octa::db::ensure_write_allowed(&conn, None).map_err(|e| format!("{e:#}"))?;
        if self.writes_over_own_table(state) {
            return Err(octa::i18n::t("dialog.swb_err_collide"));
        }
        let rows = self.write_back_rows(state)?;
        let target = (
            target_schema(&conn, &state.schema),
            state.table.trim().to_string(),
        );
        let key = state.keys.names(columns);
        state.update = Some(Update::start(self, ctx, conn, target, key, rows));
        Ok(())
    }

    /// Say what a finished update did, and read the open file again when it
    /// went into it.
    fn finish_update(&mut self, state: &SqlWriteBackState, message: String, rows: usize) {
        let warning = self.write_back_warning(state, rows, false);
        self.status_message = Some((message, std::time::Instant::now()));
        if state.db_conn_id.is_none() {
            self.reload_written_file(&state.target_path);
        }
        if let Some(warning) = warning {
            self.tabs[self.active_tab].parse_error_banner = Some(warning);
        }
    }

    /// The active tab shows the file that was written: read it again, so the
    /// table picker lists what is in it now.
    fn reload_written_file(&mut self, written: &Path) {
        let source = self.tabs[self.active_tab].table.source_path.clone();
        if let Some(source) = source.map(PathBuf::from).filter(|s| s == written) {
            self.load_file(source);
        }
    }

    /// Whether a file target gets the rows themselves (through a throwaway
    /// workspace) rather than a re-run of the query: the open table, and a
    /// result a server returned, whose tables exist only on that server. A
    /// local result runs its query again, which writes every row with
    /// DuckDB's own column types.
    fn writes_rows(&self, state: &SqlWriteBackState) -> bool {
        state.source == WriteBackSource::ActiveTable
            || self.tabs[self.active_tab].sql.last_query_on_server
    }
}

pub(crate) fn render_sql_write_back_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.tabs[app.active_tab].sql_write_back.is_none() {
        return;
    }
    let mut do_write = false;
    let mut close = false;

    // Take the state out so we can hand `&mut OctaApp` to the helpers without
    // tripping the borrow checker.
    let mut state = app.tabs[app.active_tab].sql_write_back.take().unwrap();
    let columns = app.write_back_columns(state.source);
    state.keys.drain(Some(&columns));
    if let Some(update) = state.update.take() {
        match update.advance(app, ctx) {
            Outcome::Open(update) => {
                let asks = !update.counting();
                state.update = Some(*update);
                if asks {
                    // Its own window stands in for the form.
                    app.tabs[app.active_tab].sql_write_back = Some(state);
                    return;
                }
            }
            Outcome::Back => {}
            Outcome::Failed(e) => state.error = Some(e),
            Outcome::Done { message, rows } => {
                app.finish_update(&state, message, rows);
                return;
            }
        }
    }
    let updating = state.mode == WriteBackMode::Update;
    // A name still being typed is no table to ask about.
    let mut typing = false;
    let mut engine = None;
    let preview_sql = if updating {
        octa::i18n::t("dialog.swu_preview")
    } else if state.db_conn_id.is_some() {
        // A live-DB write is batched INSERTs through the connector, not the
        // DuckDB SQL shown for file targets.
        octa::i18n::t("dialog.swb_db_preview")
    } else if app.writes_rows(&state) {
        let tab = &app.tabs[app.active_tab];
        let rows = match state.source {
            WriteBackSource::ActiveTable => tab.table.row_count(),
            WriteBackSource::SqlResult => tab.sql.result.as_ref().map_or(0, |t| t.row_count()),
        };
        compose_preview(
            &state,
            &octa::i18n::t("dialog.swb_preview_rows")
                .replace("{rows}", &octa::ui::status_bar::format_number(rows)),
        )
    } else {
        compose_preview(&state, &app.tabs[app.active_tab].sql.last_query)
    };

    let dialog_id = egui::Id::new("octa_sql_write_back_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let window = egui::Window::new("octa_sql_write_back")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true).default_width(560.0)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "sql_write_back_header",
            egui::RichText::new(octa::i18n::t("dialog.swb_title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            egui::Grid::new("sql_write_back_grid")
                .num_columns(2)
                .spacing(egui::vec2(12.0, 6.0))
                .show(ui, |ui| {
                    octa::ui::control_row::pin_control_height(ui);
                    // Target picker: a file (original behaviour) or one of the
                    // saved live-database connections.
                    if !app.settings.db_connections.is_empty() {
                        ui.label(octa::i18n::t("dialog.swb_target"));
                        let selected_label = state
                            .db_conn_id
                            .as_ref()
                            .and_then(|id| {
                                app.settings
                                    .db_connections
                                    .iter()
                                    .find(|c| &c.id == id)
                                    .map(|c| c.name.clone())
                            })
                            .unwrap_or_else(|| octa::i18n::t("dialog.swb_target_is_file"));
                        egui::ComboBox::from_id_salt("swb_target_pick")
                            .selected_text(selected_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        state.db_conn_id.is_none(),
                                        octa::i18n::t("dialog.swb_target_is_file"),
                                    )
                                    .clicked()
                                {
                                    state.db_conn_id = None;
                                }
                                for c in &app.settings.db_connections {
                                    if ui
                                        .selectable_label(
                                            state.db_conn_id.as_deref() == Some(&c.id),
                                            &c.name,
                                        )
                                        .clicked()
                                    {
                                        state.db_conn_id = Some(c.id.clone());
                                        let mode = state.mode.for_db(Vec::new());
                                        if mode_blocked(Some(c.engine), &mode).is_some() {
                                            state.mode = WriteBackMode::Append;
                                        }
                                    }
                                }
                            });
                        ui.end_row();
                    }

                    let file_target = state.db_conn_id.is_none();
                    engine = app.write_back_conn(&state).map(|c| c.engine);
                    ui.add_enabled_ui(file_target, |ui| {
                        ui.label(octa::i18n::t("dialog.swb_target_file"));
                    });
                    ui.add_enabled_ui(file_target, |ui| {
                        octa::ui::control_row::control_line(ui, |ui| {
                            let mut tmp = state.target_path.to_string_lossy().into_owned();
                            let path =
                                ui.add(egui::TextEdit::singleline(&mut tmp).desired_width(380.0));
                            typing |= path.has_focus();
                            if path.changed() {
                                state.target_path = PathBuf::from(&tmp);
                                state.kind = WriteBackKind::from_path(&state.target_path);
                            }
                            // Two doors, because a Save dialog asks to overwrite an
                            // existing file, which Write never does: it adds a
                            // table. The Open dialog asks nothing.
                            let off = octa::i18n::t("dialog.swb_file_target_off");
                            let dialog = || {
                                rfd::FileDialog::new()
                                    .set_title(octa::i18n::t("dialog.swb_browse_title"))
                                    .add_filter(
                                        "DuckDB / SQLite",
                                        &["duckdb", "ddb", "sqlite", "db", "sqlite3"],
                                    )
                            };
                            let existing = ui
                                .button(octa::i18n::t("dialog.swb_pick_existing"))
                                .on_hover_text(octa::i18n::t("dialog.swb_pick_existing_hint"))
                                .on_disabled_hover_text(&off)
                                .clicked();
                            let new = ui
                                .button(octa::i18n::t("dialog.swb_pick_new"))
                                .on_hover_text(octa::i18n::t("dialog.swb_pick_new_hint"))
                                .on_disabled_hover_text(&off)
                                .clicked();
                            let picked = if existing {
                                dialog().pick_file()
                            } else if new {
                                dialog().save_file()
                            } else {
                                None
                            };
                            if let Some(p) = picked {
                                state.target_path = p;
                                state.kind = WriteBackKind::from_path(&state.target_path);
                            }
                        });
                    });
                    ui.end_row();

                    // Whether Write adds to a file or makes one, said before
                    // it happens.
                    if file_target && !state.target_path.as_os_str().is_empty() {
                        ui.label("");
                        let key = if state.target_path.is_file() {
                            "dialog.swb_target_exists"
                        } else {
                            "dialog.swb_target_new"
                        };
                        ui.label(egui::RichText::new(octa::i18n::t(key)).small().weak());
                        ui.end_row();
                    }

                    ui.label(octa::i18n::t("dialog.swb_format"));
                    ui.add_enabled_ui(file_target, |ui| {
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut state.kind, WriteBackKind::DuckDb, "DuckDB");
                            ui.radio_value(&mut state.kind, WriteBackKind::Sqlite, "SQLite");
                        });
                    });
                    ui.end_row();

                    ui.label(octa::i18n::t("dialog.swb_schema"));
                    ui.add_enabled_ui(!file_target || state.kind == WriteBackKind::DuckDb, |ui| {
                        let field = egui::TextEdit::singleline(&mut state.schema);
                        typing |= ui.add(field.desired_width(200.0)).has_focus();
                    });
                    ui.end_row();

                    ui.label(octa::i18n::t("dialog.swb_table"));
                    let field = egui::TextEdit::singleline(&mut state.table);
                    typing |= ui.add(field.desired_width(200.0)).has_focus();
                    ui.end_row();

                    ui.label(octa::i18n::t("dialog.swb_mode"));
                    octa::ui::control_row::control_line(ui, |ui| {
                        for mode in [
                            WriteBackMode::Create,
                            WriteBackMode::Replace,
                            WriteBackMode::Append,
                            WriteBackMode::Update,
                        ] {
                            let db_mode = mode.for_db(Vec::new());
                            let why = mode_blocked(engine, &db_mode);
                            let (label, hint) = mode_text(&db_mode);
                            let entry = egui::RadioButton::new(state.mode == mode, label);
                            let mut entry = ui.add_enabled(why.is_none(), entry);
                            if let Some(why) = why {
                                entry = entry.on_disabled_hover_text(why);
                            } else if !hint.is_empty() {
                                entry = entry.on_hover_text(hint);
                            }
                            if entry.clicked() {
                                state.mode = mode;
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("");
                    ui.add_enabled_ui(file_target && state.kind == WriteBackKind::DuckDb, |ui| {
                        ui.checkbox(
                            &mut state.create_schema_if_missing,
                            octa::i18n::t("dialog.swb_create_schema"),
                        );
                    });
                    ui.end_row();
                });

            if updating {
                ui.add_space(6.0);
                state.keys.show(ui, "swb_key_columns", engine, &columns);
            }
            ui.add_space(6.0);
            ui.label(egui::RichText::new(octa::i18n::t("dialog.swb_preview")).strong());
            ui.add_space(2.0);
            egui::ScrollArea::vertical()
                .id_salt("sql_write_back_preview")
                .max_height(120.0)
                .show(ui, |ui| {
                    let mut p = preview_sql.clone();
                    ui.add(
                        egui::TextEdit::multiline(&mut p)
                            .interactive(false)
                            .desired_rows(4)
                            .font(egui::TextStyle::Monospace),
                    );
                });

            if let Some(err) = &state.error {
                ui.add_space(4.0);
                ui.colored_label(egui::Color32::from_rgb(220, 80, 80), err);
            }

            ui.add_space(8.0);
            octa::ui::control_row::control_line(ui, |ui| {
                if ui.button(octa::i18n::t("common.cancel")).clicked() {
                    close = true;
                }
                let why = match updating {
                    true => state.keys.blocked(engine),
                    false => None,
                };
                let enabled = !state.table.trim().is_empty()
                    && (state.db_conn_id.is_some() || !state.target_path.as_os_str().is_empty())
                    && why.is_none()
                    && state.update.is_none();
                let write = ui.add_enabled(
                    enabled,
                    egui::Button::new(octa::i18n::t("dialog.swb_write")),
                );
                let write = match why {
                    Some(why) => write.on_disabled_hover_text(why),
                    None => write,
                };
                if write.clicked() {
                    do_write = true;
                }
                if state.update.is_some() {
                    ui.spinner();
                    ui.label(octa::i18n::t("dialog.swu_counting"));
                }
            });
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if close || do_write {
                DialogSize::Normal
            } else {
                size
            },
        )
    });

    if close {
        return;
    }

    if updating
        && !typing
        && let Some(conn) = app.write_back_conn(&state)
    {
        let schema = target_schema(&conn, &state.schema);
        app.look_up_keys(ctx, &mut state.keys, &conn, &schema, state.table.trim());
    }

    if do_write && updating {
        state.error = app.start_update(ctx, &mut state, &columns).err();
        app.tabs[app.active_tab].sql_write_back = Some(state);
        return;
    }

    if do_write && state.db_conn_id.is_some() {
        // Live-database target: write the displayed result rows through the
        // engine connector (batched INSERTs), gated on the connection's
        // allow-writes switch. Synchronous like the file path beside it.
        let conn_id = state.db_conn_id.clone().expect("checked");
        let Some(conn) = app
            .settings
            .db_connections
            .iter()
            .find(|c| c.id == conn_id)
            .cloned()
        else {
            state.error = Some(octa::i18n::t("sql.server_conn_gone"));
            app.tabs[app.active_tab].sql_write_back = Some(state);
            return;
        };
        let result = match app.write_back_rows(&state) {
            Ok(rows) => rows,
            Err(e) => {
                state.error = Some(e);
                app.tabs[app.active_tab].sql_write_back = Some(state);
                return;
            }
        };
        let schema = target_schema(&conn, &state.schema);
        let mode = state.mode.for_db(Vec::new());
        let outcome = octa::db::ensure_write_allowed(&conn, None).and_then(|_| {
            let secret = octa::ui::settings::db_secrets::get_db_secret(&conn.id, &app.settings);
            let ssh_secret =
                octa::ui::settings::db_secrets::get_ssh_secret(&conn.id, &app.settings);
            // Reused connector; safe to retry on a stale cached connection
            // because write_table runs in one rolled-back-on-error transaction.
            app.db_conn_cache
                .with_conn(&conn, secret.as_deref(), ssh_secret.as_deref(), |c| {
                    c.write_table(None, &schema, state.table.trim(), mode.clone(), &result)
                })
        });
        match outcome {
            Ok(report) => {
                app.status_message = Some((
                    format!(
                        "{} {} {} {}.{} @ {}",
                        octa::i18n::t("dialog.swb_wrote"),
                        report.rows_written,
                        octa::i18n::t("dialog.swb_rows_to"),
                        schema,
                        state.table.trim(),
                        conn.name
                    ),
                    std::time::Instant::now(),
                ));
                if let Some(warning) = app.write_back_warning(&state, report.rows_written, false) {
                    app.tabs[app.active_tab].parse_error_banner = Some(warning);
                }
            }
            Err(e) => {
                state.error = Some(format!("{e:#}"));
                app.tabs[app.active_tab].sql_write_back = Some(state);
            }
        }
        return;
    }

    if do_write {
        // Parts that ran on their servers are written from their answers.
        let pane = &app.tabs[app.active_tab].sql;
        let last_query = pane
            .ran_as
            .clone()
            .unwrap_or_else(|| pane.last_query.clone());
        let schema = if state.kind == WriteBackKind::DuckDb && !state.schema.trim().is_empty() {
            Some(state.schema.trim().to_string())
        } else {
            None
        };
        // Guard against the in-place footer: writing to the open file's
        // current `meta.table_name` would collide with the diff-save path.
        if app.writes_over_own_table(&state) {
            state.error = Some(octa::i18n::t("dialog.swb_err_collide"));
            app.tabs[app.active_tab].sql_write_back = Some(state);
            return;
        }
        let mode = match state.mode {
            WriteBackMode::Create => WriteMode::Create,
            WriteBackMode::Replace => WriteMode::Replace,
            WriteBackMode::Append => WriteMode::Append,
            WriteBackMode::Update => unreachable!("updates left above"),
        };
        let target = WriteTarget {
            path: state.target_path.clone(),
            kind: state.kind.to_attach(),
            schema: schema.clone(),
            table: state.table.trim().to_string(),
            mode,
            // The file writer persists the result of a SELECT. Writing rows
            // (the open table, a server's result) is that same write with a
            // trivial query over a workspace holding just them, so there is
            // one writer, not two.
            source_query: if app.writes_rows(&state) {
                "SELECT * FROM data".to_string()
            } else {
                last_query
            },
            create_schema_if_missing: state.create_schema_if_missing,
        };
        // A throwaway workspace for rows, like `src/cli/sql.rs` builds per
        // run: the tab may never have opened the SQL panel, and a long-lived
        // one could be holding a `data` snapshot older than the current edits.
        let result = if app.writes_rows(&state) {
            let mut rows = match app.write_back_rows(&state) {
                Ok(rows) => rows,
                Err(e) => {
                    state.error = Some(e);
                    app.tabs[app.active_tab].sql_write_back = Some(state);
                    return;
                }
            };
            // The workspace holds a zoned column's clock; the file gets the
            // moment, in UTC.
            octa::data::date_infer::zones_to_utc(&mut rows);
            octa::sql::SqlWorkspace::new().and_then(|mut ws| {
                ws.set_active_table(&rows)?;
                ws.write_result_to_db(&target)
            })
        } else {
            let tab = &mut app.tabs[app.active_tab];
            match tab.sql_workspace.as_mut() {
                Some(ws) => ws.write_result_to_db(&target),
                None => {
                    state.error = Some(octa::i18n::t("dialog.swb_err_no_ws"));
                    tab.sql_write_back = Some(state);
                    return;
                }
            }
        };
        match result {
            Ok(report) => {
                let warning = app.write_back_warning(&state, report.rows_written, report.cut);
                app.status_message = Some((
                    format!(
                        "{} {} {} {}",
                        octa::i18n::t("dialog.swb_wrote"),
                        report.rows_written,
                        octa::i18n::t("dialog.swb_rows_to"),
                        report.target_display
                    ),
                    std::time::Instant::now(),
                ));
                app.reload_written_file(&state.target_path);
                if let Some(warning) = warning {
                    app.tabs[app.active_tab].parse_error_banner = Some(warning);
                }
            }
            Err(e) => {
                // `{e:#}`: the plain form is only the outermost context,
                // "writing result to ...", without the reason.
                state.error = Some(format!("{e:#}"));
                app.tabs[app.active_tab].sql_write_back = Some(state);
            }
        }
        return;
    }

    // Either still open with no action, or `open == true` but user is still
    // editing - put the state back.
    app.tabs[app.active_tab].sql_write_back = Some(state);
}

/// The schema a write goes to when the field is empty or still says `main`:
/// the one the engine itself uses by default.
fn target_schema(conn: &octa::db::DbConnection, typed: &str) -> String {
    if typed.trim().is_empty() || typed.trim() == "main" {
        match conn.engine {
            octa::db::DbEngine::Postgres
            | octa::db::DbEngine::Redshift
            | octa::db::DbEngine::CockroachDb
            | octa::db::DbEngine::YugabyteDb => "public".to_string(),
            // A MongoDB or Cosmos DB database and a Cassandra keyspace are
            // the schema.
            octa::db::DbEngine::MySql
            | octa::db::DbEngine::Exasol
            | octa::db::DbEngine::BigQuery
            | octa::db::DbEngine::MongoDb
            | octa::db::DbEngine::Cassandra
            | octa::db::DbEngine::CosmosDb => conn.database.clone(),
            // One level of tables, listed under `main` as a SQLite file's are.
            octa::db::DbEngine::Elasticsearch
            | octa::db::DbEngine::OpenSearch
            | octa::db::DbEngine::DynamoDb => "main".to_string(),
            // The Database field names the Google Cloud project; the
            // Firestore database most projects have is `(default)`.
            octa::db::DbEngine::Firestore => "(default)".to_string(),
            octa::db::DbEngine::Mssql => "dbo".to_string(),
            octa::db::DbEngine::DuckDb | octa::db::DbEngine::Sqlite => "main".to_string(),
            // Oracle's default schema is the connecting user's own, and
            // the catalog stores it folded to upper case.
            // HANA's too, and it folds unquoted names to upper case as well.
            octa::db::DbEngine::Oracle | octa::db::DbEngine::Hana => conn.username.to_uppercase(),
            octa::db::DbEngine::ClickHouse => "default".to_string(),
            // Trino names no schema by default; its connectors differ, and
            // the write-back dialog asks for one anyway.
            octa::db::DbEngine::Trino => "default".to_string(),
            // Athena's schema is a Glue database, and the connection names
            // the one it opened.
            octa::db::DbEngine::Athena => conn.database.clone(),
            octa::db::DbEngine::Snowflake => "PUBLIC".to_string(),
            octa::db::DbEngine::Databricks => "default".to_string(),
        }
    } else {
        typed.trim().to_string()
    }
}

fn compose_preview(state: &SqlWriteBackState, last_query: &str) -> String {
    let body = last_query.trim().trim_end_matches(';');
    let qualified = match state.kind {
        WriteBackKind::DuckDb => {
            let schema = if state.schema.trim().is_empty() {
                "main".to_string()
            } else {
                state.schema.trim().to_string()
            };
            format!("\"{}\".\"{}\"", schema, state.table.trim())
        }
        WriteBackKind::Sqlite => format!("\"{}\"", state.table.trim()),
    };
    match state.mode {
        WriteBackMode::Create => format!("CREATE TABLE {qualified} AS\n{body}"),
        WriteBackMode::Replace => format!("CREATE OR REPLACE TABLE {qualified} AS\n{body}"),
        WriteBackMode::Append => format!("INSERT INTO {qualified}\n{body}"),
        WriteBackMode::Update => octa::i18n::t("dialog.swu_preview"),
    }
}

fn default_table_name_hint(query: &str) -> String {
    // Heuristic: use the first ALIAS we can spot after FROM, otherwise
    // fall back to "result". The user can rewrite the name in the dialog.
    let lower = query.to_ascii_lowercase();
    if let Some(idx) = lower.find(" from ")
        && let Some(token) = lower[idx + 6..]
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '(')
            .find(|s| !s.is_empty())
    {
        let cleaned: String = token
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    "result".to_string()
}

#[cfg(test)]
#[path = "sql_write_back_tests.rs"]
mod tests;
