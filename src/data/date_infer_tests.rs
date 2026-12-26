//! Unit tests for [`date_infer`](date_infer). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use crate::data::ColumnInfo;
use std::collections::HashMap;

fn table(values: Vec<&str>) -> DataTable {
    let rows: Vec<Vec<CellValue>> = values
        .into_iter()
        .map(|s| {
            vec![if s.is_empty() {
                CellValue::Null
            } else {
                CellValue::String(s.to_string())
            }]
        })
        .collect();
    DataTable {
        columns: vec![ColumnInfo {
            name: "d".to_string(),
            data_type: "Utf8".to_string(),
        }],
        rows,
        edits: HashMap::new(),
        ..DataTable::empty()
    }
}

#[test]
fn iso_dash_promoted() {
    let strings = vec![Some("2024-03-15"), Some("2024-04-01"), None];
    match infer_column(&strings) {
        InferOutcome::PromotedDate(DateLayout::YmdDash) => {}
        other => panic!("expected YmdDash, got {other:?}"),
    }
}

#[test]
fn unambiguous_european_when_first_part_over_12() {
    let strings = vec![Some("15/04/2024"), Some("03/01/2025")];
    match infer_column(&strings) {
        InferOutcome::PromotedDate(DateLayout::DmySlash) => {}
        other => panic!("expected DmySlash, got {other:?}"),
    }
}

#[test]
fn unambiguous_us_when_second_part_over_12() {
    let strings = vec![Some("04/15/2024"), Some("12/31/2025")];
    match infer_column(&strings) {
        InferOutcome::PromotedDate(DateLayout::MdySlash) => {}
        other => panic!("expected MdySlash, got {other:?}"),
    }
}

#[test]
fn ambiguous_when_all_components_below_13() {
    let strings = vec![Some("02/03/2024"), Some("04/05/2025")];
    match infer_column(&strings) {
        InferOutcome::AmbiguousDate { candidates, .. } => {
            assert!(candidates.contains(&DateLayout::DmySlash));
            assert!(candidates.contains(&DateLayout::MdySlash));
        }
        other => panic!("expected AmbiguousDate, got {other:?}"),
    }
}

#[test]
fn dot_separated_european() {
    let strings = vec![Some("15.04.2024"), Some("01.12.2025")];
    match infer_column(&strings) {
        InferOutcome::PromotedDate(DateLayout::DmyDot) => {}
        other => panic!("expected DmyDot, got {other:?}"),
    }
}

#[test]
fn mixed_strings_skip() {
    let strings = vec![Some("hello"), Some("2024-03-15")];
    assert!(matches!(infer_column(&strings), InferOutcome::Skip));
}

#[test]
fn null_only_skip() {
    let strings: Vec<Option<&str>> = vec![None, None];
    assert!(matches!(infer_column(&strings), InferOutcome::Skip));
}

