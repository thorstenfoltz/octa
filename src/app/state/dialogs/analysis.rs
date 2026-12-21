//! State for the analysis dialogs: Report, drift, Harmonise, Correlation,
//! Pivot, Time series, sorting, git compare and schema export.
//!
//! One of six files split out of `state/dialogs.rs`, which held 100 top-level
//! items in 1,573 lines. Grouped by what the state belongs to rather than
//! moved next to each dialog: a third of these types have no dialog (tab
//! snapshots, load banners, background jobs), and the rest are read by both
//! their dialog and `state/mod.rs`, so scattering them would have doubled the
//! import churn for no gain. Definitions moved unchanged.

use super::*;

/// The Report dialog: which sections to build, whether to sample, and where
/// to write the HTML.
///
/// Like [`SchemaDriftState`], the work runs on a worker thread with a polled
/// slot: a full pass over a wide table takes seconds.
pub(crate) struct ReportState {
    pub(crate) sections: Vec<octa::data::report::ReportSection>,
    pub(crate) sample_enabled: bool,
    /// Comma-tolerant text buffer, matching the other numeric inputs.
    pub(crate) sample_rows_text: String,
    pub(crate) destination: String,
    pub(crate) running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// `Ok(path written)` or a user-facing reason.
    pub(crate) result: ReportResultSlot,
    /// Set once a build succeeds. The dialog then shows where the file went
    /// and offers to open it, rather than vanishing and leaving the user to
    /// find it: the path is the one thing they need next.
    pub(crate) done_path: Option<std::path::PathBuf>,
    /// The tab the report came from and its row count, when that tab holds only part
    /// of its source: the report lands later, on whichever tab is active by then.
    pub(crate) partial_source: Option<(crate::app::tabs::TabId, usize)>,
    pub(crate) size: ui::settings::DialogSize,
}

/// Shared slot the report worker writes its outcome into.
pub(crate) type ReportResultSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<std::path::PathBuf, String>>>>;

impl ReportState {
    pub(crate) fn new(destination: String) -> Self {
        Self {
            sections: octa::data::report::ReportSection::ALL.to_vec(),
            sample_enabled: false,
            sample_rows_text: "10000".to_string(),
            destination,
            running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            done_path: None,
            partial_source: None,
            size: ui::settings::DialogSize::default(),
        }
    }
}

/// The Schema drift dialog: a folder, two options, and a worker producing a
/// report.
///
/// Modelled on [`BatchConvertState`]: a worker thread plus polled `Arc` slots,
/// because reading several hundred file footers blocks for seconds and must
/// not run on the UI thread.
pub(crate) struct SchemaDriftState {
    pub(crate) folder: String,
    pub(crate) recursive: bool,
    pub(crate) ignore_case: bool,
    pub(crate) running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Filled by the worker when the scan finishes; drained by the update loop.
    pub(crate) result: DriftResultSlot,
    pub(crate) size: ui::settings::DialogSize,
}

/// Shared slot the drift worker writes its outcome into. `Err` carries a
/// user-facing reason (not a directory, nothing readable in it).
pub(crate) type DriftResultSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<octa::data::schema_drift::DriftReport, String>>>>;

impl SchemaDriftState {
    pub(crate) fn new(folder: String) -> Self {
        Self {
            folder,
            recursive: false,
            ignore_case: false,
            running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            size: ui::settings::DialogSize::default(),
        }
    }
}

/// State for the Harmonise schemas dialog.
///
/// Two phases on purpose. **Plan** scans and shows what would happen, including
/// which columns get dropped; **Run** writes. Dropping a column is the only
/// lossy part of the operation, so it has to be visible before the user commits
/// rather than discovered in the report afterwards.
pub(crate) struct HarmoniseState {
    pub(crate) folder: String,
    pub(crate) out_dir: String,
    /// Fold the folder into ONE table opened as a tab, instead of writing a
    /// harmonised copy of every file. Skips the plan step: combining casts
    /// nothing, so there is no per-file refusal to read before committing.
    pub(crate) combine: bool,
    /// Filled by the combine worker; drained by the update loop.
    pub(crate) combine_slot: std::sync::Arc<
        std::sync::Mutex<Option<Result<octa::data::normalise_folder::CombineReport, String>>>,
    >,
    pub(crate) recursive: bool,
    pub(crate) ignore_case: bool,
    pub(crate) overwrite: bool,
    pub(crate) running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Progress as `(done, total)` while a run is in flight.
    pub(crate) progress: std::sync::Arc<std::sync::Mutex<(usize, usize)>>,
    /// The plan, once scanned. `None` until the user presses Plan.
    pub(crate) plan: Option<octa::data::harmonise::HarmonisePlan>,
    /// Filled by the run worker; drained by the update loop.
    pub(crate) result: HarmoniseResultSlot,
    /// Filled by the plan worker.
    pub(crate) plan_slot: HarmonisePlanSlot,
    pub(crate) size: ui::settings::DialogSize,
}

