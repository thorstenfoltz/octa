//! Render the SQL editor panel and apply the user's actions: run query,
//! clear result, export result, plus the multi-table workspace controls
//! (add table, attach DB, detach, refresh `data`, write result to DB).
//! The panel is only visible while the active tab is in Table view.

mod explain;
mod file;
pub(crate) mod job;
mod render;
mod run;
mod server;
pub(crate) mod workspace;

use eframe::egui;

use octa::data::ViewMode;
use octa::sql::{RegisteredTable, TableOrigin};
use octa::ui;
use octa::ui::table_view::TableViewState;

use super::state::{InspectorCacheEntry, OctaApp, TabState};

use crate::view_modes;
use crate::view_modes::sql::{
    DbAttachEntry, LibraryRow, LibraryRowState, LibraryTableRow, WorkspaceRow,
};
use octa::ui::db_drill::NodeListing;

/// The columns of a table copied into SQL as `table` that go by another name
/// there (see [`octa::sql::sql_column_names`]), one sentence each.
pub(super) fn renamed_notes(table: &str, columns: &[octa::data::ColumnInfo]) -> Vec<String> {
    octa::sql::renamed_columns(columns)
        .iter()
        .map(|(column, sql)| octa::sql::renamed_note(table, column, sql, false))
        .collect()
}

/// Puts `notes` in the status line; none leaves it alone.
pub(super) fn say_notes(status: &mut Option<(String, std::time::Instant)>, notes: &[String]) {
    if !notes.is_empty() {
        *status = Some((notes.join("\n"), std::time::Instant::now()));
    }
}

/// Identity of the entry currently selected in the workspace tree. Drives
/// the inspector pane and the cache key for fetched introspection results.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum InspectorTarget {
    /// A workspace table registered under `sql_name` (the active `data`
    /// table, an `--sql-table` extra, etc.).
    RegisteredTable { sql_name: String },
    /// A table of a library, by the parts a query writes (library first).
    LibraryTable { parts: Vec<String> },
}

impl InspectorTarget {
    /// Fully qualified SQL identifier the user would type to reference this
    /// entry. Used by the inspector's Copy / Insert / Run buttons.
    pub fn qualified_sql(&self) -> String {
        match self {
            InspectorTarget::RegisteredTable { sql_name } => sql_name.clone(),
            InspectorTarget::LibraryTable { parts } => parts.join("."),
        }
    }
}

/// Outcome of a finished "Run on server" query, written by the worker.
pub(crate) enum ServerQueryDone {
    /// A SELECT: the fetched rows (boxed: a `DataTable` inline would dwarf
    /// the other variants).
    Rows(Box<octa::data::DataTable>),
    /// A mutation: rows affected.
    Affected(u64),
    /// Explain: the plan, nothing ran.
    Plan(Box<octa::sql::explain::Plan>),
    Failed(String),
}

/// One in-flight "Run on server" query (at most one at a time, app-wide).
pub(crate) struct SqlServerJob {
    /// The editor pane (`SqlPane.id`) the query was started from. Pane ids
    /// are unique across tabs, so the result finds its pane after tabs were
    /// reordered or closed, or other panes closed.
    pub(crate) pane_id: u64,
    pub(crate) query: String,
    /// When the query was sent, so the history can record what it cost. The
    /// wall-clock round trip is the number a user cares about here.
    pub(crate) started: std::time::Instant,
    /// The outcome, plus the SQL actually sent: it differs from `query` when
    /// the server refused an unquoted identifier and the worker quoted it.
    pub(crate) result: std::sync::Arc<std::sync::Mutex<Option<(ServerQueryDone, String)>>>,
    /// Cancel handle delivered by the worker once the connection is up.
    pub(crate) cancel: SharedCancel,
}

/// Shared slot for a connector's thread-safe cancel closure.
pub(crate) type SharedCancel = std::sync::Arc<std::sync::Mutex<Option<Box<dyn Fn() + Send>>>>;

impl OctaApp {
    /// Analyse -> SQL and its shortcut: hide the panel, or open it the way
    /// [`Self::open_sql_panel`] does.
    pub(crate) fn toggle_sql_panel(&mut self, idx: usize) {
        let tab = &mut self.tabs[idx];
        if tab.sql_panel_open {
            tab.sql_panel_open = false;
            tab.sql_maximised = false;
        } else {
            self.open_sql_panel(idx);
        }
    }

