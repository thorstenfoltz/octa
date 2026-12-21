use super::format_is_text_document;

#[test]
fn text_document_formats_are_excluded_from_trim() {
    for name in ["Text", "Markdown", "Jupyter Notebook", "EPUB"] {
        assert!(
            format_is_text_document(Some(name)),
            "{name} should be treated as a non-tabular text document"
        );
    }
}

#[test]
fn tabular_and_unknown_formats_still_trim() {
    for name in ["CSV", "Parquet", "JSON", "YAML"] {
        assert!(!format_is_text_document(Some(name)));
    }
    assert!(!format_is_text_document(None));
}

fn dated(cells: &[&str]) -> octa::data::DataTable {
    let mut t = octa::data::DataTable::empty();
    t.format_name = Some("CSV".into());
    t.columns = vec![octa::data::ColumnInfo {
        name: "d".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = cells
        .iter()
        .map(|s| vec![octa::data::CellValue::String((*s).into())])
        .collect();
    t
}

/// What the reader thread runs: dates only when switched on, and after the
/// trim, so a padded value is still a date.
#[test]
fn dates_are_promoted_only_when_switched_on_and_after_the_trim() {
    use super::{PassSwitches, run_load_passes};
    let off = PassSwitches {
        trim: true,
        clean_headers: false,
        dates: false,
    };
    let mut t = dated(&[" 15.04.2024 ", "01.12.2025"]);
    let passes = run_load_passes(&mut t, off);
    assert_eq!(t.columns[0].data_type, "Utf8");
    assert!(passes.dates.promoted.is_empty());

    let mut t = dated(&[" 15.04.2024 ", "01.12.2025"]);
    let passes = run_load_passes(&mut t, PassSwitches { dates: true, ..off });
    assert_eq!(t.columns[0].data_type, "Date32");
    assert_eq!(passes.dates.promoted, [0]);
    // Not ISO on disk, so the banner gets the text to put back.
    assert_eq!(passes.dates.reformatted.len(), 1);
}

/// A Parquet file or a database says which columns are dates, and a text column
/// of SQLite turned into one could not be saved any more.
#[test]
fn a_file_that_states_its_types_keeps_them() {
    use super::{PassSwitches, run_load_passes};
    let on = PassSwitches {
        trim: true,
        clean_headers: false,
        dates: true,
    };
    // A spreadsheet's text cell is text too, as Excel and LibreOffice keep it.
    for (format, cells) in ["SQLite", "Excel", "ODS"].into_iter().flat_map(|f| {
        [
            (f, ["2024-04-15", "2025-12-01"]),
            (f, ["1.10", "1.234,50"]),
            (f, ["12:30", "08:15"]),
        ]
    }) {
        let mut t = dated(&cells);
        t.format_name = Some(format.into());
        let passes = run_load_passes(&mut t, on);
        assert_eq!(t.columns[0].data_type, "Utf8");
        assert_eq!(t.rows[0][0].to_string(), cells[0]);
        assert!(
            passes.dates.promoted.is_empty() && passes.numbers.is_empty(),
            "{format}"
        );
        assert!(passes.time_casts.is_empty(), "{format}");
        assert!(passes.number_questions.is_empty());
    }
}

/// Clock times are typed before dates and numbers, and remembered for rows
/// streamed in later.
#[test]
fn the_load_passes_type_time_columns_before_dates_and_numbers() {
    use super::{PassSwitches, run_load_passes};
    use octa::data::times::TimeKind;
    use octa::data::{CellValue, ColumnInfo, DataTable};
    let mut t = DataTable {
        columns: vec![ColumnInfo {
            name: "clock_in".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![
            vec![CellValue::String("06:00".into())],
            vec![CellValue::String("14:30".into())],
        ],
        format_name: Some("CSV".into()),
        ..DataTable::empty()
    };
    let switches = PassSwitches {
        trim: false,
        clean_headers: false,
        dates: true,
    };
    let passes = run_load_passes(&mut t, switches);
    assert_eq!(t.columns[0].data_type, "Time64(Microsecond)");
    assert!(matches!(t.rows[0][0], CellValue::Time(_)));
    assert_eq!(passes.time_casts, [(0, TimeKind::Time)]);
}

/// A column of `UTC` times keeps its zone at load, and the rows streamed in
/// behind the first chunk still convert: the chunk cast compares the zoned
/// type it gave the column, not the zone-less one.
#[test]
fn a_zoned_column_keeps_its_zone_and_converts_streamed_rows() {
    use super::{PassSwitches, run_load_passes};
    use crate::app::bg_rows::{ChunkCast, cast_chunk};
    use octa::data::CellValue;
    let switches = PassSwitches {
        trim: false,
        clean_headers: false,
        dates: true,
    };
    let mut t = dated(&["2020-07-01 07:35:48 UTC", "2020-07-02 08:59:31 UTC"]);
    let passes = run_load_passes(&mut t, switches);
    assert_eq!(
        t.columns[0].data_type,
        r#"Timestamp(Microsecond, Some("UTC"))"#
    );
    assert_eq!(
        t.rows[0][0],
        CellValue::DateTime("2020-07-01 07:35:48".into())
    );

    let casts: Vec<_> = passes
        .dates
        .casts
        .iter()
        .map(|&(c, p)| (c, ChunkCast::Date(p)))
        .collect();
    let mut later = vec![
        vec![CellValue::String("2020-07-03 09:00:00 UTC".into())],
        vec![CellValue::String("2020-07-03 11:00:00 +02:00".into())],
    ];
    cast_chunk(&mut later, &mut t.columns, &casts, false);
    assert_eq!(
        later[0][0],
        CellValue::DateTime("2020-07-03 09:00:00".into())
    );
    assert_eq!(
        later[1][0],
        CellValue::DateTime("2020-07-03 09:00:00".into()),
        "a later zone is given as the clock in the column's"
    );
}
