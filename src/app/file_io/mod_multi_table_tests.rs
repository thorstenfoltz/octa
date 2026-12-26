use super::*;

/// Every table of a page opens in its own tab, named after the file and the
/// table's caption. A reader that leaves `source_path` unset (HTML, PDF) still
/// gives its tabs the file: before, they read "Untitled - Products" and Save
/// and Refresh had no file to go back to.
#[test]
fn each_table_of_a_page_opens_in_a_tab_named_after_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("menu.html");
    std::fs::write(
        &path,
        "<table><caption>Products</caption><tr><th>id</th></tr><tr><td>1</td></tr></table>\
         <table><tr><th>city</th></tr><tr><td>Rome</td></tr></table>",
    )
    .unwrap();
    let mut app = OctaApp::new(
        vec![],
        ui::settings::AppSettings::default(),
        ui::settings::IconVariant::Rose,
    );

    app.load_file(path.clone());

    let titles: Vec<String> = app.tabs.iter().map(|t| t.title_display()).collect();
    assert_eq!(titles, ["menu.html - Products", "menu.html - Table 2"]);
    let file = path.to_string_lossy().to_string();
    assert!(
        app.tabs
            .iter()
            .all(|t| t.table.source_path.as_deref() == Some(file.as_str()))
    );
}

/// An XRechnung XML opens as its two tables in the Table view (plain XML
/// opens in the Raw view), read-only for a plain Save; a ZUGFeRD PDF offers
/// its invoice first in the table picker.
#[test]
fn an_e_invoice_opens_as_its_tables() {
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/documents");
    let dir = tempfile::tempdir().unwrap();
    let xml = dir.path().join("rechnung.xml");
    std::fs::copy(samples.join("xrechnung-ubl.xml"), &xml).unwrap();
    let mut app = OctaApp::new(
        vec![],
        ui::settings::AppSettings::default(),
        ui::settings::IconVariant::Rose,
    );

    app.load_file(xml);

    let titles: Vec<String> = app.tabs.iter().map(|t| t.title_display()).collect();
    assert_eq!(
        titles,
        ["rechnung.xml - Invoice", "rechnung.xml - Invoice lines"]
    );
    assert!(
        app.tabs.iter().all(|t| t.view_mode == ViewMode::Table
            && t.table.format_name.as_deref() == Some("E-invoice"))
    );
    assert_eq!(app.tabs[1].table.row_count(), 3);

    app.load_file(samples.join("zugferd.pdf"));

    let picker = app.pending_table_picker.as_ref().expect("the table picker");
    let names: Vec<&str> = picker.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(&names[..2], ["Invoice", "Invoice lines"]);
}

/// Every sheet tab of an opened workbook has its baseline, or its first Save
/// would ask "Octa did not keep the values as they were read".
#[test]
fn every_sheet_of_an_opened_workbook_has_its_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    for name in ["One", "Two"] {
        let ws = wb.add_worksheet();
        ws.set_name(name).unwrap();
        ws.write_string(0, 0, "a").unwrap();
        ws.write_string(1, 0, " padded ").unwrap();
    }
    wb.save(&path).unwrap();
    let mut app = OctaApp::new(
        vec![],
        ui::settings::AppSettings::default(),
        ui::settings::IconVariant::Rose,
    );

    app.load_file(path);

    assert_eq!(app.tabs.len(), 2);
    for tab in &app.tabs {
        let o = tab.table.sheet_origin.as_ref().expect("a sheet origin");
        assert!(o.has_baseline, "{}", o.sheet);
        assert!(!o.original.is_empty(), "{}", o.sheet);
        let patch = octa::data::sheet_origin::plan(&tab.table)
            .expect("origin")
            .expect("no shape change");
        assert!(patch.cells.is_empty(), "{}", o.sheet);
    }
}

