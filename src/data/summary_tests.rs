//! Unit tests for [`summary`](summary). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use crate::data::ColumnInfo;

/// The label keys are handed to `t` through `i18n_key` / `hint_key`, so the
/// scan for literal `t("...")` calls does not see them: the sum showed up as
/// `summary_stat.sum` in the window.
#[test]
fn every_statistic_has_its_label_and_hint() {
    for stat in SummaryStat::all() {
        for key in [stat.i18n_key(), stat.hint_key()] {
            assert_ne!(crate::i18n::t(key), key);
        }
    }
}

fn sample_table() -> DataTable {
    // 4 rows: one null in `score`, distinct ids.
    let columns = vec![
        ColumnInfo {
            name: "id".to_string(),
            data_type: "Int64".to_string(),
        },
        ColumnInfo {
            name: "score".to_string(),
            data_type: "Float64".to_string(),
        },
    ];
    let rows = vec![
        vec![CellValue::Int(1), CellValue::Float(10.0)],
        vec![CellValue::Int(2), CellValue::Float(20.0)],
        vec![CellValue::Int(3), CellValue::Float(30.0)],
        vec![CellValue::Int(4), CellValue::Null],
    ];
    DataTable {
        columns,
        rows,
        ..DataTable::empty()
    }
}

#[test]
fn active_stats_always_includes_name_and_type() {
    let active = active_stats(&[SummaryStat::Min]);
    assert_eq!(active[0], SummaryStat::ColumnName);
    assert_eq!(active[1], SummaryStat::Type);
    assert!(active.contains(&SummaryStat::Min));
    assert!(!active.contains(&SummaryStat::Max));
}

#[test]
fn active_stats_preserve_canonical_order() {
    // Pass enabled out of order; output must stay in variant order.
    let active = active_stats(&[SummaryStat::Max, SummaryStat::Min]);
    let min_pos = active.iter().position(|s| *s == SummaryStat::Min).unwrap();
    let max_pos = active.iter().position(|s| *s == SummaryStat::Max).unwrap();
    assert!(min_pos < max_pos);
}

#[test]
fn build_summary_has_one_row_per_column() {
    let t = sample_table();
    let out = build_summary_table(&t, &SummaryStat::default_enabled()).unwrap();
    assert_eq!(out.row_count(), 2); // id + score
    // First two output columns are name + type.
    assert_eq!(
        out.columns.len(),
        active_stats(&SummaryStat::default_enabled()).len()
    );
}

#[test]
fn derived_null_and_total_counts() {
    let t = sample_table();
    let enabled = SummaryStat::default_enabled();
    let out = build_summary_table(&t, &enabled).unwrap();
    let active = active_stats(&enabled);

    let col = |stat: SummaryStat| active.iter().position(|s| *s == stat).unwrap();
    let name_col = col(SummaryStat::ColumnName);
    let null_col = col(SummaryStat::NullCount);
    let not_null_col = col(SummaryStat::NotNullCount);
    let total_col = col(SummaryStat::TotalRows);

    // Find the `score` row (has one null).
    let score_row = (0..out.row_count())
        .find(|&r| out.get(r, name_col).map(|v| v.to_string()) == Some("score".to_string()))
        .unwrap();
    assert_eq!(
        out.get(score_row, null_col).map(|v| v.to_string()),
        Some("1".to_string())
    );
    assert_eq!(
        out.get(score_row, not_null_col).map(|v| v.to_string()),
        Some("3".to_string())
    );
    assert_eq!(
        out.get(score_row, total_col).map(|v| v.to_string()),
        Some("4".to_string())
    );
}

