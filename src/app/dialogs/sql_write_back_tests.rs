//! The write-back dialog driven headlessly: one frame paints it, the Write
//! button is found by its painted label and clicked like a user would.

use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};

fn frame(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(1200.0, 900.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| render_sql_write_back_dialog(app, ui.ctx()));
    out.textures_delta.clear();
    out.shapes
}

/// Where the text `want` was painted.
fn painted_at(shapes: &[egui::epaint::ClippedShape], want: &str) -> Option<egui::Pos2> {
    fn walk(s: &egui::Shape, want: &str) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == want => {
                Some(t.visual_bounding_rect().center())
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, want)),
            _ => None,
        }
    }
    shapes.iter().find_map(|c| walk(&c.shape, want))
}

fn click_write(app: &mut OctaApp) {
    let ctx = egui::Context::default();
    frame(&ctx, app, vec![]);
    let shapes = frame(&ctx, app, vec![]);
    let pos = painted_at(&shapes, &octa::i18n::t("dialog.swb_write")).expect("Write button");
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&ctx, app, vec![egui::Event::PointerMoved(pos)]);
    frame(&ctx, app, vec![button(true)]);
    frame(&ctx, app, vec![button(false)]);
}

fn two_rows() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "operation".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = vec![
        vec![CellValue::String("read".into())],
        vec![CellValue::String("write".into())],
    ];
    t
}

fn app() -> (OctaApp, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    (app, dir)
}

fn rows_in(path: &std::path::Path, table: &str) -> i64 {
    duckdb::Connection::open(path)
        .and_then(|c| {
            c.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
                r.get(0)
            })
        })
        .unwrap()
}

#[test]
fn a_result_the_server_returned_goes_into_a_new_file() {
    // Ran on Databricks: the tables it names do not exist in the local
    // workspace, so running it again there can only fail.
    let (mut app, dir) = app();
    app.tabs[0].sql_workspace = Some(octa::sql::SqlWorkspace::new().unwrap());
    app.tabs[0].sql.result = Some(two_rows());
    app.tabs[0].sql.last_query = "select operation from adp.`fabric-ingest`.eventhistory".into();
    app.tabs[0].sql.last_query_on_server = true;
    app.open_sql_write_back_dialog();
    let target = dir.path().join("adp.duckdb");
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.target_path = target.clone();
    st.kind = WriteBackKind::from_path(&target);
    st.table = "adp".into();
    click_write(&mut app);
    assert!(
        app.tabs[0].sql_write_back.is_none(),
        "dialog still open: {:?}",
        app.tabs[0]
            .sql_write_back
            .as_ref()
            .and_then(|s| s.error.clone())
    );
    assert_eq!(rows_in(&target, "adp"), 2);
}

#[test]
fn a_local_result_still_runs_its_query_and_a_failure_says_why() {
    let (mut app, dir) = app();
    let mut ws = octa::sql::SqlWorkspace::new().unwrap();
    ws.set_active_table(&two_rows()).unwrap();
    app.tabs[0].sql_workspace = Some(ws);
    app.tabs[0].sql.result = Some(two_rows());
    app.tabs[0].sql.last_query = "SELECT * FROM no_such_table".into();
    app.open_sql_write_back_dialog();
    let target = dir.path().join("local.duckdb");
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.target_path = target.clone();
    st.kind = WriteBackKind::from_path(&target);
    click_write(&mut app);
    let error = app.tabs[0]
        .sql_write_back
        .as_ref()
        .and_then(|s| s.error.clone())
        .expect("the dialog stays open with the reason");
    // The server's reason, not only "writing result to ...".
    assert!(error.contains("no_such_table"), "{error}");
}

fn write_two_rows_to_sqlite(app: &mut OctaApp, dir: &std::path::Path) {
    let mut ws = octa::sql::SqlWorkspace::new().unwrap();
    ws.set_active_table(&two_rows()).unwrap();
    app.tabs[0].sql_workspace = Some(ws);
    app.tabs[0].sql.result = Some(two_rows());
    app.tabs[0].sql.last_query = "SELECT * FROM data".into();
    app.open_sql_write_back_dialog();
    let target = dir.join("capped.sqlite");
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.target_path = target.clone();
    st.kind = WriteBackKind::from_path(&target);
    st.table = "t".into();
    click_write(app);
    assert!(
        app.tabs[0].sql_write_back.is_none(),
        "the write went through"
    );
}

/// The dialog has closed and a status line fades, but the file stays short.
#[test]
fn a_write_the_row_cap_cut_leaves_a_warning_on_the_tab() {
    let (mut app, dir) = app();
    let _cap = octa::formats::ThreadRowCap::new(1);
    write_two_rows_to_sqlite(&mut app, dir.path());
    assert_eq!(
        app.tabs[0].parse_error_banner.as_deref(),
        Some(octa::i18n::t("dialog.swb_cut").replace("{n}", "1").as_str()),
    );
}

