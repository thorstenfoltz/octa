//! Find a command (Ctrl+K): a window searching every command. Picking one
//! queues it (`shortcuts::queue_command`) and it runs next frame as its shortcut
//! would, except that a focused text field does not hold it back
//! (`shortcuts::command_firing`): the user asked for it by name.

use eframe::egui;
use egui::text::{LayoutJob, TextFormat};
use strum::IntoEnumIterator;

use octa::data::ViewMode;
use octa::i18n::{t, t_english};
use octa::ui::command_match::rank;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};
use octa::ui::shortcuts::{ShortcutAction as SA, queue_command};
use octa::ui::toolbar::{OPEN_AS_FORMATS, ToolbarAction};

use super::state::OctaApp;

fn window_id() -> egui::Id {
    egui::Id::new("octa_command_search")
}

fn size_key() -> egui::Id {
    window_id().with("octa_dlg_size")
}

/// The search field. Its focus decides who gets the arrow keys, Enter and Escape.
fn field_id() -> egui::Id {
    window_id().with("query")
}

#[derive(Default)]
pub(crate) struct CommandSearchState {
    query: String,
    selected: usize,
    prev_focus: Option<egui::Id>,
    focus_set: bool,
}

/// Features that live inside a dialog and have no command of their own: the
/// name the dialog gives them, and the command that opens that dialog. Find a
/// command lists each under its own name. A new kind, method or option inside
/// a dialog gets a line here (CLAUDE.md, "Findable by name").
pub(crate) const INSIDE: &[(&str, SA)] = &[
    ("chart.seasonality_to_table", SA::OpenChart),
    ("retype.zones_heading", SA::OpenRetypeColumn),
    ("enum2.scope_places", SA::MultiSearch),
    ("gui.kind_pareto", SA::OpenChart),
    ("dialog.tc_kind_working_days", SA::OpenTimeCalc),
    ("dialog.vf_count_words", SA::ColumnValueFrequency),
    ("dialog.vf_count_pairs", SA::ColumnValueFrequency),
    ("outliers.method_neighbours", SA::OpenOutliers),
    ("calc.kind_previous", SA::OpenCalculatedColumn),
    ("calc.kind_next", SA::OpenCalculatedColumn),
    ("calc.kind_session", SA::OpenCalculatedColumn),
    ("calc.kind_abc", SA::OpenCalculatedColumn),
    ("graph.only_branch", SA::OpenJsonGraph),
    ("graph.hide_branch", SA::OpenJsonGraph),
    ("graph.area", SA::OpenJsonGraph),
    ("graph.reset", SA::OpenJsonGraph),
    ("refdata.mode_currency", SA::OpenReferenceData),
    ("refdata.mode_inflation", SA::OpenReferenceData),
    ("online.inflation", SA::OpenReferenceData),
    ("refdata.mode_places", SA::OpenReferenceData),
    ("refdata.key_postcode", SA::OpenReferenceData),
    ("refdata.key_kreis", SA::OpenReferenceData),
    ("refdata.key_nuts", SA::OpenReferenceData),
    ("sql.ask_history", SA::ToggleSqlPanel),
    // A new library, the workspace's button: opens the Libraries form.
    ("library.form_new", SA::Libraries),
    // A tab's or a sidebar row's right-click: the form, filled in.
    ("library.add_as", SA::Libraries),
    // The table picker a database or other multi-table file raises on open.
    ("table_picker.open_ticked", SA::OpenFile),
    // The box on every connection form; the database one names them all.
    ("db.assistant_asks", SA::OpenSettings),
    ("ocr.settings_title", SA::OpenSettings),
    // The handle and arrows before every saved connection, endpoint,
    // library and chat profile in Settings.
    ("reorder.drag", SA::OpenSettings),
    // Table View: whether a copy takes hidden columns along.
    ("settings.copy_hidden_columns", SA::OpenSettings),
    // SQL > Editor: problems marked while writing.
    ("settings.sql_mark_problems", SA::OpenSettings),
    ("settings.sql_by_moment", SA::OpenSettings),
    ("settings.join_by_moment", SA::OpenSettings),
    // The Compare view's Ordered and Join results.
    ("compare.open_table", SA::CompareSelectedTabs),
    // The database and cloud connection forms' button.
    ("db.test_connection", SA::OpenSettings),
    // A folder library's choice in the Libraries form.
    ("library.subfolders", SA::Libraries),
    // SQL > Libraries: how far a cloud library with subfolders lists.
    ("settings.library_list_limit", SA::OpenSettings),
    // SQL > Libraries: from which size Parquet is read in the bucket.
    ("settings.library_direct_from", SA::OpenSettings),
    // SQL > Libraries: the question, and how fetched tables are kept.
    ("settings.confirm_same_source_libraries", SA::OpenSettings),
    ("settings.library_reuse_minutes", SA::OpenSettings),
    ("settings.library_cache_limit", SA::OpenSettings),
    ("settings.library_cache_folder", SA::OpenSettings),
    ("settings.keep_library_tables", SA::OpenSettings),
    // Chat / Assistant: what the Ask boxes send and keep.
    ("chat.ask_sample_values", SA::OpenSettings),
    ("chat.ask_history_limit", SA::OpenSettings),
    // Classify with Jev answered by a server of the user's own.
    ("jev.server", SA::OpenSettings),
    // A Google Cloud connection's key for Delta and Iceberg tables.
    ("cloud.gcs_hmac_id", SA::OpenSettings),
    // The Pivot dialog's button that writes a native Excel pivot table.
    ("dialog.pv_excel", SA::OpenPivot),
    // The cloud connection form's Hugging Face kind.
    ("cloud.hf_dataset", SA::OpenSettings),
    // A file kind with no control of its own: an e-invoice opens as tables.
    ("file_menu.e_invoices", SA::OpenFile),
    ("file_menu.sheet_tables", SA::OpenFile),
    // A workbook opens as Excel shows it: hidden rows and columns, merges.
    ("inside.excel_hidden_merged", SA::OpenFile),
    ("dialog.msort_own_order", SA::OpenMultiSort),
    // Save to database: change the rows that are there, add the others.
    ("dialog.swb_mode_update", SA::SaveTableToDb),
    // The SQL editor's target: a server, in its own language (MongoDB too).
    ("sql.run_on", SA::ToggleSqlPanel),
    // The editor keeps the name SQL; NoSQL databases are queried there too.
    ("sql.other_languages_note", SA::ToggleSqlPanel),
    // Find duplicates: the Merge mode and its rules per column.
    ("merge.mode", SA::FindDuplicates),
    // Find near-duplicates: merge each group, after a confirm step.
    ("merge.out_merge", SA::OpenFuzzyDuplicates),
    // Save As: the character set of a CSV, TSV, text or fixed-width file.
    ("charset.label", SA::SaveFileAs),
    // Saving files: the question about time zones and its standing answer.
    ("settings.time_zones", SA::OpenSettings),
    // Save As: fixed-width text, with its Columns section.
    ("fmtname.fwf", SA::SaveFileAs),
    // Split into files: one workbook, a sheet per value.
    ("partwb.one_workbook", SA::OpenPartition),
    // A file kind with no control of its own: Word and Writer tables open.
    ("inside.word_writer_tables", SA::OpenFile),
    // Opening files: how many of them open at once.
    ("doctables.auto_open", SA::OpenSettings),
    // Right-click Hide on a connection or library in the side trees; the
    // tree's Hidden line shows them again.
    ("sidebar.hide", SA::ToggleDbBrowser),
    ("sidebar.hide", SA::ToggleCloudBrowser),
    ("sidebar.hide", SA::ToggleSqlPanel),
    // The dimmed "view" after a view's name in the Databases tree.
    ("db.view_mark", SA::ToggleDbBrowser),
    // Export tables: Where, this computer or a cloud folder.
    ("dialog.dbx_where", SA::OpenDbExport),
    // A BigQuery connection's project that runs and pays for the queries.
    ("db.bq_also_show", SA::OpenSettings),
    // An Elasticsearch or OpenSearch connection on a trusted network.
    ("db.password_over_http", SA::OpenSettings),
    ("settings.ask_copy_gb", SA::OpenSettings),
    ("settings.ask_copy_rows", SA::OpenSettings),
];

