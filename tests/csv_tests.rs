use octa::data::CellValue;
use octa::formats::FormatReader;
use octa::formats::csv_reader::*;
use std::io::Write;
use tempfile::NamedTempFile;

// --- infer_cell_value ---

#[test]
fn test_infer_empty_is_null() {
    assert_eq!(infer_cell_value(""), CellValue::Null);
}

#[test]
fn test_infer_bool() {
    assert_eq!(infer_cell_value("true"), CellValue::Bool(true));
    assert_eq!(infer_cell_value("false"), CellValue::Bool(false));
    assert_eq!(infer_cell_value("TRUE"), CellValue::Bool(true));
    assert_eq!(infer_cell_value("False"), CellValue::Bool(false));
}

#[test]
fn test_infer_int() {
    assert_eq!(infer_cell_value("42"), CellValue::Int(42));
    assert_eq!(infer_cell_value("-7"), CellValue::Int(-7));
    assert_eq!(infer_cell_value("0"), CellValue::Int(0));
}

#[test]
fn a_whole_number_with_a_leading_zero_is_a_code_and_stays_text() {
    assert_eq!(infer_cell_value("01067"), CellValue::String("01067".into()));
    assert_eq!(infer_cell_value("0007"), CellValue::String("0007".into()));
    assert_eq!(infer_cell_value("00"), CellValue::String("00".into()));
    // Not codes: a lone zero, a decimal below one, a number without padding.
    assert_eq!(infer_cell_value("0"), CellValue::Int(0));
    assert_eq!(infer_cell_value("0.5"), CellValue::Float(0.5));
    assert_eq!(infer_cell_value("10115"), CellValue::Int(10115));
}

#[test]
fn postcodes_with_a_leading_zero_survive_a_save_as_parquet() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    write!(f, "zip,city\n01067,Dresden\n10115,Berlin\n").unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.columns[0].data_type, "Utf8");

    let out = NamedTempFile::with_suffix(".parquet").unwrap();
    let parquet = octa::formats::parquet_reader::ParquetReader;
    parquet.write_file(out.path(), &table).unwrap();
    let back = parquet.read_file(out.path()).unwrap();
    assert_eq!(back.columns[0].data_type, "Utf8");
    assert_eq!(back.get(0, 0), Some(&CellValue::String("01067".into())));
    assert_eq!(back.get(1, 0), Some(&CellValue::String("10115".into())));
}

#[test]
fn test_infer_float() {
    assert_eq!(infer_cell_value("2.5"), CellValue::Float(2.5));
    assert_eq!(infer_cell_value("-0.5"), CellValue::Float(-0.5));
}

#[test]
fn test_infer_date() {
    assert_eq!(
        infer_cell_value("2024-01-15"),
        CellValue::Date("2024-01-15".into())
    );
}

#[test]
fn test_infer_datetime() {
    assert_eq!(
        infer_cell_value("2024-01-15 10:30:00"),
        CellValue::DateTime("2024-01-15 10:30:00".into())
    );
    assert_eq!(
        infer_cell_value("2024-01-15T10:30:00"),
        CellValue::DateTime("2024-01-15T10:30:00".into())
    );
}

#[test]
fn test_infer_datetime_with_timezone() {
    assert_eq!(
        infer_cell_value("2024-01-15T10:30:00Z"),
        CellValue::DateTime("2024-01-15T10:30:00Z".into())
    );
    assert_eq!(
        infer_cell_value("2024-01-15T10:30:00+01:00"),
        CellValue::DateTime("2024-01-15T10:30:00+01:00".into())
    );
    assert_eq!(
        infer_cell_value("2024-01-15T10:30:00.123Z"),
        CellValue::DateTime("2024-01-15T10:30:00.123Z".into())
    );
    assert_eq!(
        infer_cell_value("2024-01-15T10:30:00.123+05:30"),
        CellValue::DateTime("2024-01-15T10:30:00.123+05:30".into())
    );
}

#[test]
fn test_infer_datetime_with_fractional_seconds() {
    assert_eq!(
        infer_cell_value("2024-01-15 10:30:00.123"),
        CellValue::DateTime("2024-01-15 10:30:00.123".into())
    );
    assert_eq!(
        infer_cell_value("2024-01-15T10:30:00.456789"),
        CellValue::DateTime("2024-01-15T10:30:00.456789".into())
    );
}