    /// Show the SQL panel on tab `idx`, editor focused. An empty tab has no
    /// table for the panel to sit beside, so there it fills the window; the
    /// header's Restore button docks it again.
    pub(crate) fn open_sql_panel(&mut self, idx: usize) {
        let tab = &mut self.tabs[idx];
        tab.sql_panel_open = true;
        tab.sql.focus_pending = true;
        if !tab.has_own_content() {
            tab.sql_maximised = true;
        }
    }
}

/// One sidebar listing as the library form's picker needs it. Which level the names
/// belong to is the node path's depth, exactly as the sidebar's worker
/// decides it, so the three list variants collapse into one.
pub(crate) fn node_listing(state: &super::db_browser::DbListState) -> NodeListing {
    use super::db_browser::DbListState;
    match state {
        DbListState::Loading => NodeListing::Loading,
        DbListState::Catalogs(v) | DbListState::Schemas(v) | DbListState::Tables(v, _) => {
            NodeListing::Ready(v.clone())
        }
        DbListState::Error(e) | DbListState::NeedsSignIn(e) => NodeListing::Failed(e.clone()),
    }
}

/// Build a `WorkspaceRow` slice describing the tab's current SQL workspace.
/// Returns an empty pair when the workspace hasn't been instantiated yet
/// (the panel renders a placeholder "only `data`" header in that case).
pub(super) fn workspace_snapshot(tab: &TabState) -> Vec<WorkspaceRow> {
    let mut tables: Vec<WorkspaceRow> = Vec::new();
    if let Some(ws) = tab.sql_workspace.as_ref() {
        let mut rows: Vec<&RegisteredTable> = ws.list_tables();
        rows.sort_by(|a, b| {
            // Surface `data` first regardless of alphabetical order.
            let a_active = matches!(a.origin, TableOrigin::ActiveTab);
            let b_active = matches!(b.origin, TableOrigin::ActiveTab);
            b_active.cmp(&a_active).then(a.sql_name.cmp(&b.sql_name))
        });
        for r in rows {
            let is_active = matches!(r.origin, TableOrigin::ActiveTab);
            let origin_display = if is_active {
                match &tab.table.source_path {
                    Some(p) => octa::i18n::t("gui.sql_active_tab_path").replace("{path}", p),
                    None => octa::i18n::t("gui.sql_active_tab"),
                }
            } else {
                r.origin.display()
            };
            tables.push(WorkspaceRow {
                sql_name: r.sql_name.clone(),
                origin: origin_display,
                row_count: r.row_count,
                is_active,
            });
        }
    } else if tab.table.col_count() > 0 {
        // Stub row so the panel header reads "Workspace (only `data`)" even
        // before the user has triggered any SQL action. The actual workspace
        // is built on first action. An empty tab has no `data` at all.
        let origin_display = match &tab.table.source_path {
            Some(p) => octa::i18n::t("gui.sql_active_tab_path").replace("{path}", p),
            None => octa::i18n::t("gui.sql_active_tab"),
        };
        tables.push(WorkspaceRow {
            sql_name: "data".to_string(),
            origin: origin_display,
            row_count: tab.table.row_count(),
            is_active: true,
        });
    }
    tables
}

/// A listing the libraries' tree needs and the sidebars' caches lack: the
/// panel hands it to the sidebar's worker. Only an opened node asks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ListingRequest {
    Db {
        conn_id: String,
        path: String,
    },
    Cloud {
        conn_id: String,
        prefix: String,
    },
    /// Everything below `prefix`, for a cloud library with subfolders.
    CloudTree {
        conn_id: String,
        prefix: String,
    },
}

