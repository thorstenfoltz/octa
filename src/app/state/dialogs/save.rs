//! Save-time prompts and the remaining standalone dialogs: rounding, xlsx
//! styling, schema change, workbook, batch convert, URL and time calculation.
//!
//! One of six files split out of `state/dialogs.rs`, which held 100 top-level
//! items in 1,573 lines. Grouped by what the state belongs to rather than
//! moved next to each dialog: a third of these types have no dialog (tab
//! snapshots, load banners, background jobs), and the rest are read by both
//! their dialog and `state/mod.rs`, so scattering them would have doubled the
//! import churn for no gain. Definitions moved unchanged.

use super::*;
use octa::data::zone_save::ZoneSave;

/// What a save does with the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveMode {
    /// Write the whole table and make the written file the tab's own: Save,
    /// and a Save As that keeps working in the new file.
    Rebase,
    /// Write a copy and leave the tab on its own file. `filtered` writes only
    /// the rows the search and filters show; `open` opens the written file in
    /// a new tab afterwards.
    Copy { filtered: bool, open: bool },
}

/// A Save As waiting on its questions. The OS file picker has answered where;
/// this asks which rows, whether to open the new file, and for a `.csv` how to
/// write it. `ask_*` say which questions are shown; the answers start at the
/// Settings defaults.
#[derive(Debug, Clone)]
pub(crate) struct SaveAsPrompt {
    pub(crate) tab_idx: usize,
    pub(crate) path: std::path::PathBuf,
    pub(crate) ask_rows: bool,
    pub(crate) ask_open: bool,
    pub(crate) filtered: bool,
    pub(crate) open: bool,
    /// Rows the search and filters show, and rows in the table.
    pub(crate) visible: usize,
    pub(crate) total: usize,
    /// `Some` for a text target (CSV, TSV, fixed width, text): how to
    /// write it.
    pub(crate) csv: Option<CsvChoice>,
    /// Which text target, deciding which of the CSV questions apply.
    pub(crate) text_kind: Option<TextKind>,
    /// A fixed-width target: its column layout, edited in the window.
    pub(crate) fwf: Option<crate::app::dialogs::save_as_fwf::FwfDraft>,
    /// A `.parquet` target of a table with Duration columns: one line says
    /// how they are written.
    pub(crate) duration_note: bool,
    /// `Some` when `path` is a temp copy for File > Save to cloud/SFTP: the
    /// address it goes to, shown instead of the temp file.
    pub(crate) upload: Option<String>,
}

/// A deferred save request waiting on the user's "round on save?" decision.
/// Carries everything `do_save_tab` needs to resume once the user picks an
/// option in `round_save_prompt`.
#[derive(Debug, Clone)]
pub(crate) struct RoundSavePrompt {
    pub(crate) tab_idx: usize,
    pub(crate) path: std::path::PathBuf,
    pub(crate) mode: SaveMode,
}

/// A deferred `.xlsx` save waiting on the user's "carry the formatting?"
/// decision. Mirrors [`RoundSavePrompt`]: the save re-enters with the answer.
///
/// `round_decision` carries a rounding choice already made earlier in the
/// same save (the round prompt fires first, since `do_save_tab_inner` checks
/// rounding before formatting): without it, resuming this prompt would pass
/// `None` back to the round check and reopen a prompt the user already
/// answered.
#[derive(Debug, Clone)]
pub(crate) struct XlsxStylePrompt {
    pub(crate) tab_idx: usize,
    pub(crate) path: std::path::PathBuf,
    pub(crate) mode: SaveMode,
    pub(crate) round_decision: Option<bool>,
}

/// "Save into the workbook" could not write this save as cells: what changed,
/// and whether the whole-workbook writer may replace the file. Set by
/// `do_save_tab_inner` through `workbook_route`; resolved by
/// `dialogs::workbook_save`.
#[derive(Debug, Clone)]
pub(crate) struct WorkbookPrompt {
    pub(crate) tab: crate::app::tabs::TabId,
    pub(crate) reasons: Vec<String>,
    /// `false` for `.xlsm`: the whole-workbook writer writes `.xlsx` only,
    /// and an `.xlsx` body under that name drops the macros.
    pub(crate) can_replace: bool,
}

