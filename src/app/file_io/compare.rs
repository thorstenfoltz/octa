//! Compare-view entry points: pick a right-side file, a git revision, or a
//! sibling tab and load it into the active tab's `compare_*` fields, then switch
//! into `ViewMode::Compare`. Split out of `file_io/mod.rs`.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::app::state::OctaApp;
use octa::data::DataTable;
use octa::formats::damage;

/// A right-hand file being read on a worker, held by the tab it is for.
pub(crate) struct RightLoad {
    /// The right side this read is for: it lands only while the tab still
    /// names it, so a read overtaken by another right side is dropped.
    path: PathBuf,
    /// The i18n key of the banner shown when the file does not read.
    failed_key: &'static str,
    rx: mpsc::Receiver<RightSide>,
}

/// What the worker read: the table (`None` when no reader takes the file)
/// and, within the raw-view size cap, the text.
pub(crate) struct RightSide {
    table: anyhow::Result<Option<DataTable>>,
    raw: Option<String>,
}

/// Read a right-hand file the way the left side was read: a `.gz` / `.zst`
/// by what it holds, the text in the character set its table found.
fn read_right_side(path: &Path, max_decompressed: u64, raw_max: Option<u64>) -> RightSide {
    let decompressed;
    let path = match octa::formats::compression::detect_codec(path) {
        Some(codec) => {
            match octa::formats::compression::decompress_to_temp(path, codec, max_decompressed) {
                Ok(tmp) => {
                    decompressed = tmp;
                    decompressed.path()
                }
                Err(e) => {
                    return RightSide {
                        table: Err(e),
                        raw: None,
                    };
                }
            }
        }
        None => path,
    };
    let registry = octa::formats::FormatRegistry::new();
    let reader = registry.reader_for_path(path);
    let table = reader.map(|r| r.read_file(path)).transpose();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let raw = if raw_max.is_none_or(|max| size <= max) {
        match &table {
            Ok(Some(t)) => super::raw_text(path, t),
            _ => super::raw_text_as(path, None, reader.map(|r| r.name())),
        }
    } else {
        None
    };
    RightSide { table, raw }
}

