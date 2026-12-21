use super::*;

#[test]
fn pivot_with_group() {
    let sql = pivot_sql(
        "month",
        PivotAgg::Sum,
        "revenue",
        &["region".to_string(), "team".to_string()],
        &[],
    );
    assert_eq!(
        sql,
        r#"PIVOT data ON "month" USING sum("revenue") GROUP BY "region", "team" ORDER BY ALL"#
    );
}

#[test]
fn pivot_no_group() {
    let sql = pivot_sql("m", PivotAgg::Count, "v", &[], &[]);
    assert_eq!(sql, r#"PIVOT data ON "m" USING count("v") ORDER BY ALL"#);
}

#[test]
fn unpivot_needs_two() {
    assert!(unpivot_sql(&["a".to_string()], "name", "value").is_none());
    let sql = unpivot_sql(&["q1".to_string(), "q2".to_string()], "quarter", "amount").unwrap();
    assert_eq!(
        sql,
        r#"UNPIVOT data ON "q1", "q2" INTO NAME "quarter" VALUE "amount""#
    );
}

#[test]
fn agg_parse() {
    assert_eq!(PivotAgg::parse("SUM"), Some(PivotAgg::Sum));
    assert_eq!(PivotAgg::parse("mean"), Some(PivotAgg::Avg));
    assert_eq!(PivotAgg::parse("nope"), None);
}

#[test]
fn idents_quoted() {
    assert_eq!(quote_ident(r#"a"b"#), r#""a""b""#);
}

#[test]
fn explain_mentions_columns() {
    // Locale-independent parts: the chosen column names appear in the text.
    let s = explain_pivot("month", PivotAgg::Sum, "revenue", &["region".to_string()]);
    assert!(s.contains("month"), "{s}");
    assert!(s.contains("revenue"), "{s}");
    assert!(s.contains("region"), "{s}");

    let u = explain_unpivot(&["q1".to_string(), "q2".to_string()], "quarter", "amount");
    assert!(u.contains("q1") && u.contains("q2"), "{u}");
    assert!(u.contains("quarter") && u.contains("amount"), "{u}");
}

/// DuckDB has no `sum` over INTERVAL; a Duration column still sums, to a
/// Duration. A clock time offers only what makes sense for one.
#[test]
fn a_duration_column_sums_to_a_duration() {
    use crate::data::{CellValue, ColumnInfo, DataTable};
    let h = 3_600_000_000_000i64;
    let t = DataTable {
        columns: vec![
            ColumnInfo {
                name: "who".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "worked".into(),
                data_type: "Duration(µs)".into(),
            },
        ],
        rows: vec![
            vec![CellValue::String("ana".into()), CellValue::Duration(8 * h)],
            vec![
                CellValue::String("ana".into()),
                CellValue::Duration(7 * h + h / 2),
            ],
            vec![CellValue::String("ben".into()), CellValue::Duration(h)],
        ],
        ..DataTable::empty()
    };
    let sql = pivot_sql("who", PivotAgg::Sum, "worked", &[], &t.columns);
    let out = crate::sql::run_query(&t, &sql)
        .expect("DuckDB runs the pivot")
        .table;
    let ana = out.columns.iter().position(|c| c.name == "ana").unwrap();
    assert_eq!(out.get(0, ana), Some(&CellValue::Duration(15 * h + h / 2)));
    assert_eq!(
        PivotAgg::for_type("Time64(µs)"),
        &[PivotAgg::Count, PivotAgg::Min, PivotAgg::Max]
    );
    assert_eq!(PivotAgg::for_type("Duration(µs)"), PivotAgg::ALL);
}

#[test]
fn pivot_rows_come_back_sorted_every_time() {
    use crate::data::{CellValue, ColumnInfo, DataTable};
    let text = |s: &str| CellValue::String(s.into());
    let names = ["region", "month", "amount"];
    let t = DataTable {
        columns: names
            .iter()
            .map(|n| ColumnInfo {
                name: (*n).into(),
                data_type: if *n == "amount" { "Int64" } else { "Utf8" }.into(),
            })
            .collect(),
        rows: ["west", "north", "south", "east", "north", "west", "centre"]
            .iter()
            .zip(["jan", "feb", "jan", "feb", "jan", "jan", "feb"])
            .map(|(r, m)| vec![text(r), text(m), CellValue::Int(1)])
            .collect(),
        ..DataTable::empty()
    };
    let regions = |group: &[String]| {
        let sql = pivot_sql("month", PivotAgg::Sum, "amount", group, &t.columns);
        let out = crate::sql::run_query(&t, &sql).unwrap().table;
        (0..out.rows.len())
            .map(|r| out.get(r, 0).unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let sorted = ["centre", "east", "north", "south", "west"];
    for _ in 0..5 {
        assert_eq!(regions(&[]), sorted, "rows grouped by DuckDB's guess");
        assert_eq!(regions(&["region".into()]), sorted, "rows grouped as asked");
    }
}
