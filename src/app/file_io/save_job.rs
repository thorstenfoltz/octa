//! Save a big table without stopping the window: a worker writes the file
//! while the window thread hands it the rows a slice at a time. For CSV, TSV
//! and Parquet, whose writers take rows in batches, the only copies of the
//! table are the few slices in flight (a whole copy of a five-million-row
//! table is gigabytes). Every other format's writer wants the whole table,
//! so the worker puts the slices back together first ([`JobWriter::Whole`]):
//! one copy, held by the worker, while the window goes on. The copies a save
//! makes before it writes (the earlier version, a backup) are the worker's
//! too ([`PreStep`]). A save into the workbook a sheet was read from writes
//! only its changed cells ([`JobWriter::Patch`]) and is handed no rows.
//!
//! ponytail: `Whole` holds a full copy of the table while it writes. A
//! writer per format that takes rows in batches (xlsx has a constant-memory
//! mode) would remove it, format by format.

use std::collections::HashMap;

use eframe::egui;
use octa::data::sheet_origin::SheetPatch;
use octa::data::{ColumnInfo, DataTable, MarkColor, MarkKey};
use octa::formats::SliceFormat;
use octa::formats::write_options::WriteOptions;
use octa::formats::xlsx_patch;
use octa::i18n::t;

use super::save::{SaveBack, WrittenSave};
use crate::app::pushdown::{ServerTask, spawn_local_fallible};
use crate::app::slice_feed::{Reshape, RowsStamp, SliceFeed};
use crate::app::state::OctaApp;

/// How a background save writes the slices it is handed.
pub(crate) enum JobWriter {
    /// CSV, TSV or Parquet, written a slice at a time.
    Slices(SliceFormat),
    /// Any other format: the slices are put back together and the format's
    /// own writer (by registry name) writes the whole table.
    Whole {
        reader: String,
        opts: Box<WriteOptions>,
        carry: Carry,
    },
    /// The changed cells, written into the workbook the tab was read from
    /// (`formats::xlsx_patch`). Its rewrite of the sheet is the slow part: an
    /// 8 MB sheet took 2.3 s, which used to freeze the window.
    Patch(SheetPatch),
}

impl From<SliceFormat> for JobWriter {
    fn from(format: SliceFormat) -> Self {
        Self::Slices(format)
    }
}

/// What a whole-table writer reads besides the rows, which the slices do not
/// carry. A copy gets none of it, as a synchronous copy never did.
#[derive(Default)]
pub(crate) struct Carry {
    pub(crate) marks: HashMap<MarkKey, MarkColor>,
    /// Without the formulas of edited cells: there the typed value wins.
    pub(crate) formulas: HashMap<(usize, usize), String>,
    pub(crate) structural_changes: bool,
    pub(crate) source_path: Option<String>,
    pub(crate) format_name: Option<String>,
}

impl Carry {
    /// What a save of `table` itself (not a copy of it) carries.
    pub(crate) fn of(table: &DataTable) -> Self {
        Self {
            marks: table.marks.clone(),
            formulas: table
                .formulas
                .iter()
                .filter(|(k, _)| !table.edits.contains_key(k))
                .map(|(k, v)| (*k, v.clone()))
                .collect(),
            structural_changes: table.structural_changes,
            source_path: table.source_path.clone(),
            format_name: table.format_name.clone(),
        }
    }
}

impl JobWriter {
    fn write(
        self,
        path: &std::path::Path,
        columns: Vec<ColumnInfo>,
        slices: impl Iterator<Item = anyhow::Result<DataTable>>,
    ) -> anyhow::Result<()> {
        match self {
            Self::Slices(format) => octa::formats::write_slices(path, &format, &columns, slices),
            Self::Whole {
                reader,
                opts,
                carry,
            } => {
                let mut table = DataTable::empty();
                table.columns = columns;
                for slice in slices {
                    table.rows.append(&mut slice?.rows);
                }
                table.marks = carry.marks;
                table.formulas = carry.formulas;
                table.structural_changes = carry.structural_changes;
                table.source_path = carry.source_path;
                table.format_name = carry.format_name;
                let registry = octa::formats::FormatRegistry::new();
                let writer = registry.reader_by_name(&reader).ok_or_else(|| {
                    anyhow::anyhow!(
                        octa::i18n::t("msg.write_unsupported")
                            .replace("{format}", &reader.to_string())
                    )
                })?;
                writer.write_file_with_options(path, &table, &opts)
            }
            Self::Patch(patch) => xlsx_patch::apply(path, &patch),
        }
    }
}

/// Why a write stopped before it replaced anything.
enum Refused {
    Charset(octa::formats::charset::Refusal),
    Workbook(xlsx_patch::Refusal),
}

/// A copy a save makes of the file it is about to replace, before writing.
/// A failed one stops the save: the user asked for a way back and would not
/// have one.
pub(crate) enum PreStep {
    /// `backup_existing_file` beside the file.
    Backup(std::path::PathBuf),
    /// Keep earlier versions.
    KeepVersion {
        store: octa::file_versions::Store,
        target: std::path::PathBuf,
        limits: octa::file_versions::Limits,
    },
}

