//! [`AppSettings`]: the serialised settings record, its defaults, its load
//! and save paths, and the owner-only permission helpers.
//!
//! Split out of `ui/settings/mod.rs`, which had grown to 2,150 lines holding
//! three unrelated things: the presentation enums, `AppSettings` itself, and
//! generic dialog chrome used by around seventy dialogs that have nothing to
//! do with settings. Code moved unchanged.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::shortcuts::Shortcuts;
use super::super::theme::{BodyFont, ThemeMode};
use super::*;
use crate::data::{BinaryDisplayMode, MapMode, MarkColor, SearchMode};

/// Persistent application settings.
///
/// `#[serde(default)]` on the struct fills every missing field from
/// [`AppSettings::default`] when loading a TOML written by an older or newer
/// release. Combined with the parse-failure backup in [`AppSettings::load`],
/// this means upgrading Octa never silently wipes the user's settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Base font size in points (applied to Body, Button, Monospace).
    pub font_size: f32,
    /// Percent one zoom step changes the size by (Ctrl+Plus / Minus, the
    /// View menu, the status bar's - and +), 1 to 25. Read it through
    /// [`Self::zoom_step`], which holds a hand-edited value to that range.
    pub zoom_step: u32,
    /// The zoom Octa was last left at, in percent. Read it through
    /// [`Self::zoom_percent`], which holds a hand-edited value to 25 to 500.
    pub zoom_percent: u32,
    /// Default theme when the application starts.
    pub default_theme: ThemeMode,
    /// Icon color variant.
    pub icon_variant: IconVariant,
    /// Default search mode for the filter bar.
    #[serde(default)]
    pub default_search_mode: SearchMode,
    /// Whether to show row numbers in the table view.
    #[serde(default = "default_true")]
    pub show_row_numbers: bool,
    /// When a filter is active, show a second row-number column counting the
    /// visible rows from 1 (alongside the original row numbers). Only appears
    /// while filtered; redundant otherwise.
    #[serde(default = "default_true")]
    pub show_sequential_row_numbers: bool,
    /// How "Filter to marked" treats marked *cells* (marked rows/columns always
    /// keep their row/column). Default `RowsOnly`.
    #[serde(default)]
    pub mark_filter_cell_mode: crate::data::mark_filter::MarkFilterCellMode,
    /// Whether to use alternating row background colors.
    #[serde(default = "default_true")]
    pub alternating_row_colors: bool,
    /// Whether negative numbers are displayed in red.
    pub negative_numbers_red: bool,
    /// Raise log verbosity to debug for the `octa` crate (live, no restart).
    #[serde(default)]
    pub debug_mode: bool,
    /// Whether `Int` / `Float` cells render with thousand separators
    /// (e.g. `1,234,567.89`) in the table view. Display-only - never alters
    /// saved / exported data. Default `true`.
    #[serde(default = "default_true")]
    pub thousands_separators_in_cells: bool,
    /// Grouping / decimal-mark convention for numeric cells: English
    /// (`1,234.56`) or European (`1.234,56`). The decimal mark follows this
    /// even when `thousands_separators_in_cells` is off. Default English.
    #[serde(default)]
    pub number_separator_style: crate::data::num_format::SeparatorStyle,
    /// What the relationship map's Export button writes. PDF by default; the
    /// picker beside the button changes it and the change sticks, so a user
    /// who always wants SVG (or the interactive HTML) sets it once.
    #[serde(default)]
    pub rel_map_export_format: crate::data::rel_map_export::RelMapExportFormat,
    /// The paying account of the last SEPA transfer file written (File >
    /// SEPA transfer file...), so the next one starts with it. Written only
    /// after a file was saved; the dialog is its only control.
    pub sepa_debtor: crate::data::sepa::Debtor,
    /// The pain.001 version of the last SEPA transfer file written.
    pub sepa_version: crate::data::sepa::Version,
    /// Default search behaviour: `Filter` hides non-matching rows (table only),
    /// `Highlight` keeps every row and highlights matches in place. The
    /// search-bar toggle overrides this per session. Text/tree views always
    /// highlight regardless.
    #[serde(default)]
    pub search_result_mode: crate::data::SearchResultMode,
    /// How many recent search queries to remember across sessions (the search
    /// box history dropdown). 0 disables the history. Default 20.
    #[serde(default = "default_search_history_limit")]
    pub search_history_limit: usize,
    /// Whether edited cells are highlighted with a background color.
    #[serde(default)]
    pub highlight_edits: bool,
    /// Whether to color columns differently in aligned raw CSV/TSV view.
    #[serde(default = "default_true")]
    pub color_aligned_columns: bool,
    /// Layout for Jupyter notebook output cells.
    #[serde(default)]
    pub notebook_output_layout: NotebookOutputLayout,
    /// Maximum number of recently opened files shown in the File menu.
    pub max_recent_files: usize,
    /// Periodically write modified file-backed tabs to disk. Off by default.
    #[serde(default)]
    pub auto_save_enabled: bool,
    /// Minutes between auto-saves when `auto_save_enabled`. Clamped to >= 1 on
    /// apply; default 5.
    #[serde(default = "default_auto_save_interval")]
    pub auto_save_interval_minutes: u32,
    /// Write a tab's recipe (`.ocp`) into `recipe_autosave_dir` after every
    /// recorded step. Off by default: recipes are saved by hand.
    #[serde(default)]
    pub recipe_autosave: bool,
    /// The folder auto-saved recipes go into. `None` means the default,
    /// `<config dir>/recipes` (see [`Self::recipe_dir`]).
    #[serde(default)]
    pub recipe_autosave_dir: Option<String>,
    /// What Ctrl+R and the tab menu's Refresh do (`app::refresh`). A tab
    /// with unsaved changes asks whatever this says.
    #[serde(default)]
    pub refresh_behaviour: RefreshBehaviour,
    /// Whether to allow line breaks in table cells (wraps long text). Off by
    /// default: every row is measured, and measured again after each sort,
    /// filter or edit, which freezes the window on a table of millions.
    #[serde(default)]
    pub cell_line_breaks: bool,
    /// Style cells that hold a web address as a hyperlink and open it on
    /// Ctrl+click. On by default.
    #[serde(default = "default_true")]
    pub clickable_links: bool,
    /// Whether a copy or cut of the table takes hidden columns along, as a
    /// spreadsheet does. Off, it holds only the columns on screen. Rows a
    /// filter or Hide rows took away never come along.
    #[serde(default = "default_true")]
    pub copy_hidden_columns: bool,
    /// How to display binary data columns (Binary, Hex, or Text).
    #[serde(default)]
    pub binary_display_mode: BinaryDisplayMode,
    /// Number of spaces inserted when pressing Tab in the text editor.
    #[serde(default = "default_tab_size")]
    pub tab_size: usize,
    /// Which click adds a caret in the text editors. Their keys are in
    /// `shortcuts` (the Text editors group).
    #[serde(default)]
    pub caret_click: CaretClick,
    /// Body / heading font choice (egui built-in proportional vs monospace).
    #[serde(default)]
    pub body_font: BodyFont,
    /// Optional path to a user-provided .ttf/.otf font. Overrides `body_font`
    /// for proportional text when set and readable.
    #[serde(default)]
    pub custom_font_path: String,
    /// Default color used by the `Mark` shortcut when the user has not picked
    /// a specific color via the toolbar / context menu.
    #[serde(default = "default_mark_color")]
    pub default_mark_color: MarkColor,
    /// Whether the SQL panel should be open by default when a tabular file is
    /// loaded.
    #[serde(default)]
    pub sql_panel_default_open: bool,
    /// The open SQL editor stays open, with its queries, when its tab closes
    /// or a file opens into its tab. Off: the editor belongs to its tab and
    /// goes with it, as it always used to.
    #[serde(default = "default_true")]
    pub sql_keep_open: bool,
    /// Where to dock the SQL panel (Bottom or Right of the table view).
    #[serde(default)]
    pub sql_panel_position: SqlPanelPosition,
    /// Default LIMIT used in the placeholder query for new tabs.
    #[serde(default = "default_sql_row_limit")]
    pub sql_default_row_limit: usize,
    /// Rows a SQL result fetches at a time. The result is materialised inside
    /// DuckDB and paged out of it as the user scrolls, so this is display
    /// cost, not a ceiling on the answer: the row counter and Export both
    /// cover the whole result regardless. `0` loads every row at once.
    #[serde(default = "default_sql_result_page_rows")]
    pub sql_result_page_rows: usize,
    /// Make every other open tab queryable in the SQL panel under its own
    /// name, so joining two open files needs no manual attach step.
    ///
    /// Tabs backed by a live database connection are deliberately excluded:
    /// their sibling tables are already reachable by their real names when the
    /// query runs on the server, and copying a server table into DuckDB to
    /// join it with another table on the *same* server would be slower and
    /// less correct than letting the server do the join.
    #[serde(default = "default_true")]
    pub sql_auto_register_open_tabs: bool,
    /// Ceiling for that. Registering copies a tab's rows into DuckDB, so a
    /// multi-million-row tab would freeze the panel on open; above this it is
    /// listed with a Register button instead of being copied automatically.
    #[serde(default = "default_sql_auto_register_max_rows")]
    pub sql_auto_register_max_rows: usize,
    /// SQL compares the dates and times of two zones by the moment instead of
    /// by the clocks shown (`crate::sql::by_moment`). Off by default: every
    /// column then reads in SQL as it does in its table.
    #[serde(default)]
    pub sql_by_moment: bool,
    /// Joins do that (`crate::data::join::set_by_moment`). On by default.
    #[serde(default = "default_true")]
    pub join_by_moment: bool,
    /// One-time note in the SQL panel naming the open tabs it registered.
    /// Dismissing it sets this to false; it explains a behaviour the user did
    /// not ask for, so it has to be visible at least once.
    #[serde(default = "default_true")]
    pub show_sql_auto_register_notice: bool,
    /// Whether the SQL editor offers keyword + column-name autocomplete.
    #[serde(default = "default_true")]
    pub sql_autocomplete: bool,
    /// Whether the SQL editor marks problems (two commas, a bracket never
    /// closed) once the text rests: DuckDB's parser for a local run, the
    /// dialect-free checks for a server. `octa::sql::problems`.
    #[serde(default = "default_true")]
    pub sql_mark_problems: bool,
    /// Which font face the SQL editor (and its line-number gutter) uses.
    /// Independent of the UI font so users can keep the rest of Octa on a
    /// proportional face while reading SQL in monospace.
    #[serde(default)]
    pub sql_editor_font: SqlEditorFont,
    /// Briefly highlight the cells a SQL mutation (INSERT/UPDATE/DELETE)
    /// changed, so the effect of a query is visible. Default on.
    #[serde(default = "default_true")]
    pub sql_row_diff_highlight_enabled: bool,
    /// How long (seconds) the post-mutation row-diff highlight stays before
    /// fading. Default 4.
    #[serde(default = "default_sql_row_diff_secs")]
    pub sql_row_diff_highlight_secs: u32,
    /// Where to dock the directory tree sidebar when a folder is open.
    #[serde(default)]
    pub directory_tree_position: DirectoryTreePosition,
    /// Whether to show a confirmation warning before toggling "Align Columns"
    /// off in the raw CSV/TSV view, which reloads the file and discards edits.
    #[serde(default = "default_true")]
    pub warn_raw_align_reload: bool,
    /// Whether to show a one-shot banner when date inference promotes a string
    /// column to typed `Date`/`DateTime` AND the canonical ISO display format
    /// differs from the source format on disk (e.g. stored as `02.05.2026` but
    /// displayed as `2026-05-02`). The banner explains the change and offers
    /// a Dismiss button. Disable here to silence it globally.
    #[serde(default = "default_true")]
    pub warn_on_date_format_change: bool,
    /// Whether opening a file checks its text columns for dates and promotes
    /// a column holding only dates to `Date`/`DateTime`. Off by default: the
    /// check reads every value of every text column on the UI thread, about
    /// a minute at 5M rows, and the window does not respond meanwhile.
    #[serde(default)]
    pub detect_dates_on_load: bool,
    /// Whether opening a text file types its clock-time and duration
    /// columns. On by default, like timestamps.
    #[serde(default = "default_true")]
    pub detect_times_on_open: bool,
    /// How durations are shown and written to text files.
    #[serde(default)]
    pub duration_style: crate::data::times::DurationStyle,
    /// User-customizable keyboard shortcut bindings.
    #[serde(default)]
    pub shortcuts: Shortcuts,
    /// Initial window size. Only has a visible effect when
    /// [`AppSettings::start_maximized`] is off; otherwise it is the
    /// restore-from-maximize size.
    #[serde(default)]
    pub window_size: WindowSize,
    /// Whether to launch the window maximized. When off, the window
    /// comes up at [`AppSettings::window_size`] instead.
    #[serde(default = "default_true")]
    pub start_maximized: bool,
    /// Ask GitHub for the latest release once per launch. Default `true`.
    /// The check is a single background request and never installs anything
    /// by itself; a newer version is announced in the status bar, and the
    /// install is always the user's click in the update dialog.
    #[serde(default = "default_true")]
    pub check_updates_on_start: bool,
    /// A second start with files hands them to the Octa already running
    /// (`crate::single_instance`) instead of opening another window. A start
    /// without files always opens its own. Default `true`.
    #[serde(default = "default_true")]
    pub open_in_running_instance: bool,
    /// A desktop notification when a long task finishes while Octa is not the
    /// window in front (`crate::notify`). Default **on**.
    pub notify_on_finish: bool,
    /// How long a task must have run to be worth a notification. Whole
    /// seconds, at least 1. Default 5.
    #[serde(default = "default_notify_after_secs")]
    pub notify_after_secs: u32,
    /// Notify also while Octa is the window in front. Default off.
    pub notify_when_focused: bool,
    /// Show the notes of the version the user is *running* once, in a window
    /// they can dismiss for good. Default `true`. The notes are baked into
    /// the binary, so this is independent of
    /// [`AppSettings::check_updates_on_start`] and of any network access:
    /// neither setting reads the other.
    #[serde(default = "default_true")]
    pub show_release_notes: bool,
    /// Version whose notes were last shown. Keeps the window to once per
    /// release rather than once per launch.
    #[serde(default)]
    pub last_release_notes_version: String,
    /// Whether to pop a confirmation modal each time read-only mode is
    /// toggled (via shortcut or menu). Setting to `false` silences the
    /// notice; the read-only state still flips, you just don't see the
    /// pop-up. Default `true`.
    #[serde(default = "default_true")]
    pub show_readonly_notice: bool,
    /// When `true`, Octa requests an undecorated viewport at startup and
    /// renders its own slim title bar (logo + title + min/max/close buttons),
    /// with drag-to-move and edge/corner resize handles. Default `true` - the
    /// in-toolbar controls free the vertical space a system title bar would
    /// take and look consistent across platforms; opt out for native window
    /// decorations.
    #[serde(default = "default_true")]
    pub use_custom_title_bar: bool,
    /// Hard cap (in bytes) for files where the raw editor still applies
    /// syntect syntax highlighting. Past this threshold the editor falls
    /// back to plain monospace because per-frame tokenisation gets laggy.
    /// Default 1 MB. Set to 0 to disable highlighting entirely; set very
    /// high to opt out of the guard.
    #[serde(default = "default_syntax_highlight_max_bytes")]
    pub syntax_highlight_max_bytes: usize,
    /// Files at least this big open in large-file mode, which keeps the rows
    /// on disk and pages them in instead of loading them into memory.
    /// Default 2 GB.
    #[serde(default = "default_large_file_min_bytes")]
    pub large_file_min_bytes: usize,
    /// Explain what large-file mode can and cannot do, and ask, before opening
    /// such a file. Default on.
    #[serde(default = "default_true")]
    pub show_large_file_notice: bool,
    /// Maximum number of rows loaded into the active `DataTable` on first
    /// open for streaming formats (Parquet, CSV, TSV). Additional rows
    /// load in the background as the user scrolls toward the bottom.
    /// Default 2,000,000. Setting this very high improves first-paint
    /// completeness but uses more memory; setting it lower makes the
    /// initial open faster but means the background loader has to do
    /// more work as you scroll. Ignored when
    /// [`initial_load_rows_unlimited`](Self::initial_load_rows_unlimited)
    /// is `true`.
    #[serde(default = "default_initial_load_rows")]
    pub initial_load_rows: usize,
    /// When `true`, disables the initial-load cap entirely - every row in
    /// the file is loaded up front. Trumps [`initial_load_rows`](Self::initial_load_rows).
    /// Default `false`. Power users on machines with plenty of RAM can flip
    /// this on so a single huge parquet/CSV opens in one shot.
    #[serde(default)]
    pub initial_load_rows_unlimited: bool,
    /// How many values the date-layout vote reads when **Change type**
    /// converts a text column to Date or Date and time. Default 10,000.
    ///
    /// The vote costs seven date parses per sampled value, in one go on the
    /// UI thread, so raising this trades responsiveness for accuracy on
    /// unrepresentatively-ordered columns. It never changes a reported count:
    /// every loaded row is classified under whichever layout wins. See
    /// `octa::data::retype::LAYOUT_SAMPLE` for the full reasoning. Ignored
    /// when [`retype_layout_sample_unlimited`](Self::retype_layout_sample_unlimited)
    /// is `true`.
    #[serde(default = "default_retype_layout_sample")]
    pub retype_layout_sample: usize,
    /// When `true`, the date-layout vote reads every value in the column
    /// instead of a sample. Trumps
    /// [`retype_layout_sample`](Self::retype_layout_sample). Default `false`:
    /// on a multi-million-row column this freezes the window for seconds on a
    /// single click.
    #[serde(default)]
    pub retype_layout_sample_unlimited: bool,
    /// Files listed per folder by Compare folders (GUI, `--compare-folders`,
    /// `compare_folders`). Past it the comparison says it is incomplete.
    /// Default 100,000. Overridden by
    /// [`folder_compare_max_files_unlimited`](Self::folder_compare_max_files_unlimited).
    #[serde(default = "default_folder_compare_max_files")]
    pub folder_compare_max_files: usize,
    /// When `true`, Compare folders lists every file. Default `false`.
    #[serde(default)]
    pub folder_compare_max_files_unlimited: bool,
    /// Entries of one object or list the Graph view shows before its `+N`
    /// row. Default 50. Overridden by
    /// [`json_graph_items_unlimited`](Self::json_graph_items_unlimited).
    #[serde(default = "default_json_graph_items")]
    pub json_graph_items: usize,
    /// When `true`, a box of the Graph view shows every entry. Default `false`.
    #[serde(default)]
    pub json_graph_items_unlimited: bool,
    /// Rows of each table and file the Personal data map reads (GUI,
    /// `--pii-map`, `personal_data_map`). Default 1,000. Overridden by
    /// [`pii_map_sample_rows_unlimited`](Self::pii_map_sample_rows_unlimited).
    #[serde(default = "default_pii_map_sample_rows")]
    pub pii_map_sample_rows: usize,
    /// When `true`, the map reads every row. Default `false`.
    #[serde(default)]
    pub pii_map_sample_rows_unlimited: bool,
    /// Rows fetched per request when reading a table from a **live database**
    /// connection. Default 100,000.
    ///
    /// Deliberately its own knob rather than
    /// [`initial_load_rows`](Self::initial_load_rows): that cap sizes a local
    /// streaming reader, where two million rows is a few seconds of disk. The
    /// same number sent to a warehouse is megabytes of JSON over HTTP, and
    /// Databricks refuses a result over 25 MiB outright. The sidebar loads one
    /// page, then the background loader fetches the next as you scroll, the
    /// same way a large Parquet does. Lower it if opening a table feels slow.
    #[serde(default = "default_db_page_rows")]
    pub db_page_rows: usize,
    /// Maximum file size (in bytes) for which Octa reads the full file text
    /// into the Raw view editor. Also gates the parse-error raw fallback and
    /// the Compare view's raw right side. Past this ceiling raw text is
    /// skipped to protect memory. Default 50 MB. Overridden by
    /// [`raw_view_max_bytes_unlimited`](Self::raw_view_max_bytes_unlimited).
    #[serde(default = "default_raw_view_max_bytes")]
    pub raw_view_max_bytes: usize,
    /// When `true`, removes the raw-view size ceiling entirely - any file is
    /// read into the raw editor regardless of size. Trumps
    /// [`raw_view_max_bytes`](Self::raw_view_max_bytes). Default `false`.
    #[serde(default)]
    pub raw_view_max_bytes_unlimited: bool,
    /// Decompressed-size cap (in bytes) for transparently opened `.gz` /
    /// `.zst` files. A tiny compressed file can inflate to terabytes
    /// (a "decompression bomb"); past this cap the open is refused with a
    /// clear error. Default 4 GB. Overridden by
    /// [`max_decompressed_unlimited`](Self::max_decompressed_unlimited).
    #[serde(default = "default_max_decompressed_bytes")]
    pub max_decompressed_bytes: u64,
    /// When `true`, removes the decompression cap entirely. Trumps
    /// [`max_decompressed_bytes`](Self::max_decompressed_bytes). Default `false`.
    #[serde(default)]
    pub max_decompressed_unlimited: bool,
    /// How many files a cloud folder-union downloads before it stops. Every
    /// file is fetched to a temp and then read fully into memory by the Union
    /// dialog, so an unbounded folder (a data lake with tens of thousands of
    /// parts) would OOM. Past this the union runs on the first N files and the
    /// status bar reports the rest as skipped. Default 500. Overridden by
    /// [`folder_union_max_files_unlimited`](Self::folder_union_max_files_unlimited).
    #[serde(default = "default_folder_union_max_files")]
    pub folder_union_max_files: usize,
    /// When `true`, removes the folder-union file cap entirely. Trumps
    /// [`folder_union_max_files`](Self::folder_union_max_files). Default `false`.
    #[serde(default)]
    pub folder_union_max_files_unlimited: bool,
    /// How many cloud objects a union downloads at the same time. Default 8.
    ///
    /// Fetching from an object store is mostly waiting for the round trip
    /// rather than moving bytes, so downloading one after another leaves the
    /// link idle between requests; running several at once hides that. Eight
    /// is about what a browser allows per host: enough to hide the latency,
    /// low enough not to trip the rate limiting S3, Azure and GCS apply to a
    /// burst from one client.
    ///
    /// Clamped to at least 1 where it is used, so a corrupt `0` in
    /// `settings.toml` cannot leave a union with no workers and no progress.
    /// There is deliberately no upper clamp, but a large value spawns that
    /// many OS threads and is the quickest way to earn an HTTP 429.
    #[serde(default = "default_cloud_download_concurrency")]
    pub cloud_download_concurrency: usize,
    /// A cloud copy or move over this many GB shows a summary and waits for a
    /// yes. 0 = every time.
    #[serde(default = "default_ask_copy_gb")]
    pub ask_copy_gb: usize,
    /// The same for a database table copy, in rows.
    #[serde(default = "default_ask_copy_rows")]
    pub ask_copy_rows: usize,
    /// Master gate for modifying existing data. Default **true** (protected).
    /// While true: the assistant cannot write to existing files, the chat
    /// live-edit tool refuses, and schema-changing DuckDB/SQLite/GeoPackage
    /// saves are refused. While false, all three are permitted. Distinct from
    /// the F8 session read-only mode (which blocks every in-memory edit).
    #[serde(default = "default_true")]
    pub write_protection: bool,
    /// Ask before opening a web address that redirected somewhere else.
    /// Default **true**. A link can bounce you to a different address than
    /// the one you typed, and the file you get is the one at the end of that
    /// chain, so the confirmation is the only place the change is visible.
    #[serde(default = "default_true")]
    pub confirm_url_redirects: bool,
    /// Ask for confirmation before writing a database tab's edits back to the
    /// server, listing what would change. Default **true**. Turning it off
    /// makes Save apply the diff straight away, which is what a user who
    /// writes back constantly will want and what a user editing production
    /// will not; the write is still one transaction either way.
    #[serde(default = "default_true")]
    pub confirm_db_write_back: bool,
    /// Ask before a saved SQL snippet is deleted.
    pub confirm_snippet_delete: bool,
    /// Ask before a query uses two or more libraries that read from one
    /// source (user, 2026-11-27). Default **true**.
    #[serde(default = "default_true")]
    pub confirm_same_source_libraries: bool,
    /// Run Summary, Value frequency, the quality report and Correlation as
    /// SQL on the database when a database tab holds only part of its table.
    /// Off: they run on the loaded rows, with a note saying so.
    #[serde(default = "default_true")]
    pub db_pushdown: bool,
    /// Shortest interval Auto-refresh accepts on a database or API tab, in
    /// seconds.
    #[serde(default = "default_auto_refresh_min_secs")]
    pub auto_refresh_min_secs: u64,
    /// Shortest interval on BigQuery, Athena and Snowflake, where every read
    /// is billed.
    #[serde(default = "default_auto_refresh_min_billed_secs")]
    pub auto_refresh_min_billed_secs: u64,
    /// Copy an existing file to `<name>.<ext>.bak-YYYYMMDD-HHMMSS` before any
    /// in-place modification (every format). Default **true**.
    #[serde(default = "default_true")]
    pub backup_before_modify: bool,
    /// User-extensible list of file extensions (no leading dot, lowercase)
    /// that Octa should treat as plain text. Files with these extensions
    /// are routed through `TextReader` regardless of any other reader that
    /// would normally claim them. Useful for unusual config or log
    /// extensions Octa doesn't ship native support for.
    #[serde(default)]
    pub text_mode_extensions: Vec<String>,
    /// Absolute paths of pinned tabs. Restored on next launch through the
    /// regular `load_file` path. Files that no longer exist on disk are
    /// silently dropped from this list. Unsaved changes in a pinned tab are
    /// **not** auto-saved at close - the standard unsaved-changes dialog
    /// still runs.
    #[serde(default)]
    pub pinned_tabs: Vec<String>,
    /// Default row cap applied by the MCP server (`octa --mcp`) when a tool
    /// call omits its `limit` parameter. `None` means "return every row";
    /// `Some(n)` caps the response and sets `truncated: true` in the JSON.
    /// Defaults to `Some(1000)`. Read once at server startup - changing this
    /// while a server is running needs an `octa --mcp` restart.
    ///
    /// Persisted as a plain integer with **`0` meaning unlimited**, matching
    /// what a per-call `limit: 0` already means. A bare `Option` would write
    /// nothing at all for `None`, and the absent key then re-reads as the
    /// `Some(1000)` default - so ticking Unlimited did not survive a restart.
    #[serde(default = "default_mcp_row_limit", with = "zero_is_unlimited")]
    pub mcp_default_row_limit: Option<usize>,
    /// Per-cell byte cap applied by the MCP server. Cells whose textual
    /// form exceeds this are replaced with a `[truncated: ...]` marker and
    /// the tool response flags `cell_truncated: true`. `0` means no cap.
    /// Default 65,536 bytes (64 KiB).
    #[serde(default = "default_mcp_cell_bytes")]
    pub mcp_default_cell_bytes: usize,
    /// Default rendering mode for the Map view when opening a GeoJSON file.
    /// `Tiles` shows a slippy-map background; `GeometryOnly` skips the
    /// network fetch and paints just the geometry on a blank canvas.
    /// Toggleable per tab via the Map toolbar.
    #[serde(default)]
    pub map_default_mode: MapMode,
    /// When the map mode is `Tiles` and tile fetching fails (offline / DNS
    /// block / server error), automatically fall back to geometry-only
    /// rendering instead of leaving the user staring at a grey grid.
    /// Default `true`.
    #[serde(default = "default_true")]
    pub map_fallback_to_geometry: bool,
    /// Tile URL template, `{z}/{x}/{y}` for zoom + tile coordinates. The
    /// default points at the OSM tile server - please honour the
    /// [OSM Tile Usage Policy](https://operations.osmfoundation.org/policies/tiles/)
    /// in production deployments (point at a self-hosted or commercial
    /// provider, or get an API key).
    #[serde(default = "default_map_tile_url")]
    pub map_tile_url_template: String,
    /// Per-file size cap (megabytes) for the directory scope of the
    /// multi-search panel. Files over this size are skipped silently
    /// during the scan. Default 50 MB. Overridden by
    /// [`grep_max_file_size_unlimited`](Self::grep_max_file_size_unlimited).
    #[serde(default = "default_grep_max_file_size_mb")]
    pub grep_max_file_size_mb: u32,
    /// When `true`, removes the multi-search per-file size cap entirely.
    /// Trumps [`grep_max_file_size_mb`](Self::grep_max_file_size_mb).
    /// Default `false`.
    #[serde(default)]
    pub grep_max_file_size_unlimited: bool,
    /// Maximum number of input rows the Chart tab will plot before
    /// evenly-spaced downsampling kicks in. Histogram, Line, and Scatter
    /// all honour this; Bar always aggregates the full input and is
    /// bounded by `chart_max_categories` instead. Default 25,000.
    /// `0` disables sampling - at your own risk for very large tables.
    #[serde(default = "default_chart_max_points")]
    pub chart_max_points: usize,

    /// How long a status message stays on screen, in seconds. Default 10.
    ///
    /// One value for every message. Confirmations and failures used to differ
    /// (10s vs 60s) so an error could be read and copied; that is now handled
    /// by pausing the countdown while the pointer is over the message, which
    /// gives an error as long as it is being read without making every other
    /// message linger.
    ///
    /// Deliberately cannot be disabled. Read it through
    /// [`AppSettings::status_message_duration`], never directly: that applies
    /// the `MIN_STATUS_MESSAGE_SECS` floor, so a `0` hand-written into
    /// `settings.toml` cannot pin a message on screen forever.
    #[serde(default = "default_status_message_secs")]
    pub status_message_secs: u64,
    /// Maximum distinct X categories a Bar chart will accept. Above this
    /// the chart refuses to draw rather than rendering a wall of
    /// unreadable bars - the user should filter or group before charting.
    /// Default 200.
    #[serde(default = "default_chart_max_categories")]
    pub chart_max_categories: usize,
    /// How many sheets of a multi-sheet Excel workbook to open automatically
    /// (each in its own tab) without prompting. If a workbook has more sheets
    /// than this, Octa shows a sheet picker so the user chooses which to open
    /// (they may pick more than this number, or all of them). Default 5.
    #[serde(default = "default_excel_max_auto_sheets")]
    pub excel_max_auto_sheets: usize,
    /// How many tables of a Word or Writer document open straight away, each
    /// in its own tab. With more, a picker asks which. Default 5. Web pages
    /// use the Excel limit.
    #[serde(default = "default_doc_max_auto_tables")]
    pub doc_max_auto_tables: usize,
    /// Whether to strip leading/trailing whitespace from string cells when a
    /// file is loaded. Interior whitespace is untouched. Default `false` -
    /// loads leave cell values exactly as stored unless the user opts in.
    #[serde(default)]
    pub trim_whitespace_on_load: bool,

    /// Default writer knobs (Parquet compression / row groups, CSV quoting and
    /// line endings). Applied by Save As, Convert and batch convert unless the
    /// dialog overrides them for one operation. The defaults reproduce what
    /// Octa wrote before these existed.
    #[serde(default)]
    pub write_options: crate::formats::write_options::WriteOptions,
    /// Save As while a search or filter hides rows: ask whether to write only
    /// the rows on screen or all of them. Off: `save_as_filtered_rows` answers.
    #[serde(default = "default_true")]
    pub save_as_ask_rows: bool,
    /// The answer to that question when it is not asked, and the answer the
    /// question starts at. Default: all rows.
    #[serde(default)]
    pub save_as_filtered_rows: bool,
    /// Save As: ask whether to open the new file afterwards. Off:
    /// `save_as_open_new_file` answers.
    #[serde(default = "default_true")]
    pub save_as_ask_open: bool,
    /// Open the new file after a Save As (the tab moves to it; for a filtered
    /// save a new tab opens it). Also the question's starting answer.
    #[serde(default = "default_true")]
    pub save_as_open_new_file: bool,
    /// Keep the version a save replaces, so File -> Earlier versions can
    /// open, compare or restore it. Off by default.
    #[serde(default)]
    pub keep_versions: bool,
    /// Where the kept versions go (see [`Self::version_store`]).
    #[serde(default)]
    pub versions_place: VersionsPlace,
    /// The folder for [`VersionsPlace::Folder`]. `None` until one is chosen;
    /// Octa's own folder is used meanwhile.
    #[serde(default)]
    pub versions_dir: Option<String>,
    /// At most this many kept versions per file; the oldest go first.
    #[serde(default = "default_versions_per_file")]
    pub versions_per_file: u32,
    /// No per-file limit (`versions_per_file` is kept for when it comes back).
    #[serde(default)]
    pub versions_per_file_unlimited: bool,
    /// At most this many megabytes for all kept versions together.
    #[serde(default = "default_versions_total_mb")]
    pub versions_total_mb: u64,
    /// No size limit.
    #[serde(default)]
    pub versions_total_unlimited: bool,
    /// Whether to normalise column headers to lower snake_case identifiers when
    /// a file is loaded (trim, lowercase, non-alphanumeric runs -> `_`,
    /// de-collide repeats with `_2`). Default `false` - headers load verbatim
    /// unless the user opts in. See `octa::data::trim::clean_headers`.
    #[serde(default)]
    pub clean_headers_on_load: bool,
    /// Whether to show a dismissible banner listing the columns that had
    /// whitespace trimmed on load. Default `true`. Independent of
    /// [`trim_whitespace_on_load`] - trimming can run silently if this is off.
    #[serde(default = "default_true")]
    pub warn_on_whitespace_trim: bool,
    /// How many table rows the multi-table picker dialog (SQLite / DuckDB /
    /// other multi-table sources) should fit vertically by default. The
    /// dialog stays user-resizable - this only controls the initial height
    /// so the picker doesn't dominate the screen when a database has a
    /// handful of tables. Default 10.
    #[serde(default = "default_table_picker_visible_rows")]
    pub table_picker_visible_rows: usize,
    /// UI language code (e.g. "en", "de", "fr"). Drives `octa::i18n`. Unknown
    /// or unsupported codes fall back to English at apply time. Default "en".
    #[serde(
        default = "default_language",
        deserialize_with = "deserialize_language"
    )]
    pub language: String,
    /// When a delimited text file (CSV / TSV) reads but looks malformed
    /// (control characters, a delimiter that disagrees with the
    /// extension, or wildly ragged rows), offer an
    /// interactive repair prompt instead of failing or loading garbage. Off by
    /// default so normal loads are never interrupted; opt in under
    /// Settings -> Performance. The repair itself (delimiter re-detection,
    /// BOM/control stripping, keeping ragged fields) is only applied if the user
    /// confirms it in the prompt.
    #[serde(default)]
    pub offer_repair_on_malformed: bool,
    /// Named chat model profiles: as many provider+model+params combinations as
    /// the user wants, each with its own name. This is what the assistant panel
    /// actually picks from. Empty only on legacy settings;
    /// [`chat_profiles::ensure_profiles`] seeds one from the `chat_provider` /
    /// `chat_models` / `chat_temperature` fields below on first load.
    #[serde(default)]
    pub chat_profiles: Vec<chat_profiles::ChatModelProfile>,
    /// [`ChatModelProfile::id`] of the profile the assistant is using.
    #[serde(default)]
    pub chat_active_profile: String,
    /// Legacy: the single selected chat provider. Superseded by
    /// `chat_profiles`, kept as the migration source and as the fallback that
    /// `seed_profile_from_legacy` reads.
    #[serde(default)]
    pub chat_provider: ChatProviderKind,
    /// Last-used model name per provider, keyed by [`ChatProviderKind::id`].
    /// Lets the panel restore each provider's model in one click.
    #[serde(default)]
    pub chat_models: std::collections::BTreeMap<String, String>,
    /// Base URL for the OpenAI-compatible provider (OpenRouter / Groq /
    /// LM Studio / a custom gateway). Ignored by the other providers.
    /// Example: `https://openrouter.ai/api/v1`.
    #[serde(default)]
    pub chat_base_url: String,
    /// Root URL of the local Ollama server (no `/v1` suffix). Octa appends
    /// `/v1/chat/completions` for chat and `/api/tags` for the model list.
    #[serde(default = "default_chat_ollama_url")]
    pub chat_ollama_url: String,
    /// Where to dock the chat panel. Default Right.
    #[serde(default)]
    pub chat_panel_position: PanelPosition,
    /// Where the column navigator panel docks. Defaults to the left, opposite
    /// the chat panel, so both can be open at once.
    #[serde(default = "default_column_navigator_position")]
    pub column_navigator_position: PanelPosition,
    /// Where the edit audit trail docks. Defaults to the bottom: it is a wide,
    /// short list and it must not fight the navigator for horizontal space.
    #[serde(default = "default_edit_audit_position")]
    pub edit_audit_position: PanelPosition,
    /// Where the cloud connections browser docks. Left by default, beside the
    /// folder browser, whose own position is `directory_tree_position`.
    #[serde(default = "default_connections_position")]
    pub cloud_sidebar_position: PanelPosition,
    /// Where the database connections browser docks. Left by default.
    #[serde(default = "default_connections_position")]
    pub db_sidebar_position: PanelPosition,
    /// Sampling temperature passed to the provider. Default 0.7.
    #[serde(default = "default_chat_temperature")]
    pub chat_temperature: f32,
    /// Maximum agentic tool-use iterations per turn before the loop stops.
    /// Guards against runaway tool loops. Default 3.
    #[serde(default = "default_chat_max_tool_iterations")]
    pub chat_max_tool_iterations: usize,
    /// Maximum response tokens requested from the provider per turn.
    /// Default 16384. Ignored when `chat_max_tokens_unlimited` is set.
    #[serde(default = "default_chat_max_tokens")]
    pub chat_max_tokens: usize,
    /// When `true`, no response-token cap is sent (providers use their own
    /// default; Anthropic, which requires the field, substitutes a high value).
    #[serde(default)]
    pub chat_max_tokens_unlimited: bool,
    /// How many rows a tool result (e.g. a `run_sql` SELECT) puts into the
    /// assistant's context. The result is capped to this many rows so a big
    /// query can't flood the conversation; when it bites, the tool tells the
    /// model to offer writing the full result to a file/tab. Default 200.
    /// Ignored when `chat_result_row_limit_unlimited` is set.
    #[serde(default = "default_chat_result_row_limit")]
    pub chat_result_row_limit: usize,
    /// Keep a per-connection list of the queries actually run, with their
    /// timing and row count. On by default: the value of a history is that it
    /// is already there when you want it.
    #[serde(default = "default_true")]
    pub sql_history_enabled: bool,
    /// How many queries to keep per connection. 0 = unlimited, the same
    /// convention `chat_result_row_limit` uses.
    #[serde(default = "default_sql_history_limit")]
    pub sql_history_limit: usize,
    /// A query picked from the SQL panel's History menu or Snippets window
    /// replaces the editor text. Off (default): it is added below what is
    /// there, marked, so Run runs just that query.
    #[serde(default)]
    pub sql_pick_replaces_editor: bool,
    /// Style for the SQL panel's **Format** button: keyword case, indent,
    /// comma placement and line breaking.
    #[serde(default)]
    pub sql_format: crate::sql::format::SqlFormatOptions,
    /// Reopen the files that were open when Octa last closed. Off by default.
    #[serde(default)]
    pub restore_session: bool,
    /// Also reopen cloud objects. Separate because each one is downloaded
    /// again at start-up, which takes time and can cost money.
    #[serde(default)]
    pub restore_session_cloud: bool,
    /// Also reopen database tables and API endpoints. Separate because each
    /// one queries its server at start-up.
    #[serde(default)]
    pub restore_session_connections: bool,
    /// Keep the tables libraries fetched, in the cache folder, after Octa
    /// closes, so a later session reuses what has not changed. Its own
    /// switch under SQL > Libraries since 2026-11-29 (user), no longer tied
    /// to Reopen last session; off because it leaves server data on disk.
    #[serde(default, alias = "restore_session_libraries")]
    pub keep_library_tables: bool,
    /// Saved libraries: names for databases, schemas, tables, folders, files
    /// and cloud objects that every SQL editor can query.
    #[serde(default)]
    pub libraries: Vec<crate::sql::library::Library>,
    /// Minutes a fetched library table is reused when its source cannot tell
    /// whether it changed. 0 fetches it again for every query.
    #[serde(default)]
    pub library_reuse_minutes: u32,
    /// At most this many bytes of fetched library tables in the cache folder.
    #[serde(default = "default_library_cache_max_bytes")]
    pub library_cache_max_bytes: u64,
    /// No size limit for the cache folder.
    #[serde(default)]
    pub library_cache_unlimited: bool,
    /// How many objects a cloud folder whose library reads subfolders lists
    /// before it stops with a message. NOAA's public bucket holds millions,
    /// and an unbounded walk kept Test connection busy for many minutes.
    #[serde(default = "default_library_list_max_objects")]
    pub library_list_max_objects: usize,
    /// No limit to [`library_list_max_objects`](Self::library_list_max_objects).
    #[serde(default)]
    pub library_list_unlimited: bool,
    /// Parquet of a cloud library from this many MB on is read in the bucket
    /// when a query needs only a part of it, instead of downloaded whole.
    #[serde(default = "default_library_direct_from_mb")]
    pub library_direct_from_mb: u32,
    /// Where fetched library tables go; `None` is `<config dir>/cache/library`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_cache_dir: Option<PathBuf>,
    /// Mark spaces, tabs and invisible characters inside table cells.
    #[serde(default)]
    pub show_invisible_chars: bool,
    /// How value shapes are written: `Aa Aa` (Words, default) or letter by
    /// letter (Exact). Set by the Words / Exact switch under Shapes in the
    /// column funnel and the column filter window; the Quality Report follows.
    #[serde(default)]
    pub shape_detail: crate::data::shapes::ShapeDetail,
    /// Sort text naturally (`file2` before `file10`) instead of letter by
    /// letter. Off by default: the order stays what it always was.
    #[serde(default)]
    pub natural_sort: bool,
    /// When `true`, tool results are not row-capped (the numeric limit above is
    /// ignored). Mirrors `chat_max_tokens_unlimited`.
    #[serde(default)]
    pub chat_result_row_limit_unlimited: bool,
    /// Directory the chat assistant writes exported files into (new CSVs,
    /// charts, ...) when the model gives a bare filename. The agent can only
    /// write here or to an absolute path the user explicitly requests.
    #[serde(default = "default_chat_export_dir")]
    pub chat_export_dir: String,
    /// Assistant tools the user switched off, by wire name. Stored as the
    /// *disabled* set on purpose: a tool added by a later release is then on
    /// by default rather than silently absent from an existing install.
    ///
    /// A disabled tool is gone from every angle - it is not sent, not named in
    /// the `enable_tools` menu, and refused if the model calls it anyway. See
    /// `app::chat::tool_groups`.
    #[serde(default)]
    pub chat_disabled_tools: Vec<String>,
    /// Connections the Assistant may use without asking first, as
    /// [`ConsentKind::key`] gives them: the connection forms' "Ask before the
    /// Assistant uses this connection" box, unticked. Empty asks about every
    /// connection, which is what a settings file from before reads as.
    #[serde(default)]
    pub assistant_without_asking: Vec<String>,
    /// Render assistant replies as Markdown (headings, lists, tables, code
    /// blocks, links) rather than as the raw source. Default on: the model is
    /// told to answer in Markdown and the transcript export already is
    /// Markdown, so showing the source was the odd one out. Off gives the
    /// literal text back.
    #[serde(default = "default_true")]
    pub chat_render_markdown: bool,
    /// The Ask boxes send a few example values of each column along with its
    /// name and type. Off by default: values are data.
    #[serde(default)]
    pub ask_sample_values: bool,
    /// How many questions each Ask box remembers across sessions. 0 keeps
    /// none and empties what was kept.
    #[serde(default = "default_ask_history_limit")]
    pub ask_history_limit: usize,
    /// Record every assistant tool call to `<config_dir>/assistant/chat_audit/`. Off by
    /// default. See `src/app/chat/audit.rs`.
    #[serde(default)]
    pub chat_audit_log_enabled: bool,
    /// Exports of a chat also carry the debug box's steps. Off by default.
    #[serde(default)]
    pub chat_export_trace: bool,
    /// Writing mode puts the assistant's new text into the editor at once
    /// instead of showing it beside the current text first. Off by default.
    #[serde(default)]
    pub chat_writing_apply_directly: bool,
    /// Warn at startup when the total size of the chat audit logs exceeds this
    /// many bytes. Default 10 MB.
    #[serde(default = "default_chat_audit_warn_bytes")]
    pub chat_audit_log_warn_bytes: u64,
    /// Whether the audit-log size warning is shown at all. Default on.
    #[serde(default = "default_true")]
    pub chat_audit_log_warn_enabled: bool,
    /// Plaintext per-provider API keys, keyed by [`ChatProviderKind::id`].
    /// Only populated when the OS keyring is unavailable; the keyring is
    /// preferred. Storing a key here means it sits in `settings.toml` in the
    /// clear, which the UI warns about explicitly.
    #[serde(default)]
    pub chat_api_keys: std::collections::BTreeMap<String, String>,
    /// Which statistics the Analyse -> Summary tab shows, in addition to the
    /// always-present column name and type. Defaults to the full set. See
    /// `src/data/summary.rs`.
    #[serde(default = "default_summary_stats")]
    pub summary_stats: Vec<crate::data::summary::SummaryStat>,
    /// When a folder is open in the directory-tree sidebar, show only
    /// sub-folders and files Octa can open (by extension). Default `true`.
    /// Turn off to list every file regardless of type.
    #[serde(default = "default_true")]
    pub directory_tree_filter_enabled: bool,
    /// Colour files and folders in the sidebar that have uncommitted git
    /// changes (modified, added, deleted, renamed, untracked).
    #[serde(default = "default_true")]
    pub git_marks_uncommitted: bool,
    /// Colour files and folders changed on the current branch since it forked
    /// from `git_marks_base_branch`.
    #[serde(default = "default_true")]
    pub git_marks_branch: bool,
    /// Branch the branch mark compares against. `main` is tried when this
    /// name does not exist in a repository.
    #[serde(default = "default_git_marks_base_branch")]
    pub git_marks_base_branch: String,
    /// Seconds between sidebar git refreshes while the sidebar is visible.
    /// `0` turns the timer (and the window-focus refresh) off: then the marks
    /// refresh only when a folder is opened and when Octa saves a file.
    #[serde(default = "default_git_marks_refresh_secs")]
    pub git_marks_refresh_secs: u32,
    /// Saved cloud connections (no secrets here; secrets live in the keyring /
    /// `cloud_secrets` fallback, keyed by connection id).
    #[serde(default)]
    pub cloud_connections: Vec<crate::cloud::CloudConnection>,
    /// Plaintext per-connection cloud secrets (JSON-encoded `CloudSecret`),
    /// keyed by connection id. Only populated when the OS keyring is
    /// unavailable; the keyring is preferred and the UI warns about plaintext.
    #[serde(default)]
    pub cloud_secrets: std::collections::BTreeMap<String, String>,
    /// Saved live database connections (no secrets here; secrets live in the
    /// keyring / `db_secrets` fallback, keyed by connection id).
    #[serde(default)]
    pub db_connections: Vec<crate::db::DbConnection>,
    /// Saved connections and libraries hidden from the side trees (Databases,
    /// Cloud, SQL workspace), as `db:<id>`, `cloud:<id>` and `lib:<id>`. Only
    /// the trees read it: Settings, pickers, CLI and MCP still list them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub hidden_in_sidebar: std::collections::BTreeSet<String>,
    /// Plaintext per-connection database passwords/tokens, keyed by
    /// connection id. Only populated when the OS keyring is unavailable;
    /// the keyring is preferred and the UI warns about plaintext.
    #[serde(default)]
    pub db_secrets: std::collections::BTreeMap<String, String>,
    /// Saved REST/JSON API endpoints (no secrets here; secrets live in the
    /// keyring / `api_secrets` fallback, keyed by connection id).
    #[serde(default)]
    pub api_connections: Vec<crate::api::ApiConnection>,
    /// Plaintext per-connection API credentials, keyed by connection id. Only
    /// populated when the OS keyring is unavailable; the keyring is preferred
    /// and the UI warns about plaintext.
    #[serde(default)]
    pub api_secrets: std::collections::BTreeMap<String, String>,
    /// Classify with Jev (TypeSafe AI): the switch, model and parallelism.
    /// The key lives in the keyring / `chat_api_keys` fallback under `jev`.
    #[serde(default)]
    pub jev: crate::api::jev::JevSettings,
    /// Online data: the five reference downloads, each off until switched on
    /// (`crate::reference`).
    #[serde(default)]
    pub reference: crate::reference::ReferenceSettings,
}