/// A Settings row's label without its closing colon (` :` in French), so
/// it reads as a name in the list.
fn unlabel(label: String) -> String {
    label.trim_end_matches([':', ' ']).to_string()
}

/// What picking a row does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Run {
    Command(SA),
    /// **File > Open as**, by the reader's name.
    OpenAs(&'static str),
    /// **View > Reopen as**, by the reader's name.
    ReopenAs(&'static str),
    /// **View > Reopen as > Character set**, by the set's id.
    ReopenCharset(&'static str),
}

/// The submenus that offer formats and character sets, one row for each
/// choice under the submenu's name, as "Open as: CSV". They are no
/// [`SA`]: 35 more rows in Settings > Shortcuts would help nobody.
/// In the order of a `command_rows` entry.
fn submenu_rows() -> impl Iterator<Item = (Run, &'static str, String, String, String)> {
    fn named(of: fn(&str) -> String, submenu: &str, choice: &str) -> String {
        format!("{}: {}", of(submenu).trim_end_matches('.'), of(choice))
    }
    fn row(
        run: Run,
        submenu: &'static str,
        choice: &str,
        place: &str,
    ) -> (Run, &'static str, String, String, String) {
        let hint_of = match run {
            Run::ReopenCharset(_) => "reopen.charset",
            _ => submenu,
        };
        let english = format!("{} {}", named(t_english, submenu, choice), t_english(place));
        (run, hint_of, named(t, submenu, choice), t(place), english)
    }
    let open = OPEN_AS_FORMATS
        .iter()
        .map(|&(key, reader)| row(Run::OpenAs(reader), "file_menu.open_as", key, "menu.file"));
    let reopen = OPEN_AS_FORMATS.iter().map(|&(key, reader)| {
        row(
            Run::ReopenAs(reader),
            "view_menu.reopen_as",
            key,
            "menu.view",
        )
    });
    let charsets = octa::formats::charset::CHARSETS
        .iter()
        // As in the menu: reading UTF-8 finds the byte order mark itself.
        .filter(|c| c.id != octa::formats::charset::UTF8_BOM)
        .map(|c| {
            row(
                Run::ReopenCharset(c.id),
                "view_menu.reopen_as",
                c.key,
                "reopen.charset",
            )
        });
    open.chain(reopen).chain(charsets)
}

/// The key a command's hover text hangs off (`<key>_hint`): its name's, where
/// the menu does not keep the two apart.
fn hint_of(a: SA) -> &'static str {
    match a {
        SA::DeleteColumns => "toolbar.delete_column",
        SA::SortRowsAsc => "edit_menu.sort_asc",
        SA::SortRowsDesc => "edit_menu.sort_desc",
        _ => a.name_key(),
    }
}

/// One listed command, in rank order.
struct Row {
    run: Run,
    /// The catalogue key the hover text hangs off (`<key>_hint`).
    hint_of: &'static str,
    name: String,
    place: String,
    keys: String,
    why: Option<String>,
}

impl OctaApp {
    pub(crate) fn open_command_search(&mut self, ctx: &egui::Context) {
        // Already open, perhaps minimised or with focus elsewhere: bring it back.
        if let Some(st) = &mut self.command_search {
            st.focus_set = false;
            if ctx.data(|d| d.get_temp::<DialogSize>(size_key())) == Some(DialogSize::Minimized) {
                ctx.data_mut(|d| d.insert_temp(size_key(), DialogSize::Normal));
            }
            return;
        }
        self.command_search = Some(CommandSearchState {
            prev_focus: ctx.memory(|m| m.focused()),
            ..Default::default()
        });
    }

    /// Why `a` cannot run now, in the menus' own words. The dispatch
    /// conditions in `shortcuts_dispatch.rs` stay authoritative; this only
    /// greys the row. `command_search_menu_tests.rs` holds it against what the
    /// menus grey, with the commands that do more than their menu entry.
    pub(crate) fn command_unavailable(&self, a: SA) -> Option<String> {
        let tab = &self.tabs[self.active_tab];
        let (table, state) = (&tab.table, &tab.table_state);
        let cell = state.selected_cell;
        let readonly = self.is_readonly();
        let when = |blocked: bool, key: &str| blocked.then(|| t(key));
        let has_table = table.col_count() > 0;
        let need_table = || when(!has_table, "greyed.need_table");
        let need_edit =
            || need_table().or_else(|| when(readonly, "context_menu.header_row_readonly"));
        let need_new_column = || need_table().or_else(|| when(readonly, "calc.readonly_hint"));
        let need_table_view = || {
            need_table()
                .or_else(|| when(tab.view_mode != ViewMode::Table, "greyed.need_table_view"))
        };
        let need_cell = || when(cell.is_none(), "greyed.need_selection");
        let need_text_or_table =
            || when(!has_table && tab.raw_content.is_none(), "greyed.need_table");
        let need_db = || when(tab.db_origin.is_none(), "greyed.need_db_tab");
        let need_file = || when(table.source_path.is_none(), "greyed.need_file");
        let need_split =
            || need_table_view().or_else(|| when(!state.is_split(), "greyed.need_split"));
        let need_tabs = || {
            let picked =
                super::tabs::tiling::tile_members(&self.tab_multi_selection, self.active_tab);
            when(picked.len() < 2, "greyed.need_two_tabs")
        };
        let view =
            |mode: ViewMode, key: &str| when(!tab.available_view_modes().contains(&mode), key);
        match a {
            SA::DuplicateRow
            | SA::InsertRowBelow
            | SA::EditCell
            | SA::LowercaseSelection
            | SA::UppercaseSelection
            | SA::Cut
            | SA::Paste
            | SA::OpenTransform
            | SA::OpenConditionalColumn
            | SA::OpenHashColumns
            | SA::OpenReferenceData
            | SA::OpenAnonymize
            | SA::OpenPseudonymise
            | SA::OpenRestoreValues
            | SA::OpenDedupe
            | SA::OpenImpute
            | SA::OpenRetypeColumn
            | SA::OpenRenameColumns
            | SA::OpenTidyUp
            | SA::OpenTimeCalc
            | SA::InsertColumn
            | SA::FixDuplicateNames => need_edit(),
            SA::OpenCalculatedColumn | SA::OpenBands | SA::OpenConvertUnits => need_new_column(),
            SA::OpenPivot
            | SA::OpenColumnFilter
            | SA::OpenConditionalFormat
            | SA::OpenValidation
            | SA::OpenMultiSort
            | SA::OpenNumberFormat
            | SA::OpenCleanupPanel
            | SA::OpenTimeseries
            | SA::OpenCohorts
            | SA::OpenFunnel
            | SA::OpenRfm
            | SA::OpenCorrelation
            | SA::OpenLookups
            | SA::OpenDistCompare
            | SA::OpenReferential
            | SA::OpenTranspose
            | SA::OpenRandomSample
            | SA::OpenChart
            | SA::OpenSummary
            | SA::OpenQualityReport
            | SA::OpenFileInternals
            | SA::OpenDbCompare
            | SA::ColumnValueFrequency
            | SA::FindDuplicates
            | SA::OpenFuzzyDuplicates
            | SA::OpenOutliers
            | SA::OpenPii
            | SA::OpenReport
            | SA::OpenSepa
            | SA::ExportPdf
            | SA::SaveTableToDb
            | SA::ExportSchema
            | SA::CopyAsMarkdown
            | SA::CopyAsInList
            | SA::CopyAsJson
            | SA::CopyAsInsert
            | SA::Copy
            | SA::FilterToMarked
            | SA::AddBookmark
            | SA::ApplyRecipe
            | SA::FitAllColumns
            | SA::FitAllRows
            | SA::SelectAllRows
            | SA::GoToCell
            | SA::OpenPartition
            | SA::OpenTestData
            | SA::ParseTable
            | SA::CompareWith => need_table(),
            SA::SaveFileAs | SA::SaveWithPassword | SA::SaveToCloud => need_text_or_table(),
            SA::Mark => need_table().or_else(|| {
                when(
                    self.selection_mark_keys().is_empty(),
                    "greyed.need_selection",
                )
            }),
            SA::ClearMark => need_table().or_else(|| {
                let marked = |k| table.marks.contains_key(k);
                when(
                    !self.selection_mark_keys().iter().any(marked),
                    "greyed.need_marks",
                )
            }),
            SA::ClearAllMarks => {
                need_table().or_else(|| when(table.marks.is_empty(), "greyed.need_any_marks"))
            }
            SA::DeleteRow => need_edit()
                .or_else(|| when(tab.hide_row_targets().is_empty(), "greyed.need_selection")),
            SA::DeleteColumns => need_edit().or_else(need_cell),
            SA::ParseCell | SA::ParseRow | SA::ParseColumn | SA::SortRowsAsc | SA::SortRowsDesc => {
                need_table().or_else(need_cell)
            }
            SA::MoveRowUp => need_edit()
                .or_else(need_cell)
                .or_else(|| when(cell.is_some_and(|(r, _)| r == 0), "greyed.row_first")),
            SA::MoveRowDown => need_edit().or_else(need_cell).or_else(|| {
                when(
                    cell.is_some_and(|(r, _)| r + 1 >= table.row_count()),
                    "greyed.row_last",
                )
            }),
            SA::MoveColumnLeft => need_edit()
                .or_else(need_cell)
                .or_else(|| when(cell.is_some_and(|(_, c)| c == 0), "greyed.col_first")),
            SA::MoveColumnRight => need_edit().or_else(need_cell).or_else(|| {
                when(
                    cell.is_some_and(|(_, c)| c + 1 >= table.col_count()),
                    "greyed.col_last",
                )
            }),
            SA::SortColumnsAsc | SA::SortColumnsDesc => {
                need_edit().or_else(|| when(table.col_count() <= 1, "greyed.need_two_cols"))
            }
            SA::DetectDates => need_table().or_else(|| when(readonly, "detect_dates.blocked_hint")),
            SA::ShowHiddenColumns => need_table()
                .or_else(|| when(tab.hidden_columns.is_empty(), "greyed.need_hidden_cols")),
            SA::ShowHiddenRows => need_table()
                .or_else(|| when(table.hidden_rows.is_empty(), "greyed.need_hidden_rows")),
            SA::HideSelectedColumns => tab.hide_columns_block(),
            SA::HideSelectedRows => tab.hide_rows_block(),
            SA::FillSeries => need_edit().or_else(|| {
                when(
                    state.selected_cols.is_empty() && state.selected_cells.len() < 2,
                    "greyed.need_two_cells",
                )
            }),
            SA::FirstRowIsHeader => need_table().or_else(|| {
                let real = octa::data::header_rows::has_real_header(&table.columns);
                self.header_row_block_reason(!real)
            }),
            SA::DiscardEdits => {
                need_edit().or_else(|| when(!table.is_modified(), "greyed.need_edits"))
            }
            SA::Undo => {
                need_edit().or_else(|| when(table.undo_stack.is_empty(), "greyed.nothing_to_undo"))
            }
            SA::Redo => {
                need_edit().or_else(|| when(table.redo_stack.is_empty(), "greyed.nothing_to_redo"))
            }
            SA::ReopenLastClosedTab => when(
                self.recently_closed_tabs.is_empty(),
                "greyed.nothing_to_reopen",
            ),
            SA::OpenClassify => need_table()
                .or_else(|| when(readonly, "classify.readonly_hint"))
                .or_else(|| octa::api::jev::blocked(&self.settings).map(|m| t(m.i18n_key()))),
            SA::OpenRowCompare => need_table().or_else(|| {
                let rows = octa::data::row_compare::rows_to_compare(table, &state.selected_rows);
                when(rows.len() < 2, "greyed.need_two_rows")
            }),
            SA::ExplainFile => need_table().or_else(|| {
                when(
                    self.settings.chat_profiles.is_empty(),
                    "greyed.need_chat_profile",
                )
            }),
            SA::LoadWholeTable => need_table().or_else(|| {
                when(
                    !tab.source_has_more() || tab.loading_all,
                    "loadall.menu_disabled_hint",
                )
            }),
            SA::ShowRowsBehind => when(tab.drill.is_none(), "greyed.not_an_analysis"),
            SA::ViewTable => need_table()
                .or_else(|| when(tab.is_chart_tab, "greyed.view_table_chart"))
                .or_else(|| view(ViewMode::Table, "greyed.view_table_notebook")),
            SA::ViewRaw => need_text_or_table().or_else(|| view(ViewMode::Raw, "greyed.need_text")),
            SA::ViewMarkdown => {
                need_table().or_else(|| view(ViewMode::Markdown, "greyed.view_markdown"))
            }
            SA::ViewNotebook => {
                need_table().or_else(|| view(ViewMode::Notebook, "greyed.view_notebook"))
            }
            SA::ViewEpub => need_table().or_else(|| view(ViewMode::EpubReader, "greyed.view_epub")),
            SA::ViewMap => need_table().or_else(|| view(ViewMode::Map, "greyed.view_map")),
            SA::ViewRecord => need_table().or_else(|| view(ViewMode::Record, "greyed.view_record")),
            SA::ViewTimeline => {
                need_table().or_else(|| view(ViewMode::Timeline, "greyed.view_timeline"))
            }
            SA::ViewJsonTree => {
                need_table().or_else(|| view(ViewMode::JsonTree, "greyed.view_json"))
            }
            SA::ViewYamlTree => {
                need_table().or_else(|| view(ViewMode::YamlTree, "greyed.view_yaml"))
            }
            SA::OpenJsonGraph => view(ViewMode::Graph, "greyed.view_graph"),
            SA::ToggleSplitView | SA::ToggleSplitSideBySide => need_table_view(),
            SA::AddSplitPane => need_split().or_else(|| {
                let max = octa::ui::table_view::MAX_SPLIT_PANES;
                when(state.split_panes() >= max, "greyed.split_max")
            }),
            SA::RemoveSplitPane => {
                need_split().or_else(|| when(state.split_panes() <= 2, "greyed.split_min"))
            }
            SA::TileSideBySide | SA::TileStacked | SA::TileGrid => need_tabs(),
            SA::Untile => when(tab.tile.is_none(), "greyed.not_tiled"),
            SA::CloseDirectory => when(self.directory_tree.is_none(), "greyed.no_folder_open"),
            SA::ClearRecentFiles => when(self.recent_files.is_empty(), "greyed.no_recent_files"),
            SA::SaveDbSql | SA::RunSqlOnServer => need_db(),
            SA::ToggleFollow => self.follow_block_reason(self.active_tab),
            SA::OpenAutoRefresh => self.auto_refresh_block_reason(self.active_tab),
            SA::OpenFileVersions | SA::OpenGitCompare => need_file(),
            SA::OpenDbOverview => when(
                self.settings.db_connections.is_empty(),
                "greyed.need_db_connection",
            ),
            SA::LoadIntoDatabase => when(tab.cloud_origin.is_none(), "dialog.dbl_need_file")
                .or_else(|| {
                    when(
                        !self.settings.db_connections.iter().any(|c| c.allow_writes),
                        "greyed.need_writable_db",
                    )
                }),
            _ => None,
        }
    }

    /// The commands matching the query, best first: names starting with it,
    /// then the rest, each in the order the actions are declared.
    fn command_rows(&self, query: &str) -> Vec<Row> {
        let shortcuts = &self.settings.shortcuts;
        // (what it does, key of the hover, name, where it lives, English name)
        let commands = SA::iter().filter(|a| a.in_command_search()).map(|a| {
            let place = t(a.place_key());
            (
                Run::Command(a),
                hint_of(a),
                a.display_name(),
                place,
                a.label().to_string(),
            )
        });
        let inside = INSIDE.iter().map(|&(key, a)| {
            (
                Run::Command(a),
                key,
                unlabel(t(key)),
                a.display_name(),
                t_english(key),
            )
        });
        // Every engine the connection form's picker offers, under the name the
        // picker shows (a proper noun, the same in every language), so typing
        // "MongoDB" finds where such a connection is made.
        let engines = octa::db::DbEngine::ALL.iter().map(|e| {
            let a = SA::OpenSettings;
            (
                Run::Command(a),
                "db.engine",
                e.label().to_string(),
                a.display_name(),
                e.label().to_string(),
            )
        });
        let mut rows: Vec<(u8, usize, Row)> = commands
            .chain(inside)
            .chain(engines)
            .chain(submenu_rows())
            .enumerate()
            .filter_map(|(i, (run, hint_of, name, place, english))| {
                let r = rank(query, &name, &place, &english)?;
                let keys = match run {
                    Run::Command(a) if shortcuts.combo(a).key.is_some() => {
                        shortcuts.combo(a).label()
                    }
                    _ => String::new(),
                };
                let table = &self.tabs[self.active_tab].table;
                let why = match run {
                    Run::Command(a) => self.command_unavailable(a),
                    Run::OpenAs(_) => None,
                    Run::ReopenAs(_) => table.source_path.is_none().then(|| t("greyed.need_file")),
                    Run::ReopenCharset(_) => super::toolbar_handler::charset_reopen_block(table),
                };
                Some((
                    r,
                    i,
                    Row {
                        run,
                        hint_of,
                        name,
                        place,
                        keys,
                        why,
                    },
                ))
            })
            .collect();
        rows.sort_by_key(|r| (r.0, r.1));
        rows.into_iter().map(|(_, _, row)| row).collect()
    }

    pub(crate) fn render_command_search(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.command_search.take() else {
            return;
        };
        let rows = self.command_rows(&st.query);
        let last = rows.len().saturating_sub(1);
        st.selected = st.selected.min(last);

        // Read before the box draws, so its text field never sees them, and only
        // while that field has focus: the box can stay open beside other work,
        // and these are the table's keys too.
        let (down, up, enter, escape) = if ctx.memory(|m| m.has_focus(field_id())) {
            ctx.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
                )
            })
        } else {
            Default::default()
        };
        if down {
            st.selected = (st.selected + 1).min(last);
        }
        if up {
            st.selected = st.selected.saturating_sub(1);
        }

        let mut run: Option<Run> = None;
        let mut close = escape;
        let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key()).unwrap_or_default());
        let minimized = size == DialogSize::Minimized;
        let center = center_on_first_show(ctx, egui::vec2(560.0, 440.0));
        let window = egui::Window::new("octa_command_search")
            .id(window_id())
            .title_bar(false)
            .collapsible(false)
            // Over every other dialog, so a command can be found whatever is open.
            .order(egui::Order::Foreground);
        let window = size_dialog_window(ctx, window_id(), size, window, |w| {
            w.resizable(true)
                .default_width(560.0)
                .default_height(440.0)
                .min_width(320.0)
                .min_height(200.0)
                .default_pos(center)
        });
        let inner = window.show(ctx, |ui| {
            if dialog_header(
                ui,
                "octa_command_search_header",
                egui::RichText::new(t("command_search.title")),
                &mut size,
            ) {
                close = true;
            }
            if minimized {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                let edit = ui
                    .add(
                        egui::TextEdit::singleline(&mut st.query)
                            .id(field_id())
                            // Claim Escape, or egui drops the focus at the start of
                            // the frame and the check above never sees the key.
                            .event_filter(egui::EventFilter {
                                horizontal_arrows: true,
                                vertical_arrows: true,
                                escape: true,
                                ..Default::default()
                            })
                            .hint_text(t("command_search.placeholder"))
                            .desired_width(f32::INFINITY),
                    )
                    .on_hover_text(t("command_search.box_hint"));
                if !st.focus_set {
                    edit.request_focus();
                    st.focus_set = true;
                }
                if edit.changed() {
                    st.selected = 0;
                }
                if st.query.trim() == "42" {
                    ui.weak("Correct. Now find the question.");
                }
                let font = egui::TextStyle::Button.resolve(ui.style());
                let strong = ui.visuals().strong_text_color();
                let weak = ui.visuals().weak_text_color();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Justified, so a row is clickable across its whole width
                        // and not only on its words.
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                            if rows.is_empty() && st.query.trim() != "42" {
                                ui.weak(t("command_search.none"));
                            }
                            for (idx, row) in rows.iter().enumerate() {
                                let mut job = LayoutJob::default();
                                let fmt = |color| TextFormat::simple(font.clone(), color);
                                job.append(&row.name, 0.0, fmt(strong));
                                job.append(&row.place, 24.0, fmt(weak));
                                if !row.keys.is_empty() {
                                    job.append(&row.keys, 24.0, fmt(weak));
                                }
                                let resp = ui.add_enabled(
                                    row.why.is_none(),
                                    egui::Button::selectable(idx == st.selected, job),
                                );
                                if idx == st.selected && (up || down) {
                                    resp.scroll_to_me(None);
                                }
                                let hint_key = format!("{}_hint", row.hint_of);
                                let hint = t(&hint_key);
                                let resp = match &row.why {
                                    Some(w) => resp.on_disabled_hover_text(w),
                                    None if hint != hint_key => resp.on_hover_text(hint),
                                    None => resp,
                                };
                                if resp.clicked() {
                                    run = Some(row.run);
                                }
                            }
                        });
                    });
            });
        });
        if let Some(inner) = inner {
            remember_dialog_rect(ctx, window_id(), size, inner.response.rect);
        }
        // A command picked with the arrows comes first: in some languages the
        // word is part of a command's name.
        if enter && st.selected == 0 && st.query.trim().eq_ignore_ascii_case("ink") {
            self.eggs.ink = Some(ctx.input(|i| i.time));
            close = true;
        } else if enter && let Some(row) = rows.get(st.selected).filter(|r| r.why.is_none()) {
            run = Some(row.run);
        }
        if let Some(run) = run {
            if let Run::Command(a) = run {
                queue_command(a);
            }
            close = true;
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(size_key(), if close { DialogSize::Normal } else { size }));
        if close {
            if let Some(id) = st.prev_focus {
                ctx.memory_mut(|m| m.request_focus(id));
            } else {
                ctx.memory_mut(|m| m.stop_text_input());
            }
            let mut choice = ToolbarAction::default();
            match run {
                Some(Run::OpenAs(reader)) => choice.open_as_files = Some(reader),
                Some(Run::ReopenAs(reader)) => choice.open_as = Some(reader),
                Some(Run::ReopenCharset(id)) => choice.reopen_charset = Some(id),
                Some(Run::Command(_)) | None => return,
            }
            self.dispatch_toolbar_action(ctx, choice);
            return;
        }
        self.command_search = Some(st);
    }
}

#[cfg(test)]
#[path = "command_search_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "command_search_menu_tests.rs"]
mod menu_tests;
