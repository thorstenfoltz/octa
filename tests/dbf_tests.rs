//! Tests for the DBF (dBase) reader/writer.

mod common;

use common::{ensure_fixtures, fixture_path};
use octa::data::CellValue;
use octa::formats::FormatRegistry;

#[test]
fn dbf_reader_resolves_via_extension() {
    let registry = FormatRegistry::new();
    let dummy = std::path::Path::new("data.dbf");
    let reader = registry.reader_for_path(dummy).expect("reader for dbf");
    assert_eq!(reader.name(), "DBF");
    assert!(reader.supports_write());
}

#[test]
fn dbf_extensions_listed_under_registry() {
    let registry = FormatRegistry::new();
    assert!(registry.all_extensions().iter().any(|e| e == "dbf"));
}

#[test]
fn dbf_round_trip_via_write_then_read() {
    ensure_fixtures();
    let registry = FormatRegistry::new();
    let path = fixture_path("sample.dbf");
    let reader = registry.reader_for_path(&path).unwrap();
    let table = reader.read_file(&path).expect("read sample.dbf");

    // Three columns from the sample fixture: id (Int64 -> Numeric), name
    // (Utf8 -> Character), active (Boolean -> Logical). Column count and
    // ordering must match what we wrote.
    assert_eq!(table.columns.len(), 3);
    assert_eq!(table.columns[0].name, "id");
    assert_eq!(table.columns[1].name, "name");
    assert_eq!(table.columns[2].name, "active");

    // After write/read round-trip, the names round-trip; numeric goes Float
    // because dBase Numeric is stored as ASCII.
    assert_eq!(table.rows.len(), 3);
    match &table.rows[0][1] {
        CellValue::String(s) => assert_eq!(s, "Alice"),
        other => panic!("expected name string, got {:?}", other),
    }
    match &table.rows[0][2] {
        CellValue::Bool(b) => assert!(*b),
        other => panic!("expected boolean true, got {:?}", other),
    }
}

#[test]
fn dbf_reads_real_world_stations_fixture() {
    // `stations.dbf` is the dBase 0.7 crate's own test fixture, downloaded
    // from upstream (`tmontaigu/dbase-rs`) and committed locally.
    let path = fixture_path("stations.dbf");
    if !path.exists() {
        return;
    }
    let registry = FormatRegistry::new();
    let reader = registry.reader_for_path(&path).unwrap();
    let table = reader.read_file(&path).expect("read stations.dbf");
    assert_eq!(table.columns.len(), 4);
    assert!(table.rows.len() >= 80);
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["name", "marker-col", "marker-sym", "line"]);
    match &table.rows[0][0] {
        CellValue::String(s) => assert_eq!(s, "Van Dorn Street"),
        other => panic!("expected first station name, got {:?}", other),
    }
}

#[test]
fn dbf_writer_rejects_binary_columns() {
    use octa::data::{ColumnInfo, DataTable};

    let table = DataTable {
        columns: vec![ColumnInfo {
            name: "blob".into(),
            data_type: "Binary".into(),
        }],
        rows: vec![vec![CellValue::Binary(vec![1, 2, 3])]],
        ..DataTable::empty()
    };

    let registry = FormatRegistry::new();
    let dummy = std::path::Path::new("dummy.dbf");
    let reader = registry.reader_for_path(dummy).unwrap();
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let err = reader.write_file(tmp.path(), &table).unwrap_err();
    let msg = format!("{err}");
    assert!(
        msg.contains("Binary"),
        "expected Binary rejection error, got: {msg}"
    );
}

