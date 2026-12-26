use super::*;

fn cols(names: &[(&str, &str)]) -> Vec<ColumnInfo> {
    names
        .iter()
        .map(|(n, t)| ColumnInfo {
            name: n.to_string(),
            data_type: t.to_string(),
        })
        .collect()
}

fn tbl(columns: &[(&str, &str)], rows: Vec<Vec<CellValue>>) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = cols(columns);
    t.rows = rows;
    t
}

#[test]
fn folding_merges_columns_differing_only_in_case() {
    let a = cols(&[("Amount", "Int64")]);
    let b = cols(&[("amount", "Int64")]);

    let strict = plan_union(&[&a, &b], false);
    assert_eq!(
        strict.columns.len(),
        2,
        "without folding they are two columns"
    );

    let folded = plan_union(&[&a, &b], true);
    assert_eq!(folded.columns.len(), 1, "with folding they are one");
    assert_eq!(
        folded.columns[0].name, "Amount",
        "first spelling encountered wins"
    );
}

#[test]
fn folding_still_widens_types() {
    let a = cols(&[("Amount", "Int64")]);
    let b = cols(&[("amount", "Float64")]);
    let folded = plan_union(&[&a, &b], true);
    assert_eq!(folded.columns.len(), 1);
    assert_eq!(folded.columns[0].target_type, "Float64");
}

/// A single file holding both spellings still merges them, rather than
/// producing a plan with a duplicated output column.
#[test]
fn folding_handles_both_spellings_in_one_source() {
    let a = cols(&[("Amount", "Int64"), ("amount", "Float64")]);
    let folded = plan_union(&[&a], true);
    assert_eq!(folded.columns.len(), 1);
    assert_eq!(folded.columns[0].target_type, "Float64");
}

/// The flag travels on the plan, so `union_tables` matches names the same
/// way `plan_union` grouped them. Without that, a folded plan would find no
/// source column for `Amount` in the file spelling it `amount`, and the
/// whole column would come back null.
#[test]
fn folded_plan_still_finds_the_source_column() {
    let a = tbl(&[("Amount", "Int64")], vec![vec![CellValue::Int(1)]]);
    let b = tbl(&[("amount", "Int64")], vec![vec![CellValue::Int(2)]]);
    let plan = plan_union(&[&a.columns, &b.columns], true);
    let out = union_tables(&[&a, &b], &plan).expect("union");

    assert_eq!(out.columns.len(), 1);
    assert_eq!(out.row_count(), 2);
    assert_eq!(out.get(0, 0).map(|c| c.to_string()), Some("1".to_string()));
    assert_eq!(
        out.get(1, 0).map(|c| c.to_string()),
        Some("2".to_string()),
        "the second file spells the column differently, but it is the same column"
    );
}

#[test]
fn plan_widens_and_unions_columns() {
    let a = cols(&[("id", "Int64"), ("region", "Utf8"), ("amt", "Int64")]);
    let b = cols(&[
        ("id", "Int64"),
        ("region", "Utf8"),
        ("amt", "Float64"),
        ("note", "Utf8"),
    ]);
    let plan = plan_union(&[&a, &b], false);
    let names: Vec<_> = plan
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.target_type.as_str(), c.include))
        .collect();
    assert_eq!(
        names,
        vec![
            ("id", "Int64", true),
            ("region", "Utf8", true),
            ("amt", "Float64", true),
            ("note", "Utf8", true),
        ]
    );
}

#[test]
fn plan_disagreement_falls_back_to_utf8() {
    let a = cols(&[("v", "Int64")]);
    let b = cols(&[("v", "Date")]);
    let plan = plan_union(&[&a, &b], false);
    assert_eq!(plan.columns[0].target_type, "Utf8");
}

#[test]
fn union_fills_missing_with_null_and_widens() {
    let a = tbl(
        &[("id", "Int64"), ("amt", "Int64")],
        vec![vec![CellValue::Int(1), CellValue::Int(10)]],
    );
    let b = tbl(
        &[("id", "Int64"), ("amt", "Float64"), ("note", "Utf8")],
        vec![vec![
            CellValue::Int(2),
            CellValue::Float(2.5),
            CellValue::String("hi".into()),
        ]],
    );
    let plan = plan_union(&[&a.columns, &b.columns], false);
    let out = union_tables(&[&a, &b], &plan).unwrap();
    assert_eq!(
        out.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["id", "amt", "note"]
    );
    assert_eq!(out.row_count(), 2);
    assert_eq!(out.get(0, 1), Some(&CellValue::Float(10.0)));
    assert_eq!(out.get(0, 2), Some(&CellValue::Null));
    assert_eq!(out.get(1, 2), Some(&CellValue::String("hi".into())));
}

