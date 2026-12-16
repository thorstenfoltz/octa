use std::collections::BTreeSet;

use super::*;
use octa::db::{DbConnection, DbEngine};

fn conn(id: &str, engine: DbEngine) -> DbConnection {
    DbConnection::file(id.into(), id, engine, "/nowhere", false)
}

#[test]
fn ticking_a_place_drops_the_ticks_inside_it() {
    let mut ticks = BTreeSet::new();
    set_tick(&mut ticks, Tick::schema("a", None, "s1"), true);
    set_tick(&mut ticks, Tick::schema("a", None, "s2"), true);
    set_tick(&mut ticks, Tick::schema("b", None, "s1"), true);
    set_tick(&mut ticks, Tick::root("a"), true);
    assert_eq!(
        ticks.iter().cloned().collect::<Vec<_>>(),
        [Tick::root("a"), Tick::schema("b", None, "s1")]
    );
    assert!(covered(&ticks, &Tick::schema("a", None, "s9")));
    assert!(
        !covered(&ticks, &Tick::root("a")),
        "a tick does not cover itself"
    );
    assert!(!covered(&ticks, &Tick::schema("b", None, "s2")));
}

#[test]
fn a_catalog_tick_covers_only_its_own_schemas() {
    let mut ticks = BTreeSet::new();
    set_tick(&mut ticks, Tick::catalog("w", "sales"), true);
    assert!(covered(&ticks, &Tick::schema("w", Some("sales"), "raw")));
    assert!(!covered(&ticks, &Tick::schema("w", Some("hr"), "raw")));
}

/// Picks come in Settings order, one per ticked root or catalog, and the
/// schemas of one catalog share a pick.
#[test]
fn ticks_become_picks_in_settings_order() {
    let conns = [
        conn("pg", DbEngine::Postgres),
        conn("sf", DbEngine::Snowflake),
    ];
    let mut ticks = BTreeSet::new();
    set_tick(&mut ticks, Tick::schema("sf", Some("DB"), "RAW"), true);
    set_tick(&mut ticks, Tick::schema("sf", Some("DB"), "MART"), true);
    set_tick(&mut ticks, Tick::catalog("sf", "OTHER"), true);
    set_tick(&mut ticks, Tick::root("pg"), true);
    let p = picks(&ticks, &conns);
    let shape: Vec<(&str, Option<&str>, Vec<&str>)> = p
        .iter()
        .map(|p| {
            (
                p.conn.id.as_str(),
                p.catalog.as_deref(),
                p.schemas.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("pg", None, vec![]),
            ("sf", Some("DB"), vec!["MART", "RAW"]),
            ("sf", Some("OTHER"), vec![]),
        ]
    );
}

#[test]
fn a_tick_for_a_deleted_connection_is_dropped() {
    let mut ticks = BTreeSet::new();
    set_tick(&mut ticks, Tick::root("gone"), true);
    assert!(picks(&ticks, &[conn("pg", DbEngine::Postgres)]).is_empty());
}

fn app() -> crate::app::state::OctaApp {
    crate::app::state::OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

#[test]
fn opening_from_a_tree_row_ticks_that_row() {
    let mut app = app();
    app.open_db_overview(Some(Tick::schema("pg", None, "public")));
    let flow = app.run_flow.as_ref().unwrap();
    assert!(matches!(flow.stage, Stage::Where));
    assert!(
        flow.places
            .ticks
            .contains(&Tick::schema("pg", None, "public"))
    );
}

/// A whole overview through the app's own jobs, on a saved DuckDB file:
/// plan, Confirm, run, two tabs.
#[test]
fn a_run_ends_in_two_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER NOT NULL, name VARCHAR);")
        .unwrap();
    let mut app = app();
    app.settings.db_connections.push(DbConnection::file(
        "shop".into(),
        "shop",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    ));
    app.open_db_overview(Some(Tick::root("shop")));
    plan_and_run(&mut app);
    let labels: Vec<String> = app
        .tabs
        .iter()
        .filter_map(|t| t.custom_tab_label.clone())
        .collect();
    assert_eq!(labels, ["Overview tables", "Overview columns"]);
    let tables = &app.tabs[app.active_tab];
    assert_eq!(tables.custom_tab_label.as_deref(), Some("Overview tables"));
    assert_eq!(tables.table.row_count(), 1);
    assert!(
        tables.parse_error_banner.is_none(),
        "{:?}",
        tables.parse_error_banner
    );
}

