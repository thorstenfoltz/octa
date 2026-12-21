//! Closing a cloud tab, or Octa, while its save is still being uploaded.

use super::*;
use crate::app::state::CloudOrigin;
use octa::cloud::{CloudConnection, CloudKind, CloudSecret};
use octa::data::{CellValue, ColumnInfo, DataTable};
use octa::ui::settings::AppSettings;

/// One tab per name, each opened from the object `out/<name>` and unmodified.
fn app_with(names: &[&str]) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.tabs.clear();
    for name in names {
        let mut tab = TabState::new(octa::data::SearchMode::default());
        tab.table = DataTable {
            columns: vec![ColumnInfo {
                name: "id".into(),
                data_type: "Int64".into(),
            }],
            rows: vec![vec![CellValue::Int(1)]],
            ..DataTable::empty()
        };
        tab.filtered_rows = vec![0];
        tab.cloud_origin = Some(CloudOrigin {
            conn_id: "c".into(),
            key: format!("out/{name}"),
        });
        app.tabs.push(tab);
    }
    app
}

/// An upload to `out/<name>` that has been running for a while.
/// `own_save` is whether the tab of that name wrote its text.
fn running(app: &mut OctaApp, name: &str, own_save: Option<bool>) -> Upload {
    let key = format!("out/{name}");
    let tab = (app.tabs.iter())
        .find(|t| t.cloud_origin.as_ref().is_some_and(|o| o.key == key))
        .map(|t| t.id);
    let upload = Upload {
        url: format!("sftp://127.0.0.1:1/{key}"),
        object: ("c".into(), key),
        own_save: own_save.map(|text| (tab.expect("a tab of that name"), text)),
        started: std::time::Instant::now() - QUIET * 2,
    };
    app.cloud_browser.uploads.push(upload.clone());
    upload
}

fn keys(app: &OctaApp) -> Vec<&str> {
    app.tabs
        .iter()
        .map(|t| t.cloud_origin.as_ref().map_or("", |o| o.key.as_str()))
        .collect()
}

#[test]
fn a_tab_closes_once_its_upload_has_arrived() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let upload = running(&mut app, "a", Some(false));
    app.close_tab(0);
    assert_eq!(app.tabs.len(), 2, "still uploading");
    assert!(app.tab_is_readonly(0) && !app.tab_is_readonly(1));

    app.upload_over(upload, true, &ctx);
    assert_eq!(keys(&app), ["out/b"]);
    assert!(!app.show_close_confirm);
}

#[test]
fn another_tabs_upload_holds_nothing_up() {
    let mut app = app_with(&["a", "b"]);
    running(&mut app, "a", Some(false));
    // A copy written over the object `b` came from: `b` lost nothing by it.
    running(&mut app, "b", None);
    app.close_tab(1);
    assert_eq!(keys(&app), ["out/a"]);
}

#[test]
fn a_failed_upload_asks_about_the_tab_it_was_closing() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let upload = running(&mut app, "a", Some(false));
    app.close_tab(0);
    app.upload_over(upload, false, &ctx);
    app.next_queued_close();
    assert_eq!(app.tabs.len(), 2);
    assert!(app.tabs[0].is_modified());
    assert!(app.show_close_confirm);
    assert_eq!(app.pending_close_tab, Some(0));
    assert!(!app.tab_is_readonly(0), "it can be saved again");
}

#[test]
fn a_failed_upload_nobody_waits_for_only_marks_the_tab() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a"]);
    let upload = running(&mut app, "a", Some(false));
    app.upload_over(upload, false, &ctx);
    app.next_queued_close();
    assert!(app.tabs[0].is_modified());
    assert!(!app.show_close_confirm);
}

/// Saved twice in a row: the first one arriving says nothing of the second.
#[test]
fn a_tab_saved_twice_waits_for_both_uploads() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let first = running(&mut app, "a", Some(false));
    let mut second = first.clone();
    second.started = std::time::Instant::now();
    app.cloud_browser.uploads.push(second.clone());
    app.close_tab(0);
    app.upload_over(first, true, &ctx);
    assert_eq!(app.tabs.len(), 2);
    app.upload_over(second, true, &ctx);
    assert_eq!(keys(&app), ["out/b"]);
}

#[test]
fn several_tabs_close_each_with_its_own_upload() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b", "c"]);
    let uploads: Vec<Upload> = ["a", "b", "c"]
        .iter()
        .map(|n| running(&mut app, n, Some(false)))
        .collect();
    for i in (0..3).rev() {
        app.close_tab(i);
    }
    assert_eq!(app.tabs.len(), 3);
    app.upload_over(uploads[1].clone(), true, &ctx);
    assert_eq!(keys(&app), ["out/a", "out/c"]);
    app.upload_over(uploads[0].clone(), true, &ctx);
    app.upload_over(uploads[2].clone(), true, &ctx);
    assert_eq!(keys(&app), [""], "the blank tab Octa always keeps");
}

