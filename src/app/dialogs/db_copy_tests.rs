use super::*;

#[test]
fn lane_note_matches_lane() {
    assert_eq!(
        lane_note_key(choose_lane(DbEngine::Postgres, DbEngine::MySql)),
        "db.copy_lane_fast"
    );
    assert_eq!(
        lane_note_key(choose_lane(DbEngine::Postgres, DbEngine::Snowflake)),
        "db.copy_lane_universal"
    );
}

use super::super::big_copy::tests::{click, frame, seen};
use octa::db::DbConnection;

/// Two SQLite files, the source with three rows, and the window open on it.
fn window(dir: &std::path::Path) -> OctaApp {
    let file = |name: &str, sql: &str| {
        let path = dir.join(name);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(sql).unwrap();
        DbConnection::file(
            format!("octa-test-{name}"),
            name,
            DbEngine::Sqlite,
            &path.to_string_lossy(),
            true,
        )
    };
    let settings = octa::ui::settings::AppSettings {
        db_connections: vec![
            file(
                "from.sqlite",
                "CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (1), (2), (3);",
            ),
            file("to.sqlite", "PRAGMA user_version = 1;"),
        ],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, octa::ui::settings::IconVariant::Rose);
    app.open_db_copy_dialog(
        "octa-test-from.sqlite".into(),
        None,
        "main".into(),
        "t".into(),
    );
    app
}

fn st(app: &mut OctaApp) -> &mut DbCopyState {
    app.db_copy_dialog.as_mut().unwrap()
}

/// Frames until nothing is looked up or copied any more.
fn settle(ctx: &egui::Context, app: &mut OctaApp) {
    for _ in 0..2000 {
        frame(ctx, app, vec![]);
        if st(app).check.is_none() && st(app).job.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the copy did not end");
}

fn rows_there(dir: &std::path::Path) -> i64 {
    let db = rusqlite::Connection::open(dir.join("to.sqlite")).unwrap();
    db.query_row("SELECT count(*) FROM t", [], |r| r.get(0))
        .unwrap()
}

/// A small copy takes one click. Replace of a table that is there waits for
/// a second one, and a changed target takes the summary away.
#[test]
fn replace_waits_for_start_now_and_a_small_copy_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = window(dir.path());
    let go = t("dialog.dbc_copy");
    click(&ctx, &mut app, &go);
    settle(&ctx, &mut app);
    let done = st(&mut app).result_msg.clone();
    assert!(matches!(done, Some((true, _))), "{done:?}");
    assert_eq!(rows_there(dir.path()), 3);

    st(&mut app).mode = DbWriteMode::Replace;
    click(&ctx, &mut app, &go);
    settle(&ctx, &mut app);
    let (plan, _) = st(&mut app).plan.clone().expect("a summary");
    assert_eq!(plan.replaces.as_deref(), Some("main.t"));
    let counted = row_estimate::RowCount {
        rows: 3,
        estimate: false,
    };
    assert_eq!(plan.size, SourceSize::Rows(Some(counted)));
    let shapes = frame(&ctx, &mut app, vec![]);
    let warning = t("big_copy.table_replaced").replace("{name}", "main.t");
    assert!(seen(&shapes, &warning).is_some());
    let limit = format!("{}: 10,000,000", t("settings.ask_copy_rows"));
    assert!(seen(&shapes, &limit).is_some(), "{limit}");

    st(&mut app).mode = DbWriteMode::Append;
    frame(&ctx, &mut app, vec![]);
    assert!(st(&mut app).plan.is_none());

    st(&mut app).mode = DbWriteMode::Replace;
    click(&ctx, &mut app, &go);
    settle(&ctx, &mut app);
    click(&ctx, &mut app, &t("big_copy.start"));
    settle(&ctx, &mut app);
    let done = st(&mut app).result_msg.clone();
    assert!(matches!(done, Some((true, _))), "{done:?}");
    assert_eq!(rows_there(dir.path()), 3);
}

#[test]
fn stop_and_quit_both_stop_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = window(dir.path());
    let job = Job::start();
    let (slot, stop) = (job.slot.clone(), job.stop.clone());
    job.rows.store(50_000, Ordering::Relaxed);
    st(&mut app).job = Some(job);
    frame(&ctx, &mut app, vec![]);
    let shapes = frame(&ctx, &mut app, vec![]);
    let rows = t("big_copy.rows_done").replace("{n}", "50,000");
    assert!(seen(&shapes, &rows).is_some(), "{rows}");
    // Another one does not push it aside.
    app.open_db_copy_dialog("x".into(), None, "main".into(), "other".into());
    assert_eq!(st(&mut app).src_table, "t");
    // Quitting stops it and waits for its end.
    app.request_exit(&ctx);
    assert!(stop.load(Ordering::Relaxed) && !app.confirmed_close);
    assert!(app.db_copy_dialog.is_none());
    *slot.lock().unwrap() = Some(Ok("stopped there".into()));
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.status_message.as_ref().unwrap().0, "stopped there");
    assert!(app.confirmed_close);

    let dir = tempfile::tempdir().unwrap();
    let mut app = window(dir.path());
    let job = Job::start();
    let stop = job.stop.clone();
    st(&mut app).job = Some(job);
    click(&ctx, &mut app, &t("dialog.dbx_stop"));
    assert!(stop.load(Ordering::Relaxed));
}

/// A stopped Replace says that the old table is gone, once it is.
#[test]
fn a_stopped_copy_says_what_is_at_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let app = window(dir.path());
    let target = DbCopyEnd {
        ssh_secret: None,
        conn: app.settings.db_connections[1].clone(),
        catalog: None,
        schema: "main".into(),
        table: "t".into(),
    };
    let say = |created, replaced| {
        let report = DbCopyReport {
            rows_copied: 50_000,
            created,
            stopped: true,
            ..Default::default()
        };
        done_message(&target, false, replaced, &report, false)
    };
    let gone = t("big_copy.old_table_gone");
    assert!(say(true, true).contains("50,000") && say(true, true).ends_with(&gone));
    assert!(!say(false, true).contains(&gone));
    assert!(!say(true, false).contains(&gone));
}

/// A long copy asks before it is stopped, and a yes does what was asked for.
#[test]
fn a_long_copy_is_stopped_only_after_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = window(dir.path());
    let mut job = Job::start();
    let two = std::time::Duration::from_secs(120);
    job.started = Instant::now().checked_sub(two).unwrap();
    let stop = job.stop.clone();
    st(&mut app).job = Some(job);
    click(&ctx, &mut app, &t("dialog.dbx_stop"));
    assert_eq!(app.stop_ask, Some(big_copy::StopAsk::Rows { close: false }));
    assert!(!stop.load(Ordering::Relaxed));
    frame(&ctx, &mut app, vec![]);
    let shapes = frame(&ctx, &mut app, vec![]);
    assert!(seen(&shapes, &t("big_copy.ask_rows")).is_some());

    app.stop_ask = Some(big_copy::StopAsk::Rows { close: true });
    // Only the question's own Stop button is left to find.
    let open = app.db_copy_dialog.as_mut().unwrap();
    open.size = DialogSize::Minimized;
    click(&ctx, &mut app, &t("dialog.dbx_stop"));
    assert!(stop.load(Ordering::Relaxed) && app.db_copy_dialog.is_none());
    assert_eq!(app.closed_db_copies.len(), 1);
}