/// The window draws, names its connections, and leaves Next greyed until
/// something is ticked; the row of a catalog engine is greyed with its reason.
#[test]
fn the_where_window_shows_every_connection() {
    let mut app = app();
    app.settings
        .db_connections
        .push(conn("warehouse", DbEngine::Snowflake));
    app.settings
        .db_connections
        .push(conn("shop", DbEngine::Postgres));
    app.open_db_overview(None);
    let ctx = eframe::egui::Context::default();
    let texts = painted(&ctx, |ctx| {
        let a = super::super::where_picker::render_where(&mut app, ctx);
        assert!(!a.next && !a.cancel);
    });
    for want in ["Where to look", "warehouse", "shop", "Next"] {
        assert!(
            texts.iter().any(|t| t == want),
            "{want} missing in {texts:?}"
        );
    }
    assert!(app.run_flow.is_some());
}

/// Every text painted on the third frame of `draw`: a new window sizes
/// itself on its first frame (as `command_search_tests.rs::settle` does).
fn painted(
    ctx: &eframe::egui::Context,
    mut draw: impl FnMut(&eframe::egui::Context),
) -> Vec<String> {
    use eframe::egui;
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for _ in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| draw(ui.ctx()));
        out.textures_delta.clear();
        texts.clear();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut texts));
    }
    texts
}

/// Before running lists the summary and offers Start, Back and Cancel.
#[test]
fn before_running_shows_the_summary() {
    let ctx = eframe::egui::Context::default();
    let lines = vec![
        "The overview reads 2 schemas".to_string(),
        "shop (DuckDB)".to_string(),
    ];
    let texts = painted(&ctx, |ctx| {
        let a = super::super::run_confirm::confirm_window(
            ctx,
            "octa_run_confirm_test",
            "Before running",
            None,
            &lines,
            true,
        );
        assert!(a.is_none());
    });
    for want in ["Before running", "shop (DuckDB)", "Start", "Back", "Cancel"] {
        assert!(
            texts.iter().any(|t| t == want),
            "{want} missing in {texts:?}"
        );
    }
}

#[test]
fn back_returns_to_where_with_the_ticks_kept() {
    let mut app = app();
    app.open_db_overview(Some(Tick::root("pg")));
    let flow = app.run_flow.as_mut().unwrap();
    flow.stage = Stage::Confirm(octa::data::sources::RunPlan {
        work: octa::data::sources::Work::Overview,
        databases: vec![],
        folders: Vec::new(),
        rows: None,
    });
    back_to_where(&mut app);
    let flow = app.run_flow.as_ref().unwrap();
    assert!(matches!(flow.stage, Stage::Where));
    assert!(flow.places.ticks.contains(&Tick::root("pg")));
}

fn wait_for(
    app: &mut crate::app::state::OctaApp,
    done: &dyn Fn(&crate::app::state::OctaApp) -> bool,
) {
    for _ in 0..500 {
        app.poll_run_flow();
        if done(app) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the job never finished");
}

fn plan_and_run(app: &mut crate::app::state::OctaApp) {
    app.start_run_plan();
    wait_for(app, &|a| {
        matches!(
            a.run_flow.as_ref().map(|f| &f.stage),
            Some(Stage::Confirm(_))
        )
    });
    app.start_run();
    wait_for(app, &|a| a.run_flow.is_none());
}

fn duck(dir: &std::path::Path, id: &str, setup: &str) -> DbConnection {
    let path = dir.join(format!("{id}.duckdb"));
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(setup)
        .unwrap();
    DbConnection::file(
        id.into(),
        id,
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    )
}

/// A search over a database and a folder: the hits land in the panel, and
/// the places are kept for the next search.
#[test]
fn a_search_run_fills_the_panel_and_keeps_its_places() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("files");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(files.join("a.csv"), "name\nada\n").unwrap();
    let mut app = app();
    app.settings.db_connections.push(duck(
        dir.path(),
        "shop",
        "CREATE TABLE items (name VARCHAR); INSERT INTO items VALUES ('ada');",
    ));
    app.multi_search.query = "ada".into();
    app.open_source_search();
    let flow = app.run_flow.as_mut().unwrap();
    set_tick(&mut flow.places.ticks, Tick::root("shop"), true);
    flow.places.folders.push(LocalFolder {
        path: files.clone(),
        subfolders: false,
    });
    plan_and_run(&mut app);
    assert_eq!(app.multi_search.results.lock().unwrap().len(), 2);
    assert!(
        app.multi_search.notes.is_empty(),
        "{:?}",
        app.multi_search.notes
    );
    app.open_source_search();
    assert_eq!(
        app.run_flow.as_ref().unwrap().places.folders.len(),
        1,
        "the places come back"
    );
}