#[test]
fn test_infer_string_fallback() {
    assert_eq!(
        infer_cell_value("hello world"),
        CellValue::String("hello world".into())
    );
}

/// Text without a hyphen skips the date parsers (every layout tried holds
/// one); these pin that the shortcut changes no answer.
#[test]
fn test_infer_without_hyphen_stays_text() {
    assert_eq!(infer_cell_value("12:30"), CellValue::String("12:30".into()));
    assert_eq!(
        infer_cell_value("15.01.2024"),
        CellValue::String("15.01.2024".into())
    );
    assert_eq!(infer_cell_value("TRUE"), CellValue::Bool(true));
    assert_eq!(infer_cell_value("-7"), CellValue::Int(-7));
    assert_eq!(
        infer_cell_value("2026-01-02"),
        CellValue::Date("2026-01-02".into())
    );
}

// --- detect_delimiter ---

#[test]
fn test_detect_comma_delimiter() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "a,b,c").unwrap();
    writeln!(f, "1,2,3").unwrap();
    writeln!(f, "4,5,6").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b','));
}

#[test]
fn test_detect_semicolon_delimiter() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "a;b;c").unwrap();
    writeln!(f, "1;2;3").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b';'));
}

#[test]
fn test_detect_tab_delimiter() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "a\tb\tc").unwrap();
    writeln!(f, "1\t2\t3").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b'\t'));
}

/// A quoted cell holding a line break used to split one record into lines
/// with fewer delimiters, so the semicolon failed the consistency check and
/// the decimal commas won: the file opened as two garbage columns.
#[test]
fn test_detect_semicolon_with_multiline_quoted_cells() {
    let text = "lot;title;price\n\
                1;\"Drill\nwith case; new\";12,50\n\
                2;\"Screwdriver\nsecond line\";9,90\n\
                3;Hammer;4,00\n";
    assert_eq!(detect_delimiter_in(text), Some(b';'));
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b';'));
}

#[test]
fn test_detect_comma_with_multiline_quoted_cells() {
    let text = "id,note,amount\n\
                1,\"first\nsecond\nthird\",10\n\
                2,\"one line\",20\n\
                3,\"a\nb\",30\n";
    assert_eq!(detect_delimiter_in(text), Some(b','));
}

/// A title line opening a quote it never closes makes the record parser
/// swallow the rest of the sample; the per-line count still finds the
/// delimiter.
#[test]
fn test_detect_with_stray_quote_in_title_line() {
    let text = "\"Draft report\n\
                Region;Revenue;Share\n\
                North;100;0,25\n\
                South;200;0,75\n";
    assert_eq!(detect_delimiter_in(text), Some(b';'));
}

/// The 1 MB sample can end inside a quoted cell; the cut record must not
/// make the delimiter fail. Cells of 60 KB put fewer than 20 records in the
/// sample, so the cut one is among those counted, and the last line break
/// before the cut sits inside a quoted cell. Without dropping it the
/// semicolon fails and the decimal commas win.
#[test]
fn test_detect_when_sample_ends_inside_a_quoted_cell() {
    let mut text = String::from("lot;title;price\n");
    let mut n = 0;
    while text.len() < (1 << 20) + 100_000 {
        n += 1;
        text.push_str(&format!(
            "{n};\"Item {n}\n{}; more\";1,50\n",
            "x".repeat(60_000)
        ));
    }
    let mut f = NamedTempFile::new().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b';'));
}

#[test]
fn test_detect_empty_file_returns_none() {
    let f = NamedTempFile::new().unwrap();
    assert_eq!(detect_delimiter(f.path()), None);
}

#[test]
fn test_detect_semicolon_below_title_lines() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "Sales report Q3 2025").unwrap();
    writeln!(f, "Created 03.10.2026").unwrap();
    writeln!(f).unwrap();
    writeln!(f, "Region;Revenue;Share").unwrap();
    writeln!(f, "North;1.234,56;0,25").unwrap();
    writeln!(f, "South;987,10;0,5").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b';'));
}

