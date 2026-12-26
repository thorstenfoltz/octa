use crate::app::state::OctaApp;
use std::time::{Duration, Instant};

/// Run the update loop's drain until the active tab's right side landed.
fn land(app: &mut OctaApp) {
    let ctx = eframe::egui::Context::default();
    let start = Instant::now();
    while app.tabs[app.active_tab].compare_loading.is_some() {
        assert!(start.elapsed() < Duration::from_secs(30), "never landed");
        app.drive_compare_loads(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn app_with(left: std::path::PathBuf) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.load_file(left);
    app
}

/// The right side is read on a worker, as two 20 MB Parquet files froze the
/// window while it was read on it: the call returns with the tab already in
/// the Compare view, and a read overtaken by another right side is dropped.
#[test]
fn the_right_side_is_read_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    let [left, a, b] = ["left", "a", "b"].map(|n| dir.path().join(format!("{n}.csv")));
    std::fs::write(&left, "x\n1\n").unwrap();
    std::fs::write(&a, "x\n2\n").unwrap();
    std::fs::write(&b, "x\n3\n4\n").unwrap();
    let mut app = app_with(left);

    app.begin_compare_with_path(a.clone());
    let tab = &app.tabs[app.active_tab];
    assert_eq!(tab.view_mode, octa::data::ViewMode::Compare);
    assert!(tab.compare_loading.is_some());
    assert!(tab.compare_right_table.is_none());

    // A second right side replaces the first read.
    app.begin_compare_with_path(b.clone());
    land(&mut app);
    let rows = app.tabs[app.active_tab]
        .compare_right_table
        .as_ref()
        .map(|t| t.row_count());
    assert_eq!(rows, Some(2));

    // The right side changed meanwhile (the assistant's proposal, say): the
    // finished read is dropped, not put over it.
    app.begin_compare_with_path(a);
    app.tabs[app.active_tab].compare_right_path = Some(b);
    land(&mut app);
    assert!(app.tabs[app.active_tab].compare_right_table.is_none());
}

/// The right side of a compare is read in its own character set, from a file
/// and from a Git revision alike: as UTF-8 only it had no text, so a
/// Windows-1252 file got no text diff.
#[test]
fn a_legacy_charset_right_side_gets_a_text_diff() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.csv");
    let right = dir.path().join("right.csv");
    std::fs::write(&left, b"name\nM\xfcller\nCaf\xe9 cr\xe8me\n").unwrap();
    let bytes = b"name\nM\xfcller GmbH\nCaf\xe9 cr\xe8me\n".to_vec();
    std::fs::write(&right, &bytes).unwrap();
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.load_file(left);
    app.begin_compare_with_path(right);
    land(&mut app);
    let tab = &app.tabs[app.active_tab];
    let raw = tab.compare_right_raw.as_deref().expect("right text");
    assert!(raw.contains("M\u{fc}ller GmbH"), "{raw}");
    assert_eq!(tab.compare_mode, octa::data::CompareMode::TextDiff);

    app.begin_compare_with_git_bytes(bytes, "csv", "HEAD".into());
    land(&mut app);
    let raw = app.tabs[app.active_tab].compare_right_raw.as_deref();
    assert!(raw.expect("right text").contains("M\u{fc}ller GmbH"));
}

/// A right side whose table does not read still gets its text in its own
/// character set: a broken Windows-1252 JSON read as UTF-8 had none, so the
/// compare fell to rows and showed only the read error.
#[test]
fn a_right_side_that_does_not_parse_keeps_its_legacy_text() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.json");
    let right = dir.path().join("right.json");
    std::fs::write(&left, b"[{\"name\": \"M\xfcller\"}]\n").unwrap();
    let bytes = b"[{\"name\": \"M\xfcller GmbH\"},\n".to_vec();
    std::fs::write(&right, &bytes).unwrap();
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.load_file(left);
    app.begin_compare_with_path(right);
    land(&mut app);
    let tab = &app.tabs[app.active_tab];
    assert!(tab.compare_right_table.is_none());
    let raw = tab.compare_right_raw.as_deref().expect("right text");
    assert!(raw.contains("M\u{fc}ller GmbH"), "{raw}");

    app.begin_compare_with_git_bytes(bytes, "json", "HEAD".into());
    land(&mut app);
    let raw = app.tabs[app.active_tab].compare_right_raw.as_deref();
    assert!(raw.expect("right text").contains("M\u{fc}ller GmbH"));
}