/// The Databases sidebar node that lists a database library's own level:
/// its schemas (a whole database) or its tables (one schema), as path parts.
/// `None` when the sidebar cannot list it (a catalog engine with no catalog).
fn db_root(
    conn: &octa::db::DbConnection,
    catalog: Option<&str>,
    schema: Option<&str>,
    shape: octa::sql::library::Shape,
) -> Option<Vec<String>> {
    use octa::sql::library::Shape;
    let catalogs = conn.engine.has_catalogs();
    let cat = || catalog.map(str::to_string);
    match (shape, schema) {
        (Shape::Bare, _) => None,
        (Shape::Two, Some(s)) if catalogs => Some(vec![cat()?, s.to_string()]),
        (Shape::Two, Some(s)) => Some(vec![s.to_string()]),
        // A SQLite file has one schema; MySQL's database is its schema.
        (Shape::Two, None) => Some(vec![match conn.engine {
            octa::db::DbEngine::MySql => conn.database.clone(),
            _ => "main".to_string(),
        }]),
        (Shape::Three, _) if catalogs => Some(vec![cat()?]),
        (Shape::Three, _) => Some(Vec::new()),
    }
}

/// The saved libraries as the workspace tree shows them: Settings, what this
/// tab's queries did with each, and what the Databases and Cloud sidebars
/// have listed. Connects to nothing: an opened node whose listing is missing
/// comes back as a [`ListingRequest`] for the caller to start.
pub(crate) fn library_rows(
    settings: &octa::ui::settings::AppSettings,
    tab: &TabState,
    db_listings: &std::collections::HashMap<
        crate::app::db_browser::ConnSchema,
        crate::app::db_browser::DbListState,
    >,
    cloud_listings: &std::collections::HashMap<
        crate::app::cloud_browser::ConnPrefix,
        crate::app::cloud_browser::ListState,
    >,
) -> (Vec<LibraryRow>, Vec<ListingRequest>) {
    use crate::app::cloud_browser::ListState;
    use crate::app::db_browser::{DbListState, join_path};
    use crate::view_modes::sql::{LibrarySchemaRow, LibraryTree};
    use octa::sql::library::{LibrarySource, LibraryState, Member, Shape};
    let used = tab.sql_workspace.as_ref().map(|ws| ws.libraries());
    let now = octa::sql::library::cache::now_unix();
    let expanded = &tab.sql_workspace_tree_expanded;
    let path_of =
        |parts: &[String]| join_path(&parts.iter().map(String::as_str).collect::<Vec<_>>());
    let mut wanted = Vec::new();
    let mut rows = Vec::new();
    for (info, lib) in octa::sql::library::env::listing(settings)
        .into_iter()
        .zip(&settings.libraries)
    {
        let usage = used.and_then(|u| u.get(&info.name));
        let state = match (&info.problem, usage.map(|u| &u.state)) {
            (Some(p), _) => LibraryRowState::Error(p.clone()),
            (None, None) => LibraryRowState::NotUsed,
            (None, Some(LibraryState::Ready)) => LibraryRowState::Ready,
            (None, Some(LibraryState::Failed(e))) => LibraryRowState::Error(e.clone()),
            (None, Some(LibraryState::NeedsSignIn { connection })) => {
                LibraryRowState::SignIn(connection.clone())
            }
        };
        let lib_key = format!("lib:{}", info.name);
        let hidden = settings
            .hidden_in_sidebar
            .contains(&crate::app::sidebar_hidden::key(
                crate::app::sidebar_hidden::Kind::Library,
                &lib.id,
            ));
        // A hidden library is not drawn, so it asks for no listing either.
        let open = !hidden && expanded.contains(&lib_key);
        let table = |parts: Vec<String>| {
            let written = parts.join(".");
            LibraryTableRow {
                fetched_secs_ago: usage
                    .and_then(|u| u.copy_of(&written))
                    .map(|c| now.saturating_sub(c.fetched_at)),
                parts,
            }
        };
        let schema_key = |s: &str| format!("{lib_key}\u{1f}{s}");
        // Members a query or the disk named: a whole database groups them by
        // schema, so its schemas open without connecting again.
        let of_members = |members: &[Member]| -> LibraryTree {
            if info.shape != Some(Shape::Three) {
                return LibraryTree::Tables(
                    members
                        .iter()
                        .map(|m| table(vec![info.name.clone(), m.name.clone()]))
                        .collect(),
                );
            }
            let mut schemas: Vec<LibrarySchemaRow> = Vec::new();
            for m in members {
                let s = m.schema.clone().unwrap_or_else(|| "main".to_string());
                let row = table(vec![info.name.clone(), s.clone(), m.name.clone()]);
                match schemas.iter_mut().find(|x| x.name == s) {
                    Some(x) => {
                        if let LibraryTree::Tables(ts) = &mut x.tables {
                            ts.push(row);
                        }
                    }
                    None => schemas.push(LibrarySchemaRow {
                        key: schema_key(&s),
                        open: expanded.contains(&schema_key(&s)),
                        name: s,
                        tables: LibraryTree::Tables(vec![row]),
                    }),
                }
            }
            LibraryTree::Schemas(schemas)
        };
        let members = usage.and_then(|u| u.members.as_deref());
        let tree = match (&lib.source, info.shape) {
            (_, None) => LibraryTree::AfterQuery,
            (_, Some(Shape::Bare)) => LibraryTree::Tables(vec![table(vec![info.name.clone()])]),
            (
                LibrarySource::Db {
                    connection,
                    catalog,
                    schema,
                    ..
                },
                Some(shape),
            ) => {
                let root = settings
                    .db_connections
                    .iter()
                    .find(|c| &c.id == connection)
                    .and_then(|c| db_root(c, catalog.as_deref(), schema.as_deref(), shape));
                // One node of the sidebar's cache: its names, or what to show
                // instead. A missing node is asked for while `open`.
                let node = |parts: &[String],
                            open: bool,
                            wanted: &mut Vec<ListingRequest>|
                 -> Result<Vec<String>, LibraryTree> {
                    let path = path_of(parts);
                    match db_listings.get(&(connection.clone(), path.clone())) {
                        Some(
                            DbListState::Catalogs(n)
                            | DbListState::Schemas(n)
                            | DbListState::Tables(n, _),
                        ) => Ok(n.clone()),
                        Some(DbListState::Loading) => Err(LibraryTree::Loading),
                        Some(DbListState::Error(e)) => Err(LibraryTree::Error(e.clone())),
                        Some(DbListState::NeedsSignIn(_)) => {
                            Err(LibraryTree::SignIn(connection.clone()))
                        }
                        None if open => {
                            wanted.push(ListingRequest::Db {
                                conn_id: connection.clone(),
                                path,
                            });
                            Err(LibraryTree::Loading)
                        }
                        None => Err(LibraryTree::AfterQuery),
                    }
                };
                match root {
                    None => members.map_or(LibraryTree::AfterQuery, of_members),
                    Some(root) => {
                        let listed =
                            db_listings.contains_key(&(connection.clone(), path_of(&root)));
                        match members {
                            // A query listed it already: no need to connect.
                            Some(m) if !listed => of_members(m),
                            _ => match node(&root, open, &mut wanted) {
                                Err(tree) => tree,
                                Ok(names) if shape == Shape::Two => LibraryTree::Tables(
                                    names
                                        .into_iter()
                                        .map(|t| table(vec![info.name.clone(), t]))
                                        .collect(),
                                ),
                                Ok(names) => LibraryTree::Schemas(
                                    names
                                        .into_iter()
                                        .map(|name| {
                                            let key = schema_key(&name);
                                            let open = expanded.contains(&key);
                                            let mut parts = root.clone();
                                            parts.push(name.clone());
                                            let tables = match node(&parts, open, &mut wanted) {
                                                Ok(ts) => LibraryTree::Tables(
                                                    ts.into_iter()
                                                        .map(|t| {
                                                            table(vec![
                                                                info.name.clone(),
                                                                name.clone(),
                                                                t,
                                                            ])
                                                        })
                                                        .collect(),
                                                ),
                                                Err(tree) => tree,
                                            };
                                            LibrarySchemaRow {
                                                name,
                                                key,
                                                open,
                                                tables,
                                            }
                                        })
                                        .collect(),
                                ),
                            },
                        }
                    }
                }
            }
            (LibrarySource::Cloud { connection, key }, Some(_))
                if lib.subfolders != octa::sql::library::Subfolders::Off
                    && (key.is_empty() || key.ends_with('/')) =>
            {
                let tree_key = octa::sql::library::assign::tree_listing_key(key);
                match (cloud_listings.get(&(connection.clone(), tree_key)), members) {
                    (Some(ListState::Ready(entries)), _) => {
                        of_members(&octa::sql::library::assign::cloud_tree_members(
                            entries,
                            key,
                            lib.subfolders,
                        ))
                    }
                    (Some(ListState::Loading), _) => LibraryTree::Loading,
                    (Some(ListState::Error(e)), _) => LibraryTree::Error(e.clone()),
                    (None, Some(m)) => of_members(m),
                    (None, None) if open => {
                        wanted.push(ListingRequest::CloudTree {
                            conn_id: connection.clone(),
                            prefix: key.clone(),
                        });
                        LibraryTree::Loading
                    }
                    (None, None) => LibraryTree::AfterQuery,
                }
            }
            (LibrarySource::Cloud { connection, key }, Some(_)) => {
                match (
                    cloud_listings.get(&(connection.clone(), key.clone())),
                    members,
                ) {
                    (Some(ListState::Ready(entries)), _) => {
                        of_members(&octa::sql::library::assign::object_members(entries))
                    }
                    (Some(ListState::Loading), _) => LibraryTree::Loading,
                    (Some(ListState::Error(e)), _) => LibraryTree::Error(e.clone()),
                    (None, Some(m)) => of_members(m),
                    (None, None) if open => {
                        wanted.push(ListingRequest::Cloud {
                            conn_id: connection.clone(),
                            prefix: key.clone(),
                        });
                        LibraryTree::Loading
                    }
                    (None, None) => LibraryTree::AfterQuery,
                }
            }
            (LibrarySource::Local { path, .. }, Some(_)) => match members {
                Some(m) => of_members(m),
                None if open && path.is_dir() => of_members(
                    &octa::sql::library::assign::folder_members_cached(path, lib.subfolders),
                ),
                None if open => match octa::sql::library::assign::file_members_cached(path) {
                    Ok(m) => of_members(&m),
                    Err(e) => LibraryTree::Error(e),
                },
                None => LibraryTree::AfterQuery,
            },
        };
        rows.push(LibraryRow {
            id: lib.id.clone(),
            name: info.name,
            hidden,
            kind: info.kind,
            source: info.source,
            write_as: info.write_as,
            state,
            tree,
        });
    }
    (rows, wanted)
}

