//! Core application state types: [`OctaApp`], [`TabState`], and the
//! update-install state machine.

use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::data::{self, DataTable, ViewMode};
use octa::formats::FormatRegistry;
use octa::ui;
use ui::settings::{AppSettings, DialogSize, IconVariant, SettingsDialog};
use ui::table_view::TableViewState;
use ui::theme::ThemeMode;

mod dialogs;
mod sql_pane;

pub(crate) use dialogs::*;
pub(crate) use sql_pane::{
    PlanView, SqlFile, SqlFind, SqlPane, file_display_name, read_sql_file, write_sql_file,
};

/// Maximum number of recently-closed tabs Octa remembers for the
/// `ReopenLastClosedTab` shortcut. Matches the convention browsers use.
pub(crate) const MAX_CLOSED_TAB_HISTORY: usize = 10;

/// Where a tab was opened from in the cloud. Set when a file is downloaded
/// from a [`octa::cloud::CloudConnection`]; the tab's `source_path` points at
/// the downloaded temp copy. Save-back (gated by the connection's own
/// uploads to `key` on the connection identified by `conn_id`.
#[derive(Debug, Clone)]
pub(crate) struct CloudOrigin {
    pub(crate) conn_id: String,
    pub(crate) key: String,
}

/// Which live database table a tab was opened from (the sidebar Databases
/// tree). Editable only when the connection allows writes AND the table has
/// a primary key (`OctaApp::db_origin_writable`); otherwise
/// `OctaApp::is_readonly` treats the tab as locked, so no edit path has to
/// know about them individually. Saving an editable tab writes the diff back
/// to the server after a confirmation dialog.
#[derive(Debug, Clone)]
pub(crate) struct DbOrigin {
    pub(crate) conn_id: String,
    /// Catalog for three-level engines (Snowflake/Databricks/BigQuery), else None.
    pub(crate) catalog: Option<String>,
    pub(crate) schema: String,
    pub(crate) table: String,
    /// How a changed row is addressed on the server when saving. `None` means
    /// there is no way to address one, so the tab stays read-only: either the
    /// engine exposes no key and does not take a plain UPDATE (ClickHouse and
    /// the three catalog engines), or the baseline has no columns.
    pub(crate) identity: Option<octa::db::write_back::RowIdentity>,
}

/// A database tab's tie to its server: where it came from and which row is
/// which there.
pub(crate) type ServerLink = (DbOrigin, Option<octa::data::DbRowMeta>);

/// `(source path asked about, repository root + relative path, or why not)`,
/// see [`TabState::git_root`].
pub(crate) type GitRootCache = (Option<String>, Result<(std::path::PathBuf, String), String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MapSource {
    #[default]
    Points,
    Countries,
}

/// Countries mode: the country column, the value column (`None` counts
/// rows) and how rows of one country combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CountryPick {
    pub col: usize,
    pub value: Option<usize>,
    pub agg: octa::data::chart::Aggregation,
}

/// Inputs of a cached country aggregate: the pick, a hash of the filtered rows,
/// and the edit and undo counts (any change to a cell moves one of them).
pub(crate) type CountryKey = (CountryPick, u64, usize, usize);