#[test]
fn near_miss_reports_failed() {
    // Three of four parse as YYYY-MM-DD; one is junk -> Failed, not Skip.
    let strings = vec![
        Some("2024-03-15"),
        Some("2024-04-01"),
        Some("2024-05-20"),
        Some("not-a-date"),
    ];
    match infer_column(&strings) {
        InferOutcome::Failed {
            parsed,
            total,
            failures,
            ..
        } => {
            assert_eq!(parsed, 3);
            assert_eq!(total, 4);
            assert_eq!(failures, vec!["not-a-date".to_string()]);
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn half_match_is_skip_not_failed() {
    // Exactly 50% parse -> not a majority -> Skip (avoids false alarms).
    let strings = vec![
        Some("hello"),
        Some("world"),
        Some("2024-03-15"),
        Some("foo"),
    ];
    assert!(matches!(infer_column(&strings), InferOutcome::Skip));
}

#[test]
fn datetime_iso_t() {
    let strings = vec![Some("2024-03-15T13:45:00"), Some("2024-04-01T08:00:00")];
    match infer_column(&strings) {
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashT, None) => {}
        other => panic!("expected YmdDashT, got {other:?}"),
    }
}

#[test]
fn apply_promotes_cells() {
    let mut t = table(vec!["15.04.2024", "01.12.2025", ""]);
    apply_date(&mut t, 0, DateLayout::DmyDot);
    assert_eq!(t.columns[0].data_type, "Date32");
    match t.rows[0][0] {
        CellValue::Date(ref s) => assert_eq!(s, "2024-04-15"),
        ref other => panic!("expected Date, got {other:?}"),
    }
    assert!(matches!(t.rows[2][0], CellValue::Null));
}

#[test]
fn apply_datetime_promotes_cells() {
    let strings = vec![Some("2024-03-15T13:45:00"), Some("2024-04-01T08:00:00")];
    match infer_column(&strings) {
        InferOutcome::PromotedDateTime(layout, zone) => {
            let mut t = table(vec!["2024-03-15T13:45:00", "2024-04-01T08:00:00"]);
            apply_datetime(&mut t, 0, layout, zone);
            assert_eq!(t.columns[0].data_type, "Timestamp(Microsecond, None)");
            match t.rows[0][0] {
                CellValue::DateTime(ref s) => {
                    assert_eq!(s, "2024-03-15 13:45:00");
                }
                ref other => panic!("expected DateTime, got {other:?}"),
            }
        }
        other => panic!("expected PromotedDateTime, got {other:?}"),
    }
}

#[test]
fn iso_utc_zulu_keeps_utc() {
    let strings = vec![
        Some("2024-03-15T13:45:00Z"),
        Some("2024-04-01T08:00:00z"), // lowercase z also accepted
    ];
    let zone = match infer_column(&strings) {
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashTTz, zone) => zone,
        other => panic!("expected YmdDashTTz, got {other:?}"),
    };
    assert_eq!(zone.map(zone_name).as_deref(), Some("UTC"));
    // Round-trip via apply: cells render as UTC, no tz suffix, and the
    // column's type says UTC.
    let mut t = table(vec!["2024-03-15T13:45:00Z", "2024-04-01T08:00:00z"]);
    apply_datetime(&mut t, 0, DateTimeLayout::YmdDashTTz, zone);
    assert_eq!(
        t.columns[0].data_type,
        r#"Timestamp(Microsecond, Some("UTC"))"#
    );
    match t.rows[0][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, "2024-03-15 13:45:00"),
        ref other => panic!("expected DateTime, got {other:?}"),
    }
    match t.rows[1][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, "2024-04-01 08:00:00"),
        ref other => panic!("expected DateTime, got {other:?}"),
    }
}

#[test]
fn iso_offset_shifted_to_utc() {
    // +02:00 shifts back two hours; -05:00 shifts forward five.
    let strings = vec![
        Some("2024-03-15T14:30:00+02:00"),
        Some("2024-03-15T09:00:00-05:00"),
    ];
    // Two zones: left as text and counted, never moved to UTC unasked.
    assert!(matches!(
        infer_column(&strings),
        InferOutcome::MixedZones { .. }
    ));
    // Applied anyway (a layout picked without a zone), they all move to UTC
    // and the type says so.
    let mut t = table(vec![
        "2024-03-15T14:30:00+02:00",
        "2024-03-15T09:00:00-05:00",
    ]);
    apply_datetime(&mut t, 0, DateTimeLayout::YmdDashTTz, None);
    assert_eq!(
        t.columns[0].data_type,
        r#"Timestamp(Microsecond, Some("UTC"))"#
    );
    match t.rows[0][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, "2024-03-15 12:30:00"),
        ref other => panic!("expected DateTime, got {other:?}"),
    }
    match t.rows[1][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, "2024-03-15 14:00:00"),
        ref other => panic!("expected DateTime, got {other:?}"),
    }
}

#[test]
fn iso_offset_with_fractional_preserved() {
    let strings = vec![
        Some("2024-03-15T14:30:00.123456+02:00"),
        Some("2024-04-01T08:00:00.5Z"),
    ];
    // Two zones: left as text and counted, never moved to UTC unasked.
    assert!(matches!(
        infer_column(&strings),
        InferOutcome::MixedZones { .. }
    ));
    let mut t = table(vec![
        "2024-03-15T14:30:00.123456+02:00",
        "2024-04-01T08:00:00.5Z",
    ]);
    apply_datetime(&mut t, 0, DateTimeLayout::YmdDashTTz, None);
    match t.rows[0][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, "2024-03-15 12:30:00.123456"),
        ref other => panic!("expected DateTime, got {other:?}"),
    }
    match t.rows[1][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, "2024-04-01 08:00:00.500"),
        ref other => panic!("expected DateTime, got {other:?}"),
    }
}