/// Construct the per-tab SQL workspace on first use, registering the tab's
/// current table as `data`. Errors leave `tab.sql_workspace` as None and
/// surface through `tab.sql.error`.
/// Where a tab's queries run, as the history records it: the connection the
/// editor targets, else the database, cloud object or file the tab was opened
/// from, else one shared scratch source.
pub(crate) fn sql_history_scope(tab: &TabState) -> String {
    use octa::sql::history;
    if let Some(conn_id) = tab.sql_target.as_deref() {
        return history::db_scope(conn_id);
    }
    if let Some(origin) = tab.db_origin.as_ref() {
        return history::db_scope(&origin.conn_id);
    }
    if let Some(origin) = tab.cloud_origin.as_ref() {
        return history::cloud_scope(&origin.conn_id, &origin.key);
    }
    match tab.table.source_path.as_deref() {
        Some(path) => history::file_scope(path),
        None => "scratch".to_string(),
    }
}

/// The table a tab was opened from, but only while the editor targets that
/// same connection: the table name the hint, the autocomplete and Ask SQL
/// address. A tab pointed at some other connection has no table there.
impl OctaApp {
    /// **Format** (button or shortcut) on the active tab's SQL editor, in the
    /// dialect of wherever the query runs: DuckDB reads like Postgres, and
    /// SQL Server needs `[bracketed names]` kept whole.
    pub(crate) fn format_sql_editor(&mut self, ctx: &egui::Context) {
        let tab = &self.tabs[self.active_tab];
        let target = tab
            .sql_target
            .as_deref()
            .and_then(|id| self.find_db_conn(id));
        let dialect = octa::sql::format::FormatDialect::for_target(target.map(|c| c.engine));
        let opts = self.settings.sql_format.clone();
        let tab = &mut self.tabs[self.active_tab];
        crate::view_modes::sql::format_in_editor(ctx, &mut tab.sql, &opts, dialect);
    }
}