pub(crate) struct TabState {
    /// Stable across reordering, unlike the tab's position. Groups and tiles
    /// name tabs by it.
    pub(crate) id: super::tabs::TabId,
    /// The group this tab belongs to, if any. Members of a group stay
    /// contiguous (see `tabs::groups`).
    pub(crate) group: Option<super::tabs::groups::GroupId>,
    /// The tab's own colour (right-click **Colour**), grouped or not. A group
    /// member shows both: this as its fill, the group's as its underline.
    pub(crate) colour: Option<octa::data::MarkColor>,
    /// The tile set this tab is drawn in, if any (see `tabs::tiling`).
    pub(crate) tile: Option<super::tabs::tiling::TileSetId>,
    pub(crate) table: DataTable,
    /// Set when the chat assistant changed this tab's table in place
    /// (`edit_open_tab`). Consumed by the next manual save to decide whether to
    /// back up the original file first ("Back up before modifying"), so the
    /// user's own edits never trigger a backup but the assistant's do.
    /// Session-only.
    pub(crate) assistant_modified: bool,
    pub(crate) table_state: TableViewState,
    pub(crate) search_text: String,
    pub(crate) search_mode: data::SearchMode,
    /// Case-sensitive search toggle (`Aa` button in the search bar). When off,
    /// matching is case-insensitive across all modes. Session-only, per tab.
    pub(crate) search_case_sensitive: bool,
    /// Whole-word search toggle. When on, matches are bounded by word
    /// boundaries (`\b`). Session-only, per tab.
    pub(crate) search_whole_word: bool,
    /// Which columns the search applies to. `None` = whole table; `Some(col)`
    /// restricts matching to one column. Session-only, per tab.
    pub(crate) search_scope_col: Option<usize>,
    /// The Find & Replace box (Ctrl+H), `None` while closed. Its own find
    /// text, apart from `search_text`: the toolbar search only searches.
    pub(crate) find_box: Option<crate::view_modes::find_box::FindInput>,
    pub(crate) filtered_rows: Vec<usize>,
    pub(crate) filter_dirty: bool,
    /// Highlight-search navigation state (count, current index, pending jump).
    pub(crate) search_nav: SearchNavState,
    /// In Highlight mode, the (data-row, col) cells whose value matches the
    /// query, in display order. Empty in Filter mode. Recomputed by
    /// `recompute_filter`.
    pub(crate) search_cell_matches: Vec<(usize, usize)>,
    pub(crate) view_mode: ViewMode,
    pub(crate) raw_content: Option<String>,
    pub(crate) raw_content_modified: bool,
    /// Snapshot of the file content as it was on disk at load time. Used by
    /// the raw CSV/TSV view to switch between aligned and un-aligned forms,
    /// or to re-format under a different quote/escape mode, without going
    /// back to disk. `None` for files that weren't loaded as raw text.
    pub(crate) raw_content_original: Option<String>,
    /// The view the text and the table were last put in step for. Moving
    /// between a text view and a table view is when one catches up with the
    /// other (`view_sync`).
    pub(crate) synced_view: (ViewMode, data::CompareMode),
    /// Hash of `raw_content` when the table last matched it, so leaving a
    /// text view reads the text again only when it really changed.
    pub(crate) text_sync_hash: Option<u64>,
    /// Per-tab gate for raw-view column coloring. Defaults to `true`; flipped
    /// off by the slow-file prompt when the user enters the raw view of a
    /// large CSV/TSV. Not persisted - only governs this tab.
    pub(crate) raw_color_enabled: bool,
    /// Source-file size in bytes captured at load time. Used by the
    /// slow-file prompt that appears the first time the user enters raw view
    /// for a CSV/TSV above the threshold. `None` for non-text formats.
    pub(crate) raw_file_size: Option<u64>,
    /// Whether the slow-file prompt has already been shown (and either
    /// answered or dismissed) for this tab. Prevents re-prompting every time
    /// the user toggles back into the raw view.
    pub(crate) raw_perf_prompt_resolved: bool,
    pub(crate) raw_view_formatted: bool,
    /// Fold long lines in the raw editor at the pane width instead of
    /// scrolling sideways to them. Off by default: the view exists to
    /// show a file as it is, and folding a column-aligned CSV row
    /// destroys the alignment. The escape hatch for a minified JSON or
    /// a line holding a whole stringified JSON blob, which no amount of
    /// pretty-printing can break (a newline inside a JSON string would
    /// corrupt the document). Session-only, per tab.
    pub(crate) raw_view_wrap: bool,
    pub(crate) csv_delimiter: u8,
    /// The CSV writes its decimal numbers with a comma (`1234,56`). Set when
    /// the number pass reads a column as European, so an in-place save writes
    /// the numbers back the way the file had them and a German or French
    /// spreadsheet program still reads them as numbers.
    pub(crate) csv_decimal_comma: bool,
    /// The CSV started with a UTF-8 byte order mark; in-place saves keep it.
    pub(crate) csv_bom: bool,
    /// The choices made in the "Save as CSV" dialog, for the one save they
    /// were made for. Taken by the write, so they never leak into a later one.
    pub(crate) csv_save_choice: Option<CsvChoice>,
    /// What becomes of time zones a save to one file cannot hold, as the user
    /// said. Kept, so the next Save of it does not ask again; a Save As does.
    pub(crate) zone_answer: Option<ZoneAnswer>,
    /// The values the user agreed to leave empty in this tab's file. The next
    /// Save asks only about others; a Save As asks again.
    pub(crate) emptied_ok: Vec<octa::formats::emptied::Emptied>,
    /// What a retried save switches on after a refusal (closest plain
    /// letter, cut to fit). Taken by the write like `csv_save_choice`.
    pub(crate) save_fix: SaveFix,
    /// The fixed-width layout picked in Save As, for the one save it was
    /// picked for. Taken by the write like `csv_save_choice`.
    pub(crate) fwf_save_choice: Option<octa::formats::fwf_writer::FwfOptions>,
    /// Quote convention used by the raw CSV/TSV column-alignment view.
    pub(crate) raw_csv_quote: RawCsvQuote,
    /// Escape convention for quoted fields in the raw CSV/TSV view.
    pub(crate) raw_csv_escape: RawCsvEscape,
    pub(crate) bg_row_buffer: Option<Arc<Mutex<Vec<Vec<data::CellValue>>>>>,
    pub(crate) bg_loading_done: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) bg_can_load_more: bool,
    pub(crate) bg_file_exhausted: Arc<std::sync::atomic::AtomicBool>,
    /// A **Load whole table** download is filling this tab. Suspends the
    /// front-row eviction in `drain_background_rows`, which would otherwise
    /// drop the start of the table while its end arrives.
    pub(crate) loading_all: bool,
    /// Pending vertical scroll offset for the markdown view's ScrollArea -
    /// set when the user clicks a `#fragment` link, applied next frame.
    pub(crate) markdown_scroll_target: Option<f32>,
    /// Layout mode for the Markdown view (Preview / Split / Edit). Default
    /// is `Preview` so opening a markdown file shows the rendered document.
    pub(crate) markdown_layout: data::MarkdownLayout,
    /// Cached output of `pre_render_html` keyed by content hash. Avoids
    /// re-running 8+ regex passes on every keystroke when the user edits
    /// markdown in the split view.
    pub(crate) markdown_render_cache: Option<(u64, String)>,
    pub(crate) json_tree_expanded: std::collections::HashSet<String>,
    /// The JSON / YAML tree's rows as last drawn; `None` whenever the tree's
    /// value, open nodes or unfolded strings change (see `TreeRows`).
    pub(crate) json_tree_rows: Option<crate::view_modes::json_tree::TreeRows>,
    /// The Graph view's boxes and where it was moved and zoomed to.
    pub(crate) json_graph: crate::view_modes::json_graph::GraphState,
    /// Leaf paths whose *string* value is itself a JSON document and has
    /// been unfolded, mapped to that parsed document. Present means
    /// unfolded; the tree renders it as real rows, keys and all, under
    /// paths carrying `NESTED_MARK`. Parsed once here rather than per
    /// frame. The rows stay display-only: the document is not part of the
    /// file, so it must not be editable or writable back.
    pub(crate) json_nested_docs: std::collections::HashMap<String, serde_json::Value>,
    pub(crate) json_value: Option<serde_json::Value>,
    /// Parsed YAML root, converted to a `serde_json::Value` so the same tree
    /// renderer handles both formats. Populated at load time for `.yaml`/`.yml`
    /// files and consumed by `render_yaml_tree_view`. `None` for non-YAML tabs.
    pub(crate) yaml_value: Option<serde_json::Value>,
    pub(crate) json_expand_depth: usize,
    pub(crate) json_expand_depth_str: String,
    /// Maximum nesting depth of `json_value`, computed once at load. Cached
    /// here so the tree renderer doesn't walk the whole tree every frame just
    /// to label the depth slider.
    pub(crate) json_file_max_depth: usize,
    pub(crate) json_edit_path: Option<String>,
    pub(crate) json_edit_buffer: String,
    /// Width snapshot of the displayed JSON value when entering edit mode,
    /// so the TextEdit doesn't shrink as the user types.
    pub(crate) json_edit_width: Option<f32>,
    /// Key currently being renamed in the JSON/YAML tree. Stored as the
    /// key's *full path* (e.g. `users[0].name`); the parent path and old
    /// key name are derived by `split_key_path` at commit time.
    pub(crate) tree_key_edit_path: Option<String>,
    /// Live buffer for the key-rename TextEdit. Initialized with the key
    /// being renamed; committed via Enter, cancelled via Escape.
    pub(crate) tree_key_edit_buffer: String,
    /// One-shot scratch state for the "Add new key" prompt rendered on
    /// expanded objects. Tracks which container path is being targeted
    /// plus the new-key buffer. `None` when no add prompt is active.
    pub(crate) tree_add_key_path: Option<String>,
    pub(crate) tree_add_key_buffer: String,
    pub(crate) show_add_column_dialog: bool,
    pub(crate) new_col_name: String,
    pub(crate) new_col_type: String,
    pub(crate) new_col_formula: String,
    pub(crate) insert_col_at: Option<usize>,
    /// Live buffer for the "Insert at position" TextEdit in the Insert
    /// Column dialog. Reset to empty on dialog close so the next open
    /// re-derives the default position from `insert_col_at`.
    pub(crate) insert_col_at_text: String,
    pub(crate) show_delete_columns_dialog: bool,
    pub(crate) delete_col_selection: Vec<bool>,
    /// Active "Date/Time calculation" dialog state, or `None` when closed.
    pub(crate) time_calc: Option<TimeCalcDialog>,
    /// The active SQL editor. The others wait in `sql_panes`; see
    /// `sql_pane.rs` for why the active one lives out here.
    pub(crate) sql: SqlPane,
    /// Every SQL editor, left to right. The slot at `sql_active_pane` holds
    /// a placeholder while its pane is out in `sql`. Never empty.
    pub(crate) sql_panes: Vec<SqlPane>,
    pub(crate) sql_active_pane: usize,
    /// The SQL panel fills the window instead of docking beside the table.
    pub(crate) sql_maximised: bool,
    /// Text in the SQL panel's plain-language Ask box (session only). It stays
    /// after an answer, so the question can be changed and asked again.
    pub(crate) sql_ask_input: String,
    /// What the Ask box says about its last question.
    pub(crate) sql_ask_note: Option<AskNote>,
    pub(crate) sql_ask_last: Option<LastSqlAsk>,
    /// Whether the SQL panel is currently visible alongside the table view.
    pub(crate) sql_panel_open: bool,
    /// `take_reload_slot` emptied this tab for the read of a refresh, which
    /// replaces the rows and nothing else: the SQL panel and its results stay
    /// as they are, as they would not for a new file.
    pub(crate) is_reload_slot: bool,
    /// Where the SQL panel runs a query: `Some(conn_id)` sends it straight to
    /// that saved connection's server (native dialect), `None` runs it in the
    /// local DuckDB workspace. A tab opened from a database starts on its own
    /// connection; any tab can pick any connection.
    pub(crate) sql_target: Option<String>,
    /// The SQL panel's **Libraries** button: library names work in this
    /// tab's queries only while it is on, and only on Local DuckDB, so
    /// switching it on moves Run on there and picking a server switches it
    /// off. Off for every new tab and never saved (user, 2026-11-27).
    pub(crate) sql_libraries: bool,
    /// Per-tab multi-table SQL workspace. Lazily constructed on the first
    /// SQL action (panel open or query run). Carries the tab's `data`
    /// table plus any extras the user has added and any ATTACH-ed DBs.
    /// `None` until then so opening a tab doesn't pay the DuckDB
    /// connection cost up front.
    pub(crate) sql_workspace: Option<octa::sql::SqlWorkspace>,
    /// What `data` in `sql_workspace` was copied from; `None` = copy again.
    pub(crate) sql_data_stamp: Option<crate::app::sql_panel::DataStamp>,
    /// A copy of `data` or a local query running on a worker.
    pub(crate) sql_job: Option<crate::app::sql_panel::job::SqlJob>,
    /// The source file's modification time and size when this tab last read
    /// or wrote it. Compared before an in-place Save so another program's
    /// changes are not silently overwritten. `None` for a tab with no file
    /// (a query result, an unsaved new table) and for a file that vanished.
    pub(crate) file_stamp: Option<(std::time::SystemTime, u64)>,
    /// The user answered "Replace the whole workbook with this table": this
    /// save goes to the whole-file writer. A flag, not a one-shot, because the
    /// rounding and formatting questions re-enter the save before anything is
    /// written. Cleared when the save lands (`finish_table_save`) and by the
    /// next `save_tab`, so a cancelled one is asked about again.
    pub(crate) replace_whole_file: bool,
    /// Cells/rows temporarily marked to show what the last SQL mutation
    /// changed; cleared once `sql_diff_highlight_until` passes.
    pub(crate) sql_diff_marks: Vec<data::MarkKey>,
    /// When the post-mutation row-diff highlight expires. `None` when no
    /// highlight is active.
    pub(crate) sql_diff_highlight_until: Option<std::time::Instant>,
    /// Toggle for the collapsible Workspace section at the top of the SQL
    /// panel. Off by default to keep the panel compact for users who only
    /// query `data`.
    /// Names this tab's workspace auto-registered the other open tabs
    /// under, in the order they were registered. Drives the one-time
    /// notice and the workspace listing.
    pub(crate) sql_auto_registered: Vec<String>,
    /// Signature of the open-tab set the auto-registration last ran
    /// against. Registering copies rows, so it must happen when the set
    /// of tabs changes, not every frame.
    pub(crate) sql_auto_register_sig: String,
    pub(crate) sql_workspace_open: bool,
    /// Currently selected entry in the workspace tree; drives the inspector
    /// pane on the right side of the workspace section. `None` shows the
    /// inspector's empty-state hint.
    pub(crate) sql_inspector_selection: Option<crate::app::sql_panel::InspectorTarget>,
    /// Cache of [`SqlWorkspace`] introspection results keyed by the same
    /// `InspectorTarget` shape. Populated on demand when the user selects an
    /// entry; reset by `clear_inspector_cache` on workspace mutations
    /// (refresh, add, remove, attach, detach).
    pub(crate) sql_inspector_cache:
        std::collections::HashMap<crate::app::sql_panel::InspectorTarget, InspectorCacheEntry>,
    /// Per-attachment expansion state for the workspace tree (alias ->
    /// expanded?). Schemas inside an attachment use the keys `(alias,
    /// schema)`; we use a single map and synthesise the key.
    pub(crate) sql_workspace_tree_expanded: std::collections::HashSet<String>,
    /// State for the SQL write-back dialog. `None` when the dialog is
    /// closed. Lives on the tab so write-back state survives toggling
    /// between tabs.
    pub(crate) sql_write_back: Option<super::dialogs::sql_write_back::SqlWriteBackState>,
    /// The rows the load banner offers as the header (a title block was
    /// found above it). Set once per load, cleared by any header action.
    pub(crate) header_suggestion: Option<octa::data::header_rows::HeaderSuggestion>,
    /// Records read from the source file so far: where the next background
    /// chunk starts. Not `row_count()`, which removing rows changes.
    pub(crate) file_rows_read: usize,
    /// Where the CSV chunk loader stopped, so the next chunk seeks there.
    pub(crate) csv_resume: octa::formats::csv_reader::ChunkResume,
    /// The load's date and number conversions, repeated on streamed chunks
    /// (see `bg_rows::cast_chunk`).
    pub(crate) chunk_casts: Vec<(usize, crate::app::bg_rows::ChunkCast)>,
    /// Picker answers being converted on workers; see `column_cast_job`.
    pub(crate) column_casts: Vec<crate::app::column_cast_job::ColumnCastJob>,
    /// The other open tabs being copied into this tab's SQL workspace on a
    /// worker; see `sync_open_tabs_into_workspace`.
    pub(crate) sql_other_tabs: Option<crate::app::sql_panel::workspace::OtherTabsCopy>,
    /// The load trimmed whitespace, so streamed chunks are trimmed too.
    pub(crate) chunk_trim: bool,
    /// Column index whose value-frequency dialog is currently open for this
    /// tab. `None` = dialog closed. Set by Ctrl+Shift+I, column-header
    /// right-click -> "Value frequency...", or the Edit menu.
    pub(crate) value_frequency_col: Option<usize>,
    /// The value-frequency dialog's count on the server, for a partial
    /// live-database tab. `None` for every other tab, and after the dialog
    /// closes, so reopening counts afresh.
    pub(crate) vf_server: Option<crate::app::pushdown::VfServer>,
    /// Top-N cap shown in the value-frequency dialog. `None` means "all
    /// distinct values". Defaults to `Some(50)` per the F3 plan.
    pub(crate) value_frequency_top_n: Option<usize>,
    /// Whether numeric columns are auto-binned (Sturges) in the value-
    /// frequency dialog. Ignored for non-numeric columns.
    pub(crate) value_frequency_bin_numeric: bool,
    /// Custom bin count for numeric value-frequency binning. `None` =
    /// Sturges (the default). `Some(n)` overrides with exactly `n` bins.
    pub(crate) value_frequency_bins: Option<usize>,
    /// Text buffer backing the "Bins:" input in the value-frequency dialog.
    pub(crate) value_frequency_bins_buf: String,
    /// Count whole cells, words or word pairs (text columns only).
    pub(crate) value_frequency_words: octa::data::value_frequency::WordMode,
    /// Window-size mode for the Value Frequency dialog.
    pub(crate) value_frequency_size: ui::settings::DialogSize,
    /// When `true`, the value-frequency *column picker* is open - used when
    /// the feature is launched with no column context (Analyse menu, or the
    /// shortcut with no cell selected). On confirm it sets
    /// `value_frequency_col`.
    pub(crate) value_frequency_pick: bool,
    /// Per-column number-display format (decimals + rounding). Keys are
    /// column indices into `table.columns`, same index-keyed precedent as
    /// `column_filters` / `hidden_columns`. Display-only: Save asks the user
    /// before applying rounding to the written values.
    pub(crate) column_number_formats:
        std::collections::HashMap<usize, octa::data::num_format::NumberFormat>,
    /// Conditional-formatting rules colouring cells whose value matches a
    /// predicate. Evaluated against every visible cell; the first matching
    /// rule wins (see `octa::data::conditional_format`). Session-only, like
    /// `column_number_formats` and manual marks.
    pub(crate) conditional_format_rules: Vec<octa::data::conditional_format::CondRule>,
    /// Whether the "Conditional formatting..." dialog is open on this tab.
    pub(crate) show_conditional_format: bool,
    /// Conditional-formatting dialog window sizing (Normal/Maximized/Minimized).
    pub(crate) conditional_format_size: ui::settings::DialogSize,
    /// Data-validation rules for this tab. Cells failing any rule are painted
    /// red by the renderer (see `octa::data::validation`). Session-only.
    pub(crate) validation_rules: Vec<octa::data::validation::ValidationRule>,
    /// Cached set of `(row, col)` cells failing a validation rule, recomputed in
    /// `recompute_filter` (like `search_cell_matches`) so the renderer stays cheap.
    pub(crate) validation_violations: std::collections::HashSet<(usize, usize)>,
    /// Cells flagged as numeric outliers by the Detect-outliers dialog. Painted
    /// orange by the renderer (see `octa::data::outliers`). Session-only; a
    /// snapshot stamped on Apply (not recomputed as rows change).
    pub(crate) outlier_cells: std::collections::HashSet<(usize, usize)>,
    /// Cells that kept their text through a re-type because they would not
    /// convert (see `octa::data::retype`). Walked by F10 alongside the other
    /// two sets. Session-only, and REPLACED by each re-type rather than
    /// accumulated: it describes the last conversion, so an undo or a second
    /// re-type cannot leave stale coordinates behind.
    pub(crate) retype_kept_as_text: std::collections::HashSet<(usize, usize)>,
    /// What was done to this tab, by column name, for a recipe
    /// (`app::recipe`). Session-only.
    pub(crate) recipe: Vec<crate::app::recipe::RecordedStep>,
    /// Steps an undo took back, restored by the matching redo.
    pub(crate) recipe_undone: Vec<crate::app::recipe::RecordedStep>,
    /// Undo-stack length the hand-edit recorder has looked at.
    pub(crate) recipe_seen: usize,
    /// The column(s) that identify a row for recorded hand edits: guessed
    /// once, or chosen by the user when there is no plain ID.
    pub(crate) recipe_key: Option<Vec<String>>,
    /// Whether the "Data validation..." dialog is open on this tab.
    pub(crate) show_validation: bool,
    /// Data-validation dialog window sizing (Normal/Maximized/Minimized).
    pub(crate) validation_size: ui::settings::DialogSize,
    /// Column index whose Number-format dialog is open. `None` = closed.
    /// This is the "primary" column (drives the dialog title + preview); the
    /// chosen format applies to every column in `column_format_cols`.
    pub(crate) column_format_col: Option<usize>,
    /// All columns the Number-format dialog currently applies to. Seeded from
    /// the selection when the dialog opens and editable in-dialog via a column
    /// picker, so one configuration can round several columns at once.
    pub(crate) column_format_cols: Vec<usize>,
    /// Text buffer backing the decimals input in the Number-format dialog.
    /// Seeded when the dialog opens; parsed live into `column_number_formats`.
    pub(crate) column_format_decimals_buf: String,
    /// Whether the "Find duplicates..." dialog is open on this tab.
    pub(crate) show_find_duplicates: bool,
    /// Column indices selected as the dedupe key in the Find Duplicates
    /// dialog. Re-seeded from the active selection when the dialog opens;
    /// empty until the user picks columns.
    pub(crate) find_duplicates_key_cols: std::collections::HashSet<usize>,
    /// Output mode: highlight the duplicate rows in place, or open them
    /// in a new tab.
    pub(crate) find_duplicates_mode: FindDuplicatesMode,
    /// The rules of Find duplicates' Merge mode, kept per tab like the keys.
    pub(crate) find_duplicates_merge: crate::app::dialogs::merge_rules::MergeRulesDraft,
    /// Active duplicate filter, set by the two Filter modes of the Find
    /// duplicates dialog. `None` is the normal case. Session-only, like every
    /// other filter on a tab.
    pub(crate) duplicate_filter: Option<DuplicateFilter>,
    /// Memoised duplicate row set for [`Self::duplicate_filter`], stamped with
    /// the table's mutation state so an edit invalidates it. Without it every
    /// repaint that dirties the filter would re-hash every key column.
    pub(crate) duplicate_filter_cache: Option<(DupStamp, std::collections::HashSet<usize>)>,
    /// Columns hidden from the table view. Indices map into
    /// `table.columns`. Hidden columns keep their data intact (Save still
    /// writes them); the renderer just zeroes their visible width so they
    /// disappear from view. Transient - not persisted across sessions, same
    /// precedent as `column_filters`.
    pub(crate) hidden_columns: std::collections::HashSet<usize>,
    /// Whether "Filter to marked" is active on this tab. While active,
    /// `recompute_filter` keeps only marked rows and unmarked columns are added
    /// to `hidden_columns`. Session-only.
    pub(crate) mark_filter_active: bool,
    /// Snapshot of `hidden_columns` taken when "Filter to marked" was engaged,
    /// so toggling it off restores exactly the columns the user had hidden
    /// manually (rather than un-hiding everything). `None` when inactive.
    pub(crate) mark_filter_hidden_snapshot: Option<std::collections::HashSet<usize>>,
    /// Named jump targets within this tab (session-only, fixed position: they
    /// do not track later row inserts/deletes). See [`Bookmark`].
    pub(crate) bookmarks: Vec<Bookmark>,
    /// Whether this tab is pinned. Pinned tabs render with a 📌 prefix,
    /// hide their × close button, and refuse to close via Ctrl+W or the
    /// unsaved-changes path. File-backed pinned tabs survive across
    /// restarts via `AppSettings.pinned_tabs` (scratch tabs cannot be
    /// pinned).
    pub(crate) pinned: bool,
    /// Follow file: this tab adds the rows a program appends to its file.
    /// Session only, not saved.
    pub(crate) follow: Option<crate::app::live::Follow>,
    /// Auto-refresh: this database or API tab is read again at an interval.
    /// Session only, not saved.
    pub(crate) auto_refresh: Option<crate::app::live::AutoRefresh>,
    /// Whether this tab is a *chart tab* - created via the **Analyse ->
    /// Chart** toolbar button rather than loaded from a file. Chart tabs
    /// hold a snapshot of the source table, render only the Chart view,
    /// don't appear in the file-save / pin paths, and their title is
    /// derived from the source filename.
    pub(crate) is_chart_tab: bool,
    /// Display label for a chart tab. Set when the tab is opened so the
    /// tab strip can show e.g. "Chart - sales.parquet". Ignored on
    /// non-chart tabs.
    pub(crate) chart_tab_label: Option<String>,
    /// Cached memory estimate for this tab. `None` means "recompute": the
    /// walk touches every cell, so it must not run per frame. Invalidated
    /// wherever the data changes shape.
    pub(crate) memory_estimate: Option<u64>,
    /// Set when the tab's rows were dropped by **View -> Tab memory**. The
    /// file is re-read the next time the tab is selected.
    pub(crate) needs_reload: bool,
    /// Optional fixed label for derived non-chart tabs (e.g.
    /// "Summary - sales.parquet"). When set it overrides the
    /// source-path-based title; `None` keeps the normal behaviour.
    pub(crate) custom_tab_label: Option<String>,
    /// This tab was computed from a table that held only part of its
    /// source: `(rows the source table had loaded, total when known)`.
    ///
    /// A Summary, a quality score or a report over a capped table is an
    /// answer about the rows that happened to be in memory, and every
    /// one of them presented that as an answer about the file. The note
    /// travels with the result so it cannot be read without its scope.
    pub(crate) partial_source_note: Option<(usize, Option<usize>)>,
    /// A result computed on the loaded rows of a database tab on purpose
    /// (Unpivot, a text time column, Rolling on the loaded rows): why, and
    /// the source for Load whole table.
    pub(crate) loaded_rows_note: Option<(String, crate::app::pushdown::SourceKey)>,
    /// Set on a Summary / quality / correlation result the database computed:
    /// how many rows it covers and which parts came from the loaded rows.
    pub(crate) pushdown_note: Option<crate::app::pushdown::PushdownNote>,
    /// A result tab's source and settings, for Show rows behind this number.
    pub(crate) drill: Option<crate::app::rows_behind::DrillSource>,
    /// One sentence answering "what am I looking at?", shown when the pointer
    /// rests on the tab. Set by the analysis tabs Octa opens on the user's
    /// behalf - a report tab arrives without the user having chosen its
    /// columns, so it has to introduce itself somewhere. `None` on file tabs,
    /// where the hover already shows the path.
    pub(crate) tab_hint: Option<String>,
    /// Which table inside a multi-table file this tab holds (an Excel sheet,
    /// a table picked out of a SQLite/DuckDB file). Appended to the file name
    /// in the tab strip - three sheets of one workbook otherwise open as three
    /// tabs all called `book.xlsx`. `None` for single-table files. Kept apart
    /// from `custom_tab_label` so the tab still gets its " *" modified marker.
    pub(crate) sheet_name: Option<String>,
    /// The tables found side by side or one under another on this tab's
    /// sheet (`Sales, table 1`, ...), offered by a banner until opened or
    /// dismissed. Empty for any other tab.
    pub(crate) sheet_tables: Vec<String>,
    /// What Excel hides on this tab's sheet and in its workbook, as read.
    /// The banner says it while anything is still hidden (until dismissed,
    /// which keeps only `sheet_state`); the tab's hover names a sheet Excel
    /// itself hides. `None` for any other tab.
    pub(crate) excel_note: Option<octa::formats::excel_reader::SheetNote>,
    /// User-chosen display name for this tab (via tab right-click ->
    /// "Rename tab..."). Overrides the auto-generated title in the tab strip
    /// only; the file path and on-disk name are unchanged. `None` = show the
    /// file name. Session-only.
    pub(crate) user_tab_name: Option<String>,
    /// Excel-style per-column value-set filters. Keys are column indices;
    /// values are the set of cell `to_string()` representations that should
    /// remain visible. Absent key = no filter on that column. Empty set is
    /// never written (an "allow nothing" filter would just hide every row, so
    /// we interpret it as "remove the filter" on Apply / Clear).
    pub(crate) column_filters: std::collections::HashMap<usize, std::collections::HashSet<String>>,
    /// Column names as of the last [`TabState::sync_column_keys`] run, so the
    /// index-keyed view state above can be remapped when columns are inserted,
    /// deleted, moved or reordered.
    pub(crate) column_key_names: Vec<String>,
    /// Comparison filters (`amount > 1000`) applied on top of
    /// `column_filters`, which can only hold allow-sets of values. ANDed with
    /// everything else. Session-only; set by the search bar's Ask mode and
    /// removable from the chip row.
    pub(crate) predicate_filters: Vec<octa::data::predicate_filter::PredicateFilter>,
    /// The sort the server applies, by column name (database view). Set
    /// instead of permuting the rows when the tab sorts on the server.
    pub(crate) server_sort: Vec<octa::db::pushdown::view::SortKey>,
    /// Hash and calculated columns the database computes (database view),
    /// by name: what the tab asks for, as `server_sort` is for the sort.
    pub(crate) server_columns: Vec<octa::db::pushdown::derived::ServerColumn>,
    /// Every name ever added to `server_columns`: such a column is never
    /// written back, even renamed or put back by Undo.
    pub(crate) server_column_seen: Vec<String>,
    /// The connection table's `VARIANT` columns, read only whatever type the
    /// tab gives them. A `.duckdb` file's tab needs none, see
    /// `DataTable::column_is_locked`.
    pub(crate) variant_columns: Vec<String>,
    /// The view the loaded rows came from; `None` is the plain table.
    pub(crate) server_view: Option<octa::db::pushdown::view::ServerView>,
    /// A Columns > Detect dates in flight; the tab is read-only meanwhile.
    pub(crate) date_detect: Option<crate::app::date_detect::DateDetectJob>,
    /// A big save being written in the background; the tab is read-only
    /// meanwhile, and dropping the job stops it with the file untouched.
    pub(crate) saving: Option<crate::app::file_io::save_job::SaveJob>,
    /// A re-query in flight: the view it fetches, and its task.
    pub(crate) view_task: Option<(
        octa::db::pushdown::view::ServerView,
        crate::app::pushdown::ServerTask<octa::data::DataTable>,
    )>,
    /// The user chose to keep the loaded rows for one view (unsaved edits).
    pub(crate) view_hold: Option<crate::app::db_view::ViewHold>,
    /// The last refusal or Cancel of a re-query, shown until the user picks
    /// Try again or Use the loaded rows.
    pub(crate) view_error: Option<String>,
    /// The filter and sort settings behind the applied view, which Cancel in
    /// the edits prompt puts back.
    pub(crate) view_ui: Option<crate::app::db_view::ViewUiSnapshot>,
    /// Typing in the search box settles before a query: the view waited for,
    /// and since when.
    pub(crate) view_settle: Option<(octa::db::pushdown::view::ServerView, std::time::Instant)>,
    /// The facet popup's value list from the server.
    pub(crate) facet_values: Option<crate::app::db_view::ServerValues>,
    /// The Column Filter window's value list from the server.
    pub(crate) filter_window_values: Option<crate::app::db_view::ServerValues>,
    /// Ask mode: the search box sends its text to an assistant instead of
    /// matching it. Session-only, per tab.
    pub(crate) search_ask_mode: bool,
    /// The question in the search bar while Ask mode is on. Apart from
    /// `search_text`, which filters: a question must not, and it stays after
    /// the answer.
    pub(crate) search_ask_input: String,
    /// What the search bar's Ask says about its last question.
    pub(crate) search_ask_note: Option<AskNote>,
    /// Which chat profile answers an Ask. Session-only; seeded from the active
    /// profile the first time the toolbar renders.
    pub(crate) search_ask_profile: String,
    /// Chat profile the SQL panel's Ask box sends to. Same shape and same
    /// reason as [`Self::search_ask_profile`]: per tab, session-only, seeded
    /// from `chat_active_profile` the first time the box is used. Without it
    /// Ask silently used whatever the chat panel happened to be set to, with
    /// no way to send this one question somewhere else.
    pub(crate) sql_ask_profile: String,
    /// Whether the Column Filter modal is open for this tab.
    pub(crate) show_column_filter: bool,
    /// Window-size mode for the Column Filter dialog.
    pub(crate) column_filter_size: ui::settings::DialogSize,
    /// Which column the dialog is currently editing. `None` means no column
    /// is selectable (table has zero columns) - the dialog won't open in that
    /// case.
    pub(crate) column_filter_picker_col: Option<usize>,
    /// Type-to-filter buffer for the value list inside the dialog.
    pub(crate) column_filter_value_search: String,
    /// Draft set of allowed values for the currently picked column. Committed
    /// to `column_filters[picker_col]` on Apply; discarded on Cancel.
    pub(crate) column_filter_draft_allowed: std::collections::HashSet<String>,
    /// One-shot flag: when true, the dialog's next render seeds the draft
    /// with the column's full set of unique values (so the user sees every
    /// checkbox ticked). Set by `open_column_filter_dialog` and by column
    /// switches; consumed (set back to false) by the dialog after seeding.
    /// Without this, "Select none" + frame-flip would immediately re-seed
    /// and undo the user's intent.
    pub(crate) column_filter_needs_seed: bool,
    /// The Column Filter window lists shapes (`A-99999`) instead of values,
    /// like the header funnel's Shapes switch. Session only.
    pub(crate) column_filter_shapes_mode: bool,
    /// Ticked shapes while in Shapes mode. `None` means "derive from the
    /// value draft on the next render": set on open, on a column switch and
    /// when switching into Shapes.
    pub(crate) column_filter_shape_draft: Option<std::collections::HashSet<String>>,
    /// Set to true when this tab represents an empty (0-byte) file. Renders
    /// the easter-egg ASCII art instead of the table view.
    pub(crate) empty_file_placeholder: bool,
    /// Dismissible warning banner shown above the raw text editor when the
    /// originally-detected format failed to parse and we fell back to plain
    /// text. Contains the format name and the parser's error message. `None`
    /// when no banner is active.
    pub(crate) parse_error_banner: Option<String>,
    /// Right-side path for the Compare view. `None` means the user hasn't
    /// picked a comparison target yet - the menu entry "View -> Compare
    /// with..." sets this and the active `view_mode` to `Compare`.
    pub(crate) compare_right_path: Option<std::path::PathBuf>,
    /// The right side's name when it came from another tab (that tab's
    /// name), for the Compare view's status column. `None` names it by
    /// `compare_right_path`'s file name. See `TabState::compare_right_name`.
    pub(crate) compare_right_label: Option<String>,
    /// Right-side raw text content for the Compare view's TextDiff mode.
    /// Loaded eagerly when "Compare with..." is invoked.
    pub(crate) compare_right_raw: Option<String>,
    /// Right-side `DataTable` for the Compare view's RowHashDiff mode.
    /// Boxed so the inline size of `TabState` doesn't grow noticeably
    /// when compare isn't in use.
    pub(crate) compare_right_table: Option<Box<data::DataTable>>,
    /// Which Compare sub-mode is active (Text Diff / Row Hash Diff).
    pub(crate) compare_mode: data::CompareMode,
    /// Column indices on the LEFT (active) table fed into the row hasher.
    /// Empty means "hash every column" (the default until the user picks).
    pub(crate) compare_columns_left: Vec<usize>,
    /// Column indices on the RIGHT table fed into the row hasher.
    /// Empty means "hash every column".
    pub(crate) compare_columns_right: Vec<usize>,
    /// Error banner shown above the Compare view (e.g. failed to load
    /// the right-side file). Dismissable.
    pub(crate) compare_error: Option<String>,
    /// The compare view's Tolerance block, as typed (session only).
    pub(crate) compare_tolerance: crate::view_modes::compare::tolerance::ToleranceDraft,
    /// The compare view's last Row hash / Ordered / Join result. Dropped
    /// whenever the right side is replaced.
    pub(crate) compare_cache: Option<crate::view_modes::compare::CompareCache>,
    /// The right-hand file while a worker reads it (`drive_compare_loads`).
    pub(crate) compare_loading: Option<crate::app::file_io::compare::RightLoad>,
    /// Markdown payload for each EPUB chapter, in spine order. Populated by
    /// `apply_loaded_table` from `epub_reader::read_with_extras`; consumed
    /// by `view_modes::epub_reader::render_epub_view`. Empty for non-EPUB
    /// tabs.
    pub(crate) epub_chapters_md: Vec<String>,
    /// Best-effort per-chapter labels (manifest href filename or
    /// `"Chapter N"`). Same order as `epub_chapters_md`.
    pub(crate) epub_chapter_titles: Vec<String>,
    /// Decoded image bytes keyed by manifest href. The reading view
    /// resolves `![](href)` references from the chapter Markdown against
    /// this map at paint time. Empty for non-EPUB tabs.
    pub(crate) epub_image_bytes: std::collections::HashMap<String, Vec<u8>>,
    /// Texture cache for images already uploaded to egui. Keyed by manifest
    /// href. Populated on first paint of a chapter that references the
    /// image; survives chapter switches so we don't re-decode every flip.
    pub(crate) epub_image_textures: std::collections::HashMap<String, egui::TextureHandle>,
    /// A notebook's outputs for the cells that hold a picture, keyed by the
    /// Cell column (`jupyter_reader::read_output_parts`). Empty otherwise.
    pub(crate) notebook_outputs:
        std::collections::HashMap<i64, Vec<octa::formats::jupyter_reader::OutputPart>>,
    /// Those pictures decoded, keyed by (cell, part index); a picture that
    /// cannot be decoded keeps its error so it is tried once.
    pub(crate) notebook_textures:
        std::collections::HashMap<(i64, usize), Result<egui::TextureHandle, String>>,
    /// Currently-displayed chapter index (0-based) in the EPUB view.
    pub(crate) epub_active_chapter: usize,
    /// Best-effort EPUB book title (from `<dc:title>`). Shown in the
    /// reading view's chapter list header. `None` for non-EPUB tabs and
    /// EPUBs with no title meta.
    pub(crate) epub_title: Option<String>,
    /// Parsed GeoJSON features for the Map view, in the same order as the
    /// flat table rows. Populated by `apply_loaded_table` from
    /// `geojson_reader::read_with_features`. Empty for non-GeoJSON tabs.
    pub(crate) geojson_features: Vec<octa::formats::geojson_reader::MapFeature>,
    /// For non-GeoJSON tables plotted on the map: the (lat, lon) column
    /// indices currently driving `geojson_features`. `None` for GeoJSON tabs
    /// (whose geometry comes from the file) or before the Map view is opened.
    /// The Map view's column dropdown writes here and rebuilds the points.
    pub(crate) map_coord_cols: Option<(usize, usize)>,
    /// What a table map draws: one point per row, or country outlines.
    pub(crate) map_source: MapSource,
    /// The Countries mode picks. `None` until the mode is first used.
    pub(crate) map_country: Option<CountryPick>,
    /// Last `aggregate` result with the inputs it was computed from.
    pub(crate) country_cache: Option<(CountryKey, octa::data::country_match::CountryValues)>,
    /// Timeline view's column picks and cached bars (session only).
    pub(crate) timeline: crate::view_modes::timeline::TimelineState,
    /// Per-tab map rendering mode. Initialised from
    /// `AppSettings.map_default_mode`; flipped by the Map toolbar's
    /// Tiles/Geometry toggle.
    pub(crate) map_mode: data::MapMode,
    /// `walkers::HttpTiles` is lazily instantiated when the Map view
    /// first renders (needs the egui `Context`). `None` until then or
    /// while the user is in `GeometryOnly` mode.
    pub(crate) map_tiles: Option<Box<walkers::HttpTiles>>,
    /// Answer of the one-tile check `map::ensure_map_state` starts when it
    /// creates `map_tiles` with "Fallback to geometry" on. `None` once read.
    pub(crate) map_tile_probe: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// `walkers::MapMemory` tracks per-frame state (zoom, pan, etc.).
    /// `None` until the Map view renders.
    pub(crate) map_memory: Option<Box<walkers::MapMemory>>,
    /// Per-tab Chart view config (kind, X/Y columns, aggregation). Transient
    /// (not persisted), so the chart doesn't reappear on the wrong file next
    /// session. Seeded on first entry to the Chart view by
    /// `render_chart_view::seed_defaults`.
    pub(crate) chart_config: octa::data::chart::ChartConfig,
    /// Staging buffers for the Customise numeric inputs. egui's `DragValue`
    /// always flashes the horizontal-resize cursor on hover, which reads as
    /// "drag to adjust" - confusing here. We render each input as a plain
    /// `TextEdit` instead and parse the string back into `chart_config` on
    /// every change. Each buffer is empty when the corresponding `Option`
    /// is `None`, otherwise holds the f64 / usize formatted for display.
    pub(crate) chart_buffers: ChartInputBuffers,
    /// Trend and forecast overlays for the chart, keyed by a hash of what
    /// they depend on, so the forecast fit runs once per setting.
    pub(crate) chart_overlay_cache: Option<(
        u64,
        Result<octa::data::forecast::Overlays, octa::data::forecast::ForecastError>,
    )>,
    /// The chart as last worked out from this tab's rows, so it is not worked
    /// out again on every frame.
    pub(crate) chart_cache: Option<Box<crate::view_modes::chart::ChartCache>>,
    /// Set when the chart was opened from a database tab that does not hold
    /// every row: the chart asks the database (batch 5b).
    pub(crate) chart_server: Option<crate::app::chart_server::ChartServer>,
    /// Set when this tab was opened from cloud storage. Carries the connection
    /// id + object key so a later save can write back (gated by
    /// `allow_writes`). `None` for local files.
    pub(crate) cloud_origin: Option<CloudOrigin>,
    /// The downloaded copy this cloud tab was opened for. A read that takes
    /// its time (a big file, a scan) leaves the tab empty meanwhile, and no
    /// other file may open there: Save would write it over the object.
    pub(crate) cloud_file: Option<std::path::PathBuf>,
    /// Closed while its save was still being uploaded: goes once that has
    /// arrived, read-only until then.
    pub(crate) close_after_upload: bool,
    /// Refreshed while its save was still being uploaded: read again once that
    /// has arrived.
    pub(crate) refresh_after_upload: Option<crate::app::refresh::RefreshAs>,
    /// Set when the tab shows a live database table (read-only).
    pub(crate) db_origin: Option<DbOrigin>,
    /// Set when this tab was fetched from a saved API endpoint. Carries the
    /// connection id and path so Refresh can re-run the same fetch. The tab
    /// has no file behind it, so it is read-only as a source.
    pub(crate) api_origin: Option<crate::app::api_browser::ApiOrigin>,
    /// Set when this tab was opened from a compressed file (`.gz` / `.zst`).
    /// The tab's own `source_path` points at the decompressed temp file;
    /// Save re-compresses that temp back onto the original path. Save As to
    /// any other path leaves the original compressed file untouched.
    pub(crate) compressed_origin: Option<CompressedOrigin>,
    /// Set when this tab was opened from a password-protected zip. Save
    /// writes back into the zip; closing the tab removes the plain copy.
    pub(crate) protected_origin: Option<ProtectedOrigin>,
    /// Set on a Compare folders result tab: the folders it compared, so a
    /// row's copies can be opened in the Compare view.
    pub(crate) folder_compare: Option<crate::app::folder_compare::FolderCompareOrigin>,
    /// Repository root and path of this tab's file, asked of `git` once per
    /// source path: `(source_path, answer)`, the answer `None` when the file
    /// is not in a repository. Keyed on the path because a tab outlives its
    /// file: the welcome tab is asked (no file, so no repository) and the
    /// first file opened then reuses that tab, which used to inherit the
    /// "no repository" answer and grey out Cell history.
    pub(crate) git_root: Option<GitRootCache>,
    /// Committed versions Cell history has read so far, kept per tab so a
    /// second cell does not re-read the log. Dropped when HEAD moves.
    pub(crate) cell_history_cache: Option<CellHistoryCache>,
    /// Set when this tab is in large-file mode: the rows live on disk and the
    /// handle pages in whatever the view is showing. Its presence is also what
    /// makes the tab read-only (see `OctaApp::is_readonly`).
    pub(crate) large: Option<octa::formats::large::LargeTable>,
    /// The (offset, len, order, filter) the current page was fetched for, so
    /// scrolling only re-queries when the window actually moved.
    pub(crate) large_page_key: Option<crate::app::large_file::LargePageKey>,
    /// A filter typed in this tab but not yet run against a large file, with
    /// when it last changed. One per tab, so tiled tabs do not clear each
    /// other's.
    /// Re-querying a multi-gigabyte file on every keystroke would
    /// freeze the window, so the text has to settle first.
    pub(crate) large_filter_pending: Option<(String, std::time::Instant)>,
    /// A page of this large tab being fetched on a worker.
    pub(crate) large_fetch: Option<crate::app::large_file::LargeFetch>,
    /// This large tab's Save As being written by DuckDB; dropping it stops
    /// the write with the target untouched.
    pub(crate) large_export: Option<crate::app::file_io::large_save::LargeExport>,
}