fn default_summary_stats() -> Vec<crate::data::summary::SummaryStat> {
    crate::data::summary::SummaryStat::default_enabled()
}

fn default_notify_after_secs() -> u32 {
    5
}

fn default_versions_per_file() -> u32 {
    10
}

fn default_versions_total_mb() -> u64 {
    1024
}

fn default_true() -> bool {
    true
}

pub(super) fn default_chat_temperature() -> f32 {
    0.0
}

fn default_chat_ollama_url() -> String {
    "http://localhost:11434".to_string()
}

fn default_column_navigator_position() -> PanelPosition {
    PanelPosition::Left
}

fn default_connections_position() -> PanelPosition {
    PanelPosition::Left
}

fn default_edit_audit_position() -> PanelPosition {
    PanelPosition::Bottom
}

fn default_chat_max_tool_iterations() -> usize {
    3
}

fn default_chat_max_tokens() -> usize {
    16_384
}

/// Twenty queries: enough to find the one from earlier this morning, short
/// enough that the list is still scannable without a search box.
fn default_sql_history_limit() -> usize {
    20
}

fn default_chat_result_row_limit() -> usize {
    200
}

/// Default chat export directory: the user's Downloads folder if it exists,
/// otherwise the home directory. Empty string if neither resolves.
fn default_chat_audit_warn_bytes() -> u64 {
    10 * 1024 * 1024
}

