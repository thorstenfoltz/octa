//! What every writer must keep when Octa reads its own file back: a guard
//! that runs over the whole format list, so a format added later is checked
//! too. Each test names one promise; how a format stores a value is its own
//! business, as long as the value comes back.

use octa::data::date_infer::read_iso;
use octa::data::times::NANOS_PER_DAY;
use octa::data::{CellValue, ColumnInfo, DataTable};
use octa::formats::FormatRegistry;

fn col(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    }
}

/// Awkward but ordinary values, in columns named out of alphabetical order.
fn table() -> DataTable {
    use CellValue::*;
    let time = |h: i64, m: i64, s: i64, ns: i64| Time(((h * 60 + m) * 60 + s) * 1_000_000_000 + ns);
    DataTable {
        columns: vec![
            col("name", "Utf8"),
            col("amount", "Int64"),
            col("moment", "Timestamp(Microsecond, None)"),
            col("clock", "Time64(Microsecond)"),
            col("blob", "Binary"),
            col("day", "Date32"),
        ],
        rows: vec![
            vec![
                String("Ann".into()),
                Int(1),
                DateTime("2024-01-01 12:34:56.123456".into()),
                time(23, 59, 59, 999_999_000),
                Binary(vec![0, 255, 10]),
                Date("2024-02-29".into()),
            ],
            vec![
                String("Bob".into()),
                Int(2),
                DateTime("2024-03-31 02:30:00".into()),
                time(0, 0, 0, 0),
                Binary(b"plain".to_vec()),
                Date("1969-12-31".into()),
            ],
            vec![Null, Null, Null, Null, Null, Null],
        ],
        ..DataTable::empty()
    }
}

/// Every writer that makes a new file, with what it read back. A writer that
/// refuses the table says so in words, which is allowed (dBASE has no place
/// for bytes); a writer that fails to read its own file is not.
fn round_trips() -> Vec<(String, DataTable)> {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let source = table();
    let mut out = Vec::new();
    for choice in registry.save_choices() {
        let Some(reader) = registry.reader_by_name(choice.reader) else {
            continue;
        };
        if reader.writes_a_folder() || reader.writes_in_place() {
            continue;
        }
        let path = dir.path().join(format!(
            "{}.{}",
            reader.name().replace(' ', "_"),
            choice.ext()
        ));
        if reader.write_file(&path, &source).is_err() {
            continue;
        }
        let back = reader
            .read_file(&path)
            .unwrap_or_else(|e| panic!("{} cannot read its own file: {e:#}", reader.name()));
        out.push((reader.name().to_string(), back));
    }
    assert!(out.len() > 10, "only {} writers ran", out.len());
    out
}

fn column<'a>(table: &'a DataTable, name: &str) -> Option<(usize, &'a ColumnInfo)> {
    table
        .columns
        .iter()
        .enumerate()
        .find(|(_, c)| c.name == name)
}

#[test]
fn binary_cells_keep_their_bytes() {
    let source = table();
    let mut lost = Vec::new();
    for (format, back) in round_trips() {
        let Some((c, _)) = column(&back, "blob") else {
            continue;
        };
        for (r, row) in source.rows.iter().enumerate() {
            let CellValue::Binary(bytes) = &row[4] else {
                continue;
            };
            let kept = match back.rows.get(r).and_then(|row| row.get(c)) {
                Some(CellValue::Binary(b)) => b == bytes,
                // A text format writes the bytes as the hex the table shows.
                Some(CellValue::String(s)) => *s == row[4].to_string(),
                _ => false,
            };
            if !kept {
                lost.push(format!(
                    "{format}: {:?}",
                    back.rows.get(r).and_then(|row| row.get(c))
                ));
            }
        }
    }
    assert!(lost.is_empty(), "bytes lost: {lost:?}");
}