pub(crate) fn server_origin(tab: &TabState) -> Option<&super::state::DbOrigin> {
    tab.db_origin
        .as_ref()
        .filter(|o| tab.sql_target.as_deref() == Some(o.conn_id.as_str()))
}

/// Whether Ask has a table to write against without being told: the tab's own,
/// where the query will run. Otherwise only a table the question names counts,
/// and with none the query is written with placeholder names.
pub(crate) fn ask_table_chosen(tab: &TabState) -> bool {
    server_origin(tab).is_some() || (tab.sql_target.is_none() && tab.table.col_count() > 0)
}

/// Column names of live-server tables for the editor's autocomplete, keyed by
/// `(conn_id, schema, table)`. `None` while the fetch runs or after it failed,
/// so a table is asked about once per session.
pub(crate) type ServerColumns = std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<(String, String, String), Option<Vec<String>>>>,
>;

/// Record an executed query, in the app's list and in the persisted history.
/// Skips blank queries; a no-op when the user has history switched off.
///
/// `enabled` and `limit` are read from settings by the caller, because every
/// call site already holds the tab mutably.
pub(super) fn record_sql_history(
    history: &mut Vec<octa::sql::history::SqlHistoryEntry>,
    tab: &TabState,
    query: &str,
    started: std::time::Instant,
    rows: usize,
    enabled: bool,
    limit: usize,
) {
    if !enabled {
        return;
    }
    let entry = octa::sql::history::SqlHistoryEntry {
        query: query.trim().to_string(),
        at_unix: octa::sql::history::now_unix(),
        duration_ms: started.elapsed().as_millis() as u64,
        rows,
        source: sql_history_scope(tab),
    };
    // The in-memory copy is what the History menu draws; the store is what
    // survives a restart. Same fold, so the two never diverge.
    octa::sql::history::fold(history, entry.clone(), limit);
    octa::sql::history::record(entry, enabled, limit);
}