fn default_chat_export_dir() -> String {
    if let Some(home) = dirs_path_home() {
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            return downloads.to_string_lossy().into_owned();
        }
        return home.to_string_lossy().into_owned();
    }
    String::new()
}

/// A saved language, under today's code. Here rather than at `set_language` so
/// the Settings dropdown shows it too and the next save writes the new code.
fn deserialize_language<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let saved = String::deserialize(de)?;
    Ok(crate::i18n::current_code(&saved).to_string())
}

fn default_language() -> String {
    "en".to_string()
}

fn default_auto_save_interval() -> u32 {
    5
}

fn default_search_history_limit() -> usize {
    5
}

fn default_ask_history_limit() -> usize {
    50
}

fn default_sql_row_diff_secs() -> u32 {
    4
}

fn default_tab_size() -> usize {
    4
}

/// Rows a tab may hold and still be registered into the SQL workspace without
/// being asked for. Registering copies every row into DuckDB; a few hundred
/// thousand is instant, millions are not.
fn default_sql_auto_register_max_rows() -> usize {
    200_000
}

/// One page of a SQL result. Large enough that most answers arrive whole,
/// small enough that `SELECT *` over millions of rows paints immediately.
fn default_sql_result_page_rows() -> usize {
    1000
}

fn default_git_marks_base_branch() -> String {
    "master".to_string()
}

