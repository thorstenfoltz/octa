use super::*;
use crate::data::retype::{ZoneOptions, ZonelessAs};
use crate::data::{CellValue, ColumnInfo};

#[test]
fn zone_choices_round_trip_and_defaults_stay_out_of_the_file() {
    let plain = ChangeType::new("t".into(), TargetType::DateTime, false);
    let text = toml::to_string(&plain).unwrap();
    assert!(
        !text.contains("zoneless") && !text.contains("keep_zone"),
        "{text}"
    );
    let zoned = plain.clone().with_zones(ZoneOptions {
        zoneless: ZonelessAs::Zone(chrono_tz::Europe::Berlin),
        keep_zone: true,
    });
    let back: ChangeType = toml::from_str(&toml::to_string(&zoned).unwrap()).unwrap();
    assert_eq!(back, zoned);
    assert_eq!(back.zoneless.as_deref(), Some("Europe/Berlin"));
}

#[test]
fn an_old_step_loads_and_a_zoned_step_replays_with_its_column() {
    let old: ChangeType = toml::from_str("column = \"t\"\nto = \"datetime\"\n").unwrap();
    assert_eq!((old.zoneless.as_deref(), old.keep_zone), (None, false));

    let step: ChangeType =
        toml::from_str("column = \"t\"\nto = \"datetime\"\nzoneless = \"utc\"\nkeep_zone = true\n")
            .unwrap();
    let mut table = DataTable {
        columns: vec![ColumnInfo {
            name: "t".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![
            vec![CellValue::String("2020-07-01 07:35:48 UTC".into())],
            vec![CellValue::String("2020-07-01 09:35:48".into())],
        ],
        ..DataTable::empty()
    };
    step.apply(&mut table).unwrap();
    assert_eq!(table.columns[1].name, "t_zone");
    assert_eq!(
        table.get(1, 0),
        Some(&CellValue::DateTime("2020-07-01 09:35:48".into()))
    );
}

#[test]
fn an_unknown_zone_is_refused_by_name() {
    let step: ChangeType =
        toml::from_str("column = \"t\"\nto = \"datetime\"\nzoneless = \"Mars/Olympus\"\n").unwrap();
    let mut table = DataTable {
        columns: vec![ColumnInfo {
            name: "t".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![vec![CellValue::String("2020-07-01 07:35:48".into())]],
        ..DataTable::empty()
    };
    let err = format!("{:#}", step.apply(&mut table).unwrap_err());
    assert!(err.contains("Mars/Olympus"), "{err}");
}

fn utc_plus_plain() -> DataTable {
    DataTable {
        columns: vec![ColumnInfo {
            name: "t".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![
            vec![CellValue::String("2020-07-01 07:35:48 UTC".into())],
            vec![CellValue::String("2020-07-01 09:35:48".into())],
        ],
        ..DataTable::empty()
    }
}

#[test]
fn a_step_without_zoneless_refuses_a_column_it_would_half_empty() {
    let step = ChangeType::new("t".into(), TargetType::DateTime, false);
    let mut table = utc_plus_plain();
    let before = table.rows.clone();
    let err = format!("{:#}", step.apply(&mut table).unwrap_err());
    assert!(err.contains("zoneless") && err.contains("`t`"), "{err}");
    assert!(err.contains("UTC 1") && err.contains("no zone 1"), "{err}");
    assert_eq!(table.rows, before);
    assert_eq!(table.columns[0].data_type, "Utf8");
}

#[test]
fn zoneless_text_converts_the_zoned_value_and_keeps_the_plain_one() {
    let step: ChangeType =
        toml::from_str("column = \"t\"\nto = \"datetime\"\nzoneless = \"text\"\n").unwrap();
    let mut table = utc_plus_plain();
    step.apply(&mut table).unwrap();
    assert_eq!(
        table.get(0, 0),
        Some(&CellValue::DateTime("2020-07-01 07:35:48".into()))
    );
    assert_eq!(
        table.get(1, 0),
        Some(&CellValue::String("2020-07-01 09:35:48".into()))
    );
}

#[test]
fn with_zones_writes_text_so_a_recorded_step_replays() {
    let step =
        ChangeType::new("t".into(), TargetType::DateTime, false).with_zones(ZoneOptions::default());
    assert_eq!(step.zoneless.as_deref(), Some("text"));
    let mut table = utc_plus_plain();
    step.apply(&mut table).unwrap();
}

#[test]
fn several_zones_and_no_zoneless_value_convert_without_a_key() {
    let step = ChangeType::new("t".into(), TargetType::DateTime, false);
    let mut table = utc_plus_plain();
    table.rows[1][0] = CellValue::String("2020-07-01 09:35:48 +02:00".into());
    step.apply(&mut table).unwrap();
    assert_eq!(
        table.get(1, 0),
        Some(&CellValue::DateTime("2020-07-01 07:35:48".into()))
    );
}

#[test]
fn a_leading_zero_stops_the_replay_by_name() {
    let mut table = DataTable {
        columns: vec![ColumnInfo {
            name: "zip".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![vec![CellValue::String("01067".into())]],
        ..DataTable::empty()
    };
    let step = ChangeType::new("zip".into(), TargetType::Integer, false);
    let err = step.apply(&mut table).unwrap_err().to_string();
    assert!(err.contains("zip") && err.contains("01067"), "{err}");
    assert_eq!(table.rows[0][0], CellValue::String("01067".into()));
}