#[test]
fn unique_count_is_exact_and_never_exceeds_rows() {
    // `id` has 4 distinct values; `score` has 3 distinct (one null) over
    // 4 rows. Exact COUNT(DISTINCT) must report these, never more.
    let t = sample_table();
    let enabled = SummaryStat::default_enabled();
    let out = build_summary_table(&t, &enabled).unwrap();
    let active = active_stats(&enabled);
    let col = |stat: SummaryStat| active.iter().position(|s| *s == stat).unwrap();
    let name_col = col(SummaryStat::ColumnName);
    let uniq_col = col(SummaryStat::UniqueCount);
    let ratio_col = col(SummaryStat::DistinctRatio);

    let row_for = |want: &str| {
        (0..out.row_count())
            .find(|&r| out.get(r, name_col).map(|v| v.to_string()) == Some(want.to_string()))
            .unwrap()
    };
    let id_row = row_for("id");
    let score_row = row_for("score");
    assert_eq!(
        out.get(id_row, uniq_col).map(|v| v.to_string()),
        Some("4".to_string())
    );
    assert_eq!(
        out.get(score_row, uniq_col).map(|v| v.to_string()),
        Some("3".to_string())
    );
    // Distinct ratio = unique / total rows, in [0, 1]. Stored as a real Float,
    // so it renders as `0.75` (the table view applies any display formatting).
    assert_eq!(out.get(score_row, ratio_col), Some(&CellValue::Float(0.75)));
    // Counts are real Int cells, the ratio a Float, so the columns type numeric.
    let col_type = |stat: SummaryStat| {
        out.columns[active.iter().position(|s| *s == stat).unwrap()]
            .data_type
            .as_str()
    };
    assert_eq!(col_type(SummaryStat::UniqueCount), "Int64");
    assert_eq!(col_type(SummaryStat::DistinctRatio), "Float64");
    assert_eq!(col_type(SummaryStat::ColumnName), "Utf8");
}

/// Build a one-column string table from the given values (no nulls).
fn string_table(col: &str, values: &[&str]) -> DataTable {
    let columns = vec![ColumnInfo {
        name: col.to_string(),
        data_type: "Utf8".to_string(),
    }];
    let rows = values
        .iter()
        .map(|v| vec![CellValue::String(v.to_string())])
        .collect();
    DataTable {
        columns,
        rows,
        ..DataTable::empty()
    }
}

fn col_value(out: &DataTable, name_col: usize, want: &str, target_col: usize) -> Option<String> {
    let r = (0..out.row_count())
        .find(|&r| out.get(r, name_col).map(|v| v.to_string()) == Some(want.to_string()))?;
    out.get(r, target_col).map(|v| v.to_string())
}

#[test]
fn sum_and_range_are_exact() {
    let t = sample_table();
    let enabled = SummaryStat::default_enabled();
    let out = build_summary_table(&t, &enabled).unwrap();
    let active = active_stats(&enabled);
    let col = |stat: SummaryStat| active.iter().position(|s| *s == stat).unwrap();
    let name_col = col(SummaryStat::ColumnName);
    let sum_col = col(SummaryStat::Sum);
    let range_col = col(SummaryStat::Range);

    // id = 1+2+3+4 = 10, range 4-1 = 3; score = 10+20+30 = 60, range 30-10 = 20.
    assert_eq!(
        col_value(&out, name_col, "id", sum_col),
        Some("10".to_string())
    );
    assert_eq!(
        col_value(&out, name_col, "score", sum_col),
        Some("60".to_string())
    );
    assert_eq!(
        col_value(&out, name_col, "id", range_col),
        Some("3".to_string())
    );
    assert_eq!(
        col_value(&out, name_col, "score", range_col),
        Some("20".to_string())
    );
}

#[test]
fn mode_and_text_length_are_computed() {
    // red, red, blue -> mode "red" (count 2); lengths 3 (red) .. 4 (blue).
    let t = string_table("colour", &["red", "red", "blue"]);
    let enabled = SummaryStat::default_enabled();
    let out = build_summary_table(&t, &enabled).unwrap();
    let active = active_stats(&enabled);
    let col = |stat: SummaryStat| active.iter().position(|s| *s == stat).unwrap();
    let name_col = col(SummaryStat::ColumnName);

    assert_eq!(
        col_value(&out, name_col, "colour", col(SummaryStat::Mode)),
        Some("red".to_string())
    );
    assert_eq!(
        col_value(&out, name_col, "colour", col(SummaryStat::ModeCount)),
        Some("2".to_string())
    );
    assert_eq!(
        col_value(&out, name_col, "colour", col(SummaryStat::TextLenMin)),
        Some("3".to_string())
    );
    assert_eq!(
        col_value(&out, name_col, "colour", col(SummaryStat::TextLenMax)),
        Some("4".to_string())
    );
}

