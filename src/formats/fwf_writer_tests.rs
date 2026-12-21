use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

fn table() -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "name".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "amount".into(),
                data_type: "Int64".into(),
            },
        ],
        rows: vec![
            vec![CellValue::String("M\u{fc}ller".into()), CellValue::Int(42)],
            vec![CellValue::String("Li".into()), CellValue::Int(-7)],
            vec![CellValue::Null, CellValue::Null],
        ],
        ..DataTable::empty()
    }
}

fn col(width: usize, right: bool, zeros: bool) -> FwfColumn {
    FwfColumn {
        width,
        right,
        zeros,
    }
}

#[test]
fn automatic_widths_take_the_longest_value_and_align_numbers_right() {
    let cols = auto_columns(&table(), true, false);
    assert_eq!(cols, vec![col(6, false, false), col(6, true, false)]);
    // Without the header line, "amount" no longer counts.
    assert_eq!(auto_columns(&table(), false, false)[1].width, 2);
}

#[test]
fn lines_pad_align_and_fill_with_zeros_after_the_sign() {
    let cols = [col(4, false, false), col(5, true, true)];
    assert_eq!(
        format_line(&["ab", "-42"], &cols, true, false).0,
        "ab   -0042"
    );
    assert_eq!(
        format_line(&["ab", "-42"], &cols, false, false).0,
        "ab  -0042"
    );
    // An empty value stays blank, never 00000.
    assert_eq!(format_line(&["", ""], &cols, false, false).0, "         ");
    assert_eq!(line_width(&cols, true), 10);
}

#[test]
fn too_long_values_are_reported_or_cut() {
    let cols = [col(3, false, false)];
    let (line, long) = format_line(&["abcdef"], &cols, true, false);
    assert_eq!((line.as_str(), long), ("abcdef", vec![0]));
    let (line, long) = format_line(&["abcdef"], &cols, true, true);
    assert_eq!((line.as_str(), long), ("abc", vec![]));
}

#[test]
fn the_ruler_counts_columns() {
    assert_eq!(ruler(12), "1...5....10.");
    assert_eq!(ruler(16), "1...5....10...15");
    assert_eq!(ruler(1), "1");
    assert_eq!(ruler(0), "");
}

#[test]
fn the_preview_is_the_first_lines_of_the_file() {
    let lines = preview(&table(), &FwfOptions::default(), false, 2);
    assert_eq!(lines, vec!["name   amount", "M\u{fc}ller     42"]);
}

#[test]
fn a_written_file_reads_back_through_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.fwf");
    write_fwf(&p, &table(), &FwfOptions::default(), &Default::default()).unwrap();
    let back = crate::formats::fwf_reader::read_file_as(&p, None).unwrap();
    assert_eq!(back.columns[0].name, "name");
    assert_eq!(
        back.get(0, 0),
        Some(&CellValue::String("M\u{fc}ller".into()))
    );
    assert_eq!(back.get(1, 1), Some(&CellValue::Int(-7)));
}

#[test]
fn an_exact_layout_matches_the_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.prn");
    let fwf = FwfOptions {
        columns: vec![col(8, false, false), col(5, true, true)],
        header: false,
        gap: false,
        ..FwfOptions::default()
    };
    write_fwf(&p, &table(), &fwf, &Default::default()).unwrap();
    let want = "M\u{fc}ller  00042\nLi      -0007\n             \n";
    assert_eq!(std::fs::read_to_string(&p).unwrap(), want);
}

#[test]
fn a_too_long_value_refuses_the_write_and_keeps_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.fwf");
    std::fs::write(&p, "before").unwrap();
    let fwf = FwfOptions {
        columns: vec![col(3, false, false), col(6, true, false)],
        ..FwfOptions::default()
    };
    let err = write_fwf(&p, &table(), &fwf, &Default::default()).unwrap_err();
    let Some(crate::formats::charset::Refusal::TooLong(t)) =
        crate::formats::charset::Refusal::of(&err)
    else {
        panic!("{err:#}");
    };
    // The header line counts too (row None): "name" is 4 > 3.
    assert_eq!(t.total, 2);
    assert_eq!(
        t.shown[0],
        LongValue {
            row: None,
            column: "name".into(),
            value: "name".into(),
            width: 3
        }
    );
    assert_eq!(t.shown[1].row, Some(1));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "before");
    let cut = FwfOptions {
        cut_to_fit: true,
        ..fwf
    };
    write_fwf(&p, &table(), &cut, &Default::default()).unwrap();
    assert!(std::fs::read_to_string(&p).unwrap().starts_with("nam "));
}

#[test]
fn given_widths_take_their_alignment_from_the_types() {
    let fwf = FwfOptions {
        columns: vec![col(7, false, false); 2],
        align_from_types: true,
        header: false,
        ..FwfOptions::default()
    };
    assert_eq!(
        preview(&table(), &fwf, false, 1),
        vec![format!("M\u{fc}ller{}42", " ".repeat(7))]
    );
}

#[test]
fn a_wrong_number_of_widths_says_both_counts() {
    let dir = tempfile::tempdir().unwrap();
    let fwf = FwfOptions {
        columns: vec![col(3, false, false)],
        ..FwfOptions::default()
    };
    let err = write_fwf(
        &dir.path().join("x.fwf"),
        &table(),
        &fwf,
        &Default::default(),
    )
    .unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "1 widths given for 2 columns: give one width per column"
    );
}

/// A line break inside a value or a name would start a new record and shift
/// every line after it: it is written as a space (CRLF as one).
#[test]
fn a_line_break_in_a_value_or_a_name_becomes_a_space() {
    let mut t = table();
    t.columns[0].name = "full\nname".into();
    t.rows[0][0] = CellValue::String("M\u{fc}ller\r\nGmbH".into());
    t.rows[1][0] = CellValue::String("Li\rLtd".into());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.fwf");
    write_fwf(&path, &t, &FwfOptions::default(), &CsvOptions::default()).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text:?}");
    assert!(lines[0].starts_with("full name "), "{text:?}");
    assert!(lines[1].starts_with("M\u{fc}ller GmbH"), "{text:?}");
    assert!(lines[2].starts_with("Li Ltd "), "{text:?}");
    // The preview shows what the file holds, widths included.
    let preview = preview(&t, &FwfOptions::default(), false, 3);
    assert_eq!(preview, lines[..3]);
}
