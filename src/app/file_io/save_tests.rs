use super::{delimited_target, is_csv_path, save_target};
use crate::app::state::{CsvChoice, OctaApp, TabState};
use octa::formats::write_options::CsvOptions;
use std::path::Path;

#[test]
fn the_target_extension_decides_how_a_file_is_written() {
    assert_eq!(delimited_target(Path::new("a.CSV")), Some(b','));
    assert_eq!(delimited_target(Path::new("a.tsv")), Some(b'\t'));
    // A `;` CSV saved as Parquet is written as Parquet.
    assert_eq!(delimited_target(Path::new("a.parquet")), None);
    assert!(is_csv_path(Path::new("x.csv")));
    assert!(!is_csv_path(Path::new("x.csv.gz")));
}

#[test]
fn settings_tab_and_save_as_choice_merge_in_one_place() {
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    let settings = CsvOptions::default();
    assert_eq!(tab.delimited_options(&settings, None, b',').1, b',');

    // A European CSV is written back the way it came.
    tab.csv_delimiter = b';';
    tab.csv_decimal_comma = true;
    tab.csv_bom = true;
    let (csv, delimiter) = tab.delimited_options(&settings, None, b',');
    assert_eq!((delimiter, csv.decimal_comma, csv.bom), (b';', true, true));
    // Saved as `.tsv` it is tab separated, whatever it had.
    assert_eq!(tab.delimited_options(&settings, None, b'\t').1, b'\t');

    // The Save As choice wins over both.
    let choice = CsvChoice {
        delimiter: b'|',
        decimal_comma: false,
        charset: "utf-8",
    };
    let (csv, delimiter) = tab.delimited_options(&settings, Some(choice), b',');
    assert_eq!(
        (delimiter, csv.decimal_comma, csv.bom),
        (b'|', false, false)
    );

    // The Settings delimiter applies only while the tab's own is a comma.
    let semicolon = CsvOptions {
        delimiter: b';',
        ..Default::default()
    };
    tab.csv_delimiter = b',';
    assert_eq!(tab.delimited_options(&semicolon, None, b',').1, b';');
}

/// A backup or a kept version of a temp copy would vanish with the tab (and
/// for a protected zip would be plaintext): both are taken of the real file.
#[test]
fn backups_and_versions_are_of_the_real_file_not_a_temp_copy() {
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    let picked = Path::new("/data/picked.csv");
    assert_eq!(save_target(&tab, picked), picked);

    tab.compressed_origin = Some(crate::app::state::CompressedOrigin {
        original: "/data/a.csv.gz".into(),
        codec: octa::formats::compression::Codec::Gzip,
        temp: "/tmp/a.csv".into(),
    });
    assert_eq!(
        save_target(&tab, Path::new("/tmp/a.csv")),
        Path::new("/data/a.csv.gz")
    );
    // A Save As replaces the file it was pointed at.
    assert_eq!(save_target(&tab, picked), picked);

    tab.compressed_origin = None;
    let temp = std::sync::Arc::new(octa::formats::encrypt::ProtectedTempDir::new().unwrap());
    let temp_file = temp.path().join("report.csv");
    tab.protected_origin = Some(crate::app::state::ProtectedOrigin {
        zip: "/data/report.csv.zip".into(),
        entry: "report.csv".into(),
        passphrase: "pw".into(),
        temp_file: temp_file.clone(),
        _temp: temp,
    });
    assert_eq!(
        save_target(&tab, &temp_file),
        Path::new("/data/report.csv.zip")
    );
    assert_eq!(save_target(&tab, picked), picked);
}

#[test]
fn a_plain_save_of_an_xls_tab_is_rerouted_to_an_xlsx_name() {
    let mut app = crate::OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.tabs[0].table.source_path = Some("/tmp/report.xls".into());
    app.tabs[0].table.format_name = Some("Excel".into());
    assert_eq!(app.xlsx_reroute(0).as_deref(), Some("report.xlsx"));
    for ext in ["xlsm", "xlsb", "xlm"] {
        app.tabs[0].table.source_path = Some(format!("/tmp/report.{ext}"));
        assert_eq!(app.xlsx_reroute(0).as_deref(), Some("report.xlsx"), "{ext}");
    }
    app.tabs[0].table.source_path = Some("/tmp/report.xlsx".into());
    assert_eq!(app.xlsx_reroute(0), None);
    // A tab that saves its raw text never goes through the Excel writer.
    app.tabs[0].table.source_path = Some("/tmp/report.xls".into());
    app.tabs[0].raw_content = Some("x".into());
    app.tabs[0].raw_content_modified = true;
    assert!(app.tabs[0].saves_text());
    assert_eq!(app.xlsx_reroute(0), None);
}

