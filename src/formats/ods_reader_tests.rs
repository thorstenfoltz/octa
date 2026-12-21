//! Unit tests for [`ods_reader`](ods_reader). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;

#[test]
fn escape_xml_text_basic() {
    assert_eq!(escape_xml_text("a & b"), "a &amp; b");
    assert_eq!(escape_xml_text("<tag>"), "&lt;tag&gt;");
    assert_eq!(
        escape_xml_text("she said \"hi\""),
        "she said &quot;hi&quot;"
    );
}

#[test]
fn escape_xml_text_strips_control_chars() {
    assert_eq!(escape_xml_text("a\x01b\x02"), "ab");
    // Tab/LF/CR must survive
    assert_eq!(escape_xml_text("a\tb\nc\rd"), "a\tb\nc\rd");
}

#[test]
fn format_f64_renders_integer_form_when_exact() {
    assert_eq!(format_f64_for_attr(3.0), "3");
    assert_eq!(format_f64_for_attr(3.5), "3.5");
    assert_eq!(format_f64_for_attr(-2.0), "-2");
}

#[test]
fn ods_time_and_duration_cells_round_trip_typed() {
    let h = 3_600_000_000_000i64;
    let table = DataTable {
        columns: vec![
            ColumnInfo {
                name: "clock".into(),
                data_type: "Time64(Microsecond)".into(),
            },
            ColumnInfo {
                name: "worked".into(),
                data_type: "Duration(Microsecond)".into(),
            },
        ],
        rows: vec![
            vec![CellValue::Time(14 * h + h / 2), CellValue::Duration(30 * h)],
            vec![CellValue::Time(h), CellValue::Duration(-h)],
        ],
        ..DataTable::empty()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.ods");
    OdsReader.write_file(&path, &table).unwrap();
    let back = OdsReader.read_file(&path).unwrap();
    assert_eq!(back.rows[0][0], CellValue::Time(14 * h + h / 2));
    assert_eq!(back.rows[0][1], CellValue::Duration(30 * h));
    assert_eq!(back.rows[1][1], CellValue::Duration(-h));
    assert!(crate::data::times::TimeKind::of_type(&back.columns[0].data_type).is_some());
    assert!(crate::data::times::TimeKind::of_type(&back.columns[1].data_type).is_some());
}

/// LibreOffice stores `=1/0` as an error cell whose text is what it shows.
/// calamine 0.39 read that as the text; 0.40 hands it over as an error value,
/// so the cell must still read `#DIV/0!` (not a debug name like `Div0`).
#[test]
fn an_error_cell_reads_as_the_text_the_spreadsheet_shows() {
    let table = DataTable {
        columns: vec![ColumnInfo {
            name: "ratio".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![vec![CellValue::String("PLACEHOLDER".into())]],
        ..DataTable::empty()
    };
    let mut xml = Vec::new();
    write_content_xml(&mut xml, &table).unwrap();
    let xml = String::from_utf8(xml).unwrap().replace(
        r#"<table:table-cell office:value-type="string"><text:p>PLACEHOLDER</text:p>"#,
        r#"<table:table-cell table:formula="of:=1/0" office:value-type="string" office:string-value="" calcext:value-type="error"><text:p>#DIV/0!</text:p>"#,
    );
    assert!(xml.contains("calcext:value-type"), "cell was not marked");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("errors.ods");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/vnd.oasis.opendocument.spreadsheet")
        .unwrap();
    zip.start_file("META-INF/manifest.xml", stored).unwrap();
    zip.write_all(MANIFEST_XML.as_bytes()).unwrap();
    zip.start_file("content.xml", stored).unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap();

    let back = OdsReader.read_file(&path).unwrap();
    assert_eq!(back.rows[0][0], CellValue::String("#DIV/0!".into()));
}

/// ODS keeps one number type, like Excel: a column of whole numbers reads as
/// whole numbers, a fraction keeps its column a float.
#[test]
fn a_column_of_whole_numbers_reads_as_whole_numbers() {
    let column = |name: &str| ColumnInfo {
        name: name.into(),
        data_type: "Float64".into(),
    };
    let table = DataTable {
        columns: vec![column("qty"), column("price")],
        rows: vec![
            vec![CellValue::Float(3.0), CellValue::Float(1.5)],
            vec![CellValue::Float(-4.0), CellValue::Float(2.0)],
        ],
        ..DataTable::empty()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("whole.ods");
    OdsReader.write_file(&path, &table).unwrap();

    let back = OdsReader.read_file(&path).unwrap();
    assert_eq!(back.columns[0].data_type, "Int64");
    assert_eq!(back.columns[1].data_type, "Float64");
    assert_eq!(back.rows[1], [CellValue::Int(-4), CellValue::Float(2.0)]);
}

/// pandas reads an ODS boolean by its shown text and takes only `TRUE` as
/// true, so Octa writes the text LibreOffice writes.
#[test]
fn a_boolean_shows_the_text_libreoffice_writes() {
    let mut out = Vec::new();
    write_bool_cell(&mut out, true).unwrap();
    write_bool_cell(&mut out, false).unwrap();
    let xml = String::from_utf8(out).unwrap();
    assert!(
        xml.contains("office:boolean-value=\"true\"><text:p>TRUE<"),
        "{xml}"
    );
    assert!(
        xml.contains("office:boolean-value=\"false\"><text:p>FALSE<"),
        "{xml}"
    );
}
