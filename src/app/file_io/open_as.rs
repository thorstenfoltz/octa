//! "Open as..." / "Reopen as...": re-read a file through an explicitly chosen
//! reader (for files whose extension lies). Split out of `file_io/mod.rs`.

use crate::app::state::OctaApp;
use octa::data::DataTable;

impl OctaApp {
    /// Re-read the active tab's file through the reader named `reader_name`
    /// (one of the `FormatRegistry` names: "JSON", "CSV", "Text", ...),
    /// replacing the tab's content in place. This is how a mislabelled file
    /// gets opened with the reader that actually understands it: a `.log` that
    /// is really JSON re-reads as a JSON tree instead of plain text.
    ///
    /// The file is re-read from disk, so any unsaved in-memory edits on this
    /// tab are discarded. No-op when the tab has no file behind it.
    pub(crate) fn reopen_active_as(&mut self, reader_name: &str) {
        let Some(path) = self.tabs[self.active_tab].table.source_path.clone() else {
            self.status_message =
                Some((octa::i18n::t("open_as.no_file"), std::time::Instant::now()));
            return;
        };
        self.read_into_active_tab_as(std::path::PathBuf::from(path), reader_name);
    }

    /// **File -> Open as...**: pick one or more files and read them all through
    /// the chosen reader, a tab each. These files are not open yet, so the
    /// picker is deliberately unfiltered: the whole point is to reach a file
    /// whose extension Octa would otherwise route to the wrong reader (a `.log`
    /// that is really JSON) or not list at all.
    pub(crate) fn open_files_as(&mut self, reader_name: &'static str) {
        let Some(paths) = rfd::FileDialog::new()
            .add_filter(octa::i18n::t("msg.filter_all_files"), &["*"])
            .pick_files()
        else {
            return;
        };
        for path in paths {
            // One tab per file, except that a blank tab is reused rather than
            // left stranded (same rule as every other open path).
            self.blank_or_new_tab();
            self.read_into_active_tab_as(path, reader_name);
        }
    }

    /// Read `path` through the reader named `reader_name` into the active tab.
    /// Shared by **File -> Open as...** (a file that is not open yet) and
    /// **View -> Reopen as...** (the file already in this tab).
    fn read_into_active_tab_as(&mut self, path: std::path::PathBuf, reader_name: &str) {
        // Read before touching the tab, so a failed parse leaves the current
        // content untouched. The registry borrow ends with this `match`.
        let Some(reader) = self.registry.reader_by_name(reader_name) else {
            self.status_message = Some((
                octa::i18n::t("open_as.no_reader"),
                std::time::Instant::now(),
            ));
            return;
        };
        // A chosen reader can be a multi-table one - a SQL dump is the reason
        // this branch exists - and `read_file` would silently hand back only
        // its first table. Route those through the same picker every other
        // multi-table source uses; the picked table lands in this tab when it
        // is blank and in a new one otherwise, which is the rule everywhere
        // else and leaves the file you were reading still open.
        let read = match reader.list_tables(&path) {
            Ok(Some(tables)) if tables.len() > 1 => {
                self.pending_table_picker = Some(octa::ui::table_picker::TablePickerState {
                    path,
                    format_name: reader.name().to_string(),
                    tables,
                    selected: 0,
                    ticked: Default::default(),
                    visible_rows: self.settings.table_picker_visible_rows,
                });
                return;
            }
            Ok(Some(tables)) if tables.len() == 1 => reader.read_table(&path, &tables[0].name),
            _ => reader.read_file(&path),
        };
        self.place_read_in_active_tab(path, read);
    }

    /// Put a table read for the active tab's file into that tab, or report
    /// why the read failed. Blanks the tab first so `apply_loaded_table`
    /// reuses it.
    pub(crate) fn place_read_in_active_tab(
        &mut self,
        path: std::path::PathBuf,
        read: anyhow::Result<DataTable>,
    ) {
        match read {
            Ok(table) => {
                // `apply_loaded_table` spills into a new tab unless the active
                // one is empty and unmodified. The tab we want is the one we are
                // standing on, so blank it first to make it reuse that tab.
                self.tabs[self.active_tab].table = DataTable::empty();
                self.tabs[self.active_tab].raw_content_modified = false;
                self.apply_loaded_table(path, table);
            }
            Err(e) => {
                self.status_message = Some((
                    format!("{}: {e:#}", octa::i18n::t("open_as.failed")),
                    std::time::Instant::now(),
                ));
            }
        }
    }

    /// View > Reopen as > Character set: read the active tab's file again in
    /// the character set `id` (from `charset::CHARSETS`).
    pub(crate) fn reopen_active_with_charset(&mut self, id: &str) {
        let tab = &self.tabs[self.active_tab];
        let (Some(path), Some(format)) =
            (tab.table.source_path.clone(), tab.table.format_name.clone())
        else {
            return;
        };
        let Some(enc) = octa::formats::charset::encoding_for(id) else {
            return;
        };
        let path = std::path::PathBuf::from(path);
        let read = match format.as_str() {
            "CSV" => octa::formats::csv_reader::read_delimited_auto(&path, None, "CSV", Some(enc)),
            "TSV" => {
                octa::formats::csv_reader::read_delimited_auto(&path, Some(b'\t'), "TSV", Some(enc))
            }
            "Fixed-Width" => octa::formats::fwf_reader::read_file_as(&path, Some(enc)),
            "Text" => octa::formats::text_reader::read_file_as(&path, Some(enc)),
            _ => return,
        };
        self.place_read_in_active_tab(path, read);
    }
}
