use crate::OctaApp;
use octa::data::{CellValue, ColumnInfo};

fn modified_tab_at(path: &str) -> (OctaApp, usize) {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let i = app.active_tab;
    let table = &mut app.tabs[i].table;
    table.columns = vec![ColumnInfo {
        name: "id".to_string(),
        data_type: "Int64".to_string(),
    }];
    table.rows = vec![vec![CellValue::Int(1)]];
    table.set(0, 0, CellValue::Int(2));
    table.source_path = Some(path.to_string());
    (app, i)
}

#[test]
fn an_xls_tab_is_not_auto_saved_but_a_csv_tab_is() {
    let (app, i) = modified_tab_at("/tmp/octa-no-such/d.csv");
    assert!(app.tab_is_auto_saveable(i));
    let (app, i) = modified_tab_at("/tmp/octa-no-such/d.xls");
    assert!(!app.tab_is_auto_saveable(i));
    let (app, i) = modified_tab_at("/tmp/octa-no-such/d.weird");
    assert!(app.tab_is_auto_saveable(i), "Text fallback still saves");
}

/// A Windows-1252 file given a character that set cannot store would stop
/// at the refusal window: the timer leaves it for the next manual save.
#[test]
fn a_legacy_charset_tab_holding_an_unstorable_character_is_skipped() {
    let (mut app, i) = modified_tab_at("/tmp/octa-no-such/d.csv");
    let tab = &mut app.tabs[i];
    tab.table.format_name = Some("CSV".to_string());
    tab.table.source_charset = Some("windows-1252");
    tab.table.columns[0].data_type = "Utf8".to_string();
    tab.table.set(0, 0, CellValue::String("Köln €".into()));
    assert!(
        app.tab_is_auto_saveable(i),
        "1252 stores ö and the euro sign"
    );
    app.tabs[i]
        .table
        .set(0, 0, CellValue::String("Łódź".into()));
    assert!(!app.tab_is_auto_saveable(i));
    app.tabs[i].table.source_charset = None;
    assert!(app.tab_is_auto_saveable(i), "UTF-8 stores everything");
}

/// Raw XML that declares Latin-1 is written in Latin-1, so a letter that
/// set lacks would stop at the refusal window too.
#[test]
fn raw_markup_holding_a_letter_its_declared_set_lacks_is_skipped() {
    let (mut app, i) = modified_tab_at("/tmp/octa-no-such/d.xml");
    let tab = &mut app.tabs[i];
    tab.table.format_name = Some("XML".to_string());
    tab.view_mode = octa::data::ViewMode::Raw;
    tab.raw_content_modified = true;
    tab.raw_content =
        Some("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><a>K\u{f6}ln</a>".into());
    assert!(app.tab_is_auto_saveable(i), "Latin-1 stores the o umlaut");
    app.tabs[i].raw_content =
        Some("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><a>\u{141}\u{f3}d\u{17a}</a>".into());
    assert!(!app.tab_is_auto_saveable(i));
    app.tabs[i].raw_content = Some("<a>\u{141}\u{f3}d\u{17a}</a>".into());
    assert!(app.tab_is_auto_saveable(i), "undeclared markup is UTF-8");
}

/// A folder that is gone or a full disk: the pass counted the tab as saved and
/// wrote "auto-saved" over the reason it was not.
#[test]
fn a_failed_auto_save_says_so() {
    let (mut app, i) = modified_tab_at("/tmp/octa-no-such/d.csv");
    app.run_auto_save_pass();
    assert!(app.tabs[i].is_modified());
    let said = app.status_message.as_ref().map(|(m, _)| m.clone());
    let done = octa::i18n::t("auto_save.done").replace("{n}", "1");
    assert!(said.as_ref().is_some_and(|m| *m != done), "{said:?}");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.csv");
    std::fs::write(&path, "id\n1\n").unwrap();
    let (mut app, i) = modified_tab_at(&path.to_string_lossy());
    app.run_auto_save_pass();
    assert!(!app.tabs[i].is_modified());
    assert_eq!(app.status_message.map(|(m, _)| m), Some(done));
}
