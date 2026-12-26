use octa::data::{CellValue, SearchMode, ViewMode};
use octa::formats::FormatRegistry;
use octa::formats::write_options::WriteOptions;

use crate::app::state::TabState;

/// A tab holding `text` read from a file called `name`, as a load leaves it.
fn tab_of(dir: &tempfile::TempDir, name: &str, text: &str, view: ViewMode) -> TabState {
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    let registry = FormatRegistry::new();
    let mut tab = TabState::new(SearchMode::Plain);
    tab.table = registry
        .reader_for_path(&path)
        .unwrap()
        .read_file(&path)
        .unwrap();
    tab.raw_content = Some(text.to_string());
    tab.raw_content_original = tab.raw_content.clone();
    tab.json_value = serde_json::from_str(text).ok();
    tab.view_mode = view;
    tab.synced_view = (view, tab.compare_mode);
    tab
}

fn switch(tab: &mut TabState, view: ViewMode) {
    tab.view_mode = view;
    tab.sync_views(&FormatRegistry::new(), &WriteOptions::default());
}

fn edit_text(tab: &mut TabState, text: &str) {
    tab.raw_content = Some(text.to_string());
    tab.raw_content_modified = true;
}

#[test]
fn a_table_edit_shows_in_the_raw_text_without_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.csv", "name,n\nann,1\nbob,2\n", ViewMode::Table);
    tab.table.set(1, 0, CellValue::String("eve".into()));

    switch(&mut tab, ViewMode::Raw);

    let raw = tab.raw_content.as_deref().unwrap();
    assert!(raw.contains("eve") && !raw.contains("bob"), "{raw}");
    assert!(
        !tab.raw_content_modified,
        "the table still carries the edit"
    );
    assert!(tab.is_modified());
    assert!(!tab.saves_text());
}

#[test]
fn a_raw_edit_shows_in_the_table_and_saves_as_typed() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.csv", "name,n\nann,1\n", ViewMode::Raw);
    edit_text(&mut tab, "name,n\nann,1\nzoe,3\n");

    switch(&mut tab, ViewMode::Table);

    assert_eq!(tab.view_mode, ViewMode::Table);
    assert_eq!(tab.table.row_count(), 2);
    assert_eq!(tab.table.get(1, 0), Some(&CellValue::String("zoe".into())));
    assert!(tab.filter_dirty);
    assert!(tab.is_modified());
    assert!(
        tab.saves_text(),
        "the text the user typed is what gets saved"
    );
}

#[test]
fn a_table_edit_after_a_raw_edit_wins() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.csv", "name,n\nann,1\n", ViewMode::Raw);
    edit_text(&mut tab, "name,n\nann,1\nzoe,3\n");
    switch(&mut tab, ViewMode::Table);
    tab.table.set(0, 0, CellValue::String("max".into()));
    assert!(!tab.saves_text(), "the table is the newer side");

    switch(&mut tab, ViewMode::Raw);

    let raw = tab.raw_content.as_deref().unwrap();
    assert!(raw.contains("max") && raw.contains("zoe"), "{raw}");
    assert!(!tab.saves_text());
}

#[test]
fn looking_at_the_text_without_editing_it_keeps_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.csv", "name,n\nann,1\n", ViewMode::Raw);
    edit_text(&mut tab, "name,n\nann,1\nzoe,3\n");
    switch(&mut tab, ViewMode::Table);
    // Not an edit: only a read of the same text again would undo it.
    tab.table.columns[0].data_type = "marker".into();

    switch(&mut tab, ViewMode::Raw);
    switch(&mut tab, ViewMode::Table);

    assert_eq!(tab.table.columns[0].data_type, "marker");
}

#[test]
fn text_that_does_not_read_keeps_the_user_in_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.json", r#"[{"a": 1}]"#, ViewMode::Raw);
    edit_text(&mut tab, r#"[{"a": 1"#);

    switch(&mut tab, ViewMode::Table);

    assert_eq!(tab.view_mode, ViewMode::Raw);
    assert!(tab.parse_error_banner.is_some());
    assert_eq!(tab.table.get(0, 0), Some(&CellValue::Int(1)));
}

