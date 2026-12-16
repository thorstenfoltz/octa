use super::*;
use crate::data::ColumnInfo;

fn written(table: &DataTable) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.txt");
    TextReader.write_file(&path, table).unwrap();
    std::fs::read_to_string(&path).unwrap()
}

fn table(names: &[&str], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: names
            .iter()
            .map(|n| ColumnInfo {
                name: n.to_string(),
                data_type: "Utf8".to_string(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

/// A table of several columns used to lose all but the first.
#[test]
fn every_column_is_written_tab_separated_under_its_names() {
    let t = table(
        &["id", "name"],
        vec![
            vec![CellValue::Int(1), CellValue::String("Tea".into())],
            vec![CellValue::Int(2), CellValue::Null],
        ],
    );
    assert_eq!(written(&t), "id\tname\n1\tTea\n2\t");
}

/// A text file reads in as one column of lines and is written back as them.
#[test]
fn a_single_column_is_the_lines_alone() {
    let t = table(
        &["Line"],
        vec![
            vec![CellValue::String("first".into())],
            vec![CellValue::String("second".into())],
        ],
    );
    assert_eq!(written(&t), "first\nsecond");
}
