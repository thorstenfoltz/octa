//! "Where to look": the saved database connections as a tick tree, the
//! sidebar's own listings below each one, and, for a run that reads files,
//! cloud folders and folders on this computer. Next plans the run; Cancel,
//! Escape or the close button end the flow.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use eframe::egui;
use egui::RichText;
use egui::collapsing_header::CollapsingState;

use super::run_flow::{LocalFolder, Places, Stage, Tick, cloud_covered, covered, set_tick};
use crate::app::cloud_browser::{ConnPrefix, ListState, SignInState, root_prefix};
use crate::app::db_browser::{ConnSchema, DbListState, join_path};
use crate::app::db_tree::sign_in_controls;
use crate::app::state::OctaApp;
use octa::cloud::CloudConnection;
use octa::data::SearchMode;
use octa::data::sources::Work;
use octa::db::DbConnection;
use octa::i18n::t;
use octa::ui::control_row::control_line;
use octa::ui::menu_entry::disabled_tip;
use octa::ui::message::selectable_message;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

#[derive(Default)]
pub(crate) struct WhereAnswer {
    pub(crate) next: bool,
    pub(crate) cancel: bool,
}

/// All and None over a list of places.
fn all_none(ui: &mut egui::Ui) -> Option<bool> {
    let mut out = None;
    control_line(ui, |ui| {
        if ui
            .small_button(t("dialog.select_all"))
            .on_hover_text(t("where.select_all_hint"))
            .clicked()
        {
            out = Some(true);
        }
        if ui
            .small_button(t("dialog.select_none"))
            .on_hover_text(t("where.select_none_hint"))
            .clicked()
        {
            out = Some(false);
        }
    });
    out
}

/// A box for one place: ticked or not, or shown ticked and greyed when a
/// place above includes it.
fn tick_box(ui: &mut egui::Ui, ticks: &mut BTreeSet<Tick>, place: Tick, label: &str) {
    if covered(ticks, &place) {
        let mut on = true;
        ui.add_enabled(false, egui::Checkbox::new(&mut on, label))
            .on_disabled_hover_text(disabled_tip(
                &t("where.tick_hint"),
                &t("where.covered_hint"),
            ));
        return;
    }
    let mut on = ticks.contains(&place);
    if ui
        .checkbox(&mut on, label)
        .on_hover_text(t("where.tick_hint"))
        .changed()
    {
        set_tick(ticks, place, on);
    }
}

/// What the tree draws from, and what drawing it asked for.
struct Tree<'a> {
    ticks: &'a mut BTreeSet<Tick>,
    listings: &'a HashMap<ConnSchema, DbListState>,
    sign_ins: &'a HashMap<String, SignInState>,
    /// Listings nobody asked for yet.
    wanted: &'a mut Vec<ConnSchema>,
    /// The connection whose Sign in was clicked.
    sign_in: &'a mut Option<String>,
}

/// What is listed below `conn`, or below one catalog of it, ticks included.
fn children(ui: &mut egui::Ui, tree: &mut Tree<'_>, conn: &DbConnection, catalog: Option<&str>) {
    let path = catalog.map(|c| join_path(&[c])).unwrap_or_default();
    let key = (conn.id.clone(), path);
    match tree.listings.get(&key) {
        None | Some(DbListState::Loading) => {
            if !tree.listings.contains_key(&key) {
                tree.wanted.push(key);
            }
            control_line(ui, |ui| {
                ui.spinner();
                ui.label(t("db.loading"));
            });
        }
        Some(DbListState::Error(e)) => {
            selectable_message(ui, ui.visuals().error_fg_color, e);
        }
        Some(DbListState::NeedsSignIn(e)) => {
            selectable_message(ui, ui.visuals().error_fg_color, e);
            control_line(ui, |ui| {
                if sign_in_controls(ui, tree.sign_ins.get(&conn.id)) {
                    *tree.sign_in = Some(conn.id.clone());
                }
            });
        }
        Some(DbListState::Catalogs(cats)) => {
            if let Some(on) = all_none(ui) {
                for cat in cats {
                    set_tick(tree.ticks, Tick::catalog(&conn.id, cat), on);
                }
            }
            for cat in cats {
                let id = ui.make_persistent_id(("where_catalog", &conn.id, cat));
                let (toggle, _, _) = CollapsingState::load_with_default_open(ui.ctx(), id, false)
                    .show_header(ui, |ui| {
                        tick_box(ui, tree.ticks, Tick::catalog(&conn.id, cat), cat);
                    })
                    .body(|ui| children(ui, tree, conn, Some(cat)));
                toggle.on_hover_text(t("where.expand_hint"));
            }
        }
        Some(DbListState::Schemas(schemas)) => {
            if let Some(on) = all_none(ui) {
                for s in schemas {
                    set_tick(tree.ticks, Tick::schema(&conn.id, catalog, s), on);
                }
            }
            for s in schemas {
                tick_box(ui, tree.ticks, Tick::schema(&conn.id, catalog, s), s);
            }
        }
        Some(DbListState::Tables(..)) => {}
    }
}