/// Mark the cells/rows that a SQL mutation changed (positional diff of the
/// pre/post tables via `compare_ordered`) so the user can see the effect, and
/// arm the timed clear. Cells that differ get a cell mark; rows that only exist
/// in the new table (inserts / longer result) get a row mark. No-op when the
/// feature is off or nothing changed. The new table is already `tab.table`.
pub(crate) fn apply_change_highlight(
    tab: &mut TabState,
    before: &octa::data::DataTable,
    keys: &[String],
    enabled: bool,
    secs: u32,
) {
    use octa::data::{MarkColor, MarkKey};
    let after = &mut tab.table;
    // Clear any still-pending highlight from a previous mutation first.
    for key in tab.sql_diff_marks.drain(..) {
        after.clear_mark(key);
    }
    tab.sql_diff_highlight_until = None;
    if !enabled {
        return;
    }
    // Exact on purpose: a sync, or a change highlight, must see every difference.
    // With key columns (a database table's primary key) rows are matched by
    // key, so an insert in the middle does not shift every row below it.
    let opts = octa::data::compare::CompareOptions::default();
    let result = if keys.is_empty() {
        octa::data::compare::compare_ordered(before, after, &opts)
    } else {
        octa::data::compare::compare_join(before, after, keys, &opts)
            .unwrap_or_else(|_| octa::data::compare::compare_ordered(before, after, &opts))
    };
    let mut marks: Vec<MarkKey> = Vec::new();
    for change in &result.changed {
        for name in &change.changed_columns {
            if let Some(col) = after.columns.iter().position(|c| &c.name == name) {
                marks.push(MarkKey::Cell(change.row_b, col));
            }
        }
    }
    for &row in &result.only_in_b {
        marks.push(MarkKey::Row(row));
    }
    if marks.is_empty() {
        return;
    }
    for key in &marks {
        after.set_mark(key.clone(), MarkColor::Green);
    }
    tab.sql_diff_marks = marks;
    tab.sql_diff_highlight_until =
        Some(std::time::Instant::now() + std::time::Duration::from_secs(secs.max(1) as u64));
}