/// A date column has to survive the write.
///
/// The header field and the value written into it are decided in two different
/// places, and they disagreed: the header matched the literal type name
/// `"Date"` while the value came from the `CellValue` variant. Octa's own date
/// inference spells the column `Date32`, so any table whose dates were
/// inferred on load declared a Character field, wrote a Date into it, and was
/// refused by `dbase` with "The types are not compatible".
#[test]
fn dbf_writes_a_date_column_whatever_the_type_name_is_spelled() {
    use octa::data::{ColumnInfo, DataTable};

    for spelling in ["Date", "Date32", "Date64"] {
        let mut table = DataTable::empty();
        table.columns = vec![
            ColumnInfo {
                name: "id".to_string(),
                data_type: "Int32".to_string(),
            },
            ColumnInfo {
                name: "released".to_string(),
                data_type: spelling.to_string(),
            },
        ];
        table.rows = vec![
            vec![CellValue::Int(1), CellValue::Date("2024-01-15".to_string())],
            vec![CellValue::Int(2), CellValue::Null],
        ];

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dates.dbf");
        let registry = FormatRegistry::new();
        let reader = registry.reader_by_name("DBF").expect("DBF reader");
        reader
            .write_file(&path, &table)
            .unwrap_or_else(|e| panic!("writing a '{spelling}' column: {e:#}"));

        let back = reader.read_file(&path).unwrap();
        assert_eq!(
            back.columns[1].data_type, "Date32",
            "'{spelling}' must land in a real DBF date field"
        );
        assert_eq!(
            back.get(0, 1),
            Some(&CellValue::Date("2024-01-15".to_string()))
        );
        assert_eq!(back.get(1, 1), Some(&CellValue::Null));
    }
}

/// A one-field (`NAME`, C 30) dBase III file with `mark` as its code page
/// byte and `rows` already encoded.
fn legacy_dbf(mark: u8, rows: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![0x03, 126, 12, 6];
    out.extend((rows.len() as u32).to_le_bytes());
    out.extend(65u16.to_le_bytes()); // header: 32 + one 32-byte field + 0x0D
    out.extend(31u16.to_le_bytes()); // record: deletion flag + 30
    out.extend([0u8; 17]);
    out.push(mark);
    out.extend([0u8; 2]);
    let mut field = b"NAME".to_vec();
    field.resize(11, 0);
    field.push(b'C');
    field.extend([0u8; 4]);
    field.extend([30, 0]);
    field.extend([0u8; 14]);
    out.extend(field);
    out.push(0x0D);
    for row in rows {
        let mut rec = vec![b' '];
        rec.extend_from_slice(row);
        rec.resize(31, b' ');
        out.extend(rec);
    }
    out.push(0x1A);
    out
}

fn read_names(bytes: &[u8], cpg: Option<&str>) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.dbf");
    std::fs::write(&path, bytes).unwrap();
    if let Some(label) = cpg {
        std::fs::write(dir.path().join("legacy.cpg"), label).unwrap();
    }
    let registry = FormatRegistry::new();
    let table = registry
        .reader_by_name("DBF")
        .unwrap()
        .read_file(&path)
        .unwrap_or_else(|e| panic!("{e:#}"));
    (0..table.row_count())
        .map(|r| table.get(r, 0).unwrap().to_string())
        .collect()
}

/// DBF files are rarely UTF-8: the header's code page byte names the set,
/// and Windows (0x03, 0x57 "ANSI") and DOS (0x01, 0x02) sets must read as
/// letters. Code pages 0x01-0x03 used to refuse the file outright.
#[test]
fn a_dbf_reads_in_the_code_page_its_header_names() {
    let w1252: &[&[u8]] = &[b"M\xFCller", b"Gr\xFC\xDFe"];
    assert_eq!(
        read_names(&legacy_dbf(0x03, w1252), None),
        ["Müller", "Grüße"]
    );
    let dos850: &[&[u8]] = &[b"M\x81ller", b"Gr\x81\xE1e"];
    assert_eq!(
        read_names(&legacy_dbf(0x02, dos850), None),
        ["Müller", "Grüße"]
    );
    let dos437: &[&[u8]] = &[b"M\x81ller", b"Caf\x82"];
    assert_eq!(
        read_names(&legacy_dbf(0x01, dos437), None),
        ["Müller", "Café"]
    );
    let cyrillic: &[&[u8]] = &[b"\xCC\xEE\xF1\xEA\xE2\xE0"];
    assert_eq!(read_names(&legacy_dbf(0xC9, cyrillic), None), ["Москва"]);
}