#[test]
fn iso_offset_compact_form_accepted() {
    // `+0200` (no colon) is the RFC 822 / ISO 8601 basic offset form.
    let strings = vec![
        Some("2024-03-15T14:30:00+0200"),
        Some("2024-04-01T08:00:00-0500"),
    ];
    // Two zones: left as text and counted, never moved to UTC unasked.
    assert!(matches!(
        infer_column(&strings),
        InferOutcome::MixedZones { .. }
    ));
}

#[test]
fn mixed_naive_and_tz_rejects() {
    // One zoned and one zone-less row: reported as a mix, not promoted.
    let strings = vec![Some("2024-03-15T14:30:00Z"), Some("2024-04-01T08:00:00")];
    assert!(matches!(
        infer_column(&strings),
        InferOutcome::MixedZones { .. }
    ));
}

#[test]
fn fractional_seconds_preserved_after_promotion() {
    // Mixed precision in the same column: milli, micro, nano, and
    // whole-second values must round-trip through the inference pass.
    let strings = vec![
        Some("2024-03-15 13:45:00.123"),
        Some("2024-04-01 08:00:00.456789"),
        Some("2024-05-10 09:15:30.000000001"),
        Some("2024-06-20 12:00:00"),
    ];
    match infer_column(&strings) {
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashSpace, None) => {}
        other => panic!("expected YmdDashSpace, got {other:?}"),
    }
    let mut t = table(vec![
        "2024-03-15 13:45:00.123",
        "2024-04-01 08:00:00.456789",
        "2024-05-10 09:15:30.000000001",
        "2024-06-20 12:00:00",
    ]);
    apply_datetime(&mut t, 0, DateTimeLayout::YmdDashSpace, None);
    let expect = |row: usize, want: &str| match t.rows[row][0] {
        CellValue::DateTime(ref s) => assert_eq!(s, want, "row {row}"),
        ref other => panic!("row {row} expected DateTime, got {other:?}"),
    };
    expect(0, "2024-03-15 13:45:00.123");
    expect(1, "2024-04-01 08:00:00.456789");
    expect(2, "2024-05-10 09:15:30.000000001");
    expect(3, "2024-06-20 12:00:00");
}

/// The cheap probe that picks columns for the background check: a date
/// column is found from its first values, text and typed columns are not.
#[test]
fn column_probe_finds_dates_from_the_first_values() {
    assert!(column_looks_like_dates(
        &table(vec!["15.04.2024", "", "01.12.2025"]),
        0
    ));
    assert!(!column_looks_like_dates(
        &table(vec!["Mortgage", "Debt collection"]),
        0
    ));
    let mut typed = table(vec!["15.04.2024"]);
    typed.columns[0].data_type = "Date32".into();
    assert!(!column_looks_like_dates(&typed, 0));
}

/// A text column is skipped on its first values, and a date column with a few
/// bad values past them is still a near miss counted over every row.
#[test]
fn sampled_layouts_keep_promotions_and_near_misses() {
    let mut values: Vec<Option<&str>> = vec![Some("not a date"); 5000];
    assert!(matches!(infer_column(&values), InferOutcome::Skip));
    values = vec![Some("2024-01-15"); 5000];
    values[4000] = Some("garbage");
    match infer_column(&values) {
        InferOutcome::Failed { parsed, total, .. } => assert_eq!((parsed, total), (4999, 5000)),
        other => panic!("expected a near miss, got {other:?}"),
    }
    values[4000] = Some("2024-02-29");
    assert!(matches!(
        infer_column(&values),
        InferOutcome::PromotedDate(DateLayout::YmdDash)
    ));
}

