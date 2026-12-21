//! A save to a typed file (Parquet, Arrow, ORC) asks before it leaves values
//! empty that do not fit the type of their column (`formats::emptied` finds
//! them, `dialogs::emptied_save` draws the window). What cannot ask says so
//! afterwards, in a banner.

use std::path::{Path, PathBuf};

use octa::formats::emptied::Emptied;
use octa::i18n::t;
use octa::ui::message::{BANNER_LIST_MAX, elide_list};

use crate::app::state::{EmptiedSavePrompt, OctaApp, SaveMode};
use crate::app::tabs::TabId;

impl OctaApp {
    /// The values a save of tab `tab_idx` to `path` would leave empty and the
    /// user has not agreed to yet.
    fn emptied_by_save(&self, tab_idx: usize, path: &Path, mode: SaveMode) -> Vec<Emptied> {
        let tab = &self.tabs[tab_idx];
        let Some(writer) = self.registry.reader_for_path(path) else {
            return Vec::new();
        };
        if tab.saves_text() || !writer.supports_write() {
            return Vec::new();
        }
        let mut lost = writer.emptied(&tab.table);
        // Only the rows that are written count.
        if !lost.is_empty() && matches!(mode, SaveMode::Copy { filtered: true, .. }) {
            lost = writer.emptied(&tab.table.clone_with_rows(&tab.filtered_rows));
        }
        if lost.iter().all(|l| tab.emptied_ok.contains(l)) {
            lost.clear();
        }
        lost
    }

    /// Whether a save in place would stop for the question, which auto-save
    /// must never do.
    pub(crate) fn save_would_ask_about_emptied(&self, tab_idx: usize, path: &Path) -> bool {
        !self
            .emptied_by_save(tab_idx, path, SaveMode::Rebase)
            .is_empty()
    }

    /// Put the question when the save would leave values empty. `true` means
    /// the save waits for the answer.
    pub(super) fn ask_about_emptied(
        &mut self,
        tab_idx: usize,
        path: &Path,
        mode: SaveMode,
    ) -> bool {
        let lost = self.emptied_by_save(tab_idx, path, mode);
        if lost.is_empty() {
            return false;
        }
        self.pending_emptied_save = Some(EmptiedSavePrompt {
            tab: self.tabs[tab_idx].id,
            path: path.to_path_buf(),
            mode,
            lost,
        });
        true
    }

    /// Go on with the save the question stopped, or leave it.
    pub(crate) fn answer_emptied_question(&mut self, save: bool) {
        let Some(prompt) = self.pending_emptied_save.take() else {
            return;
        };
        // The tab can have been closed while the question was up.
        let idx = self.tabs.iter().position(|t| t.id == prompt.tab);
        match idx {
            Some(idx) if save => {
                self.tabs[idx].emptied_ok = prompt.lost;
                self.go_on_saving(idx, prompt.path, prompt.mode);
            }
            _ => self.forget_upload(&prompt.path),
        }
    }

    /// Take a save up again after a question it stopped for.
    pub(super) fn go_on_saving(&mut self, idx: usize, path: PathBuf, mode: SaveMode) {
        let own = self.tabs[idx].table.source_path.as_deref().map(Path::new) == Some(&path);
        if own && mode == SaveMode::Rebase {
            self.save_own_file(idx, &path);
        } else {
            self.do_save_tab(idx, path, mode);
        }
    }

    /// A banner on the tab some files were written from, when values were left
    /// empty in them. For what writes without a question.
    pub(crate) fn warn_emptied(&mut self, tab: TabId, lost: &[Emptied]) {
        let mut columns: Vec<String> = Vec::new();
        for l in lost {
            if !columns.contains(&l.column) {
                columns.push(l.column.clone());
            }
        }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab) else {
            return;
        };
        if columns.is_empty() {
            return;
        }
        let text = t("emptied.banner").replace("{columns}", &elide_list(&columns, BANNER_LIST_MAX));
        match &mut tab.parse_error_banner {
            Some(there) if there.contains(&text) => {}
            Some(there) => *there = format!("{there}\n{text}"),
            none => *none = Some(text),
        }
    }
}

#[cfg(test)]
#[path = "emptied_save_tests.rs"]
mod tests;