/// The tab's table as `data` last copied it. At millions of rows a copy is
/// seconds of frozen window, so a Run copies again only once the table no
/// longer matches this.
#[derive(Clone, PartialEq)]
pub(crate) struct DataStamp {
    /// Rows address, shape, offset, columns and edit count: every way the
    /// table can be replaced or changed under a feed.
    rows: crate::app::slice_feed::RowsStamp,
    undo: usize,
    redo: usize,
}

impl DataStamp {
    pub(crate) fn of(table: &octa::data::DataTable) -> Self {
        Self {
            rows: crate::app::slice_feed::RowsStamp::of(table),
            undo: table.undo_stack.len(),
            redo: table.redo_stack.len(),
        }
    }

    /// The part of the stamp a feed checks while it hands rows over.
    pub(crate) fn rows(&self) -> &crate::app::slice_feed::RowsStamp {
        &self.rows
    }
}

/// Forget a stamp the table has moved away from, once per frame for every
/// tab. Checking only at Run would miss an undo followed by a new edit,
/// which ends on the counts the stamp holds.
// ponytail: still matches a table freed and replaced by one of the same
// shape at its old address within one frame, and a write that pushes no undo
// entry and changes no type, count or offset (the trim banner's Dismiss
// forgets the stamp itself); a content hash per frame would cost what the
// stamp saves.
pub(super) fn forget_stale_data(tab: &mut TabState) {
    if tab
        .sql_data_stamp
        .as_ref()
        .is_some_and(|stamp| *stamp != DataStamp::of(&tab.table))
    {
        tab.sql_data_stamp = None;
    }
}

/// Point `data` at the tab's table: a view over the file for a large-file
/// tab, whose table is only the page on screen, otherwise a copy of the rows
/// with pending edits (the copy reads cells through `DataTable::get`). The
/// copy is skipped while `data` still holds the table as it is now.
pub(super) fn register_active_data(tab: &mut TabState) -> anyhow::Result<()> {
    let Some(ws) = tab.sql_workspace.as_mut() else {
        return Ok(());
    };
    if let (Some(large), Some(path)) = (&tab.large, &tab.table.source_path) {
        return ws.set_active_scan(std::path::Path::new(path), large.row_count());
    }
    let stamp = DataStamp::of(&tab.table);
    // The workspace list can remove `data`.
    let registered = ws.list_tables().iter().any(|t| t.sql_name == "data");
    if registered && tab.sql_data_stamp.as_ref() == Some(&stamp) {
        return Ok(());
    }
    tab.sql_data_stamp = None;
    // An empty tab still gets a workspace, to ATTACH servers and query them;
    // a zero-column table cannot be registered.
    if tab.table.col_count() == 0 {
        return Ok(());
    }
    ws.set_active_table(&tab.table)?;
    tab.sql_data_stamp = Some(stamp);
    Ok(())
}

/// Make sure the tab has a workspace, and that it compares dates and times the
/// way Settings says now.
pub(super) fn ensure_workspace(tab: &mut TabState) {
    ensure_workspace_with(tab, octa::sql::by_moment());
}

fn ensure_workspace_with(tab: &mut TabState, by_moment: bool) {
    if let Some(ws) = tab.sql_workspace.as_mut() {
        // While a worker holds the workspace it finishes as it began; the
        // panel asks again every frame.
        if tab.sql_job.is_some() || tab.sql_other_tabs.is_some() {
            return;
        }
        match ws.set_by_moment(by_moment) {
            Ok(false) => {}
            Ok(true) => {
                // Every table was copied the other way: copy them again.
                tab.sql_data_stamp = None;
                tab.sql_auto_register_sig.clear();
                tab.sql_inspector_cache.clear();
            }
            Err(e) => tab.sql.error = Some(format!("{e:#}")),
        }
        return;
    }
    // Only the workspace: `data` is copied by a job (`start_sql_job`) when
    // the panel opens and before a Run, off the window thread.
    let made = octa::sql::SqlWorkspace::new().and_then(|mut ws| {
        ws.set_by_moment(by_moment)?;
        Ok(ws)
    });
    match made {
        Ok(ws) => {
            tab.sql_workspace = Some(ws);
        }
        Err(e) => {
            tab.sql.error =
                Some(octa::i18n::t("gui.sql_ws_failed").replace("{error}", &format!("{e:#}")));
        }
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
