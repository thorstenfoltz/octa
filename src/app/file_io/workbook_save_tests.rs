use crate::OctaApp;
use octa::data::CellValue;
use octa::formats::FormatReader;
use octa::formats::excel_reader::ExcelReader;
use rust_xlsxwriter::Workbook;
use std::path::{Path, PathBuf};

fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

/// `Data` (a, b; three rows) and `Other`.
fn book(dir: &Path, ext: &str) -> PathBuf {
    let path = dir.join(format!("book.{ext}"));
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Data").unwrap();
    ws.write_string(0, 0, "a").unwrap();
    ws.write_string(0, 1, "b").unwrap();
    for r in 1..=3u32 {
        ws.write_number(r, 0, f64::from(r)).unwrap();
        ws.write_number(r, 1, f64::from(r * 10)).unwrap();
    }
    wb.add_worksheet().set_name("Other").unwrap();
    wb.save(&path).unwrap();
    path
}

/// Run the save jobs, as the frame loop does, until tab 0's save landed.
fn land(app: &mut OctaApp) {
    let ctx = eframe::egui::Context::default();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.tabs[0].saving.is_some() {
        assert!(std::time::Instant::now() < until, "the save never landed");
        app.drive_save_jobs(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Open sheet `Data` in tab 0 the way the GUI's load does.
fn open(app: &mut OctaApp, path: &Path) {
    let mut t = ExcelReader.read_table(path, "Data").unwrap();
    t.source_path = Some(path.to_string_lossy().into_owned());
    t.snapshot_sheet_origin();
    app.tabs[0].table = t;
    app.tabs[0].file_stamp = super::super::file_stamp(path);
}

#[test]
fn ctrl_s_writes_the_cell_and_keeps_the_other_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.set(0, 1, CellValue::Int(99));
    app.save_tab(0);
    // Written on a worker: the window goes on, the tab waits read-only.
    assert!(app.tabs[0].saving.is_some(), "the save is on a worker");
    assert!(app.tab_is_readonly(0));
    land(&mut app);
    assert!(app.pending_workbook_prompt.is_none());
    assert!(!app.tabs[0].table.is_modified(), "{:?}", app.status_message);
    assert!(!app.tab_is_readonly(0));
    assert_eq!(
        ExcelReader.table_names(&path).unwrap().unwrap(),
        ["Data", "Other"]
    );
    let back = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(back.rows[0][1], CellValue::Int(99));
}

#[test]
fn a_deleted_row_asks_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let before = std::fs::read(&path).unwrap();
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.delete_row(1);
    app.save_tab(0);
    let prompt = app.pending_workbook_prompt.as_ref().expect("asks");
    assert_eq!(prompt.reasons.len(), 1);
    assert!(prompt.can_replace);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn auto_save_skips_a_shape_change_and_leaves_the_tab_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0]
        .table
        .insert_column(1, "c".into(), "Utf8".into());
    app.saving_automatically = true;
    app.save_tab(0);
    app.saving_automatically = false;
    assert!(
        app.pending_workbook_prompt.is_none(),
        "auto-save never asks"
    );
    assert!(app.tabs[0].table.is_modified());
    let said = app
        .status_message
        .as_ref()
        .map(|(m, _)| m.clone())
        .unwrap_or_default();
    assert!(said.contains("book.xlsx"), "{said}");
}

#[test]
fn an_xlsm_is_saved_in_place_not_rerouted() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsm");
    let mut app = app();
    open(&mut app, &path);
    assert_eq!(app.xlsx_reroute(0), None);
    app.tabs[0].table.set(2, 0, CellValue::Int(-3));
    app.save_tab(0);
    land(&mut app);
    assert!(!app.tabs[0].table.is_modified());
    assert!(path.exists() && !path.with_extension("xlsx").exists());
}

#[test]
fn a_shape_change_in_an_xlsm_cannot_replace_the_workbook() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsm");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.delete_row(0);
    app.save_tab(0);
    assert!(!app.pending_workbook_prompt.as_ref().unwrap().can_replace);
}

#[test]
fn marks_do_not_raise_the_formatting_question_on_a_save_into_the_workbook() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.set(0, 0, CellValue::Int(5));
    app.tabs[0]
        .table
        .marks
        .insert(octa::data::MarkKey::Cell(0, 0), octa::data::MarkColor::Red);
    assert!(!app.save_would_ask_about_style(0, &path));
}

#[test]
fn a_rounding_format_neither_asks_nor_stops_auto_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.set(0, 1, CellValue::Float(1.239));
    let two_places = octa::data::num_format::NumberFormat {
        decimals: Some(2),
        ..Default::default()
    };
    assert!(two_places.rounds_values());
    app.tabs[0].column_number_formats.insert(1, two_places);
    assert!(app.tab_is_auto_saveable(0));
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_round_save.is_none());
    let back = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(back.rows[0][1], CellValue::Float(1.239));
}

#[test]
fn a_whole_write_elsewhere_gives_the_tab_a_fresh_origin() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.delete_row(0);
    let other = dir.path().join("copy.xlsx");
    app.do_save_tab(0, other.clone(), crate::app::state::SaveMode::Rebase);
    let o = app.tabs[0]
        .table
        .sheet_origin
        .as_ref()
        .expect("fresh origin");
    assert_eq!(o.sheet, "Sheet1");
    assert_eq!(
        ExcelReader.table_names(&other).unwrap().unwrap(),
        ["Sheet1"]
    );
}

