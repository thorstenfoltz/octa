use std::time::{Duration, Instant};

use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};
use octa::ui::settings::{AppSettings, ChatProviderKind, IconVariant, chat_profiles};

/// A stand-in for a vendor's program: `body` is what it does with the prompt
/// it gets on its standard input.
pub(crate) fn program(dir: &std::path::Path, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("stand-in");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// An app whose one profile runs `program`. Copilot's kind, because it prints
/// its answer as plain lines and asks its program nothing on the side.
pub(crate) fn app(program: String) -> OctaApp {
    let mut app = OctaApp::new(vec![], AppSettings::default(), IconVariant::Rose);
    chat_profiles::ensure_profiles(&mut app.settings);
    let mut profile = chat_profiles::active_profile(&app.settings);
    profile.kind = ChatProviderKind::CopilotCli;
    profile.model = String::new();
    profile.base_url = program;
    app.settings.chat_profiles = vec![profile];
    app
}

pub(crate) fn give_table(app: &mut OctaApp) {
    app.tabs[0].table = DataTable {
        columns: vec![
            ColumnInfo {
                name: "country".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "amount".into(),
                data_type: "Float64".into(),
            },
        ],
        rows: vec![
            vec![CellValue::String("DE".into()), CellValue::Float(1.5)],
            vec![CellValue::String("FR".into()), CellValue::Float(2.5)],
        ],
        ..DataTable::empty()
    };
}

/// Ask and wait until the answer has been dealt with.
fn ask(app: &mut OctaApp, question: &str) {
    let ctx = eframe::egui::Context::default();
    app.start_ask_sql(&ctx, question.to_string());
    let started = Instant::now();
    while app.ask_sql_job.is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "still asking: {:?}",
            app.status_message
        );
        std::thread::sleep(Duration::from_millis(20));
        app.drain_ask_sql();
    }
}

const ANSWER: &str = r#"cat > "$0.prompt"; echo '{"sql":"SELECT 1 UNION ALL SELECT 2"}'"#;

#[test]
fn with_a_file_table_the_answer_lands_in_the_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    app.start_sql_job(0, None);
    ask(&mut app, "two rows");
    assert_eq!(
        app.tabs[0].sql.query, "SELECT 1 UNION ALL SELECT 2",
        "{:?}",
        app.status_message
    );
}

#[test]
fn with_a_database_table_the_answer_lands_in_the_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    let db = dir.path().join("server.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE orders(country VARCHAR, amount DOUBLE)")
        .unwrap();
    app.settings
        .db_connections
        .push(octa::db::DbConnection::file(
            "octa-test-ask".into(),
            "Server",
            octa::db::DbEngine::DuckDb,
            db.to_str().unwrap(),
            false,
        ));
    give_table(&mut app);
    app.tabs[0].db_origin = Some(crate::app::state::DbOrigin {
        conn_id: "octa-test-ask".into(),
        catalog: None,
        schema: "main".into(),
        table: "orders".into(),
        identity: None,
    });
    app.tabs[0].sql_target = Some("octa-test-ask".into());
    ask(&mut app, "two rows");
    assert_eq!(
        app.tabs[0].sql.query, "SELECT 1 UNION ALL SELECT 2",
        "{:?}",
        app.status_message
    );
}

#[test]
fn without_a_table_the_answer_lands_in_the_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    ask(&mut app, "two rows");
    assert_eq!(app.tabs[0].sql.query, "SELECT 1 UNION ALL SELECT 2");
}