/// Ten seconds: a commit made in a terminal beside Octa shows up before
/// anyone wonders, and `git status` on a normal repo is milliseconds.
fn default_git_marks_refresh_secs() -> u32 {
    10
}

fn default_sql_row_limit() -> usize {
    100
}

/// 1 GB, the cache folder's default size limit.
fn default_library_cache_max_bytes() -> u64 {
    1024 * 1024 * 1024
}

/// Below this a download is quick, and its copy serves every later query.
fn default_library_direct_from_mb() -> u32 {
    64
}

/// The Cloud sidebar's inventory and `--cloud-ls --recursive` stop there too.
fn default_library_list_max_objects() -> usize {
    100_000
}

fn default_syntax_highlight_max_bytes() -> usize {
    1024 * 1024
}

fn default_large_file_min_bytes() -> usize {
    2 * 1024 * 1024 * 1024
}

fn default_initial_load_rows() -> usize {
    2_000_000
}

/// Defers to the engine's own constant rather than repeating the literal,
/// so the two cannot drift.
fn default_retype_layout_sample() -> usize {
    crate::data::retype::DEFAULT_LAYOUT_SAMPLE
}

fn default_auto_refresh_min_secs() -> u64 {
    5
}

fn default_auto_refresh_min_billed_secs() -> u64 {
    60
}

