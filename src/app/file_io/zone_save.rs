//! A save to a format that cannot hold a time zone asks what becomes of it
//! (`data::zone_save` has the three ways, `dialogs::zone_save` the window),
//! unless Settings holds a standing answer. Losing the zone or giving it a
//! column of its own changes the tab too when the tab stands for the file;
//! as text only the file differs, so the tab keeps its dates and times.

use std::path::Path;

use octa::data::zone_save::{OffsetFix, ZoneFix, ZoneSave, zoned_columns};
use octa::data::{ColumnInfo, DataTable, sheet_origin};

use super::workbook_save::saves_into_workbook;
use crate::app::state::{OctaApp, SaveMode, ZoneAnswer, ZoneSaveOf, ZoneSavePrompt};

/// The question is up; the save goes on once it is answered.
pub(super) struct Asked;

impl OctaApp {
    /// Whether what is written to `path` has no place for a time zone. No for
    /// a path Octa cannot write: the save says that itself.
    pub(crate) fn loses_zones(&self, path: &Path) -> bool {
        self.registry
            .reader_for_path(path)
            .is_some_and(|r| r.supports_write() && !r.keeps_time_zones())
    }

    /// Whether what is written to `path` types dates, so an offset in a cell's
    /// text has to be settled first.
    pub(crate) fn types_dates(&self, path: &Path) -> bool {
        self.registry
            .reader_for_path(path)
            .is_some_and(|r| r.supports_write() && r.types_dates())
    }

    /// What a save of tab `tab_idx` to `path` does with offsets in the text of
    /// its cells, the columns it then writes, and which of those lose a zone.
    fn zones_at_stake(
        &self,
        tab_idx: usize,
        path: &Path,
        mode: SaveMode,
    ) -> (OffsetFix, Vec<ColumnInfo>, Vec<usize>) {
        let tab = &self.tabs[tab_idx];
        let mut offsets = OffsetFix::default();
        let mut columns = tab.table.columns.clone();
        if tab.saves_text() {
            return (offsets, columns, Vec::new());
        }
        // Into its own workbook an untouched column stays as the sheet has it.
        if mode == SaveMode::Rebase && saves_into_workbook(tab, path) {
            return (offsets, columns, sheet_origin::zones_to_settle(&tab.table));
        }
        if self.types_dates(path) {
            offsets = OffsetFix::of(&tab.table);
            offsets.set_types(&mut columns);
        }
        let cols = if self.loses_zones(path) {
            zoned_columns(&columns)
        } else {
            Vec::new()
        };
        (offsets, columns, cols)
    }

    /// The standing answer for `cols`; `None` while it is to ask.
    fn zone_default(&self, cols: &[usize], columns: &[ColumnInfo]) -> Option<ZoneFix> {
        let zones = &self.settings.write_options.zones;
        (zones.save != ZoneSave::Ask)
            .then(|| ZoneFix::new(zones.save, cols.to_vec(), columns, &zones.column_ending))
    }

    /// What the user said before about this tab and file, else what Settings
    /// says; `None` when the save has to ask.
    fn zone_fix(
        &self,
        tab_idx: usize,
        path: &Path,
        cols: &[usize],
        columns: &[ColumnInfo],
    ) -> Option<ZoneFix> {
        let tab = &self.tabs[tab_idx];
        if let Some(answer) = tab.zone_answer.as_ref().filter(|a| a.path == path) {
            if answer.fix.cols == cols {
                return Some(answer.fix.clone());
            }
            // Text needs no names, so it holds for a column added since.
            if answer.fix.way == ZoneSave::Text {
                return Some(ZoneFix::new(ZoneSave::Text, cols.to_vec(), columns, ""));
            }
        }
        self.zone_default(cols, columns)
    }

    /// Whether a save in place would stop for the question, which auto-save
    /// must never do.
    pub(crate) fn save_would_ask_about_zones(&self, tab_idx: usize, path: &Path) -> bool {
        let (_, columns, cols) = self.zones_at_stake(tab_idx, path, SaveMode::Rebase);
        !cols.is_empty() && self.zone_fix(tab_idx, path, &cols, &columns).is_none()
    }