#[test]
fn test_detect_semicolon_below_a_title_with_a_comma() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "Sales report, Q3 2025").unwrap();
    writeln!(f, "Region;Revenue;Share").unwrap();
    writeln!(f, "North;1.234,56;0,25").unwrap();
    writeln!(f, "South;987,10;0,5").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b';'));
}

#[test]
fn test_detect_comma_below_title_line() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "Monthly figures").unwrap();
    writeln!(f, "id,name,amount").unwrap();
    writeln!(f, "1,Anna,10").unwrap();
    writeln!(f, "2,Ben,20").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b','));
}

#[test]
fn test_detect_two_column_european_file_stays_semicolon() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "a;b").unwrap();
    writeln!(f, "1,5;2,5").unwrap();
    writeln!(f, "3,5;4,5").unwrap();
    assert_eq!(detect_delimiter(f.path()), Some(b';'));
}

#[test]
fn test_detect_delimiter_in_needs_two_agreeing_lines() {
    // A title with one comma above a table without commas is not a CSV.
    assert_eq!(detect_delimiter_in("Report, Q3\nfoo\nbar\n"), None);
    // A single header line still counts, as before.
    assert_eq!(detect_delimiter_in("a,b,c\n"), Some(b','));
}

// --- read/write round-trip ---

#[test]
fn test_csv_round_trip() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "name,age,active").unwrap();
    writeln!(f, "Alice,30,true").unwrap();
    writeln!(f, "Bob,25,false").unwrap();

    let table = CsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.row_count(), 2);
    assert_eq!(table.col_count(), 3);
    assert_eq!(table.columns[0].name, "name");
    assert_eq!(table.get(0, 0), Some(&CellValue::String("Alice".into())));
    assert_eq!(table.get(0, 1), Some(&CellValue::Int(30)));
    assert_eq!(table.get(1, 2), Some(&CellValue::Bool(false)));

    let out = NamedTempFile::with_suffix(".csv").unwrap();
    CsvReader.write_file(out.path(), &table).unwrap();
    let table2 = CsvReader.read_file(out.path()).unwrap();
    assert_eq!(table2.row_count(), 2);
    assert_eq!(table2.col_count(), 3);
    assert_eq!(table2.get(0, 0), Some(&CellValue::String("Alice".into())));
}

#[test]
fn test_tsv_round_trip() {
    let mut f = NamedTempFile::with_suffix(".tsv").unwrap();
    writeln!(f, "x\ty").unwrap();
    writeln!(f, "1\t2").unwrap();

    let table = TsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.row_count(), 1);
    assert_eq!(table.get(0, 0), Some(&CellValue::Int(1)));

    let out = NamedTempFile::with_suffix(".tsv").unwrap();
    TsvReader.write_file(out.path(), &table).unwrap();
    let table2 = TsvReader.read_file(out.path()).unwrap();
    assert_eq!(table2.get(0, 0), Some(&CellValue::Int(1)));
}

// --- column type refinement ---

#[test]
fn test_column_type_refinement_int() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "val").unwrap();
    writeln!(f, "1").unwrap();
    writeln!(f, "2").unwrap();
    writeln!(f, "3").unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.columns[0].data_type, "Int64");
}

#[test]
fn test_column_type_refinement_float() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "val").unwrap();
    writeln!(f, "1.5").unwrap();
    writeln!(f, "2.5").unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    // A fraction read from text is an exact decimal, as wide as the values.
    assert_eq!(table.columns[0].data_type, "Decimal128(2, 1)");
}

#[test]
fn test_column_type_refinement_exponent_stays_float() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "val").unwrap();
    writeln!(f, "1.5e3").unwrap();
    writeln!(f, "2.5").unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.columns[0].data_type, "Float64");
}

#[test]
fn test_column_type_refinement_bool() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "val").unwrap();
    writeln!(f, "true").unwrap();
    writeln!(f, "false").unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.columns[0].data_type, "Boolean");
}

#[test]
fn test_column_type_mixed_becomes_string() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "val").unwrap();
    writeln!(f, "42").unwrap();
    writeln!(f, "hello").unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    assert_eq!(table.columns[0].data_type, "Utf8");
}

// --- malformed-file repair (analyze_delimited + read_delimited_opts) ---

#[test]
fn test_analyze_healthy_csv_is_none() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "a,b,c").unwrap();
    writeln!(f, "1,2,3").unwrap();
    writeln!(f, "4,5,6").unwrap();
    assert!(analyze_delimited(f.path(), b',').is_none());
}

