//! The app's side of Libraries: the doors into the Settings form, the
//! picker's listings for that form, the workspace tree's Refresh, and taking
//! a changed library out of every workspace once Settings is applied.

use eframe::egui;

use super::state::{OctaApp, TabState};
use octa::sql::library::{Library, LibrarySource};
use octa::ui::db_drill::DrillMenu;
use octa::ui::settings::LibraryForm;

impl OctaApp {
    /// Settings, opened on Libraries with `form` in it (a blank one for a
    /// new library). Every door ends here.
    pub(crate) fn open_library_form(&mut self, form: Option<LibraryForm>) {
        self.settings_dialog
            .open_library_form(&self.settings, form.unwrap_or_default());
    }

    /// **Add as library...** in a sidebar tree: the form prefilled with
    /// `source`, named after `name` made into a plain SQL name.
    pub(crate) fn open_library_form_for(
        &mut self,
        name: &str,
        source: octa::sql::library::LibrarySource,
    ) {
        let mut lib = Library::new(octa::sql::sanitize_sql_name(name), source);
        // A Delta, Iceberg or Lance folder is one table: any other choice
        // would only be refused.
        if self.is_one_table(&lib.source) {
            lib.subfolders = octa::sql::library::Subfolders::OneTable;
        }
        let mut form = LibraryForm::of(&lib);
        // A new library: Save makes its id.
        form.id.clear();
        self.open_library_form(Some(form));
    }

    /// Whether `source` is a folder that is itself a Delta, Iceberg or Lance
    /// table, seen without connecting: a local folder's top, or the Cloud
    /// sidebar's cached listing of a cloud folder.
    fn is_one_table(&self, source: &octa::sql::library::LibrarySource) -> bool {
        use octa::sql::library::LibrarySource;
        match source {
            LibrarySource::Local { path, .. } if path.is_dir() => {
                let stop = std::sync::atomic::AtomicBool::new(false);
                octa::sql::library::assign::walk_local(
                    path,
                    octa::sql::library::Subfolders::Off,
                    &stop,
                )
                .is_ok_and(|files| octa::sql::library::tree::lake_at(&files, "").is_some())
            }
            LibrarySource::Cloud { connection, key } if key.is_empty() || key.ends_with('/') => {
                let Ok(listings) = self.cloud_browser.listings.lock() else {
                    return false;
                };
                let Some(super::cloud_browser::ListState::Ready(entries)) =
                    listings.get(&(connection.clone(), key.clone()))
                else {
                    return false;
                };
                let has = |name: &str| {
                    entries
                        .iter()
                        .any(|e| e.is_prefix && e.name.trim_end_matches('/') == name)
                };
                has("_delta_log") || has("_versions") || (has("metadata") && has("data"))
            }
            _ => false,
        }
    }

    /// The workspace tree's Refresh on a fetched library table: its copy
    /// goes, so the next query that names it fetches it again.
    pub(crate) fn refresh_library_table(&mut self, library: &str, table: &str) {
        if let Some(ws) = self.tabs[self.active_tab].sql_workspace.as_mut() {
            ws.refresh_library_table(library, table);
        }
    }

    /// Before the Settings dialog draws: the library form's picker gets the
    /// listings the Databases sidebar holds. Nothing is asked of a server.
    pub(crate) fn feed_library_drills(&mut self) {
        if !self.settings_dialog.open {
            return;
        }
        let mut menus: std::collections::HashMap<String, DrillMenu> = self
            .settings
            .db_connections
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    DrillMenu {
                        has_catalogs: c.engine.has_catalogs(),
                        nodes: Default::default(),
                    },
                )
            })
            .collect();
        if let Ok(m) = self.db_browser.listings.lock() {
            for ((id, path), state) in m.iter() {
                if let Some(menu) = menus.get_mut(id) {
                    let parts = super::db_browser::split_path(path)
                        .into_iter()
                        .map(str::to_string)
                        .collect();
                    menu.nodes
                        .insert(parts, super::sql_panel::node_listing(state));
                }
            }
        }
        self.settings_dialog.library_drills.menus = menus;
    }

    /// After the Settings dialog drew: start the listings of the levels the
    /// user opened in the picker. Picking a source is the user asking.
    pub(crate) fn start_library_listings(&mut self, ctx: &egui::Context) {
        let wanted = std::mem::take(&mut self.settings_dialog.library_drills.list);
        for (conn_id, parts) in wanted {
            let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
            let path = super::db_browser::join_path(&refs);
            self.ensure_db_listing(ctx, conn_id, path);
        }
    }

    /// Settings were applied: a library changed or removed is taken out of
    /// every workspace (the next query that names it sets it up again), and
    /// a removed or re-pointed one's fetched tables go.
    pub(crate) fn forget_changed_libraries(&mut self, before: &[Library]) {
        let after = &self.settings.libraries;
        let changed: Vec<&Library> = before
            .iter()
            .filter(|old| after.iter().find(|l| l.id == old.id) != Some(*old))
            .collect();
        for old in changed {
            let gone_or_moved = after
                .iter()
                .find(|l| l.id == old.id)
                .is_none_or(|l| l.source != old.source);
            if gone_or_moved {
                octa::sql::library::cache::LibraryCache::global().forget_library(&old.id);
            }
            for tab in &mut self.tabs {
                if let Some(ws) = tab.sql_workspace.as_mut() {
                    ws.forget_library(old);
                }
                tab.sql_inspector_cache.clear();
            }
        }
    }
}

/// What **Add as library...** on a tab's right-click makes a library of: a
/// name for the form and the tab's source, or the `greyed.*` key saying why
/// there is none. `temp` is the system temp folder, where a file opened out
/// of an archive or downloaded from a link lives only while Octa runs.
pub(crate) fn library_source_of(
    tab: &TabState,
    temp: &std::path::Path,
) -> Result<(String, LibrarySource), &'static str> {
    if let Some(o) = &tab.db_origin {
        return Ok((
            o.table.clone(),
            LibrarySource::Db {
                connection: o.conn_id.clone(),
                catalog: o.catalog.clone(),
                schema: (!o.schema.is_empty()).then(|| o.schema.clone()),
                table: Some(o.table.clone()),
            },
        ));
    }
    if let Some(o) = &tab.cloud_origin {
        let file = o.key.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        return Ok((
            stem(std::path::Path::new(file)),
            LibrarySource::Cloud {
                connection: o.conn_id.clone(),
                key: o.key.clone(),
            },
        ));
    }
    // The plain copy of an encrypted zip goes when the tab closes, and the
    // zip itself needs its password, which nothing stores.
    if tab.protected_origin.is_some() {
        return Err("greyed.library_protected");
    }
    let path = match &tab.compressed_origin {
        Some(o) => o.original.clone(),
        None => std::path::PathBuf::from(
            tab.table
                .source_path
                .as_ref()
                .ok_or("greyed.library_no_source")?,
        ),
    };
    if path.starts_with(temp) {
        return Err("greyed.library_temp_copy");
    }
    let name = tab.sheet_name.clone().unwrap_or_else(|| stem(&path));
    Ok((
        name,
        LibrarySource::Local {
            path,
            table: tab.sheet_name.clone(),
        },
    ))
}

/// A file name without its extensions: `orders.csv.gz` is `orders`.
fn stem(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.split('.').next().unwrap_or_default().to_string()
}

#[cfg(test)]
#[path = "libraries_tests.rs"]
mod tests;