/// The map ends in two tabs, the findings in front, the name-only note above.
#[test]
fn a_personal_data_map_ends_in_two_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app();
    app.settings.db_connections.push(duck(
        dir.path(),
        "crm",
        "CREATE TABLE customers (email VARCHAR);
         INSERT INTO customers VALUES ('a@b.de'), ('c@d.fr'), ('e@f.it');",
    ));
    app.open_pii_map();
    set_tick(
        &mut app.run_flow.as_mut().unwrap().places.ticks,
        Tick::root("crm"),
        true,
    );
    plan_and_run(&mut app);
    let labels: Vec<String> = app
        .tabs
        .iter()
        .filter_map(|t| t.custom_tab_label.clone())
        .collect();
    assert_eq!(labels, ["Personal data", "Checked places"]);
    let front = &app.tabs[app.active_tab];
    assert_eq!(front.custom_tab_label.as_deref(), Some("Personal data"));
    assert_eq!(front.table.row_count(), 1);
    assert!(
        front
            .parse_error_banner
            .as_deref()
            .is_some_and(|b| b.starts_with("Names, countries"))
    );
}

#[test]
fn a_ticked_cloud_root_covers_its_folders() {
    let conn = octa::cloud::CloudConnection {
        id: "s3".into(),
        name: "bucket".into(),
        ..Default::default()
    };
    let mut settings = octa::ui::settings::AppSettings::default();
    settings.cloud_connections.push(conn.clone());
    let mut places = Places::default();
    places.cloud.insert(("s3".into(), "".into()));
    places.cloud.insert(("s3".into(), "data/".into()));
    assert!(cloud_covered(&places.cloud, &conn, "data/"));
    let picks = folder_picks(&places, &settings);
    assert_eq!(picks.len(), 1, "the folder is inside the ticked root");
    assert_eq!(picks[0].label, "bucket");
}

/// A search with a regular expression greys the databases and says why;
/// cloud and local folders are offered.
#[test]
fn a_regex_search_greys_the_databases() {
    let mut app = app();
    app.settings
        .db_connections
        .push(conn("shop", DbEngine::Postgres));
    app.multi_search.query = "^a".into();
    app.multi_search.mode = octa::data::SearchMode::Regex;
    app.open_source_search();
    let ctx = eframe::egui::Context::default();
    let texts = painted(&ctx, |ctx| {
        super::super::where_picker::render_where(&mut app, ctx);
    });
    for want in [
        "A regular expression cannot run on a database server. Switch the search to Plain or Wildcard to search databases.",
        "Cloud folders",
        "Folders on this computer",
        "Choose folder...",
    ] {
        assert!(
            texts.iter().any(|t| t == want),
            "{want} missing in {texts:?}"
        );
    }
}

#[test]
fn the_overview_shows_databases_only() {
    let mut app = app();
    app.open_db_overview(None);
    let ctx = eframe::egui::Context::default();
    let texts = painted(&ctx, |ctx| {
        super::super::where_picker::render_where(&mut app, ctx);
    });
    assert!(!texts.iter().any(|t| t == "Cloud folders"), "{texts:?}");
}