#[test]
fn test_analyze_leaves_a_legacy_charset_alone() {
    use std::io::Write as _;
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    // Valid header + a Latin-1 0xE9 ("é") byte: Windows-1252, not damage.
    f.write_all(b"name,city\nJose,M\xE9xico\n").unwrap();
    assert!(analyze_delimited(f.path(), b',').is_none());
    let table = read_delimited_opts(f.path(), b',', "CSV", &ReadOptions::default()).unwrap();
    assert_eq!(
        table.get(0, 1).map(|v| v.to_string()).as_deref(),
        Some("México")
    );
    assert_eq!(table.source_charset, Some("windows-1252"));
}

/// Damaged UTF-8 is checked as UTF-8: Russian read as Windows-1251 turns the
/// `И` byte 0x98 into a C1 control and raised a false "stray control
/// characters". The repair read records it as UTF-8 too.
#[test]
fn test_analyze_reads_damaged_utf8_as_utf8() {
    use std::io::Write as _;
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    let mut bytes = "имя,город\nИван,Москва\nОльга,Санкт-Петербург\n"
        .as_bytes()
        .to_vec();
    bytes.extend_from_slice(b"\xd0\x9f\xd1\x91\xd1\x82\xd1\x80,\xff\n");
    f.write_all(&bytes).unwrap();
    assert!(analyze_delimited(f.path(), b',').is_none());
    let table = read_delimited_opts(f.path(), b',', "CSV", &ReadOptions::default()).unwrap();
    let cell = |r, c| table.get(r, c).map(|v| v.to_string()).unwrap_or_default();
    assert_eq!(cell(0, 0), "Иван");
    assert_eq!(
        (cell(2, 0).as_str(), cell(2, 1).as_str()),
        ("Пётр", "\u{FFFD}")
    );
    assert_eq!(table.source_charset, Some("UTF-8"));
}

#[test]
fn test_analyze_flags_a_damaged_legacy_file_and_repairs_it_in_its_charset() {
    use std::io::Write as _;
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    // Windows-1252 with a stray BEL and a row one field too wide (no defect,
    // its extra value gets a column).
    f.write_all(b"name,city\nJ\xf6rg,K\xf6ln\nAnna,Bonn,extra\nBob\x07,M\xfcnchen\n")
        .unwrap();
    let plan = analyze_delimited(f.path(), b',').expect("malformed");
    assert!(
        plan.issues.iter().any(|i| i.contains("control")),
        "{:?}",
        plan.issues
    );
    assert!(
        !plan.issues.iter().any(|i| i.contains("encoding")),
        "{:?}",
        plan.issues
    );
    let table = read_delimited_opts(f.path(), b',', "CSV", &plan.options).unwrap();
    let cell = |r, c| table.get(r, c).map(|v| v.to_string()).unwrap_or_default();
    assert_eq!(cell(0, 1), "Köln");
    assert_eq!(cell(1, 2), "extra");
    assert_eq!(
        (cell(2, 0).as_str(), cell(2, 1).as_str()),
        ("Bob", "München")
    );
    assert_eq!(table.source_charset, Some("windows-1252"));
}

#[test]
fn a_byte_order_mark_alone_is_not_malformed() {
    use std::io::Write as _;
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    f.write_all(b"\xEF\xBB\xBFa,b\n1,2\n").unwrap();
    // Octa writes this itself on request: it must not ask for a repair.
    assert!(analyze_delimited(f.path(), b',').is_none());
    // And the plain read already drops it from the first header.
    let table = read_delimited_opts(f.path(), b',', "CSV", &Default::default()).unwrap();
    assert_eq!(table.columns[0].name, "a");
}

#[test]
fn test_analyze_flags_tsv_wrong_delimiter() {
    let mut f = NamedTempFile::with_suffix(".tsv").unwrap();
    // A ".tsv" that is actually semicolon-delimited.
    writeln!(f, "a;b;c").unwrap();
    writeln!(f, "1;2;3").unwrap();
    let plan = analyze_delimited(f.path(), b'\t').expect("malformed");
    assert_eq!(plan.options.delimiter, Some(b';'));
    let table = read_delimited_opts(f.path(), b'\t', "TSV", &plan.options).unwrap();
    assert_eq!(table.columns.len(), 3);
}

