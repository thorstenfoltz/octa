//! Unit tests for [`mod`](mod). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use crate::data::{CellValue, ColumnInfo};

fn empty_table() -> DataTable {
    DataTable {
        columns: vec![ColumnInfo {
            name: "x".into(),
            data_type: "Int64".into(),
        }],
        rows: vec![],
        ..DataTable::empty()
    }
}

#[test]
fn octopuses_egg_triggers_case_insensitively() {
    let t = empty_table();
    for q in [
        "SELECT * FROM octopuses",
        "select * from octopuses",
        "  SELECT   *   FROM   octopuses  ",
        "SELECT * FROM octopuses;",
    ] {
        let out = run_query(&t, q).expect(q);
        assert_eq!(out.kind, QueryKind::Select);
        assert_eq!(out.table.col_count(), 6);
        assert_eq!(out.table.row_count(), 5);
        assert_eq!(out.table.columns[0].name, "id");
        assert_eq!(out.table.columns[1].name, "name");
    }
}

#[test]
fn octopuses_egg_does_not_swallow_real_queries() {
    let t = empty_table();
    let err = run_query(&t, "SELECT * FROM octopuses WHERE iq > 100").unwrap_err();
    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("octopuses"),
        "expected DuckDB to complain about missing table `octopuses`, got: {msg}"
    );
}

#[test]
fn h2o_egg_triggers_case_insensitively() {
    let t = empty_table();
    for q in [
        "SELECT * FROM h2o",
        "select * from h2o",
        "  SELECT   *   FROM   H2O  ",
        "SELECT * FROM h2o;",
    ] {
        let out = run_query(&t, q).expect(q);
        assert_eq!(out.kind, QueryKind::Select);
        assert_eq!(out.table.col_count(), 7);
        assert_eq!(out.table.row_count(), 10);
        assert_eq!(out.table.columns[0].name, "id");
        assert_eq!(out.table.columns[1].name, "zone");
        assert_eq!(out.table.columns[3].data_type, "Float64");
    }
}

fn named(names: &[&str]) -> Vec<ColumnInfo> {
    names
        .iter()
        .map(|n| ColumnInfo {
            name: n.to_string(),
            data_type: "Utf8".into(),
        })
        .collect()
}

/// DuckDB refused a table holding `Name` and `name` ("Column with name "name"
/// already exists"), so SQL could not be run on it at all.
#[test]
fn a_column_named_like_an_earlier_one_gets_the_next_free_number() {
    // A name the table already has is skipped; capitals beyond A to Z count.
    let cols = named(&["id", "name_2", "Name", "name", "NAME", "\u{c9}", "\u{e9}"]);
    assert_eq!(
        sql_column_names(&cols),
        [
            "id", "name_2", "Name", "name_3", "NAME_4", "\u{c9}", "\u{e9}"
        ]
    );
    let table = DataTable {
        columns: named(&["id", "Name", "name"]),
        rows: vec![vec![
            CellValue::String("1".into()),
            CellValue::String("Ann".into()),
            CellValue::String("ann".into()),
        ]],
        ..DataTable::empty()
    };
    let got = run_query(&table, "SELECT name_2 FROM data").unwrap();
    assert_eq!(got.table.rows[0][0], CellValue::String("ann".into()));
    // A change goes back under the table's own names.
    let got = run_query(&table, "UPDATE data SET name_2 = 'x'").unwrap();
    let names: Vec<&str> = got.table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "Name", "name"]);
    assert_eq!(got.table.rows[0][2], CellValue::String("x".into()));
}
