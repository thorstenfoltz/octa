//! Renderer for the sidebar Databases browser. Pure UI: it reads the saved
//! connection list + cached listings and returns a [`DbTreeAction`] the
//! caller dispatches to the background workers in [`super::db_browser`]
//! (interaction-struct pattern, same as `cloud_tree`).

use std::collections::{HashMap, HashSet};

use eframe::egui;

use octa::db::{DbConnection, DbEngine};
use octa::ui::tree_filter::{self, RowFilter, TreeSearch};

use super::cloud_browser::SignInState;
use super::db_browser::{ConnSchema, DbHit, DbListState, join_path, split_path};
use super::sidebar_hidden;

const INDENT_PER_LEVEL: f32 = 14.0;

/// What the user did in the Databases tree this frame.
#[derive(Default)]
pub(crate) struct DbTreeAction {
    /// **Hide** on a connection: its `sidebar_hidden` key.
    pub(crate) hide: Option<String>,
    /// **Show** in the Hidden section: the key to show again.
    pub(crate) show: Option<String>,
    /// Expand/collapse a node (connection root has path `""`).
    pub(crate) toggle: Option<ConnSchema>,
    /// Open a table read-only: (conn_id, catalog, schema, table).
    pub(crate) open: Option<(String, Option<String>, String, String)>,
    /// Open the "Copy table to another connection" dialog for
    /// (conn_id, catalog, schema, table).
    pub(crate) copy: Option<(String, Option<String>, String, String)>,
    /// Open the "Export tables to files" dialog for (conn_id, catalog,
    /// schema, the right-clicked table if it came from a table row).
    pub(crate) export: Option<(String, Option<String>, String, Option<String>)>,
    /// Show a table's metadata in a read-only tab for
    /// (conn_id, catalog, schema, table).
    pub(crate) metadata: Option<(String, Option<String>, String, String)>,
    /// Re-list a connection.
    pub(crate) refresh: Option<String>,
    /// Sign this connection in through the browser.
    pub(crate) sign_in: Option<String>,
    /// **Overview as table...** on a connection, catalog or schema row:
    /// (conn_id, catalog, schema).
    pub(crate) overview: Option<(String, Option<String>, Option<String>)>,
    /// Open Settings at the Databases section with a blank form.
    pub(crate) add_connection: bool,
    /// **Add as library...**: the Settings library form, prefilled with this
    /// part of a connection: `(name to suggest, what it maps)`.
    pub(crate) add_library: Option<(String, octa::sql::library::LibrarySource)>,
    /// Hide the Databases section.
    pub(crate) close: bool,
    /// Search every schema of the expanded connections for the query.
    pub(crate) search_all: bool,
    /// Stop the running search.
    pub(crate) cancel_search: bool,
}

/// The search half of the Databases section: the box's text and the deep
/// search's results.
pub(crate) struct DbTreeSearch<'a> {
    pub(crate) query: &'a mut String,
    pub(crate) results: &'a TreeSearch<DbHit>,
}

/// Render the Databases section. The list fills the height it is given; a
/// shared panel gives each browser its own part (`sidebar::stacked_section`).
pub(crate) fn render_db_tree(
    ui: &mut egui::Ui,
    connections: &[DbConnection],
    hidden: &[(String, String)],
    listings: &HashMap<ConnSchema, DbListState>,
    expanded: &HashSet<ConnSchema>,
    sign_in: &HashMap<String, SignInState>,
    search: DbTreeSearch<'_>,
) -> DbTreeAction {
    let mut action = DbTreeAction::default();
    ui.horizontal(|ui| {
        // Same header anatomy as the cloud tree: padded label so it matches
        // the buttons' box height, plain buttons, close hard right.
        egui::Frame::NONE
            .inner_margin(ui.style().spacing.button_padding)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(octa::i18n::t("db.tree_title"))
                        .text_style(egui::TextStyle::Button),
                );
            });
        if ui
            .button(octa::i18n::t("db.add_btn"))
            .on_hover_text(octa::i18n::t("db.add_btn_hint"))
            .clicked()
        {
            action.add_connection = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("×")
                .on_hover_text(octa::i18n::t("db.close_hint"))
                .clicked()
            {
                action.close = true;
            }
        });
    });

    if connections.is_empty() {
        if hidden.is_empty() {
            ui.label(
                egui::RichText::new(octa::i18n::t("db.no_connections"))
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
            );
        } else {
            action.show = sidebar_hidden::hidden_section(ui, "db_tree", hidden);
        }
        return action;
    }

    action.search_all = tree_filter::search_box(ui, "db_tree_search", search.query).search_all;
    let mut hit_action = DbTreeAction::default();
    action.cancel_search =
        tree_filter::search_results(ui, "db_tree_search_results", search.results, |ui, hit| {
            draw_hit(ui, hit, &mut hit_action);
        });
    action.open = hit_action.open;
    let needle = tree_filter::needle(search.query);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("db_tree_scroll")
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for conn in connections {
                let cx = TreeCtx {
                    listings,
                    expanded,
                    conn,
                    catalog: None,
                    indent: INDENT_PER_LEVEL,
                    filter: needle.as_deref(),
                    sign_in,
                };
                draw_connection(ui, cx, &mut action);
            }
            action.show = sidebar_hidden::hidden_section(ui, "db_tree", hidden);
        });
    action
}