#[test]
fn union_respects_dropped_columns() {
    let a = tbl(
        &[("id", "Int64"), ("drop_me", "Utf8")],
        vec![vec![CellValue::Int(1), CellValue::String("x".into())]],
    );
    let mut plan = plan_union(&[&a.columns], false);
    plan.columns
        .iter_mut()
        .find(|c| c.name == "drop_me")
        .unwrap()
        .include = false;
    let out = union_tables(&[&a], &plan).unwrap();
    assert_eq!(
        out.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["id"]
    );
}

/// Two units of one time type merge into the finer one, and a `duration`
/// cast reads text cells as durations.
#[test]
fn time_types_merge_and_cast_by_word() {
    let a = tbl(&[("t", "Time64(µs)")], vec![vec![CellValue::Time(1_000)]]);
    let b = tbl(&[("t", "Time64(ns)")], vec![vec![CellValue::Time(1)]]);
    let plan = plan_union(&[&a.columns, &b.columns], false);
    assert_eq!(plan.columns[0].target_type, "Time64(ns)");

    let c = tbl(
        &[("d", "Utf8")],
        vec![vec![CellValue::String("26:00:00".into())]],
    );
    let mut plan = plan_union(&[&c.columns], false);
    plan.columns[0].target_type = "duration".into();
    let out = union_tables(&[&c], &plan).unwrap();
    assert_eq!(out.columns[0].data_type, "Duration(Microsecond)");
    assert_eq!(out.rows[0][0], CellValue::Duration(26 * 3_600_000_000_000));
}

#[test]
fn a_decimal_widens_with_numbers_instead_of_falling_back_to_text() {
    // Text files type `1.5` as an exact decimal, so this is the everyday case.
    assert_eq!(widen("Int64", "Decimal128(2, 1)"), "Decimal128(20, 1)");
    assert_eq!(widen("Decimal128(2, 1)", "Int8"), "Decimal128(4, 1)");
    assert_eq!(
        widen("Decimal128(5, 1)", "Decimal128(4, 3)"),
        "Decimal128(7, 3)"
    );
    assert_eq!(widen("Decimal128(2, 1)", "Float64"), "Float64");
    assert_eq!(widen("Decimal128(2, 1)", "Utf8"), "Utf8");
    // No decimal holds both, and a float would round the digits.
    assert_eq!(widen("Decimal128(38, 30)", "Int64"), "Utf8");
}

#[test]
fn unioning_integers_with_decimals_keeps_numbers() {
    let a = tbl(&[("n", "Int64")], vec![vec![CellValue::Int(2)]]);
    let b = tbl(
        &[("n", "Decimal128(2, 1)")],
        vec![vec![CellValue::Float(2.5)]],
    );
    let plan = plan_union(&[&a.columns, &b.columns], false);
    let out = union_tables(&[&a, &b], &plan).unwrap();
    assert_eq!(out.columns[0].data_type, "Decimal128(20, 1)");
    assert_eq!(out.rows[0][0], CellValue::Float(2.0));
    assert_eq!(out.rows[1][0], CellValue::Float(2.5));
}

#[test]
fn exact_decimal_digits_become_numbers_in_a_float_column() {
    let a = tbl(&[("n", "Float64")], vec![vec![CellValue::Float(0.5)]]);
    let b = tbl(
        &[("n", "Decimal128(3, 2)")],
        vec![vec![CellValue::String("1.25".into())]],
    );
    let plan = plan_union(&[&a.columns, &b.columns], false);
    let out = union_tables(&[&a, &b], &plan).unwrap();
    assert_eq!(out.columns[0].data_type, "Float64");
    assert_eq!(out.rows[1][0], CellValue::Float(1.25));
}

