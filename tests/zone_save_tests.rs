//! Which formats hold a time zone: written and read back, never assumed.

use octa::data::{CellValue, ColumnInfo, DataTable, timestamp_timezone, zone_save};
use octa::formats::{FormatReader, FormatRegistry};

fn zoned() -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "pickup".into(),
                data_type: octa::data::date_infer::datetime_type(Some("UTC")),
            },
            ColumnInfo {
                name: "fare".into(),
                data_type: "Float64".into(),
            },
        ],
        rows: vec![
            vec![
                CellValue::DateTime("2020-07-01 07:35:48".into()),
                CellValue::Float(5.6),
            ],
            vec![CellValue::Null, CellValue::Float(0.5)],
        ],
        ..DataTable::empty()
    }
}

/// Every writer that takes a new file, with the ending it writes.
/// Lance downloads DuckDB's extension, so its own live tests cover it; the
/// database files are written over, never created.
fn writers(registry: &FormatRegistry) -> Vec<(&dyn FormatReader, String)> {
    registry
        .save_choices()
        .into_iter()
        .filter_map(|c| Some((registry.reader_by_name(c.reader)?, c.ext().to_string())))
        .filter(|(r, _)| !r.writes_a_folder() && !r.writes_in_place())
        .collect()
}

/// So a format added later has to say.
#[test]
fn a_format_keeps_zones_exactly_when_it_says_so() {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let mut kept = Vec::new();
    let mut lost = Vec::new();
    let mut wrong = Vec::new();
    for (reader, ext) in writers(&registry) {
        // A notebook takes its own cells back and nothing else.
        if reader.name() == "Jupyter Notebook" {
            continue;
        }
        let path = dir
            .path()
            .join(format!("{}.{ext}", reader.name().replace(' ', "_")));
        if let Err(e) = reader.write_file(&path, &zoned()) {
            panic!("{}: {e:#}", reader.name());
        }
        let back = reader.read_file(&path).unwrap();
        let has_zone = back
            .columns
            .iter()
            .any(|c| timestamp_timezone(&c.data_type) == Some("UTC"));
        if has_zone != reader.keeps_time_zones() {
            wrong.push(reader.name());
        }
        if has_zone { &mut kept } else { &mut lost }.push(reader.name());
    }
    assert!(wrong.is_empty(), "say it wrong: {wrong:?}");
    assert!(kept.contains(&"Parquet"), "{kept:?}");
    assert!(lost.contains(&"CSV") && lost.contains(&"Excel"), "{lost:?}");
    println!("kept {kept:?}\nlost {lost:?}");
}

/// The two ways that keep the zone, through every format that has no place
/// for it: the word UTC is in what Octa reads back.
#[test]
fn as_text_or_in_a_column_the_zone_reaches_every_file() {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let mut silent = Vec::new();
    for way in [zone_save::ZoneSave::Text, zone_save::ZoneSave::Column] {
        let mut table = zoned();
        zone_save::ZoneFix::new(way, vec![0], &table.columns, zone_save::ZONE_ENDING)
            .apply(&mut table);
        for (reader, ext) in writers(&registry) {
            // A notebook takes its own cells back and nothing else.
            if reader.keeps_time_zones() || reader.name() == "Jupyter Notebook" {
                continue;
            }
            let name = format!("{way:?}_{}.{ext}", reader.name().replace(' ', "_"));
            let path = dir.path().join(name);
            reader.write_file(&path, &table).unwrap();
            let back = reader.read_file(&path).unwrap();
            let said = (0..back.row_count())
                .flat_map(|r| (0..back.col_count()).map(move |c| (r, c)))
                .any(|(r, c)| {
                    back.get(r, c)
                        .is_some_and(|v| v.to_string().contains("UTC"))
                });
            if !said {
                silent.push(format!("{way:?} {}", reader.name()));
            }
        }
    }
    assert!(silent.is_empty(), "no zone in: {silent:?}");
}

/// The database files Octa writes into: a text column read as a date and time
/// in UTC, saved, opened again.
#[test]
fn a_database_file_keeps_zones_exactly_when_it_says_so() {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    for (name, file) in [("DuckDB", "a.duckdb"), ("SQLite", "a.sqlite")] {
        let path = dir.path().join(file);
        let sql = "CREATE TABLE t (id INTEGER, pickup TEXT);
                   INSERT INTO t VALUES (1, '2020-07-01 07:35:48 UTC');";
        if name == "DuckDB" {
            let c = duckdb::Connection::open(&path).unwrap();
            c.execute_batch(sql).unwrap();
        } else {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(sql).unwrap();
        }
        let reader = registry.reader_by_name(name).unwrap();
        let mut table = reader.read_file(&path).unwrap();
        let col = table
            .columns
            .iter()
            .position(|c| c.name == "pickup")
            .unwrap();
        let out = octa::data::retype::apply_retype_with(
            &mut table,
            col,
            octa::data::retype::TargetType::DateTime,
            octa::data::retype::Strictness::Mixed,
        );
        assert_eq!(out.converted, 1);
        assert_eq!(
            timestamp_timezone(&table.columns[col].data_type),
            Some("UTC")
        );
        reader
            .write_file_schema_aware(&path, &table, true, &Default::default())
            .unwrap();
        let back = reader.read_file(&path).unwrap();
        let has_zone = timestamp_timezone(&back.columns[col].data_type).is_some();
        assert_eq!(has_zone, reader.keeps_time_zones(), "{name}");
        // Whatever clock the reader shows it on, it is the same moment.
        if has_zone {
            let moment = octa::data::date_infer::utc_cell(
                back.get(0, col).unwrap(),
                &back.columns[col].data_type,
            )
            .unwrap_or_else(|| back.get(0, col).unwrap().clone());
            assert_eq!(moment, CellValue::DateTime("2020-07-01 07:35:48".into()));
        }
    }
}
