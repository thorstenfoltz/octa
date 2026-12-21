use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};

/// A large-file tab holds one page, but its `data` is the whole file: before
/// this, the panel copied the page and answered about 2,000 rows.
#[test]
fn a_large_file_tab_queries_the_whole_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.csv");
    let mut csv = String::from("id,name\n");
    for i in 0..5000 {
        csv.push_str(&format!("{i},row {i}\n"));
    }
    std::fs::write(&path, csv).unwrap();

    let large = octa::formats::large::open(&path).unwrap();
    let mut tab = TabState::new(octa::data::SearchMode::default());
    tab.table = large.page(0, 2000, None, None).unwrap();
    tab.table.source_path = Some(path.to_string_lossy().to_string());
    tab.large = Some(large);

    ensure_workspace(&mut tab);
    register_active_data(&mut tab).unwrap();
    assert_eq!(data_cell(&mut tab, "SELECT count(*) FROM data"), "5000");
}

fn first_cell(tab: &mut TabState, query: &str) -> String {
    let ws = tab.sql_workspace.as_mut().unwrap();
    ws.execute(query).unwrap().table.rows[0][0].to_string()
}

/// What a Run sees: `data` brought up to date first, then the query.
fn data_cell(tab: &mut TabState, query: &str) -> String {
    register_active_data(tab).unwrap();
    first_cell(tab, query)
}

fn tab_with_names(names: &[&str]) -> TabState {
    let mut tab = TabState::new(octa::data::SearchMode::default());
    tab.table = DataTable {
        columns: vec![ColumnInfo {
            name: "name".into(),
            data_type: "Utf8".into(),
        }],
        rows: names
            .iter()
            .map(|n| vec![CellValue::String((*n).into())])
            .collect(),
        ..DataTable::empty()
    };
    tab
}

/// Copying millions of rows takes seconds, so a Run copies only after the
/// table changed. `data` is emptied behind the stamp's back here: a Run that
/// still finds it empty did not copy.
#[test]
fn data_is_copied_again_only_once_the_table_changed() {
    let mut tab = tab_with_names(&["a", "b"]);
    ensure_workspace(&mut tab);
    register_active_data(&mut tab).unwrap();
    let ws = tab.sql_workspace.as_mut().unwrap();
    ws.execute("DELETE FROM data").unwrap();
    assert_eq!(data_cell(&mut tab, "SELECT count(*) FROM data"), "0");

    tab.table.set(0, 0, CellValue::String("edited".into()));
    assert_eq!(data_cell(&mut tab, "SELECT min(name) FROM data"), "b");
    assert_eq!(data_cell(&mut tab, "SELECT max(name) FROM data"), "edited");
}

/// An undo followed by a new edit ends on the counts the stamp holds; the
/// per-frame check is what notices the undo in between.
#[test]
fn an_undo_then_a_new_edit_is_seen() {
    let mut tab = tab_with_names(&["a", "b"]);
    tab.table.set(0, 0, CellValue::String("x".into()));
    ensure_workspace(&mut tab);
    register_active_data(&mut tab).unwrap();

    tab.table.undo();
    forget_stale_data(&mut tab);
    tab.table.set(0, 0, CellValue::String("y".into()));
    forget_stale_data(&mut tab);
    assert_eq!(data_cell(&mut tab, "SELECT max(name) FROM data"), "y");
}

/// Removing `data` from the workspace list must not leave a Run without it.
#[test]
fn a_removed_data_table_comes_back() {
    let mut tab = tab_with_names(&["a"]);
    ensure_workspace(&mut tab);
    register_active_data(&mut tab).unwrap();
    tab.sql_workspace
        .as_mut()
        .unwrap()
        .remove_table("data")
        .unwrap();
    assert_eq!(data_cell(&mut tab, "SELECT count(*) FROM data"), "1");
}