/// A box for one cloud folder: ticked or not, or shown ticked and greyed
/// inside a ticked connection. Ticking the connection's root drops its
/// other ticks.
fn cloud_tick_box(
    ui: &mut egui::Ui,
    cloud: &mut BTreeSet<(String, String)>,
    conn: &CloudConnection,
    key: &str,
    label: &str,
) {
    if cloud_covered(cloud, conn, key) {
        let mut on = true;
        ui.add_enabled(false, egui::Checkbox::new(&mut on, label))
            .on_disabled_hover_text(disabled_tip(
                &t("where.tick_hint"),
                &t("where.covered_hint"),
            ));
        return;
    }
    let place = (conn.id.clone(), key.to_string());
    let mut on = cloud.contains(&place);
    if ui
        .checkbox(&mut on, label)
        .on_hover_text(t("where.tick_hint"))
        .changed()
    {
        if on {
            if key == root_prefix(conn) {
                cloud.retain(|(id, _)| *id != conn.id);
            }
            cloud.insert(place);
        } else {
            cloud.remove(&place);
        }
    }
}

/// The Cloud folders and Folders on this computer sections.
fn folder_sections(
    ui: &mut egui::Ui,
    places: &mut Places,
    conns: &[CloudConnection],
    listings: &Mutex<HashMap<ConnPrefix, ListState>>,
    wanted: &mut Vec<(String, String)>,
) {
    ui.add_space(8.0);
    ui.label(RichText::new(t("settings.sub_cloud_union")).strong())
        .on_hover_text(t("where.cloud_hint"));
    if conns.is_empty() {
        ui.label(t("cloud.no_connections"));
    } else {
        ui.checkbox(&mut places.cloud_subfolders, t("folder_compare.recursive"))
            .on_hover_text(t("where.subfolders_hint"));
        let map = listings.lock().unwrap_or_else(|p| p.into_inner());
        for conn in conns {
            let root = root_prefix(conn);
            let id = ui.make_persistent_id(("where_cloud", &conn.id));
            let (toggle, _, _) = CollapsingState::load_with_default_open(ui.ctx(), id, false)
                .show_header(ui, |ui| {
                    if conn.account_level {
                        let mut off = false;
                        ui.add_enabled(false, egui::Checkbox::new(&mut off, &conn.name))
                            .on_disabled_hover_text(disabled_tip(
                                &t("where.tick_hint"),
                                &t("greyed.pick_bucket_first"),
                            ));
                    } else {
                        cloud_tick_box(ui, &mut places.cloud, conn, &root, &conn.name);
                    }
                })
                .body(|ui| match map.get(&(conn.id.clone(), root.clone())) {
                    None | Some(ListState::Loading) => {
                        if !map.contains_key(&(conn.id.clone(), root.clone())) {
                            wanted.push((conn.id.clone(), root.clone()));
                        }
                        control_line(ui, |ui| {
                            ui.spinner();
                            ui.label(t("db.loading"));
                        });
                    }
                    Some(ListState::Error(e)) => {
                        selectable_message(ui, ui.visuals().error_fg_color, e);
                    }
                    Some(ListState::Ready(entries)) => {
                        for e in entries.iter().filter(|e| e.is_prefix) {
                            cloud_tick_box(ui, &mut places.cloud, conn, &e.key, &e.name);
                        }
                    }
                });
            toggle.on_hover_text(t("where.expand_hint"));
        }
    }
    ui.add_space(8.0);
    ui.label(RichText::new(t("where.folders")).strong())
        .on_hover_text(t("where.folders_hint"));
    let mut remove = None;
    for (i, f) in places.folders.iter_mut().enumerate() {
        control_line(ui, |ui| {
            ui.label(f.path.display().to_string());
            ui.checkbox(&mut f.subfolders, t("folder_compare.recursive"))
                .on_hover_text(t("where.subfolders_hint"));
            if ui
                .small_button(t("folder_compare.remove"))
                .on_hover_text(t("where.remove_hint"))
                .clicked()
            {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        places.folders.remove(i);
    }
    if ui
        .button(t("dialog.dbx_choose"))
        .on_hover_text(t("where.add_folder_hint"))
        .clicked()
        && let Some(path) = rfd::FileDialog::new().pick_folder()
        && !places.folders.iter().any(|f| f.path == path)
    {
        places.folders.push(LocalFolder {
            path,
            subfolders: false,
        });
    }
}

pub(crate) fn render_where(app: &mut OctaApp, ctx: &egui::Context) -> WhereAnswer {
    let mut answer = WhereAnswer::default();
    let conns = app.settings.db_connections.clone();
    let listings = app.db_browser.listings.clone();
    let sign_ins = app.db_browser.sign_in.clone();
    let mut wanted: Vec<ConnSchema> = Vec::new();
    let mut sign_in = None;
    let cloud_conns = app.settings.cloud_connections.clone();
    let cloud_listings = app.cloud_browser.listings.clone();
    let query_empty = app.multi_search.query.is_empty();
    let regex = app.multi_search.mode == SearchMode::Regex;
    let mut wanted_cloud: Vec<(String, String)> = Vec::new();
    let Some(flow) = app.run_flow.as_mut() else {
        return answer;
    };
    let planning = matches!(flow.stage, Stage::Planning { .. });
    let search = flow.work == Work::Search;
    let dbs_greyed = search && regex;
    let has_folders = !flow.places.cloud.is_empty() || !flow.places.folders.is_empty();
    let ready = match flow.work {
        Work::Overview => !flow.places.ticks.is_empty(),
        Work::PiiMap => !flow.places.is_empty(),
        Work::Search => {
            !query_empty && (has_folders || (!dbs_greyed && !flow.places.ticks.is_empty()))
        }
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer.cancel = true;
    }
    let dialog_id = egui::Id::new("octa_where_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let mut chrome_close = false;
    let center = center_on_first_show(ctx, egui::vec2(520.0, 560.0));
    let window = egui::Window::new("octa_where")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(520.0)
            .default_height(560.0)
            .min_width(360.0)
            .min_height(240.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "where_header",
            RichText::new(t("where.title")),
            &mut size,
        ) {
            chrome_close = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("where_buttons")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| {
                if let Some(e) = &flow.error {
                    selectable_message(ui, ui.visuals().error_fg_color, e);
                }
                control_line(ui, |ui| {
                    let why = if planning {
                        t("where.planning")
                    } else if search && query_empty {
                        t("where.next_why_query")
                    } else {
                        t("where.next_why")
                    };
                    if ui
                        .add_enabled(!planning && ready, egui::Button::new(t("where.next")))
                        .on_hover_text(t("where.next_hint"))
                        .on_disabled_hover_text(disabled_tip(&t("where.next_hint"), &why))
                        .clicked()
                    {
                        answer.next = true;
                    }
                    if ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("run.cancel_hint"))
                        .clicked()
                    {
                        answer.cancel = true;
                    }
                    if planning {
                        ui.spinner();
                        ui.label(t("where.planning"));
                    }
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(RichText::new(t("file_menu.databases")).strong())
                        .on_hover_text(t("where.databases_hint"));
                    if conns.is_empty() {
                        ui.label(t("where.none_saved"));
                    } else {
                        if dbs_greyed {
                            ui.label(RichText::new(t("greyed.regex_not_on_servers")).weak());
                        }
                        ui.add_enabled_ui(!planning && !dbs_greyed, |ui| {
                            if let Some(on) = all_none(ui) {
                                if on {
                                    for c in conns.iter().filter(|c| !c.engine.has_catalogs()) {
                                        set_tick(&mut flow.places.ticks, Tick::root(&c.id), true);
                                    }
                                } else {
                                    flow.places.ticks.clear();
                                }
                            }
                            let listings = listings.lock().unwrap_or_else(|p| p.into_inner());
                            let sign_ins = sign_ins.lock().unwrap_or_else(|p| p.into_inner());
                            let mut tree = Tree {
                                ticks: &mut flow.places.ticks,
                                listings: &listings,
                                sign_ins: &sign_ins,
                                wanted: &mut wanted,
                                sign_in: &mut sign_in,
                            };
                            for conn in &conns {
                                let id = ui.make_persistent_id(("where_conn", &conn.id));
                                let (toggle, _, _) =
                                    CollapsingState::load_with_default_open(ui.ctx(), id, false)
                                        .show_header(ui, |ui| {
                                            if conn.engine.has_catalogs() {
                                                let mut off = false;
                                                ui.add_enabled(
                                                    false,
                                                    egui::Checkbox::new(&mut off, &conn.name),
                                                )
                                                .on_disabled_hover_text(disabled_tip(
                                                    &t("where.tick_hint"),
                                                    &t("greyed.pick_catalog_first"),
                                                ));
                                            } else {
                                                tick_box(
                                                    ui,
                                                    tree.ticks,
                                                    Tick::root(&conn.id),
                                                    &conn.name,
                                                );
                                            }
                                        })
                                        .body(|ui| children(ui, &mut tree, conn, None));
                                toggle.on_hover_text(t("where.expand_hint"));
                            }
                        });
                    }
                    if flow.work != Work::Overview {
                        ui.add_enabled_ui(!planning, |ui| {
                            folder_sections(
                                ui,
                                &mut flow.places,
                                &cloud_conns,
                                &cloud_listings,
                                &mut wanted_cloud,
                            );
                        });
                    }
                });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if chrome_close {
                DialogSize::Normal
            } else {
                size
            },
        )
    });
    answer.cancel |= chrome_close;
    for (conn_id, path) in wanted {
        app.ensure_db_listing(ctx, conn_id, path);
    }
    if let Some(conn_id) = sign_in {
        app.db_sign_in(ctx, conn_id);
    }
    for (conn_id, prefix) in wanted_cloud {
        app.ensure_cloud_listing(ctx, conn_id, prefix);
    }
    answer
}