/// The **Overview as table...** entry; true when clicked. Greyed on the row
/// of a connection with catalogs, whose catalogs are ticked one by one.
fn overview_entry(ui: &mut egui::Ui, needs_catalog: bool) -> bool {
    let clicked = octa::ui::menu_entry::menu_entry(
        ui,
        &octa::i18n::t("db_overview.tree_entry"),
        &octa::i18n::t("db_overview.tree_entry_hint"),
        needs_catalog
            .then(|| octa::i18n::t("greyed.pick_catalog_first"))
            .as_deref(),
    );
    if clicked {
        ui.close();
    }
    clicked
}

/// One deep-search hit: the table, and where it lives.
fn draw_hit(ui: &mut egui::Ui, hit: &DbHit, action: &mut DbTreeAction) {
    let place = match &hit.catalog {
        Some(cat) => format!("{} / {cat}.{}", hit.conn_name, hit.schema),
        None => format!("{} / {}", hit.conn_name, hit.schema),
    };
    let resp = ui
        .horizontal(|ui| {
            let resp = ui
                .add(egui::Label::new(&hit.table).sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "{place}\n{}",
                    octa::i18n::t("treesearch.result_hint")
                ));
            ui.label(
                egui::RichText::new(&place)
                    .small()
                    .color(ui.visuals().weak_text_color()),
            );
            resp
        })
        .inner;
    if resp.clicked() {
        action.open = Some((
            hit.conn_id.clone(),
            hit.catalog.clone(),
            hit.schema.clone(),
            hit.table.clone(),
        ));
    }
}

/// Whether anything already loaded under node `path` matches `needle`.
fn subtree_matches(
    listings: &HashMap<ConnSchema, DbListState>,
    conn_id: &str,
    path: &str,
    needle: &str,
) -> bool {
    let child = |name: &str| {
        let mut parts = split_path(path);
        parts.push(name);
        join_path(&parts)
    };
    match listings.get(&(conn_id.to_string(), path.to_string())) {
        Some(DbListState::Catalogs(names)) | Some(DbListState::Schemas(names)) => {
            names.iter().any(|n| {
                tree_filter::matches(n, needle)
                    || subtree_matches(listings, conn_id, &child(n), needle)
            })
        }
        Some(DbListState::Tables(names, _)) => {
            names.iter().any(|n| tree_filter::matches(n, needle))
        }
        Some(DbListState::Loading)
        | Some(DbListState::Error(_))
        | Some(DbListState::NeedsSignIn(_))
        | None => false,
    }
}