/// A workbook opens the way Excel shows it: the rows and columns Excel hides
/// are hidden in the tab, the banner's note says so, and a sheet Excel hides
/// still opens, its tab knowing it is hidden there.
#[test]
fn excel_hidden_rows_columns_and_sheets_arrive_in_the_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hidden.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Data").unwrap();
    for (c, h) in ["id", "region", "amount"].iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    for r in 1..=3u32 {
        ws.write_number(r, 0, f64::from(r)).unwrap();
        ws.write_string(r, 1, "x").unwrap();
        ws.write_number(r, 2, 1.0).unwrap();
    }
    ws.set_row_hidden(2).unwrap();
    ws.set_column_hidden(1).unwrap();
    let secret = wb.add_worksheet();
    secret.set_name("Secret").unwrap();
    secret.write_string(0, 0, "a").unwrap();
    secret.set_hidden(true);
    wb.save(&path).unwrap();
    let mut app = OctaApp::new(
        vec![],
        ui::settings::AppSettings::default(),
        ui::settings::IconVariant::Rose,
    );

    app.load_file(path);

    assert_eq!(app.tabs.len(), 2);
    let data = &app.tabs[0];
    assert_eq!(data.table.hidden_rows, [1].into());
    assert_eq!(data.hidden_columns, [1].into());
    let note = data.excel_note.as_ref().expect("a note");
    assert_eq!((note.hidden_rows, note.hidden_sheets), (1, 1));
    assert_eq!(
        app.tabs[1].excel_note.as_ref().map(|n| n.sheet_state),
        Some(octa::formats::excel_layout::SheetState::Hidden)
    );
}

fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        ui::settings::AppSettings::default(),
        ui::settings::IconVariant::Rose,
    )
}

/// A database file with a view offers it after its tables. The view opens
/// read-only, since there is nothing to write an edit back to, and becomes an
/// ordinary table once it is saved as a file of its own.
#[test]
fn a_view_of_a_database_file_opens_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let sql = "CREATE TABLE items (id INTEGER, name TEXT, price DOUBLE); \
               INSERT INTO items VALUES (1, 'pen', 2.5), (2, 'desk', 90); \
               CREATE VIEW cheap AS SELECT id, name FROM items WHERE price < 10;";
    let lite = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&lite)
        .unwrap()
        .execute_batch(sql)
        .unwrap();
    let duck = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&duck)
        .unwrap()
        .execute_batch(sql)
        .unwrap();
    for path in [lite, duck] {
        let mut app = app();
        app.load_file(path.clone());
        let picker = app.pending_table_picker.take().expect("the table picker");
        let names: Vec<&str> = picker.tables.iter().map(|t| t.name.as_str()).collect();
        assert_eq!((names, picker.first_view), (vec!["items", "cheap"], 1));

        app.load_tables(path.clone(), vec!["items".into()], None);
        assert!(!app.is_readonly(), "a table stays editable");
        app.load_tables(path, vec!["cheap".into()], None);
        assert_eq!(app.tabs[app.active_tab].table.row_count(), 1);
        assert!(app.is_readonly(), "a view is not");
        let note = app.status_message.as_ref().unwrap().0.clone();
        assert_eq!(note, octa::i18n::t("db.tab_view_note"));

        let csv = dir.path().join("cheap.csv");
        let idx = app.active_tab;
        app.do_save_tab_inner(
            idx,
            csv.clone(),
            crate::app::state::SaveMode::Rebase,
            None,
            None,
            None,
        );
        let saved = std::fs::read_to_string(&csv).unwrap();
        assert_eq!(saved.trim_end(), "id,name\n1,pen");
        assert!(!app.is_readonly(), "its own file now");
        std::fs::remove_file(csv).unwrap();
    }
}

/// The only table of a file was asked for without its schema, and a DuckDB
/// file whose table is not in `main` did not open: "has no columns".
#[test]
fn a_lone_table_or_view_opens_at_once_whatever_its_schema() {
    let dir = tempfile::tempdir().unwrap();
    for (file, sql) in [
        ("table", "CREATE TABLE an.q4 AS SELECT 7 AS id;"),
        ("view", "CREATE VIEW an.q4 AS SELECT 7 AS id;"),
    ] {
        let path = dir.path().join(format!("{file}.duckdb"));
        duckdb::Connection::open(&path)
            .unwrap()
            .execute_batch(&format!("CREATE SCHEMA an; {sql}"))
            .unwrap();
        let mut app = app();
        app.load_file(path);
        assert!(app.pending_table_picker.is_none());
        let table = &app.tabs[app.active_tab].table;
        assert_eq!(table.row_count(), 1, "{file}: {:?}", app.status_message);
        assert_eq!(app.is_readonly(), file == "view");
    }
}