#[test]
fn a_plain_save_of_a_1252_csv_keeps_its_charset() {
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table.format_name = Some("CSV".into());
    tab.table.source_charset = Some("windows-1252");
    let settings = CsvOptions::default();
    let (csv, _) = tab.delimited_options(&settings, None, b',');
    assert_eq!(csv.encoding, "windows-1252");
    assert_eq!(tab.charset_choice(&settings), "windows-1252");
    // A UTF-8 CSV stays UTF-8 whatever Settings says.
    tab.table.source_charset = None;
    let latin = CsvOptions {
        encoding: "windows-1252".into(),
        ..Default::default()
    };
    assert_eq!(
        tab.delimited_options(&latin, None, b',').0.encoding,
        "utf-8"
    );
    // A table from another format takes the Settings one.
    tab.table.format_name = Some("Parquet".into());
    assert_eq!(
        tab.delimited_options(&latin, None, b',').0.encoding,
        "windows-1252"
    );
    // The Save As choice wins, its byte order mark folded in.
    let choice = CsvChoice {
        delimiter: b',',
        decimal_comma: false,
        charset: octa::formats::charset::UTF8_BOM,
    };
    let (csv, _) = tab.delimited_options(&latin, Some(choice), b',');
    assert_eq!((csv.encoding.as_str(), csv.bom), ("utf-8", true));
}

/// A save whose text the character set cannot store raises the refusal and
/// writes nothing; saving again with the closest plain letter keeps every
/// answer the first try had (here the Save As character set) and writes.
#[test]
fn a_save_that_does_not_fit_raises_the_refusal_and_writes_nothing() {
    use crate::app::state::{OctaApp, SaveMode};
    use octa::data::{CellValue, ColumnInfo};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.csv");
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.tabs[0].table.columns = vec![ColumnInfo {
        name: "name".into(),
        data_type: "Utf8".into(),
    }];
    app.tabs[0].table.rows = vec![vec![CellValue::String("\u{150}r".into())]];
    app.tabs[0].csv_save_choice = Some(CsvChoice {
        delimiter: b',',
        decimal_comma: false,
        charset: "windows-1252",
    });
    let copy = SaveMode::Copy {
        filtered: false,
        open: false,
    };
    app.do_save_tab_inner(0, path.clone(), copy, None, None, None);
    let r = app.write_refusal.as_ref().expect("refusal raised");
    assert!(matches!(
        r.refusal,
        octa::formats::charset::Refusal::Unstorable(_)
    ));
    assert!(!path.exists());
    let r = app.write_refusal.take().unwrap();
    app.retry_refused_save(r);
    assert!(app.write_refusal.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), b"name\nOr\n");
}

/// A tab's own text saved as a text file goes through the same refusal, and
/// a JSON text is written as typed, whatever Settings says.
#[test]
fn raw_text_is_written_in_its_charset_or_refused() {
    use crate::app::state::SaveFix;
    let latin = CsvOptions {
        encoding: "windows-1252".into(),
        ..Default::default()
    };
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.raw_content = Some("caf\u{e9} \u{150}r".into());
    tab.table.format_name = Some("JSON".into());
    let bytes = super::raw_text_bytes(&tab, &latin, None, SaveFix::default()).unwrap();
    assert_eq!(bytes.unwrap(), "caf\u{e9} \u{150}r".as_bytes());
    tab.table.format_name = Some("Text".into());
    tab.table.source_charset = Some("windows-1252");
    let refused = super::raw_text_bytes(&tab, &latin, None, SaveFix::default()).unwrap();
    assert_eq!(refused.unwrap_err().total, 1);
    let fix = SaveFix {
        replace_unstorable: true,
        ..Default::default()
    };
    let bytes = super::raw_text_bytes(&tab, &latin, None, fix).unwrap();
    assert_eq!(bytes.unwrap(), b"caf\xe9 Or");
}

/// The Raw view keeps a Windows-1252 file's text after a save: it is read
/// back in the file's character set, never as UTF-8 only (which failed and
/// left the view empty).
#[test]
fn raw_text_survives_saving_a_legacy_charset_file() {
    use crate::app::state::{OctaApp, SaveMode};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("latin.csv");
    std::fs::write(&path, b"name\nCaf\xe9 cr\xe8me\nM\xfcller\n").unwrap();
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.load_file(path.clone());
    let i = app.active_tab;
    assert_eq!(app.tabs[i].table.source_charset, Some("windows-1252"));
    app.tabs[i].table.set(
        1,
        0,
        octa::data::CellValue::String("M\u{fc}ller GmbH".into()),
    );
    app.do_save_tab_inner(i, path.clone(), SaveMode::Rebase, None, None, None);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"name\nCaf\xe9 cr\xe8me\nM\xfcller GmbH\n"
    );
    let raw = app.tabs[i].raw_content.as_deref().expect("raw text kept");
    assert!(raw.contains("M\u{fc}ller GmbH"), "{raw}");
}