/// One frame in the app's own order, and the texts it painted.
pub(crate) fn frame(
    app: &mut OctaApp,
    ctx: &eframe::egui::Context,
    events: Vec<eframe::egui::Event>,
) -> Vec<(String, eframe::egui::Rect)> {
    use eframe::egui;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        octa::ui::shortcuts::begin_frame();
        app.handle_shortcuts(ui.ctx());
        app.drive_sql_jobs(ui.ctx());
        app.drain_ask_filter();
        app.drain_ask_sql();
        if app.tabs[app.active_tab].filter_dirty {
            app.recompute_filter();
        }
        let filtered = app.tabs[app.active_tab].filtered_rows.len();
        app.render_toolbar(ui);
        app.render_status_bar(ui, filtered, false);
        app.render_sql_panel(ui);
        app.render_central_panel(ui);
    });
    out.textures_delta.clear();
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                out.push((t.galley.text().to_owned(), t.visual_bounding_rect()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    out.shapes.iter().for_each(|c| walk(&c.shape, &mut texts));
    texts
}

pub(crate) fn themed() -> eframe::egui::Context {
    let ctx = eframe::egui::Context::default();
    octa::ui::theme::apply_theme(
        &ctx,
        octa::ui::theme::ThemeMode::Dark,
        octa::ui::theme::FontSettings {
            size: 13.0,
            body: Default::default(),
            custom_path: None,
        },
    );
    ctx
}

fn type_and_send(app: &mut OctaApp, question: &str) {
    use eframe::egui;
    let ctx = themed();
    for _ in 0..5 {
        frame(app, &ctx, vec![]);
    }
    let texts = frame(app, &ctx, vec![]);
    let (_, at) = texts
        .iter()
        .find(|(t, _)| *t == octa::i18n::t("sql.ask_placeholder"))
        .unwrap_or_else(|| panic!("no Ask box in {texts:?}"));
    let at = at.center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(app, &ctx, vec![egui::Event::PointerMoved(at)]);
    frame(app, &ctx, vec![button(true)]);
    frame(app, &ctx, vec![button(false)]);
    frame(app, &ctx, vec![egui::Event::Text(question.into())]);
    assert_eq!(app.tabs[app.active_tab].sql_ask_input, question);
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(app, &ctx, vec![key(true)]);
    frame(app, &ctx, vec![key(false)]);
    assert!(app.ask_sql_job.is_some(), "Enter sent nothing");
    let started = Instant::now();
    while app.ask_sql_job.is_some() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
        frame(app, &ctx, vec![]);
    }
    let texts = frame(app, &ctx, vec![]);
    let want = "SELECT 1 UNION ALL SELECT 2";
    assert_eq!(app.tabs[app.active_tab].sql.query, want);
    assert!(
        texts.iter().any(|(t, _)| t == want),
        "in the editor but not on screen: {texts:?}"
    );
}

#[test]
fn the_box_beside_a_table_works_with_real_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].filter_dirty = true;
    app.open_sql_panel(0);
    type_and_send(&mut app, "two rows");
}

#[test]
fn the_box_without_a_table_works_with_real_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    app.open_sql_panel(0);
    type_and_send(&mut app, "two rows");
}

/// A connection that something else is using: loading the table, a query that
/// runs, a warehouse waking up. Ask reads the foreign keys on the same one.
#[test]
fn a_busy_connection_does_not_hold_the_question_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    let db = dir.path().join("server.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE orders(country VARCHAR, amount DOUBLE)")
        .unwrap();
    let conn = octa::db::DbConnection::file(
        "octa-test-ask-busy".into(),
        "Server",
        octa::db::DbEngine::DuckDb,
        db.to_str().unwrap(),
        false,
    );
    app.settings.db_connections.push(conn.clone());
    give_table(&mut app);
    app.tabs[0].db_origin = Some(crate::app::state::DbOrigin {
        conn_id: conn.id.clone(),
        catalog: None,
        schema: "main".into(),
        table: "orders".into(),
        identity: None,
    });
    app.tabs[0].sql_target = Some(conn.id.clone());
    let (shared, _) = app.db_conn_cache.get_or_connect(&conn, None, None).unwrap();
    let held = crate::app::db_conn_cache::lock_connector(&shared);
    ask(&mut app, "two rows");
    drop(held);
    assert_eq!(app.tabs[0].sql.query, "SELECT 1 UNION ALL SELECT 2");
}

fn prompt_of(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("stand-in.prompt")).unwrap()
}

fn note(app: &OctaApp) -> AskNote {
    app.tabs[0]
        .sql_ask_note
        .clone()
        .expect("a line under the box")
}

/// Until this was built a question was gone once it had an answer.
#[test]
fn the_question_stays_and_the_line_says_what_became_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].sql_ask_input = "two rows".into();
    ask(&mut app, "two rows");
    assert_eq!(app.tabs[0].sql_ask_input, "two rows");
    let done = note(&app);
    assert!(!done.failed, "{}", done.text);
    let who = app.settings.chat_profiles[0].name.clone();
    assert!(done.text.contains(&who), "{}", done.text);
    assert_eq!(app.ask_history.sql, ["two rows"]);
}