#[test]
fn quitting_waits_for_every_upload() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let a = running(&mut app, "a", Some(false));
    let copy = running(&mut app, "elsewhere", None);
    app.request_exit(&ctx);
    assert!(!app.confirmed_close && !app.show_close_confirm);
    assert!(app.tab_is_readonly(1), "an edit now would go unasked");
    app.upload_over(a, true, &ctx);
    assert!(!app.confirmed_close);
    app.upload_over(copy, true, &ctx);
    assert!(app.confirmed_close);
    assert_eq!(app.tabs.len(), 2, "Reopen last session sees them all");
}

#[test]
fn a_quit_asks_about_the_tab_whose_upload_failed() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let upload = running(&mut app, "b", Some(false));
    app.request_exit(&ctx);
    app.upload_over(upload, false, &ctx);
    assert!(app.show_close_confirm && !app.confirmed_close);
    assert_eq!(app.active_tab, 1);

    // "Don't Save".
    app.show_close_confirm = false;
    app.next_exit_tab(&ctx);
    assert!(app.confirmed_close);
}

/// An upload ending while another tab's question is up must not skip it.
#[test]
fn an_upload_ending_leaves_an_open_question_alone() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let upload = running(&mut app, "a", Some(false));
    app.tabs[1].raw_content_modified = true;
    app.request_exit(&ctx);
    assert!(app.show_close_confirm);
    app.upload_over(upload, true, &ctx);
    assert!(app.show_close_confirm && !app.confirmed_close);
    assert_eq!(app.active_tab, 1);
}

#[test]
fn a_copy_that_did_not_arrive_stops_the_quit() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a"]);
    let copy = running(&mut app, "copy", None);
    app.request_exit(&ctx);
    app.upload_over(copy, false, &ctx);
    assert!(!app.confirmed_close && !app.show_close_confirm);
    assert!(!app.tab_is_readonly(0));
}

/// The later save read the same file afterwards, so it holds everything.
#[test]
fn only_the_last_upload_of_a_tab_decides_whether_it_is_saved() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a"]);
    let first = running(&mut app, "a", Some(false));
    let mut second = first.clone();
    second.started = std::time::Instant::now();
    app.cloud_browser.uploads.push(second.clone());
    app.upload_over(first, false, &ctx);
    assert!(!app.tabs[0].is_modified());
    app.upload_over(second, false, &ctx);
    assert!(app.tabs[0].is_modified());
}

/// Two tabs on one object have a downloaded copy each.
#[test]
fn a_failed_upload_leaves_the_other_tab_on_that_object_alone() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "a"]);
    let upload = running(&mut app, "a", Some(false));
    assert!(app.tab_uploading(0) && !app.tab_uploading(1));
    app.upload_over(upload, false, &ctx);
    assert!(app.tabs[0].is_modified() && !app.tabs[1].is_modified());
}

#[test]
fn a_refresh_waits_for_the_upload() {
    let ctx = egui::Context::default();
    let mut app = with_server(&["a"]);
    let upload = running(&mut app, "a", Some(false));
    let how = crate::app::refresh::RefreshAs {
        in_place: true,
        discard_edits: true,
    };
    app.refresh_tab_as(0, how, &ctx);
    assert!(
        app.reload_target.is_none(),
        "the object is still the old one"
    );
    assert_eq!(
        app.status_message.as_ref().map(|(m, _)| m.as_str()),
        Some(t("refresh.after_upload").as_str())
    );
    app.upload_over(upload, true, &ctx);
    let target = app.reload_target.as_ref().expect("reads it now");
    assert!(target.tab == 0 && target.discard_edits);
    assert!(app.tabs[0].refresh_after_upload.is_none());
}

#[test]
fn a_failed_upload_drops_the_refresh_that_waited_for_it() {
    let ctx = egui::Context::default();
    let mut app = with_server(&["a"]);
    let upload = running(&mut app, "a", Some(false));
    app.refresh_tab(0, true, &ctx);
    app.upload_over(upload, false, &ctx);
    assert!(app.reload_target.is_none());
    assert!(app.tabs[0].refresh_after_upload.is_none());
    assert!(app.tabs[0].is_modified());
}

/// One frame of the window; the texts painted and where.
fn frame(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Pos2)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_string(),
                t.visual_bounding_rect().center(),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 900.0),
        )),
        ..Default::default()
    };
    let mut shown = ctx.run_ui(input, |ui| render_upload_wait_dialog(app, ui.ctx()));
    shown.textures_delta.clear();
    let mut out = Vec::new();
    for s in &shown.shapes {
        walk(&s.shape, &mut out);
    }
    out
}

