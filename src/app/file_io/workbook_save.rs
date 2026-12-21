//! Ctrl+S on a worksheet tab writes only what changed into the workbook
//! (`data::sheet_origin` decides what, `formats::xlsx_patch` writes it), so
//! the other sheets, formulas, charts, styles and macros stay. A change cells
//! cannot carry asks first (`dialogs::workbook_save`); auto-save never asks,
//! it leaves the tab unsaved and says why. The write runs on a worker
//! (`save_job::JobWriter::Patch`), the tab read-only until it lands.

use super::save::{SaveBack, WrittenSave, keep_version, save_target};
use super::save_job::{JobWriter, PreStep, SaveJob, Steps};
use crate::app::state::{OctaApp, SaveMode, TabState, WorkbookPrompt};
use octa::data::sheet_origin::{self, ShapeChange, SheetPatch};
use octa::formats::xlsx_patch::{self, Refusal};
use octa::i18n::t;
use std::path::Path;
use std::time::Instant;

pub(crate) enum WorkbookRoute {
    /// Not a save into a workbook: the usual writer.
    Write,
    Patch(SheetPatch),
    Ask(WorkbookPrompt),
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_own_file(tab: &TabState, path: &Path) -> bool {
    tab.table
        .source_path
        .as_deref()
        .is_some_and(|s| octa::data::same_file(Path::new(s), path))
}

/// Whether a save of `tab` to `path` goes into the workbook it was read from.
pub(crate) fn saves_into_workbook(tab: &TabState, path: &Path) -> bool {
    !tab.replace_whole_file
        && tab.table.sheet_origin.is_some()
        && matches!(ext_of(path).as_str(), "xlsx" | "xlsm")
        && is_own_file(tab, path)
}

pub(crate) fn describe_change(c: &ShapeChange) -> String {
    match c {
        ShapeChange::RowsDeleted(n) => t("wbsave.rows_deleted").replace("{n}", &n.to_string()),
        ShapeChange::RowsInserted(n) => t("wbsave.rows_inserted").replace("{n}", &n.to_string()),
        ShapeChange::ColumnsAdded(names) => {
            t("wbsave.columns_added").replace("{names}", &names.join(", "))
        }
        ShapeChange::ColumnsRemoved(names) => {
            t("wbsave.columns_removed").replace("{names}", &names.join(", "))
        }
        ShapeChange::NamesNotInFile => t("wbsave.names_not_in_file"),
        ShapeChange::HeaderChanged => t("wbsave.header_changed"),
        ShapeChange::NoBaseline => t("wbsave.no_baseline"),
    }
}

pub(crate) fn describe_refusal(r: &Refusal) -> String {
    match r {
        Refusal::NotAWorkbook => t("wbsave.not_a_workbook"),
        Refusal::Encrypted => t("wbsave.encrypted"),
        Refusal::Strict => t("wbsave.strict"),
        Refusal::NoSheet(s) => t("wbsave.no_sheet").replace("{sheet}", s),
        Refusal::SharedFormula(c) => t("wbsave.shared_formula").replace("{cell}", c),
        Refusal::Occupied(c) => t("wbsave.occupied").replace("{cell}", c),
        Refusal::TableName(c) => t("wbsave.table_name").replace("{cell}", c),
    }
}

/// Sheets in an OpenDocument file. Octa reads and writes its first only.
fn ods_sheets(path: &Path) -> usize {
    use calamine::Reader;
    calamine::open_workbook_auto(path)
        .map(|wb| wb.sheet_names().len())
        .unwrap_or(0)
}

impl OctaApp {
    /// How a save of tab `tab_idx` to `path` is written.
    pub(crate) fn workbook_route(
        &self,
        tab_idx: usize,
        path: &Path,
        mode: SaveMode,
    ) -> WorkbookRoute {
        let tab = &self.tabs[tab_idx];
        if mode != SaveMode::Rebase || tab.replace_whole_file {
            return WorkbookRoute::Write;
        }
        let ask = |reasons: Vec<String>, can_replace: bool| {
            WorkbookRoute::Ask(WorkbookPrompt {
                tab: tab.id,
                reasons,
                can_replace,
            })
        };
        if saves_into_workbook(tab, path) {
            let can_replace = ext_of(path) == "xlsx";
            return match sheet_origin::plan(&tab.table) {
                Some(Ok(patch)) => match xlsx_patch::check(path, &patch) {
                    Ok(()) => WorkbookRoute::Patch(patch),
                    Err(r) => ask(vec![describe_refusal(&r)], can_replace),
                },
                Some(Err(changes)) => {
                    ask(changes.iter().map(describe_change).collect(), can_replace)
                }
                None => WorkbookRoute::Write,
            };
        }
        if ext_of(path) == "ods" && is_own_file(tab, path) {
            let n = ods_sheets(path);
            if n > 1 {
                return ask(
                    vec![t("wbsave.ods_sheets").replace("{n}", &n.to_string())],
                    true,
                );
            }
        }
        WorkbookRoute::Write
    }