#[test]
fn an_error_stays_under_the_box_and_the_editor_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        "cat >/dev/null; echo 'not signed in' >&2; exit 1",
    ));
    give_table(&mut app);
    app.tabs[0].sql.query = "SELECT 7".into();
    app.tabs[0].sql_ask_input = "two rows".into();
    ask(&mut app, "two rows");
    assert_eq!(app.tabs[0].sql.query, "SELECT 7");
    assert_eq!(app.tabs[0].sql_ask_input, "two rows");
    let failed = note(&app);
    assert!(failed.failed && failed.text.contains("not signed in"));
    assert!(failed.undo.is_none());
}

/// Asked again, the new query takes the old one's place and nothing else's.
#[test]
fn the_next_answer_replaces_the_last_one_and_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        "cat > /dev/null; n=$(cat \"$0.n\" 2>/dev/null || echo 0); n=$((n+1)); \
         echo $n > \"$0.n\"; printf '```sql\\nSELECT %s00 AS answer\\n```\\n' $n",
    ));
    app.tabs[0].sql.query = "-- mine".into();
    ask(&mut app, "first");
    assert_eq!(app.tabs[0].sql.query, "-- mine\nSELECT 100 AS answer");
    ask(&mut app, "second");
    assert_eq!(app.tabs[0].sql.query, "-- mine\nSELECT 200 AS answer");
    let (before, after) = note(&app).undo.unwrap();
    assert_eq!(before, "-- mine\nSELECT 100 AS answer");
    assert_eq!(after, app.tabs[0].sql.query);

    // Changed by hand, it is the user's query now and stays.
    app.tabs[0].sql.query = "-- mine\nSELECT 200 AS my_answer".into();
    ask(&mut app, "third");
    assert!(
        app.tabs[0].sql.query.contains("SELECT 200 AS my_answer")
            && app.tabs[0].sql.query.contains("SELECT 300 AS answer"),
        "{}",
        app.tabs[0].sql.query
    );
}

#[test]
fn cancel_stops_the_program_keeps_the_question_and_drops_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        "cat >/dev/null; sleep 2; touch \"$0.done\"; echo 'SELECT 1'",
    ));
    app.tabs[0].sql_ask_input = "two rows".into();
    app.start_ask_sql(&eframe::egui::Context::default(), "two rows".into());
    std::thread::sleep(Duration::from_millis(400));
    app.cancel_ask_sql();
    std::thread::sleep(Duration::from_millis(2500));
    app.drain_ask_sql();
    assert!(app.ask_sql_job.is_none());
    assert_eq!(app.tabs[0].sql.query, "");
    assert_eq!(app.tabs[0].sql_ask_input, "two rows");
    assert!(
        !dir.path().join("stand-in.done").exists(),
        "the program went on"
    );
    // And the box is free again at once.
    ask(&mut app, "again");
    assert_eq!(app.tabs[0].sql.query, "SELECT 1");
}

#[test]
fn a_question_on_another_tab_says_why_it_waits() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), "cat >/dev/null; sleep 5"));
    app.tabs.push(TabState::new(Default::default()));
    let ctx = eframe::egui::Context::default();
    app.start_ask_sql(&ctx, "first".into());
    app.active_tab = 1;
    app.start_ask_sql(&ctx, "second".into());
    let told = app.tabs[1].sql_ask_note.clone().expect("not silence");
    assert_eq!(told.text, t("sql.ask_busy"));
    app.cancel_ask_sql();
}

/// A worker that panics never writes an answer. Waiting for it blocked Ask
/// until Octa was closed.
#[test]
fn a_worker_that_died_is_noticed() {
    let slot: AskSlot<u8> = Arc::new(Mutex::new(None));
    let worker = Arc::clone(&slot);
    assert!(take_answer(&slot).is_none(), "still at work");
    drop(worker);
    assert_eq!(take_answer(&slot), Some(Err(t("errs.ask_stopped"))));
    let worker = Arc::clone(&slot);
    *worker.lock().unwrap() = Some(Ok(7));
    drop(worker);
    assert_eq!(take_answer(&slot), Some(Ok(7)));
}

