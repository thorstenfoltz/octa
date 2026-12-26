use super::*;
use octa::sql::library::LibrarySource;
use octa::ui::settings::{AppSettings, IconVariant};

fn folder_lib(name: &str, dir: &std::path::Path) -> Library {
    Library::new(
        name,
        LibrarySource::Local {
            path: dir.to_path_buf(),
            table: None,
        },
    )
}

fn wait(app: &mut OctaApp) {
    let ctx = egui::Context::default();
    let started = std::time::Instant::now();
    while app.tabs[0].sql_job.is_some() {
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.drive_sql_jobs(&ctx);
    }
}

/// A library re-pointed in Settings leaves every workspace, so the next
/// query sets it up from its new source; an untouched one stays.
#[test]
fn a_changed_library_leaves_the_workspace_and_an_untouched_one_stays() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    std::fs::write(a.path().join("t.csv"), "x\n1\n").unwrap();
    std::fs::write(b.path().join("t.csv"), "x\n2\n").unwrap();
    let settings = AppSettings {
        libraries: vec![folder_lib("one", a.path()), folder_lib("two", a.path())],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, IconVariant::Rose);
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    app.tabs[0].set_sql_libraries(true);
    // Its two libraries share one folder on purpose.
    app.settings.confirm_same_source_libraries = false;
    app.start_sql_job(0, Some("SELECT * FROM one.t, two.t".into()));
    wait(&mut app);
    assert_eq!(app.tabs[0].sql.error, None);

    let before = app.settings.libraries.clone();
    if let LibrarySource::Local { path, .. } = &mut app.settings.libraries[0].source {
        *path = b.path().to_path_buf();
    }
    app.forget_changed_libraries(&before);
    let used = app.tabs[0].sql_workspace.as_ref().unwrap().libraries();
    assert!(!used.contains_key("one"));
    assert!(used.contains_key("two"));

    app.start_sql_job(0, Some("SELECT x FROM one.t".into()));
    wait(&mut app);
    let result = app.tabs[0].sql.result.as_ref().unwrap();
    assert_eq!(result.rows[0][0].to_string(), "2");
}

use crate::app::db_browser::DbListState;
use crate::app::sql_panel::ListingRequest;
use crate::view_modes::sql::LibraryTree;
use std::collections::HashMap;

/// An app with a folder library `raw` and a whole-database library `shop`
/// over a DuckDB file connection that does not exist.
fn tree_app(dir: &std::path::Path) -> OctaApp {
    std::fs::write(dir.join("orders.csv"), "x\n1\n").unwrap();
    let mut settings = AppSettings::default();
    settings.db_connections.push(octa::db::DbConnection::file(
        "octa-test-tree".into(),
        "Shop",
        octa::db::DbEngine::DuckDb,
        dir.join("none.duckdb").to_str().unwrap(),
        false,
    ));
    settings.libraries = vec![
        folder_lib("raw", dir),
        Library::new(
            "shop",
            LibrarySource::Db {
                connection: "octa-test-tree".into(),
                catalog: None,
                schema: None,
                table: None,
            },
        ),
    ];
    OctaApp::new(vec![], settings, IconVariant::Rose)
}

fn rows(
    app: &OctaApp,
    db: &HashMap<crate::app::db_browser::ConnSchema, DbListState>,
) -> (Vec<crate::view_modes::sql::LibraryRow>, Vec<ListingRequest>) {
    crate::app::sql_panel::library_rows(&app.settings, &app.tabs[0], db, &HashMap::new())
}

/// Closed libraries ask for nothing: opening the panel connects nowhere.
#[test]
fn a_closed_library_asks_for_no_listing() {
    let dir = tempfile::tempdir().unwrap();
    let app = tree_app(dir.path());
    let (_, wanted) = rows(&app, &HashMap::new());
    assert!(wanted.is_empty(), "{wanted:?}");
    assert!(!dir.path().join("none.duckdb").exists());
}

/// A hidden library is not drawn, so even left open it asks for no listing;
/// its row stays, marked hidden, for the editor's completion.
#[test]
fn a_hidden_library_asks_for_no_listing_and_stays_for_completion() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = tree_app(dir.path());
    app.tabs[0]
        .sql_workspace_tree_expanded
        .insert("lib:shop".into());
    let shop_id = app.settings.libraries[1].id.clone();
    app.settings
        .hidden_in_sidebar
        .insert(crate::app::sidebar_hidden::key(
            crate::app::sidebar_hidden::Kind::Library,
            &shop_id,
        ));
    let (libs, wanted) = rows(&app, &HashMap::new());
    assert!(wanted.is_empty(), "{wanted:?}");
    assert!(libs[1].hidden && !libs[0].hidden);
    assert_eq!(libs[1].name, "shop");
}