fn default_db_page_rows() -> usize {
    100_000
}

fn default_json_graph_items() -> usize {
    50
}

fn default_folder_compare_max_files() -> usize {
    100_000
}

fn default_pii_map_sample_rows() -> usize {
    1_000
}

fn default_raw_view_max_bytes() -> usize {
    50_000_000
}

fn default_max_decompressed_bytes() -> u64 {
    crate::formats::compression::DEFAULT_MAX_DECOMPRESSED_BYTES
}

fn default_ask_copy_gb() -> usize {
    10
}

fn default_ask_copy_rows() -> usize {
    10_000_000
}

fn default_cloud_download_concurrency() -> usize {
    8
}

fn default_folder_union_max_files() -> usize {
    500
}

// Kept literal here (rather than referencing `crate::mcp::DEFAULT_*`)
// because `mcp` lives in the binary side of the crate split and the
// settings module is in the library. The values are mirrored by
// `src/mcp/mod.rs::DEFAULT_ROW_LIMIT` / `DEFAULT_CELL_BYTE_LIMIT`.
fn default_mcp_row_limit() -> Option<usize> {
    Some(1000)
}

/// Serde adapter for an optional cap that TOML has to hold as a plain number:
/// `0` on the wire is `None` ("no cap") in memory. Needed because serde omits
/// a `None` field entirely, and an omitted key falls back to the `default`
/// function rather than staying `None`.
mod zero_is_unlimited {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<usize>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(v.unwrap_or(0) as u64)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
        let n = usize::deserialize(d)?;
        Ok((n > 0).then_some(n))
    }
}