#[test]
fn a_zone_written_as_utc_or_gmt_reads_as_utc() {
    // BigQuery writes its timestamps as text this way (`... 07:35:48 UTC`),
    // and spreadsheets built from its exports keep that text.
    for (value, want) in [
        ("2020-07-01 07:35:48 UTC", "2020-07-01 07:35:48"),
        ("2020-07-01 07:35:48.25 UTC", "2020-07-01 07:35:48.250"),
        ("2020-07-01 07:35:48 utc", "2020-07-01 07:35:48"),
        ("2020-07-01 07:35:48 GMT", "2020-07-01 07:35:48"),
        ("2020-07-01 07:35:48UTC", "2020-07-01 07:35:48"),
        ("2020-07-01 07:35 UTC", "2020-07-01 07:35:00"),
    ] {
        assert_eq!(
            DateTimeLayout::YmdDashSpaceTz.parse(value).as_deref(),
            Some(want),
            "{value}"
        );
    }
    assert_eq!(
        DateTimeLayout::YmdDashTTz
            .parse("2020-07-01T07:35:48 UTC")
            .as_deref(),
        Some("2020-07-01 07:35:48")
    );
    let strings = vec![
        Some("2020-07-01 07:35:48 UTC"),
        Some("2020-07-02 08:59:31 UTC"),
    ];
    match infer_column(&strings) {
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashSpaceTz, Some(z)) => {
            assert_eq!(zone_name(z), "UTC");
        }
        other => panic!("expected YmdDashSpaceTz, got {other:?}"),
    }
}

#[test]
fn an_offset_after_a_space_or_without_minutes_still_reads() {
    // `+02` is how Postgres prints a whole-hour offset; a space before the
    // offset is common in hand-written and exported text.
    for (value, want) in [
        ("2020-07-01 07:35:48 +02:00", "2020-07-01 05:35:48"),
        ("2020-07-01 07:35:48+02", "2020-07-01 05:35:48"),
        ("2020-07-01 07:35:48 -0500", "2020-07-01 12:35:48"),
    ] {
        assert_eq!(
            DateTimeLayout::YmdDashSpaceTz.parse(value).as_deref(),
            Some(want),
            "{value}"
        );
    }
}

#[test]
fn a_word_that_is_not_a_zone_is_still_refused() {
    for value in ["2020-07-01 07:35:48 CET", "2020-07-01 07:35:48 later"] {
        assert_eq!(DateTimeLayout::YmdDashSpaceTz.parse(value), None, "{value}");
    }
}

/// Spellings of one zone count once: `Z`/`UTC`/`GMT`/`+00:00`/`+0000` are
/// UTC, `+02`/`+0200`/`+02:00` are `+02:00`. A value that is no date at all
/// is not counted.
#[test]
fn zones_that_mean_the_same_count_as_one() {
    let mix = zone_mix(
        [
            "2020-07-01 07:35:48Z",
            "2020-07-01 07:35:48 UTC",
            "2020-07-01 07:35:48 GMT",
            "2020-07-01 07:35:48+00:00",
            "2020-07-01 07:35:48 +0000",
            "2020-07-01 07:35:48+02",
            "2020-07-01 07:35:48 +0200",
            "2020-07-01 07:35:48+02:00",
            "2020-07-01 07:35:48 -0530",
            "2020-07-01 07:35:48",
            "not a date",
        ],
        DateTimeLayout::YmdDashSpace,
    );
    assert_eq!(
        mix.zones,
        vec![
            ("UTC".to_string(), 5),
            ("+02:00".to_string(), 3),
            ("-05:30".to_string(), 1)
        ]
    );
    assert_eq!(mix.none, 1);
    assert_eq!(mix.zoned(), 9);
    assert!(mix.is_mixed());
    assert_eq!(
        mix.summary("no zone"),
        "UTC 5, +02:00 3, -05:30 1, no zone 1"
    );
}

/// One zone, or none at all, is not mixed; nor is a layout with no zone form.
#[test]
fn one_zone_or_no_zone_is_not_mixed() {
    let l = DateTimeLayout::YmdDashT;
    assert!(!zone_mix(["2020-07-01T07:35:48Z", "2020-07-02T07:35:48 UTC"], l).is_mixed());
    assert!(!zone_mix(["2020-07-01T07:35:48", "2020-07-02T07:35:48"], l).is_mixed());
    assert!(!zone_mix(["01.07.2020 07:35:48"], DateTimeLayout::DmyDotSpace).is_mixed());
}

