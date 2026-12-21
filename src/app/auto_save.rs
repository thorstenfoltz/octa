//! Auto-save: periodically write modified, file-backed tabs to disk.
//!
//! Driven once per frame by [`OctaApp::drive_auto_save`] from the update loop.
//! When enabled and the configured interval has elapsed, every *eligible* tab is
//! written through the normal save path. Ineligibility (no file on disk, a cloud
//! tab with writing off, a save that would pop a prompt, or a tab being edited
//! right now) is handled by skipping that tab silently, so the timer never
//! interrupts the user with a dialog. See the batch design doc for the rules.

use eframe::egui;

use super::state::{OctaApp, TabState};
use octa::data::CellValue;

impl OctaApp {
    /// Per-frame auto-save tick. Cheap when disabled or the interval has not yet
    /// elapsed (a single `Instant::elapsed` comparison).
    pub(crate) fn drive_auto_save(&mut self, _ctx: &egui::Context) {
        if !self.settings.auto_save_enabled {
            return;
        }
        let interval = std::time::Duration::from_secs(
            self.settings.auto_save_interval_minutes.max(1) as u64 * 60,
        );
        if self.last_auto_save.elapsed() < interval {
            return;
        }
        self.last_auto_save = std::time::Instant::now();
        self.run_auto_save_pass();
    }

    /// Save every eligible tab. Returns nothing; sets a status note only when at
    /// least one file was written.
    fn run_auto_save_pass(&mut self) {
        let mut saved = 0usize;
        let mut failed = None;
        for idx in 0..self.tabs.len() {
            if !self.tab_is_auto_saveable(idx) {
                continue;
            }
            // Reuse the normal per-tab save (full table, never the filtered
            // view; also handles the cloud upload). It may set its own
            // "Saved to ..." status; we overwrite it with the aggregate note
            // below. Eligibility already excluded the cloud-writes-off case, so
            // `save_tab`'s early return never fires here.
            self.saving_automatically = true;
            self.save_tab(idx);
            self.saving_automatically = false;
            let tab = &self.tabs[idx];
            if tab.saving.is_some() || !(tab.is_modified() || tab.raw_content_modified) {
                saved += 1;
            } else {
                failed = self.status_message.take();
            }
        }
        // A save that did not work says why, whatever else was saved: counting
        // it as done hid a full disk until the next manual save.
        if failed.is_some() {
            self.status_message = failed;
        } else if saved > 0 {
            self.status_message = Some((
                octa::i18n::t("auto_save.done").replace("{n}", &saved.to_string()),
                std::time::Instant::now(),
            ));
        }
    }