#[test]
fn a_partly_loaded_table_does_not_pretend_to_be_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.csv", "name\nann\n", ViewMode::Table);
    tab.table.total_rows = Some(1000);
    tab.table.set(0, 0, CellValue::String("eve".into()));

    switch(&mut tab, ViewMode::Raw);

    assert_eq!(tab.view_mode, ViewMode::Table);
    assert!(tab.parse_error_banner.is_some());
    assert_eq!(tab.raw_content.as_deref(), Some("name\nann\n"));
}

#[test]
fn the_json_tree_follows_a_table_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.json", r#"[{"a": 1}]"#, ViewMode::JsonTree);
    switch(&mut tab, ViewMode::Table);
    tab.table.set(0, 0, CellValue::Int(7));

    switch(&mut tab, ViewMode::JsonTree);

    assert_eq!(tab.view_mode, ViewMode::JsonTree);
    assert_eq!(tab.json_value, Some(serde_json::json!([{"a": 7}])));
}

#[test]
fn the_json_tree_follows_a_raw_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.json", r#"{"a": 1}"#, ViewMode::Raw);
    edit_text(&mut tab, r#"{"a": 2}"#);

    switch(&mut tab, ViewMode::JsonTree);

    assert_eq!(tab.json_value, Some(serde_json::json!({"a": 2})));
}

#[test]
fn a_notebook_edit_shows_in_its_json_tree_and_a_tree_edit_in_the_notebook() {
    let dir = tempfile::tempdir().unwrap();
    let nb = r#"{"cells": [{"cell_type": "code", "source": ["print(1)"], "metadata": {}, "outputs": [{"output_type": "stream", "name": "stdout", "text": ["1\n"]}], "execution_count": 1}], "metadata": {}, "nbformat": 4, "nbformat_minor": 5}"#;
    let mut tab = tab_of(&dir, "a.ipynb", nb, ViewMode::Notebook);
    tab.table.set(0, 2, CellValue::String("print(2)".into()));

    switch(&mut tab, ViewMode::JsonTree);

    assert_eq!(tab.view_mode, ViewMode::JsonTree);
    let tree = tab.json_value.as_ref().unwrap();
    assert_eq!(tree["cells"][0]["source"][0], "print(2)");
    assert_eq!(
        tree["cells"][0]["outputs"][0]["text"][0], "1\n",
        "outputs kept"
    );

    let mut edited = tree.clone();
    edited["cells"][0]["source"] = serde_json::json!(["print(3)"]);
    edit_text(&mut tab, &serde_json::to_string_pretty(&edited).unwrap());
    switch(&mut tab, ViewMode::Notebook);

    assert_eq!(tab.view_mode, ViewMode::Notebook);
    assert_eq!(
        tab.table.get(0, 2),
        Some(&CellValue::String("print(3)".into()))
    );
}

/// The notebook's metadata lives only in its text. A cell edit made after a
/// text edit is written into that text, not into the file on disk.
#[test]
fn a_notebook_cell_edit_keeps_metadata_changed_in_the_tree() {
    let dir = tempfile::tempdir().unwrap();
    let nb = r#"{"cells": [{"cell_type": "code", "source": ["print(1)"], "metadata": {}, "outputs": [], "execution_count": null}], "metadata": {}, "nbformat": 4, "nbformat_minor": 5}"#;
    let mut tab = tab_of(&dir, "a.ipynb", nb, ViewMode::JsonTree);
    let mut edited = tab.json_value.clone().unwrap();
    edited["metadata"]["kernelspec"] = serde_json::json!({"name": "python3"});
    edit_text(&mut tab, &serde_json::to_string_pretty(&edited).unwrap());
    switch(&mut tab, ViewMode::Notebook);
    tab.table.set(0, 2, CellValue::String("print(2)".into()));

    switch(&mut tab, ViewMode::JsonTree);

    let tree = tab.json_value.as_ref().unwrap();
    assert_eq!(tree["cells"][0]["source"][0], "print(2)");
    assert_eq!(tree["metadata"]["kernelspec"]["name"], "python3");
}