/// A connection row and, when open, its root level. `cx` is the root's
/// context: `filter` is the search box's needle, applied to the name here.
fn draw_connection(ui: &mut egui::Ui, cx: TreeCtx<'_>, action: &mut DbTreeAction) {
    let TreeCtx {
        listings,
        expanded,
        conn,
        filter,
        ..
    } = cx;
    let root_key = (conn.id.clone(), String::new());
    // Connections always stay listed: they are where a search starts. A
    // match below one opens it.
    let row = RowFilter::of(filter, &conn.name, |n| {
        subtree_matches(listings, &conn.id, "", n)
    });
    let is_open = expanded.contains(&root_key) || row == RowFilter::OpenForMatch;
    ui.horizontal(|ui| {
        let caret = if is_open { "▼" } else { "▶" };
        let resp = ui
            .add(
                egui::Label::new(format!(
                    "{caret} {} ({})",
                    conn.name,
                    engine_short(conn.engine)
                ))
                .sense(egui::Sense::click()),
            )
            .on_hover_text(conn.target_text())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            action.toggle = Some(root_key.clone());
        }
        resp.context_menu(|ui| {
            if overview_entry(ui, conn.engine.has_catalogs()) {
                action.overview = Some((conn.id.clone(), None, None));
            }
            add_library_entry(ui, action, &conn.name, conn, None, None, None);
            ui.separator();
            if sidebar_hidden::hide_entry(ui) {
                action.hide = Some(sidebar_hidden::key(sidebar_hidden::Kind::Db, &conn.id));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let refresh = ui
                .add_enabled(
                    is_open,
                    egui::Button::new(octa::i18n::t("db.refresh")).small(),
                )
                .on_hover_text(octa::i18n::t("db.refresh_hint"))
                .on_disabled_hover_text(octa::ui::menu_entry::disabled_tip(
                    &octa::i18n::t("db.refresh_hint"),
                    &octa::i18n::t("greyed.need_conn_open"),
                ));
            if refresh.clicked() {
                action.refresh = Some(conn.id.clone());
            }
            if conn.allow_writes {
                ui.label(
                    egui::RichText::new(octa::i18n::t("db.writes_on"))
                        .small()
                        .color(ui.visuals().warn_fg_color),
                )
                .on_hover_text(octa::i18n::t("db.allow_writes_hint"));
            }
        });
    });

    if is_open {
        // Root path is "": for a catalog engine it lists catalogs, else schemas.
        draw_level(
            ui,
            TreeCtx {
                filter: row.child_filter(filter),
                ..cx
            },
            "",
            action,
        );
    }
}

/// Render the children of the node at `path` (path == "" is the connection
/// root). `catalog` carries the catalog once we are below a catalog node, so
/// table opens qualify with the full three-part name.
/// What every level of the tree needs, minus the node it is drawing.
///
/// `indent` rides along because a child level is the parent's context with one
/// field changed (`TreeCtx { indent: cx.indent + INDENT_PER_LEVEL, ..cx }`),
/// which reads better than threading it as a separate positional `f32`.
#[derive(Clone, Copy)]
struct TreeCtx<'a> {
    listings: &'a HashMap<ConnSchema, DbListState>,
    expanded: &'a HashSet<ConnSchema>,
    conn: &'a DbConnection,
    catalog: Option<&'a str>,
    indent: f32,
    /// The search box's needle, while it still applies at this depth.
    filter: Option<&'a str>,
    /// Browser sign-ins started from the sidebar, by connection id.
    sign_in: &'a HashMap<String, SignInState>,
}

