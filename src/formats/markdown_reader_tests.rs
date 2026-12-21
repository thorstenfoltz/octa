use super::*;

fn table(names: &[&str], rows: &[&[&str]]) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = names
        .iter()
        .map(|n| ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    t.rows = rows
        .iter()
        .map(|r| r.iter().map(|v| CellValue::String((*v).into())).collect())
        .collect();
    t
}

/// A table of several columns used to lose every column but the first
/// while the convert said "2 columns".
#[test]
fn a_table_of_several_columns_saves_as_a_markdown_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.md");
    let t = table(&["name", "city"], &[&["Anna", "Köln"], &["a|b", "x\ny"]]);
    MarkdownReader.write_file(&path, &t).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "| name | city |\n| --- | --- |\n| Anna | Köln |\n| a\\|b | x<br>y |\n"
    );
}

/// A Markdown document opens as one column of lines and saves back as them.
#[test]
fn a_document_saves_back_line_for_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.md");
    let text = "# Title\n\n| not | a table here |\nlast line";
    std::fs::write(&path, text).unwrap();
    let t = MarkdownReader.read_file(&path).unwrap();
    let out = dir.path().join("out.md");
    MarkdownReader.write_file(&out, &t).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
}

/// A one-column table from a data file was written as bare lines, so its
/// column name was lost and a converted list read back as a document.
#[test]
fn a_one_column_data_table_keeps_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.md");
    let t = table(&["id"], &[&["1"], &["2"]]);
    MarkdownReader.write_file(&path, &t).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "| id |\n| --- |\n| 1 |\n| 2 |\n"
    );
}