#[test]
fn replace_writes_one_sheet_and_cancel_writes_nothing() {
    use crate::app::dialogs::workbook_save::{WorkbookChoice, resolve_workbook_prompt};
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let before = std::fs::read(&path).unwrap();
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].sheet_name = Some("Data".into());
    app.tabs[0].table.delete_row(0);

    app.save_tab(0);
    resolve_workbook_prompt(&mut app, WorkbookChoice::Cancel);
    assert!(app.pending_workbook_prompt.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(app.tabs[0].table.is_modified());

    app.save_tab(0);
    resolve_workbook_prompt(&mut app, WorkbookChoice::Replace);
    assert_eq!(ExcelReader.table_names(&path).unwrap().unwrap(), ["Sheet1"]);
    assert!(!app.tabs[0].table.is_modified());
    // A Refresh would look for the sheet the tab was named after.
    assert_eq!(app.tabs[0].sheet_name, None);

    // The next save goes into the new file's sheet again, unasked.
    app.tabs[0].table.set(0, 0, CellValue::Int(7));
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_workbook_prompt.is_none());
    assert!(!app.tabs[0].table.is_modified());
}

/// What only the writer finds (here a sheet gone from the file) asks as a
/// refusal found before the write does; auto-save only says so. The file
/// and the tab stay as they were.
#[test]
fn a_refusal_found_while_writing_asks_and_auto_save_only_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let before = std::fs::read(&path).unwrap();
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.set(0, 1, CellValue::Int(99));
    let mut patch = octa::data::sheet_origin::plan(&app.tabs[0].table)
        .expect("a sheet tab")
        .expect("cells only");
    patch.sheet = "Gone".into();

    app.save_into_workbook(0, &path, patch.clone(), false);
    land(&mut app);
    let prompt = app.pending_workbook_prompt.take().expect("asks");
    assert!(prompt.reasons[0].contains("Gone"), "{:?}", prompt.reasons);
    assert!(prompt.can_replace);
    assert!(app.tabs[0].table.is_modified());
    assert_eq!(std::fs::read(&path).unwrap(), before);

    app.saving_automatically = true;
    app.save_into_workbook(0, &path, patch, false);
    app.saving_automatically = false;
    land(&mut app);
    assert!(
        app.pending_workbook_prompt.is_none(),
        "auto-save never asks"
    );
    let said = app
        .status_message
        .as_ref()
        .map(|(m, _)| m.clone())
        .unwrap_or_default();
    assert!(said.contains("book.xlsx"), "{said}");
    assert!(app.tabs[0].table.is_modified());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// Replace chosen, then Cancel on a question that follows: the next save must
/// ask again, never overwrite the workbook because of the earlier answer.
#[test]
fn a_replace_that_was_not_carried_out_is_asked_about_again() {
    use crate::app::dialogs::workbook_save::{WorkbookChoice, resolve_workbook_prompt};
    let dir = tempfile::tempdir().unwrap();
    let path = book(dir.path(), "xlsx");
    let mut app = app();
    open(&mut app, &path);
    app.tabs[0].table.delete_row(0);
    app.save_tab(0);

    // The file changes while the question is up, so Replace asks about that.
    let file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .unwrap();
    drop(file);
    let before = std::fs::read(&path).unwrap();
    resolve_workbook_prompt(&mut app, WorkbookChoice::Replace);
    assert_eq!(app.pending_overwrite_confirm.take(), Some(0));
    app.tabs[0].file_stamp = super::super::file_stamp(&path);

    app.saving_automatically = true;
    app.save_tab(0);
    app.saving_automatically = false;
    assert_eq!(std::fs::read(&path).unwrap(), before, "auto-save");
    app.save_tab(0);
    assert!(app.pending_workbook_prompt.is_some());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// A two-sheet `.ods` written by hand (Octa's writer writes one sheet).
fn two_sheet_ods(dir: &Path) -> PathBuf {
    use std::io::Write;
    let path = dir.join("two.ods");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let stored: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let sheet = |name: &str| {
        let row = |text: &str| {
            format!(
                r#"<table:table-row><table:table-cell office:value-type="string"><text:p>{text}</text:p></table:table-cell></table:table-row>"#
            )
        };
        format!(
            r#"<table:table table:name="{name}">{}{}</table:table>"#,
            row("a"),
            row("one")
        )
    };
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><office:body><office:spreadsheet>{}{}</office:spreadsheet></office:body></office:document-content>"#,
        sheet("One"),
        sheet("Two")
    );
    let manifest = r#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#;
    for (name, body) in [
        ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
        ("META-INF/manifest.xml", manifest),
        ("content.xml", content.as_str()),
    ] {
        z.start_file(name, stored).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap();
    path
}

#[test]
fn an_ods_with_two_sheets_asks_before_writing_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = two_sheet_ods(dir.path());
    let before = std::fs::read(&path).unwrap();
    let mut app = app();
    let mut t = octa::formats::FormatRegistry::new()
        .reader_for_path(&path)
        .unwrap()
        .read_file(&path)
        .unwrap();
    t.source_path = Some(path.to_string_lossy().into_owned());
    app.tabs[0].table = t;
    app.tabs[0].file_stamp = super::super::file_stamp(&path);
    app.tabs[0].table.set(0, 0, CellValue::String("z".into()));
    app.save_tab(0);
    let prompt = app.pending_workbook_prompt.as_ref().expect("asks");
    assert!(prompt.can_replace);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