/// A format whose column says it holds microseconds gives them back.
#[test]
fn a_timestamp_keeps_the_fraction_its_type_holds() {
    let wanted = read_iso("2024-01-01 12:34:56.123456").unwrap().moment;
    let mut cut = Vec::new();
    for (format, back) in round_trips() {
        // Excel keeps a moment as a fraction of a day in a double, which
        // holds about a microsecond and a quarter; it reads to the
        // millisecond on purpose (`excel_reader::day_fraction_to_nanos`).
        // SPSS counts seconds from 1582, where a double holds about two
        // microseconds.
        if format == "Excel" || format == "SPSS" {
            continue;
        }
        let Some((c, info)) = column(&back, "moment") else {
            continue;
        };
        let t = &info.data_type;
        let fine = t.starts_with("Timestamp")
            && ["µs", "Microsecond", "ns", "Nanosecond"]
                .iter()
                .any(|u| t.contains(u));
        if !fine {
            continue;
        }
        let got = match &back.rows[0][c] {
            CellValue::DateTime(s) => read_iso(s).map(|r| r.moment),
            _ => None,
        };
        if got != Some(wanted) {
            cut.push(format!("{format} ({t}): {:?}", back.rows[0][c]));
        }
    }
    assert!(cut.is_empty(), "fraction cut: {cut:?}");
}