/// A Run copies `data` only when it is missing or the table changed since.
#[test]
fn a_run_knows_when_data_needs_copying() {
    let mut tab = tab_with_names(&["a"]);
    ensure_workspace(&mut tab);
    assert!(job::data_is_stale(&tab), "never copied");
    register_active_data(&mut tab).unwrap();
    assert!(!job::data_is_stale(&tab));
    tab.table.set(0, 0, CellValue::String("b".into()));
    assert!(job::data_is_stale(&tab), "edited since");
}

/// What Ask may write against without being told: only the tab's own table,
/// where the query will run.
#[test]
fn ask_treats_only_the_tabs_own_table_as_chosen() {
    let mut tab = TabState::new(octa::data::SearchMode::default());
    assert!(!ask_table_chosen(&tab), "a blank tab");

    tab.sql_target = Some("conn".to_string());
    assert!(!ask_table_chosen(&tab), "a blank tab aimed at a connection");

    tab.table.columns.push(ColumnInfo {
        name: "a".to_string(),
        data_type: "Utf8".to_string(),
    });
    assert!(
        !ask_table_chosen(&tab),
        "its table is not on that connection"
    );

    tab.sql_target = None;
    assert!(ask_table_chosen(&tab), "its table, queried locally");

    tab.sql_target = Some("conn".to_string());
    tab.db_origin = Some(crate::app::state::DbOrigin {
        conn_id: "conn".to_string(),
        catalog: None,
        schema: "public".to_string(),
        table: "users".to_string(),
        identity: None,
    });
    assert!(ask_table_chosen(&tab), "its table, on its own server");
}

/// An app whose settings hold one library over a DuckDB file connection.
fn app_with_duckdb_library(dir: &std::path::Path) -> OctaApp {
    let db = dir.join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER); INSERT INTO items VALUES (1), (2), (3);")
        .unwrap();
    let mut settings = octa::ui::settings::AppSettings::default();
    settings.db_connections.push(octa::db::DbConnection::file(
        "octa-test-lib".into(),
        "Shop",
        octa::db::DbEngine::DuckDb,
        db.to_str().unwrap(),
        false,
    ));
    settings.libraries.push(octa::sql::library::Library::new(
        "shop",
        octa::sql::library::LibrarySource::Db {
            connection: "octa-test-lib".into(),
            catalog: None,
            schema: None,
            table: None,
        },
    ));
    let mut app = OctaApp::new(vec![], settings, octa::ui::settings::IconVariant::Rose);
    app.tabs[0].set_sql_libraries(true);
    app
}

fn wait_for_job(app: &mut OctaApp) {
    let ctx = egui::Context::default();
    let started = std::time::Instant::now();
    while app.tabs[0].sql_job.is_some() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "still running"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.drive_sql_jobs(&ctx);
    }
}

/// A Run that names a library sets it up on the worker, then runs; the
/// workspace remembers it as ready.
#[test]
fn a_run_reaches_the_library_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_duckdb_library(dir.path());
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    app.start_sql_job(0, Some("SELECT count(*) FROM shop.main.items".into()));
    wait_for_job(&mut app);
    let tab = &app.tabs[0];
    assert_eq!(tab.sql.error, None);
    assert_eq!(tab.sql.result.as_ref().unwrap().rows[0][0].to_string(), "3");
    let libs = tab.sql_workspace.as_ref().unwrap().libraries();
    assert_eq!(libs["shop"].state, octa::sql::library::LibraryState::Ready);
}

/// Explain of a query on a library not set up yet: the job sets it up, and
/// the plan follows.
#[test]
fn explain_sets_up_the_library_then_plans() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_duckdb_library(dir.path());
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    app.tabs[0].sql.query = "SELECT * FROM shop.main.items".into();
    let ctx = egui::Context::default();
    app.explain_query(&ctx);
    wait_for_job(&mut app);
    let pane = &app.tabs[0].sql;
    assert_eq!(pane.error, None);
    assert!(pane.plan.is_some());
}