#[test]
fn test_examples_malformed_csv_triggers_repair() {
    // The shipped demo file `samples/features/malformed.csv` must keep tripping the
    // repair analyzer (it backs the docs walkthrough). Guards against someone
    // "tidying" it into a clean file.
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/features/malformed.csv");
    let plan = analyze_delimited(&path, b',').expect("example should be malformed");
    // A control character; its BOM is not an issue, and neither are its rows
    // of other lengths, which every read keeps.
    assert!(plan.options.strip_bom_controls, "control char");
    assert!(
        !plan.issues.iter().any(|i| i.contains("BOM")),
        "issues: {:?}",
        plan.issues
    );
    assert!(
        plan.issues.iter().any(|i| i.contains("control")),
        "issues: {:?}",
        plan.issues
    );
    // And it still loads once repaired.
    assert!(read_delimited_opts(&path, b',', "CSV", &plan.options).is_ok());
}

/// A row with more fields than the header keeps them in columns of their own,
/// as Excel and LibreOffice keep them, and the table says so. They were
/// dropped without a word until 2026-12-19, unless the repair was asked for.
#[test]
fn a_longer_row_keeps_its_extra_values_in_added_columns() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/features/malformed.csv");
    for table in [
        CsvReader.read_file(&path).unwrap(),
        read_delimited_opts(&path, b',', "CSV", &ReadOptions::default()).unwrap(),
    ] {
        // Header had 3 columns; the widest data row has 4.
        assert_eq!(table.columns.len(), 4);
        assert_eq!(table.columns[3].name, "column_4");
        // Rows in order: alice, bob, carol, dave. carol's extra value survives.
        assert_eq!(table.get(2, 3).map(|v| v.to_string()), Some("extra".into()));
        assert_eq!(table.get(3, 1).map(|v| v.to_string()), Some("dave".into()));
        // dave's missing trailing fields pad with Null.
        assert!(matches!(table.get(3, 3), None | Some(CellValue::Null)));
        let note = longer_rows_note(&table).unwrap();
        assert!(
            note.starts_with("1 ") && note.contains("column_4"),
            "{note}"
        );
    }

    // A name written with a comma, read the way Excel reads it.
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    f.write_all(b"name,city\nSmith, John,Berlin\nAnna,Paris\nBen,Rome\n")
        .unwrap();
    let table = CsvReader.read_file(f.path()).unwrap();
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["name", "city", "column_3"]);
    assert_eq!(table.rows[0][2].to_string(), "Berlin");
    assert_eq!(table.rows[1][2], CellValue::Null);
}

/// Rows streamed in after the first part may be longer than any before:
/// the table gains columns for them, earlier rows are padded, and the count
/// in the banner grows.
#[test]
fn a_longer_row_further_down_widens_the_table() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    f.write_all(b"a,b\n1,2\n").unwrap();
    let mut table = CsvReader.read_file(f.path()).unwrap();
    let mut chunk = vec![
        vec![CellValue::Int(3), CellValue::Int(4), CellValue::Int(9)],
        vec![CellValue::Int(5)],
    ];
    assert!(widen_for_longer_rows(&mut table, &mut chunk));
    assert_eq!(table.columns.len(), 3);
    assert_eq!(table.columns[2].name, "column_3");
    assert_eq!(
        table.rows[0],
        [CellValue::Int(1), CellValue::Int(2), CellValue::Null]
    );
    assert!(chunk.iter().all(|r| r.len() == 3));
    assert!(longer_rows_note(&table).unwrap().starts_with("1 "));
    // A chunk that fits changes nothing.
    let mut fits = vec![vec![CellValue::Int(7), CellValue::Int(8)]];
    assert!(!widen_for_longer_rows(&mut table, &mut fits));
    assert_eq!(fits[0].len(), 3);
}

#[test]
fn test_read_delimited_opts_default_matches_normal() {
    let mut f = NamedTempFile::with_suffix(".csv").unwrap();
    writeln!(f, "a,b").unwrap();
    writeln!(f, "1,2").unwrap();
    let opts = ReadOptions::default();
    let table = read_delimited_opts(f.path(), b',', "CSV", &opts).unwrap();
    assert_eq!(table.columns.len(), 2);
    assert_eq!(table.row_count(), 1);
}