/// What a save that would lose a time zone was writing.
pub(crate) enum ZoneSaveOf {
    Tab {
        tab: crate::app::tabs::TabId,
        mode: SaveMode,
    },
    SqlResult(Box<octa::data::DataTable>),
}

/// A save whose format cannot hold a time zone, waiting for the user to say
/// what becomes of it. Set by `file_io::zone_save`, drawn by
/// `dialogs::zone_save`.
pub(crate) struct ZoneSavePrompt {
    pub(crate) what: ZoneSaveOf,
    pub(crate) path: std::path::PathBuf,
    /// The table's columns, for the list shown and for names already taken.
    pub(crate) columns: Vec<octa::data::ColumnInfo>,
    /// The columns whose zone is at stake, by index.
    pub(crate) cols: Vec<usize>,
    /// Nothing picked yet: the user decides, so no answer comes ticked.
    pub(crate) way: Option<ZoneSave>,
    /// The name of each one's new column.
    pub(crate) names: Vec<String>,
    /// Make the answer the Settings default.
    pub(crate) remember: bool,
}

/// A save that would leave values empty, waiting for the user to go on or
/// not. Set by `file_io::emptied_save`, drawn by `dialogs::emptied_save`.
pub(crate) struct EmptiedSavePrompt {
    pub(crate) tab: crate::app::tabs::TabId,
    pub(crate) path: std::path::PathBuf,
    pub(crate) mode: SaveMode,
    pub(crate) lost: Vec<octa::formats::emptied::Emptied>,
}

/// What the user said about the zones of one tab saved to one file.
pub(crate) struct ZoneAnswer {
    pub(crate) path: std::path::PathBuf,
    pub(crate) fix: octa::data::zone_save::ZoneFix,
}

/// The text formats Save As asks about: the separator only for CSV, the
/// decimal mark for those with numbers in columns, the character set for
/// all four. A tab saving its own text is `Text` whatever the ending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    Csv,
    Tsv,
    Text,
    Fwf,
}

/// How one CSV is written, as picked in the Save As dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CsvChoice {
    pub(crate) delimiter: u8,
    pub(crate) decimal_comma: bool,
    /// A `formats::charset::CHARSETS` id (the byte order mark is folded in:
    /// `utf-8-bom`), or a read file's own character set name.
    pub(crate) charset: &'static str,
}

/// What a retried save may fix, and what the first try ran with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SaveFix {
    /// Write the closest plain letter for characters the character set lacks.
    pub(crate) replace_unstorable: bool,
    /// Cut fixed-width values longer than their column.
    pub(crate) cut_to_fit: bool,
}

impl SaveFix {
    pub(crate) fn merge(self, other: SaveFix) -> SaveFix {
        SaveFix {
            replace_unstorable: self.replace_unstorable || other.replace_unstorable,
            cut_to_fit: self.cut_to_fit || other.cut_to_fit,
        }
    }
}

/// A save that stopped before replacing its file, waiting for the user's
/// answer in the refusal window. Holds everything needed to run it again.
pub(crate) struct WriteRefusal {
    pub(crate) tab: crate::app::tabs::TabId,
    pub(crate) path: std::path::PathBuf,
    pub(crate) mode: SaveMode,
    pub(crate) choice: Option<CsvChoice>,
    /// The fixed-width layout Save As picked.
    pub(crate) fwf: Option<octa::formats::fwf_writer::FwfOptions>,
    /// Rounding, schema and formatting answers, as `do_save_tab_inner` takes them.
    pub(crate) decisions: [Option<bool>; 3],
    pub(crate) fix: SaveFix,
    pub(crate) refusal: octa::formats::charset::Refusal,
}

/// A deferred DB save waiting on the user's "apply schema changes?" decision.
#[derive(Debug, Clone)]
pub(crate) struct SchemaChangeSavePrompt {
    pub(crate) tab_idx: usize,
    pub(crate) path: std::path::PathBuf,
    pub(crate) mode: SaveMode,
    /// Human-readable lines describing the changes (added/removed columns).
    pub(crate) changes: Vec<String>,
    /// Where the backup will be written (None when backup is disabled).
    pub(crate) backup_note: Option<String>,
    /// Rounding and formatting choices already made earlier in this save (the
    /// schema check is the last of the three), threaded through for the same
    /// reason as `XlsxStylePrompt::round_decision`.
    pub(crate) round_decision: Option<bool>,
    pub(crate) style_decision: Option<bool>,
}

