//! Render the sidebar (cloud connections browser and/or directory tree) when
//! open, and dispatch their actions back to `OctaApp`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::cloud::{CloudConnection, CloudKind};
use octa::ui;

use super::cloud_browser::{CloudSelection, ConnPrefix, ListState, SignInState};
use super::cloud_tree::{self, CloudTreeAction, TreeCtx};
use super::db_browser::{ConnSchema, DbListState};
use super::db_tree::{self, DbTreeAction};
use super::sidebar_hidden;
use super::state::OctaApp;

impl OctaApp {
    pub(crate) fn render_sidebar(&mut self, parent_ui: &mut egui::Ui) {
        let cloud_visible = self.cloud_browser.visible;
        let db_visible = self.db_browser.visible;
        let dir_open = self.directory_tree.is_some();
        if !cloud_visible && !db_visible && !dir_open {
            return;
        }
        let ctx = parent_ui.ctx().clone();

        // Build the openable-extension allowlist once per frame when the
        // filter is on. Includes the registry's extensions plus any the user
        // forced into text mode, all lowercased. `None` lists every file.
        let allowed_exts: Option<HashSet<String>> = if self.settings.directory_tree_filter_enabled {
            let mut set: HashSet<String> = self
                .registry
                .all_extensions()
                .into_iter()
                .map(|e| e.to_ascii_lowercase())
                .collect();
            for e in &self.settings.text_mode_extensions {
                set.insert(e.trim_start_matches('.').to_ascii_lowercase());
            }
            // Recipes open the Apply recipe dialog, so they belong in the tree.
            set.insert(octa::data::recipe::EXTENSION.to_string());
            Some(set)
        } else {
            None
        };

        // Cloud data the body closure reads. Cloned/Arc-cloned so the closure
        // borrows locals, not `self` (mirrors how the directory tree extracts
        // `state` before the panel).
        // Hidden ones go to the tree's Hidden section instead of its list.
        let (connections, cloud_hidden) = sidebar_hidden::split(
            &self.settings.cloud_connections,
            &self.settings.hidden_in_sidebar,
            sidebar_hidden::Kind::Cloud,
            |c: &CloudConnection| c.id.as_str(),
            |c: &CloudConnection| c.name.as_str(),
        );
        // Memoise the two per-connection lookups that touch the OS (CLI on
        // PATH; secret in keyring) so they run once, not every repaint. Copies
        // are passed into the renderer, which therefore never does IO.
        if cloud_visible {
            for conn in &connections {
                self.cloud_browser
                    .cli_cache
                    .entry(conn.kind)
                    .or_insert_with(|| octa::cloud::cli_available(conn.kind));
                let id = conn.id.clone();
                if !self.cloud_browser.secret_cache.contains_key(&id) {
                    let present = !matches!(
                        octa::ui::settings::cloud_secrets::cloud_secret_storage(
                            &id,
                            &self.settings
                        ),
                        octa::ui::settings::secrets::KeyStorage::None
                    );
                    self.cloud_browser.secret_cache.insert(id, present);
                }
            }
        }
        let cli_cache: HashMap<CloudKind, bool> = self.cloud_browser.cli_cache.clone();
        let secret_cache: HashMap<String, bool> = self.cloud_browser.secret_cache.clone();
        let sign_out_confirm: Option<String> = self.cloud_browser.sign_out_confirm.clone();
        let cloud_sort = self.cloud_browser.sort;
        let cloud_selected: HashSet<CloudSelection> = self.cloud_browser.selected.clone();
        // What the File menu shows Save to cloud/SFTP for: a table or text.
        let can_upload = self.tabs.get(self.active_tab).is_some_and(|t| {
            t.table.col_count() > 0 || t.raw_content_modified || t.raw_content.is_some()
        });
        let can_load = self.settings.db_connections.iter().any(|c| c.allow_writes);
        let expanded: HashSet<ConnPrefix> = self.cloud_browser.expanded.clone();
        let listings_arc: Arc<Mutex<HashMap<ConnPrefix, ListState>>> =
            self.cloud_browser.listings.clone();
        let signin_arc: Arc<Mutex<HashMap<String, SignInState>>> =
            self.cloud_browser.sign_in_status.clone();
        let mut cloud_query = self.cloud_browser.search_query.clone();
        let cloud_search_arc = self.cloud_browser.search.clone();

        // Database-browser data the body closure reads (same borrow dance).
        let (db_connections, db_hidden) = sidebar_hidden::split(
            &self.settings.db_connections,
            &self.settings.hidden_in_sidebar,
            sidebar_hidden::Kind::Db,
            |c: &octa::db::DbConnection| c.id.as_str(),
            |c: &octa::db::DbConnection| c.name.as_str(),
        );
        let db_expanded: HashSet<ConnSchema> = self.db_browser.expanded.clone();
        let db_listings_arc: Arc<Mutex<HashMap<ConnSchema, DbListState>>> =
            self.db_browser.listings.clone();
        let mut db_query = self.db_browser.search_query.clone();
        let db_search_arc = self.db_browser.search.clone();
        let db_sign_in_arc = self.db_browser.sign_in.clone();

        // Each browser has its own edge. Browsers on the same edge share one
        // panel, stacked cloud, databases, folders as before.
        use ui::settings::{DirectoryTreePosition as Dir, PanelPosition as Pos};
        let dir_pos = match self.settings.directory_tree_position {
            Dir::Left => Pos::Left,
            Dir::Right => Pos::Right,
            Dir::Top => Pos::Top,
            Dir::Bottom => Pos::Bottom,
        };
        let cloud_pos = self.settings.cloud_sidebar_position;
        let db_pos = self.settings.db_sidebar_position;
        let allowed_ref = allowed_exts.as_ref();
        // Read-only view of the marks cache: the tree body closure holds a
        // mutable borrow of `directory_tree`, and these are disjoint fields.
        let git_marks_lookup: Option<&dyn octa::git::marks::MarksLookup> =
            (self.settings.git_marks_uncommitted || self.settings.git_marks_branch)
                .then_some(&self.git_marks as &dyn octa::git::marks::MarksLookup);
        let mut dir_state = self.directory_tree.as_mut();

        let content_rect = parent_ui.ctx().content_rect();
        let screen_w = content_rect.width();
        let screen_h = content_rect.height();
        // Left/right dock: resize by width. Top/bottom dock: resize by height.
        let default_w = (screen_w * 0.5).clamp(160.0, screen_w - 160.0);
        let max_w = (screen_w - 80.0).max(160.0);
        let default_h = (screen_h * 0.35).clamp(120.0, (screen_h - 120.0).max(120.0));
        let max_h = (screen_h - 80.0).max(120.0);

        let mut cloud_action = CloudTreeAction::default();
        let mut db_action = DbTreeAction::default();
        let mut tree_action = ui::directory_tree::TreeAction::default();

        let mut body = |ui: &mut egui::Ui, pos: Pos| {
            let cloud_here = cloud_visible && cloud_pos == pos;
            let db_here = db_visible && db_pos == pos;
            let dir_here = dir_open && dir_pos == pos;
            let mut left = [cloud_here, db_here, dir_here]
                .iter()
                .filter(|here| **here)
                .count();
            let split_id = |section: u8| egui::Id::new(("sidebar_split", pos as u8, section));
            if cloud_here {
                stacked_section(ui, split_id(0), left, |ui| {
                    if let (Ok(listings), Ok(signin), Ok(search)) = (
                        listings_arc.lock(),
                        signin_arc.lock(),
                        cloud_search_arc.lock(),
                    ) {
                        let tree_ctx = TreeCtx {
                            listings: &listings,
                            expanded: &expanded,
                            sign_in: &signin,
                            cli_avail: &cli_cache,
                            secret_present: &secret_cache,
                            sign_out_confirm: sign_out_confirm.as_deref(),
                            sort: cloud_sort,
                            selected: &cloud_selected,
                            search: &search.state,
                            can_upload,
                            can_load,
                        };
                        cloud_action = cloud_tree::render_cloud_tree(
                            ui,
                            &connections,
                            &cloud_hidden,
                            &tree_ctx,
                            &mut cloud_query,
                        );
                    }
                });
                left -= 1;
            }
            if db_here {
                stacked_section(ui, split_id(1), left, |ui| {
                    if let (Ok(listings), Ok(search), Ok(sign_in)) = (
                        db_listings_arc.lock(),
                        db_search_arc.lock(),
                        db_sign_in_arc.lock(),
                    ) {
                        db_action = db_tree::render_db_tree(
                            ui,
                            &db_connections,
                            &db_hidden,
                            &listings,
                            &db_expanded,
                            &sign_in,
                            db_tree::DbTreeSearch {
                                query: &mut db_query,
                                results: &search.state,
                            },
                        );
                    }
                });
                left -= 1;
            }
            if dir_here && let Some(state) = dir_state.as_deref_mut() {
                stacked_section(ui, split_id(2), left, |ui| {
                    tree_action = ui::directory_tree::render_directory_tree(
                        ui,
                        state,
                        allowed_ref,
                        git_marks_lookup,
                    );
                });
            }
        };

        for &pos in Pos::ALL {
            let used = (cloud_visible && cloud_pos == pos)
                || (db_visible && db_pos == pos)
                || (dir_open && dir_pos == pos);
            if !used {
                continue;
            }
            // The folder browser's edge keeps the old id, so the width a user
            // dragged it to survives the split.
            let id = if pos == dir_pos {
                egui::Id::new("directory_tree_panel")
            } else {
                egui::Id::new(("sidebar_panel", pos as u8))
            };
            let (panel, default, max) = match pos {
                Pos::Left => (egui::Panel::left(id), default_w, max_w),
                Pos::Right => (egui::Panel::right(id), default_w, max_w),
                Pos::Top => (egui::Panel::top(id), default_h, max_h),
                Pos::Bottom => (egui::Panel::bottom(id), default_h, max_h),
            };
            panel
                .resizable(true)
                .default_size(default)
                .size_range(80.0..=max)
                .show(parent_ui, |ui| body(ui, pos));
        }

        // Dispatch cloud actions.
        if cloud_query != self.cloud_browser.search_query {
            if let Ok(mut s) = self.cloud_browser.search.lock() {
                s.forget_unless(&cloud_query);
            }
            self.cloud_browser.search_query = cloud_query;
        }
        if cloud_action.search_all {
            self.start_cloud_search(&ctx);
        }
        if cloud_action.cancel_search
            && let Ok(mut s) = self.cloud_browser.search.lock()
        {
            s.cancel();
        }
        if cloud_action.close {
            self.cloud_browser.visible = false;
        }
        if let Some(key) = cloud_action.hide {
            self.set_sidebar_hidden(key, true);
        }
        if let Some(key) = cloud_action.show {
            self.set_sidebar_hidden(key, false);
        }
        if let Some((name, connection, key)) = cloud_action.add_library {
            self.open_library_form_for(
                &name,
                octa::sql::library::LibrarySource::Cloud { connection, key },
            );
        }
        if cloud_action.add_connection {
            // `open` already clears the cloud form, so the Cloud section comes
            // up expanded with a blank connection ready to fill in.
            self.settings_dialog.open(&self.settings);
            self.settings_dialog.focus_cloud_section = true;
            self.settings_dialog.focus_cloud_form = true;
        }
        if let Some(sel) = cloud_action.toggle_select
            && !self.cloud_browser.selected.remove(&sel)
        {
            self.cloud_browser.selected.insert(sel);
        }
        if cloud_action.clear_selection {
            self.cloud_browser.selected.clear();
        }
        if let Some(sel) = cloud_action.set_selection {
            self.cloud_browser.selected = sel;
        }
        if cloud_action.union_selected {
            self.union_cloud_selection(&ctx);
        }
        if let Some(sort) = cloud_action.set_sort {
            self.cloud_browser.sort = sort;
        }
        if let Some((conn_id, prefix)) = cloud_action.toggle {
            self.toggle_cloud_node(&ctx, conn_id, prefix);
        }
        if let Some((conn_id, key)) = cloud_action.reveal {
            self.reveal_cloud_folder(&ctx, conn_id, key);
        }
        if let Some((conn_id, key, name)) = cloud_action.open {
            self.open_cloud_object(&ctx, conn_id, key, name);
        }
        if let Some(conn_id) = cloud_action.sign_in {
            self.cloud_sign_in(&ctx, conn_id);
        }
        if let Some(conn_id) = cloud_action.sign_out_arm {
            self.arm_cloud_sign_out(Some(conn_id));
        }
        if let Some(conn_id) = cloud_action.sign_out_yes {
            self.cloud_sign_out(conn_id);
        }
        if cloud_action.sign_out_cancel {
            self.arm_cloud_sign_out(None);
        }
        if let Some(conn_id) = cloud_action.refresh {
            self.refresh_cloud_conn(&ctx, conn_id);
        }
        if let Some((targets, op)) = cloud_action.object_op {
            self.open_cloud_transfer(targets, op);
        }
        if let Some((conn_id, key)) = cloud_action.versions {
            self.open_cloud_versions(&conn_id, key);
        }
        if let Some((conn_id, key)) = cloud_action.load_into_db {
            self.open_cloud_load_dialog(conn_id, key);
        }
        if let Some(at) = cloud_action.save_here {
            self.open_cloud_upload(Some(at));
        }
        if let Some((conn_id, prefix)) = cloud_action.inventory {
            self.cloud_inventory(&ctx, conn_id, prefix);
        }
        if let Some((conn_id, key)) = cloud_action.compare_folder {
            self.add_folder_to_comparison(super::folder_compare::GuiFolderRoot::Cloud {
                conn_id,
                key,
            });
        }
        if let Some((conn_id, prefix, recursive)) = cloud_action.union_folder {
            self.cloud_union_folder(&ctx, conn_id, prefix, recursive);
        }

        // Dispatch database-tree actions.
        if db_query != self.db_browser.search_query {
            if let Ok(mut s) = self.db_browser.search.lock() {
                s.forget_unless(&db_query);
            }
            self.db_browser.search_query = db_query;
        }
        if db_action.search_all {
            self.start_db_search(&ctx);
        }
        if db_action.cancel_search
            && let Ok(mut s) = self.db_browser.search.lock()
        {
            s.cancel();
        }
        if db_action.close {
            self.db_browser.visible = false;
        }
        if let Some(key) = db_action.hide {
            self.set_sidebar_hidden(key, true);
        }
        if let Some(key) = db_action.show {
            self.set_sidebar_hidden(key, false);
        }
        if db_action.add_connection {
            self.settings_dialog.open(&self.settings);
            self.settings_dialog.focus_db_section = true;
        }
        if let Some((name, source)) = db_action.add_library {
            self.open_library_form_for(&name, source);
        }
        if let Some((conn_id, schema)) = db_action.toggle {
            self.toggle_db_node(&ctx, conn_id, schema);
        }
        if let Some((conn_id, catalog, schema, table)) = db_action.open {
            self.open_db_table(&ctx, conn_id, catalog, schema, table);
        }
        if let Some((conn_id, catalog, schema, table)) = db_action.copy {
            self.open_db_copy_dialog(conn_id, catalog, schema, table);
        }
        if let Some((conn_id, catalog, schema, table)) = db_action.export {
            self.open_db_export_dialog(&ctx, conn_id, catalog, schema, table);
        }
        if let Some((conn_id, catalog, schema, table)) = db_action.metadata {
            self.open_db_metadata(&ctx, conn_id, catalog, schema, table);
        }
        if let Some((conn_id, catalog, schema)) = db_action.overview {
            use crate::app::dialogs::run_flow::Tick;
            self.open_db_overview(Some(match (&catalog, &schema) {
                (_, Some(s)) => Tick::schema(&conn_id, catalog.as_deref(), s),
                (Some(c), None) => Tick::catalog(&conn_id, c),
                (None, None) => Tick::root(&conn_id),
            }));
        }
        if let Some(conn_id) = db_action.sign_in {
            self.db_sign_in(&ctx, conn_id);
        }
        if let Some(conn_id) = db_action.refresh {
            self.refresh_db_conn(&ctx, conn_id);
        }

        // Folders the tree drew for the first time: resolve their repository
        // (and collect it) after the frame, never during it.
        if !tree_action.unprobed_dirs.is_empty() {
            let options = self.settings.git_marks_options();
            let dirs = std::mem::take(&mut tree_action.unprobed_dirs);
            self.git_marks.probe_and_refresh(dirs, &options, &ctx);
        }

        // Dispatch directory-tree actions.
        if tree_action.close {
            self.directory_tree = None;
        } else if let Some(files) = tree_action.union_files {
            let files = files
                .into_iter()
                .map(|p| {
                    let name = p.file_name().map_or_else(
                        || p.to_string_lossy().to_string(),
                        |n| n.to_string_lossy().to_string(),
                    );
                    (p, name)
                })
                .collect();
            self.open_union_for_files(files);
        } else if let Some(files) = tree_action.convert_files {
            self.batch_convert_dialog = Some(
                super::state::BatchConvertState::new(files)
                    .with_write_options(self.settings.write_options.clone()),
            );
        } else if let Some(dir) = tree_action.compare_folder {
            self.add_folder_to_comparison(super::folder_compare::GuiFolderRoot::Local(dir));
        } else if let Some(dir) = tree_action.scan_schemas {
            super::dialogs::schema_drift::open_for_folder(self, &dir);
        } else if let Some(path) = tree_action.add_library {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.open_library_form_for(
                &name,
                octa::sql::library::LibrarySource::Local { path, table: None },
            );
        } else if let Some(dir) = tree_action.open_dataset {
            // Routes through load_file's `is_dir()` branch -> dataset /
            // lakehouse detection.
            self.load_file_in_new_tab(dir);
        } else if let Some(path) = tree_action.open_file {
            self.load_file(path);
        }
    }
}