/// The report of a run, and the values its files have no place for.
pub(crate) type HarmoniseDone = (
    octa::data::harmonise::HarmoniseReport,
    Vec<octa::formats::emptied::Emptied>,
);
pub(crate) type HarmoniseResultSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<HarmoniseDone, String>>>>;

pub(crate) type HarmonisePlanSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<octa::data::harmonise::HarmonisePlan, String>>>>;

impl HarmoniseState {
    pub(crate) fn new(folder: String) -> Self {
        Self {
            folder,
            out_dir: String::new(),
            combine: false,
            combine_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            recursive: false,
            ignore_case: false,
            overwrite: false,
            running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress: std::sync::Arc::new(std::sync::Mutex::new((0, 0))),
            plan: None,
            result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            plan_slot: std::sync::Arc::new(std::sync::Mutex::new(None)),
            size: ui::settings::DialogSize::default(),
        }
    }
}

/// Correlation-matrix dialog state: just the method (the engine correlates over
/// every numeric column, so there is nothing else to pick).
pub(crate) struct CorrelationState {
    pub(crate) method: octa::data::correlation::CorrMethod,
    pub(crate) size: DialogSize,
}

/// Find lookup tables dialog. The scan runs on a worker (every column pair
/// is measured), the result lands in `result`.
pub(crate) struct LookupsState {
    /// The tab the scan ran on; results index its columns.
    pub(crate) tab: usize,
    pub(crate) min_consistency_pct: f64,
    pub(crate) result:
        std::sync::Arc<std::sync::Mutex<Option<Vec<octa::data::lookups::LookupFinding>>>>,
    pub(crate) running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) findings: Option<Vec<octa::data::lookups::LookupFinding>>,
    /// Per finding (by index), the dependents ticked for Split out.
    pub(crate) ticked: Vec<std::collections::BTreeSet<usize>>,
    pub(crate) size: DialogSize,
    /// The scan running on the server: findings and the table's row count.
    pub(crate) server:
        Option<crate::app::pushdown::ServerTask<(Vec<octa::data::lookups::LookupFinding>, usize)>>,
    /// The table's row count from a server scan.
    pub(crate) total: Option<usize>,
    /// `Some` once the findings came from the server.
    pub(crate) note: Option<crate::app::pushdown::DialogNote>,
    pub(crate) server_error: Option<String>,
    /// The action waiting on "loaded rows or fetch?".
    pub(crate) prompt: Option<LookupAct>,
    /// Breaking rows / Split out fetched from the server.
    pub(crate) fetch:
        Option<crate::app::pushdown::ServerTask<crate::app::dialogs::lookups::LookupFetch>>,
    /// The key column's name, for the fetched tabs' labels.
    pub(crate) fetch_key: String,
}

/// A finding's footer action, by finding index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LookupAct {
    Breaking(usize),
    Split(usize),
}

impl LookupsState {
    pub(crate) fn new(tab: usize) -> Self {
        Self {
            tab,
            min_consistency_pct: octa::data::lookups::DEFAULT_MIN_CONSISTENCY * 100.0,
            result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            findings: None,
            ticked: Vec::new(),
            size: DialogSize::default(),
            server: None,
            total: None,
            note: None,
            server_error: None,
            prompt: None,
            fetch: None,
            fetch_key: String::new(),
        }
    }
}

/// Committed versions of a tab's file read by Cell history, oldest last.
pub(crate) struct CellHistoryCache {
    /// HEAD when the versions were read; a different HEAD drops the cache.
    pub(crate) head: String,
    pub(crate) versions: Vec<octa::data::cell_history::Version>,
    pub(crate) unreadable: Vec<(octa::data::cell_history::CommitInfo, String)>,
    /// Whether older commits exist beyond what was read.
    pub(crate) more: bool,
}

/// A page of versions arriving from the Cell history worker.
pub(crate) type CellHistoryPending =
    std::sync::Arc<std::sync::Mutex<Option<anyhow::Result<octa::git::history::LoadedVersions>>>>;