/// Provenance of a transparently decompressed tab: the compressed file the
/// user opened, its codec, and the decompressed temp file the tab actually
/// reads/writes. `temp` gates save-back: only a save landing on exactly this
/// temp path is re-compressed onto `original`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompressedOrigin {
    pub(crate) original: std::path::PathBuf,
    pub(crate) codec: octa::formats::compression::Codec,
    pub(crate) temp: std::path::PathBuf,
}

/// A tab opened from a password-protected zip. Its `source_path` is the
/// decrypted copy `temp_file` inside `temp`; Save writes that copy, then
/// puts it back into `zip` encrypted with `passphrase`.
///
/// Memory only: never persisted, never logged. Deliberately not `Debug`, so
/// the passphrase cannot reach a log through a `{:?}`.
#[derive(Clone)]
pub(crate) struct ProtectedOrigin {
    pub(crate) zip: std::path::PathBuf,
    pub(crate) entry: String,
    pub(crate) passphrase: String,
    pub(crate) temp_file: std::path::PathBuf,
    /// Keeps the private folder alive while a tab uses it; the last drop
    /// removes the folder and the plain copy with it.
    pub(crate) _temp: std::sync::Arc<octa::formats::encrypt::ProtectedTempDir>,
}

/// Text-input staging buffers for the Chart Customise section. Kept on
/// `TabState` (not on `ChartConfig`) because they're UI scratch state that
/// shouldn't end up in any serialisation of the chart config.
#[derive(Default, Debug, Clone)]
pub(crate) struct ChartInputBuffers {
    pub hist_bins: String,
    pub x_min: String,
    pub x_max: String,
    pub x_step: String,
    pub y_min: String,
    pub y_max: String,
    pub y_step: String,
    pub forecast_periods: String,
    pub forecast_season: String,
    /// Why the last **Seasonality to table** opened nothing, shown under the
    /// row until the next click.
    pub seasonality_error: Option<String>,
}