fn draw_level(ui: &mut egui::Ui, cx: TreeCtx<'_>, path: &str, action: &mut DbTreeAction) {
    let TreeCtx {
        listings,
        expanded,
        conn,
        indent,
        ..
    } = cx;
    // The child key for `name` under the current path.
    let child_key = |name: &str| -> String {
        let mut parts = split_path(path);
        parts.push(name);
        join_path(&parts)
    };
    match listings.get(&(conn.id.clone(), path.to_string())) {
        None | Some(DbListState::Loading) => loading_row(ui, indent),
        Some(DbListState::Error(msg)) => error_row(ui, indent, msg),
        Some(DbListState::NeedsSignIn(msg)) => sign_in_row(ui, cx, msg, action),
        Some(DbListState::Catalogs(cats)) => {
            for cat in cats {
                let child = child_key(cat);
                let row = RowFilter::of(cx.filter, cat, |n| {
                    subtree_matches(listings, &conn.id, &child, n)
                });
                if row == RowFilter::Hide {
                    continue;
                }
                let key = (conn.id.clone(), child.clone());
                let is_open = expanded.contains(&key) || row == RowFilter::OpenForMatch;
                let caret = if is_open { "▼" } else { "▶" };
                let resp = indented(ui, indent, |ui| {
                    ui.add(egui::Label::new(format!("{caret} {cat}")).sense(egui::Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                });
                if resp.clicked() {
                    action.toggle = Some(key.clone());
                }
                resp.context_menu(|ui| {
                    if overview_entry(ui, false) {
                        action.overview = Some((conn.id.clone(), Some(cat.clone()), None));
                    }
                    add_library_entry(ui, action, cat, conn, Some(cat), None, None);
                });
                if is_open {
                    draw_level(
                        ui,
                        TreeCtx {
                            catalog: Some(cat),
                            indent: indent + INDENT_PER_LEVEL,
                            filter: row.child_filter(cx.filter),
                            ..cx
                        },
                        &child,
                        action,
                    );
                }
            }
        }
        Some(DbListState::Schemas(schemas)) => {
            for schema in schemas {
                let child = child_key(schema);
                let row = RowFilter::of(cx.filter, schema, |n| {
                    subtree_matches(listings, &conn.id, &child, n)
                });
                if row == RowFilter::Hide {
                    continue;
                }
                let key = (conn.id.clone(), child.clone());
                let is_open = expanded.contains(&key) || row == RowFilter::OpenForMatch;
                let caret = if is_open { "▼" } else { "▶" };
                let resp = indented(ui, indent, |ui| {
                    ui.add(
                        egui::Label::new(format!("{caret} {schema}")).sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                });
                if resp.clicked() {
                    action.toggle = Some(key.clone());
                }
                resp.context_menu(|ui| {
                    if ui
                        .button(octa::i18n::t("db.export_tables"))
                        .on_hover_text(octa::i18n::t("db.export_tables_hint"))
                        .clicked()
                    {
                        action.export = Some((
                            conn.id.clone(),
                            cx.catalog.map(str::to_string),
                            schema.clone(),
                            None,
                        ));
                        ui.close();
                    }
                    if overview_entry(ui, false) {
                        action.overview = Some((
                            conn.id.clone(),
                            cx.catalog.map(str::to_string),
                            Some(schema.clone()),
                        ));
                    }
                    add_library_entry(ui, action, schema, conn, cx.catalog, Some(schema), None);
                });
                if is_open {
                    draw_tables(
                        ui,
                        TreeCtx {
                            indent: indent + INDENT_PER_LEVEL,
                            filter: row.child_filter(cx.filter),
                            ..cx
                        },
                        schema,
                        &child,
                        action,
                    );
                }
            }
        }
        Some(DbListState::Tables(..)) => {}
    }
}

/// Render one expanded schema's table list. `catalog`/`schema` build the open
/// and copy actions; `path` is the schema node's key.
fn draw_tables(
    ui: &mut egui::Ui,
    cx: TreeCtx<'_>,
    // `schema` and `path` are both `&str` and were adjacent in the old
    // positional list: swapping them compiled and listed the wrong node's
    // tables. Two arguments rather than eight makes that visible.
    schema: &str,
    path: &str,
    action: &mut DbTreeAction,
) {
    let TreeCtx {
        listings,
        conn,
        catalog,
        indent,
        filter,
        ..
    } = cx;
    match listings.get(&(conn.id.clone(), path.to_string())) {
        None | Some(DbListState::Loading) => loading_row(ui, indent),
        Some(DbListState::Error(msg)) => error_row(ui, indent, msg),
        Some(DbListState::NeedsSignIn(msg)) => sign_in_row(ui, cx, msg, action),
        Some(DbListState::Catalogs(_)) | Some(DbListState::Schemas(_)) => {}
        Some(DbListState::Tables(tables, views)) => {
            for table in tables {
                if filter.is_some_and(|n| !tree_filter::matches(table, n)) {
                    continue;
                }
                let resp = indented(ui, indent, |ui| {
                    octa::ui::view_mark::marked(ui, views.contains(table), |ui| {
                        ui.add(egui::Label::new(table).sense(egui::Sense::click()))
                    })
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(octa::i18n::t("db.open_hint"))
                });
                if resp.clicked() {
                    action.open = Some((
                        conn.id.clone(),
                        catalog.map(str::to_string),
                        schema.to_string(),
                        table.clone(),
                    ));
                }
                resp.context_menu(|ui| {
                    if ui
                        .button(octa::i18n::t("db.export_table"))
                        .on_hover_text(octa::i18n::t("db.export_table_hint"))
                        .clicked()
                    {
                        action.export = Some((
                            conn.id.clone(),
                            catalog.map(str::to_string),
                            schema.to_string(),
                            Some(table.clone()),
                        ));
                        ui.close();
                    }
                    if ui.button(octa::i18n::t("db.copy_to")).clicked() {
                        action.copy = Some((
                            conn.id.clone(),
                            catalog.map(str::to_string),
                            schema.to_string(),
                            table.clone(),
                        ));
                        ui.close();
                    }
                    if ui
                        .button(octa::i18n::t("db.show_metadata"))
                        .on_hover_text(octa::i18n::t("db.show_metadata_hint"))
                        .clicked()
                    {
                        action.metadata = Some((
                            conn.id.clone(),
                            catalog.map(str::to_string),
                            schema.to_string(),
                            table.clone(),
                        ));
                        ui.close();
                    }
                    add_library_entry(ui, action, table, conn, catalog, Some(schema), Some(table));
                });
            }
        }
    }
}

/// **Add as library...** in a node's menu: the library form opens with this
/// part of the connection in it, and `name` as the suggested name.
fn add_library_entry(
    ui: &mut egui::Ui,
    action: &mut DbTreeAction,
    name: &str,
    conn: &DbConnection,
    catalog: Option<&str>,
    schema: Option<&str>,
    table: Option<&str>,
) {
    if ui
        .button(octa::i18n::t("library.add_as"))
        .on_hover_text(octa::i18n::t("library.add_as_hint"))
        .clicked()
    {
        action.add_library = Some((
            name.to_string(),
            octa::sql::library::LibrarySource::Db {
                connection: conn.id.clone(),
                catalog: catalog.map(str::to_string),
                schema: schema.map(str::to_string),
                table: table.map(str::to_string),
            },
        ));
        ui.close();
    }
}

fn loading_row(ui: &mut egui::Ui, indent: f32) {
    indented(ui, indent, |ui| {
        ui.add(egui::Spinner::new().size(12.0));
        ui.label(octa::i18n::t("db.loading"));
    });
}

/// A listing that needs a browser sign-in: the error, and the button that
/// fixes it, as the cloud tree offers on its connections.
fn sign_in_row(ui: &mut egui::Ui, cx: TreeCtx<'_>, msg: &str, action: &mut DbTreeAction) {
    error_row(ui, cx.indent, msg);
    indented(ui, cx.indent, |ui| {
        if sign_in_controls(ui, cx.sign_in.get(&cx.conn.id)) {
            action.sign_in = Some(cx.conn.id.clone());
        }
    });
}

/// The Sign in button, or the spinner while the browser is open; true when
/// the button was clicked.
pub(crate) fn sign_in_controls(ui: &mut egui::Ui, state: Option<&SignInState>) -> bool {
    if matches!(state, Some(SignInState::InProgress)) {
        ui.add(egui::Spinner::new().size(12.0));
        ui.label(octa::i18n::t("db.signin_needed"));
        return false;
    }
    let clicked = ui
        .small_button(octa::i18n::t("db.signin_button"))
        .on_hover_text(octa::i18n::t("db.signin_button_hint"))
        .clicked();
    if let Some(SignInState::Failed(e)) = state {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("{} {e}", octa::i18n::t("cloud.sign_in_failed")),
        );
    }
    clicked
}

fn error_row(ui: &mut egui::Ui, indent: f32, msg: &str) {
    indented(ui, indent, |ui| {
        octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, msg);
    });
}

/// Run `body` inside a left-indented horizontal row, returning its value.
fn indented<R>(ui: &mut egui::Ui, indent: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        body(ui)
    })
    .inner
}