impl OctaApp {
    /// Trigger the "Compare with..." flow: pick a right-side file and load
    /// both raw content (for TextDiff) and a `DataTable` (for RowHashDiff)
    /// onto the active tab's `compare_*` fields. Switches the active tab
    /// into `ViewMode::Compare` on success.
    pub(crate) fn begin_compare_with(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        let mut all_exts = self.registry.all_extensions();
        for ext in &self.settings.text_mode_extensions {
            if !all_exts.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
                all_exts.push(ext.clone());
            }
        }
        let all_ext_refs: Vec<&str> = all_exts.iter().map(|s| s.as_str()).collect();
        dialog = dialog.add_filter(octa::i18n::t("msg.filter_all_supported"), &all_ext_refs);
        dialog = dialog.add_filter(octa::i18n::t("msg.filter_all_files"), &["*"]);
        let Some(path) = dialog.pick_file() else {
            return;
        };
        self.begin_compare_with_path(path);
    }

    /// Compare the active tab with the file at `path`: the second half of
    /// "Compare with...", also used by File -> Earlier versions and the
    /// folder comparison. A `.gz` / `.zst` file is compared by what it holds.
    pub(crate) fn begin_compare_with_path(&mut self, path: PathBuf) {
        self.start_right_side(path, None, "msg.compare_right_failed");
    }

    /// Switch the active tab into the Compare view and read `path` as its
    /// right side on a worker: two 20 MB Parquet files froze the window while
    /// the right one was read here. `keep` is a temporary file the read needs,
    /// dropped by the worker when it is done.
    fn start_right_side(
        &mut self,
        path: PathBuf,
        keep: Option<tempfile::NamedTempFile>,
        failed_key: &'static str,
    ) {
        let max_decompressed = self.settings.max_decompressed();
        let raw_max = (!self.settings.raw_view_max_bytes_unlimited)
            .then_some(self.settings.raw_view_max_bytes as u64);
        let (tx, rx) = mpsc::channel();
        let task = self
            .long_tasks
            .start(octa::i18n::t("msg.busy_loading_file"));
        let worker_path = path.clone();
        std::thread::spawn(move || {
            let _task = task;
            let side = read_right_side(&worker_path, max_decompressed, raw_max);
            drop(keep);
            let _ = tx.send(side);
        });

        let tab = &mut self.tabs[self.active_tab];
        tab.compare_error = None;
        tab.compare_right_path = Some(path.clone());
        tab.compare_right_label = None;
        tab.compare_right_table = None;
        tab.compare_right_raw = None;
        tab.compare_cache = None;
        // Reset column picks so the user starts from "hash every column"
        // until they pick. Without this, stale picks from a previous
        // compare would silently leak in.
        tab.compare_columns_left.clear();
        tab.compare_columns_right.clear();
        tab.compare_loading = Some(RightLoad {
            path,
            failed_key,
            rx,
        });
        tab.view_mode = octa::data::ViewMode::Compare;
    }

    /// Land every right-hand file whose read finished. Keeps repainting while
    /// one runs, so the spinner turns and the result shows the moment it is in.
    pub(crate) fn drive_compare_loads(&mut self, ctx: &eframe::egui::Context) {
        let mut waiting = false;
        for tab in &mut self.tabs {
            let Some(load) = &tab.compare_loading else {
                continue;
            };
            let side = match load.rx.try_recv() {
                Ok(side) => side,
                Err(mpsc::TryRecvError::Empty) => {
                    waiting = true;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => RightSide {
                    table: Err(anyhow::anyhow!(octa::i18n::t("gui.worker_stopped"))),
                    raw: None,
                },
            };
            let Some(load) = tab.compare_loading.take() else {
                continue;
            };
            if tab.compare_right_path.as_ref() != Some(&load.path) {
                continue;
            }
            tab.compare_right_table = match side.table {
                Ok(table) => {
                    if let Some(note) = table.as_ref().and_then(damage::note) {
                        tab.parse_error_banner = Some(note);
                    }
                    table.map(Box::new)
                }
                Err(e) => {
                    let e = damage::explained(e);
                    tab.compare_error =
                        Some(octa::i18n::t(load.failed_key).replace("{error}", &format!("{e:#}")));
                    None
                }
            };
            tab.compare_right_raw = side.raw;
            // TextDiff only makes sense when both sides have text. For two
            // binary tabular files (Parquet vs Parquet, etc.) jump straight
            // to RowHashDiff so the user doesn't see an empty diff.
            tab.compare_mode = if tab.raw_content.is_some() && tab.compare_right_raw.is_some() {
                octa::data::CompareMode::TextDiff
            } else {
                octa::data::CompareMode::RowHashDiff
            };
        }
        if waiting {
            ctx.request_repaint();
        }
    }

    /// Build and open the git revision-picker for the active tab. Surfaces a
    /// status message (no dialog) when the file is not in a git repo.
    pub(crate) fn open_git_compare_dialog(&mut self) {
        let Some(src) = self.tabs[self.active_tab].table.source_path.clone() else {
            self.status_message = Some((
                octa::i18n::t("msg.git_needs_saved"),
                std::time::Instant::now(),
            ));
            return;
        };
        let path = std::path::PathBuf::from(&src);
        let root = match octa::git::repo_root_or_why(&path) {
            Ok(root) => root,
            Err(why) => {
                // A missing git is not "not a repository": say which it is,
                // or the user looks for the fault in their folder.
                let text = if why.starts_with(octa::git::COULD_NOT_RUN) {
                    why
                } else {
                    octa::i18n::t("dialog.gitcmp_not_repo")
                };
                self.status_message = Some((text, std::time::Instant::now()));
                return;
            }
        };
        let Some(relpath) = octa::git::relative_path(&path, &root) else {
            self.status_message = Some((
                octa::i18n::t("dialog.gitcmp_not_tracked"),
                std::time::Instant::now(),
            ));
            return;
        };
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        let commits = octa::git::recent_commits(&root, &relpath, 20);
        self.git_compare_dialog = Some(crate::app::state::GitCompareState {
            repo_root: root,
            relpath,
            ext,
            commits,
            selected_rev: "HEAD".to_string(),
            selected_label: octa::i18n::t("dialog.gitcmp_head"),
            size: octa::ui::settings::DialogSize::default(),
        });
    }

    /// Load the comparison "right side" from in-memory bytes (the git compare
    /// path). `ext` is the original file extension (no dot) so the temp file
    /// routes to the correct reader. Mirrors the populate logic in
    /// `begin_compare_with`.
    pub(crate) fn begin_compare_with_git_bytes(
        &mut self,
        bytes: Vec<u8>,
        ext: &str,
        label: String,
    ) {
        use std::io::Write;
        // `tempfile::Builder` borrows the suffix by reference, so it must
        // outlive the builder (hence the binding before `builder`).
        let suffix = if ext.is_empty() {
            String::new()
        } else {
            format!(".{ext}")
        };
        let mut builder = tempfile::Builder::new();
        builder.prefix("octa-git-");
        if !suffix.is_empty() {
            builder.suffix(suffix.as_str());
        }
        let tmp = match builder.tempfile() {
            Ok(mut f) => {
                if f.write_all(&bytes).is_err() {
                    self.status_message = Some((
                        octa::i18n::t("msg.git_temp_failed"),
                        std::time::Instant::now(),
                    ));
                    return;
                }
                f
            }
            Err(e) => {
                self.status_message = Some((
                    octa::i18n::t("msg.temp_file_failed").replace("{error}", &e.to_string()),
                    std::time::Instant::now(),
                ));
                return;
            }
        };
        let path = tmp.path().to_path_buf();
        self.start_right_side(path, Some(tmp), "msg.git_version_failed");
        self.status_message = Some((
            format!("{}: {label}", octa::i18n::t("dialog.gitcmp_title")),
            std::time::Instant::now(),
        ));
    }

    /// Write git bytes to a temp file and open it as a new tab (the "Open git
    /// version" action). The temp file is leaked (`keep()`) rather than deleted
    /// on return: a file >= `BACKGROUND_LOAD_MIN_BYTES` is read on a worker
    /// thread that outlives this call, so deleting the temp here would race the
    /// read. (Same reason `open_cloud_object` keeps its temp; the OS cleans /tmp.)
    pub(crate) fn open_git_bytes_in_new_tab(
        &mut self,
        bytes: Vec<u8>,
        ext: &str,
        relpath: &str,
        rev: &str,
    ) {
        use std::io::Write;
        let suffix = if ext.is_empty() {
            String::new()
        } else {
            format!(".{ext}")
        };
        let mut builder = tempfile::Builder::new();
        builder.prefix("octa-git-");
        if !suffix.is_empty() {
            builder.suffix(suffix.as_str());
        }
        let mut tmp = match builder.tempfile() {
            Ok(f) => f,
            Err(e) => {
                self.status_message = Some((
                    octa::i18n::t("msg.temp_file_failed").replace("{error}", &e.to_string()),
                    std::time::Instant::now(),
                ));
                return;
            }
        };
        if tmp.write_all(&bytes).is_err() {
            self.status_message = Some((
                octa::i18n::t("msg.git_temp_failed"),
                std::time::Instant::now(),
            ));
            return;
        }
        let path = tmp.path().to_path_buf();
        self.load_file_in_new_tab(path);
        // Label the new tab so it reads as a git version, not the temp filename.
        if let Some(tab) = self.tabs.last_mut() {
            let name = std::path::Path::new(relpath)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| relpath.to_string());
            tab.custom_tab_label = Some(format!("{name} @ {rev}"));
        }
        // Leak the temp so a backgrounded (>= 8 MB) read still finds it.
        let _ = tmp.keep();
    }

    /// Compare the active tab against a **sibling tab** (no file picker).
    /// Used by:
    ///   - The tab right-click context menu ("Compare with active tab").
    ///   - The `CompareSelectedTabs` shortcut (when exactly one tab is in
    ///     `tab_multi_selection`).
    ///
    /// Clones the sibling's state into the active tab's `compare_*`
    /// fields and switches the active tab into `ViewMode::Compare`. No-op
    /// if `target_idx` is the active tab or out of range.
    pub(crate) fn begin_compare_with_tab(&mut self, target_idx: usize) {
        if target_idx == self.active_tab || target_idx >= self.tabs.len() {
            return;
        }
        // Read out everything we need from the sibling tab before borrowing
        // the active tab mutably - split-borrowing two indices of the same
        // Vec needs the snapshots be plain values, not references.
        let right_path = self.tabs[target_idx]
            .table
            .source_path
            .as_ref()
            .map(std::path::PathBuf::from);
        let right_label = self.tabs[target_idx].name();
        let right_raw = self.tabs[target_idx].raw_content.clone();
        let right_table = self.tabs[target_idx].table.clone();
        let left_has_text = self.tabs[self.active_tab].raw_content.is_some();

        let tab = &mut self.tabs[self.active_tab];
        tab.compare_error = None;
        tab.compare_right_path = right_path;
        tab.compare_right_label = Some(right_label);
        tab.compare_right_raw = right_raw;
        tab.compare_cache = None;
        tab.compare_right_table = Some(Box::new(right_table));
        // A file still being read for this tab must not land over the copy.
        tab.compare_loading = None;
        tab.compare_columns_left.clear();
        tab.compare_columns_right.clear();
        let both_have_text = left_has_text && tab.compare_right_raw.is_some();
        tab.compare_mode = if both_have_text {
            octa::data::CompareMode::TextDiff
        } else {
            octa::data::CompareMode::RowHashDiff
        };
        tab.view_mode = octa::data::ViewMode::Compare;
        // Clear the staging set since we've consumed it.
        self.tab_multi_selection.clear();
    }
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