/// Values are data, so none leaves unless the setting says so.
#[test]
fn values_are_sent_only_when_the_setting_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].table.rows[0][0] = CellValue::String("Secretland".into());
    assert!(!app.settings.ask_sample_values, "off by default");
    ask(&mut app, "two rows");
    let prompt = prompt_of(dir.path());
    assert!(prompt.contains("country (Utf8)"), "{prompt}");
    assert!(!prompt.contains("Secretland"), "{prompt}");

    app.settings.ask_sample_values = true;
    ask(&mut app, "two rows");
    assert!(prompt_of(dir.path()).contains("Secretland"));
}

/// A program of its own gets told that there is nothing to look for.
#[test]
fn a_program_is_told_that_everything_is_in_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    ask(&mut app, "two rows");
    let prompt = prompt_of(dir.path());
    assert!(
        prompt.contains("Everything you need is in this message"),
        "{prompt}"
    );
    assert!(prompt.ends_with("two rows"), "{prompt}");
}

#[test]
fn a_query_duckdb_refuses_comes_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        "cat >/dev/null; printf '```sql\\nSELECT land FROM data\\n```\\n'; echo x >> \"$0.runs\"",
    ));
    give_table(&mut app);
    ask(&mut app, "the countries");
    assert_eq!(app.tabs[0].sql.query, "SELECT land FROM data");
    let told = note(&app);
    assert!(told.failed && told.text.contains("land"), "{}", told.text);
    let runs = std::fs::read_to_string(dir.path().join("stand-in.runs")).unwrap();
    assert_eq!(runs.lines().count(), 2, "asked once more, then no more");
}

/// With no table open the names are placeholders, and DuckDB not knowing
/// them is no fault.
#[test]
fn placeholder_names_are_no_fault() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        "cat >/dev/null; echo 'SELECT customer_id FROM orders'",
    ));
    ask(&mut app, "customers");
    assert!(!note(&app).failed, "{}", note(&app).text);
    assert!(note(&app).text.contains(&t("sql.ask_no_table_done")));
}

/// The box, the picker, the history and the clear button, with real clicks.
#[test]
fn clear_empties_the_box_and_leaves_the_editor() {
    use eframe::egui;
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    give_table(&mut app);
    app.tabs[0].filter_dirty = true;
    app.open_sql_panel(0);
    app.tabs[0].sql.query = "SELECT 7".into();
    app.tabs[0].sql_ask_input = "my question".into();
    app.tabs[0].sql_ask_note = Some(AskNote::failed("it went wrong".into()));
    let ctx = themed();
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = frame(&mut app, &ctx, vec![]);
    }
    assert!(texts.iter().any(|(t, _)| t == "it went wrong"), "{texts:?}");
    let (_, questions) = texts
        .iter()
        .find(|(text, _)| *text == t("sql.ask_history"))
        .expect("the history is always there");
    // The clear button is the one "x" on the line of the box.
    let (_, clear) = texts
        .iter()
        .find(|(text, at)| text == "x" && (at.center().y - questions.center().y).abs() < 4.0)
        .expect("a clear button on the box's line");
    let at = clear.center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    frame(&mut app, &ctx, vec![button(true)]);
    frame(&mut app, &ctx, vec![button(false)]);
    assert_eq!(app.tabs[0].sql_ask_input, "");
    assert!(app.tabs[0].sql_ask_note.is_none());
    assert_eq!(app.tabs[0].sql.query, "SELECT 7");
}

/// Picking another assistant changes who answers, not what was asked.
#[test]
fn changing_the_assistant_keeps_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    let mut other = app.settings.chat_profiles[0].clone();
    other.id = "other".into();
    other.name = "The other one".into();
    app.settings.chat_profiles.push(other);
    app.tabs[0].sql_ask_input = "two rows".into();
    app.tabs[0].sql_ask_profile = "other".into();
    ask(&mut app, "two rows");
    assert_eq!(app.tabs[0].sql_ask_input, "two rows");
    assert!(note(&app).text.contains("The other one"));
}