#[test]
fn a_european_csv_keeps_its_decimal_commas_in_the_raw_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(
        &dir,
        "de.csv",
        "name;amount\nann;1,5\nbob;2,25\ncy;12345678901234567890,12\n",
        ViewMode::Table,
    );
    // What a load leaves on a European CSV: its delimiter, the numbers read
    // as numbers, and the number pass's verdict on the tab.
    tab.csv_delimiter = b';';
    octa::data::num_parse::promote_certain_columns(&mut tab.table);
    assert_eq!(tab.table.get(0, 1), Some(&CellValue::Float(1.5)));
    tab.csv_decimal_comma = true;

    tab.table.set(1, 0, CellValue::String("eve".into()));
    switch(&mut tab, ViewMode::Raw);
    assert_eq!(
        tab.raw_content.as_deref(),
        // A number with more digits than a float holds is kept as its
        // digits, and gets its decimal comma back too.
        Some("name;amount\nann;1,5\neve;2,25\ncy;12345678901234567890,12\n")
    );
}

#[test]
fn a_raw_edit_on_a_second_table_reads_back_that_table() {
    let dir = tempfile::tempdir().unwrap();
    let page = "<table><tr><th>a</th></tr><tr><td>1</td></tr></table>\
                <table><tr><th>b</th></tr><tr><td>2</td></tr></table>";
    let mut tab = tab_of(&dir, "p.html", page, ViewMode::Raw);
    let path = dir.path().join("p.html");
    let reader = FormatRegistry::new();
    let reader = reader.reader_for_path(&path).unwrap();
    let second = reader.list_tables(&path).unwrap().unwrap()[1].name.clone();
    tab.table = reader.read_table(&path, &second).unwrap();
    tab.sheet_name = Some(second);
    edit_text(&mut tab, &page.replace("<td>2</td>", "<td>7</td>"));

    switch(&mut tab, ViewMode::Table);

    assert_eq!(tab.table.columns[0].name, "b");
    assert_eq!(tab.table.get(0, 0).map(|c| c.to_string()), Some("7".into()));
}

/// A tab holding a CSV written in `enc`, as a load leaves it: the table read
/// through the copy, the text decoded in the file's character set.
fn legacy_tab(
    dir: &tempfile::TempDir,
    enc: &'static encoding_rs::Encoding,
    text: &str,
) -> TabState {
    let path = dir.path().join("a.csv");
    let bytes = match enc.name() {
        "UTF-16LE" => [
            &b"\xFF\xFE"[..],
            &text
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        ]
        .concat(),
        _ => enc.encode(text).0.into_owned(),
    };
    std::fs::write(&path, bytes).unwrap();
    let mut tab = TabState::new(SearchMode::Plain);
    tab.table = FormatRegistry::new()
        .reader_for_path(&path)
        .unwrap()
        .read_file(&path)
        .unwrap();
    assert_eq!(tab.table.source_charset, Some(enc.name()));
    tab.raw_content = Some(text.to_string());
    tab.raw_content_original = tab.raw_content.clone();
    tab
}

const LETTERS: &str = "name,n\nMüller,1\nGrüße,2\nCafé,3\nÆrø,4\n";

#[test]
fn a_table_edit_in_a_legacy_or_utf16_file_shows_in_the_raw_text() {
    for enc in [encoding_rs::WINDOWS_1252, encoding_rs::UTF_16LE] {
        let dir = tempfile::tempdir().unwrap();
        let mut tab = legacy_tab(&dir, enc, LETTERS);
        tab.table.set(1, 0, CellValue::String("Jürgen".into()));

        switch(&mut tab, ViewMode::Raw);

        assert_eq!(tab.parse_error_banner, None, "{}", enc.name());
        let raw = tab.raw_content.as_deref().unwrap();
        assert!(
            raw.contains("Jürgen") && raw.contains("Müller"),
            "{}: {raw}",
            enc.name()
        );
    }
}

#[test]
fn a_raw_edit_keeps_the_files_character_set() {
    for enc in [encoding_rs::WINDOWS_1252, encoding_rs::UTF_16LE] {
        let dir = tempfile::tempdir().unwrap();
        let mut tab = legacy_tab(&dir, enc, LETTERS);
        tab.view_mode = ViewMode::Raw;
        tab.synced_view = (ViewMode::Raw, tab.compare_mode);
        edit_text(&mut tab, &LETTERS.replace("Café", "Zoë"));

        switch(&mut tab, ViewMode::Table);

        assert_eq!(
            tab.table.get(2, 0).map(|c| c.to_string()),
            Some("Zoë".into())
        );
        // A save writes in it, so losing it would turn the file into UTF-8.
        assert_eq!(tab.table.source_charset, Some(enc.name()));
    }
}