pub(crate) struct OctaApp {
    pub(crate) tabs: Vec<TabState>,
    pub(crate) tab_groups: Vec<super::tabs::groups::TabGroup>,
    /// Tabs shown together in the window, each set named by its members' `tile`.
    pub(crate) tile_sets: Vec<super::tabs::tiling::TileSet>,
    /// Set only while `render_tiles` draws a tile: which one, for the code
    /// that decides who takes the keyboard and the wheel.
    pub(crate) tile_drawing: Option<super::tabs::tiling::TileDraw>,
    /// The New / Edit tab group dialog, when open.
    pub(crate) tab_group_dialog: Option<super::dialogs::tab_group::TabGroupDialog>,
    pub(crate) active_tab: usize,
    pub(crate) pending_close_tab: Option<usize>,
    /// Tabs of a closing group still waiting for their unsaved-changes
    /// prompt, asked one after another (`OctaApp::next_queued_close`).
    pub(crate) close_queue: Vec<super::tabs::TabId>,
    /// A quit in progress: the modified tabs still to be asked about
    /// (`OctaApp::next_exit_tab`). `None` while nobody is quitting.
    pub(crate) exit_queue: Option<Vec<super::tabs::TabId>>,
    /// The quit has asked all it had to and waits for running uploads.
    pub(crate) exit_after_uploads: bool,
    /// The same for copies it has stopped, and since when.
    pub(crate) exit_after_copies: Option<std::time::Instant>,
    /// The question before a long-running copy is stopped.
    pub(crate) stop_ask: Option<crate::app::dialogs::big_copy::StopAsk>,
    pub(crate) registry: FormatRegistry,
    pub(crate) theme_mode: ThemeMode,
    /// Session search behaviour (Filter vs Highlight). Seeded from
    /// `settings.search_result_mode`; the search-bar toggle edits this without
    /// persisting. Governs the table view only; text/tree views always
    /// highlight.
    pub(crate) search_result_mode: data::SearchResultMode,
    /// Recent search queries (most-recent first), persisted across sessions to
    /// `<config_dir>/state/search_history.json`. Surfaced in the search-box history
    /// dropdown; capped at `settings.search_history_limit`.
    pub(crate) search_history: Vec<String>,
    /// Questions asked in the two Ask boxes.
    pub(crate) ask_history: crate::app::ask_history::AskHistory,
    /// Saved SQL snippets (named query library), persisted to
    /// `<config_dir>/sql/sql_snippets.json`. Offered in the SQL panel's Snippets
    /// dropdown.
    pub(crate) sql_snippets: Vec<super::sql_snippets::SqlSnippet>,
    /// Active "Save SQL snippet" dialog (name + description buffers + the query
    /// being saved), or `None` when closed.
    pub(crate) sql_snippet_save: Option<SqlSnippetDraft>,
    /// Whether the SQL snippets manager window is open (app-level; the snippet
    /// library is shared across tabs).
    pub(crate) sql_snippets_window_open: bool,
    /// Snippet awaiting the "Delete it?" answer.
    pub(crate) pending_snippet_delete: Option<String>,
    /// A Run or Explain held back by the same-source question.
    pub(crate) pending_same_source:
        Option<crate::app::dialogs::library_same_source::PendingSameSource>,
    /// Window-size mode for the SQL snippets manager window.
    pub(crate) sql_snippets_window_size: ui::settings::DialogSize,
    /// Saved chat prompts (named prompt library), persisted to
    /// `<config_dir>/assistant/chat_prompts.json`. Offered in the chat panel's Prompts
    /// manager window.
    pub(crate) chat_prompts: Vec<super::chat_prompts::ChatPrompt>,
    /// Active "Save chat prompt" dialog (name + description buffers + the prompt
    /// being saved), or `None` when closed.
    pub(crate) chat_prompt_save: Option<ChatPromptDraft>,
    pub(crate) settings: AppSettings,
    /// The concrete icon variant in use for this session. Equals
    /// `settings.icon_variant` for non-Random; for Random, holds the
    /// once-per-launch rolled color so toolbar/window icons stay consistent.
    pub(crate) resolved_icon: IconVariant,
    pub(crate) settings_dialog: SettingsDialog,
    /// Whether the search text field should be focused next frame.
    pub(crate) search_focus_requested: bool,
    /// "Unsaved changes" dialog state
    pub(crate) show_close_confirm: bool,
    /// Whether we already decided to quit (skip further confirm)
    pub(crate) confirmed_close: bool,
    /// System clipboard handle (shared, lazily initialized)
    /// Logo texture for toolbar (small, native SVG size)
    pub(crate) logo_texture: Option<egui::TextureHandle>,
    /// Logo texture for welcome screen (large, rendered from SVG at high resolution)
    pub(crate) welcome_logo_texture: Option<egui::TextureHandle>,
    /// File paths passed via command line (loaded on first frame). Each path
    /// opens in its own tab; the first replaces the empty welcome tab.
    pub(crate) initial_files: Vec<std::path::PathBuf>,
    /// Listener for files a later `octa <file>` hands over. `None` when the
    /// setting is off or another Octa already holds the role.
    pub(crate) instance: Option<octa::single_instance::Listener>,
    /// Focus was requested for handed-over files; next frame flashes the
    /// taskbar entry instead if the OS refused it.
    pub(crate) attention_pending: bool,
    /// The long task the finish notification is waiting on: its label and
    /// when the busy span started (`notify_watch.rs`).
    pub(crate) long_task: Option<(String, std::time::Instant)>,
    /// Worker threads that hold a token while they run (`notify_watch`).
    pub(crate) long_tasks: crate::app::notify_watch::LongTasks,
    /// Set the Windows taskbar's large icon on the next frame (needs
    /// `eframe::Frame`, which only `ui()` has).
    pub(crate) taskbar_icon_pending: bool,
    /// Pending file to open after unsaved-changes dialog resolves
    pub(crate) pending_open_file: bool,
    /// Show unsaved-changes dialog before opening a new file
    pub(crate) show_open_confirm: bool,
    /// Show the About dialog
    pub(crate) show_about_dialog: bool,
    /// Show the "Report AI content" dialog (Store generative-AI policy).
    pub(crate) show_ai_report_dialog: bool,
    /// The My IP address window, open while `Some`.
    pub(crate) my_address: Option<crate::app::dialogs::my_address::MyAddressState>,
    /// The days off, the both-ends choice and the holiday list last used for
    /// a working-days calculation, so the next one starts from them. Kept
    /// until Octa closes.
    pub(crate) last_work_calendar: Option<([bool; 7], bool, String)>,
    /// Show the Documentation dialog
    pub(crate) show_documentation_dialog: bool,
    /// Window-size mode for the Documentation dialog.
    pub(crate) documentation_size: DialogSize,
    /// Index of the active documentation section (sidebar selection). Reset
    /// to 0 each time the dialog opens.
    pub(crate) docs_active_section: usize,
    /// Live filter text for the Documentation dialog's section search box.
    /// Empty shows every section; otherwise the sidebar narrows to sections
    /// whose title or body contains the query (case-insensitive).
    pub(crate) docs_search_query: String,
    /// Show the Update dialog
    pub(crate) show_update_dialog: bool,
    /// Confirm before reloading the raw CSV/TSV file when un-aligning columns.
    pub(crate) show_unalign_confirm: bool,
    /// Update check state shared with background thread
    pub(crate) update_state: Arc<Mutex<UpdateState>>,
    /// One-shot: the startup update check has been kicked off. Only set when
    /// the check actually ran, so a later manual "Check for updates" is not
    /// mistaken for the startup one.
    pub(crate) startup_update_started: bool,
    /// One-shot: the startup check's result has been acted on.
    pub(crate) startup_update_seen: bool,
    /// Whether the release-notes window for the running version is waiting to
    /// be shown. Both the version and the notes are compile-time constants, so
    /// there is nothing to carry.
    pub(crate) pending_release_notes: bool,
    pub(crate) status_message: Option<(String, std::time::Instant)>,
    /// The status message that reports a success (shown green). Matched
    /// exactly against `status_message`, so any later message, whatever its
    /// words in whichever language, shows as the failure colour again.
    pub(crate) status_success: Option<String>,
    /// Last time the auto-save timer ran a pass (transient, set at startup and
    /// after each pass / Settings apply). Drives `drive_auto_save`.
    pub(crate) last_auto_save: std::time::Instant,
    /// Set at startup when the previous run ended uncleanly or a crash file is
    /// waiting; drives a one-shot "export a debug report?" dialog.
    pub(crate) pending_crash_offer: bool,
    /// Recently opened file paths (most recent first).
    pub(crate) recent_files: Vec<String>,
    /// Zoom level in percent (100 = default, steps of 5).
    pub(crate) zoom_percent: u32,
    /// Status bar navigation input buffer.
    pub(crate) nav_input: String,
    /// Focus the status-bar navigation input next frame (Ctrl+G / Go To Cell).
    pub(crate) nav_focus_requested: bool,
    /// The tab a refresh should land in, and the source it waits for
    /// (`app::refresh`).
    pub(crate) reload_target: Option<crate::app::refresh::ReloadTarget>,
    /// A refresh waiting on the "this tab or a new tab" dialog.
    pub(crate) pending_refresh: Option<crate::app::refresh::PendingRefresh>,
    /// Tab whose Save found the file changed on disk since it was opened,
    /// waiting on the overwrite / reload / cancel prompt.
    pub(crate) pending_overwrite_confirm: Option<usize>,
    /// The **Load whole table** dialog, while it is up.
    pub(crate) load_all: Option<crate::app::dialogs::load_all::LoadAllState>,
    /// The question before a database sort or filter drops unsaved edits.
    pub(crate) view_edit_prompt: Option<crate::app::db_view::ViewEditPrompt>,
    /// Tab whose save is waiting on the partly-loaded confirmation, and
    /// whether it is a Save As (`true`) rather than a Save.
    pub(crate) pending_partial_save_confirm: Option<(usize, bool)>,
    /// The user answered "Save anyway" on that dialog, so the save it
    /// re-triggers must not ask again. Cleared by the save it lets past.
    pub(crate) partial_save_acknowledged: bool,
    /// Pending modal table picker (DB sources containing multiple tables).
    pub(crate) pending_table_picker: Option<ui::table_picker::TablePickerState>,
    /// Pending multi-select sheet picker, shown when an Excel workbook has
    /// more sheets than `excel_max_auto_sheets`. The user ticks which sheets
    /// to open (each in its own tab).
    pub(crate) pending_sheet_picker: Option<SheetPickerState>,
    /// A single-table file read running on a background thread (size-gated at
    /// `BACKGROUND_LOAD_MIN_BYTES`). Polled each frame by task C2; `None` when
    /// no background load is in flight.
    /// One-shot handoff from `load_file`'s decompression hook to
    /// `apply_loaded_table`: (original compressed path, codec, decompressed
    /// temp path). The load itself runs on the temp path; `apply_loaded_table`
    /// claims the origin only when the path it applies matches the recorded
    /// temp, so a failed load cannot mislabel the next unrelated open.
    /// Several can wait at once, as with `pending_protected_origins`.
    pub(crate) pending_compressed_origins: Vec<(
        std::path::PathBuf,
        octa::formats::compression::Codec,
        std::path::PathBuf,
    )>,
    /// Handoffs from `open_protected` to the tab placed on each decrypted
    /// copy, each claimed only by a tab on exactly its `temp_file` (see
    /// `claim_protected_origin`). Several can wait at once: a second
    /// protected open must not drop the first while its read still runs.
    pub(crate) pending_protected_origins: Vec<ProtectedOrigin>,
    pub(crate) pending_loads: Vec<PendingLoad>,
    /// Keeps the file opened last on screen (see `file_io::open_order`).
    pub(crate) open_order: crate::app::file_io::open_order::OpenOrder,
    /// Files being read for the Union dialog on a worker thread (see
    /// `drive_union_prep`). The dialog opens when this completes.
    pub(crate) union_prep: Option<UnionPrep>,
    /// Progress of the running union phase (cloud download, then read), shown
    /// as a status-bar spinner. Cleared when the dialog opens or the job fails.
    pub(crate) union_progress: Option<UnionProgress>,
    /// Groups and tile sets from the last session, waiting for their tabs.
    pub(crate) pending_layout: Option<crate::app::session::SessionLayout>,
    /// SQL editors from the last session, waiting for a tab to go on.
    pub(crate) pending_editors: Vec<crate::app::session::SavedEditors>,
    /// Files queued for batch open (e.g. from a multi-select File->Open dialog
    /// or multiple paths on the command line). Drained one per frame so that
    /// any modal picker that surfaces during a load (e.g. multi-table DB)
    /// pauses the queue naturally until the user resolves it.
    pub(crate) pending_open_queue: std::collections::VecDeque<std::path::PathBuf>,
    /// Stack of recently-closed tabs for the `ReopenLastClosedTab` shortcut
    /// (default Ctrl+Shift+T). Most recent close is at the back; capped at
    /// `MAX_CLOSED_TAB_HISTORY`. Each snapshot carries enough state to
    /// reopen - path-backed tabs reload from disk, scratch tabs restore
    /// the full `TabState` clone verbatim.
    pub(crate) recently_closed_tabs: std::collections::VecDeque<ClosedTabSnapshot>,
    /// Tab indices the user marked via Ctrl-click on the tab bar - used to
    /// drive tab-vs-tab compare (right-click menu / `CompareSelectedTabs`
    /// shortcut). Cleared on any plain (non-Ctrl) tab click. Does not
    /// include the active tab; the active tab is always treated as one
    /// participant in compare.
    pub(crate) tab_multi_selection: std::collections::HashSet<usize>,
    /// Queue of columns whose date inference was ambiguous (US vs European)
    /// and need user confirmation. Each entry is shown as a modal one at a
    /// time; the head of the queue is the active dialog.
    pub(crate) pending_date_pickers: std::collections::VecDeque<DateAmbiguity>,
    /// One-shot prompt offered when a large CSV/TSV is opened: keep coloring
    /// and alignment on (slow but full-featured) or disable them just for
    /// this file. `None` while no prompt is pending. Resolved by the user via
    /// `raw_perf_prompt::render_raw_perf_prompt_dialog`.
    pub(crate) pending_raw_perf_prompt: Option<RawPerfPrompt>,
    /// Pending date-format-change banner to render above the central panel.
    /// Set by `report_date_findings` whenever one or more columns are
    /// promoted with a non-ISO source layout. `None` once dismissed.
    pub(crate) pending_date_warning: Option<DateWarning>,
    /// Pending near-miss date banner: columns that looked date-shaped but had
    /// unparseable values, so they were left as text. `None` once dismissed.
    pub(crate) pending_date_parse_warning: Option<DateParseWarning>,
    /// Pending whitespace-trim banner: the columns that had leading/trailing
    /// whitespace stripped on load. `None` once dismissed.
    pub(crate) pending_trim_warning: Option<TrimWarning>,
    /// Pending number-promotion banner: the text columns read as European- or
    /// English-formatted numbers on load. `None` once dismissed.
    pub(crate) pending_number_warning: Option<NumberWarning>,
    /// Queue of columns that are numeric but written ambiguously (`1,234` is
    /// one thousand in a German file and one point two three four in an
    /// English one). Shown one modal at a time, head of the queue first.
    pub(crate) pending_number_pickers: std::collections::VecDeque<NumberAmbiguity>,
    /// Pending malformed-file repair prompt (opt-in via
    /// `offer_repair_on_malformed`). Set by `load_file` when a CSV/TSV looks
    /// malformed; resolved by `dialogs::repair_file::render_repair_file_dialog`.
    pub(crate) pending_file_repair: Option<FileRepair>,
    /// Pending "round on save?" prompt. Set when a save is requested on a tab
    /// that has per-column rounding formats; resolved by
    /// `round_save_prompt::render_round_save_prompt_dialog`.
    pub(crate) pending_round_save: Option<RoundSavePrompt>,
    /// A save refused before it replaced its file (characters the character
    /// set cannot store); resolved by `write_refusal::render_write_refusal`.
    pub(crate) write_refusal: Option<WriteRefusal>,
    /// Pending "include formatting?" prompt. Set when saving a tab that has
    /// marks, conditional colours, frozen columns or number formats to
    /// `.xlsx`; resolved by
    /// `xlsx_style_save::render_xlsx_style_save_dialog`.
    pub(crate) pending_xlsx_style_save: Option<XlsxStylePrompt>,
    /// A save that would lose a time zone, waiting for the user's pick;
    /// resolved by `dialogs::zone_save`.
    pub(crate) pending_zone_save: Option<ZoneSavePrompt>,
    /// A save that would leave values empty, waiting for the user's answer;
    /// resolved by `dialogs::emptied_save`.
    pub(crate) pending_emptied_save: Option<EmptiedSavePrompt>,
    /// A save into a workbook the cells cannot carry, waiting for the user's
    /// answer; resolved by `workbook_save::resolve_workbook_prompt`.
    pub(crate) pending_workbook_prompt: Option<WorkbookPrompt>,
    /// Save As questions (rows, open the new file, CSV options), drawn by
    /// `save_as_dialog::render_save_as_dialog`.
    pub(crate) pending_save_as: Option<SaveAsPrompt>,
    /// File -> Save with password... dialog, drawn by
    /// `password_save::render_password_save_dialog`.
    pub(crate) password_save: Option<crate::app::dialogs::password_save::PasswordSaveState>,
    /// Set while auto-save runs its pass, so a save knows it was not asked
    /// for: auto-save keeps an earlier version of a file only once per run of
    /// Octa (see `versioned_paths`), or its timer would push every useful
    /// version out of the per-file limit.
    pub(crate) saving_automatically: bool,
    /// Files an earlier version was kept of during this run of Octa.
    pub(crate) versioned_paths: std::collections::HashSet<std::path::PathBuf>,
    /// File -> Earlier versions.
    pub(crate) file_versions_dialog: Option<crate::app::dialogs::file_versions::FileVersionsState>,
    /// Session-only "do not ask again" tick on the formatting prompt itself
    /// (the checkbox state persists across prompts within one run; whether it
    /// is applied is decided per answer).
    pub(crate) xlsx_style_remember: bool,
    /// Pending "apply schema changes?" prompt. Set when saving a DB tab whose
    /// columns differ from the on-disk schema; resolved by
    /// `schema_change_save::render_schema_change_save_dialog`.
    pub(crate) pending_schema_change_save: Option<SchemaChangeSavePrompt>,
    /// Pending live-DB write-back confirmation: raised by saving a modified
    /// db-origin tab; resolved by
    /// `db_write_back::render_db_write_back_dialog` (Confirm spawns the
    /// worker, Cancel keeps the edits).
    pub(crate) pending_db_write_back: Option<crate::app::dialogs::db_write_back::DbWriteBackPrompt>,
    /// In-flight live-DB write-back worker, if any (one at a time app-wide).
    pub(crate) db_write_back_job: Option<crate::app::dialogs::db_write_back::DbWriteBackJob>,
    /// The rows a write-back found changed by someone else, waiting for the
    /// user's choices; drawn by `db_conflicts::render_db_conflicts_dialog`.
    pub(crate) db_conflicts: Option<crate::app::dialogs::db_conflicts::DbConflictsState>,
    pub(crate) ask_filter_job: Option<AskFilterJob>,
    /// One in-flight whole-source search (see `app::full_scan`).
    pub(crate) full_scan_job: Option<crate::app::full_scan::FullScanJob>,
    /// Row cap to put back once the reload started by **Load all rows**
    /// lands. The cap is process-wide and the read runs on a worker, so
    /// a scope guard would be gone before the file was read.
    pub(crate) load_cap_to_restore: Option<usize>,
    /// In-flight plain-language query request ("Ask" in the SQL panel header).
    /// `Some` while the assistant is answering; drained by `drain_ask_sql`.
    pub(crate) ask_sql_job: Option<AskSqlJob>,
    pub(crate) join_keys_dialog: Option<crate::app::dialogs::join_keys::JoinKeysState>,
    pub(crate) join_diag_dialog: Option<crate::app::dialogs::join_diag::JoinDiagState>,
    pub(crate) db_compare_dialog: Option<crate::app::dialogs::db_compare::DbCompareState>,
    /// Analyse -> Compare folders..., also filled from the sidebars' "Add to
    /// folder comparison...". The scan runs on a worker.
    pub(crate) folder_compare: Option<crate::app::dialogs::folder_compare::FolderCompareState>,
    /// "Compare these files...": `(left, right)`. `apply_loaded_table` opens
    /// the Compare view once `left` has landed in its tab.
    pub(crate) pending_pair_compare: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// A clicked multi-search hit waiting for its file (or cloud object) to
    /// land, to put the cursor on its cell.
    pub(crate) pending_hit: Option<crate::app::multi_search::HitFocus>,
    /// A clicked database hit waiting for its table's tab, to type the
    /// search into it.
    pub(crate) pending_db_search: Option<(
        octa::data::multi_search::HitOrigin,
        octa::data::sources::Find,
    )>,
    pub(crate) drift_dialog: Option<crate::app::dialogs::drift::DriftState>,
    pub(crate) merge_versions_dialog:
        Option<crate::app::dialogs::merge_versions::MergeVersionsState>,
    pub(crate) test_data_dialog: Option<crate::app::dialogs::test_data::TestDataState>,
    /// The pending "this file is very large" question, if one is on screen.
    pub(crate) pending_large_file_notice:
        Option<crate::app::dialogs::large_file_notice::LargeFileNotice>,
    /// A running conversion to a temporary Parquet file.
    pub(crate) large_convert_job: Option<crate::app::dialogs::large_file_notice::LargeConvertJob>,
    /// A file opening in large-file mode, on a worker.
    pub(crate) large_open_job: Option<crate::app::large_file::LargeOpenJob>,
    /// Pictures of a Graph view being written, on workers.
    pub(crate) graph_exports: Vec<crate::view_modes::json_graph::GraphExport>,
    /// Path the large-file size check must skip exactly once, set when the user
    /// answered "Open normally".
    pub(crate) large_check_bypass: Option<std::path::PathBuf>,
    pub(crate) rel_map_dialog: Option<crate::app::dialogs::rel_map::RelMapState>,
    /// Analyse -> Database overview...: the Where window, the plan, Before
    /// running and the run, one step at a time.
    pub(crate) run_flow: Option<crate::app::dialogs::run_flow::RunFlow>,
    pub(crate) db_copy_dialog: Option<crate::app::dialogs::db_copy::DbCopyState>,
    /// Cancelled copies on their way to an end; their windows are closed.
    pub(crate) closed_db_copies: Vec<crate::app::dialogs::db_copy::DbCopyState>,
    /// Databases sidebar -> Export tables...
    pub(crate) db_export_dialog: Option<crate::app::dialogs::db_export::DbExportState>,
    /// Copy / move / delete a cloud object or folder (cloud tree context menu).
    pub(crate) cloud_transfer_dialog:
        Option<crate::app::dialogs::cloud_transfer::CloudTransferState>,
    /// The same for cloud copies, moves and deletes.
    pub(crate) closed_transfers: Vec<crate::app::dialogs::cloud_transfer::CloudTransferState>,
    /// File > Save to cloud/SFTP..., and the cloud tree's Save the active tab
    /// here...
    pub(crate) cloud_upload_dialog: Option<crate::app::dialogs::cloud_upload::CloudUploadState>,
    /// Uploads whose temp copy is still being written (`cloud_upload`).
    pub(crate) pending_uploads: Vec<crate::app::dialogs::cloud_upload::PendingUpload>,
    /// Pending "Parse in new tab" modal. Set when the user picks a scope
    /// from the Edit menu or right-click; cleared when the modal is
    /// dismissed (Cancel) or the parse succeeds (Open).
    pub(crate) pending_parse_modal: Option<crate::app::dialogs::parse_in_new_tab::ParseModalState>,
    /// Active Schema Export dialog target + window size, or `None` when
    /// the dialog isn't open. Switching targets while the dialog is up
    /// mutates `target` in place; closing the dialog clears the field.
    pub(crate) schema_export: Option<SchemaExportState>,
    /// Active Pivot / Unpivot dialog state, or `None` when closed. Operates on
    /// the active tab; running it builds a DuckDB PIVOT/UNPIVOT query and lands
    /// the result in a new detached tab (see `src/app/dialogs/pivot.rs`).
    pub(crate) pivot_dialog: Option<PivotState>,
    pub(crate) timeseries_dialog: Option<TimeseriesState>,
    pub(crate) batch_convert_dialog: Option<BatchConvertState>,
    pub(crate) workbook_dialog: Option<WorkbookState>,
    pub(crate) open_url_dialog: Option<OpenUrlState>,
    /// File > Open API endpoint...: which saved endpoint to fetch.
    pub(crate) api_endpoint_dialog: Option<crate::app::dialogs::api_endpoint::ApiEndpointState>,
    /// Pending Schema drift scan dialog. Opened from the Analyse menu or a
    /// folder's sidebar context menu; the scan itself runs on a worker.
    pub(crate) schema_drift_dialog: Option<SchemaDriftState>,
    pub(crate) harmonise_dialog: Option<crate::app::state::HarmoniseState>,
    /// Pending Report dialog (File -> Report...). The build runs on a
    /// worker; the result slot is drained by the update loop.
    pub(crate) report_dialog: Option<ReportState>,
    /// Pending Fuzzy join dialog (Data -> Fuzzy join...). The join runs
    /// on a worker; the result slot is drained by the update loop.
    pub(crate) fuzzy_join_dialog: Option<FuzzyJoinState>,
    /// The last report written this session, so the status bar can offer
    /// to open it. Session-only.
    pub(crate) last_report_path: Option<std::path::PathBuf>,
    /// Active multi-column sort dialog state, or `None` when closed. Sorts the
    /// active tab in place (see `src/app/dialogs/multi_sort.rs`).
    pub(crate) multi_sort_dialog: Option<MultiSortState>,
    /// Active git revision-picker, or `None` when closed. Compares the active
    /// tab against a committed version (see `src/app/dialogs/git_compare.rs`).
    pub(crate) git_compare_dialog: Option<GitCompareState>,
    /// Active correlation-matrix dialog, or `None` when closed. Computes a
    /// correlation matrix into a detached tab (see `src/app/dialogs/correlation.rs`).
    pub(crate) correlation_dialog: Option<CorrelationState>,
    /// Active Find lookup tables dialog, or `None` when closed. Scans the
    /// active tab on a worker for columns that always follow another column
    /// (see `src/app/dialogs/lookups.rs`).
    pub(crate) lookups_dialog: Option<LookupsState>,
    /// Active Cell history dialog, or `None` when closed. Follows one cell
    /// through the Git history of the tab's file (see
    /// `src/app/dialogs/cell_history.rs`).
    pub(crate) cell_history_dialog: Option<CellHistoryState>,
    /// Active binary cell viewer, or `None` when closed (see
    /// `src/app/dialogs/binary_viewer.rs`).
    pub(crate) binary_viewer: Option<BinaryViewerState>,
    /// Copies handed to the system's own viewer. A `TempDir` deletes itself
    /// when dropped, so they go when Octa closes.
    pub(crate) binary_temp_dir: Option<tempfile::TempDir>,
    /// Active Compare-distributions dialog, or `None` when closed.
    pub(crate) dist_compare_dialog: Option<DistCompareState>,
    /// Active Referential-integrity dialog, or `None` when closed.
    pub(crate) referential_dialog: Option<ReferentialState>,
    /// Active unit / currency split dialog, or `None` when closed.
    pub(crate) units_dialog: Option<UnitsState>,
    /// Active Transform-column dialog state, or `None` when closed. Reshapes
    /// the active tab in place (see `src/app/dialogs/transform.rs`).
    pub(crate) transform_dialog: Option<TransformState>,
    /// Active Conditional-column (CASE) dialog state, or `None` when closed.
    /// Builds a new column from an if / else-if / else rule chain over the
    /// active tab (see `src/app/dialogs/conditional_column.rs`).
    pub(crate) conditional_column_dialog: Option<ConditionalColumnState>,
    /// Active "Rename columns" dialog state, or `None` when closed.
    /// Bulk-renames columns of the active tab (see
    /// `src/app/dialogs/rename_columns.rs`).
    pub(crate) rename_columns_state: Option<RenameColumnsState>,
    /// Active "Random sample" dialog state, or `None` when closed
    /// (`src/app/dialogs/random_sample.rs`).
    pub(crate) random_sample_dialog: Option<RandomSampleState>,
    /// **Columns -> Hash columns...**, while it is up.
    pub(crate) hash_columns_dialog: Option<crate::app::dialogs::hash_columns::HashColumnsState>,
    /// **Columns -> Calculated column...**, while it is up.
    pub(crate) calculated_column_dialog: Option<crate::app::dialogs::calculated_column::CalcState>,
    /// **Columns -> Classify with Jev...**, while it is up.
    pub(crate) classify_dialog: Option<crate::app::dialogs::classify::ClassifyState>,
    /// **Edit -> Fill series...**, while it is up.
    pub(crate) fill_series_dialog: Option<crate::app::dialogs::fill_series::FillSeriesState>,
    /// **Analyse -> Cohorts...**, while it is up.
    pub(crate) cohort_dialog: Option<crate::app::dialogs::cohort::CohortState>,
    /// **Analyse -> Funnel...**, while it is up.
    pub(crate) funnel_dialog: Option<crate::app::dialogs::funnel::FunnelState>,
    /// **Analyse -> Customer segments (RFM)...**, while it is up.
    pub(crate) rfm_dialog: Option<crate::app::dialogs::rfm::RfmState>,
    /// **Columns -> Number bands...**, while it is up.
    pub(crate) bands_dialog: Option<crate::app::dialogs::bands::BandsState>,
    /// **Data -> Pseudonymise...**, while it is up.
    pub(crate) pseudonymise_dialog: Option<crate::app::dialogs::pseudonymise::PseudonymiseState>,
    /// **Data -> Put real values back...**, while it is up.
    pub(crate) restore_values_dialog:
        Option<crate::app::dialogs::restore_values::RestoreValuesState>,
    pub(crate) convert_units_dialog: Option<crate::app::dialogs::convert_units::ConvertUnitsState>,
    pub(crate) sepa_dialog: Option<crate::app::dialogs::sepa::SepaState>,
    /// Background downloads of reference data, shared with Settings.
    pub(crate) reference_jobs: octa::reference::jobs::Jobs,
    /// The launch-time check for due downloads has run.
    pub(crate) reference_started: bool,
    /// Download failures waiting in the Online data error window.
    pub(crate) reference_errors: Vec<String>,
    /// Text recognition's background job, shared with Settings.
    pub(crate) ocr_work: octa::formats::ocr::work::Work,
    /// The question before a scanned file opens without the models.
    pub(crate) pending_ocr_prompt: Option<crate::app::dialogs::ocr::OcrPrompt>,
    /// Files whose recognition the user put off this session (Not now).
    pub(crate) ocr_declined: std::collections::HashSet<std::path::PathBuf>,
    /// **Data -> Reference data...**, while it is up.
    pub(crate) reference_dialog: Option<crate::app::dialogs::reference_data::ReferenceState>,
    /// Find a command (Ctrl+K), while it is open.
    pub(crate) command_search: Option<crate::app::command_search::CommandSearchState>,
    /// Active New-table dialog state, or `None` when closed. Opens a blank
    /// editable grid in a new tab (see `src/app/dialogs/new_table.rs`).
    pub(crate) new_table_dialog: Option<NewTableState>,
    /// Active "Tidy up" dialog state, or `None` when closed
    /// (`src/app/dialogs/tidy_up.rs`).
    pub(crate) tidy_up_dialog: Option<TidyUpState>,
    /// Active "Export to PDF" dialog state, or `None` when closed
    /// (`src/app/dialogs/pdf_export.rs`). Exports whatever the active tab is
    /// showing: the grid, the Summary tab, the Quality report, any result tab.
    pub(crate) pdf_export_dialog: Option<PdfExportState>,
    /// Pending "name this bookmark" dialog, or `None` when closed. On save,
    /// pushes a session bookmark onto the active tab.
    pub(crate) bookmark_draft: Option<BookmarkDraft>,
    /// Pending Auto-refresh dialog (`src/app/dialogs/auto_refresh.rs`).
    pub(crate) auto_refresh_dialog: Option<crate::app::dialogs::auto_refresh::AutoRefreshDialog>,
    /// Billed engines whose per-read cost warning was already shown.
    pub(crate) billed_warned: std::collections::HashSet<octa::db::DbEngine>,
    /// Pending "rename tab" dialog, or `None` when closed. On save, sets the
    /// target tab's `user_tab_name`.
    pub(crate) tab_rename_draft: Option<TabRenameDraft>,
    /// Active Anonymise-columns dialog state, or `None` when closed. Masks or
    /// scrambles chosen columns of the active tab (see
    /// `src/app/dialogs/anonymize.rs`).
    pub(crate) anonymize_dialog: Option<AnonymizeState>,
    /// Active Fill-missing-values (impute) dialog state, or `None` when
    /// closed. Fills null / empty cells in one column using the chosen strategy
    /// (see `src/app/dialogs/impute.rs`).
    pub(crate) impute_dialog: Option<ImputeState>,
    /// Columns -> Change type... (also raised by the header's Change type
    /// submenu when the chosen type would not convert everything).
    pub(crate) retype_dialog: Option<RetypeState>,
    /// Whether the Tab memory dialog is open.
    /// The passphrase prompt for a protected file, when one is open.
    pub(crate) passphrase_prompt: Option<crate::app::dialogs::passphrase::PassphraseState>,
    /// Whether the Tab memory dialog is open.
    pub(crate) show_tab_memory: bool,
    /// Window-size mode for the Tab memory dialog.
    pub(crate) tab_memory_size: ui::settings::DialogSize,
    /// Active Detect-outliers dialog state, or `None` when closed. Flags
    /// numeric outlier cells in the active tab (see `src/app/dialogs/outliers.rs`).
    pub(crate) outlier_dialog: Option<OutlierState>,
    /// Active Detect-PII dialog state, or `None` when closed. Reports likely
    /// personal-data columns (see `src/app/dialogs/pii.rs`).
    pub(crate) pii_dialog: Option<PiiState>,
    /// Active Find-near-duplicates dialog state, or `None` when closed. Runs a
    /// fuzzy-duplicate scan on a worker thread (see
    /// `src/app/dialogs/find_fuzzy_duplicates.rs`).
    pub(crate) fuzzy_duplicates_dialog: Option<FuzzyDuplicatesState>,
    /// Active Partition-by-column dialog state, or `None` when closed. Writes
    /// one file per distinct column value into an output directory (see
    /// `src/app/dialogs/partition.rs`).
    pub(crate) partition_dialog: Option<PartitionState>,
    /// Active Union-tables dialog state, or `None` when closed. Stacks
    /// multiple open tabs row-by-row into a new reconciled tab (see
    /// `src/app/dialogs/union.rs`).
    pub(crate) union_dialog: Option<UnionState>,
    /// Active Join-tables dialog state, or `None` when closed. Joins
    /// multiple open tabs column-by-column on shared key columns, opening
    /// the result in a new tab (see `src/app/dialogs/join.rs`).
    pub(crate) join_dialog: Option<JoinState>,
    /// Currently opened directory tree sidebar (`None` = sidebar hidden).
    pub(crate) directory_tree: Option<ui::directory_tree::DirectoryTreeState>,
    /// Git marks for the folder sidebar (see `app::git_marks`).
    pub(crate) git_marks: crate::app::git_marks::GitMarksCache,
    /// How many key presses of the Konami sequence have been matched so far.
    pub(crate) konami_index: u8,
    /// Wall-clock deadline up to which the confetti overlay is animated.
    pub(crate) confetti_until: Option<std::time::Instant>,
    /// Click counter on the toolbar Octa logo. Reaching 7 clicks within
    /// `LOGO_CLICK_WINDOW` activates the hidden Rainbow theme.
    pub(crate) logo_click_count: u8,
    /// Most recent click timestamp on the Octa logo. Used to expire stale
    /// streaks from `logo_click_count`.
    pub(crate) logo_last_click: Option<std::time::Instant>,
    /// `true` while the hidden Rainbow theme is active. Decoupled from
    /// `theme_mode == Rainbow` so the surrounding code can keep using
    /// `theme_mode` without surprise.
    pub(crate) rainbow_active: bool,
    /// Click counter on the welcome-screen logo. Reaching 3 clicks within
    /// `WELCOME_LOGO_CLICK_WINDOW` triggers the snowfall easter egg. Reset
    /// once the snowfall starts or the window expires.
    pub(crate) welcome_logo_click_count: u8,
    /// Timestamp of the most recent welcome-logo click.
    pub(crate) welcome_logo_last_click: Option<std::time::Instant>,
    /// Wall-clock deadline up to which the snowfall overlay is animated.
    /// `None` when no snow is falling.
    pub(crate) snowfall_until: Option<std::time::Instant>,
    /// Wall-clock deadline for the passive Christmas overlay, set on the first
    /// frame it paints (`None` until then, and for a session that never sees
    /// Dec 24-26). See `easter_eggs::festive_intro_running`.
    pub(crate) christmas_until: Option<std::time::Instant>,
    /// The same deadline for the New Year fireworks. Separate from the
    /// Christmas one so a session spanning both holidays gets both.
    pub(crate) new_year_until: Option<std::time::Instant>,
    /// The octopus's own easter eggs, see `easter_eggs::Eggs`.
    pub(crate) eggs: crate::app::easter_eggs::Eggs,
    /// Session-only read-only mode. When `true`, every editing path
    /// (cell edits, structural changes, marks, undo/redo, cut/paste,
    /// raw-text editor, SQL DML) short-circuits. Toggled via the
    /// `ToggleReadOnly` shortcut (default F8). NOT persisted - every
    /// launch starts editable.
    pub(crate) readonly_mode: bool,
    /// Pending modal that announces the current read-only state
    /// (enabled / disabled). `None` while no notice is queued. Shown
    /// once per toggle; suppressible globally via Settings.
    pub(crate) pending_readonly_notice: Option<ReadOnlyNotice>,
    /// One-shot flag: cleared on the first frame after Octa enqueues its
    /// pinned-tab restore set. Without it the pin-load block would re-run
    /// every frame (since `initial_files` empties on first frame anyway).
    pub(crate) startup_pin_load_done: bool,
    /// Multi-search panel state - query, scope, results, background
    /// worker. Initialised hidden; opened via **Search -> Multi-search...**
    /// or the `MultiSearch` keyboard shortcut.
    pub(crate) multi_search: super::multi_search::MultiSearchState,
    pub(crate) cleanup_panel: super::cleanup_panel::CleanupPanelState,
    /// Whether the column navigator panel is open. Session-only, like the
    /// clean-up and multi-search panels; never persisted.
    pub(crate) column_navigator_visible: bool,
    /// Live filter text for the column navigator's search box. Session-only,
    /// per app (not per tab): switching tabs keeps the typed query.
    pub(crate) column_navigator_query: String,
    /// Whether the edit audit trail panel is open. Session-only, like the
    /// column navigator; never persisted.
    pub(crate) edit_audit_visible: bool,
    /// Whether the Recipe panel is open. Session-only.
    pub(crate) recipe_panel_visible: bool,
    pub(crate) apply_recipe_dialog: Option<crate::app::recipe::ApplyRecipeState>,
    pub(crate) recipe_key_dialog: Option<crate::app::recipe::RecipeKeyState>,
    /// In-GUI chat assistant panel state (conversation, input, provider
    /// switching). Initialised hidden; opened via the toolbar Assistant
    /// button or the `ToggleChatPanel` shortcut.
    pub(crate) chat: super::chat_panel::ChatPanelState,
    /// Finished API-endpoint fetches waiting for the UI thread, drained per
    /// frame. Same channel shape as the cloud and database open slots.
    pub(crate) api_pending_open: crate::app::api_browser::ApiOpenSlot,
    /// Endpoints being read, for the status bar's spinner and its Cancel.
    pub(crate) api_reads: Vec<crate::app::api_browser::ApiRead>,
    /// Live-tab edits queued by the chat `edit_open_tab` tool, drained per frame.
    pub(crate) pending_tab_edits:
        std::sync::Arc<std::sync::Mutex<Vec<crate::mcp::tools::PendingTabEdit>>>,
    /// Sidebar cloud-storage browser: per-connection lazy listings + in-flight
    /// downloads + sign-in status, all driven by background workers. Hidden
    /// until toggled via **File -> Cloud/SFTP connections**.
    pub(crate) cloud_browser: super::cloud_browser::CloudBrowserState,
    pub(crate) db_browser: super::db_browser::DbBrowserState,
    /// Live DB connectors reused across sidebar listings, table opens and
    /// server queries (cleared on Settings apply).
    pub(crate) db_conn_cache: super::db_conn_cache::DbConnCache,
    /// In-flight "Run on server" SQL query, if any (one at a time).
    pub(crate) sql_server_job: Option<super::sql_panel::SqlServerJob>,
    /// In-flight analysis running as SQL on the server (one at a time).
    pub(crate) pushdown_job: Option<super::pushdown::PushdownJob>,
    /// Show rows behind this number asking a database who it counted.
    pub(crate) rows_behind_job: Option<super::rows_behind::RowsBehindJob>,
    /// The server refused an analysis; shown until closed or re-run locally.
    pub(crate) pushdown_error: Option<super::pushdown::PushdownError>,
    /// Every query run in any SQL editor, most recent first, each tagged with
    /// where it ran. Loaded once at start-up, written back on every run.
    pub(crate) sql_history: Vec<octa::sql::history::SqlHistoryEntry>,
    /// Column names of live-server tables, fetched on demand for the SQL
    /// editor's autocomplete. Keyed by `(conn_id, schema, table)`.
    pub(crate) server_columns: super::sql_panel::ServerColumns,
    /// The database read currently in flight, if any: opening a table from
    /// the sidebar, or fetching the next page of one already open. Exists so
    /// the status bar can show a spinner and a Cancel for it; both were
    /// silent before, and a warehouse table can take minutes.
    pub(crate) db_load_job: Option<DbLoadJob>,
}

