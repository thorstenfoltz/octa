//! Filling the workspace with the other open tabs.

use super::*;

impl OctaApp {
    /// Make every other open tab queryable from the active tab's SQL panel,
    /// under a SQL-safe version of its own name.
    ///
    /// Before this, joining two open files meant picking the second one again
    /// through a *file* dialog, which re-read it from disk and so could not
    /// see that tab's unsaved edits - and a tab with no file behind it could
    /// not be reached at all. The MCP surface has resolved open tabs by name
    /// since it was written (`run_sql`'s `extra_tables`); this is the same
    /// capability, wired to the panel people actually use.
    ///
    /// Not done for tabs backed by a live database: on the server their
    /// sibling tables already join by their real names, so copying them into
    /// DuckDB would be slower and less correct. Not done for tabs above
    /// `sql_auto_register_max_rows` either - registration copies every row.
    pub(super) fn sync_open_tabs_into_workspace(&mut self) {
        if !self.settings.sql_auto_register_open_tabs {
            return;
        }
        let max_rows = self.settings.sql_auto_register_max_rows;
        let active = self.active_tab;
        // Rows and titles both matter: a tab that grew past the ceiling, or
        // was renamed, has to be re-registered under the right name.
        //
        // The ACTIVE tab is excluded from the signature as well as from the
        // registration below. It is the one tab that streams rows in as the
        // user scrolls, so including its row count would change the
        // signature every frame and re-copy every other tab into DuckDB with
        // it.
        let sig: String = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != active)
            .map(|(i, t)| format!("{i}:{}:{}|", t.title_display(), t.table.row_count()))
            .collect();
        if self.tabs[active].sql_auto_register_sig == sig {
            return;
        }
        // A copy still running for an older set of tabs is stopped: its
        // feeds go with it, and the worker leaves what it had not finished.
        self.tabs[active].sql_other_tabs = None;
        let Some(mut ws) = self.tabs[active].sql_workspace.take() else {
            return;
        };
        // Drop what a previous pass registered: a closed or renamed tab must
        // not linger as a queryable name pointing at stale rows.
        for name in std::mem::take(&mut self.tabs[active].sql_auto_registered) {
            let _ = ws.remove_table(&name);
        }
        let mut taken: std::collections::HashSet<String> = ws
            .list_tables()
            .iter()
            .map(|t| t.sql_name.clone())
            .collect();
        taken.insert("data".to_string());
        let libraries: Vec<String> = self
            .settings
            .libraries
            .iter()
            .map(|l| l.name.clone())
            .collect();
        // Copying the rows is a job: the window hands each tab over a slice
        // per frame (`drive_other_tab_copies`), a worker writes them.
        let mut feeds = Vec::new();
        let mut copies = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            if i == active
                || tab.large.is_some()
                || tab.db_origin.is_some()
                || tab.table.col_count() == 0
                || tab.table.row_count() > max_rows
            {
                continue;
            }
            let base = octa::sql::sanitize_sql_name(&tab.title_display());
            // A tab yields to a library of its name: the library is what a
            // query of that name means in every editor.
            let name = octa::sql::dedupe_sql_name(&base, |s| {
                taken.contains(s) || libraries.iter().any(|l| l.eq_ignore_ascii_case(s))
            });
            taken.insert(name.clone());
            // The copy reads cells through `DataTable::get`, edits included.
            let rows = crate::app::slice_feed::slice_rows(tab.table.col_count());
            let (feed, rx) =
                crate::app::slice_feed::SliceFeed::new(&tab.table, None, Default::default(), rows);
            feeds.push((
                name.clone(),
                octa::sql::DataFeed {
                    columns: tab.table.columns.clone(),
                    rows: rx,
                },
            ));
            copies.push(OtherTabFeed {
                tab: i,
                title: tab.title_display(),
                stamp: crate::app::slice_feed::RowsStamp::of(&tab.table),
                feed,
            });
        }
        let task = (!feeds.is_empty())
            .then(|| crate::app::pushdown::spawn_local_task(ws.copy_tables_job(feeds)));
        let tab = &mut self.tabs[active];
        tab.sql_workspace = Some(ws);
        tab.sql_auto_register_sig = sig;
        tab.sql_other_tabs = task.map(|task| OtherTabsCopy { copies, task });
    }

    /// Once per frame: feed every copy of other tabs into a workspace, and
    /// list the tables of every copy that finished.
    pub(crate) fn drive_other_tab_copies(&mut self, ctx: &egui::Context) {
        for idx in 0..self.tabs.len() {
            let Some(mut job) = self.tabs[idx].sql_other_tabs.take() else {
                continue;
            };
            for copy in &mut job.copies {
                match self.tabs.get(copy.tab) {
                    // The tab is still the one being copied: hand over more.
                    Some(t) if crate::app::slice_feed::RowsStamp::of(&t.table) == copy.stamp => {
                        copy.feed.feed(&t.table)
                    }
                    // Closed or changed: that table is left out.
                    _ => copy.feed.tx = None,
                }
            }
            let Some(outcome) = job.task.poll_result() else {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                self.tabs[idx].sql_other_tabs = Some(job);
                continue;
            };
            let tab = &mut self.tabs[idx];
            let Some(ws) = tab.sql_workspace.as_mut() else {
                continue;
            };
            let mut said = Vec::new();
            for ((name, copied), copy) in outcome.unwrap_or_default().into_iter().zip(&job.copies) {
                if let Ok(rows) = copied {
                    let origin = octa::sql::TableOrigin::TabClone(copy.title.clone());
                    ws.note_table(&name, origin, rows);
                    said.push((name.clone(), copy.tab));
                    tab.sql_auto_registered.push(name);
                }
            }
            let notes: Vec<String> = said
                .iter()
                .filter_map(|(name, other)| {
                    Some(super::renamed_notes(
                        name,
                        &self.tabs.get(*other)?.table.columns,
                    ))
                })
                .flatten()
                .collect();
            super::say_notes(&mut self.status_message, &notes);
        }
    }

    pub(super) fn workspace_remove_table(&mut self, sql_name: &str) {
        let tab = &mut self.tabs[self.active_tab];
        if let Some(ws) = tab.sql_workspace.as_mut()
            && let Err(e) = ws.remove_table(sql_name)
        {
            tab.sql.error = Some(format!("{e:#}"));
        }
        Self::prune_inspector_cache(tab);
    }
}

/// One other tab being copied into a workspace.
struct OtherTabFeed {
    /// Its index, kept up as tabs move (`remap_tabs`); the stamp says if it
    /// still holds the rows being copied.
    tab: usize,
    title: String,
    stamp: crate::app::slice_feed::RowsStamp,
    feed: crate::app::slice_feed::SliceFeed,
}

/// The other open tabs being copied into a tab's SQL workspace, so a query
/// can join them (`sync_open_tabs_into_workspace`).
pub(crate) struct OtherTabsCopy {
    copies: Vec<OtherTabFeed>,
    task: crate::app::pushdown::ServerTask<Vec<(String, Result<usize, String>)>>,
}

impl OtherTabsCopy {
    /// Follow the copied tabs as tabs move; a closed one is left out.
    pub(crate) fn remap_tabs(&mut self, map: &dyn Fn(usize) -> Option<usize>) {
        for copy in &mut self.copies {
            copy.tab = map(copy.tab).unwrap_or(usize::MAX);
        }
    }
}
