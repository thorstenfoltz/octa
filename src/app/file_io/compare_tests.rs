use crate::app::state::OctaApp;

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
    let tab = &app.tabs[app.active_tab];
    let raw = tab.compare_right_raw.as_deref().expect("right text");
    assert!(raw.contains("M\u{fc}ller GmbH"), "{raw}");
    assert_eq!(tab.compare_mode, octa::data::CompareMode::TextDiff);

    app.begin_compare_with_git_bytes(bytes, "csv", "HEAD".into());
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
    let tab = &app.tabs[app.active_tab];
    assert!(tab.compare_right_table.is_none());
    let raw = tab.compare_right_raw.as_deref().expect("right text");
    assert!(raw.contains("M\u{fc}ller GmbH"), "{raw}");

    app.begin_compare_with_git_bytes(bytes, "json", "HEAD".into());
    let raw = app.tabs[app.active_tab].compare_right_raw.as_deref();
    assert!(raw.expect("right text").contains("M\u{fc}ller GmbH"));
}