/// A database read in flight, and the means to stop it.
pub(crate) struct DbLoadJob {
    /// What the status bar says next to the spinner.
    pub(crate) hint: String,
    /// Raised by the worker as it exits, whatever the outcome. The update
    /// loop retires the slot on seeing it. A worker owns only its own flag,
    /// so a second read that replaced the slot cannot be retired by the
    /// first one finishing late.
    pub(crate) finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The connector's thread-safe cancel closure, delivered by the worker
    /// once it holds the connection. `None` until then, and for Oracle
    /// always: killing a session there needs `ALTER SYSTEM`, so that
    /// connector offers no handle. Whether this is filled is exactly what
    /// decides if the status bar shows a Cancel, so the button is never
    /// present without something behind it.
    pub(crate) cancel: super::sql_panel::SharedCancel,
    /// Set by Cancel. The worker reads it so `with_conn`'s heal-a-dead-socket
    /// retry cannot quietly re-run a statement the user just stopped.
    pub(crate) cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl DbLoadJob {
    /// A fresh handle: nothing finished, no cancel closure yet, not cancelled.
    /// The owner keeps it on its own state and clones the three `Arc`s into
    /// its worker; the status bar finds it through `OctaApp::busy_db_job`.
    pub(crate) fn new(hint: String) -> Self {
        Self {
            hint,
            finished: Default::default(),
            cancel: Default::default(),
            cancelled: Default::default(),
        }
    }

    /// Whether there is a cancel to offer yet. False while the worker is
    /// still connecting, and always false on an engine with no cancel.
    pub(crate) fn can_cancel(&self) -> bool {
        self.cancel.lock().is_ok_and(|c| c.is_some())
    }

    /// Raise the Cancel flag and fire the connector's cancel, if it has one.
    /// Not once the worker has exited: the cached connection may be running
    /// someone else's statement by then.
    pub(crate) fn cancel_now(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if !self.finished.load(std::sync::atomic::Ordering::Acquire)
            && let Ok(c) = self.cancel.lock()
            && let Some(f) = c.as_ref()
        {
            f();
        }
    }
}

/// Snapshot of a read-only-toggle event used by the notice modal. Captures
/// the post-toggle state so the dialog text reads correctly even if the
/// user re-toggles before dismissing.
pub(crate) struct ReadOnlyNotice {
    pub(crate) is_active: bool,
    /// Holds the live "Don't show this again" checkbox state across frames.
    /// Initialized when the notice is queued; on OK we copy this value
    /// back to `AppSettings.show_readonly_notice`. Without this field the
    /// checkbox would flicker because the dialog body re-derives its
    /// initial value from settings every frame.
    pub(crate) suppress_future: bool,
}
