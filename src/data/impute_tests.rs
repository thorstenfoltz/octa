use super::*;
use crate::data::ColumnInfo;

fn col(vals: Vec<CellValue>) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Float64".into(),
    }];
    t.rows = vals.into_iter().map(|v| vec![v]).collect();
    t
}

#[test]
fn mean_fills_nulls() {
    let t = col(vec![
        CellValue::Float(2.0),
        CellValue::Null,
        CellValue::Float(4.0),
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::Mean).unwrap();
    assert_eq!(out[1], CellValue::Float(3.0));
    assert_eq!(out[0], CellValue::Float(2.0));
}

#[test]
fn constant_fills_nulls() {
    let t = col(vec![CellValue::Null, CellValue::Float(1.0)]);
    let out = impute_column(&t, 0, &ImputeStrategy::Constant("9".into())).unwrap();
    assert_eq!(out[0], CellValue::Int(9));
}

#[test]
fn mean_on_text_errors() {
    let mut t = col(vec![CellValue::String("x".into())]);
    t.columns[0].data_type = "Utf8".into();
    assert!(impute_column(&t, 0, &ImputeStrategy::Mean).is_err());
}

#[test]
fn median_even_count() {
    let t = col(vec![
        CellValue::Float(1.0),
        CellValue::Float(3.0),
        CellValue::Float(5.0),
        CellValue::Float(7.0),
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::Median).unwrap();
    // No nulls, values unchanged
    assert_eq!(out[0], CellValue::Float(1.0));
}

#[test]
fn median_fills_null_with_middle_value() {
    let t = col(vec![
        CellValue::Float(1.0),
        CellValue::Null,
        CellValue::Float(3.0),
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::Median).unwrap();
    // median of [1,3] = 2.0
    assert_eq!(out[1], CellValue::Float(2.0));
}

#[test]
fn mode_fills_null_with_most_frequent() {
    let t = col(vec![
        CellValue::Float(5.0),
        CellValue::Float(5.0),
        CellValue::Float(3.0),
        CellValue::Null,
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::Mode).unwrap();
    assert_eq!(out[3], CellValue::Float(5.0));
}

#[test]
fn constant_string_fills_null() {
    let t = col(vec![CellValue::Null, CellValue::Float(1.0)]);
    let out = impute_column(&t, 0, &ImputeStrategy::Constant("hello".into())).unwrap();
    assert_eq!(out[0], CellValue::String("hello".into()));
}

#[test]
fn forward_fill_delegates_to_fill_down() {
    let t = col(vec![
        CellValue::Float(1.0),
        CellValue::Null,
        CellValue::Null,
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::ForwardFill).unwrap();
    assert_eq!(out[1], CellValue::Float(1.0));
    assert_eq!(out[2], CellValue::Float(1.0));
}

#[test]
fn backward_fill_delegates_to_fill_up() {
    let t = col(vec![
        CellValue::Null,
        CellValue::Null,
        CellValue::Float(9.0),
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::BackwardFill).unwrap();
    assert_eq!(out[0], CellValue::Float(9.0));
    assert_eq!(out[1], CellValue::Float(9.0));
}

#[test]
fn a_nan_is_treated_as_missing_rather_than_crashing_the_median() {
    let t = col(vec![
        CellValue::Float(1.0),
        CellValue::Float(f64::NAN),
        CellValue::Float(3.0),
        CellValue::Null,
        CellValue::String("NaN".into()),
    ]);
    let out = impute_column(&t, 0, &ImputeStrategy::Median).unwrap();
    assert_eq!(out[3], CellValue::Float(2.0), "median of 1 and 3");
    let out = impute_column(&t, 0, &ImputeStrategy::Mean).unwrap();
    assert_eq!(
        out[3],
        CellValue::Float(2.0),
        "NaN must not poison the mean"
    );
}

/// A fixed value with a leading zero is a code: `00000` fills in as written.
#[test]
fn a_fixed_value_keeps_its_leading_zero() {
    let mut t = col(vec![CellValue::String("01067".into()), CellValue::Null]);
    t.columns[0].data_type = "Utf8".into();
    let out = impute_column(&t, 0, &ImputeStrategy::Constant("00000".into())).unwrap();
    assert_eq!(out[1], CellValue::String("00000".into()));
    t.columns[0].data_type = "Float64".into();
    let out = impute_column(&t, 0, &ImputeStrategy::Constant("0".into())).unwrap();
    assert_eq!(out[1], CellValue::Int(0));
}

/// A number typed into a text column stays text, as pandas' fillna keeps it:
/// the number 7 among names sorted and saved apart from them.
#[test]
fn a_fixed_value_in_a_text_column_is_text() {
    let mut t = col(vec![CellValue::String("a".into()), CellValue::Null]);
    t.columns[0].data_type = "Utf8".into();
    fill_column(&mut t, 0, &ImputeStrategy::Constant("7".into())).unwrap();
    assert_eq!(t.get(1, 0), Some(&CellValue::String("7".into())));
    assert_eq!(t.columns[0].data_type, "Utf8");
}

/// Of equally common values the winner came out of a `HashMap`, another one each run.
#[test]
fn a_mode_tie_goes_to_the_value_that_stands_first() {
    let text = |s: &str| CellValue::String(s.into());
    let mut t = col(vec![
        text("b"),
        text("a"),
        CellValue::Null,
        text("a"),
        text("b"),
        text("c"),
    ]);
    t.columns[0].data_type = "Utf8".into();
    for _ in 0..20 {
        let out = impute_column(&t, 0, &ImputeStrategy::Mode).unwrap();
        assert_eq!(out[2], text("b"));
    }
}

fn filled(data_type: &str, vals: Vec<CellValue>, strategy: &ImputeStrategy) -> DataTable {
    let mut t = col(vals);
    t.columns[0].data_type = data_type.into();
    fill_column(&mut t, 0, strategy).unwrap();
    t.apply_edits();
    t
}

/// The mean of 1 and 2 went into an `Int64` column as 1.5, and a Parquet save left the
/// cell out.
#[test]
fn a_fill_with_decimals_widens_the_column() {
    let int = CellValue::Int;
    let t = filled(
        "Int64",
        vec![int(1), CellValue::Null, int(2)],
        &ImputeStrategy::Mean,
    );
    assert_eq!(t.columns[0].data_type, "Decimal128(2, 1)");
    assert_eq!(t.rows[1][0], CellValue::Float(1.5));
    assert_eq!(t.rows[0][0], int(1));

    // A whole mean keeps the column whole.
    let t = filled(
        "Int64",
        vec![int(1), CellValue::Null, int(3)],
        &ImputeStrategy::Mean,
    );
    assert_eq!(t.columns[0].data_type, "Int64");
    assert_eq!(t.rows[1][0], int(2));

    // A decimal column takes the digits its fill needs.
    let t = filled(
        "Decimal128(2, 1)",
        vec![CellValue::Float(1.5), CellValue::Null],
        &ImputeStrategy::Constant("2.125".into()),
    );
    assert_eq!(t.columns[0].data_type, "Decimal128(4, 3)");

    // A word someone fills in is theirs to keep: the save names it.
    let t = filled(
        "Int64",
        vec![int(1), CellValue::Null],
        &ImputeStrategy::Constant("unknown".into()),
    );
    assert_eq!(t.columns[0].data_type, "Int64");
}

#[test]
fn the_median_of_long_ids_is_one_of_them() {
    let id = |n: i64| CellValue::Int(1_234_567_890_123_456_700 + n);
    let t = filled(
        "Int64",
        vec![id(3), CellValue::Null, id(1), id(2)],
        &ImputeStrategy::Median,
    );
    assert_eq!(t.rows[1][0], id(2));
    let t = filled(
        "Int64",
        vec![id(5), CellValue::Null, id(1)],
        &ImputeStrategy::Median,
    );
    assert_eq!(t.rows[1][0], id(3));
}

#[test]
fn a_fill_is_undone_with_the_type_it_widened() {
    let mut t = col(vec![CellValue::Int(1), CellValue::Null, CellValue::Int(2)]);
    t.columns[0].data_type = "Int64".into();
    let start = t.undo_stack.len();
    fill_column(&mut t, 0, &ImputeStrategy::Mean).unwrap();
    t.coalesce_undo_since(start);
    t.undo();
    assert_eq!(t.columns[0].data_type, "Int64");
    assert_eq!(t.get(1, 0), Some(&CellValue::Null));
}

/// A mean or median taken in floats left noise that a decimal column then
/// widened to hold: 5.699999999999999 as `Decimal128(17, 15)`.
#[test]
fn a_mean_and_a_median_are_worked_out_on_the_digits() {
    let f = CellValue::Float;
    let t = filled(
        "Decimal128(3, 1)",
        vec![f(10.1), f(0.2), CellValue::Int(5), f(7.5), CellValue::Null],
        &ImputeStrategy::Mean,
    );
    assert_eq!(t.rows[4][0], f(5.7));
    assert_eq!(t.columns[0].data_type, "Decimal128(3, 1)");

    let t = filled(
        "Decimal128(2, 1)",
        vec![f(0.1), CellValue::Null, f(0.2)],
        &ImputeStrategy::Median,
    );
    assert_eq!(t.rows[1][0], f(0.15), "not 0.15000000000000002");
    assert_eq!(t.columns[0].data_type, "Decimal128(3, 2)");

    // Text that reads as a number counts by its digits too.
    let s = |v: &str| CellValue::String(v.into());
    let t = col(vec![s(" 0.1 "), s("0.2"), CellValue::Null]);
    let out = impute_column(&t, 0, &ImputeStrategy::Mean).unwrap();
    assert_eq!(out[2], f(0.15));
}