/// Casting text to a date, a true/false or a whole number only changed the
/// column's name for its type, and a typed file then wrote nothing.
#[test]
fn a_cast_converts_the_cells_too() {
    let text = |s: &str| CellValue::String(s.into());
    let t = tbl(
        &[
            ("d", "Utf8"),
            ("at", "Utf8"),
            ("ok", "Utf8"),
            ("n", "Utf8"),
            ("x", "Utf8"),
        ],
        vec![
            vec![
                text("2024-02-29"),
                text("2024-02-29T08:30:00"),
                text("yes"),
                text("9007199254740993"),
                text("12"),
            ],
            vec![
                CellValue::Null,
                CellValue::Null,
                text("0"),
                text(""),
                text("n/a"),
            ],
        ],
    );
    let mut plan = plan_union(&[&t.columns], false);
    for (column, to) in plan
        .columns
        .iter_mut()
        .zip(["Date", "DateTime", "Bool", "Int64", "Int64"])
    {
        column.target_type = to.into();
    }
    let out = union_tables(&[&t], &plan).unwrap();
    let types: Vec<&str> = out.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(
        types,
        [DATE_TYPE, DATETIME_TYPE, "Boolean", "Int64", "Utf8"]
    );
    assert_eq!(
        out.rows[0][..4],
        [
            CellValue::Date("2024-02-29".into()),
            CellValue::DateTime("2024-02-29 08:30:00".into()),
            CellValue::Bool(true),
            CellValue::Int(9_007_199_254_740_993),
        ]
    );
    assert_eq!(out.rows[1][2], CellValue::Bool(false));
    assert_eq!(out.rows[1][4], text("n/a"));
}

const UTC: &str = "Timestamp(Microsecond, Some(\"UTC\"))";
const BERLIN: &str = "Timestamp(µs, \"Europe/Berlin\")";
const PLAIN: &str = "Timestamp(Microsecond, None)";

fn stacked(a: (&str, &str), b: (&str, &str)) -> (String, Vec<CellValue>) {
    let one = |(ty, v): (&str, &str)| tbl(&[("at", ty)], vec![vec![CellValue::DateTime(v.into())]]);
    let (a, b) = (one(a), one(b));
    let plan = plan_union(&[&a.columns, &b.columns], false);
    let out = union_tables(&[&a, &b], &plan).unwrap();
    let cells = out.rows.iter().map(|r| r[0].clone()).collect();
    (out.columns[0].data_type.clone(), cells)
}

/// Two zones became one text column of bare clocks, and the moments were gone.
#[test]
fn stacked_zones_keep_their_moments() {
    let at = |s: &str| CellValue::DateTime(s.into());
    let (ty, cells) = stacked(
        (UTC, "2024-07-01 07:00:00"),
        (BERLIN, "2024-07-01 09:00:00"),
    );
    assert_eq!(ty, UTC);
    assert_eq!(
        cells,
        [at("2024-07-01 07:00:00"), at("2024-07-01 07:00:00")]
    );

    // One zone in two spellings, or two units, is one type.
    let spelt = "Timestamp(Microsecond, Some(\"Europe/Berlin\"))";
    let (ty, cells) = stacked(
        (spelt, "2024-07-01 09:00:00"),
        (BERLIN, "2024-07-01 10:00:00"),
    );
    assert_eq!(ty, spelt);
    assert_eq!(cells[1], at("2024-07-01 10:00:00"));
    assert_eq!(widen("Timestamp(µs)", PLAIN), PLAIN);
    assert_eq!(widen("Timestamp(ms)", "Timestamp(ns)"), "Timestamp(ns)");

    // A clock nobody placed beside a zoned one: text, and the zoned one names its zone.
    let (ty, cells) = stacked(
        (PLAIN, "2024-07-01 09:00:00"),
        (BERLIN, "2024-07-01 09:00:00"),
    );
    assert_eq!(ty, "Utf8");
    assert_eq!(cells[0].to_string(), "2024-07-01 09:00:00");
    assert_eq!(cells[1].to_string(), "2024-07-01 09:00:00+02:00");
}

/// One output column has room for one of the two, so the other's values would
/// be gone without a word. Leaving the column out loses nothing by surprise.
#[test]
fn both_spellings_in_one_source_are_refused_when_stacked() {
    let mut a = DataTable::empty();
    a.columns = cols(&[("ID", "Int64"), ("id", "Int64")]);
    a.rows = vec![vec![CellValue::Int(1), CellValue::Int(10)]];

    let strict = union_tables(&[&a], &plan_union(&[&a.columns], false)).unwrap();
    assert_eq!(strict.rows, a.rows);

    let mut folded = plan_union(&[&a.columns], true);
    let why = union_tables(&[&a], &folded).unwrap_err().to_string();
    assert!(why.contains("ID and id"), "{why}");
    folded.columns[0].include = false;
    assert!(union_tables(&[&a], &folded).is_ok());
}
