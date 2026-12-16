//! Unit tests for [`fwf_reader`](fwf_reader). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use std::path::Path;

#[test]
fn parses_aligned_columns() {
    let content = "name    age  city\nAlice   30   Berlin\nBob     7    Rome\n";
    let table = read_fwf(content, Path::new("t.fwf")).unwrap();
    assert_eq!(
        table
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["name", "age", "city"]
    );
    assert_eq!(table.row_count(), 2);
    assert_eq!(table.get(0, 0), Some(&CellValue::String("Alice".into())));
    assert_eq!(table.get(0, 2), Some(&CellValue::String("Berlin".into())));
    // Typed like a CSV: whole numbers are numbers.
    assert_eq!(table.columns[1].data_type, "Int64");
    assert_eq!(table.get(1, 1), Some(&CellValue::Int(7)));
}

#[test]
fn blank_header_field_gets_fallback_name() {
    // Second column header is blank but data is present.
    let content = "id        \n1       xx\n2       yy\n";
    let table = read_fwf(content, Path::new("t.fwf")).unwrap();
    assert_eq!(table.columns[0].name, "id");
    assert_eq!(table.columns[1].name, "col_2");
}

#[test]
fn empty_input_is_empty_table() {
    let table = read_fwf("", Path::new("t.fwf")).unwrap();
    assert_eq!(table.row_count(), 0);
}

/// On a short file a space inside a value lines up across every line and
/// reads as a gap: a stretch with no name over it stays with its column.
#[test]
fn a_value_holding_a_space_stays_one_value() {
    let content =
        "id name        when\n 1 Zürich Łódź 2024-01-05 10:00\n 2 Bonn        2024-02-01 08:30\n";
    let table = read_fwf(content, Path::new("t.fwf")).unwrap();
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "name", "when"]);
    assert_eq!(
        table.get(0, 1),
        Some(&CellValue::String("Zürich Łódź".into()))
    );
    assert!(table.get(1, 2).unwrap().to_string().contains("08:30"));
}

/// A name holding a space leaves a stretch with no value under it when no
/// value is as wide: numbers (right) and text (left) both.
#[test]
fn a_name_holding_a_space_stays_one_column() {
    let content = "Item   Unit price Qty Customer name\nTea          19.9   2 Bob\nCoffee        4.5  10 Ann\n";
    let table = read_fwf(content, Path::new("t.fwf")).unwrap();
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Item", "Unit price", "Qty", "Customer name"]);
    assert_eq!(table.get(1, 3), Some(&CellValue::String("Ann".into())));
}