fn default_mcp_cell_bytes() -> usize {
    64 * 1024
}

fn default_grep_max_file_size_mb() -> u32 {
    50
}

fn default_chart_max_points() -> usize {
    crate::data::chart::DEFAULT_MAX_POINTS
}

/// Shortest status-message lifetime the UI will honour.
///
/// The setting has no "off": a message that never expires is a message that
/// covers the status bar until restart. Three seconds is long enough to notice
/// a confirmation, and hovering pauses the countdown for anything longer.
pub const MIN_STATUS_MESSAGE_SECS: u64 = 3;

fn default_status_message_secs() -> u64 {
    10
}

fn default_chart_max_categories() -> usize {
    crate::data::chart::DEFAULT_MAX_BAR_CATEGORIES
}

fn default_table_picker_visible_rows() -> usize {
    10
}

fn default_excel_max_auto_sheets() -> usize {
    5
}

fn default_doc_max_auto_tables() -> usize {
    5
}

fn default_map_tile_url() -> String {
    // Stock OSM tile server. Walkers ships a `sources::OpenStreetMap`
    // helper that points at the same URL; we duplicate the literal here
    // so the user can edit it without juggling a `walkers::sources` type.
    "https://tile.openstreetmap.org/{z}/{x}/{y}.png".to_string()
}

fn default_mark_color() -> MarkColor {
    MarkColor::Green
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_size: 13.0,
            zoom_step: 5,
            zoom_percent: 100,
            default_theme: ThemeMode::Light,
            icon_variant: IconVariant::Rose,
            default_search_mode: SearchMode::Plain,
            show_row_numbers: true,
            show_sequential_row_numbers: true,
            copy_hidden_columns: true,
            mark_filter_cell_mode: crate::data::mark_filter::MarkFilterCellMode::default(),
            alternating_row_colors: true,
            negative_numbers_red: true,
            debug_mode: false,
            thousands_separators_in_cells: true,
            number_separator_style: crate::data::num_format::SeparatorStyle::default(),
            rel_map_export_format: crate::data::rel_map_export::RelMapExportFormat::default(),
            sepa_debtor: crate::data::sepa::Debtor::default(),
            sepa_version: crate::data::sepa::Version::default(),
            search_result_mode: crate::data::SearchResultMode::default(),
            search_history_limit: default_search_history_limit(),
            highlight_edits: false,
            cell_line_breaks: false,
            clickable_links: true,
            binary_display_mode: BinaryDisplayMode::default(),
            color_aligned_columns: true,
            notebook_output_layout: NotebookOutputLayout::default(),
            max_recent_files: 10,
            auto_save_enabled: false,
            auto_save_interval_minutes: default_auto_save_interval(),
            recipe_autosave: false,
            recipe_autosave_dir: None,
            refresh_behaviour: RefreshBehaviour::default(),
            tab_size: 4,
            caret_click: CaretClick::default(),
            body_font: BodyFont::Proportional,
            custom_font_path: String::new(),
            default_mark_color: default_mark_color(),
            sql_panel_default_open: false,
            sql_keep_open: true,
            sql_panel_position: SqlPanelPosition::default(),
            sql_default_row_limit: 100,
            sql_result_page_rows: default_sql_result_page_rows(),
            show_sql_auto_register_notice: true,
            sql_auto_register_open_tabs: true,
            sql_auto_register_max_rows: default_sql_auto_register_max_rows(),
            sql_by_moment: false,
            join_by_moment: true,
            sql_autocomplete: true,
            sql_mark_problems: true,
            sql_editor_font: SqlEditorFont::default(),
            sql_row_diff_highlight_enabled: true,
            sql_row_diff_highlight_secs: default_sql_row_diff_secs(),
            directory_tree_position: DirectoryTreePosition::default(),
            warn_raw_align_reload: true,
            warn_on_date_format_change: true,
            detect_dates_on_load: false,
            detect_times_on_open: true,
            duration_style: Default::default(),
            shortcuts: Shortcuts::default(),
            window_size: WindowSize::default(),
            start_maximized: true,
            check_updates_on_start: true,
            open_in_running_instance: true,
            notify_on_finish: true,
            notify_after_secs: default_notify_after_secs(),
            notify_when_focused: false,
            show_release_notes: true,
            last_release_notes_version: String::new(),
            show_readonly_notice: true,
            use_custom_title_bar: true,
            syntax_highlight_max_bytes: default_syntax_highlight_max_bytes(),
            large_file_min_bytes: default_large_file_min_bytes(),
            show_large_file_notice: true,
            initial_load_rows: default_initial_load_rows(),
            initial_load_rows_unlimited: false,
            retype_layout_sample: default_retype_layout_sample(),
            retype_layout_sample_unlimited: false,
            folder_compare_max_files: default_folder_compare_max_files(),
            folder_compare_max_files_unlimited: false,
            json_graph_items: default_json_graph_items(),
            json_graph_items_unlimited: false,
            pii_map_sample_rows: default_pii_map_sample_rows(),
            pii_map_sample_rows_unlimited: false,
            db_page_rows: default_db_page_rows(),
            raw_view_max_bytes: default_raw_view_max_bytes(),
            raw_view_max_bytes_unlimited: false,
            max_decompressed_bytes: default_max_decompressed_bytes(),
            max_decompressed_unlimited: false,
            folder_union_max_files: default_folder_union_max_files(),
            folder_union_max_files_unlimited: false,
            cloud_download_concurrency: default_cloud_download_concurrency(),
            ask_copy_gb: default_ask_copy_gb(),
            ask_copy_rows: default_ask_copy_rows(),
            write_protection: true,
            confirm_url_redirects: true,
            confirm_db_write_back: true,
            confirm_snippet_delete: true,
            confirm_same_source_libraries: true,
            db_pushdown: true,
            auto_refresh_min_secs: default_auto_refresh_min_secs(),
            auto_refresh_min_billed_secs: default_auto_refresh_min_billed_secs(),
            backup_before_modify: true,
            text_mode_extensions: Vec::new(),
            pinned_tabs: Vec::new(),
            mcp_default_row_limit: default_mcp_row_limit(),
            mcp_default_cell_bytes: default_mcp_cell_bytes(),
            map_default_mode: MapMode::default(),
            map_fallback_to_geometry: true,
            map_tile_url_template: default_map_tile_url(),
            grep_max_file_size_mb: default_grep_max_file_size_mb(),
            grep_max_file_size_unlimited: false,
            chart_max_points: default_chart_max_points(),
            status_message_secs: default_status_message_secs(),
            chart_max_categories: default_chart_max_categories(),
            table_picker_visible_rows: default_table_picker_visible_rows(),
            excel_max_auto_sheets: default_excel_max_auto_sheets(),
            doc_max_auto_tables: default_doc_max_auto_tables(),
            trim_whitespace_on_load: false,
            write_options: crate::formats::write_options::WriteOptions::default(),
            save_as_ask_rows: true,
            save_as_filtered_rows: false,
            save_as_ask_open: true,
            save_as_open_new_file: true,
            keep_versions: false,
            versions_place: VersionsPlace::default(),
            versions_dir: None,
            versions_per_file: default_versions_per_file(),
            versions_per_file_unlimited: false,
            versions_total_mb: default_versions_total_mb(),
            versions_total_unlimited: false,
            clean_headers_on_load: false,
            warn_on_whitespace_trim: true,
            offer_repair_on_malformed: false,
            language: default_language(),
            chat_profiles: Vec::new(),
            chat_active_profile: String::new(),
            chat_provider: ChatProviderKind::default(),
            chat_models: std::collections::BTreeMap::new(),
            chat_base_url: String::new(),
            chat_ollama_url: default_chat_ollama_url(),
            chat_panel_position: PanelPosition::default(),
            column_navigator_position: default_column_navigator_position(),
            edit_audit_position: default_edit_audit_position(),
            cloud_sidebar_position: default_connections_position(),
            db_sidebar_position: default_connections_position(),
            chat_temperature: default_chat_temperature(),
            chat_max_tool_iterations: default_chat_max_tool_iterations(),
            chat_max_tokens: default_chat_max_tokens(),
            chat_max_tokens_unlimited: false,
            chat_disabled_tools: Vec::new(),
            assistant_without_asking: Vec::new(),
            chat_result_row_limit: default_chat_result_row_limit(),
            sql_history_enabled: true,
            sql_history_limit: default_sql_history_limit(),
            sql_pick_replaces_editor: false,
            sql_format: Default::default(),
            restore_session: false,
            restore_session_cloud: false,
            restore_session_connections: false,
            keep_library_tables: false,
            libraries: Vec::new(),
            library_reuse_minutes: 0,
            library_cache_max_bytes: default_library_cache_max_bytes(),
            library_cache_unlimited: false,
            library_list_max_objects: default_library_list_max_objects(),
            library_list_unlimited: false,
            library_direct_from_mb: default_library_direct_from_mb(),
            library_cache_dir: None,
            show_invisible_chars: false,
            shape_detail: Default::default(),
            natural_sort: false,
            chat_result_row_limit_unlimited: false,
            chat_export_dir: default_chat_export_dir(),
            chat_render_markdown: true,
            ask_sample_values: false,
            ask_history_limit: default_ask_history_limit(),
            chat_audit_log_enabled: false,
            chat_export_trace: false,
            chat_writing_apply_directly: false,
            chat_audit_log_warn_bytes: default_chat_audit_warn_bytes(),
            chat_audit_log_warn_enabled: true,
            chat_api_keys: std::collections::BTreeMap::new(),
            summary_stats: default_summary_stats(),
            directory_tree_filter_enabled: true,
            git_marks_uncommitted: true,
            git_marks_branch: true,
            git_marks_base_branch: default_git_marks_base_branch(),
            git_marks_refresh_secs: default_git_marks_refresh_secs(),
            cloud_connections: Vec::new(),
            cloud_secrets: std::collections::BTreeMap::new(),
            db_connections: Vec::new(),
            hidden_in_sidebar: std::collections::BTreeSet::new(),
            db_secrets: std::collections::BTreeMap::new(),
            api_connections: Vec::new(),
            api_secrets: std::collections::BTreeMap::new(),
            jev: crate::api::jev::JevSettings::default(),
            reference: crate::reference::ReferenceSettings::default(),
        }
    }
}

