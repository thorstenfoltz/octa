use super::*;
use crate::data::ColumnInfo;
use crate::formats::FormatReader;
use crate::formats::parquet_reader::{
    ParquetReader, build_arrow_array, data_type_from_string, emptied_cells,
};
use arrow::array::Array;

fn one(data_type: &str, cells: Vec<CellValue>) -> DataTable {
    DataTable {
        columns: vec![ColumnInfo {
            name: "price".into(),
            data_type: data_type.into(),
        }],
        rows: cells.into_iter().map(|c| vec![c]).collect(),
        ..DataTable::empty()
    }
}

fn text(s: &str) -> CellValue {
    CellValue::String(s.into())
}

/// The look at each cell only saves work: whatever it lets pass, the writer
/// has to keep.
#[test]
fn the_quick_look_misses_nothing() {
    let cells = [
        CellValue::Bool(true),
        CellValue::Int(5),
        CellValue::Int(-5),
        CellValue::Int(300),
        CellValue::Int(i64::MAX),
        CellValue::Float(2.5),
        CellValue::Float(4.0),
        CellValue::Float(1e300),
        CellValue::Float(f64::NAN),
        text("abc"),
        text("7"),
        text(""),
        CellValue::Date("2024-03-31".into()),
        CellValue::DateTime("2024-03-31 02:30:00".into()),
        CellValue::DateTime("2024-03-31T02:30:00+02:00".into()),
        CellValue::DateTime("9999-12-31 00:00:00".into()),
        CellValue::Time(1_000_000_000),
        CellValue::Duration(1_000_000_000),
        CellValue::Binary(vec![1, 2]),
        CellValue::Nested("[1]".into()),
    ];
    let types = [
        "Boolean",
        "Int8",
        "Int16",
        "Int32",
        "Int64",
        "UInt8",
        "UInt16",
        "UInt32",
        "UInt64",
        "Float32",
        "Float64",
        "Date32",
        "Timestamp(Microsecond, None)",
        "Timestamp(Microsecond, Some(\"UTC\"))",
        "Timestamp(Microsecond, Some(\"+02:00\"))",
        "Timestamp(Microsecond, Some(\"Europe/Berlin\"))",
        "Timestamp(Nanosecond, None)",
        "Timestamp(ns, \"UTC\")",
        "Time64(Microsecond)",
        "Duration(Microsecond)",
        "Utf8",
        "Binary",
    ];
    let mut found = 0;
    for data_type in types {
        for cell in &cells {
            let table = one(data_type, vec![cell.clone()]);
            let array = build_arrow_array(&data_type_from_string(data_type), &table, 0, 1);
            let exact = of(&table, 0, |row| array.is_null(row));
            let quick = emptied_cells(&table).pop();
            assert_eq!(quick, exact, "{cell:?} in {data_type}");
            found += usize::from(exact.is_some());
        }
    }
    assert!(found > 50, "only {found} misfits, the list checks nothing");
}

#[test]
fn a_column_says_how_many_and_shows_the_first() {
    let long = "x".repeat(200);
    let table = one(
        "Int64",
        vec![
            CellValue::Int(1),
            text(&long),
            CellValue::Null,
            text("  "),
            CellValue::Float(2.5),
        ],
    );
    let lost = emptied_cells(&table);
    assert_eq!(lost.len(), 1);
    assert_eq!((lost[0].column.as_str(), lost[0].count), ("price", 2));
    assert_eq!(lost[0].first, format!("{}...", "x".repeat(40)));
}

/// A value typed over a good one counts, and a bad one typed over does not.
#[test]
fn pending_edits_count() {
    let mut table = one("Int64", vec![CellValue::Int(1), text("abc")]);
    table.set(1, 0, CellValue::Int(2));
    assert_eq!(emptied_cells(&table), []);
    table.set(0, 0, text("n/a"));
    assert_eq!(emptied_cells(&table)[0].first, "n/a");
}

#[test]
fn a_float_is_whole_or_has_no_place() {
    assert_eq!(whole(4.0), Some(4));
    assert_eq!(whole(-0.0), Some(0));
    assert_eq!(whole(i64::MIN as f64), Some(i64::MIN));
    for f in [2.5, 1e300, i64::MAX as f64, f64::NAN, f64::INFINITY] {
        assert_eq!(whole(f), None, "{f}");
    }
}

/// What a write remembers belongs to the file it made. A refused write leaves
/// the old file alone, so there is nothing to tell.
#[test]
fn a_note_names_its_file_and_a_failed_write_leaves_none() {
    take();
    let dir = tempfile::tempdir().unwrap();
    let bad = one("Int64", vec![text("abc"), CellValue::Int(1)]);
    for name in ["a.parquet", "b.parquet"] {
        ParquetReader
            .write_file(&dir.path().join(name), &bad)
            .unwrap();
    }
    let files: Vec<String> = take().into_iter().map(|e| e.file).collect();
    assert_eq!(files, ["a.parquet", "b.parquet"]);
    assert_eq!(take(), [], "taken once");

    let failed: anyhow::Result<()> =
        crate::formats::write_atomically(&dir.path().join("c.parquet"), |_| {
            note(emptied_cells(&bad).remove(0));
            anyhow::bail!("disk full")
        });
    assert!(failed.is_err() && take().is_empty());
}

/// A big file is written in slices, each its own table.
#[test]
fn slices_of_one_file_add_up() {
    take();
    let bad = emptied_cells(&one("Int64", vec![text("abc"), text("def")])).remove(0);
    note(bad.clone());
    note(bad);
    written(Some("a.parquet"));
    let lost = take();
    assert_eq!((lost.len(), lost[0].count), (1, 4));
    assert_eq!(
        lost[0].to_string(),
        "a.parquet: 4 value(s) in column price do not fit its type Int64 and are empty in the \
         file, the first is abc"
    );
}