/// Opening a database library asks the Databases sidebar's worker for its
/// schemas once; a listing already there is shown and asks for nothing; an
/// opened schema asks for its tables.
#[test]
fn an_opened_database_library_lists_through_the_sidebar_cache() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = tree_app(dir.path());
    app.tabs[0]
        .sql_workspace_tree_expanded
        .insert("lib:raw".into());
    app.tabs[0]
        .sql_workspace_tree_expanded
        .insert("lib:shop".into());

    let (libs, wanted) = rows(&app, &HashMap::new());
    assert_eq!(libs[0].known_tables()[0].written(), "raw.orders");
    assert_eq!(libs[1].tree, LibraryTree::Loading);
    assert_eq!(
        wanted,
        [ListingRequest::Db {
            conn_id: "octa-test-tree".into(),
            path: String::new()
        }]
    );

    let mut db = HashMap::new();
    db.insert(
        ("octa-test-tree".to_string(), String::new()),
        DbListState::Schemas(vec!["main".into()]),
    );
    let (libs, wanted) = rows(&app, &db);
    assert!(wanted.is_empty(), "{wanted:?}");
    let LibraryTree::Schemas(schemas) = &libs[1].tree else {
        panic!("{:?}", libs[1].tree);
    };
    assert_eq!(schemas[0].name, "main");
    assert!(!schemas[0].open);

    let key = schemas[0].key.clone();
    app.tabs[0].sql_workspace_tree_expanded.insert(key);
    let (_, wanted) = rows(&app, &db);
    assert_eq!(
        wanted,
        [ListingRequest::Db {
            conn_id: "octa-test-tree".into(),
            path: "main".into()
        }]
    );
    db.insert(
        ("octa-test-tree".to_string(), "main".to_string()),
        DbListState::Tables(vec!["items".into()], Default::default()),
    );
    let (libs, wanted) = rows(&app, &db);
    assert!(wanted.is_empty());
    assert_eq!(libs[1].known_tables()[0].written(), "shop.main.items");
    // Reading the tree opened nothing: the database file was never made.
    assert!(!dir.path().join("none.duckdb").exists());
}

/// The Libraries button (user, 2026-11-27): off, a query naming a library is
/// refused with the reason and nothing runs; switching it on moves Run on to
/// Local DuckDB and the query runs.
#[test]
fn a_library_query_needs_the_libraries_button() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.csv"), "x\n1\n").unwrap();
    let settings = AppSettings {
        libraries: vec![folder_lib("raw", dir.path())],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, IconVariant::Rose);
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    assert!(!app.tabs[0].sql_libraries, "off for every new tab");

    app.start_sql_job(0, Some("SELECT x FROM raw.t".into()));
    assert!(app.tabs[0].sql_job.is_none(), "nothing may run");
    let want = octa::i18n::t("library.off_error").replace("{name}", "raw");
    assert_eq!(app.tabs[0].sql.error.as_deref(), Some(want.as_str()));

    app.tabs[0].sql_target = Some("a-server".into());
    app.tabs[0].set_sql_libraries(true);
    assert_eq!(app.tabs[0].sql_target, None, "on means Local DuckDB");
    app.tabs[0].sql.start_run();
    app.start_sql_job(0, Some("SELECT x FROM raw.t".into()));
    wait(&mut app);
    assert_eq!(app.tabs[0].sql.error, None);
    assert_eq!(
        app.tabs[0].sql.result.as_ref().unwrap().rows[0][0].to_string(),
        "1"
    );
}

/// Picking a server in Run on switches the button off; Local DuckDB leaves it.
#[test]
fn picking_a_server_switches_libraries_off() {
    let mut tab = crate::app::state::TabState::new(octa::data::SearchMode::default());
    tab.set_sql_libraries(true);
    tab.set_sql_target(None);
    assert!(tab.sql_libraries);
    tab.set_sql_target(Some("a-server".into()));
    assert!(!tab.sql_libraries);
    assert_eq!(tab.sql_target.as_deref(), Some("a-server"));
}

/// A query without library names runs whether the button is on or off.
#[test]
fn a_query_without_libraries_ignores_the_button() {
    let mut app = OctaApp::new(vec![], AppSettings::default(), IconVariant::Rose);
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    app.start_sql_job(0, Some("SELECT 42 AS n".into()));
    wait(&mut app);
    assert_eq!(app.tabs[0].sql.error, None);
}

/// Add as library on a Delta folder starts at "The folder is one table";
/// a plain folder does not.
#[test]
fn add_as_library_on_a_delta_folder_reads_it_as_one_table() {
    let delta = tempfile::tempdir().unwrap();
    std::fs::create_dir(delta.path().join("_delta_log")).unwrap();
    std::fs::write(
        delta.path().join("_delta_log/00000000000000000000.json"),
        "{}\n",
    )
    .unwrap();
    let plain = tempfile::tempdir().unwrap();
    std::fs::write(plain.path().join("t.csv"), "x\n1\n").unwrap();
    let app = OctaApp::new(vec![], AppSettings::default(), IconVariant::Rose);
    for (dir, want) in [(delta.path(), true), (plain.path(), false)] {
        let source = LibrarySource::Local {
            path: dir.to_path_buf(),
            table: None,
        };
        assert_eq!(app.is_one_table(&source), want, "{}", dir.display());
    }
}