#[test]
fn a_write_that_just_fits_the_row_cap_warns_of_nothing() {
    let (mut app, dir) = app();
    let _cap = octa::formats::ThreadRowCap::new(2);
    write_two_rows_to_sqlite(&mut app, dir.path());
    assert_eq!(app.tabs[0].parse_error_banner, None);
}

/// The open table written to `target`, from a tab whose source holds `total` rows.
fn write_open_table(app: &mut OctaApp, target: &std::path::Path, total: Option<usize>) {
    app.tabs[0].table = two_rows();
    app.tabs[0].table.total_rows = total;
    app.open_table_to_db_dialog();
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.target_path = target.to_path_buf();
    st.kind = WriteBackKind::from_path(target);
    st.table = "t".into();
}

fn partial_banner(n: &str) -> String {
    octa::i18n::t("dialog.swb_partial").replace("{n}", n)
}

#[test]
fn writing_a_partly_loaded_tab_to_a_file_says_so() {
    for name in ["part.sqlite", "part.duckdb"] {
        let (mut app, dir) = app();
        write_open_table(&mut app, &dir.path().join(name), Some(10));
        click_write(&mut app);
        assert_eq!(
            app.tabs[0].parse_error_banner.as_deref(),
            Some(partial_banner("2").as_str()),
            "{name}"
        );
    }
}

#[test]
fn writing_a_partly_loaded_tab_to_a_connection_says_so() {
    let (mut app, dir) = app();
    let db = dir.path().join("target.duckdb");
    drop(duckdb::Connection::open(&db).unwrap());
    let conn = octa::db::DbConnection::file(
        "octa-test-write-back".into(),
        "Target",
        octa::db::DbEngine::DuckDb,
        db.to_str().unwrap(),
        true,
    );
    app.settings.db_connections.push(conn);
    write_open_table(&mut app, &db, Some(10));
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.db_conn_id = Some("octa-test-write-back".into());
    click_write(&mut app);
    assert!(
        app.tabs[0].sql_write_back.is_none(),
        "dialog still open: {:?}",
        app.tabs[0]
            .sql_write_back
            .as_ref()
            .and_then(|s| s.error.clone())
    );
    assert_eq!(
        app.tabs[0].parse_error_banner.as_deref(),
        Some(partial_banner("2").as_str()),
    );
}

#[test]
fn writing_a_whole_tab_warns_of_nothing() {
    let (mut app, dir) = app();
    write_open_table(&mut app, &dir.path().join("whole.sqlite"), None);
    click_write(&mut app);
    assert!(
        app.tabs[0].sql_write_back.is_none(),
        "the write went through"
    );
    assert_eq!(app.tabs[0].parse_error_banner, None);
}

/// The SQL panel's row counter already calls such a result cut.
#[test]
fn writing_a_server_result_that_reached_the_row_cap_says_so() {
    let (mut app, dir) = app();
    app.tabs[0].sql_workspace = Some(octa::sql::SqlWorkspace::new().unwrap());
    app.tabs[0].sql.result = Some(two_rows());
    app.tabs[0].sql.last_query = "select operation from eventhistory".into();
    app.tabs[0].sql.last_query_on_server = true;
    app.open_sql_write_back_dialog();
    let target = dir.path().join("server.duckdb");
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.target_path = target.clone();
    st.kind = WriteBackKind::from_path(&target);
    st.table = "t".into();
    let _cap = octa::formats::ThreadRowCap::new(2);
    click_write(&mut app);
    assert_eq!(
        app.tabs[0].parse_error_banner.as_deref(),
        Some(octa::i18n::t("dialog.swb_cut").replace("{n}", "2").as_str()),
    );
}

#[test]
fn the_dialog_says_whether_write_adds_to_a_file_or_makes_one() {
    let (mut app, dir) = app();
    app.tabs[0].table = two_rows();
    app.open_table_to_db_dialog();
    let painted = |app: &mut OctaApp, path: &std::path::Path| {
        let st = app.tabs[0].sql_write_back.as_mut().unwrap();
        st.target_path = path.to_path_buf();
        let ctx = egui::Context::default();
        frame(&ctx, app, vec![]);
        frame(&ctx, app, vec![])
    };
    let new = octa::i18n::t("dialog.swb_target_new");
    let existing = octa::i18n::t("dialog.swb_target_exists");

    let shapes = painted(&mut app, &dir.path().join("fresh.duckdb"));
    assert!(painted_at(&shapes, &new).is_some());
    assert!(painted_at(&shapes, &existing).is_none());

    let there = dir.path().join("there.duckdb");
    duckdb::Connection::open(&there).unwrap();
    let shapes = painted(&mut app, &there);
    assert!(painted_at(&shapes, &existing).is_some());
}