/// Either form of a pair reads both kinds of value: a zoned one as its
/// moment in UTC plus the offset, a plain one as written.
#[test]
fn reading_a_pair_gives_the_moment_and_the_zone() {
    let r = DateTimeLayout::YmdDashSpace
        .read("2020-07-01 07:35:48 +02:00")
        .unwrap();
    assert_eq!(format_moment(r.moment), "2020-07-01 05:35:48");
    assert_eq!(r.zone.map(zone_name).as_deref(), Some("+02:00"));
    let r = DateTimeLayout::YmdDashSpaceTz
        .read("2020-07-01 07:35:48")
        .unwrap();
    assert_eq!(format_moment(r.moment), "2020-07-01 07:35:48");
    assert_eq!(r.zone, None);
    assert!(
        DateTimeLayout::DmyDotSpace
            .read("01.07.2020 07:35 UTC")
            .is_none()
    );
}

/// Zoned and zone-less values, or two zones, in one column: read as one
/// layout, reported with the zone count, never promoted.
#[test]
fn a_column_mixing_zones_is_not_promoted() {
    let v = |s: &'static str| Some(s);
    match infer_column(&[
        v("2020-07-01 07:35:48 UTC"),
        v("2020-07-01 09:35:48"),
        v("2020-07-02 08:00:00 UTC"),
    ]) {
        InferOutcome::MixedZones { mix } => {
            assert_eq!(mix.zones, vec![("UTC".to_string(), 2)]);
            assert_eq!(mix.none, 1);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        infer_column(&[v("2020-07-01 07:35:48 UTC"), v("2020-07-01 07:35:48+02:00")]),
        InferOutcome::MixedZones { .. }
    ));
}

/// One zone keeps the zone-aware layout and the zone; no zone keeps the
/// plain one. The pair never reads as ambiguous.
#[test]
fn one_zone_or_none_still_promotes_with_the_right_layout() {
    let v = |s: &'static str| Some(s);
    assert!(matches!(
        infer_column(&[v("2020-07-01 07:35:48 UTC"), v("2020-07-02 08:00:00 UTC")]),
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashSpaceTz, Some(_))
    ));
    assert!(matches!(
        infer_column(&[v("2020-07-01 07:35:48"), v("2020-07-02 08:00:00")]),
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashSpace, None)
    ));
}

/// A column whose values all say `+02:00` keeps the clock as written and
/// names `+02:00` in its type; a plain column stays zone-less.
#[test]
fn one_offset_keeps_its_clock_and_zone() {
    let values = ["2020-07-01 09:35:48 +02:00", "2020-07-02 10:00:00+02:00"];
    let strings: Vec<Option<&str>> = values.iter().map(|s| Some(*s)).collect();
    let (layout, zone) = match infer_column(&strings) {
        InferOutcome::PromotedDateTime(l, zone) => (l, zone),
        other => panic!("expected a promotion, got {other:?}"),
    };
    let mut t = table(values.to_vec());
    apply_datetime(&mut t, 0, layout, zone);
    assert_eq!(
        t.columns[0].data_type,
        r#"Timestamp(Microsecond, Some("+02:00"))"#
    );
    assert_eq!(
        t.rows[0][0],
        CellValue::DateTime("2020-07-01 09:35:48".into())
    );
    assert_eq!(
        t.rows[1][0],
        CellValue::DateTime("2020-07-02 10:00:00".into())
    );
    assert_eq!(
        crate::data::timestamp_timezone(&t.columns[0].data_type),
        Some("+02:00")
    );
    // A later value in another zone is given as the clock in this one.
    assert_eq!(
        datetime_cell(
            &CellValue::String("2020-07-03 07:00:00 UTC".into()),
            layout,
            zone
        ),
        Some(CellValue::DateTime("2020-07-03 09:00:00".into()))
    );
}

