//! The multi-search panel: one search over every open tab, or over chosen
//! places (databases, cloud folders, folders on this computer).
//!
//! * **All open tabs** runs at once on the UI thread: the tabs are in memory,
//!   and a `RowMatcher` over them is quicker than copying them to a worker.
//! * **Chosen places...** goes through the run flow (`dialogs/run_flow.rs`):
//!   the Where window, Before running, then `octa::data::source_search::run`
//!   on a worker, whose hits stream into [`MultiSearchState::results`].
//!
//! A click on a hit opens where it came from and puts the cursor on the
//! cell. A file that loads in the background gets the cursor when it lands
//! ([`OctaApp::focus_pending_hit`], called from `apply_loaded_table_with`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::data::multi_search::{self, HitOrigin, MultiSearchHit, MultiSearchScope};
use octa::data::source_search::{MAX_HITS_PER_SOURCE, MAX_HITS_TOTAL, SNIPPET_CHARS};
use octa::data::sources::{Find, Work};
use octa::data::{self, SearchMode};
use octa::i18n::t;
use octa::ui;

use super::dialogs::run_flow::Places;
use super::state::OctaApp;

/// Where a clicked hit waits to put the cursor: a file being loaded, or a
/// cloud object being downloaded (then the file it lands as).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HitAt {
    Path(PathBuf),
    Cloud { conn_id: String, key: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HitFocus {
    pub(crate) at: HitAt,
    pub(crate) row: usize,
    pub(crate) col: usize,
}

/// Per-app state for the multi-search panel.
pub(crate) struct MultiSearchState {
    pub(crate) visible: bool,
    pub(crate) query: String,
    pub(crate) mode: SearchMode,
    pub(crate) scope: MultiSearchScope,
    /// Hits, written by the UI thread (open tabs) or the search worker
    /// (chosen places), read every frame. At most `MAX_HITS_TOTAL`.
    pub(crate) results: Arc<Mutex<Vec<MultiSearchHit>>>,
    /// A pattern that does not compile.
    pub(crate) last_error: Option<String>,
    /// Places the last search over chosen places did not search in full,
    /// one line each.
    pub(crate) notes: Vec<String>,
    /// The places of the last search over chosen places, ticked again when
    /// the Where window opens for the next one.
    pub(crate) last_places: Option<Places>,
    /// What that search looked for: a database hit opens its table with it.
    pub(crate) searched: Option<Find>,
    /// One-frame request to put the cursor in the query field.
    pub(crate) focus_query: bool,
    /// A search has run this session, so an empty list means "no hits".
    pub(crate) scan_completed: bool,
}

impl MultiSearchState {
    pub(crate) fn new(default_mode: SearchMode) -> Self {
        Self {
            visible: false,
            query: String::new(),
            mode: default_mode,
            scope: MultiSearchScope::default(),
            results: Arc::new(Mutex::new(Vec::new())),
            last_error: None,
            notes: Vec::new(),
            last_places: None,
            searched: None,
            focus_query: false,
            scan_completed: false,
        }
    }
}

impl OctaApp {
    /// A search over chosen places is planning or running.
    pub(crate) fn multi_search_running(&self) -> bool {
        self.run_flow
            .as_ref()
            .is_some_and(|f| f.work == Work::Search && f.busy())
    }

    fn stop_multi_search(&mut self) {
        if let Some(flow) = self.run_flow.as_ref().filter(|f| f.work == Work::Search) {
            flow.stop();
        }
    }

    /// Show or hide the panel. Hiding it stops a search that is running.
    pub(crate) fn toggle_multi_search(&mut self) {
        if self.multi_search.visible {
            self.stop_multi_search();
            self.multi_search.visible = false;
        } else {
            self.multi_search.visible = true;
            self.multi_search.focus_query = true;
        }
    }

    /// Search: the open tabs at once, or chosen places through the Where
    /// window and Before running.
    pub(crate) fn start_multi_search(&mut self) {
        self.multi_search.last_error = None;
        if self.multi_search.query.is_empty() {
            return;
        }
        let matcher =
            data::search::RowMatcher::new(&self.multi_search.query, self.multi_search.mode);
        if matches!(matcher, data::search::RowMatcher::Invalid) {
            self.multi_search.last_error = Some(t("gui.ms_bad_pattern"));
            self.multi_search.scan_completed = true;
            return;
        }
        if self.multi_search.scope == MultiSearchScope::Places {
            self.open_source_search();
            return;
        }
        let mut all = Vec::new();
        for (idx, tab) in self.tabs.iter().enumerate() {
            if tab.table.col_count() == 0 {
                continue;
            }
            let source_path = tab.table.source_path.as_ref().map(PathBuf::from);
            let mut hits = multi_search::search_table(
                &tab.table,
                &matcher,
                &tab.title_display(),
                source_path,
                Some(idx),
                SNIPPET_CHARS,
            );
            hits.truncate(MAX_HITS_PER_SOURCE);
            all.extend(hits);
            if all.len() >= MAX_HITS_TOTAL {
                all.truncate(MAX_HITS_TOTAL);
                break;
            }
        }
        *self
            .multi_search
            .results
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = all;
        self.multi_search.notes.clear();
        self.multi_search.scan_completed = true;
    }

    /// Open where `hit` came from and put the cursor on its cell; see the
    /// module docs for each kind of place.
    pub(crate) fn jump_to_multi_search_hit(&mut self, ctx: &egui::Context, hit: MultiSearchHit) {
        if let Some(i) = hit.tab_idx
            && i < self.tabs.len()
        {
            self.active_tab = i;
            self.focus_cell_in_active_tab(hit.row, hit.col);
            return;
        }
        match hit.origin {
            Some(HitOrigin::Db {
                conn_id,
                catalog,
                schema,
                table,
            }) => {
                let find = self.multi_search.searched.clone().unwrap_or_else(|| Find {
                    text: self.multi_search.query.clone(),
                    mode: self.multi_search.mode,
                });
                let open = self.tabs.iter().position(|t| {
                    t.db_origin.as_ref().is_some_and(|o| {
                        o.conn_id == conn_id
                            && o.catalog == catalog
                            && o.schema == schema
                            && o.table == table
                    })
                });
                if let Some(i) = open {
                    self.active_tab = i;
                    let tab = &mut self.tabs[i];
                    tab.search_text = find.text;
                    tab.search_mode = find.mode;
                    tab.filter_dirty = true;
                    return;
                }
                self.pending_db_search = Some((
                    HitOrigin::Db {
                        conn_id: conn_id.clone(),
                        catalog: catalog.clone(),
                        schema: schema.clone(),
                        table: table.clone(),
                    },
                    find,
                ));
                self.open_db_table(ctx, conn_id, catalog, schema, table);
            }
            Some(HitOrigin::Cloud {
                conn_id,
                key,
                table,
            }) => {
                if table.is_none() {
                    let open = self.tabs.iter().position(|t| {
                        t.cloud_origin
                            .as_ref()
                            .is_some_and(|o| o.conn_id == conn_id && o.key == key)
                    });
                    if let Some(i) = open {
                        self.active_tab = i;
                        self.focus_cell_in_active_tab(hit.row, hit.col);
                        return;
                    }
                    self.pending_hit = Some(HitFocus {
                        at: HitAt::Cloud {
                            conn_id: conn_id.clone(),
                            key: key.clone(),
                        },
                        row: hit.row,
                        col: hit.col,
                    });
                }
                let name = key.rsplit('/').next().unwrap_or(&key).to_string();
                self.open_cloud_object(ctx, conn_id, key, name);
            }
            Some(HitOrigin::FileTable(name)) => {
                let Some(path) = hit.source_path else {
                    return;
                };
                let target = path.to_string_lossy();
                let open = self.tabs.iter().position(|t| {
                    t.table.source_path.as_deref() == Some(&*target)
                        && t.sheet_name.as_deref() == Some(&*name)
                });
                match open {
                    Some(i) => self.active_tab = i,
                    None => self.load_tables(path, vec![name], None),
                }
                self.focus_cell_in_active_tab(hit.row, hit.col);
            }
            None => {
                let Some(path) = hit.source_path else {
                    return;
                };
                if let Some(i) = self.find_tab_by_path(&path) {
                    self.active_tab = i;
                    self.focus_cell_in_active_tab(hit.row, hit.col);
                    return;
                }
                self.pending_hit = Some(HitFocus {
                    at: HitAt::Path(path.clone()),
                    row: hit.row,
                    col: hit.col,
                });
                self.load_file(path);
            }
        }
    }

    /// A cloud object a hit waits for has downloaded to `path`: wait for
    /// that file instead.
    pub(crate) fn retarget_cloud_hit(&mut self, conn_id: &str, key: &str, path: &Path) {
        if let Some(h) = self.pending_hit.as_mut()
            && h.at
                == (HitAt::Cloud {
                    conn_id: conn_id.to_string(),
                    key: key.to_string(),
                })
        {
            h.at = HitAt::Path(path.to_path_buf());
        }
    }

    /// A file landed (`landed`: it is the one the waiting hit wants). The
    /// waiting hit is taken either way, like `pending_pair_compare`, so a
    /// file that failed to load cannot move the cursor when opened later.
    pub(crate) fn focus_pending_hit(&mut self, landed: bool) {
        if let Some(h) = self.pending_hit.take()
            && landed
        {
            self.focus_cell_in_active_tab(h.row, h.col);
        }
    }

    fn focus_cell_in_active_tab(&mut self, row: usize, col: usize) {
        let row_height =
            (self.settings.font_size * self.zoom_percent as f32 / 100.0 * 2.0).max(26.0);
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if row >= tab.table.row_count() || col >= tab.table.col_count() {
            return;
        }
        tab.view_mode = data::ViewMode::Table;
        tab.table_state.selected_cell = Some((row, col));
        tab.table_state.selected_rows.clear();
        tab.table_state.selected_cols.clear();
        tab.table_state.set_scroll_y(row as f32 * row_height);
        if col < tab.table_state.col_widths.len() {
            let col_left: f32 = tab.table_state.col_widths[..col].iter().sum();
            tab.table_state.set_scroll_x(col_left);
        }
    }

    fn find_tab_by_path(&self, path: &Path) -> Option<usize> {
        let target = path.to_string_lossy();
        self.tabs
            .iter()
            .position(|t| t.table.source_path.as_deref() == Some(&*target))
    }

    /// The docked panel. Returns at once when hidden.
    pub(crate) fn render_multi_search_panel(&mut self, parent_ui: &mut egui::Ui) {
        if !self.multi_search.visible {
            return;
        }
        let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
        // Leave the table something to live in once the window is small;
        // `panel_fit::clamp` is a no-op on a normal window.
        let (default_size, min_size) =
            octa::ui::panel_fit::clamp(parent_ui.available_height(), 220.0, 140.0);
        egui::Panel::bottom("multi_search_panel")
            .resizable(true)
            .default_size(default_size)
            .min_size(min_size)
            .show(parent_ui, |ui| {
                let mut run_clicked = false;
                let mut stop_clicked = false;
                let mut close_clicked = false;
                let mut places_picked = false;
                let running = self.multi_search_running();

                octa::ui::control_row::control_line(ui, |ui| {
                    ui.label(
                        egui::RichText::new(t("multi_search.title"))
                            .strong()
                            .color(colors.text_primary),
                    );
                    ui.separator();
                    ui.label(t("multi_search.scope"));
                    let before = self.multi_search.scope;
                    let scope = &mut self.multi_search.scope;
                    egui::ComboBox::from_id_salt("multi_search_scope")
                        .selected_text(scope.label_t())
                        .show_ui(ui, |ui| {
                            for s in [MultiSearchScope::AllOpenTabs, MultiSearchScope::Places] {
                                ui.selectable_value(scope, s, s.label_t());
                            }
                        })
                        .response
                        .on_hover_text(t("multi_search.scope_hint"));
                    places_picked = before != self.multi_search.scope
                        && self.multi_search.scope == MultiSearchScope::Places;
                    ui.label(t("multi_search.mode"));
                    let mode = &mut self.multi_search.mode;
                    egui::ComboBox::from_id_salt("multi_search_mode")
                        .selected_text(mode.label_t())
                        .show_ui(ui, |ui| {
                            for m in [SearchMode::Plain, SearchMode::Wildcard, SearchMode::Regex] {
                                ui.selectable_value(mode, m, m.label_t());
                            }
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text(t("multi_search.close_hint"))
                            .clicked()
                        {
                            close_clicked = true;
                        }
                    });
                });

                octa::ui::control_row::control_line(ui, |ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.multi_search.query)
                            .desired_width(200.0)
                            .hint_text(t("multi_search.query_hint")),
                    );
                    if std::mem::take(&mut self.multi_search.focus_query) {
                        resp.request_focus();
                    }
                    if resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !running
                    {
                        run_clicked = true;
                    }
                    if running {
                        if ui
                            .button(t("common.cancel"))
                            .on_hover_text(t("run.stop_hint"))
                            .clicked()
                        {
                            stop_clicked = true;
                        }
                    } else if ui
                        .button(t("multi_search.search"))
                        .on_hover_text(t("multi_search.search_hint"))
                        .clicked()
                    {
                        run_clicked = true;
                    }
                });

                if let Some(msg) = &self.multi_search.last_error {
                    ui.colored_label(colors.error, msg);
                }
                let hit_count = self
                    .multi_search
                    .results
                    .lock()
                    .map(|r| r.len())
                    .unwrap_or(0);
                octa::ui::control_row::control_line(ui, |ui| {
                    if running {
                        ui.add(egui::Spinner::new().size(12.0));
                        ui.label(format!("{hit_count} {}", t("multi_search.hits")));
                    } else if self.multi_search.scan_completed {
                        ui.label(format!("{hit_count} {}", t("multi_search.hits")));
                        if hit_count >= MAX_HITS_TOTAL {
                            ui.colored_label(
                                colors.warning,
                                format!("({} {})", t("multi_search.capped_at"), MAX_HITS_TOTAL),
                            );
                        }
                    } else {
                        ui.label(
                            egui::RichText::new(t("multi_search.type_query"))
                                .color(colors.text_secondary),
                        );
                    }
                });

                self.render_notes(ui);
                ui.separator();
                self.render_multi_search_results(ui);

                if stop_clicked {
                    self.stop_multi_search();
                }
                if close_clicked {
                    self.stop_multi_search();
                    self.multi_search.visible = false;
                }
                if places_picked {
                    self.open_source_search();
                } else if run_clicked {
                    self.start_multi_search();
                }
            });
    }

    /// The places the last search did not search in full, folded into one
    /// line that opens to the reasons.
    fn render_notes(&mut self, ui: &mut egui::Ui) {
        if self.multi_search.notes.is_empty() {
            return;
        }
        let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
        let id = ui.make_persistent_id("multi_search_notes");
        let (toggle, _, _) =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
                .show_header(ui, |ui| {
                    ui.colored_label(
                        colors.warning,
                        t("multi_search.notes")
                            .replace("{n}", &self.multi_search.notes.len().to_string()),
                    );
                })
                .body(|ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("multi_search_notes_scroll")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            for line in &self.multi_search.notes {
                                ui.add(egui::Label::new(line.as_str()).selectable(true).wrap());
                            }
                        });
                });
        toggle.on_hover_text(t("multi_search.notes_hint"));
    }

    fn render_multi_search_results(&mut self, ui: &mut egui::Ui) {
        let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
        // Snapshot the hits so the lock is dropped before a click borrows the app.
        let hits: Vec<MultiSearchHit> = self
            .multi_search
            .results
            .lock()
            .map(|r| r.clone())
            .unwrap_or_default();
        let mut clicked: Option<MultiSearchHit> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for hit in &hits {
                    let label = t("gui.ms_hit")
                        .replace("{source}", &hit.source_label)
                        .replace("{row}", &(hit.row + 1).to_string())
                        .replace("{column}", &hit.column_name)
                        .replace("{snippet}", &hit.snippet);
                    let resp = ui.add(
                        egui::Label::new(egui::RichText::new(label).color(colors.text_primary))
                            .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        clicked = Some(hit.clone());
                    }
                    resp.on_hover_text(
                        t("gui.ms_hit_hint")
                            .replace("{row}", &(hit.row + 1).to_string())
                            .replace("{col}", &(hit.col + 1).to_string()),
                    );
                }
            });
        if let Some(hit) = clicked {
            let ctx = ui.ctx().clone();
            self.jump_to_multi_search_hit(&ctx, hit);
        }
    }
}

#[cfg(test)]
#[path = "multi_search_tests.rs"]
mod tests;