    /// The status line auto-save leaves when it would have had to ask.
    pub(crate) fn say_autosave_skipped(&mut self, path: &Path, reason: &str) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.status_message = Some((
            t("wbsave.autosave_skipped")
                .replace("{name}", &name)
                .replace("{reason}", reason),
            Instant::now(),
        ));
    }

    /// The answer "Replace the whole workbook with this table".
    pub(crate) fn replace_whole_workbook(&mut self, tab_idx: usize) {
        self.tabs[tab_idx].replace_whole_file = true;
        self.save_in_place(tab_idx);
    }

    /// Start writing `patch` into the workbook at `path` on a worker; the
    /// tab is read-only until it lands in [`Self::finish_workbook_save`].
    pub(crate) fn save_into_workbook(
        &mut self,
        tab_idx: usize,
        path: &Path,
        patch: SheetPatch,
        assistant_backup: bool,
    ) {
        let mut before = Vec::new();
        if assistant_backup {
            before.push(PreStep::Backup(save_target(&self.tabs[tab_idx], path)));
        }
        before.extend(keep_version(
            &self.settings,
            &self.tabs[tab_idx],
            &mut self.versioned_paths,
            self.saving_automatically,
            path,
        ));
        let tab = &mut self.tabs[tab_idx];
        let back = SaveBack::of(tab, path);
        let save = WrittenSave {
            path: path.to_path_buf(),
            mode: SaveMode::Rebase,
            delimited: None,
            filtered_copy: false,
            written_rows: 0,
            choice: None,
            fwf: None,
            decisions: [None; 3],
            fix: Default::default(),
        };
        let mut job = SaveJob::start(
            &tab.table,
            Some(Vec::new()),
            JobWriter::Patch(patch.clone()),
            Default::default(),
            Steps { before, back },
            save,
            1,
        );
        job.patch = Some(patch);
        job.assistant_backup = assistant_backup;
        job.automatic = self.saving_automatically;
        tab.saving = Some(job);
    }

    /// The workbook refused the cells while they were written: ask, as for a
    /// refusal found before the write, or for auto-save say why.
    pub(crate) fn workbook_refused(
        &mut self,
        tab_idx: usize,
        path: &Path,
        refusal: &Refusal,
        automatic: bool,
    ) {
        self.forget_upload(path);
        let reason = describe_refusal(refusal);
        if automatic {
            self.say_autosave_skipped(path, &reason);
        } else {
            self.pending_workbook_prompt = Some(WorkbookPrompt {
                tab: self.tabs[tab_idx].id,
                reasons: vec![reason],
                can_replace: ext_of(path) == "xlsx",
            });
        }
    }

    /// Land a save into the workbook whose write worked: the cells written
    /// become the tab's baseline. `back` is what the save owed a zip or a
    /// compressed original, already done.
    pub(crate) fn finish_workbook_save(
        &mut self,
        tab_idx: usize,
        path: &Path,
        patch: &SheetPatch,
        back: Option<Result<(), String>>,
    ) {
        let tab = &mut self.tabs[tab_idx];
        tab.table.apply_edits();
        sheet_origin::commit(&mut tab.table, patch);
        tab.table.clear_modified();
        tab.raw_content_modified = false;
        tab.file_stamp = super::file_stamp(path);
        // Other sheets of this workbook open in other tabs: nothing of theirs
        // changed, so the file changing is no reason to ask at their next save.
        let stamp = tab.file_stamp;
        for other in self.tabs.iter_mut() {
            if other
                .table
                .sheet_origin
                .as_ref()
                .is_some_and(|o| o.sheet != patch.sheet)
                && is_own_file(other, path)
            {
                other.file_stamp = stamp;
            }
        }
        self.say_success(t("msg.saved_to").replace("{path}", &path.display().to_string()));
        self.upload_saved_copy(path);
        self.after_tab_saved(tab_idx, path, false, back);
    }
}

#[cfg(test)]
#[path = "workbook_save_tests.rs"]
mod tests;