fn text_column(cells: Vec<CellValue>) -> DataTable {
    DataTable {
        columns: vec![ColumnInfo {
            name: "d".to_string(),
            data_type: "Utf8".to_string(),
        }],
        rows: cells.into_iter().map(|c| vec![c]).collect(),
        ..DataTable::empty()
    }
}

/// The CSV reader types each cell alone, so one text column holds String
/// (`UTC`), DateTime (`+02:00`, no zone) cells. They read as one column.
#[test]
fn a_text_column_holding_typed_date_cells_is_read_as_text() {
    let table = text_column(vec![
        CellValue::String("2020-07-01 07:35:48 UTC".into()),
        CellValue::DateTime("2020-07-01 09:35:48 +02:00".into()),
        CellValue::DateTime("2020-07-01 08:02:15".into()),
    ]);
    assert!(column_is_candidate(&table, 0));
    assert!(column_looks_like_dates(&table, 0));
    let strings = collect_column_strings(&table, 0);
    assert_eq!(strings.len(), 3);
    assert!(matches!(
        infer_column(&strings),
        InferOutcome::MixedZones { .. }
    ));

    let mut plain = text_column(vec![
        CellValue::String("2020-07-01 07:35:48".into()),
        CellValue::DateTime("2020-07-01 08:02:15".into()),
    ]);
    let strings = collect_column_strings(&plain, 0);
    assert!(matches!(
        infer_column(&strings),
        InferOutcome::PromotedDateTime(DateTimeLayout::YmdDashSpace, None)
    ));
    apply_datetime(&mut plain, 0, DateTimeLayout::YmdDashSpace, None);
    assert_eq!(plain.columns[0].data_type, DATETIME_TYPE);
    assert!(
        plain
            .rows
            .iter()
            .all(|r| matches!(&r[0], CellValue::DateTime(s) if s.len() == 19 && s.contains(' ')))
    );
    assert_eq!(
        datetime_cell(
            &CellValue::DateTime("not a date".into()),
            DateTimeLayout::YmdDashSpace,
            None
        ),
        Some(CellValue::Null)
    );
}