/// A format that says it stores dates (`types_dates`) gives dates and dates
/// with times back as such, never as text.
#[test]
fn a_format_with_date_types_gives_dates_back() {
    let registry = FormatRegistry::new();
    let source = table();
    let mut wrong = Vec::new();
    for (format, back) in round_trips() {
        if !registry.reader_by_name(&format).unwrap().types_dates() {
            continue;
        }
        for (name, at, is_type) in [
            (
                "day",
                5,
                (|t: &str| t == octa::data::date_infer::DATE_TYPE) as fn(&str) -> bool,
            ),
            // `DateTime` is the name SAS, SPSS and dBASE readers give.
            ("moment", 2, |t: &str| {
                octa::data::date_infer::is_datetime_type(t)
            }),
        ] {
            let Some((c, info)) = column(&back, name) else {
                wrong.push(format!("{format}: no {name}"));
                continue;
            };
            if !is_type(&info.data_type) {
                wrong.push(format!("{format}: {name} is {}", info.data_type));
            }
            for (r, row) in source.rows.iter().enumerate() {
                let same = match (&row[at], back.rows.get(r).and_then(|b| b.get(c))) {
                    // A spreadsheet ends at its last filled row.
                    (CellValue::Null, Some(CellValue::Null) | None) => true,
                    (CellValue::Date(a), Some(CellValue::Date(b))) => a == b,
                    // Excel holds a moment to the millisecond, see above.
                    (CellValue::DateTime(a), Some(CellValue::DateTime(b))) => {
                        let (a, b) = (read_iso(a).unwrap().moment, read_iso(b).map(|x| x.moment));
                        b.is_some_and(|b| (a - b).num_milliseconds().abs() < 1)
                    }
                    _ => false,
                };
                if !same {
                    wrong.push(format!(
                        "{format}: {name} row {r} {:?}",
                        back.rows.get(r).and_then(|b| b.get(c))
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "dates not kept: {wrong:#?}");
}

/// ODS, Avro and ORC have date types; they used to write dates as text.
#[test]
fn ods_avro_and_orc_store_dates_as_dates() {
    let registry = FormatRegistry::new();
    for name in ["ODS", "Avro", "ORC"] {
        assert!(
            registry.reader_by_name(name).unwrap().types_dates(),
            "{name}"
        );
    }
}

#[test]
fn a_time_of_day_stays_within_the_day() {
    let mut past = Vec::new();
    for (format, back) in round_trips() {
        for row in &back.rows {
            for cell in row {
                if let CellValue::Time(ns) = cell
                    && !(0..NANOS_PER_DAY).contains(ns)
                {
                    past.push(format!("{format}: {cell}"));
                }
            }
        }
    }
    assert!(past.is_empty(), "times outside the day: {past:?}");
}

#[test]
fn columns_come_back_in_their_order() {
    let names: Vec<String> = table().columns.iter().map(|c| c.name.clone()).collect();
    let mut moved = Vec::new();
    for (format, back) in round_trips() {
        let got: Vec<String> = back.columns.iter().map(|c| c.name.clone()).collect();
        // Line formats read one column back; only a table that kept every
        // column can be asked about their order.
        let mut sorted_got = got.clone();
        sorted_got.sort();
        let mut sorted_names = names.clone();
        sorted_names.sort();
        if sorted_got == sorted_names && got != names {
            moved.push(format!("{format}: {got:?}"));
        }
    }
    assert!(moved.is_empty(), "columns reordered: {moved:?}");
}

/// Every plain-file writer of a table, with the ending it is saved under. A
/// notebook holds cells, not a table (see [`a_notebook_refuses_a_table`]).
fn plain_file_writers() -> Vec<(&'static str, String)> {
    let registry = FormatRegistry::new();
    registry
        .save_choices()
        .into_iter()
        .filter(|choice| {
            choice.reader != "Jupyter Notebook"
                && registry
                    .reader_by_name(choice.reader)
                    .is_some_and(|r| !r.writes_a_folder() && !r.writes_in_place())
        })
        .map(|choice| (choice.reader, choice.ext().to_string()))
        .collect()
}

/// Text and whole numbers only, which every format can hold.
fn simple_table() -> DataTable {
    DataTable {
        columns: vec![col("name", "Utf8"), col("amount", "Int64")],
        rows: vec![vec![CellValue::String("Ann".into()), CellValue::Int(1)]],
        ..DataTable::empty()
    }
}

/// A writer that truncates the file it replaces leaves nothing behind when
/// the disk fills up or a value is refused half way. The second name of the
/// old file (a hard link) still holds the old bytes only when the new ones
/// were written beside it and moved into place.
#[test]
fn a_save_never_writes_into_the_file_it_replaces() {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let mut ran = 0;
    for (name, ext) in plain_file_writers() {
        let path = dir.path().join(format!("{ran}.{ext}"));
        let old = dir.path().join(format!("{ran}.old"));
        std::fs::write(&path, "the old file").unwrap();
        std::fs::hard_link(&path, &old).unwrap();
        registry
            .reader_by_name(name)
            .unwrap()
            .write_file(&path, &simple_table())
            .unwrap_or_else(|e| panic!("{name} refused a simple table: {e:#}"));
        assert_eq!(
            std::fs::read_to_string(&old).unwrap_or_default(),
            "the old file",
            "{name} (.{ext}) wrote over the old file in place"
        );
        assert_ne!(
            std::fs::read(&path).unwrap(),
            b"the old file",
            "{name} (.{ext}) wrote nothing"
        );
        ran += 1;
    }
    assert!(ran > 10, "only {ran} writers ran");
}

/// A link stays a link, and the file behind it gets the new rows.
#[cfg(unix)]
#[test]
fn a_save_through_a_link_reaches_the_file_behind_it() {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let real_dir = dir.path().join("real");
    std::fs::create_dir(&real_dir).unwrap();
    for (i, (name, ext)) in plain_file_writers().into_iter().enumerate() {
        let real = real_dir.join(format!("{i}.{ext}"));
        let link = dir.path().join(format!("{i}.{ext}"));
        std::fs::write(&real, "the old file").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        registry
            .reader_by_name(name)
            .unwrap()
            .write_file(&link, &simple_table())
            .unwrap_or_else(|e| panic!("{name} refused a simple table: {e:#}"));
        assert!(
            std::fs::symlink_metadata(&link).unwrap().is_symlink(),
            "{name} (.{ext}) replaced the link"
        );
        assert_ne!(
            std::fs::read(&real).unwrap(),
            b"the old file",
            "{name} (.{ext}) left the real file as it was"
        );
    }
}

/// Every plain-file writer's answer to `table`: what it reads back, or the
/// words it refuses it with.
fn answers(table: &DataTable) -> Vec<(&'static str, Result<DataTable, String>)> {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    plain_file_writers()
        .into_iter()
        .map(|(name, ext)| {
            let reader = registry.reader_by_name(name).unwrap();
            let path = dir.path().join(format!("{}.{ext}", name.replace(' ', "_")));
            let answer = match reader.write_file(&path, table) {
                Ok(()) => Ok(reader
                    .read_file(&path)
                    .unwrap_or_else(|e| panic!("{name} wrote a file it cannot read back: {e:#}"))),
                Err(e) => Err(format!("{e:#}")),
            };
            (name, answer)
        })
        .collect()
}

/// Text and Markdown come back as their lines, one text per row.
fn holds_tables(name: &str) -> bool {
    !matches!(name, "Text" | "Markdown")
}

/// An ordinary table saved as a notebook lost every value and said it worked.
#[test]
fn a_notebook_refuses_a_table() {
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("table.ipynb");
    let refused = registry
        .reader_by_name("Jupyter Notebook")
        .unwrap()
        .write_file(&path, &simple_table())
        .unwrap_err();
    assert!(refused.to_string().contains("Type"), "{refused:#}");
    assert!(!path.exists());
}

/// Avro and XML allow few characters in a name. Written anyway, the file was
/// reported as saved and no program could open it.
#[test]
fn a_column_name_is_kept_or_refused_by_name() {
    let name = "Unit price (EUR)";
    let mut table = simple_table();
    table.columns[1].name = name.into();
    for (writer, answer) in answers(&table) {
        match answer {
            // Fixed width has no mark between columns, so a short file with
            // spaces in its names can read back as other columns.
            Ok(back) if holds_tables(writer) && writer != "Fixed-Width" => {
                assert!(
                    column(&back, name).is_some(),
                    "{writer} renamed the column without a word: {:?}",
                    back.columns
                );
            }
            Ok(_) => {}
            Err(why) => assert!(why.contains(name), "{writer} does not say which: {why}"),
        }
    }
}

/// A text column can hold a number the reader or the user put there.
#[test]
fn a_text_column_keeps_every_kind_of_value() {
    let table = DataTable {
        columns: vec![col("mixed", "Utf8")],
        rows: vec![
            vec![CellValue::String("Grüße".into())],
            vec![CellValue::Int(42)],
            vec![CellValue::Float(2.5)],
            vec![CellValue::Bool(true)],
            vec![CellValue::Null],
            vec![CellValue::String("end".into())],
        ],
        ..DataTable::empty()
    };
    for (writer, answer) in answers(&table) {
        let back = answer.unwrap_or_else(|e| panic!("{writer} refused a text column: {e}"));
        if !holds_tables(writer) {
            continue;
        }
        let texts: Vec<String> = (0..back.row_count())
            .map(|r| back.get(r, 0).map(|c| c.to_string()).unwrap_or_default())
            .collect();
        for want in ["Grüße", "42", "2.5", "end"] {
            assert!(
                texts.iter().any(|t| t == want),
                "{writer} lost '{want}': {texts:?}"
            );
        }
    }
}

/// SPSS cut a text at 255 bytes, Stata at 2045, and neither said a word.
#[test]
fn a_long_text_is_kept_or_refused() {
    let long = "ü".repeat(1500);
    let table = DataTable {
        columns: vec![col("note", "Utf8")],
        rows: vec![vec![CellValue::String(long.clone())]],
        ..DataTable::empty()
    };
    for (writer, answer) in answers(&table) {
        match answer {
            // Markdown comes back as the lines of its table: the text must be whole in one.
            Ok(back) if !holds_tables(writer) => assert!(
                (0..back.row_count())
                    .filter_map(|r| back.get(r, 0))
                    .any(|c| c.to_string().contains(&long)),
                "{writer} cut a long text"
            ),
            Ok(back) => assert_eq!(
                (0..back.row_count())
                    .filter_map(|r| back.get(r, back.col_count() - 1))
                    .map(|c| c.to_string())
                    .collect::<String>(),
                long,
                "{writer} cut a long text"
            ),
            Err(why) => assert!(why.contains("note"), "{writer}: {why}"),
        }
    }
}

/// ODS wrote 0 for a value that is no number, dBASE 0 for an empty whole
/// number and 1970 for an empty date and time.
#[test]
fn no_writer_makes_a_value_up() {
    let table = DataTable {
        columns: vec![
            col("id", "Utf8"),
            col("ratio", "Float64"),
            col("count", "Int32"),
            col("moment", "Timestamp(Microsecond, None)"),
        ],
        rows: vec![
            vec![
                CellValue::String("odd".into()),
                CellValue::Float(f64::NAN),
                CellValue::Null,
                CellValue::Null,
            ],
            vec![
                CellValue::String("plain".into()),
                CellValue::Float(1.5),
                CellValue::Int(7),
                CellValue::DateTime("2024-01-01 12:34:56".into()),
            ],
        ],
        ..DataTable::empty()
    };
    for (writer, answer) in answers(&table) {
        let back = answer.unwrap_or_else(|e| panic!("{writer} refused: {e}"));
        if !holds_tables(writer) {
            continue;
        }
        let Some((id, _)) = column(&back, "id") else {
            continue;
        };
        let odd = (0..back.row_count())
            .find(|&r| back.get(r, id).is_some_and(|c| c.to_string() == "odd"))
            .unwrap_or_else(|| panic!("{writer} lost the row"));
        for name in ["ratio", "count", "moment"] {
            let text = column(&back, name)
                .and_then(|(c, _)| back.get(odd, c))
                .map(|c| c.to_string())
                .unwrap_or_default();
            assert!(
                text.is_empty() || text.eq_ignore_ascii_case("nan"),
                "{writer} made up {name} = {text}"
            );
        }
    }
}

/// Decimals and long whole numbers, which a float would round.
#[test]
fn exact_numbers_come_back_digit_for_digit() {
    let table = DataTable {
        columns: vec![
            col("price", "Decimal128(10, 2)"),
            col("big", "Int64"),
            col("tiny", "Float64"),
        ],
        rows: vec![
            vec![
                CellValue::Float(1234.56),
                CellValue::Int(9_007_199_254_740_993),
                CellValue::Float(0.1 + 0.2),
            ],
            vec![CellValue::Float(0.5), CellValue::Int(-1), CellValue::Null],
        ],
        ..DataTable::empty()
    };
    for (writer, answer) in answers(&table) {
        let back = answer.unwrap_or_else(|e| panic!("{writer} refused: {e}"));
        if !holds_tables(writer) {
            continue;
        }
        let text = |name: &str| {
            let (c, _) = column(&back, name).unwrap_or_else(|| panic!("{writer} lost {name}"));
            back.get(0, c).map(|c| c.to_string()).unwrap_or_default()
        };
        assert_eq!(text("price"), "1234.56", "{writer}");
        let (price, _) = column(&back, "price").unwrap();
        assert!(
            !matches!(back.get(0, price), Some(CellValue::String(_))),
            "{writer} made a price column text"
        );
        assert_eq!(text("tiny"), "0.30000000000000004", "{writer}");
        assert_eq!(text("big"), "9007199254740993", "{writer}");
    }
}

/// Two columns of one name: formats that name every value kept only one of
/// them, dBASE gave both the second one's values, and SPSS wrote a file nothing
/// opens.
#[test]
fn two_columns_of_one_name_are_both_kept_or_refused() {
    let mut table = simple_table();
    table.columns = vec![col("same", "Int64"), col("same", "Int64")];
    table.rows = vec![vec![CellValue::Int(1), CellValue::Int(2)]];
    for (writer, answer) in answers(&table) {
        match answer {
            Ok(back) if holds_tables(writer) => {
                let cells: Vec<String> = (0..back.col_count())
                    .map(|c| back.get(0, c).map(|v| v.to_string()).unwrap_or_default())
                    .map(|v| v.trim_end_matches(".0").to_string())
                    .collect();
                assert_eq!(cells, ["1", "2"], "{writer} changed or lost a column");
            }
            Ok(_) => {}
            Err(why) => assert!(why.contains("same"), "{writer} does not say which: {why}"),
        }
    }
}

/// A cell of another kind than its column: the writer keeps it, refuses the
/// table, or leaves it empty AND names it, before the save (the app asks) and
/// after it (the command line and MCP say so). Parquet, Arrow and ORC dropped
/// such values without a word, and `2.5` in a whole-number column became 2.
#[test]
fn a_value_that_does_not_fit_is_kept_refused_or_named() {
    use CellValue::*;
    use octa::formats::emptied;
    let s = |t: &str| String(t.into());
    let cases = [
        ("Int64", s("abc")),
        ("Int64", Float(2.5)),
        ("Int8", Int(300)),
        ("UInt32", Int(-1)),
        ("Float64", s("abc")),
        ("Boolean", s("maybe")),
        ("Date32", s("soon")),
        ("Date32", DateTime("2024-01-01 10:00:00".into())),
        ("Timestamp(Microsecond, None)", s("soon")),
        ("Timestamp(Microsecond, None)", Date("2024-01-01".into())),
        ("Time64(Microsecond)", s("noon")),
        ("Duration(Microsecond)", s("long")),
    ];
    let registry = FormatRegistry::new();
    let dir = tempfile::tempdir().unwrap();
    let (mut wrong, mut named) = (Vec::new(), std::collections::BTreeSet::new());
    for choice in registry.save_choices() {
        let Some(writer) = registry.reader_by_name(choice.reader) else {
            continue;
        };
        if writer.writes_a_folder() || writer.writes_in_place() || !holds_tables(writer.name()) {
            continue;
        }
        for (data_type, cell) in &cases {
            let table = DataTable {
                columns: vec![col("id", "Utf8"), col("odd", data_type)],
                rows: vec![vec![s("row"), cell.clone()], vec![s("blank"), Null]],
                ..DataTable::empty()
            };
            let path = dir.path().join(format!("odd.{}", choice.ext()));
            emptied::take();
            let before: Vec<usize> = writer.emptied(&table).iter().map(|e| e.count).collect();
            let written = writer.write_file(&path, &table);
            let after: Vec<usize> = emptied::take().iter().map(|e| e.count).collect();
            if written.is_err() {
                continue;
            }
            let back = writer.read_file(&path).unwrap();
            let held = column(&back, "odd")
                .and_then(|(c, _)| back.get(0, c))
                .map(|c| c.to_string())
                .unwrap_or_default();
            let said = (before.as_slice(), after.as_slice());
            let right = match held.is_empty() {
                true => said == (&[1], &[1]),
                // A value that stays is not cut either.
                false => said == (&[], &[]) && (*cell != Float(2.5) || held == "2.5"),
            };
            if !right {
                wrong.push(format!(
                    "{}: {cell:?} in {data_type} came back as {held:?}, said {said:?}",
                    choice.reader
                ));
            }
            if !before.is_empty() {
                named.insert(choice.reader);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(
        named.len(),
        3,
        "Parquet, Arrow and ORC are typed: {named:?}"
    );
}

/// Text in a file that states its column types is text, whatever it looks
/// like. A version `1.10` was read as the number 1.1, so converting a Parquet
/// file changed it, and a database file with such a column refused every save
/// as a changed column.
#[test]
fn text_in_a_typed_file_stays_text() {
    let source = DataTable {
        columns: vec![
            col("version", "Utf8"),
            col("price", "Utf8"),
            col("day", "Utf8"),
        ],
        rows: [
            ["1.10", "1.234,50", "2024-02-29"],
            ["2.50", "3,5", "1999-12-31"],
        ]
        .map(|r| r.map(|t| CellValue::String(t.into())).to_vec())
        .to_vec(),
        ..DataTable::empty()
    };
    let dir = tempfile::tempdir().unwrap();
    let registry = FormatRegistry::new();
    for ext in ["parquet", "arrow", "orc", "avro"] {
        let path = dir.path().join(format!("t.{ext}"));
        let writer = registry.reader_for_path(&path).unwrap();
        writer.write_file(&path, &source).unwrap();
        let read = octa::formats::read_table_auto(&path, None, u64::MAX).unwrap();
        assert_eq!(read.rows, source.rows, "{ext}");
        assert!(read.columns.iter().all(|c| c.data_type == "Utf8"), "{ext}");
    }
}