    /// Whether tab `idx` can be auto-saved right now without prompting the user
    /// or losing data. Mirrors the eligibility rules in the design doc.
    pub(crate) fn tab_is_auto_saveable(&self, idx: usize) -> bool {
        let Some(tab) = self.tabs.get(idx) else {
            return false;
        };
        // Must be a real file on disk with unsaved changes.
        if tab.table.source_path.is_none() {
            return false;
        }
        if !(tab.is_modified() || tab.raw_content_modified) {
            return false;
        }
        // Still being written by an earlier save.
        if tab.saving.is_some() {
            return false;
        }
        // Cloud tab with writing turned off (globally or per connection): the
        // manual save would just toast a "writes disabled" message, so skip
        // silently.
        if !self.cloud_tab_writable(idx) {
            return false;
        }
        let into_workbook = tab.table.source_path.as_ref().is_some_and(|path| {
            crate::app::file_io::workbook_save::saves_into_workbook(tab, std::path::Path::new(path))
        });
        // A read-only format (SAS, HDF5, ...) can't be written, so a save would
        // only toast an error every tick. Raw-text edits still save (they write
        // the buffer directly, bypassing the reader), so only gate table edits.
        // A folder format is left alone too: each save of a Lance dataset stores
        // the whole table again as a new version, which on a timer fills the disk.
        // An `.xls` is read but written only as `.xlsx`, which needs a new name,
        // so a save would raise Save As. An `.xlsm` read as a sheet is saved
        // into itself.
        if !tab.saves_text()
            && let Some(path) = tab.table.source_path.as_ref()
            && let Some(reader) = self.registry.reader_for_path(std::path::Path::new(path))
            && (!reader.supports_write()
                || reader.writes_a_folder()
                || (!octa::formats::writes_ending(reader, std::path::Path::new(path))
                    && !into_workbook))
        {
            return false;
        }
        // A display-rounding format would pop the "save rounded values?" prompt.
        // A save into a workbook writes the values as they are and never asks.
        if !into_workbook
            && tab
                .column_number_formats
                .values()
                .any(|f| f.rounds_values())
        {
            return false;
        }
        // An `.xlsx` tab carrying colours, frozen columns or number formats
        // would pop the "include formatting?" prompt.
        if let Some(path) = tab.table.source_path.as_ref()
            && self.save_would_ask_about_style(idx, std::path::Path::new(path))
        {
            return false;
        }
        // A time zone the file cannot hold would raise its question.
        if let Some(path) = tab.table.source_path.as_ref()
            && self.save_would_ask_about_zones(idx, std::path::Path::new(path))
        {
            return false;
        }
        // So would a value the file would leave empty.
        if let Some(path) = tab.table.source_path.as_ref()
            && self.save_would_ask_about_emptied(idx, std::path::Path::new(path))
        {
            return false;
        }
        // A database schema change (added/removed columns vs the on-disk table)
        // would pop the schema-change confirm. Non-schema DB edits save fine.
        if let Some(meta) = tab.table.db_meta.as_ref() {
            let cur: Vec<&str> = tab.table.columns.iter().map(|c| c.name.as_str()).collect();
            let orig: Vec<&str> = meta.original_columns.iter().map(|s| s.as_str()).collect();
            if cur != orig {
                return false;
            }
        }
        // A file in a legacy character set that now holds a character the
        // set cannot store: the save would stop and raise the refusal window.
        if tab.save_would_refuse() {
            return false;
        }
        // Do not commit a half-typed cell: skip a tab being edited this instant
        // (it saves on the next tick once the edit is committed).
        if tab.table_state.editing_cell.is_some() {
            return false;
        }
        // Something else rewrote the file: the manual save would raise the
        // overwrite prompt, and a timer has no business popping a modal the
        // user did not ask for. Skipping leaves the tab modified, so the
        // question is put when they next save by hand.
        if self.source_changed_on_disk(idx) {
            return false;
        }
        true
    }
}

impl TabState {
    /// A save in place would stop to list characters the file's own
    /// character set cannot store. Only a legacy set read from a text
    /// format can refuse, so every other tab answers at once.
    pub(crate) fn save_would_refuse(&self) -> bool {
        let raw = self.raw_content.as_deref().filter(|_| self.saves_text());
        // The set `raw_text_bytes` writes in: the file's own for a text
        // format, else the one XML or HTML declares.
        let target = if self.reads_as_text() {
            self.table
                .source_charset
                .and_then(|cs| octa::formats::charset::Target::new(cs, false).ok())
        } else {
            raw.and_then(octa::formats::charset::declared_target)
        };
        let Some(target) = target.filter(|t| !t.is_unicode()) else {
            return false;
        };
        let fits = |s: &str| s.is_ascii() || s.chars().all(|c| target.fits(c));
        if let Some(text) = raw {
            return !fits(text);
        }
        let t = &self.table;
        !t.columns.iter().all(|c| fits(&c.name))
            || (0..t.row_count()).any(|r| {
                (0..t.col_count())
                    .any(|c| matches!(t.get(r, c), Some(CellValue::String(s)) if !fits(s)))
            })
    }
}

#[cfg(test)]
#[path = "auto_save_tests.rs"]
mod tests;