#[test]
fn headers_are_snake_case_ids() {
    let t = sample_table();
    let out = build_summary_table(&t, &SummaryStat::default_enabled()).unwrap();
    // Every header is a stable snake_case id, not a localized label.
    assert_eq!(out.columns[0].name, "column_name");
    assert!(out.columns.iter().any(|c| c.name == "not_null"));
    assert!(out.columns.iter().any(|c| c.name == "total_rows"));
    assert!(out.columns.iter().all(|c| {
        !c.name.is_empty()
            && c.name
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    }));
}

#[test]
fn null_count_includes_empty_strings() {
    // A Utf8 column where two cells are empty ("") and one is a true Null.
    // DuckDB's null_percentage would report only the true Null; Octa must
    // count empty strings as missing too.
    let columns = vec![ColumnInfo {
        name: "label".to_string(),
        data_type: "Utf8".to_string(),
    }];
    let rows = vec![
        vec![CellValue::String("a".to_string())],
        vec![CellValue::String(String::new())],
        vec![CellValue::Null],
        vec![CellValue::String(String::new())],
    ];
    let t = DataTable {
        columns,
        rows,
        ..DataTable::empty()
    };

    let enabled = SummaryStat::default_enabled();
    let out = build_summary_table(&t, &enabled).unwrap();
    let active = active_stats(&enabled);
    let col = |stat: SummaryStat| active.iter().position(|s| *s == stat).unwrap();

    let null_col = col(SummaryStat::NullCount);
    let not_null_col = col(SummaryStat::NotNullCount);
    // Single source column => single output row.
    assert_eq!(
        out.get(0, null_col).map(|v| v.to_string()),
        Some("3".to_string())
    );
    assert_eq!(
        out.get(0, not_null_col).map(|v| v.to_string()),
        Some("1".to_string())
    );
}

#[test]
fn num_cell_keeps_full_precision() {
    // More than 6 decimals must survive (no rounding to 6dp).
    let v = 1.0_f64 / 3.0; // 0.3333333333333333
    assert_eq!(num_cell(v), CellValue::Float(v));
    // Whole numbers still collapse to Int.
    assert_eq!(num_cell(5.0), CellValue::Int(5));
    // Non-finite becomes a blank cell.
    assert_eq!(num_cell(f64::INFINITY), CellValue::String(String::new()));
}

/// A Time and a Duration column summarise in their own kind: extremes and
/// quartiles are real values of the column, a Duration also gets its sum and
/// mean, and a clock time no average at all.
#[test]
fn time_and_duration_columns_summarise_as_their_kind() {
    let h = 3_600_000_000_000i64;
    let snap = DataTable {
        columns: vec![
            ColumnInfo {
                name: "t".to_string(),
                data_type: "Time64(µs)".to_string(),
            },
            ColumnInfo {
                name: "d".to_string(),
                data_type: "Duration(µs)".to_string(),
            },
        ],
        rows: vec![
            vec![CellValue::Time(6 * h), CellValue::Duration(8 * h)],
            vec![CellValue::Time(22 * h), CellValue::Duration(-h / 2)],
            vec![CellValue::Time(9 * h), CellValue::Null],
        ],
        ..DataTable::empty()
    };
    let stats = [
        SummaryStat::Min,
        SummaryStat::Max,
        SummaryStat::Mean,
        SummaryStat::Median,
        SummaryStat::Sum,
        SummaryStat::Q25,
        SummaryStat::Q75,
        SummaryStat::Mode,
    ];
    let out = build_summary_table(&snap, &stats).unwrap();
    let cell = |row: usize, stat: SummaryStat| {
        let col = out
            .columns
            .iter()
            .position(|c| c.name == stat.column_id())
            .unwrap();
        out.get(row, col).cloned().unwrap()
    };
    let blank = CellValue::String(String::new());
    assert_eq!(cell(0, SummaryStat::Min), CellValue::Time(6 * h));
    assert_eq!(cell(0, SummaryStat::Max), CellValue::Time(22 * h));
    assert_eq!(cell(0, SummaryStat::Median), CellValue::Time(9 * h));
    assert_eq!(cell(0, SummaryStat::Q25), CellValue::Time(6 * h));
    assert_eq!(
        cell(0, SummaryStat::Mean),
        blank,
        "no average of clock times"
    );
    assert_eq!(cell(0, SummaryStat::Sum), blank);
    assert_eq!(cell(1, SummaryStat::Min), CellValue::Duration(-h / 2));
    assert_eq!(cell(1, SummaryStat::Max), CellValue::Duration(8 * h));
    assert_eq!(
        cell(1, SummaryStat::Sum),
        CellValue::Duration(7 * h + h / 2)
    );
    assert_eq!(
        cell(1, SummaryStat::Mean),
        CellValue::Duration(3 * h + 3 * h / 4)
    );
    assert_eq!(cell(1, SummaryStat::Mode), CellValue::Duration(-h / 2));
}

