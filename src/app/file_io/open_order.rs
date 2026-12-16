//! Which file is on screen when several are being opened.
//!
//! Reading runs on workers (a big file, a cloud download, a database table),
//! so files do not arrive in the order the user asked for them.

use std::path::{Path, PathBuf};

use eframe::egui;

use crate::app::state::OctaApp;

/// One open the user asked for. Taken when it is asked for, handed back when
/// its table arrives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Open {
    /// Counts up, so a later open has a higher number.
    number: u64,
    /// Reads a tab again: no reason to hold back a file still on its way.
    refresh: bool,
}

#[derive(Debug, Default)]
pub(crate) struct OpenOrder {
    asked: u64,
    /// The latest open that was given the screen.
    shown: u64,
    /// The open being placed right now.
    placing: Option<Open>,
    /// The file text recognition runs on, which it opens when done.
    pub(crate) recognising: Option<Open>,
}

impl OctaApp {
    /// Number the open of `source` (a path, or a `refresh::cloud_source` and
    /// the like). What an open starts while it is being placed is part of it.
    pub(crate) fn begin_open(&mut self, source: &str) -> Open {
        if let Some(open) = self.open_order.placing {
            return open;
        }
        self.open_order.asked += 1;
        let target = self.reload_target.as_ref();
        Open {
            number: self.open_order.asked,
            refresh: target.is_some_and(|t| t.source == source),
        }
    }

    /// Run `place`, which puts what `open` read on a tab and shows it. The tab
    /// on screen stays there when it belongs to a later open: the file asked
    /// for last is the one to look at, not the one that took longest.
    pub(crate) fn place_open(&mut self, open: Open, place: impl FnOnce(&mut Self)) {
        if self.open_order.placing == Some(open) {
            return place(self);
        }
        let before = self.tabs[self.active_tab].id;
        let outer = self.open_order.placing.replace(open);
        place(self);
        self.open_order.placing = outer;
        if open.number < self.open_order.shown {
            if let Some(i) = self.tabs.iter().position(|t| t.id == before) {
                self.active_tab = i;
            }
        } else if !open.refresh {
            self.open_order.shown = open.number;
        }
    }

    /// Whether tab `idx` stands for a cloud file that was downloaded to `path`,
    /// or that `path` was unpacked or decrypted from.
    pub(crate) fn is_cloud_tab_of(&self, idx: usize, path: &Path) -> bool {
        let Some(file) = &self.tabs[idx].cloud_file else {
            return false;
        };
        let mut unpacked = self.pending_compressed_origins.iter();
        let mut decrypted = self.pending_protected_origins.iter();
        path == file
            || unpacked.any(|(from, _, to)| from == file && to == path)
            || decrypted.any(|o| o.zip == *file && o.temp_file == path)
    }

    /// The empty tab a cloud file got while it is asked about or read.
    pub(crate) fn waiting_tab(&self, path: &Path) -> Option<usize> {
        (0..self.tabs.len())
            .find(|&i| self.tabs[i].table.col_count() == 0 && self.is_cloud_tab_of(i, path))
    }

    /// What Octa opens when it starts, in tab order: pinned files, the last
    /// session's, then the ones it was started with, which are what the user
    /// wants to see and so come last. A file is opened once. Pinned files that
    /// are gone are dropped from the settings.
    pub(crate) fn files_to_open_at_start(&mut self, ctx: &egui::Context) -> Vec<PathBuf> {
        let files = std::mem::take(&mut self.initial_files);
        let mut to_enqueue = Vec::new();
        let mut pruned = false;
        let mut surviving = Vec::with_capacity(self.settings.pinned_tabs.len());
        for path_str in std::mem::take(&mut self.settings.pinned_tabs) {
            let path = PathBuf::from(&path_str);
            if path.exists() {
                if !files.contains(&path) {
                    to_enqueue.push(path);
                }
                surviving.push(path_str);
            } else if std::fs::read_dir(
                // A bare file name has an empty parent, which means the
                // working directory.
                path.parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(std::path::Path::new(".")),
            )
            .is_ok()
            {
                // The folder is there and readable, so the file really is
                // gone.
                pruned = true;
            } else {
                // The folder is not reachable: an unmounted NAS, a volume
                // still locked at login, a slow autofs mount. "Missing" is
                // not the same as "deleted", and this prune is persisted
                // on frame one with no undo.
                surviving.push(path_str);
            }
        }
        self.settings.pinned_tabs = surviving;
        if pruned {
            self.settings.save();
        }
        for path in self.restore_session(ctx) {
            if !files.contains(&path) && !to_enqueue.contains(&path) {
                to_enqueue.push(path);
            }
        }
        to_enqueue.extend(files);
        to_enqueue
    }
}

#[cfg(test)]
#[path = "open_order_tests.rs"]
mod tests;
