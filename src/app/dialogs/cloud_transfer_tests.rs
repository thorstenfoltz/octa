use super::*;
use octa::cloud::{CloudConnection, CloudKind};

fn conn(kind: CloudKind, prefix: Option<&str>) -> CloudConnection {
    CloudConnection {
        kind,
        bucket: "b".into(),
        prefix: prefix.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn a_copy_to_another_connection_lands_in_its_start_folder() {
    let sftp = conn(CloudKind::Sftp, Some("home/anna/"));
    // A file keeps its name, a folder its name and the slash.
    assert_eq!(
        suggest_target_key(&sftp, "data/2026/sales.csv", false, false, "x"),
        "home/anna/sales.csv"
    );
    assert_eq!(
        suggest_target_key(&sftp, "data/2026/", true, false, "x"),
        "home/anna/2026/"
    );
    // Several sources go into the folder itself.
    assert_eq!(
        suggest_target_key(&sftp, "data/a.csv", false, true, "x"),
        "home/anna/"
    );
    // No start folder: the top of the bucket or server.
    let s3 = conn(CloudKind::S3, None);
    assert_eq!(
        suggest_target_key(&s3, "upload/x/t.csv", false, false, "x"),
        "t.csv"
    );
    assert_eq!(suggest_target_key(&s3, "a.csv", false, true, "x"), "");
}

#[test]
fn an_account_level_target_keeps_the_source_path() {
    let account = CloudConnection {
        account_level: true,
        ..conn(CloudKind::S3, None)
    };
    assert_eq!(
        suggest_target_key(
            &account,
            "data/sales.csv",
            false,
            false,
            "bkt/data/sales.csv"
        ),
        "bkt/data/sales.csv"
    );
}

/// The first of three moves is done when the second fails: the window keeps
/// the other two, under the names they had, and still wants a folder when one
/// is left.
#[test]
fn a_stopped_batch_keeps_only_the_rest_with_their_names() {
    let settings = octa::ui::settings::AppSettings {
        cloud_connections: vec![CloudConnection {
            id: "c".into(),
            ..conn(CloudKind::S3, None)
        }],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, octa::ui::settings::IconVariant::Rose);
    let pick = |key: &str| CloudSelection {
        conn_id: "c".into(),
        key: key.into(),
        name: "report.csv".into(),
    };
    let srcs = vec![
        pick("jan/report.csv"),
        pick("feb/report.csv"),
        pick("mar/report.csv"),
    ];
    app.open_cloud_transfer(srcs, CloudObjOp::Move);
    let mut st = app.cloud_transfer_dialog.take().unwrap();
    assert_eq!(st.names, ["report.csv", "report_2.csv", "report_3.csv"]);
    st.drop_finished(1);
    assert_eq!(st.names, ["report_2.csv", "report_3.csv"]);
    st.drop_finished(1);
    assert_eq!(st.srcs[0].key, "mar/report.csv");
    assert_eq!(st.names, ["report_3.csv"]);
    assert!(st.batch && !st.is_folder());
}

/// A move deletes at its source, so a connection without Allow writes there
/// refuses it, as it does a delete. Only the target used to be asked.
#[test]
fn a_move_needs_writes_at_the_source_too() {
    let named = |id: &str, allow_writes| CloudConnection {
        id: id.into(),
        name: id.into(),
        allow_writes,
        ..conn(CloudKind::S3, None)
    };
    let settings = octa::ui::settings::AppSettings {
        cloud_connections: vec![named("open", true), named("shut", false)],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, octa::ui::settings::IconVariant::Rose);
    let pick = |conn_id: &str| CloudSelection {
        conn_id: conn_id.into(),
        key: "a.csv".into(),
        name: "a.csv".into(),
    };
    for op in [CloudObjOp::Move, CloudObjOp::Delete] {
        app.open_cloud_transfer(vec![pick("open"), pick("shut")], op);
        let mut st = app.cloud_transfer_dialog.take().unwrap();
        st.tgt_conn_id = "open".into();
        st.tgt_key = "all/".into();
        app.spawn_cloud_transfer(&mut st, &egui::Context::default());
        assert!(st.job.is_none());
        let (ok, msg) = st.result_msg.unwrap();
        assert!(!ok && msg.contains("shut"), "{msg}");
    }
}

use super::super::big_copy::tests::{click, frame, seen};

/// An SFTP server nobody answers at: a started worker only fails.
fn window(op: CloudObjOp) -> OctaApp {
    let settings = octa::ui::settings::AppSettings {
        cloud_connections: vec![CloudConnection {
            id: "octa-test-nowhere".into(),
            name: "nowhere".into(),
            allow_writes: true,
            ..conn(CloudKind::Sftp, None)
        }],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, octa::ui::settings::IconVariant::Rose);
    let pick = |key: &str| CloudSelection {
        conn_id: "octa-test-nowhere".into(),
        key: key.into(),
        name: key.into(),
    };
    app.settings.cloud_connections[0].bucket = "127.0.0.1:1".into();
    app.open_cloud_transfer(vec![pick("a.csv"), pick("b.csv")], op);
    app.cloud_transfer_dialog.as_mut().unwrap().tgt_key = "t/".into();
    app
}

fn st(app: &mut OctaApp) -> &mut CloudTransferState {
    app.cloud_transfer_dialog.as_mut().unwrap()
}

/// As if the look at both sides had come back with `plan`.
fn looked(app: &mut OctaApp, plan: TransferPlan) {
    let st = st(app);
    st.check = Some(Check {
        target: st.target(),
        slot: Arc::new(Mutex::new(Some(Ok(plan)))),
    });
}

/// A running worker played by the test.
fn running(app: &mut OctaApp) -> (TransferSlot, Arc<Watch>) {
    let (slot, watch): (TransferSlot, Arc<Watch>) = Default::default();
    st(app).job = Some(Job {
        slot: slot.clone(),
        watch: watch.clone(),
        started: std::time::Instant::now(),
        plan: None,
    });
    (slot, watch)
}

fn ends(slot: &TransferSlot, finished: usize, report: TransferReport) {
    *slot.lock().unwrap() = Some(TransferEnd {
        finished,
        outcome: Ok(report),
    });
}

#[test]
fn a_small_copy_starts_by_itself_and_an_overwriting_one_waits() {
    let ctx = egui::Context::default();
    let small = TransferPlan {
        objects: 2,
        bytes: 10,
        ..Default::default()
    };
    let mut app = window(CloudObjOp::Copy);
    looked(&mut app, small.clone());
    frame(&ctx, &mut app, vec![]);
    assert!(st(&mut app).job.is_some(), "one click is enough");

    let mut app = window(CloudObjOp::Copy);
    let over = TransferPlan {
        replaced: 1,
        ..small
    };
    looked(&mut app, over.clone());
    frame(&ctx, &mut app, vec![]);
    assert!(st(&mut app).job.is_none());
    let shapes = frame(&ctx, &mut app, vec![]);
    let warning = t("big_copy.replaced").replace("{n}", "1");
    assert!(seen(&shapes, &warning).is_some(), "{warning}");
    // And which setting decides, with its number.
    let limit = format!("{}: 10", t("settings.ask_copy_gb"));
    assert!(seen(&shapes, &limit).is_some(), "{limit}");
    // Another target: the summary says nothing about it.
    st(&mut app).tgt_key = "elsewhere/".into();
    frame(&ctx, &mut app, vec![]);
    assert!(st(&mut app).plan.is_none());

    looked(&mut app, over);
    click(&ctx, &mut app, &t("big_copy.start"));
    let st = st(&mut app);
    assert!(st.job.is_some() || st.result_msg.is_some(), "it started");
}

#[test]
fn stop_keeps_the_rest_in_the_window() {
    let ctx = egui::Context::default();
    let mut app = window(CloudObjOp::Move);
    let (slot, watch) = running(&mut app);
    click(&ctx, &mut app, &t("dialog.dbx_stop"));
    assert!(watch.stopping());
    let shapes = frame(&ctx, &mut app, vec![]);
    assert!(seen(&shapes, &t("big_copy.stopping")).is_some());
    ends(
        &slot,
        1,
        TransferReport {
            objects: 1,
            stopped: true,
            ..Default::default()
        },
    );
    frame(&ctx, &mut app, vec![]);
    let st = st(&mut app);
    assert!(st.job.is_none());
    assert_eq!(st.srcs.len(), 1);
    assert_eq!(st.srcs[0].key, "b.csv");
    let want = t("big_copy.stopped_files").replace("{n}", "1");
    assert_eq!(st.result_msg, Some((true, want)));
}

/// Closing the window cancels; the outcome lands in the status bar.
#[test]
fn closing_the_window_stops_the_work() {
    let ctx = egui::Context::default();
    let mut app = window(CloudObjOp::Copy);
    let (slot, watch) = running(&mut app);
    // Another one does not push it aside.
    let again = st(&mut app).srcs.clone();
    app.open_cloud_transfer(again, CloudObjOp::Delete);
    assert!(st(&mut app).op == CloudObjOp::Copy && !watch.stopping());

    let open = app.cloud_transfer_dialog.take().unwrap();
    app.cancel_transfer(open);
    assert!(watch.stopping());
    ends(
        &slot,
        0,
        TransferReport {
            objects: 1,
            stopped: true,
            ..Default::default()
        },
    );
    frame(&ctx, &mut app, vec![]);
    assert!(app.closed_transfers.is_empty());
    let (msg, _) = app.status_message.as_ref().unwrap();
    assert_eq!(*msg, t("big_copy.stopped_files").replace("{n}", "1"));
}

/// Quitting stops the work and closes once it has ended, or after a while
/// when it does not.
#[test]
fn quitting_stops_the_work_first() {
    let ctx = egui::Context::default();
    let mut app = window(CloudObjOp::Copy);
    let (slot, watch) = running(&mut app);
    app.request_exit(&ctx);
    assert!(watch.stopping());
    frame(&ctx, &mut app, vec![]);
    assert!(!app.confirmed_close, "it waits for the end");
    ends(&slot, 0, TransferReport::default());
    frame(&ctx, &mut app, vec![]);
    assert!(app.confirmed_close);

    let mut app = window(CloudObjOp::Copy);
    let _held = running(&mut app);
    app.request_exit(&ctx);
    let long_ago = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(11));
    app.exit_after_copies = Some(long_ago.unwrap());
    frame(&ctx, &mut app, vec![]);
    assert!(app.confirmed_close);
}

fn two_minutes_ago() -> std::time::Instant {
    let two = std::time::Duration::from_secs(120);
    std::time::Instant::now().checked_sub(two).unwrap()
}

/// Work that has run for long is stopped only after a second yes, whichever
/// way it was to end.
#[test]
fn long_work_is_stopped_only_after_a_question() {
    let ctx = egui::Context::default();
    let mut app = window(CloudObjOp::Copy);
    let (_slot, watch) = running(&mut app);
    st(&mut app).job.as_mut().unwrap().started = two_minutes_ago();

    click(&ctx, &mut app, &t("dialog.dbx_stop"));
    assert_eq!(
        app.stop_ask,
        Some(big_copy::StopAsk::Files { close: false })
    );
    click(&ctx, &mut app, &t("big_copy.keep"));
    assert!(app.stop_ask.is_none() && !watch.stopping());

    // Quitting asks, and "keep going" calls the quit off.
    app.request_exit(&ctx);
    assert_eq!(app.stop_ask, Some(big_copy::StopAsk::Quit));
    assert!(app.is_readonly(), "a later edit would go unasked");
    click(&ctx, &mut app, &t("big_copy.keep"));
    assert!(!watch.stopping() && app.exit_queue.is_none() && !app.is_readonly());

    app.request_exit(&ctx);
    click(&ctx, &mut app, &t("big_copy.stop_quit"));
    assert!(watch.stopping() && app.exit_after_copies.is_some());
}

/// Ended by itself while the question was up: nothing is left to ask.
#[test]
fn the_question_goes_when_the_work_has_ended() {
    let ctx = egui::Context::default();
    let mut app = window(CloudObjOp::Copy);
    let (slot, _watch) = running(&mut app);
    st(&mut app).job.as_mut().unwrap().started = two_minutes_ago();
    app.request_exit(&ctx);
    ends(&slot, 0, TransferReport::default());
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert!(app.stop_ask.is_none() && app.exit_queue.is_none() && !app.confirmed_close);
    assert!(app.cloud_transfer_dialog.is_some(), "it shows the outcome");
}

/// The window's own X asks nobody unless there is something to lose.
#[test]
fn a_running_copy_holds_back_the_window_x() {
    let mut app = window(CloudObjOp::Copy);
    assert!(!app.exit_has_work());
    let _held = running(&mut app);
    assert!(app.exit_has_work());
    let open = app.cloud_transfer_dialog.take().unwrap();
    app.cancel_transfer(open);
    assert!(app.exit_has_work(), "still on its way to an end");
}
