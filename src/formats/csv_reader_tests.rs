use super::*;

fn text_table(cols: &[&[&str]]) -> DataTable {
    let rows = cols[0].len();
    DataTable {
        columns: (0..cols.len())
            .map(|c| ColumnInfo {
                name: format!("c{c}"),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows: (0..rows)
            .map(|r| {
                cols.iter()
                    .map(|col| match col[r] {
                        "" => CellValue::Null,
                        v => CellValue::String(v.into()),
                    })
                    .collect()
            })
            .collect(),
        ..DataTable::empty()
    }
}

/// Untyped markup gets the CSV reader's types: whole numbers, decimals and
/// ISO dates. Codes with leading zeros and columns that mix kinds stay text,
/// cell for cell as they were.
#[test]
fn text_columns_are_typed_like_a_csv() {
    let mut t = text_table(&[
        &["1", " 22 ", ""],
        &["2.5", "3", "4"],
        &["2024-01-05", "2024-02-01", ""],
        &["007", "012", "100"],
        &["2024-01-05", "5", "7"],
        &["true", "1", "0"],
        &["a", "1", "2"],
    ]);
    type_text_columns(&mut t);
    let types: Vec<&str> = t.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types[0], "Int64");
    assert_eq!(t.rows[1][0], CellValue::Int(22));
    assert_ne!(types[1], "Utf8");
    assert_eq!(types[2], "Date32");
    assert_eq!(&types[3..], ["Utf8", "Utf8", "Utf8", "Utf8"]);
    assert_eq!(t.rows[0][3], CellValue::String("007".into()));
    assert_eq!(t.rows[0][4], CellValue::String("2024-01-05".into()));
}