/// State for the "Export to PDF" dialog: how the page should look, plus a
/// cached page count so the estimate is not recomputed every frame (it samples
/// cells to size the columns).
pub(crate) struct PdfExportState {
    pub(crate) page: data::pdf_export::PageSize,
    pub(crate) landscape: bool,
    /// Print the line naming the filter and the row / column counts.
    pub(crate) include_filter: bool,
    /// `(page, landscape, content, pages)` from the last count, where content
    /// is the visible row count, or a hash of a Markdown document's text. It
    /// is part of the key because the dialog is not modal: filtering, editing
    /// or switching tabs behind it must not leave a stale estimate on screen.
    pub(crate) counted: Option<(data::pdf_export::PageSize, bool, usize, usize)>,
    pub(crate) size: ui::settings::DialogSize,
}

impl Default for PdfExportState {
    fn default() -> Self {
        Self {
            page: data::pdf_export::PageSize::default(),
            landscape: false,
            include_filter: true,
            counted: None,
            size: ui::settings::DialogSize::default(),
        }
    }
}

pub(crate) struct WorkbookState {
    /// What becomes of time zones, which a workbook cannot hold.
    pub(crate) zones: octa::data::zone_save::ZoneOptions,
    /// One entry per open tab, in tab order.
    pub(crate) selected: Vec<bool>,
    pub(crate) names: Vec<String>,
    pub(crate) error: Option<String>,
}

pub(crate) struct BatchConvertState {
    pub(crate) inputs: Vec<std::path::PathBuf>,
    /// Target extension, chosen from the writable registry formats.
    pub(crate) target_ext: String,
    pub(crate) out_dir: Option<std::path::PathBuf>,
    pub(crate) overwrite: bool,
    pub(crate) size: ui::settings::DialogSize,
    /// Live progress from the worker: items finished so far.
    pub(crate) progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) total: usize,
    pub(crate) running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Filled by the worker when the run finishes; drained by the update loop.
    pub(crate) result:
        std::sync::Arc<std::sync::Mutex<Option<octa::data::batch_convert::BatchReport>>>,
    /// Writer options for this run, seeded from Settings when the dialog
    /// opens and editable in its Options expander. Applies to this run only.
    pub(crate) write_options: octa::formats::write_options::WriteOptions,
    /// Text buffer for the row-group size (empty = the writer's default).
    pub(crate) row_group_buf: String,
    /// Write every output inside its own AES-256 zip. The passphrase fields
    /// are cleared when the run starts. No `Debug` derive on purpose.
    pub(crate) protect: bool,
    pub(crate) pass_buf: String,
    pub(crate) repeat_buf: String,
}

impl BatchConvertState {
    pub(crate) fn new(inputs: Vec<std::path::PathBuf>) -> Self {
        Self {
            inputs,
            target_ext: "parquet".to_string(),
            out_dir: None,
            overwrite: false,
            size: ui::settings::DialogSize::default(),
            progress: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            total: 0,
            running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            result: std::sync::Arc::new(std::sync::Mutex::new(None)),
            write_options: octa::formats::write_options::WriteOptions::default(),
            row_group_buf: String::new(),
            protect: false,
            pass_buf: String::new(),
            repeat_buf: String::new(),
        }
    }

    /// Seed the per-run write options from the user's Settings defaults.
    pub(crate) fn with_write_options(
        mut self,
        opts: octa::formats::write_options::WriteOptions,
    ) -> Self {
        self.row_group_buf = opts
            .parquet
            .row_group_size
            .map(|n| n.to_string())
            .unwrap_or_default();
        self.write_options = opts;
        // A batch cannot stop to ask, so it starts at what it did without an
        // answer; the report names every zone a file lost.
        if self.write_options.zones.save == ZoneSave::Ask {
            self.write_options.zones.save = ZoneSave::Lose;
        }
        self
    }
}