impl PreStep {
    pub(crate) fn run(&self) -> Result<(), String> {
        match self {
            Self::Backup(path) => octa::formats::backup_existing_file(path)
                .map(|_| ())
                .map_err(|e| {
                    octa::i18n::t("msg.backup_failed").replace("{error}", &format!("{e:#}"))
                }),
            Self::KeepVersion {
                store,
                target,
                limits,
            } => octa::file_versions::keep(store, target, *limits)
                .map(|_| ())
                .map_err(|e| {
                    octa::i18n::t("msg.keep_version_failed").replace("{error}", &format!("{e:#}"))
                }),
        }
    }
}

/// What a save does around its write: [`PreStep`]s first, then what it owes
/// a zip or a compressed original ([`SaveBack`]).
#[derive(Default)]
pub(crate) struct Steps {
    pub(crate) before: Vec<PreStep>,
    pub(crate) back: Option<SaveBack>,
}

/// What to do once a save started from the close or exit question worked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AfterSave {
    CloseTab,
    Exit,
}

/// How a save ended.
pub(crate) enum Outcome {
    /// Written; `back` is what the save owed a zip or a compressed original.
    /// `table_changed`: the tab's table changed after its last row was handed
    /// over, so the file holds the table as it was and the tab is not touched.
    Done {
        back: Option<Result<(), String>>,
        table_changed: bool,
    },
    Failed(String),
    /// The table changed before every row was handed over: stopped, and the
    /// file was not replaced.
    Changed,
    /// The write stopped because the data does not fit; nothing was replaced.
    Refused(octa::formats::charset::Refusal),
    /// The workbook cannot take the cells (a shared formula, a filled cell
    /// where a row goes, ...); nothing was replaced.
    WorkbookRefused(xlsx_patch::Refusal),
}

/// A save whose rows are still being written.
pub(crate) struct SaveJob {
    pub(crate) save: WrittenSave,
    /// Upload the file to its cloud object once written (a plain Save of a
    /// cloud tab).
    pub(crate) upload: bool,
    /// Close the tab or exit once the save worked (the close question).
    pub(crate) then: Option<AfterSave>,
    /// The save backs up a file the assistant changed; the tab's flag is
    /// cleared once it worked.
    pub(crate) assistant_backup: bool,
    /// A save into the workbook: the cells written, the tab's baseline once
    /// they landed.
    pub(crate) patch: Option<SheetPatch>,
    /// Started by auto-save, which never asks: a refusal only says so.
    pub(crate) automatic: bool,
    /// What [`TabState::take_server_link`] gave: a database tab moving onto
    /// this file. It goes back when the file was not written.
    pub(crate) server: Option<crate::app::state::ServerLink>,
    feed: SliceFeed,
    task: ServerTask<Result<Option<Result<(), String>>, Refused>>,
    stamp: RowsStamp,
}

impl SaveJob {
    /// Start writing `rows` of `table` (all of them when `None`), changed by
    /// `reshape`, with `steps` around the write.
    pub(crate) fn start(
        table: &DataTable,
        rows: Option<Vec<usize>>,
        writer: impl Into<JobWriter>,
        reshape: Reshape,
        steps: Steps,
        save: WrittenSave,
        slice_rows: usize,
    ) -> Self {
        let columns = reshape.columns(&table.columns);
        let (mut feed, rx) = SliceFeed::new(table, rows, reshape, slice_rows);
        let path = save.path.clone();
        let writer = writer.into();
        if matches!(writer, JobWriter::Patch(_)) {
            // No rows to hand over, so the end goes now: the worker does not
            // wait for rows, and a change to the table must not report a
            // write as stopped that goes on.
            feed.feed(table);
        }
        let task = spawn_local_fallible(move || {
            for step in &steps.before {
                step.run().map_err(anyhow::Error::msg)?;
            }
            let slices = std::iter::from_fn(|| match rx.recv() {
                Ok(Some(slice)) => Some(Ok(slice)),
                Ok(None) => None,
                // The job was dropped: its tab closed or its table changed.
                Err(_) => Some(Err(anyhow::anyhow!(octa::i18n::t("errs.save_stopped")))),
            });
            match writer.write(&path, columns, slices) {
                Ok(()) => Ok(Ok(steps.back.map(|b| b.run(&path)))),
                Err(e) => {
                    if let Some(r) = octa::formats::charset::Refusal::of(&e) {
                        return Ok(Err(Refused::Charset(r)));
                    }
                    match e.downcast_ref::<xlsx_patch::Refusal>() {
                        Some(r) => Ok(Err(Refused::Workbook(r.clone()))),
                        None => Err(e),
                    }
                }
            }
        });
        Self {
            save,
            upload: false,
            then: None,
            assistant_backup: false,
            patch: None,
            automatic: false,
            server: None,
            feed,
            task,
            stamp: RowsStamp::of(table),
        }
    }