// --- table width follows the data ---

fn read_csv(text: &str) -> octa::data::DataTable {
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    CsvReader.read_file(f.path()).unwrap()
}

fn col_names(t: &octa::data::DataTable) -> Vec<String> {
    t.columns.iter().map(|c| c.name.clone()).collect()
}

#[test]
fn test_title_line_keeps_every_field() {
    let t = read_csv(
        "Sales report Q3 2025\nRegion;Revenue;Share\nNorth;1.234,56;0,25\nSouth;987,10;0,5\n",
    );
    assert_eq!(
        col_names(&t),
        ["Sales report Q3 2025", "column_2", "column_3"]
    );
    let header = (0..t.row_count())
        .find(|&r| t.get(r, 0) == Some(&CellValue::String("Region".into())))
        .expect("the real header is a row");
    assert_eq!(t.get(header, 2), Some(&CellValue::String("Share".into())));
    assert_eq!(
        t.get(header + 1, 1),
        Some(&CellValue::String("1.234,56".into()))
    );
}

#[test]
fn test_trailing_delimiter_adds_no_empty_column() {
    let t = read_csv("a;b;c\n1;2;3;\n4;5;6;\n");
    assert_eq!(col_names(&t), ["a", "b", "c"]);
    assert_eq!(longer_rows_note(&t), None);
}

/// A few long rows do not make the header a title line: the header stays,
/// and their extra values get a column of their own.
#[test]
fn test_a_few_long_rows_keep_their_extra_values() {
    let t = read_csv("a,b,c\n1,2,3\n4,5,6,7\n");
    assert_eq!(col_names(&t), ["a", "b", "c", "column_4"]);
    assert_eq!(t.get(1, 3), Some(&CellValue::Int(7)));
    assert_eq!(
        t.source_layout.map(|l| (l.fields, l.longer_rows)),
        Some((3, 1))
    );
}

#[test]
fn test_title_block_csv_end_to_end() {
    use octa::data::header_rows::{HeaderSuggestion, suggest, use_header_rows};
    let mut t = read_csv(
        "Sales report Q3 2025\nCreated 03.10.2026\n\nRegion;Revenue;Share\nNorth;1.234,56;0,25\nSouth;987,10;0,5\n",
    );
    let s = suggest(&t).expect("the Region row is offered");
    assert_eq!(t.get(s.last, 0), Some(&CellValue::String("Region".into())));
    assert_eq!(
        s,
        HeaderSuggestion {
            first: s.last,
            last: s.last
        }
    );
    use_header_rows(&mut t, s.first, s.last, true).unwrap();
    assert_eq!(col_names(&t), ["Region", "Revenue", "Share"]);
    let types: Vec<&str> = t.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["Utf8", "Decimal128(6, 2)", "Decimal128(3, 2)"]);
    assert_eq!(t.get(0, 1), Some(&CellValue::Float(1234.56)));
}

/// Background chunks of a CSV: each one carries on from the byte position the
/// last one stopped at, and together they hold every record exactly once,
/// a quoted line break included (records, not lines).
#[test]
fn csv_chunks_resume_where_the_last_one_stopped() {
    use octa::formats::csv_reader::{ChunkResume, ChunkSink, ChunkSpec, load_csv_rows_chunk};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chunks.csv");
    let mut text = String::from("id,note\n");
    for i in 0..10 {
        if i == 4 {
            text.push_str("4,\"two\nlines\"\n");
        } else {
            text.push_str(&format!("{i},n{i}\n"));
        }
    }
    std::fs::write(&path, text).unwrap();

    let resume: ChunkResume = Default::default();
    let chunk = |skip_rows: usize, resume: &ChunkResume| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        load_csv_rows_chunk(
            &path,
            b',',
            ChunkSpec {
                skip_rows,
                max_rows: 3,
                num_cols: 2,
                charset: None,
                as_written: Vec::new(),
            },
            ChunkSink {
                buffer: buffer.clone(),
                done: Arc::new(AtomicBool::new(false)),
                exhausted: Arc::new(AtomicBool::new(false)),
                resume: resume.clone(),
            },
        )
        .unwrap();
        let rows = std::mem::take(&mut *buffer.lock().unwrap());
        rows.iter().map(|r| r[0].to_string()).collect::<Vec<_>>()
    };

    // The first chunk has no position yet and skips by counting.
    assert_eq!(chunk(1, &resume), ["1", "2", "3"]);
    assert_eq!(resume.lock().unwrap().at.as_ref().unwrap().0, 4);
    assert_eq!(chunk(4, &resume), ["4", "5", "6"]);
    assert_eq!(chunk(7, &resume), ["7", "8", "9"]);

    // The position is really used: keyed to another count, it still wins
    // over counting from the start.
    let pos = resume.lock().unwrap().at.clone().unwrap().1;
    let after_six: ChunkResume = Default::default();
    after_six.lock().unwrap().at = Some((4, pos));
    assert!(
        chunk(4, &after_six).is_empty(),
        "seeked to the end, not row 4"
    );
}