    /// Settle the time zones of a save before it writes. `Ok` holds what the
    /// written copy still needs; a tab that stands for the file has had its
    /// own table changed already, as one step the user can undo.
    pub(super) fn settle_zones(
        &mut self,
        tab_idx: usize,
        path: &Path,
        mode: SaveMode,
    ) -> Result<Option<ZoneFix>, Asked> {
        let (offsets, columns, cols) = self.zones_at_stake(tab_idx, path, mode);
        if cols.is_empty() && offsets.is_empty() {
            return Ok(None);
        }
        let fix = if cols.is_empty() {
            Some(ZoneFix::new(ZoneSave::Lose, cols, &columns, ""))
        } else {
            self.zone_fix(tab_idx, path, &cols, &columns)
        };
        let Some(fix) = fix else {
            let tab = self.tabs[tab_idx].id;
            self.ask_about_zones(ZoneSaveOf::Tab { tab, mode }, path.to_path_buf());
            return Err(Asked);
        };
        let fix = ZoneFix { offsets, ..fix };
        if mode != SaveMode::Rebase || fix.way == ZoneSave::Text {
            return Ok(Some(fix));
        }
        let tab = &mut self.tabs[tab_idx];
        fix.apply_undoable(&mut tab.table);
        tab.filter_dirty = true;
        // Carried out: after an undo the next save asks afresh.
        tab.zone_answer = None;
        Ok(None)
    }

    /// The fix for a SQL result that nobody needs to be asked about.
    pub(super) fn zones_unasked(&self, path: &Path, table: &DataTable) -> Option<ZoneFix> {
        let cols = if self.loses_zones(path) {
            zoned_columns(&table.columns)
        } else {
            Vec::new()
        };
        if cols.is_empty() {
            return Some(ZoneFix::new(ZoneSave::Lose, cols, &table.columns, ""));
        }
        self.zone_default(&cols, &table.columns)
    }

    pub(super) fn ask_about_zones(&mut self, what: ZoneSaveOf, path: std::path::PathBuf) {
        let (columns, cols) = match &what {
            ZoneSaveOf::Tab { tab, mode } => {
                let Some(idx) = self.tabs.iter().position(|t| t.id == *tab) else {
                    return;
                };
                let (_, columns, cols) = self.zones_at_stake(idx, &path, *mode);
                (columns, cols)
            }
            ZoneSaveOf::SqlResult(t) => (t.columns.clone(), zoned_columns(&t.columns)),
        };
        let ending = &self.settings.write_options.zones.column_ending;
        let names = octa::data::zone_save::suggested_names(&columns, &cols, ending);
        self.pending_zone_save = Some(ZoneSavePrompt {
            what,
            path,
            columns,
            cols,
            way: None,
            names,
            remember: false,
        });
    }

    /// Go on with the save the question stopped. `None` is Cancel.
    pub(crate) fn answer_zone_question(&mut self, way: Option<ZoneSave>) {
        let Some(prompt) = self.pending_zone_save.take() else {
            return;
        };
        let Some(way) = way else {
            self.forget_upload(&prompt.path);
            return;
        };
        if prompt.remember {
            self.settings.write_options.zones.save = way;
            self.settings.save();
        }
        let fix = ZoneFix {
            offsets: OffsetFix::default(),
            way,
            cols: prompt.cols,
            names: prompt.names.iter().map(|n| n.trim().to_string()).collect(),
        };
        let path = prompt.path;
        match prompt.what {
            ZoneSaveOf::Tab { tab, mode } => {
                // The tab can have been closed while the question was up.
                let Some(idx) = self.tabs.iter().position(|t| t.id == tab) else {
                    self.forget_upload(&path);
                    return;
                };
                self.tabs[idx].zone_answer = Some(ZoneAnswer {
                    path: path.clone(),
                    fix,
                });
                self.go_on_saving(idx, path, mode);
            }
            ZoneSaveOf::SqlResult(table) => self.write_sql_result(path, *table, Some(fix)),
        }
    }
}

#[cfg(test)]
#[path = "zone_save_tests.rs"]
mod tests;