/// An opened "Each file is a table" library groups its files by folder, as
/// a database library groups tables by schema, read from disk.
#[test]
fn an_opened_files_library_groups_its_tables_by_folder() {
    use crate::view_modes::sql::LibraryTree;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("crm")).unwrap();
    std::fs::write(dir.path().join("top.csv"), "x\n1\n").unwrap();
    std::fs::write(dir.path().join("crm/contacts.csv"), "x\n1\n").unwrap();
    let mut lib = folder_lib("raw", dir.path());
    lib.subfolders = octa::sql::library::Subfolders::Files;
    let settings = AppSettings {
        libraries: vec![lib],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, IconVariant::Rose);
    app.tabs[0]
        .sql_workspace_tree_expanded
        .insert("lib:raw".to_string());
    let (rows, wanted) = rows(&app, &HashMap::new());
    assert!(
        wanted.is_empty(),
        "a local folder asks no worker: {wanted:?}"
    );
    let LibraryTree::Schemas(schemas) = &rows[0].tree else {
        panic!("not grouped by folder: {:?}", rows[0].tree);
    };
    let names: Vec<&str> = schemas.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["main", "crm"]);
}

/// A tab with `source_path`, as a file tab has.
fn file_tab(path: &str) -> TabState {
    let mut tab = TabState::new(Default::default());
    tab.table.source_path = Some(path.to_string());
    tab
}

#[test]
fn a_file_tab_becomes_a_file_library_named_after_it() {
    let tab = file_tab("/data/orders.csv.gz");
    let (name, source) = library_source_of(&tab, std::path::Path::new("/tmp")).unwrap();
    assert_eq!(name, "orders");
    assert_eq!(
        source,
        LibrarySource::Local {
            path: "/data/orders.csv.gz".into(),
            table: None
        }
    );
}

#[test]
fn a_sheet_tab_names_its_sheet() {
    let mut tab = file_tab("/data/book.xlsx");
    tab.sheet_name = Some("Sales".into());
    let (name, source) = library_source_of(&tab, std::path::Path::new("/tmp")).unwrap();
    assert_eq!(name, "Sales");
    assert_eq!(
        source,
        LibrarySource::Local {
            path: "/data/book.xlsx".into(),
            table: Some("Sales".into())
        }
    );
}

#[test]
fn a_database_tab_becomes_its_table_and_a_cloud_tab_its_object() {
    let mut tab = file_tab("/tmp/copy.csv");
    tab.db_origin = Some(crate::app::state::DbOrigin {
        conn_id: "pg".into(),
        catalog: None,
        schema: "sales".into(),
        table: "orders".into(),
        identity: None,
    });
    let (name, source) = library_source_of(&tab, std::path::Path::new("/tmp")).unwrap();
    assert_eq!(name, "orders");
    assert_eq!(
        source,
        LibrarySource::Db {
            connection: "pg".into(),
            catalog: None,
            schema: Some("sales".into()),
            table: Some("orders".into())
        }
    );

    let mut tab = file_tab("/tmp/octa-cloud/x.parquet");
    tab.cloud_origin = Some(crate::app::state::CloudOrigin {
        conn_id: "s3".into(),
        key: "exports/2026/x.parquet".into(),
    });
    let (name, source) = library_source_of(&tab, std::path::Path::new("/tmp")).unwrap();
    assert_eq!(name, "x");
    assert_eq!(
        source,
        LibrarySource::Cloud {
            connection: "s3".into(),
            key: "exports/2026/x.parquet".into()
        }
    );
}

#[test]
fn a_compressed_tab_points_at_the_compressed_file_not_its_temp_copy() {
    let mut tab = file_tab("/tmp/octa-x/orders.csv");
    tab.compressed_origin = Some(crate::app::state::CompressedOrigin {
        original: "/data/orders.csv.gz".into(),
        codec: octa::formats::compression::Codec::Gzip,
        temp: "/tmp/octa-x/orders.csv".into(),
    });
    let (_, source) = library_source_of(&tab, std::path::Path::new("/tmp")).unwrap();
    assert_eq!(
        source,
        LibrarySource::Local {
            path: "/data/orders.csv.gz".into(),
            table: None
        }
    );
}

#[test]
fn a_temp_copy_or_a_tab_without_a_source_says_why_not() {
    let tab = file_tab("/tmp/archive-entry/inner.csv");
    assert_eq!(
        library_source_of(&tab, std::path::Path::new("/tmp")),
        Err("greyed.library_temp_copy")
    );
    let tab = TabState::new(Default::default());
    assert_eq!(
        library_source_of(&tab, std::path::Path::new("/tmp")),
        Err("greyed.library_no_source")
    );
}