/// The smallest, largest and most common postcode keep their zeros: the
/// engine gives them as text, and `01067` is no number.
#[test]
fn a_postcode_summary_keeps_leading_zeros() {
    let t = string_table("zip", &["02708", "01067", "02708"]);
    let enabled = SummaryStat::default_enabled();
    let out = build_summary_table(&t, &enabled).unwrap();
    let active = active_stats(&enabled);
    let col = |stat: SummaryStat| active.iter().position(|s| *s == stat).unwrap();
    let name_col = col(SummaryStat::ColumnName);
    for (stat, want) in [
        (SummaryStat::Min, "01067"),
        (SummaryStat::Max, "02708"),
        (SummaryStat::Mode, "02708"),
    ] {
        assert_eq!(
            col_value(&out, name_col, "zip", col(stat)).as_deref(),
            Some(want),
            "{stat:?}"
        );
    }
}

fn quartiles_of(data_type: &str, cells: Vec<CellValue>) -> Option<[String; 3]> {
    let t = DataTable {
        columns: vec![ColumnInfo {
            name: "v".to_string(),
            data_type: data_type.to_string(),
        }],
        rows: cells.into_iter().map(|c| vec![c]).collect(),
        ..DataTable::empty()
    };
    quartiles(&t, 0).map(|q| q.map(|c| c.to_string()))
}

/// The quartile between two values is the point between them, as pandas and a
/// server's PERCENTILE_CONT give it, where SUMMARIZE only estimates.
#[test]
fn quartiles_are_exact() {
    let nine = [11.71, 99.5, 25.3, 8.2, 27.5, 11.0, 26.1, 19.9, 41.0];
    let cells = |v: &[f64]| v.iter().map(|f| CellValue::Float(*f)).collect::<Vec<_>>();
    assert_eq!(
        quartiles_of("Float64", cells(&nine)).unwrap(),
        ["11.71", "25.3", "27.5"]
    );
    // Between two values, and by the digits they show: never 0.30000000000000004.
    assert_eq!(
        quartiles_of("Float64", cells(&[0.1, 0.2, 0.4, 0.7])).unwrap(),
        ["0.175", "0.3", "0.475"]
    );
    // Order in the column does not matter, nulls and text do not count.
    let mixed = vec![
        CellValue::Int(4),
        CellValue::Null,
        CellValue::Int(1),
        CellValue::String("n/a".to_string()),
        CellValue::Int(3),
        CellValue::Int(2),
    ];
    assert_eq!(
        quartiles_of("Int64", mixed).unwrap(),
        ["1.75", "2.5", "3.25"]
    );
    assert_eq!(quartiles_of("Int64", vec![CellValue::Null]), None);
    assert_eq!(
        quartiles_of("Utf8", vec![CellValue::String("7".to_string())]),
        None,
        "a text column has none"
    );
}

/// Long ids keep every digit, and a float too large for exact digits still
/// gets its quartiles.
#[test]
fn quartiles_of_very_long_and_very_large_numbers() {
    let ids = (0..5)
        .map(|i| CellValue::Int(9_007_199_254_740_993 + 2 * i))
        .collect();
    assert_eq!(
        quartiles_of("Int64", ids).unwrap(),
        ["9007199254740995", "9007199254740997", "9007199254740999"]
    );
    let digits = ["12345678901234567890.10", "12345678901234567890.30"]
        .map(|s| CellValue::String(s.to_string()))
        .to_vec();
    assert_eq!(
        quartiles_of("Decimal128(22, 2)", digits).unwrap()[1],
        "12345678901234567890.2"
    );
    let huge = vec![CellValue::Float(1e300), CellValue::Float(3e300)];
    assert_eq!(
        quartiles_of("Float64", huge).unwrap()[1]
            .parse::<f64>()
            .unwrap(),
        2e300
    );
}