impl AppSettings {
    /// Whether a file of `size_bytes` is small enough to load its full text
    /// into the Raw view (and the parse-error / Compare raw paths). Honours
    /// the "unlimited" override. Single source of truth for the size ceiling.
    /// The live-database page size actually used, clamped to something a
    /// connector will really return.
    ///
    /// One place, because two call sites (the sidebar open and the
    /// scroll-to-load-more worker) must agree: the open decides there are
    /// more rows by comparing what came back against the page size, so a page
    /// larger than the connectors' own row cap would come back short and be
    /// read as "that was the whole table".
    pub fn db_page_size(&self) -> usize {
        self.db_page_rows
            .max(1)
            .min(crate::formats::initial_load_rows())
    }

    /// What the sidebar's git marks collect, in the library's own terms.
    pub fn git_marks_options(&self) -> crate::git::marks::MarksOptions {
        crate::git::marks::MarksOptions {
            uncommitted: self.git_marks_uncommitted,
            branch: self.git_marks_branch,
            base: self.git_marks_base_branch.clone(),
        }
    }

    pub fn raw_view_allows(&self, size_bytes: u64) -> bool {
        self.raw_view_max_bytes_unlimited || size_bytes <= self.raw_view_max_bytes as u64
    }

    /// The decompressed-size cap for `.gz` / `.zst`, with "unlimited" folded
    /// in as `u64::MAX`.
    pub fn max_decompressed(&self) -> u64 {
        if self.max_decompressed_unlimited {
            u64::MAX
        } else {
            self.max_decompressed_bytes
        }
    }

    /// Push the time settings into the process-wide state `CellValue`'s
    /// `Display`, the readers, SQL and the joins consult. Called by the GUI at start and on
    /// Apply, and by the CLI and MCP server after loading settings.toml.
    pub fn apply_time_settings(&self) {
        crate::data::times::set_duration_style(self.duration_style);
        crate::data::times::set_detect_on_open(self.detect_times_on_open);
        crate::sql::set_by_moment(self.sql_by_moment);
        crate::data::join::set_by_moment(self.join_by_moment);
    }

    /// How many files a folder-union may take, with "unlimited" folded in as
    /// `usize::MAX` so callers can just `truncate` to it.
    pub fn folder_union_cap(&self) -> usize {
        if self.folder_union_max_files_unlimited {
            usize::MAX
        } else {
            self.folder_union_max_files
        }
    }

    /// The per-folder file limit Compare folders uses, with "unlimited"
    /// folded in as `usize::MAX`.
    pub fn folder_compare_cap(&self) -> usize {
        if self.folder_compare_max_files_unlimited {
            usize::MAX
        } else {
            self.folder_compare_max_files.max(1)
        }
    }

    /// Entries one box of the Graph view shows at first, with "unlimited"
    /// folded in as `usize::MAX`.
    pub fn json_graph_items_cap(&self) -> usize {
        if self.json_graph_items_unlimited {
            usize::MAX
        } else {
            self.json_graph_items.max(1)
        }
    }

    /// Rows the Personal data map reads per table and file; `None` = every row.
    pub fn pii_map_sample(&self) -> Option<usize> {
        (!self.pii_map_sample_rows_unlimited).then(|| self.pii_map_sample_rows.max(1))
    }

    /// Per-file byte ceiling for the Multi-search directory scan, where `0`
    /// means "no ceiling". Both the Unlimited checkbox and a legacy `0` in
    /// `settings.toml` (the old way to switch the cap off, before the
    /// checkbox existed) resolve to it.
    pub fn grep_max_file_bytes(&self) -> u64 {
        if self.grep_max_file_size_unlimited {
            0
        } else {
            (self.grep_max_file_size_mb as u64).saturating_mul(1024 * 1024)
        }
    }

    /// Where auto-saved recipes go: the folder the user chose, else
    /// `<config dir>/recipes`. Not created here; the first save does that.
    pub fn recipe_dir(&self) -> Option<PathBuf> {
        match &self.recipe_autosave_dir {
            Some(dir) => Some(PathBuf::from(dir)),
            None => Self::default_recipe_dir(),
        }
    }

    /// `<config dir>/recipes`, the recipe folder when none is chosen.
    pub fn default_recipe_dir() -> Option<PathBuf> {
        crate::config_paths::recipes_dir()
    }

    /// `<config dir>/cache/library`.
    pub fn default_library_cache_dir() -> Option<PathBuf> {
        crate::config_paths::LIBRARY_CACHE.path()
    }

    /// The folder fetched library tables go to: the user's, else the default.
    pub fn library_cache_folder(&self) -> Option<PathBuf> {
        self.library_cache_dir
            .clone()
            .or_else(Self::default_library_cache_dir)
    }

    /// From how many bytes on Parquet of a cloud library is read in the
    /// bucket.
    pub fn library_direct_from(&self) -> u64 {
        u64::from(self.library_direct_from_mb) * 1024 * 1024
    }

    /// How many objects a library's cloud folder lists at most.
    pub fn library_list_cap(&self) -> usize {
        if self.library_list_unlimited {
            usize::MAX
        } else {
            self.library_list_max_objects
        }
    }

    /// The library cache as Settings describe it; `None` when there is no
    /// folder at all (no config directory and none chosen).
    pub fn library_cache_config(&self) -> Option<crate::sql::library::cache::CacheConfig> {
        Some(crate::sql::library::cache::CacheConfig {
            folder: self.library_cache_folder()?,
            keep: self.keep_library_tables,
            limit: (!self.library_cache_unlimited).then_some(self.library_cache_max_bytes),
        })
    }

    /// The earlier-versions limits as `file_versions` takes them.
    pub fn version_limits(&self) -> crate::file_versions::Limits {
        crate::file_versions::Limits {
            per_file: (!self.versions_per_file_unlimited).then_some(self.versions_per_file),
            total_bytes: (!self.versions_total_unlimited)
                .then_some(self.versions_total_mb.saturating_mul(1024 * 1024)),
        }
    }

    /// Where a save keeps the version it replaces. `None` only when that is
    /// Octa's own folder and there is no config directory.
    pub fn version_store(&self) -> Option<crate::file_versions::Store> {
        use crate::file_versions::Store;
        match (self.versions_place, &self.versions_dir) {
            (VersionsPlace::Folder, Some(dir)) => Some(Store::Shared(PathBuf::from(dir))),
            (VersionsPlace::Octa | VersionsPlace::Folder, _) => {
                crate::file_versions::default_root().map(Store::Shared)
            }
            (VersionsPlace::Subfolder, _) => Some(Store::Subfolder),
            (VersionsPlace::Beside, _) => Some(Store::Beside),
        }
    }

    /// Every place a version of a file may be, the current one first, so
    /// Earlier versions still lists what was kept before the place changed.
    pub fn version_stores(&self) -> Vec<crate::file_versions::Store> {
        use crate::file_versions::Store;
        let mut out: Vec<Store> = self.version_store().into_iter().collect();
        let others = [
            crate::file_versions::default_root().map(Store::Shared),
            self.versions_dir
                .as_ref()
                .map(|d| Store::Shared(PathBuf::from(d))),
            Some(Store::Subfolder),
            Some(Store::Beside),
        ];
        for store in others.into_iter().flatten() {
            if !out.contains(&store) {
                out.push(store);
            }
        }
        out
    }

    /// Platform-specific config directory.
    pub fn config_dir() -> Option<PathBuf> {
        // `OCTA_CONFIG_DIR` wins on every platform and is used verbatim (no
        // `octa` subdirectory appended). It is the one lever a container has:
        // a distroless image typically has no `HOME`, `XDG_CONFIG_HOME` or
        // `APPDATA`, so without it every branch below returns `None` and the
        // CLI / MCP server silently has no settings at all.
        if let Some(dir) = env_path("OCTA_CONFIG_DIR") {
            return Some(dir);
        }
        if let Some(dir) = crate::config_paths::unit_test_dir() {
            return Some(dir);
        }
        #[cfg(target_os = "linux")]
        {
            env_path("XDG_CONFIG_HOME")
                .or_else(|| dirs_path_home().map(|h| h.join(".config")))
                .map(|d| d.join("octa"))
        }
        #[cfg(target_os = "windows")]
        {
            env_path("APPDATA").map(|d| d.join("Octa"))
        }
        #[cfg(target_os = "macos")]
        {
            dirs_path_home().map(|h| h.join("Library/Application Support/Octa"))
        }
    }