#[test]
fn a_near_miss_lists_only_values_no_form_of_the_layout_reads() {
    let mut values: Vec<String> = (0..600)
        .map(|i| format!("2020-07-01 07:{:02}:00 UTC", i % 60))
        .collect();
    values.extend((0..390).map(|i| format!("2020-07-02 08:{:02}:00", i % 60)));
    values.extend((0..10).map(|i| format!("garbage {i}")));
    let refs: Vec<Option<&str>> = values.iter().map(|s| Some(s.as_str())).collect();
    match infer_column(&refs) {
        InferOutcome::Failed {
            parsed, failures, ..
        } => {
            assert_eq!(parsed, 990);
            assert!(
                failures.iter().all(|f| f.starts_with("garbage")),
                "{failures:?}"
            );
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// A zoned column's cells are clocks in its zone. A writer that reads a
/// bare clock as UTC (a server, a database file) gets the moment instead.
#[test]
fn a_zoned_cell_goes_out_as_its_clock_in_utc() {
    let dt = |s: &str| CellValue::DateTime(s.into());
    let at = |cell: &str, zone: &str| utc_cell(&dt(cell), &datetime_type(Some(zone)));
    assert_eq!(
        at("2020-07-01 09:35:48", "+02:00"),
        Some(dt("2020-07-01 07:35:48"))
    );
    assert_eq!(
        at("2020-07-01 02:35:48", "-05:00"),
        Some(dt("2020-07-01 07:35:48"))
    );
    assert_eq!(
        at("2020-01-15 10:00:00.25", "Europe/Berlin"),
        Some(dt("2020-01-15 09:00:00.250")),
        "winter time, fraction kept"
    );
    assert_eq!(at("2020-07-01 07:35:48", "UTC"), None, "already UTC");
    assert_eq!(at("not a date", "+02:00"), None);
    assert_eq!(utc_cell(&dt("2020-07-01 09:35:48"), DATETIME_TYPE), None);
    assert_eq!(
        utc_cell(
            &CellValue::String("2020-07-01 09:35:48".into()),
            &datetime_type(Some("+02:00"))
        ),
        None,
        "text left as text is not a date"
    );
}

#[test]
fn zones_to_utc_moves_each_zoned_column_and_leaves_the_rest() {
    let dt = |s: &str| CellValue::DateTime(s.into());
    let mut t = DataTable {
        columns: vec![
            ColumnInfo {
                name: "zoned".into(),
                data_type: datetime_type(Some("+02:00")),
            },
            ColumnInfo {
                name: "plain".into(),
                data_type: DATETIME_TYPE.into(),
            },
        ],
        rows: vec![
            vec![dt("2020-07-01 09:35:48"), dt("2020-07-01 09:35:48")],
            vec![CellValue::Null, CellValue::Null],
        ],
        ..DataTable::empty()
    };
    // Text from a CSV that names its own zone, in a column that names none.
    t.rows
        .push(vec![CellValue::Null, dt("2020-07-01T09:35:48+02:00")]);
    zones_to_utc(&mut t);
    assert_eq!(t.rows[2][1], dt("2020-07-01 07:35:48"));
    assert_eq!(t.columns[0].data_type, datetime_type(Some("UTC")));
    assert_eq!(t.rows[0][0], dt("2020-07-01 07:35:48"));
    assert_eq!(t.rows[1][0], CellValue::Null);
    assert_eq!(t.columns[1].data_type, DATETIME_TYPE);
    assert_eq!(t.rows[0][1], dt("2020-07-01 09:35:48"));
}

/// A cell can name its own zone (the CSV reader keeps the text it read). Its
/// moment is then known, whatever the column says.
#[test]
fn a_cell_naming_its_own_zone_goes_out_as_its_moment() {
    let dt = |s: &str| CellValue::DateTime(s.into());
    for text in [
        "2020-07-01T09:35:48+02:00",
        "2020-07-01 02:35:48-0500",
        "2020-07-01T07:35:48Z",
        "2020-07-01 07:35:48 UTC",
    ] {
        for data_type in [DATETIME_TYPE.to_string(), datetime_type(Some("-05:00"))] {
            assert_eq!(
                utc_cell(&dt(text), &data_type),
                Some(dt("2020-07-01 07:35:48")),
                "{text} in {data_type}"
            );
        }
    }
    assert_eq!(
        utc_cell(&dt("2020-07-01T09:35:48.25+02:00"), DATETIME_TYPE),
        Some(dt("2020-07-01 07:35:48.250"))
    );
    assert_eq!(
        utc_cell(&dt("2020-07-01 07:35:48 CET"), DATETIME_TYPE),
        None
    );
}

const UTC: &str = "Timestamp(Microsecond, Some(\"UTC\"))";
const BERLIN: &str = "Timestamp(µs, \"Europe/Berlin\")";

fn clocks(data_type: &str, values: &[&str]) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "at".into(),
        data_type: data_type.into(),
    }];
    t.rows = values
        .iter()
        .map(|v| vec![CellValue::DateTime((*v).into())])
        .collect();
    t
}

/// A cell holds the clock in its column's zone, and only the type changed: harmonise
/// wrote 09:00 in Berlin as 09:00 UTC, two hours off.
#[test]
fn a_column_given_another_zone_keeps_its_moments() {
    let mut t = clocks(BERLIN, &["2024-07-01 09:00:00.000", "2024-01-01 09:00:00"]);
    assert!(t.convert_column(0, UTC));
    assert_eq!(
        t.rows[0][0],
        CellValue::DateTime("2024-07-01 07:00:00".into())
    );
    assert_eq!(
        t.rows[1][0],
        CellValue::DateTime("2024-01-01 08:00:00".into())
    );
    assert!(t.convert_column(0, BERLIN));
    assert_eq!(
        t.rows[0][0],
        CellValue::DateTime("2024-07-01 09:00:00".into())
    );
    t.undo();
    t.undo();
    assert_eq!(
        t.rows[0][0],
        CellValue::DateTime("2024-07-01 09:00:00.000".into())
    );
    assert_eq!(t.columns[0].data_type, BERLIN);

    // A cell that names its own zone is its own moment; one nobody placed counts as UTC.
    let mut t = clocks(
        DATETIME_TYPE,
        &["2024-07-01T09:00:00+02:00", "2024-07-01 09:00:00"],
    );
    assert!(t.convert_column(0, UTC));
    assert_eq!(
        t.rows[0][0],
        CellValue::DateTime("2024-07-01 07:00:00".into())
    );
    assert_eq!(
        t.rows[1][0],
        CellValue::DateTime("2024-07-01 09:00:00".into())
    );
}