/// A date and time is interpolated like a number, a date is the day the
/// quartile falls on, a clock time one the column holds.
#[test]
fn quartiles_of_dates_and_times() {
    let dates = ["2024-01-09", "2024-01-01", "2024-01-04", "2024-01-02"]
        .map(|s| CellValue::Date(s.to_string()))
        .to_vec();
    assert_eq!(
        quartiles_of("Date32", dates).unwrap(),
        ["2024-01-01", "2024-01-03", "2024-01-05"]
    );
    let moments = ["2024-01-01 08:00:00", "2024-01-01 09:00:00"]
        .map(|s| CellValue::DateTime(s.to_string()))
        .to_vec();
    assert_eq!(
        quartiles_of("Timestamp(Microsecond, Some(\"Europe/Berlin\"))", moments).unwrap(),
        [
            "2024-01-01 08:15:00",
            "2024-01-01 08:30:00",
            "2024-01-01 08:45:00"
        ]
    );
}

/// `9999-12-31`, the usual "no end yet", failed the whole Summary: DuckDB
/// averages a date in nanoseconds, which end in 2262.
#[test]
fn dates_far_from_today_do_not_fail_the_summary() {
    let date = |s: &str| CellValue::Date(s.to_string());
    let table = |rows: Vec<CellValue>| DataTable {
        columns: vec![ColumnInfo {
            name: "until".into(),
            data_type: "Date32".into(),
        }],
        rows: rows.into_iter().map(|c| vec![c]).collect(),
        ..DataTable::empty()
    };
    let all: Vec<SummaryStat> = SummaryStat::iter().collect();
    let of = |rows| column_stats(&table(rows), &all).unwrap().remove(0);
    let text = |c: &Option<CellValue>| c.as_ref().unwrap().to_string();

    let far = of(vec![
        date("0001-01-01"),
        date("9999-12-31"),
        CellValue::Null,
    ]);
    assert_eq!(far.type_name, "DATE");
    assert_eq!(text(&far.min), "0001-01-01");
    assert_eq!(text(&far.max), "9999-12-31");
    assert_eq!(text(&far.mean), "5000-07-02 00:00:00");

    // Text typed into the column is no reason to fail either.
    let mixed = of(vec![date("2024-01-01"), CellValue::String("open".into())]);
    assert_eq!(mixed.unique, Some(2));
    assert_eq!(mixed.type_name, "VARCHAR");

    // Nor in a number column, and the column beside it keeps its figures.
    let mut numbers = sample_table();
    numbers.rows[1][0] = CellValue::String("open".into());
    let stats = column_stats(&numbers, &all).unwrap();
    assert_eq!(stats[0].unique, Some(4));
    assert_eq!(text(&stats[1].max), "30");
}

/// "Valid until 9999-12-31" is a common way to say forever. One such date
/// failed the whole `profile` tool.
#[test]
fn a_date_far_away_summarises_as_the_day_it_is() {
    let mut t = DataTable::empty();
    t.columns = ["from", "id"]
        .map(|n| ColumnInfo {
            name: n.into(),
            data_type: if n == "id" { "Int64" } else { "Date32" }.into(),
        })
        .to_vec();
    t.rows = ["0001-01-01", "2024-05-01", "9999-12-31"]
        .iter()
        .enumerate()
        .map(|(i, d)| vec![CellValue::Date((*d).into()), CellValue::Int(i as i64)])
        .collect();
    let out = summarize(&t).unwrap();
    let get = |row: usize, name: &str| {
        let c = out.columns.iter().position(|c| c.name == name).unwrap();
        out.get(row, c).unwrap().to_string()
    };
    assert_eq!(get(0, "column_type"), "DATE");
    assert_eq!(get(0, "min"), "0001-01-01");
    assert_eq!(get(0, "max"), "9999-12-31");
    assert_eq!(get(1, "max"), "2");
}
