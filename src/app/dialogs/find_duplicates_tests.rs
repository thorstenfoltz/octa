use super::*;
use octa::data::{CellValue, ColumnInfo};

/// `name` = apple pear plum, `qty` = 1 2 3, from `fruit.csv`.
fn fruit() -> DataTable {
    let text = |s: &str| CellValue::String(s.into());
    DataTable {
        columns: [("name", "Utf8"), ("qty", "Int64")]
            .map(|(name, data_type)| ColumnInfo {
                name: name.into(),
                data_type: data_type.into(),
            })
            .to_vec(),
        rows: vec![
            vec![text("apple"), CellValue::Int(1)],
            vec![text("pear"), CellValue::Int(2)],
            vec![text("plum"), CellValue::Int(3)],
        ],
        source_path: Some("fruit.csv".into()),
        ..DataTable::empty()
    }
}

/// The duplicates are found in the values on screen, edits included, so the
/// tab listing them must show those values too, not the ones loaded.
#[test]
fn the_duplicates_tab_shows_the_edited_values_it_matched() {
    let mut table = fruit();
    table.set(2, 0, CellValue::String("apple".into()));
    table.set(2, 1, CellValue::Int(30));
    let rows = find_duplicate_rows(&table, &[0]);
    assert_eq!(rows, [0, 2]);

    let tab = build_duplicates_table(&table, &rows, "name");
    assert_eq!(tab.row_count(), 2);
    assert_eq!(tab.get(1, 0), Some(&CellValue::String("apple".into())));
    assert_eq!(tab.get(1, 1), Some(&CellValue::Int(30)));
    // A tab of its own: no file behind it, nothing to save yet.
    assert_eq!(tab.source_path, None);
    assert!(!tab.is_modified());
    // The source keeps its edits pending.
    assert_eq!(table.rows[2][0], CellValue::String("plum".into()));
    assert_eq!(table.edits.len(), 2);
}
