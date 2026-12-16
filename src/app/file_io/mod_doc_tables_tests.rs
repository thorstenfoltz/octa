use super::*;

/// The mail readers' lesson: open the real sample through `load_file`, not
/// only the reader. Three tables, under the default limit of five: one tab
/// each, named after its table.
#[test]
fn a_word_sample_opens_every_table_in_its_own_tab() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/documents/tables.docx");
    let mut app = OctaApp::new(
        vec![],
        ui::settings::AppSettings::default(),
        ui::settings::IconVariant::Rose,
    );
    app.load_file(path);
    let sheets: Vec<Option<String>> = app.tabs.iter().map(|t| t.sheet_name.clone()).collect();
    assert_eq!(
        sheets,
        [
            Some("Table 1: Prices".into()),
            Some("Table 2".into()),
            Some("Totals".into())
        ]
    );
    // Whole numbers are typed, as in a CSV.
    let t2 = &app.tabs[1].table;
    let types: Vec<&str> = t2.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["Utf8", "Int64", "Int64"]);
}

#[test]
fn more_tables_than_the_limit_raise_the_picker() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/documents/tables.docx");
    let settings = ui::settings::AppSettings {
        doc_max_auto_tables: 2,
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, ui::settings::IconVariant::Rose);
    app.load_file(path);
    let picker = app.pending_sheet_picker.as_ref().expect("picker");
    assert_eq!(picker.selected, vec![true, true, false]);
}
