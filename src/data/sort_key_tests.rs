use super::*;
use crate::data::{ColumnInfo, DataTable};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

const ORDERS: [TextOrder; 2] = [TextOrder::Letters, TextOrder::Natural];

/// A cell of any kind, with every trap a column has shown so far: numbers as
/// text, text that starts with digits, NaN, long numbers one float holds for
/// two, letters in both cases, and dates with and without their offset.
fn made_up(rng: &mut StdRng) -> CellValue {
    let text = |list: &[&str], rng: &mut StdRng| list[rng.random_range(0..list.len())].to_string();
    match rng.random_range(0..12) {
        0 => CellValue::Null,
        1 => CellValue::Bool(rng.random()),
        2 | 3 => CellValue::Int(rng.random_range(-3..30)),
        4 => CellValue::Int(9_007_199_254_740_992 + rng.random_range(0..3)),
        5 => CellValue::Float(
            [f64::NAN, 1.5, -0.0, 0.0, 9_007_199_254_740_992.0][rng.random_range(0..5)],
        ),
        6 => CellValue::String(rng.random_range(0..30).to_string()),
        7 => CellValue::String(text(
            &[
                "1z",
                "9",
                "10",
                "NaN",
                "9007199254740993",
                "",
                "a10",
                "A9",
                "\u{c4}b",
                "\u{e4}a",
                "a",
            ],
            rng,
        )),
        8 => CellValue::DateTime(text(
            &[
                "2024-10-27 02:45:00+02:00",
                "2024-10-27 02:15:00+01:00",
                "2024-10-27 02:30:00",
                "2024-10-27 01:59:00",
                "2024-10-27 03:00:00",
                "2024-10-27 09:00:00+00:00",
                "2024-10-27 10:00:00+02:00",
                "2024-10-27 09:30:00",
            ],
            rng,
        )),
        9 => CellValue::Date(text(&["2024-10-27", "2024-10-26"], rng)),
        10 => CellValue::Time(rng.random_range(0..5)),
        _ => CellValue::Binary(vec![rng.random_range(0..3)]),
    }
}

/// For any three keys of a column: smaller than a smaller one is smaller, and
/// equal to an equal one is equal. The standard library's sort panics on an
/// order that breaks this.
#[test]
fn no_column_goes_in_circles() {
    for seed in 0..60 {
        let mut rng = StdRng::seed_from_u64(seed);
        let cells: Vec<CellValue> = (0..40).map(|_| made_up(&mut rng)).collect();
        let cells: Vec<&CellValue> = cells.iter().collect();
        for (order, numbers) in ORDERS.iter().flat_map(|o| [(*o, false), (*o, true)]) {
            let keys = sort_keys(&cells, numbers);
            for a in 0..keys.len() {
                for b in 0..keys.len() {
                    let ab = keys[a].cmp(&keys[b], order);
                    assert_eq!(ab, keys[b].cmp(&keys[a], order).reverse());
                    for c in 0..keys.len() {
                        if ab == keys[b].cmp(&keys[c], order) {
                            let ac = keys[a].cmp(&keys[c], order);
                            let three = (cells[a], cells[b], cells[c]);
                            assert_eq!(ac, ab, "seed {seed} {order:?} {numbers}: {three:?}");
                        }
                    }
                }
            }
        }
    }
}

fn sorted(data_type: &str, cells: Vec<CellValue>) -> Vec<String> {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: data_type.into(),
    }];
    t.rows = cells.into_iter().map(|c| vec![c]).collect();
    t.sort_rows_by_columns(&[(0, true)], TextOrder::Letters);
    t.rows.iter().map(|r| r[0].to_string()).collect()
}

/// Sorting a column of a JSON file with numbers and text in it stopped with
/// "comparison function does not correctly implement a total order".
#[test]
fn numbers_and_text_in_one_column_sort() {
    let mut rng = StdRng::seed_from_u64(9);
    for rows in [30, 3000, 40_000] {
        let cells: Vec<CellValue> = (0..rows).map(|_| made_up(&mut rng)).collect();
        assert_eq!(sorted("Utf8", cells.clone()).len(), rows);
        assert_eq!(sorted("Float64", cells).len(), rows);
    }
    let text = |s: &str| CellValue::String(s.into());
    let cells = vec![
        text("1z"),
        CellValue::Int(10),
        text("10"),
        CellValue::Int(9),
        CellValue::Null,
    ];
    assert_eq!(sorted("Utf8", cells), ["", "9", "10", "10", "1z"]);
}

/// NaN stood wherever it was met, and the numbers round it were not in order.
#[test]
fn nan_comes_after_every_number() {
    let cells = [3.0, f64::NAN, 1.0, f64::NAN, 2.0, f64::INFINITY]
        .map(CellValue::Float)
        .to_vec();
    assert_eq!(
        sorted("Float64", cells),
        ["1.0", "2.0", "3.0", "inf", "NaN", "NaN"]
    );
}

/// A number too long for its column's own cells is text there (a UInt64 past
/// the largest Int64).
#[test]
fn a_long_number_in_a_number_column_sorts_as_a_number() {
    let cells = vec![
        CellValue::String("18446744073709551615".into()),
        CellValue::Int(5),
        CellValue::String("9223372036854775808".into()),
    ];
    assert_eq!(
        sorted("UInt64", cells),
        ["5", "9223372036854775808", "18446744073709551615"]
    );
}

/// The parts the cores sort come together as one stable sort would have it.
#[test]
fn a_sort_on_every_core_is_the_stable_sort() {
    let mut rng = StdRng::seed_from_u64(4);
    let keys: Vec<u8> = (0..100_000).map(|_| rng.random_range(0..50)).collect();
    let mut rows: Vec<usize> = (0..keys.len()).collect();
    sort_rows(&mut rows, |a, b| keys[a].cmp(&keys[b]));
    let mut expected: Vec<usize> = (0..keys.len()).collect();
    expected.sort_by_key(|&r| keys[r]);
    assert_eq!(rows, expected);
}

/// The short way to compare text agrees with lower-casing both.
#[test]
fn text_compares_as_lower_case() {
    let words = [
        "", "a", "A", "ab", "Ab", "B", "\u{c4}", "\u{e4}", "a\u{c4}", "a\u{e4}b", "z", "\u{130}",
        "i", "\u{3a3}", "\u{3c3}", "a\u{3a3}", "_", "Z", "[",
    ];
    for a in words {
        for b in words {
            let expected = a.to_lowercase().cmp(&b.to_lowercase());
            assert_eq!(cmp_text(a, b, TextOrder::Letters), expected, "{a} {b}");
        }
    }
}