/// A `;` file whose header names `x,y` and a few of whose values hold a
/// comma: both read one per line from the first, and the comma won by
/// order, so every line was cut at the wrong place. Python's `csv.Sniffer`
/// and DuckDB both say `;`.
#[test]
fn test_detect_semicolon_when_the_header_holds_a_comma() {
    let text = "id;x,y\n1.10;-444.608\nx,y;\n2024-02-29;886.91\n1.10;586.77\n";
    assert_eq!(detect_delimiter_in(text), Some(b';'));
}

/// A one-column list where two values hold a `|` has no separator: taking
/// `|` cut those values in two and dropped the second half without a word.
#[test]
fn test_detect_no_separator_in_a_one_column_list() {
    let text = "name\nAnna\nBen\np|q\nCarla\nDirk\nEva\nr|s\nFynn\nGreta\n";
    assert_eq!(detect_delimiter_in(text), None);
}

/// A column that turns out text keeps every field as the file spells it, as
/// pandas and DuckDB keep it (user, 2026-12-20): `TRUE`, `1.50`, `1e3` and
/// `-0` used to come back `true`, `1.5`, `1000.0` and `0`, so a CSV opened
/// and saved changed its values. So does a column mixing dates, numbers and
/// true or false, which no one type holds. Later chunks keep them too.
#[test]
fn a_text_column_keeps_its_fields_as_written() {
    let source =
        "flag,mix,when,num\nTRUE,1.50,2026-01-02,1\nyes,abc,5,2\nFalse,1e3,,3\n1,-0,,4\n,0x1F,,5\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.csv");
    std::fs::write(&path, source).unwrap();

    let table = CsvReader.read_file(&path).unwrap();
    let types: Vec<&str> = table.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["Utf8", "Utf8", "Utf8", "Int64"]);
    let text = |c: usize| -> Vec<CellValue> { table.rows.iter().map(|r| r[c].clone()).collect() };
    let s = |v: &str| CellValue::String(v.to_string());
    assert_eq!(
        text(0),
        [s("TRUE"), s("yes"), s("False"), s("1"), CellValue::Null]
    );
    assert_eq!(text(1), [s("1.50"), s("abc"), s("1e3"), s("-0"), s("0x1F")]);
    assert_eq!(text(2)[..2], [s("2026-01-02"), s("5")]);

    let out = dir.path().join("out.csv");
    CsvReader.write_file(&out, &table).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), source);

    // A chunk told which columns are text keeps their fields as written.
    use octa::formats::csv_reader::{ChunkSink, ChunkSpec, load_csv_rows_chunk};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    let buffer = Arc::new(Mutex::new(Vec::new()));
    load_csv_rows_chunk(
        &path,
        b',',
        ChunkSpec {
            skip_rows: 2,
            max_rows: 10,
            num_cols: 4,
            charset: None,
            as_written: vec![true, true, true, false],
        },
        ChunkSink {
            buffer: buffer.clone(),
            done: Arc::new(AtomicBool::new(false)),
            exhausted: Arc::new(AtomicBool::new(false)),
            resume: Default::default(),
        },
    )
    .unwrap();
    let rows = std::mem::take(&mut *buffer.lock().unwrap());
    assert_eq!(
        rows[0],
        [s("False"), s("1e3"), CellValue::Null, CellValue::Int(3)]
    );
}