/// Short engine label after a connection name (full names in the tooltip).
fn engine_short(engine: DbEngine) -> &'static str {
    match engine {
        DbEngine::Postgres => "Postgres",
        DbEngine::MySql => "MySQL",
        DbEngine::Mssql => "MSSQL",
        DbEngine::Oracle => "Oracle",
        DbEngine::Redshift => "Redshift",
        DbEngine::CockroachDb => "CockroachDB",
        DbEngine::YugabyteDb => "YugabyteDB",
        DbEngine::Hana => "HANA",
        DbEngine::MongoDb => "MongoDB",
        DbEngine::Cassandra => "Cassandra",
        DbEngine::Elasticsearch => "Elasticsearch",
        DbEngine::OpenSearch => "OpenSearch",
        DbEngine::DynamoDb => "DynamoDB",
        DbEngine::CosmosDb => "Cosmos DB",
        DbEngine::Firestore => "Firestore",
        DbEngine::ClickHouse => "ClickHouse",
        DbEngine::Exasol => "Exasol",
        DbEngine::Trino => "Trino",
        DbEngine::Athena => "Athena",
        DbEngine::Snowflake => "Snowflake",
        DbEngine::Databricks => "Databricks",
        DbEngine::BigQuery => "BigQuery",
        DbEngine::DuckDb => "DuckDB",
        DbEngine::Sqlite => "SQLite",
    }
}

#[cfg(test)]
#[path = "db_tree_tests.rs"]
mod tests;