/// Cell history dialog. Versions load on a worker into `pending`; the
/// dialog moves them into the tab's `cell_history_cache`.
pub(crate) struct CellHistoryState {
    pub(crate) tab: usize,
    /// Row index in the tab (not the filtered view) and the column's name.
    pub(crate) row: usize,
    pub(crate) column: String,
    /// Key columns, as indices into the tab's columns.
    pub(crate) keys: Vec<usize>,
    /// Whether `keys` is still the first-unique-column guess, to be replaced
    /// by a key suggested from the oldest version once one is in.
    pub(crate) keys_guessed: bool,
    /// The tab's current data, when it differs from HEAD.
    pub(crate) working: Option<octa::data::cell_history::Version>,
    /// Repository root, and the file's path and HEAD sha when opened.
    pub(crate) root: std::path::PathBuf,
    pub(crate) path: std::path::PathBuf,
    pub(crate) head: String,
    pub(crate) pending: CellHistoryPending,
    pub(crate) running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) history: Option<octa::data::cell_history::History>,
    pub(crate) error: Option<String>,
    pub(crate) size: DialogSize,
}

/// What to do with a column of numbers wearing a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum UnitsAction {
    /// Change nothing. The default, so the dialog opens on "no".
    #[default]
    LeaveAsText,
    /// Add one column holding the numbers.
    AddNumber,
    /// Add the numbers and the units as two columns.
    AddNumberAndUnit,
}

/// Unit / currency split. Detection has already run; this is the question.
pub(crate) struct UnitsState {
    pub(crate) col: usize,
    pub(crate) action: UnitsAction,
    /// What `units::detect_column` found, so the dialog can say it without
    /// re-scanning every frame.
    pub(crate) detection: octa::data::units::Detection,
    /// `(original, number, unit)` for the first few rows.
    pub(crate) preview: Vec<(String, String, String)>,
    pub(crate) size: DialogSize,
}

/// Referential integrity: a parent key and the child column pointing at it.
///
/// Same two-row shape as the distribution comparison, and for the same reason:
/// the two sides may be one tab or two.
pub(crate) struct ReferentialState {
    pub(crate) parent_tab: usize,
    pub(crate) parent_col: Option<usize>,
    pub(crate) child_tab: usize,
    pub(crate) child_col: Option<usize>,
    pub(crate) size: DialogSize,
}

/// Distribution comparison: two columns, each from any open tab.
///
/// The second tab defaults to the first, because comparing two columns of one
/// table is as common as comparing one column across two files.
pub(crate) struct DistCompareState {
    pub(crate) tab_a: usize,
    pub(crate) col_a: Option<usize>,
    pub(crate) tab_b: usize,
    pub(crate) col_b: Option<usize>,
    pub(crate) size: DialogSize,
}

/// Pivot vs Unpivot (long<->wide reshape) for the Pivot dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PivotKind {
    /// Long -> wide: spread one column's distinct values into new columns,
    /// aggregating a value column.
    Pivot,
    /// Wide -> long: melt several columns into a name/value pair.
    Unpivot,
}

/// Aggregate function used by a Pivot. Re-exported from the shared
/// `octa::data::pivot` module (same enum drives the MCP `pivot` tool).
pub(crate) use octa::data::pivot::PivotAgg;

/// State for the Pivot / Unpivot dialog. Column references are indices into the
/// active table's `columns`.
pub(crate) struct PivotState {
    pub(crate) kind: PivotKind,
    /// Pivot: the column whose distinct values become new columns.
    pub(crate) on_col: Option<usize>,
    /// Pivot: the column aggregated under each new column.
    pub(crate) value_col: Option<usize>,
    pub(crate) agg: PivotAgg,
    /// Pivot: the identity columns kept as rows (empty = DuckDB infers).
    pub(crate) group_cols: Vec<usize>,
    /// Unpivot: the columns melted into name/value pairs.
    pub(crate) unpivot_cols: Vec<usize>,
    /// Unpivot: name of the generated key column (buffer).
    pub(crate) name_col: String,
    /// Unpivot: name of the generated value column (buffer).
    pub(crate) value_name: String,
    /// Dialog window sizing (Normal / Maximized / Minimized).
    pub(crate) size: ui::settings::DialogSize,
    /// Cached bounded preview of the reshape result (first rows of running the
    /// op on a capped source sample). `Ok` = preview table, `Err` = error text,
    /// `None` = not enough inputs chosen yet. Recomputed only when
    /// `preview_key` changes (see `dialogs::pivot`), never per frame.
    pub(crate) preview: Option<Result<octa::data::DataTable, String>>,
    /// Hash of the inputs the cached `preview` was computed from.
    pub(crate) preview_key: u64,
    /// Why the last **Save as Excel pivot...** failed, shown beside its
    /// button until the inputs change.
    pub(crate) excel_error: Option<String>,
    /// Why Excel would refuse these inputs (`ExcelPivot::problem`), worked
    /// out with the preview so the button is greyed before a file is picked.
    pub(crate) excel_problem: Option<String>,
}