/// No code page byte (0x00) or ESRI's 0x57 says nothing: UTF-8 stays UTF-8
/// (Octa and QGIS write it so), anything else is guessed from the records.
#[test]
fn a_dbf_without_a_code_page_is_told_by_its_bytes() {
    let w1252: &[&[u8]] = &[b"M\xFCller", b"Gr\xFC\xDFe aus K\xF6ln"];
    assert_eq!(
        read_names(&legacy_dbf(0x00, w1252), None),
        ["Müller", "Grüße aus Köln"]
    );
    assert_eq!(
        read_names(&legacy_dbf(0x57, w1252), None),
        ["Müller", "Grüße aus Köln"]
    );
    let utf8: &[&[u8]] = &["Müller".as_bytes(), "Łódź 東京".as_bytes()];
    assert_eq!(
        read_names(&legacy_dbf(0x00, utf8), None),
        ["Müller", "Łódź 東京"]
    );
}

/// A `.cpg` beside the file (the shapefile convention) names the set and
/// wins over a guess.
#[test]
fn a_cpg_sidecar_names_the_character_set() {
    let w1251: &[&[u8]] = &[b"\xCC\xEE\xF1\xEA\xE2\xE0"];
    assert_eq!(
        read_names(&legacy_dbf(0x00, w1251), Some("1251\n")),
        ["Москва"]
    );
    let utf8: &[&[u8]] = &["Grüße".as_bytes()];
    assert_eq!(
        read_names(&legacy_dbf(0x00, utf8), Some("UTF-8")),
        ["Grüße"]
    );
}

/// A dBASE `F` field is a number written as text, like `N`. The `dbase` crate
/// parses `F` into an f32, so `1234567.891` opened as 1234567.875 and
/// `12345.67890123456` as 12345.6787109375 until 2026-12-20; dbfread, pyshp
/// and GDAL read a double. A deleted record between them is still skipped.
#[test]
fn a_float_field_keeps_the_digits_written_in_it() {
    let fields: [(&[u8], u8); 2] = [(b"FVAL", b'F'), (b"NVAL", b'N')];
    let values = ["12345.67890123456", "1234567.891", "-98765.4321", "0.1"];
    let mut out = vec![0x03, 126, 12, 6];
    out.extend((values.len() as u32 + 1).to_le_bytes());
    out.extend((32u16 + 32 * 2 + 1).to_le_bytes());
    out.extend((1u16 + 19 * 2).to_le_bytes());
    out.extend([0u8; 20]);
    for (name, kind) in fields {
        let mut field = name.to_vec();
        field.resize(11, 0);
        field.push(kind);
        field.extend([0u8; 4]);
        field.extend([19, 11]);
        field.extend([0u8; 14]);
        out.extend(field);
    }
    out.push(0x0D);
    let record = |flag: u8, v: &str| {
        let mut rec = vec![flag];
        rec.extend(format!("{v:>19}{v:>19}").into_bytes());
        rec
    };
    out.extend(record(b' ', values[0]));
    out.extend(record(b'*', "999"));
    for v in &values[1..] {
        out.extend(record(b' ', v));
    }
    out.push(0x1A);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("floats.dbf");
    std::fs::write(&path, out).unwrap();
    let table = FormatRegistry::new()
        .reader_by_name("DBF")
        .unwrap()
        .read_file(&path)
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(table.row_count(), values.len());
    for (r, v) in values.iter().enumerate() {
        let want = CellValue::Float(v.parse().unwrap());
        assert_eq!(table.get(r, 0), Some(&want), "F row {r}");
        assert_eq!(table.get(r, 1), Some(&want), "N row {r}");
    }
}
