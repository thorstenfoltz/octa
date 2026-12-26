use super::*;
use sas7bdat::SasTime;

#[test]
fn sas_time_is_a_duration_that_narrows_to_time() {
    let cell = |s| {
        let time = SasTime {
            seconds_since_midnight: s,
        };
        sas_cell_to_octa(&SasCell::Time(time), LogicalType::Time)
    };
    assert_eq!(cell(3_661), CellValue::Duration(3_661_000_000_000));
    assert_eq!(logical_type_name(LogicalType::Time), "Duration(s)");

    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "t".into(),
        data_type: "Duration(s)".into(),
    }];
    t.rows = vec![vec![cell(3_661)], vec![CellValue::Null]];
    narrow_time_columns(&mut t);
    assert_eq!(t.rows[0][0], CellValue::Time(3_661_000_000_000));

    // Past a day it stays an amount of time.
    t.rows = vec![vec![cell(90_000)]];
    narrow_time_columns(&mut t);
    assert_eq!(t.rows[0][0], CellValue::Duration(90_000_000_000_000));
}

/// SAS transport, QVD and RDS showed whole seconds whatever the file held.
#[test]
fn a_moment_keeps_its_fraction() {
    let text = |secs, per_second| moment_cell(secs, per_second).to_string();
    assert_eq!(text(0.0, 1_000), "1970-01-01 00:00:00");
    assert_eq!(text(-1.5, 1_000), "1969-12-31 23:59:58.500");
    assert_eq!(
        text(1_704_112_496.123456, 1_000_000),
        "2024-01-01 12:34:56.123456"
    );
    // A day fraction lands a hair beside the second it stands for.
    let noon_and_a_second = (45_292.0 + 43_201.0 / 86_400.0 - 25_569.0) * 86_400.0;
    assert_eq!(text(noon_and_a_second, 1_000), "2024-01-01 12:00:01");
}

/// The library hands a date or time that is no whole number over as the count SAS
/// stores, so `2016-02-29 23:59:59.123456` was shown as 1772409599.123456.
#[test]
fn a_fraction_does_not_turn_a_moment_into_a_number() {
    let cell = |v, kind| sas_cell_to_octa(&SasCell::Float64(v), kind);
    for (count, text) in [
        (1_772_409_599.123_456, "2016-02-29 23:59:59.123456"),
        (-0.5, "1959-12-31 23:59:59.500"),
        (253_717_747_199.999, "9999-12-29 23:59:59.999"),
        (9_538_991_236.854_774, "2262-04-11 23:47:16.854774"),
    ] {
        assert_eq!(
            cell(count, LogicalType::DateTime),
            CellValue::DateTime(text.into())
        );
    }
    // A date with part of a day is that day, before 1960 too.
    for (days, text) in [(20_513.75, "2016-02-29"), (-0.25, "1959-12-31")] {
        assert_eq!(cell(days, LogicalType::Date), CellValue::Date(text.into()));
    }
    assert_eq!(
        cell(3_661.25, LogicalType::Time),
        CellValue::Duration(3_661_250_000_000)
    );
    assert_eq!(cell(1.5, LogicalType::Float), CellValue::Float(1.5));
}