/// Draw frames until `until` holds; what the workers answer comes in between.
fn frames_until(
    ctx: &egui::Context,
    app: &mut OctaApp,
    what: &str,
    until: impl Fn(&OctaApp, &[egui::epaint::ClippedShape]) -> bool,
) -> Vec<egui::epaint::ClippedShape> {
    for _ in 0..400 {
        let shapes = frame(ctx, app, vec![]);
        if until(app, &shapes) {
            return shapes;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let error = app.tabs[0].sql_write_back.as_ref().map(|s| s.error.clone());
    panic!("{what} never came: {error:?}");
}

fn click_text(ctx: &egui::Context, app: &mut OctaApp, label: &str) {
    frame(ctx, app, vec![]);
    let shapes = frame(ctx, app, vec![]);
    let pos = painted_at(&shapes, label).unwrap_or_else(|| panic!("no '{label}'"));
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, app, vec![egui::Event::PointerMoved(pos)]);
    frame(ctx, app, vec![button(true)]);
    frame(ctx, app, vec![button(false)]);
}

#[test]
fn an_update_ticks_the_key_shows_the_counts_and_writes_on_the_second_click() {
    let t = octa::i18n::t;
    let (mut app, dir) = app();
    let target = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&target)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, note TEXT);
             INSERT INTO items VALUES (1, 'pen', 'a'), (2, 'ink', 'b');",
        )
        .unwrap();
    let row = |id: i64, name: &str| vec![CellValue::Int(id), CellValue::String(name.into())];
    app.tabs[0].table.columns = [("id", "Int64"), ("name", "Utf8")]
        .map(|(n, d)| ColumnInfo {
            name: n.into(),
            data_type: d.into(),
        })
        .to_vec();
    app.tabs[0].table.rows = vec![row(1, "pen"), row(2, "quill"), row(3, "cap")];
    app.open_table_to_db_dialog();
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.kind = WriteBackKind::from_path(&target);
    st.target_path = target.clone();
    st.table = "items".into();

    let ctx = egui::Context::default();
    click_text(&ctx, &mut app, &t("dialog.swb_mode_update"));
    let columns = ["id".to_string(), "name".to_string()];
    let keys = |app: &OctaApp| {
        let st = app.tabs[0].sql_write_back.as_ref();
        st.map(|s| s.keys.names(&columns)).unwrap_or_default()
    };
    frames_until(&ctx, &mut app, "the key", |app, _| keys(app) == ["id"]);

    let name_of_2 = || -> String {
        rusqlite::Connection::open(&target)
            .unwrap()
            .query_row("SELECT name FROM items WHERE id = 2", [], |r| r.get(0))
            .unwrap()
    };
    click_text(&ctx, &mut app, &t("dialog.swb_write"));
    let asks = |_: &OctaApp, shapes: &[egui::epaint::ClippedShape]| {
        painted_at(shapes, &t("dialog.swu_unchanged")).is_some()
    };
    frames_until(&ctx, &mut app, "the question", asks);
    assert_eq!(name_of_2(), "ink", "the question writes nothing");

    // Cancel goes back to the form, with the ticks as they were.
    click_text(&ctx, &mut app, &t("common.cancel"));
    assert_eq!(keys(&app), ["id"]);
    click_text(&ctx, &mut app, &t("dialog.swb_write"));
    frames_until(&ctx, &mut app, "the question", asks);
    click_text(&ctx, &mut app, &t("dialog.swb_write"));
    frames_until(&ctx, &mut app, "the end", |app, _| {
        app.tabs[0].sql_write_back.is_none()
    });

    assert_eq!(name_of_2(), "quill");
    let told = app.status_message.as_ref().unwrap().0.clone();
    assert_eq!(
        told,
        "items @ shop.sqlite is updated. Changed: 1, New: 1, Unchanged: 1"
    );
    let notes: i64 = rusqlite::Connection::open(&target)
        .unwrap()
        .query_row("SELECT count(note) FROM items", [], |r| r.get(0))
        .unwrap();
    assert_eq!(notes, 2, "a column the tab lacks keeps its values");
}

#[test]
fn a_refused_update_says_why_in_the_form() {
    let t = octa::i18n::t;
    let (mut app, dir) = app();
    let target = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&target)
        .unwrap()
        .execute_batch("CREATE TABLE ops (operation VARCHAR PRIMARY KEY);")
        .unwrap();
    app.tabs[0].table = two_rows();
    app.tabs[0].table.rows[1] = app.tabs[0].table.rows[0].clone();
    app.open_table_to_db_dialog();
    let st = app.tabs[0].sql_write_back.as_mut().unwrap();
    st.kind = WriteBackKind::from_path(&target);
    st.target_path = target;
    st.table = "ops".into();
    st.mode = WriteBackMode::Update;
    let ctx = egui::Context::default();
    let ready = |app: &OctaApp, _: &[egui::epaint::ClippedShape]| {
        let st = app.tabs[0].sql_write_back.as_ref().unwrap();
        st.keys.blocked(Some(DbEngine::DuckDb)).is_none()
    };
    frames_until(&ctx, &mut app, "the key", ready);
    click_text(&ctx, &mut app, &t("dialog.swb_write"));
    frames_until(&ctx, &mut app, "the reason", |app, _| {
        let st = app.tabs[0].sql_write_back.as_ref().unwrap();
        st.error
            .as_ref()
            .is_some_and(|e| e.contains("one key is in the data more than once"))
    });
}
