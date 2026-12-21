//! Unit tests for [`diff`](diff). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use crate::data::{CellValue, ColumnInfo};

fn table(rows: &[&[&str]]) -> DataTable {
    let mut t = DataTable::empty();
    let ncols = rows.first().map(|r| r.len()).unwrap_or(0);
    t.columns = (0..ncols)
        .map(|i| ColumnInfo {
            name: format!("c{i}"),
            data_type: "Utf8".to_string(),
        })
        .collect();
    t.rows = rows
        .iter()
        .map(|r| r.iter().map(|s| CellValue::String(s.to_string())).collect())
        .collect();
    t
}

#[test]
fn detects_added_removed_shared() {
    let a = table(&[&["1", "x"], &["2", "y"], &["3", "z"]]);
    let b = table(&[&["2", "y"], &["3", "z"], &["4", "w"]]);
    let d = diff_rows(&a, &b);
    assert_eq!(d.only_in_a, vec![0]); // row "1,x"
    assert_eq!(d.only_in_b, vec![2]); // row "4,w"
    assert_eq!(d.shared_keys, 2); // "2,y" and "3,z"
}

#[test]
fn identical_tables_have_no_differences() {
    let a = table(&[&["1"], &["2"]]);
    let b = table(&[&["1"], &["2"]]);
    let d = diff_rows(&a, &b);
    assert!(d.only_in_a.is_empty());
    assert!(d.only_in_b.is_empty());
    assert_eq!(d.shared_keys, 2);
}

#[test]
fn empty_b_makes_every_a_row_unique() {
    let a = table(&[&["1"], &["2"]]);
    let b = table(&[]);
    let d = diff_rows(&a, &b);
    assert_eq!(d.only_in_a, vec![0, 1]);
    assert!(d.only_in_b.is_empty());
    assert_eq!(d.shared_keys, 0);
}

/// Rows are told apart by the moment, not by how a file spells it.
#[test]
fn one_moment_in_two_files_is_one_row() {
    let at = |ty: &str, v: &str| {
        let mut t = table(&[&["x"]]);
        t.columns[0].data_type = ty.into();
        t.rows[0][0] = CellValue::DateTime(v.into());
        t
    };
    let utc = at(
        "Timestamp(Microsecond, Some(\"UTC\"))",
        "2024-07-01 07:00:00",
    );
    let berlin = at(
        "Timestamp(µs, \"Europe/Berlin\")",
        "2024-07-01 09:00:00.000",
    );
    assert_eq!(diff_rows(&utc, &berlin).shared_keys, 1);
    let csv = at("Timestamp(Microsecond, None)", "2024-07-01T09:00:00+02:00");
    assert_eq!(diff_rows(&csv, &berlin).shared_keys, 1);
}

/// Whole rows match by the number, unless one side's column is text.
#[test]
fn a_whole_number_and_its_float_are_one_row() {
    let one = |ty: &str, cell: CellValue| {
        let mut t = table(&[&[""]]);
        t.columns[0].data_type = ty.to_string();
        t.rows = vec![vec![cell]];
        t
    };
    let whole = one("Int64", CellValue::Int(10));
    let float = one("Float64", CellValue::Float(10.0));
    let text = one("Utf8", CellValue::String("10.0".into()));
    assert_eq!(diff_rows(&whole, &float).shared_keys, 1);
    assert_eq!(diff_rows(&float, &text).shared_keys, 1);
    assert_eq!(diff_rows(&whole, &text).shared_keys, 0);
}