/// A table the row cap cut raises the tab's banner; a library that failed
/// comes back as a note.
#[test]
fn a_cut_table_raises_the_banner_and_a_failure_is_a_note() {
    let mut tab = TabState::new(octa::data::SearchMode::default());
    ensure_workspace(&mut tab);
    let landed = |name: &str, state, cut: Vec<(String, usize)>| octa::sql::library::LibraryLanded {
        name: name.into(),
        state,
        members: None,
        held: Vec::new(),
        cut,
        scanned: Vec::new(),
        not_kept: Vec::new(),
        shape: None,
        pushed: Vec::new(),
        skipped: 0,
        lakes_left_out: 0,
    };
    let notes = super::job::land_libraries(
        &mut tab,
        vec![
            landed(
                "big",
                octa::sql::library::LibraryState::Ready,
                vec![("big.orders".into(), 5)],
            ),
            landed(
                "gone",
                octa::sql::library::LibraryState::Failed("no route".into()),
                vec![],
            ),
        ],
    );
    let banner = tab.parse_error_banner.unwrap();
    assert!(
        banner.contains("big.orders") && banner.contains('5'),
        "{banner}"
    );
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("gone") && notes[0].contains("no route"),
        "{}",
        notes[0]
    );
}

/// What a MongoDB query hands back: its documents as rows, a nested value as
/// its JSON text. The result buttons take those rows as they are, so a
/// MongoDB result opens as a tab and exports like any other.
#[test]
fn a_mongodb_result_opens_as_a_tab_and_exports() {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.status_message = None;
    let col = |name: &str, data_type: &str| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    };
    let documents = DataTable {
        columns: vec![
            col("_id", "Utf8"),
            col("items", "Utf8"),
            col("total", "Float64"),
        ],
        rows: vec![vec![
            CellValue::String("6650a1b2c3d4e5f601234567".into()),
            CellValue::String(r#"[{"sku":"a","qty":2}]"#.into()),
            CellValue::Float(19.5),
        ]],
        ..DataTable::empty()
    };
    let tab = &mut app.tabs[0];
    tab.sql_panel_open = true;
    tab.sql.query = "db.orders.find()".into();
    tab.sql.start_run();
    let pane_id = tab.sql.id;
    app.sql_server_job = Some(SqlServerJob {
        pane_id,
        query: "db.orders.find()".into(),
        started: std::time::Instant::now(),
        result: std::sync::Arc::new(std::sync::Mutex::new(Some((
            ServerQueryDone::Rows(Box::new(documents.clone())),
            "db.orders.find()".to_string(),
        )))),
        cancel: std::sync::Arc::new(std::sync::Mutex::new(None)),
    });
    app.drain_sql_server_job();
    assert!(app.tabs[0].sql.last_query_on_server);

    app.open_sql_result_as_tab(&egui::Context::default());
    let opened = app.tabs.last().unwrap();
    assert_eq!(opened.table.rows, documents.rows);

    // Export writes the pane's result through the format's own writer.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orders.csv");
    let result = app.tabs[0].sql.result.clone().unwrap();
    let writer = app.registry.reader_for_path(&path).unwrap();
    writer.write_file(&path, &result).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("6650a1b2c3d4e5f601234567"), "{written}");
    assert!(written.contains("19.5"), "{written}");
}

/// Changing the setting copies the tables again, the way they compare now.
#[test]
fn the_panel_follows_the_time_zone_setting() {
    let mut tab = tab_with_names(&[]);
    tab.table.columns[0].data_type = "Timestamp(Microsecond, Some(\"Europe/Berlin\"))".into();
    tab.table.rows = vec![vec![CellValue::DateTime("2024-07-01 09:00:00".into())]];
    let clock = "SELECT strftime(name, '%H:%M') FROM data";
    ensure_workspace_with(&mut tab, false);
    assert_eq!(data_cell(&mut tab, clock), "09:00");
    tab.sql_auto_register_sig = "copied".into();
    ensure_workspace_with(&mut tab, false);
    assert!(!job::data_is_stale(&tab), "nothing changed");

    ensure_workspace_with(&mut tab, true);
    assert!(job::data_is_stale(&tab));
    assert!(tab.sql_auto_register_sig.is_empty());
    assert_eq!(data_cell(&mut tab, clock), "07:00");
}