/// A markup file names its character set inside it, so its text is written
/// in that set: UTF-8 bytes under a Windows-1252 declaration read wrong in
/// every other program.
#[test]
fn raw_markup_is_written_in_the_character_set_it_declares() {
    use crate::app::state::SaveFix;
    let settings = CsvOptions::default();
    let save =
        |tab: &TabState| super::raw_text_bytes(tab, &settings, None, SaveFix::default()).unwrap();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table.format_name = Some("XML".into());
    tab.raw_content =
        Some("<?xml version=\"1.0\" encoding=\"windows-1252\"?>\n<a>M\u{fc}ller</a>\n".into());
    assert_eq!(
        save(&tab).unwrap(),
        b"<?xml version=\"1.0\" encoding=\"windows-1252\"?>\n<a>M\xfcller</a>\n"
    );
    tab.table.format_name = Some("HTML".into());
    tab.raw_content = Some("<html><meta charset=\"iso-8859-1\"><p>M\u{fc}ller</p></html>".into());
    assert_eq!(
        save(&tab).unwrap(),
        b"<html><meta charset=\"iso-8859-1\"><p>M\xfcller</p></html>"
    );
    // A character the declared set cannot store is refused like any other.
    tab.raw_content =
        Some("<html><meta charset=\"iso-8859-1\"><p>\u{141}\u{f3}d\u{17a}</p></html>".into());
    assert!(save(&tab).is_err());
    // UTF-16 as declared, with the byte order mark XML asks for.
    tab.table.format_name = Some("XML".into());
    tab.raw_content = Some("<?xml version=\"1.0\" encoding=\"UTF-16\"?><a>\u{fc}</a>".into());
    assert_eq!(&save(&tab).unwrap()[..4], b"\xff\xfe<\0");
    // UTF-8 or nothing declared: as typed.
    tab.raw_content = Some("<a>M\u{fc}ller</a>".into());
    assert_eq!(save(&tab).unwrap(), "<a>M\u{fc}ller</a>".as_bytes());
}

/// Text went straight over the old file, so a full disk half way left neither.
/// The second name of the old file shows whether it was written into.
#[test]
fn saving_text_never_writes_into_the_file_it_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.md");
    let old = dir.path().join("second-name");
    std::fs::write(&path, "before").unwrap();
    std::fs::hard_link(&path, &old).unwrap();
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let tab = &mut app.tabs[0];
    tab.table.source_path = Some(path.to_string_lossy().into_owned());
    tab.table.format_name = Some("Markdown".into());
    tab.raw_content = Some("after".into());
    tab.raw_content_modified = true;
    app.save_tab(0);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "after");
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "before");
    assert!(!app.tabs[0].raw_content_modified);
}

fn app_with_an_edit(source: Option<&Path>) -> OctaApp {
    use octa::data::{CellValue, ColumnInfo};
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let table = &mut app.tabs[0].table;
    table.columns = vec![ColumnInfo {
        name: "id".into(),
        data_type: "Int64".into(),
    }];
    table.rows = vec![vec![CellValue::Int(1)]];
    table.set(0, 0, CellValue::Int(2));
    table.source_path = source.map(|p| p.to_string_lossy().into_owned());
    app
}

/// The edits are only in the unpacked copy, which goes with the tab, so the
/// tab must ask before it closes.
#[test]
fn a_failed_re_pack_keeps_the_tab_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let temp = dir.path().join("a.csv");
    std::fs::write(&temp, "id\n1\n").unwrap();
    let mut app = app_with_an_edit(Some(&temp));
    app.tabs[0].compressed_origin = Some(crate::app::state::CompressedOrigin {
        original: dir.path().join("gone/a.csv.gz"),
        codec: octa::formats::compression::Codec::Gzip,
        temp: temp.clone(),
    });
    app.save_tab(0);
    assert_eq!(std::fs::read_to_string(&temp).unwrap().trim(), "id\n2");
    assert!(app.tabs[0].is_modified(), "{:?}", app.status_message);
}

/// The tab of a server table moved off its server before the file it was to
/// move to was written.
#[test]
fn a_failed_save_as_keeps_the_link_to_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_an_edit(None);
    app.tabs[0].db_origin = Some(crate::app::state::DbOrigin {
        conn_id: "c".into(),
        catalog: None,
        schema: "main".into(),
        table: "orders".into(),
        identity: None,
    });
    app.tabs[0].table.db_meta = Some(octa::data::DbRowMeta {
        table_name: "orders".into(),
        schema: None,
        row_tags: vec![Some(1)],
        original_columns: vec!["id".into()],
        original: [(1, vec![octa::data::CellValue::Int(1)])].into(),
        is_view: false,
    });
    app.finish_save_as(0, dir.path().join("gone/a.csv"), false, true, None);
    assert!(app.tabs[0].db_origin.is_some());
    assert!(app.tabs[0].table.db_meta.is_some());
    assert!(app.tabs[0].is_modified());
    app.finish_save_as(0, dir.path().join("a.csv"), false, true, None);
    assert!(app.tabs[0].db_origin.is_none() && app.tabs[0].table.db_meta.is_none());
    assert!(!app.tabs[0].is_modified());
}