/// Docked at the side the panel may be 280 px wide. Every control of the row
/// is still inside it.
#[test]
fn a_narrow_panel_wraps_the_row_instead_of_cutting_it_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(dir.path(), ANSWER));
    let mut other = app.settings.chat_profiles[0].clone();
    other.id = "other".into();
    app.settings.chat_profiles.push(other);
    give_table(&mut app);
    app.tabs[0].filter_dirty = true;
    app.settings.sql_panel_position = octa::ui::settings::SqlPanelPosition::Left;
    app.open_sql_panel(0);
    app.tabs[0].sql_ask_input = "a question".into();
    let ctx = themed();
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = frame(&mut app, &ctx, vec![]);
    }
    let panel = egui_panel_right(&ctx);
    assert!(panel < 560.0, "narrow enough to matter: {panel}");
    for label in [t("sql.ask"), t("sql.ask_history")] {
        // The search bar has an Ask of its own, further right.
        assert!(
            texts
                .iter()
                .any(|(text, at)| *text == label && at.right() <= panel),
            "{label} is not inside the panel"
        );
    }
}

fn egui_panel_right(ctx: &eframe::egui::Context) -> f32 {
    eframe::egui::containers::panel::PanelState::load(ctx, eframe::egui::Id::new("sql_panel_left"))
        .expect("the panel was drawn")
        .outer_rect
        .right()
}

/// A MongoDB tab, its collection `shop.orders` on a connection whose own
/// database is `shop`. Nothing connects: MongoDB has no keys to read.
fn mongo_tab(app: &mut OctaApp) {
    let mut conn = octa::db::DbConnection::file(
        "octa-test-mongo".into(),
        "Store",
        octa::db::DbEngine::DuckDb,
        "unused",
        false,
    );
    conn.engine = octa::db::DbEngine::MongoDb;
    conn.database = "shop".into();
    app.settings.db_connections.push(conn);
    give_table(app);
    app.tabs[0].db_origin = Some(crate::app::state::DbOrigin {
        conn_id: "octa-test-mongo".into(),
        catalog: None,
        schema: "shop".into(),
        table: "orders".into(),
        identity: None,
    });
    app.tabs[0].sql_target = Some("octa-test-mongo".into());
}

#[test]
fn on_a_mongodb_tab_ask_writes_mongodb_s_own_language() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        r#"cat > "$0.prompt"; printf '```javascript\ndb.orders.aggregate([{ $group: { _id: "$country", n: { $sum: 1 } } }])\n```\n'"#,
    ));
    mongo_tab(&mut app);
    ask(&mut app, "orders per country");
    assert_eq!(
        app.tabs[0].sql.query,
        r#"db.orders.aggregate([{ $group: { _id: "$country", n: { $sum: 1 } } }])"#,
        "{:?}",
        app.tabs[0].sql_ask_note.as_ref().map(|n| &n.text)
    );
    assert!(!note(&app).failed, "{}", note(&app).text);
    let prompt = prompt_of(dir.path());
    assert!(prompt.contains("one MongoDB query"), "{prompt}");
    assert!(prompt.contains("The collection is db.orders"), "{prompt}");
    assert!(prompt.contains("- country"), "{prompt}");
    assert!(!prompt.contains("SELECT"), "no SQL is asked for: {prompt}");
}

#[test]
fn a_mongodb_answer_octa_cannot_run_goes_back_once_then_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(program(
        dir.path(),
        r#"cat >> "$0.prompt"; echo '```js'; echo 'db.orders.deleteMany({})'; echo '```'"#,
    ));
    mongo_tab(&mut app);
    ask(&mut app, "remove the orders");
    assert_eq!(app.tabs[0].sql.query, "db.orders.deleteMany({})");
    let said = note(&app);
    assert!(said.failed, "{}", said.text);
    let lead = octa::i18n::t("sql.ask_check_failed_shell").replace("{error}", "");
    assert!(said.text.contains(lead.trim()), "{}", said.text);
    assert!(said.text.contains("deleteMany"), "{}", said.text);
    let prompt = prompt_of(dir.path());
    assert!(
        prompt.contains("changes data"),
        "the refusal went back: {prompt}"
    );
}
