use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

fn sample() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "v".into(),
            data_type: "Int64".into(),
        },
    ];
    t.rows = vec![
        vec![CellValue::Int(1), CellValue::Int(10)],
        vec![CellValue::Int(2), CellValue::Int(20)],
        vec![CellValue::Int(3), CellValue::Int(30)],
    ];
    t
}

#[test]
fn add_column_running_total_is_row_aligned() {
    let mut t = sample();
    let ops = vec![EditOp::AddColumn {
        name: "running".into(),
        expression: "SUM(v) OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)"
            .into(),
    }];
    let s = apply_edit_ops(&mut t, &ops).unwrap();
    assert_eq!(s.columns_added, 1);
    let col = t.columns.iter().position(|c| c.name == "running").unwrap();
    let got: Vec<i64> = (0..t.row_count())
        .map(|r| match t.get(r, col).unwrap() {
            CellValue::Int(i) => *i,
            CellValue::Float(f) => *f as i64,
            _ => panic!(),
        })
        .collect();
    assert_eq!(got, vec![10, 30, 60]);
}

#[test]
fn mixed_batch_applies_in_canonical_order() {
    let mut t = sample();
    let ops = vec![
        EditOp::AddColumn {
            name: "double".into(),
            expression: "v * 2".into(),
        },
        EditOp::InsertRows {
            at: None,
            rows: vec![vec![CellValue::Int(4), CellValue::Int(40), CellValue::Null]],
        },
        EditOp::SetCells(vec![(0, EditColRef::Name("v".into()), CellValue::Int(99))]),
        EditOp::DeleteRows(vec![1]),
    ];
    let s = apply_edit_ops(&mut t, &ops).unwrap();
    assert_eq!(
        (
            s.columns_added,
            s.rows_inserted,
            s.cells_set,
            s.rows_deleted
        ),
        (1, 1, 1, 1)
    );
    assert!(t.columns.iter().any(|c| c.name == "double"));
    let v = t.columns.iter().position(|c| c.name == "v").unwrap();
    assert_eq!(t.get(0, v).unwrap(), &CellValue::Int(99));
    assert_eq!(t.row_count(), 3);
}

#[test]
fn drop_columns_applies_last_and_keeps_other_refs_valid() {
    // Add a column AND drop the original "v" by name in one batch: drop runs
    // last, so the add's expression still sees "v".
    let mut t = sample();
    let ops = vec![
        EditOp::AddColumn {
            name: "double".into(),
            expression: "v * 2".into(),
        },
        EditOp::DropColumns(vec![EditColRef::Name("v".into())]),
    ];
    let s = apply_edit_ops(&mut t, &ops).unwrap();
    assert_eq!(s.columns_added, 1);
    assert_eq!(s.columns_dropped, 1);
    assert!(t.columns.iter().all(|c| c.name != "v"));
    let d = t.columns.iter().position(|c| c.name == "double").unwrap();
    assert_eq!(t.get(0, d).unwrap(), &CellValue::Int(20));
}

#[test]
fn drop_multiple_columns_by_index_is_shift_safe() {
    let mut t = sample(); // columns: id, v
    let ops = vec![EditOp::DropColumns(vec![
        EditColRef::Index(0),
        EditColRef::Index(0), // duplicate of resolved 0, deduped
    ])];
    let s = apply_edit_ops(&mut t, &ops).unwrap();
    assert_eq!(s.columns_dropped, 1);
    assert_eq!(t.col_count(), 1);
    assert_eq!(t.columns[0].name, "v");
}

/// An expression is SQL a model wrote: it may use the table and nothing else.
#[test]
fn an_expression_cannot_read_another_file() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other.csv");
    std::fs::write(&other, "a\n1\n").unwrap();
    for expression in [
        format!("(SELECT count(*) FROM read_csv('{}'))", other.display()),
        format!("(SELECT count(*) FROM '{}')", other.display()),
    ] {
        let result = compute_column_values(&sample(), &expression);
        assert!(result.is_err(), "{expression}: {result:?}");
    }
}

/// It sits inside a statement, so it can close that one and start its own.
#[test]
fn an_expression_cannot_write_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("out.csv");
    let expression = format!(
        "1) AS v FROM data; COPY (SELECT 1 AS a) TO '{}'; SELECT 1 AS rn, (1",
        target.display()
    );
    let _ = compute_column_values(&sample(), &expression);
    assert!(!target.exists());
}

#[test]
fn an_expression_can_still_read_its_whole_table() {
    let (values, _) = compute_column_values(&sample(), "(SELECT max(v) FROM data)").unwrap();
    assert_eq!(values, vec![CellValue::Int(30); 3]);
}

#[test]
fn cannot_drop_every_column() {
    let mut t = sample();
    let ops = vec![EditOp::DropColumns(vec![
        EditColRef::Index(0),
        EditColRef::Index(1),
    ])];
    assert!(apply_edit_ops(&mut t, &ops).is_err());
}

/// An added column copied from a postcode column keeps the zeros: the
/// engine hands every result back as text, and `01067` is no number.
#[test]
fn an_added_column_keeps_leading_zeros() {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "zip".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = vec![
        vec![CellValue::String("01067".into())],
        vec![CellValue::String("10115".into())],
    ];
    let (values, ty) = compute_column_values(&t, "zip").unwrap();
    assert_eq!(
        values,
        vec![CellValue::String("01067".into()), CellValue::Int(10115)]
    );
    assert_eq!(ty, "Utf8");
}

fn ids(t: &DataTable) -> Vec<String> {
    (0..t.row_count())
        .map(|r| t.get(r, 0).unwrap().to_string())
        .collect()
}

/// A block of rows goes in as it was given. Each row used to be put in front
/// of the one before it.
#[test]
fn rows_inserted_at_one_place_keep_their_order() {
    let rows = |ids: [i64; 3]| {
        ids.iter()
            .map(|i| vec![CellValue::Int(*i), CellValue::Null])
            .collect::<Vec<_>>()
    };
    for (at, want) in [
        (Some(0), ["10", "11", "12", "1", "2", "3"]),
        (Some(1), ["1", "10", "11", "12", "2", "3"]),
        (Some(99), ["1", "2", "3", "10", "11", "12"]),
        (None, ["1", "2", "3", "10", "11", "12"]),
    ] {
        let mut t = sample();
        let ops = [EditOp::InsertRows {
            at,
            rows: rows([10, 11, 12]),
        }];
        assert_eq!(apply_edit_ops(&mut t, &ops).unwrap().rows_inserted, 3);
        assert_eq!(ids(&t), want, "at {at:?}");
    }
}