impl Default for PivotState {
    fn default() -> Self {
        Self {
            kind: PivotKind::Pivot,
            on_col: None,
            value_col: None,
            agg: PivotAgg::Sum,
            group_cols: Vec::new(),
            unpivot_cols: Vec::new(),
            name_col: "name".to_string(),
            value_name: "value".to_string(),
            size: ui::settings::DialogSize::default(),
            preview: None,
            preview_key: 0,
            excel_error: None,
            excel_problem: None,
        }
    }
}

/// Which half of the Time series dialog is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimeseriesKind {
    Resample,
    Rolling,
}

/// State for the Time series dialog (Analyse -> Time series...). Column
/// references are indices into the active table's `columns`.
pub(crate) struct TimeseriesState {
    pub(crate) kind: TimeseriesKind,
    /// Resample: the timestamp column bucketed.
    pub(crate) time_col: Option<usize>,
    pub(crate) value_cols: Vec<usize>,
    pub(crate) interval: octa::data::timeseries::Interval,
    pub(crate) agg: octa::data::timeseries::TimeAgg,
    pub(crate) group_cols: Vec<usize>,
    /// Rolling: the ordering column, the single value column, the frame size.
    pub(crate) order_col: Option<usize>,
    pub(crate) roll_value_col: Option<usize>,
    /// Comma-tolerant text buffer, parsed on use like every other numeric input.
    pub(crate) window_text: String,
    pub(crate) partition_cols: Vec<usize>,
    pub(crate) size: ui::settings::DialogSize,
    /// Cached bounded preview: the op run on a capped source sample. `Ok` =
    /// preview table, `Err` = error text, `None` = not enough inputs chosen.
    /// Recomputed only when `preview_key` changes, never per frame.
    pub(crate) preview: Option<Result<octa::data::DataTable, String>>,
    pub(crate) preview_key: u64,
    /// The Rolling question on a database tab: the row count being taken,
    /// then the answer. `Some` keeps the dialog open behind the question.
    pub(crate) rolling_ask: Option<RollingAsk>,
}

/// Rolling window on a database tab, while the user is asked where to run
/// it. Dropping it (Cancel, dialog closed) cancels a count still running.
pub(crate) struct RollingAsk {
    pub(crate) count: Option<crate::app::pushdown::ServerTask<usize>>,
    pub(crate) total: Option<Result<usize, String>>,
    pub(crate) job: crate::app::pushdown::ReshapeJob,
    pub(crate) src: octa::db::pushdown::ServerSource,
    /// The tab it was asked for: the answer runs there, even if another
    /// tab is active by then.
    pub(crate) source: crate::app::pushdown::SourceKey,
    /// The engine can run this window exactly (ClickHouse First / Last
    /// cannot).
    pub(crate) server_ok: bool,
}

impl Default for TimeseriesState {
    fn default() -> Self {
        Self {
            kind: TimeseriesKind::Resample,
            time_col: None,
            value_cols: Vec::new(),
            interval: octa::data::timeseries::Interval::Day,
            agg: octa::data::timeseries::TimeAgg::Sum,
            group_cols: Vec::new(),
            order_col: None,
            roll_value_col: None,
            window_text: "7".to_string(),
            partition_cols: Vec::new(),
            size: ui::settings::DialogSize::Normal,
            preview: None,
            preview_key: 0,
            rolling_ask: None,
        }
    }
}

/// State for the multi-column sort dialog. The ordered `keys` list is the sort
/// priority: the first key is primary, later keys break ties. App-level (the
/// sort applies to the active tab in place).
pub(crate) struct MultiSortState {
    pub(crate) keys: Vec<octa::data::SortSpec>,
    /// The value list open under the keys, for one key's own order.
    pub(crate) editor: Option<OrderEditor>,
    /// Dialog window sizing (Normal / Maximized / Minimized).
    pub(crate) size: ui::settings::DialogSize,
}