/// State for the Batch convert dialog (sidebar selection, or File -> Batch
/// convert...). Inputs are resolved before the dialog opens.
/// "Export workbook": which open tabs go into one .xlsx, and under what
/// sheet names. Names are seeded from the tab labels and editable, because a
/// tab label can be long, duplicated, or carry characters Excel refuses.
/// "Open URL": the address being typed, the in-flight download, and the
/// redirect question if the download ended up somewhere else.
pub(crate) struct OpenUrlState {
    pub(crate) url: String,
    pub(crate) error: Option<String>,
    pub(crate) running: bool,
    pub(crate) slot: crate::app::dialogs::open_url::UrlSlot,
    /// Set when the download was redirected and the user asked to be told.
    /// The file is already on disk; only opening it is pending.
    pub(crate) pending_redirect: Option<octa::cloud::FetchOutcome>,
}

/// Draft state for the "Save SQL snippet" dialog: the editable name and
/// description plus the captured query text.
pub(crate) struct SqlSnippetDraft {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) query: String,
}

/// Draft state for the "Save chat prompt" dialog: the editable name and
/// description plus the captured prompt body. Mirrors [`SqlSnippetDraft`].
pub(crate) struct ChatPromptDraft {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) text: String,
}

/// Which family of time calculation the dialog is configured for. Maps onto
/// the variants of [`octa::data::time_calc::TimeCalcOp`] when the user applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimeCalcKind {
    Difference,
    WorkingDays,
    DurationBetween,
    AddSubtract,
    AddDuration,
    ConvertDuration,
    DurationToNumber,
    NumberToDuration,
    Extract,
    UnixConvert,
    ConvertTimezone,
}

/// Live state for the "Date/Time calculation" dialog. Mirrors the inputs the
/// dialog collects; on Apply it builds a `TimeCalcOp` and materialises a new
/// column (see `dialogs::time_calc`).
#[derive(Debug, Clone)]
pub(crate) struct TimeCalcDialog {
    pub(crate) kind: TimeCalcKind,
    /// Unit for Difference / AddSubtract.
    pub(crate) unit: octa::data::time_calc::TimeUnit,
    /// Source / target units for ConvertDuration.
    pub(crate) from_unit: octa::data::time_calc::TimeUnit,
    pub(crate) to_unit: octa::data::time_calc::TimeUnit,
    /// Signed amount buffer for AddSubtract.
    pub(crate) amount_buf: String,
    /// Component for Extract.
    pub(crate) component: octa::data::time_calc::DateComponent,
    /// Direction + epoch precision for UnixConvert.
    pub(crate) unix_direction: octa::data::time_calc::UnixDirection,
    pub(crate) unix_unit: octa::data::time_calc::UnixUnit,
    /// Primary input column index.
    pub(crate) col_a: usize,
    /// Second input column index (Difference only).
    pub(crate) col_b: usize,
    /// The first / second input is today's date instead of a column (an age
    /// is today minus the date of birth). Read only by the kinds that take
    /// two dates, see `takes_today`.
    pub(crate) a_today: bool,
    pub(crate) b_today: bool,
    /// New column name buffer.
    pub(crate) new_name: String,
    /// 1-indexed insert-position buffer.
    pub(crate) insert_at_text: String,
    /// Source and target zones for ConvertTimezone. Octa datetimes carry no
    /// zone, so the source cannot be detected and has to be stated.
    pub(crate) tz_from: chrono_tz::Tz,
    pub(crate) tz_to: chrono_tz::Tz,
    /// Filter text shared by both zone pickers. There are 597 IANA zones, which
    /// is far too many to scroll through.
    pub(crate) tz_filter: String,
    /// WorkingDays: the days of the week off (Monday first), whether the
    /// first and the last day both count, and the holidays as typed.
    pub(crate) days_off: [bool; 7],
    pub(crate) both_ends: bool,
    pub(crate) holidays_buf: String,
    /// DurationBetween: an end time before the start is on the next day.
    pub(crate) next_day: bool,
    /// AddDuration: add `duration_buf` instead of the second column.
    pub(crate) fixed_amount: bool,
    pub(crate) duration_buf: String,
}