    fn config_path() -> Option<PathBuf> {
        crate::config_paths::settings_file()
    }

    /// The zoom step in percent, 1 to 25 whatever `settings.toml` says.
    pub fn zoom_step(&self) -> u32 {
        self.zoom_step.clamp(1, 25)
    }

    /// The zoom to use in percent, 25 to 500 whatever `settings.toml` says.
    pub fn zoom_percent(&self) -> u32 {
        self.zoom_percent.clamp(25, 500)
    }

    /// How long a status message stays on screen, floored so it can never be
    /// switched off.
    ///
    /// The single chokepoint for message expiry, in the spirit of
    /// `OctaApp::is_readonly()`: every caller funnels through here rather than
    /// reading `status_message_secs` directly, so the floor cannot be bypassed
    /// by a hand-edited config.
    pub fn status_message_duration(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.status_message_secs.max(MIN_STATUS_MESSAGE_SECS))
    }

    /// Load settings from disk, falling back to defaults.
    ///
    /// Robustness: missing/extra fields are tolerated via `#[serde(default)]`
    /// at the struct level. Hard parse failures (e.g. an enum variant the
    /// current binary no longer knows) cause the broken file to be copied to
    /// `backups/settings.toml.bak-<unix-timestamp>` before defaults are
    /// returned, so the user can recover their values manually.
    pub fn load() -> Self {
        let existed = Self::config_path().is_some_and(|p| p.exists());
        let mut settings = Self::load_raw();
        // Every load path (fresh install, unreadable config, parse failure,
        // normal load) must come out with at least one chat profile and a
        // valid active one, so the assistant panel always has a model to use.
        chat_profiles::ensure_profiles(&mut settings);
        // First run: write the defaults out so the file exists to hand-edit.
        // Octa otherwise only writes `settings.toml` on Settings-Apply, which
        // leaves a fresh install with no file at all - and therefore no way to
        // change a setting when the GUI itself is what is misbehaving.
        if !existed {
            settings.save();
        }
        settings
    }

    /// The raw load, before any post-load normalisation. See [`Self::load`].
    fn load_raw() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        if !path.exists() {
            return Self::default();
        }
        // In the charset it is in: a file an editor saved as Latin-1 was not
        // read at all, and the next save wrote the defaults over it.
        let read = crate::data::encoding::read_to_string_detected(&path)
            .map_err(anyhow::Error::from)
            .and_then(|text| Ok(toml::from_str::<Self>(&settle_billing_projects(text))?));
        match read {
            Ok(s) => s,
            Err(err) => {
                let root = path.parent().unwrap_or(Path::new(""));
                let now = crate::config_paths::unix_now();
                let kept = match crate::config_paths::back_up(root, &path, now) {
                    Ok(backup) => format!("backed up to {}", backup.display()),
                    Err(e) => format!("no backup could be made ({e})"),
                };
                eprintln!(
                    "octa: failed to read {} ({err:#}); {kept} and using defaults.",
                    path.display(),
                );
                Self::default()
            }
        }
    }

    /// Persist settings to disk. The file may carry plaintext API keys (the
    /// keyring fallback), so it is restricted to the owning user.
    /// Persist, ignoring failures. The GUI's path: it saves on every Apply and
    /// on exit, where a message box about a read-only config directory would be
    /// noise. Use [`Self::save_result`] where the caller can report.
    pub fn save(&self) {
        let _ = self.save_result();
    }

    /// Persist, reporting what went wrong. The CLI uses this: `--add-connection`
    /// claiming success while writing nothing would be worse than an error, and
    /// in a container "no writable config directory" is the likely outcome
    /// rather than an exotic one.
    pub fn save_result(&self) -> Result<PathBuf, String> {
        let path = Self::config_path().ok_or_else(|| {
            "no config directory: set OCTA_CONFIG_DIR to a writable path (or HOME / \
             XDG_CONFIG_HOME on Linux, APPDATA on Windows)"
                .to_string()
        })?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                crate::i18n::t("gui.create_failed")
                    .replace("{path}", &parent.display().to_string())
                    .replace("{error}", &e.to_string())
            })?;
        }
        // Narrow the window: clamp an existing file before rewriting it.
        if path.exists() {
            restrict_file_to_owner(&path);
        }
        let contents = toml::to_string_pretty(self).map_err(|e| {
            crate::i18n::t("errs.settings_save_failed").replace("{error}", &e.to_string())
        })?;
        // Whole or not at all: a half-written file reads as no settings.
        crate::formats::write_atomically(&path, |tmp| {
            std::fs::write(tmp, "")?;
            restrict_file_to_owner(tmp);
            Ok(std::fs::write(tmp, contents)?)
        })
        .map_err(|e| {
            crate::i18n::t("gui.write_failed")
                .replace("{path}", &path.display().to_string())
                .replace("{error}", &format!("{e:#}"))
        })?;
        restrict_file_to_owner(&path);
        Ok(path)
    }
}

/// A `settings.toml` from before 0.23.2 kept a BigQuery connection's paying
/// project as `billing_project` and the browsed one in `database`. Today
/// `database` pays and the browsed one is listed under `also_show`
/// ([`crate::db::bigquery::settle_billing_project`]). Only a file naming the
/// old key is rewritten; the next save writes the new shape.
fn settle_billing_projects(contents: String) -> String {
    if !contents.contains("billing_project") {
        return contents;
    }
    let Ok(mut doc) = contents.parse::<toml::Table>() else {
        return contents;
    };
    let Some(toml::Value::Array(conns)) = doc.get_mut("db_connections") else {
        return contents;
    };
    for conn in conns.iter_mut().filter_map(toml::Value::as_table_mut) {
        let Some(toml::Value::String(billing)) = conn.remove("billing_project") else {
            continue;
        };
        let database = conn
            .get("database")
            .and_then(toml::Value::as_str)
            .unwrap_or("");
        let shown: Vec<String> = conn
            .get("also_show")
            .and_then(toml::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let (database, shown) =
            crate::db::bigquery::settle_billing_project(database, &billing, &shown);
        conn.insert("database".into(), database.into());
        if shown.is_empty() {
            conn.remove("also_show");
        } else {
            conn.insert("also_show".into(), shown.into());
        }
    }
    toml::to_string(&doc).unwrap_or(contents)
}

/// Best-effort chmod 0600: only the owning user may read files that can hold
/// secrets (plaintext API keys in `settings.toml`, chat transcripts). No-op on
/// non-Unix platforms, where ACLs already scope `%APPDATA%` to the user.
pub fn restrict_file_to_owner(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Best-effort chmod 0700 for directories holding sensitive files. See
/// [`restrict_file_to_owner`].
pub fn restrict_dir_to_owner(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// A path from an environment variable, treating "set but empty" as unset.
///
/// On Unix an exported-but-empty variable reads as `Ok("")`, not `Err`, and
/// `PathBuf::from("").join("octa")` is the *relative* path `octa` - so an empty
/// `HOME` or `XDG_CONFIG_HOME` used to drop `settings.toml`, plaintext secrets
/// and all, into whatever directory Octa happened to be started from.
fn env_path(var: &str) -> Option<PathBuf> {
    non_empty_path(std::env::var(var).ok())
}

/// The decision `env_path` makes, split out so it is testable without
/// mutating the process environment.
pub(super) fn non_empty_path(value: Option<String>) -> Option<PathBuf> {
    value.filter(|v| !v.trim().is_empty()).map(PathBuf::from)
}

/// Helper: get the user's home directory without pulling in the `dirs` crate.
fn dirs_path_home() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        env_path("HOME")
    }
    #[cfg(windows)]
    {
        env_path("USERPROFILE")
    }
}

/// Shared slot a "Test connection" worker writes its outcome into
/// (`Ok(())` or `Err(message)`), drained by the DB form per frame.
pub(crate) type DbTestSlot = std::sync::Arc<std::sync::Mutex<Option<Result<(), String>>>>;

/// The cloud form's "Test connection" slot: reached, or why not.
pub(crate) type CloudTestSlot = DbTestSlot;

/// What probing an API endpoint found: enough to report success and to fill
/// the records-array picker, so Test and "which array holds the rows" are one
/// request rather than two.
#[derive(Debug, Clone, Default)]
pub struct ApiProbe {
    /// Rows the current records path yielded on page one.
    pub rows: usize,
    /// Every array-of-objects path in the response, as JSON pointers.
    pub candidates: Vec<String>,
    /// Column names the rows would produce.
    pub columns: Vec<String>,
}

pub(crate) type ApiTestSlot = std::sync::Arc<std::sync::Mutex<Option<Result<ApiProbe, String>>>>;

/// What a connection is, for the Assistant's question before it uses one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentKind {
    Database,
    Cloud,
    Api,
}

impl ConsentKind {
    /// The entry [`AppSettings::assistant_without_asking`] holds for
    /// connection `id`.
    pub fn key(self, id: &str) -> String {
        let kind = match self {
            Self::Database => "db",
            Self::Cloud => "cloud",
            Self::Api => "api",
        };
        format!("{kind}:{id}")
    }
}

impl AppSettings {
    /// Whether the Assistant asks before it uses connection `id`.
    pub fn assistant_asks(&self, kind: ConsentKind, id: &str) -> bool {
        !self.assistant_without_asking.contains(&kind.key(id))
    }

    /// The connection form's box: off lets the Assistant use `id` without
    /// asking; on (and a deleted connection) drops its entry.
    pub fn set_assistant_asks(&mut self, kind: ConsentKind, id: &str, asks: bool) {
        let key = kind.key(id);
        self.assistant_without_asking.retain(|k| *k != key);
        if !asks {
            self.assistant_without_asking.push(key);
        }
    }
}

/// Shared slot a chat "Test connection" worker writes its outcome into: the
/// model's reply on success, the provider's error message on failure.
pub type ChatTestSlot = std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>;

#[cfg(test)]
#[path = "app_settings_tests.rs"]
mod tests;