#[test]
fn one_clock_only_where_zones_differ() {
    use std::borrow::Cow;
    let group = [vec![(0, 0), (1, 0), (2, 0)]];
    let utc = clocks(UTC, &["2024-07-01 07:00:00"]);
    let berlin = clocks(BERLIN, &["2024-07-01 09:00:00.000"]);
    let csv = clocks(DATETIME_TYPE, &["2024-07-01T08:00:00+01:00"]);
    let plain = clocks(DATETIME_TYPE, &["2024-07-01 07:00:00"]);

    for table in on_one_clock(&[&utc, &berlin, &csv], &group).iter() {
        let cell = table.get(0, 0).map(crate::data::value_text);
        assert_eq!(cell.as_deref(), Some("2024-07-01 07:00:00"));
    }
    // One zone, or nobody saying which: nothing is copied, nothing moves.
    let same = on_one_clock(&[&berlin, &berlin, &plain], &group);
    assert!(same.iter().all(|t| matches!(t, Cow::Borrowed(_))));
    let none = on_one_clock(&[&csv, &plain, &csv], &group);
    assert!(none.iter().all(|t| matches!(t, Cow::Borrowed(_))));
}

/// A long column is checked on every core: a cell naming its own zone in
/// the very last row still puts the group on one clock.
#[test]
fn a_zone_in_the_last_row_of_a_long_column_is_found() {
    use std::borrow::Cow;
    let group = [vec![(0, 0), (1, 0)]];
    let berlin = clocks(BERLIN, &["2024-07-01 09:00:00"]);
    let mut values = vec!["2024-07-01 09:00:00"; 70_000];
    let plain = clocks(BERLIN, &values);
    let same = on_one_clock(&[&berlin, &plain], &group);
    assert!(same.iter().all(|t| matches!(t, Cow::Borrowed(_))));
    *values.last_mut().unwrap() = "2024-07-01T09:00:00+01:00";
    let own = clocks(BERLIN, &values);
    let moved = on_one_clock(&[&berlin, &own], &group);
    assert!(matches!(moved[1], Cow::Owned(_)));
    let last = moved[1].get(69_999, 0).map(crate::data::value_text);
    assert_eq!(last.as_deref(), Some("2024-07-01 08:00:00"));
}

/// The hour Berlin puts back on 27 October 2024 shows 02:30 twice. Each keeps
/// its offset, and each comes back as its own moment.
#[test]
fn a_clock_shown_twice_keeps_its_offset() {
    let utc = |h, m| {
        chrono::NaiveDate::from_ymd_opt(2024, 10, 27)
            .unwrap()
            .and_hms_opt(h, m, 0)
            .unwrap()
    };
    let first = clock_text_in(utc(0, 30), "Europe/Berlin");
    let second = clock_text_in(utc(1, 30), "Europe/Berlin");
    assert_eq!(first, "2024-10-27 02:30:00+02:00");
    assert_eq!(second, "2024-10-27 02:30:00+01:00");
    // Outside the doubled hour, and in a fixed zone, the clock stands alone.
    assert_eq!(
        clock_text_in(utc(2, 30), "Europe/Berlin"),
        "2024-10-27 03:30:00"
    );
    assert_eq!(clock_text_in(utc(1, 30), "+01:00"), "2024-10-27 02:30:00");
    let back = |s: &str| {
        utc_cell(
            &CellValue::DateTime(s.into()),
            "Timestamp(Microsecond, Some(\"Europe/Berlin\"))",
        )
    };
    assert_eq!(
        back(&first),
        Some(CellValue::DateTime("2024-10-27 00:30:00".into()))
    );
    assert_eq!(
        back(&second),
        Some(CellValue::DateTime("2024-10-27 01:30:00".into()))
    );
}
