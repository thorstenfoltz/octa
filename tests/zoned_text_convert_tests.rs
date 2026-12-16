//! A CSV date and time written with a `T`, a fraction or an offset is typed
//! `DateTime` holding its original text; every typed writer must read it, not
//! write NULL and report success.
use octa::data::CellValue;
use octa::formats::FormatReader;
use octa::formats::arrow_ipc_reader::ArrowIpcReader;
use octa::formats::csv_reader::CsvReader;
use octa::formats::parquet_reader::ParquetReader;

fn check(back: &octa::data::DataTable) {
    let got: Vec<String> = (0..back.row_count())
        .map(|r| match back.get(r, 0) {
            Some(CellValue::DateTime(s)) => s.clone(),
            other => panic!("row {r} is not filled: {other:?}"),
        })
        .collect();
    assert_eq!(
        got,
        [
            "2024-01-15 10:00:00.000",
            "2024-01-15 10:00:00.500",
            "2024-01-15 09:00:00.000",
            "2024-01-15 10:00:00.000",
        ],
        "the offset row is its UTC moment"
    );
}

#[test]
fn iso_t_fraction_and_offset_text_converts_filled() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("t.csv");
    std::fs::write(
        &csv,
        "t\n2024-01-15T10:00:00\n2024-01-15T10:00:00.5\n2024-01-15 10:00:00+01:00\n2024-01-15T10:00:00Z\n",
    )
    .unwrap();
    let table = CsvReader.read_file(&csv).unwrap();
    assert!(matches!(table.get(2, 0), Some(CellValue::DateTime(_))));

    let pq = dir.path().join("t.parquet");
    ParquetReader.write_file(&pq, &table).unwrap();
    check(&ParquetReader.read_file(&pq).unwrap());

    let ipc = dir.path().join("t.arrow");
    ArrowIpcReader.write_file(&ipc, &table).unwrap();
    check(&ArrowIpcReader.read_file(&ipc).unwrap());
}

/// The instant Parquet stores for row `row` of column 0, and the zone its
/// type names.
fn stored_instant(path: &std::path::Path, row: usize) -> (i64, Option<String>) {
    use arrow::array::{Array, TimestampMicrosecondArray};
    let file = std::fs::File::open(path).unwrap();
    let mut reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
        .unwrap()
        .build()
        .unwrap();
    let batch = reader.next().unwrap().unwrap();
    let column = batch
        .column(0)
        .as_any()
        .downcast_ref::<TimestampMicrosecondArray>()
        .expect("a microsecond timestamp");
    let zone = match column.data_type() {
        arrow::datatypes::DataType::Timestamp(_, zone) => zone.as_deref().map(String::from),
        _ => None,
    };
    (column.value(row), zone)
}

/// A column converted by Change type keeps its zone through Parquet and
/// Arrow IPC: the file holds the right instant, and the zone and the clock
/// come back.
#[test]
fn a_converted_zoned_column_round_trips_with_its_zone() {
    use octa::data::retype::{Strictness, TargetType, apply_retype_with};
    use octa::data::{ColumnInfo, DataTable};
    let moment = chrono::DateTime::parse_from_rfc3339("2020-07-01T07:35:48Z")
        .unwrap()
        .timestamp_micros();
    for (text, zone, clock) in [
        ("2020-07-01 07:35:48 UTC", "UTC", "2020-07-01 07:35:48"),
        (
            "2020-07-01 09:35:48 +02:00",
            "+02:00",
            "2020-07-01 09:35:48",
        ),
    ] {
        let mut table = DataTable::empty();
        table.columns = vec![ColumnInfo {
            name: "t".into(),
            data_type: "Utf8".into(),
        }];
        table.rows = vec![vec![CellValue::String(text.into())]];
        apply_retype_with(&mut table, 0, TargetType::DateTime, Strictness::Strict);
        let ty = format!("Timestamp(Microsecond, Some({zone:?}))");
        assert_eq!(table.columns[0].data_type, ty);

        let dir = tempfile::tempdir().unwrap();
        let pq = dir.path().join("t.parquet");
        ParquetReader.write_file(&pq, &table).unwrap();
        assert_eq!(
            stored_instant(&pq, 0),
            (moment, Some(zone.to_string())),
            "{zone}"
        );
        let ipc = dir.path().join("t.arrow");
        ArrowIpcReader.write_file(&ipc, &table).unwrap();
        for back in [
            ParquetReader.read_file(&pq).unwrap(),
            ArrowIpcReader.read_file(&ipc).unwrap(),
        ] {
            assert!(
                octa::data::timestamp_timezone(&back.columns[0].data_type) == Some(zone),
                "{zone}: {}",
                back.columns[0].data_type
            );
            match back.get(0, 0) {
                Some(CellValue::DateTime(s)) => assert!(s.starts_with(clock), "{zone}: {s}"),
                other => panic!("{zone}: {other:?}"),
            }
        }
    }
}
