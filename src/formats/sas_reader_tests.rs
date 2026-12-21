use super::*;
use sas7bdat::SasTime;

#[test]
fn sas_time_is_a_duration_that_narrows_to_time() {
    let cell = |s| {
        sas_cell_to_octa(&SasCell::Time(SasTime {
            seconds_since_midnight: s,
        }))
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