/// The text view shows what a save writes. While Settings asks, the zone is
/// in it, so nobody takes it for lost before the question came.
#[test]
fn the_raw_text_names_a_time_zone_the_file_cannot_hold() {
    use octa::data::zone_save::ZoneSave;

    for (save, zone_shown) in [(ZoneSave::Ask, true), (ZoneSave::Lose, false)] {
        let dir = tempfile::tempdir().unwrap();
        let text = "t\n2020-07-01 07:35:48 UTC\n";
        let mut tab = tab_of(&dir, "a.csv", text, ViewMode::Table);
        tab.table.columns[0].data_type = octa::data::date_infer::datetime_type(Some("UTC"));
        tab.table
            .set(0, 0, CellValue::DateTime("2020-07-02 08:00:00".into()));
        let mut opts = WriteOptions::default();
        opts.zones.save = save;
        tab.view_mode = ViewMode::Raw;
        tab.sync_views(&FormatRegistry::new(), &opts);
        let raw = tab.raw_content.as_deref().unwrap();
        assert!(raw.contains("2020-07-02 08:00:00"), "{raw}");
        assert_eq!(raw.contains("UTC"), zone_shown, "{save:?}: {raw}");
    }
}

#[test]
fn the_graph_follows_the_table_and_the_text_for_json_and_yaml() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = tab_of(&dir, "a.json", r#"[{"a": 1}]"#, ViewMode::Table);
    assert!(tab.available_view_modes().contains(&ViewMode::Graph));
    tab.table.set(0, 0, CellValue::Int(7));
    switch(&mut tab, ViewMode::Graph);
    assert_eq!(tab.view_mode, ViewMode::Graph);
    assert_eq!(tab.json_value, Some(serde_json::json!([{"a": 7}])));

    // Find & Replace changes the text under the graph.
    edit_text(&mut tab, r#"[{"a": 8}]"#);
    tab.refresh_tree_from_text().unwrap();
    assert_eq!(tab.json_value, Some(serde_json::json!([{"a": 8}])));

    let mut tab = tab_of(&dir, "a.yaml", "a: 1\n", ViewMode::Raw);
    tab.json_value = None;
    tab.yaml_value = Some(serde_json::json!({"a": 1}));
    assert!(tab.available_view_modes().contains(&ViewMode::Graph));
    edit_text(&mut tab, "a: 2\nb:\n  c: 3\n");
    switch(&mut tab, ViewMode::Graph);
    let want = serde_json::json!({"a": 2, "b": {"c": 3}});
    assert_eq!(tab.yaml_value, Some(want));
    assert_eq!(tab.json_value, None, "still a YAML file");

    let tab = tab_of(&dir, "a.csv", "a,b\n1,2\n", ViewMode::Table);
    assert!(!tab.available_view_modes().contains(&ViewMode::Graph));
}

/// A tag the edit left open would drop what follows from the table.
#[test]
fn a_tag_left_open_keeps_the_user_in_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let xml = "<l><i><a>1</a></i><i><a>2</a></i></l>";
    let mut tab = tab_of(&dir, "a.xml", xml, ViewMode::Raw);
    edit_text(&mut tab, "<l><i><a>1</a></i><i><a>3</a></i>");
    switch(&mut tab, ViewMode::Table);
    assert_eq!(tab.view_mode, ViewMode::Raw);
    assert!(tab.parse_error_banner.is_some());

    // A file that came like that is not the edit's fault.
    let mut tab = tab_of(
        &dir,
        "b.xml",
        "<l><i><a>1</a></i><i><a>2</a></i>",
        ViewMode::Raw,
    );
    edit_text(&mut tab, "<l><i><a>1</a></i><i><a>3</a></i>");
    switch(&mut tab, ViewMode::Table);
    assert_eq!(tab.view_mode, ViewMode::Table);
}