/// One key's values as the user arranges them. Read from the column when
/// the list opens, never per frame.
pub(crate) struct OrderEditor {
    /// Index into `MultiSortState::keys`.
    pub(crate) key: usize,
    /// The column the values came from; a key moved to another column
    /// closes the list.
    pub(crate) col: usize,
    pub(crate) values: Vec<String>,
    /// The column holds more values than the list shows.
    pub(crate) more: bool,
}

impl Default for MultiSortState {
    fn default() -> Self {
        Self {
            // Start with one key so the dialog is never empty.
            keys: vec![octa::data::SortSpec::new(0, true)],
            editor: None,
            size: ui::settings::DialogSize::default(),
        }
    }
}

/// Revision-picker dialog for "Compare with git version" / "Open git version".
pub(crate) struct GitCompareState {
    /// Repository root.
    pub(crate) repo_root: std::path::PathBuf,
    /// File path relative to `repo_root`, forward-slashed.
    pub(crate) relpath: String,
    /// Original file extension (no dot), for the temp file.
    pub(crate) ext: String,
    /// Recent commits touching the file (newest first).
    pub(crate) commits: Vec<octa::git::Commit>,
    /// Selected revision; defaults to "HEAD".
    pub(crate) selected_rev: String,
    /// Human label for the selected revision (combo text / status message).
    pub(crate) selected_label: String,
    pub(crate) size: DialogSize,
}

/// Open Schema Export dialog state. Carries the currently-shown
/// target so the user can switch between renderings (Postgres ↔
/// MySQL ↔ Pydantic ↔ ...) without closing the dialog, plus the
/// window-size mode. Held on `OctaApp` rather than `TabState`
/// because the dialog operates on the active tab's column list
/// rather than per-tab persistent state.
pub(crate) struct SchemaExportState {
    pub(crate) target: octa::data::schema_export::SchemaTarget,
    pub(crate) size: ui::settings::DialogSize,
}

/// Where the PDF worker leaves its page count and text.
pub(crate) type BinaryPdfSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<(usize, String), String>>>>;

/// What a gzip cell unpacks to, worked out on a thread because the Settings
/// limit may let it run to gigabytes. Only what the window shows is kept.
pub(crate) struct GunzipView {
    /// Bytes unpacked (all of them, or up to the limit).
    pub(crate) size: usize,
    /// The Settings limit stopped the unpacking.
    pub(crate) cut: bool,
    /// The head of the text, or the i18n key of what the bytes are plus the
    /// hex dump of their start.
    pub(crate) body: Result<String, (&'static str, String)>,
}

/// Where the gunzip worker leaves its answer.
pub(crate) type BinaryGunzipSlot =
    std::sync::Arc<std::sync::Mutex<Option<Result<GunzipView, String>>>>;

/// The binary cell viewer (cell menu **View contents...**). The zip listing
/// and the JSON layout are worked out when it opens; the picture on the first
/// frame; the PDF text and the gunzip on worker threads.
pub(crate) struct BinaryViewerState {
    pub(crate) size: octa::ui::settings::DialogSize,
    pub(crate) column: String,
    /// Table row, 0-based.
    pub(crate) row: usize,
    pub(crate) bytes: Vec<u8>,
    pub(crate) kind: octa::data::binary_kind::BinaryKind,
    /// The decoded picture, made on the first frame (it needs the context).
    pub(crate) texture: Option<eframe::egui::TextureHandle>,
    /// The picture's original size, before any shrinking for the GPU.
    pub(crate) image_size: Option<[u32; 2]>,
    pub(crate) image_error: Option<String>,
    /// Page count and text, filled by a worker thread.
    pub(crate) pdf: BinaryPdfSlot,
    /// The worker's answer, moved out of the slot once so later frames read it
    /// here instead of cloning the text.
    pub(crate) pdf_done: Option<Result<(usize, String), String>>,
    /// Hex dump of `bytes`, built on the first frame that shows it.
    pub(crate) hex: Option<String>,
    pub(crate) zip: Option<Result<Vec<octa::formats::archive_reader::ArchiveEntry>, String>>,
    /// What the gzip unpacks to, filled by a worker thread.
    pub(crate) gunzip: BinaryGunzipSlot,
    /// The worker's answer, moved out of the slot once.
    pub(crate) gunzip_done: Option<Result<GunzipView, String>>,
    pub(crate) json: Option<String>,
    pub(crate) message: Option<(bool, String)>,
}