fn click(ctx: &egui::Context, app: &mut OctaApp, label: &str) {
    for _ in 0..3 {
        frame(ctx, app, vec![]);
    }
    let texts = frame(ctx, app, vec![]);
    let pos = texts
        .iter()
        .find(|(s, _)| s == label)
        .unwrap_or_else(|| panic!("{label} not seen in {texts:?}"))
        .1;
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
fn the_window_names_the_file_and_only_shows_for_a_wait() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a.csv", "b.csv"]);
    running(&mut app, "a.csv", Some(false));
    assert!(frame(&ctx, &mut app, vec![]).is_empty(), "nobody waits");
    app.close_tab(0);
    frame(&ctx, &mut app, vec![]);
    let texts = frame(&ctx, &mut app, vec![]);
    assert!(texts.iter().any(|(s, _)| s == "a.csv"), "{texts:?}");
    assert!(!texts.iter().any(|(s, _)| s == "b.csv"), "{texts:?}");

    // A save that only just started is usually over before one could read.
    app.cloud_browser.uploads[0].started = std::time::Instant::now();
    assert!(frame(&ctx, &mut app, vec![]).is_empty());
}

#[test]
fn close_without_waiting_closes_the_tab_and_a_quit_still_waits() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    running(&mut app, "a", Some(false));
    app.close_tab(0);
    click(&ctx, &mut app, &t("cloud.wait_close_now"));
    assert_eq!(keys(&app), ["out/b"]);

    app.request_exit(&ctx);
    assert!(!app.confirmed_close);
    click(&ctx, &mut app, &t("cloud.wait_close_now"));
    assert!(app.confirmed_close);
}

#[test]
fn cancel_keeps_the_tab_and_octa_open() {
    let ctx = egui::Context::default();
    let mut app = app_with(&["a", "b"]);
    let upload = running(&mut app, "a", Some(false));
    app.close_tab(0);
    click(&ctx, &mut app, &t("common.cancel"));
    app.request_exit(&ctx);
    click(&ctx, &mut app, &t("common.cancel"));
    app.upload_over(upload, true, &ctx);
    assert_eq!(app.tabs.len(), 2);
    assert!(!app.confirmed_close && !app.tab_is_readonly(0));
}

/// [`app_with`], its connection a server that refuses at once.
fn with_server(names: &[&str]) -> OctaApp {
    let mut app = app_with(names);
    app.settings.cloud_secrets.insert(
        "c".into(),
        serde_json::to_string(&CloudSecret::Password("pw".into())).unwrap(),
    );
    app.settings.cloud_connections.push(CloudConnection {
        id: "c".into(),
        name: "files".into(),
        kind: CloudKind::Sftp,
        bucket: octa::cloud::sftp_authority("127.0.0.1", 1),
        username: Some("u".into()),
        ssh_auth: Some(octa::ssh::SshAuth::Password),
        accept_new_host_key: true,
        allow_writes: true,
        ..Default::default()
    });
    app
}

/// Run the frame loop's drain until no upload is left.
fn land_uploads(app: &mut OctaApp) {
    let ctx = egui::Context::default();
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while !app.cloud_browser.uploads.is_empty() {
        assert!(std::time::Instant::now() < until, "the upload never ended");
        app.drain_cloud_pending_open(&ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Side by side the older save could arrive last.
#[test]
fn uploads_to_one_address_take_turns_and_others_do_not_wait() {
    let mut app = with_server(&["a", "b"]);
    let file = std::path::PathBuf::from("/nowhere/t.csv");
    let mut start = |key: &str| {
        app.start_cloud_upload("c".into(), key.into(), file.clone(), None, None);
        app.cloud_browser.upload_queue.len()
    };
    assert_eq!(start("out/a"), 0);
    assert_eq!(start("out/a"), 1);
    assert_eq!(start("out/b"), 1, "another file goes at once");
    assert_eq!(start("out/a"), 2);
    // The same file through a second connection.
    let mut other = app.settings.cloud_connections[0].clone();
    other.id = "c2".into();
    app.settings.cloud_connections.push(other);
    app.start_cloud_upload("c2".into(), "out/a".into(), file, None, None);
    let queued: Vec<&str> = (app.cloud_browser.upload_queue.iter())
        .map(|j| j.upload.object.0.as_str())
        .collect();
    assert_eq!(queued, ["c", "c", "c2"], "first come, first served");

    land_uploads(&mut app);
    assert!(
        app.cloud_browser.upload_queue.is_empty(),
        "each had its turn"
    );
}

/// The whole way, from Save over a real worker to a server that refuses.
#[test]
fn closing_right_after_save_does_not_lose_a_refused_upload() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("t.csv");
    std::fs::write(&local, "id\n1\n").unwrap();
    let mut app = with_server(&["t.csv"]);
    app.tabs[0].table.source_path = Some(local.to_string_lossy().into_owned());
    app.tabs[0].table.set(0, 0, CellValue::Int(9));
    app.save_tab(0);
    assert!(!app.tabs[0].is_modified(), "saved as far as the copy goes");
    app.close_tab(0);

    land_uploads(&mut app);
    app.next_queued_close();
    assert_eq!(keys(&app), ["out/t.csv"]);
    assert_eq!(app.tabs[0].table.get(0, 0), Some(&CellValue::Int(9)));
    assert!(app.tabs[0].is_modified() && app.show_close_confirm);
}