/// The least height a browser keeps when another one shares its panel.
const SECTION_MIN_HEIGHT: f32 = 60.0;

/// One of the browsers stacked in a sidebar panel; `left` counts it and the
/// ones still to come. All but the last sit in a resizable top panel, so the
/// line between two browsers can be dragged, and the last takes what is left.
/// A fixed half each, as before, left the user no way to give one more room.
fn stacked_section(ui: &mut egui::Ui, id: egui::Id, left: usize, add: impl FnOnce(&mut egui::Ui)) {
    if left <= 1 {
        egui::CentralPanel::no_frame().show(ui, add);
        return;
    }
    let height = ui.available_height();
    let rest = SECTION_MIN_HEIGHT * (left - 1) as f32;
    egui::Panel::top(id)
        .frame(egui::Frame::NONE)
        .resizable(true)
        .default_size(height / left as f32)
        .size_range(SECTION_MIN_HEIGHT..=(height - rest).max(SECTION_MIN_HEIGHT))
        .show(ui, |ui| {
            // A panel keeps the size of what it holds, and a browser with
            // little to list (no connections yet) would shrink back to that
            // every frame and undo the drag.
            ui.set_min_height(ui.available_height());
            add(ui)
        });
}

#[cfg(test)]
#[path = "sidebar_tests.rs"]
mod tests;