    /// Hand the worker what it has room for; `None` while it is writing.
    pub(crate) fn step(&mut self, table: &DataTable) -> Option<Outcome> {
        let table_changed = self.stamp != RowsStamp::of(table);
        if table_changed && self.feed.tx.is_some() {
            return Some(Outcome::Changed);
        }
        if !table_changed {
            self.feed.feed(table);
        }
        Some(match self.task.poll_result()? {
            Ok(Ok(back)) => Outcome::Done {
                back,
                table_changed,
            },
            Ok(Err(Refused::Charset(r))) => Outcome::Refused(r),
            Ok(Err(Refused::Workbook(r))) => Outcome::WorkbookRefused(r),
            Err(e) => Outcome::Failed(e),
        })
    }

    /// The file being written, by name.
    pub(crate) fn file_name(&self) -> String {
        self.save
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    /// Whether the worker has stopped, for waiting on it at exit.
    fn worker_finished(&self) -> bool {
        self.task
            .load
            .finished
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

impl OctaApp {
    /// At exit: stop every running save and give its worker a moment to
    /// remove its temp file, which would otherwise stay beside the user's file
    /// as a hidden copy of up to the whole table. A save that already had all
    /// its rows finishes; any other leaves its file as it was.
    pub(crate) fn stop_save_jobs(&mut self) {
        let mut jobs: Vec<SaveJob> = self
            .tabs
            .iter_mut()
            .filter_map(|t| t.saving.take())
            .collect();
        for job in &mut jobs {
            job.feed.tx = None;
        }
        // Dropping a large tab's Save As interrupts its query.
        let exports: Vec<_> = self
            .tabs
            .iter_mut()
            .filter_map(|t| t.large_export.take())
            .map(|j| j.task_load())
            .collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while (jobs.iter().any(|j| !j.worker_finished())
            || exports
                .iter()
                .any(|f| !f.load(std::sync::atomic::Ordering::Acquire)))
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Feed every running save and land the ones that finished. Every frame.
    pub(crate) fn drive_save_jobs(&mut self, ctx: &egui::Context) {
        let now = std::time::Instant::now;
        let mut close = Vec::new();
        for idx in 0..self.tabs.len() {
            let tab = &mut self.tabs[idx];
            let Some(job) = tab.saving.as_mut() else {
                continue;
            };
            let Some(outcome) = job.step(&tab.table) else {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                continue;
            };
            let mut job = tab.saving.take().expect("borrowed above");
            let name = job.file_name();
            // Not for `Changed`: the rows it names may have moved.
            if matches!(outcome, Outcome::Refused(_) | Outcome::Failed(_))
                && job.stamp == RowsStamp::of(&tab.table)
            {
                tab.put_server_link(job.server.take());
            }
            match outcome {
                Outcome::Changed => {
                    self.status_message =
                        Some((t("saving.stopped").replace("{name}", &name), now()));
                    self.forget_upload(&job.save.path);
                }
                Outcome::Refused(refusal) => {
                    // The upload waits for the retry; Cancel drops it.
                    self.write_refusal = Some(crate::app::state::WriteRefusal {
                        tab: self.tabs[idx].id,
                        path: job.save.path.clone(),
                        mode: job.save.mode,
                        choice: job.save.choice,
                        fwf: job.save.fwf.clone(),
                        decisions: job.save.decisions,
                        fix: job.save.fix,
                        refusal,
                    });
                }
                Outcome::WorkbookRefused(r) => {
                    self.workbook_refused(idx, &job.save.path, &r, job.automatic);
                }
                Outcome::Failed(e) => {
                    self.status_message = Some((
                        octa::i18n::t("msg.save_failed").replace("{error}", &e.to_string()),
                        now(),
                    ));
                    self.forget_upload(&job.save.path);
                }
                Outcome::Done {
                    table_changed: true,
                    ..
                } => {
                    self.say_success(
                        octa::i18n::t("msg.saved_to")
                            .replace("{path}", &job.save.path.display().to_string()),
                    );
                    // The file is whole; only the tab moved on meanwhile.
                    self.upload_saved_copy(&job.save.path);
                }
                Outcome::Done { back, .. } => {
                    let path = job.save.path.clone();
                    if job.assistant_backup {
                        self.tabs[idx].assistant_modified = false;
                    }
                    match &job.patch {
                        Some(patch) => self.finish_workbook_save(idx, &path, patch, back),
                        None => self.finish_table_save(idx, job.save, None, back),
                    }
                    if job.upload {
                        self.maybe_upload_cloud(idx, &path, false);
                    }
                    // Closing waits for the save to have worked, as it did
                    // when the close question saved while the window waited.
                    if !self.tabs[idx].is_modified() {
                        match job.then {
                            Some(AfterSave::CloseTab) => close.push(idx),
                            Some(AfterSave::Exit) => self.next_exit_tab(ctx),
                            None => {}
                        }
                    }
                }
            }
        }
        // Highest index first, so closing one does not shift the next.
        for idx in close.into_iter().rev() {
            self.close_tab(idx);
        }
    }
}

#[cfg(test)]
#[path = "save_job_tests.rs"]
mod tests;
