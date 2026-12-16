use super::*;
use rust_xlsxwriter::Formula;

/// A sheet that starts at B3, with a gap row and formulas in two columns far
/// apart.
fn offset_workbook(path: &Path) {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("Orders").unwrap();
    for (col, name) in ["item", "qty", "paid", "", "", "", "total"]
        .iter()
        .enumerate()
    {
        if !name.is_empty() {
            sheet.write_string(2, col as u16 + 1, *name).unwrap();
        }
    }
    for (i, (item, qty, paid)) in [("tea", 2.0, true), ("cake", 3.0, false)]
        .iter()
        .enumerate()
    {
        // Excel rows 4 and 6, so row 5 between them is blank.
        let row = 3 + i as u32 * 2;
        sheet.write_string(row, 1, *item).unwrap();
        sheet.write_number(row, 2, *qty).unwrap();
        sheet.write_boolean(row, 3, *paid).unwrap();
        let r = row + 1;
        sheet
            .write_formula(
                row,
                7,
                Formula::new(format!("=C{r}*2")).set_result((qty * 2.0).to_string()),
            )
            .unwrap();
    }
    sheet
        .write_formula(3, 10, Formula::new("=H4").set_result("4"))
        .unwrap();
    book.add_worksheet()
        .set_name("Notes")
        .unwrap()
        .write_string(0, 0, "note")
        .unwrap();
    book.save(path).unwrap();
}

fn names(columns: &[ColumnInfo]) -> Vec<&str> {
    columns.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn one_pass_reads_what_two_passes_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orders.xlsx");
    offset_workbook(&path);

    let mut book = open_workbook_auto(&path).unwrap();
    let Sheets::Xlsx(xlsx) = &mut book else {
        panic!("an .xlsx opens as Xlsx");
    };
    let (columns, rows, formulas) = read_xlsx_cells(xlsx, "Orders").unwrap().unwrap().whole();
    let (twice_columns, twice_rows, twice_formulas) = read_cells_twice(&mut book, "Orders")
        .unwrap()
        .unwrap()
        .whole();

    assert_eq!(names(&columns), names(&twice_columns));
    assert_eq!(rows, twice_rows);
    assert_eq!(formulas, twice_formulas);

    // The header is row 3, from column B to column K, the last one holding a
    // value; the table's (0, 0) is B4.
    assert_eq!(
        names(&columns),
        [
            "item", "qty", "paid", "Column4", "Column5", "Column6", "total", "Column8", "Column9",
            "Column10"
        ]
    );
    assert_eq!(rows.len(), 3, "two rows and the blank one between them");
    assert_eq!(rows[0][0], CellValue::String("tea".into()));
    assert_eq!(rows[2][2], CellValue::Bool(false));
    assert!(rows[1].iter().all(|c| *c == CellValue::Null));
    assert_eq!(formulas.get(&(0, 6)).map(String::as_str), Some("=C4*2"));
    assert_eq!(formulas.get(&(2, 6)).map(String::as_str), Some("=C6*2"));
    assert_eq!(formulas.get(&(0, 9)).map(String::as_str), Some("=H4"));
    assert_eq!(formulas.len(), 3);
}

#[test]
fn every_sheet_comes_from_one_open_as_it_would_from_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orders.xlsx");
    offset_workbook(&path);

    let names = ExcelReader.table_names(&path).unwrap().unwrap();
    assert_eq!(names, ["Orders", "Notes"]);

    let mut asked = names.clone();
    asked.insert(1, "Missing".to_string());
    let read = ExcelReader.read_tables(&path, &asked);
    assert_eq!(read.len(), 3);
    for (name, result) in asked.iter().zip(&read) {
        match ExcelReader.read_table(&path, name) {
            Ok(alone) => {
                let together = result.as_ref().unwrap();
                assert_eq!(together.rows, alone.rows, "{name}");
                assert_eq!(together.formulas, alone.formulas, "{name}");
            }
            Err(_) => assert!(result.is_err(), "{name} is not in the workbook"),
        }
    }
}

#[test]
fn a_sheet_without_values_opens_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blank.xlsx");
    let mut book = Workbook::new();
    book.add_worksheet();
    book.save(&path).unwrap();
    let table = ExcelReader.read_file(&path).unwrap();
    assert_eq!(table.col_count(), 0);
}

/// A sheet holding a title, then two tables side by side, then a third under
/// them with a formula; and a second sheet holding one ordinary table.
fn three_tables_workbook(path: &Path) {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("Report").unwrap();
    sheet.write_string(0, 0, "Quarterly report").unwrap();
    for (col, name) in ["region", "sales"].iter().enumerate() {
        sheet.write_string(2, col as u16, *name).unwrap();
    }
    for (i, (region, sales)) in [("North", 10.0), ("South", 20.0)].iter().enumerate() {
        sheet.write_string(3 + i as u32, 0, *region).unwrap();
        sheet.write_number(3 + i as u32, 1, *sales).unwrap();
    }
    for (col, name) in ["month", "visits", "share"].iter().enumerate() {
        sheet.write_string(2, 4 + col as u16, *name).unwrap();
    }
    sheet.write_string(3, 4, "Jan").unwrap();
    sheet.write_number(3, 5, 100.0).unwrap();
    sheet.write_number(3, 6, 0.5).unwrap();
    // Below both, after a blank row: a table whose second column is a formula.
    sheet.write_string(6, 1, "item").unwrap();
    sheet.write_string(6, 2, "double").unwrap();
    sheet.write_string(7, 1, "tea").unwrap();
    sheet
        .write_formula(7, 2, Formula::new("=B4*2").set_result("20"))
        .unwrap();
    let plain = book.add_worksheet().set_name("Plain").unwrap();
    plain.write_string(0, 0, "a").unwrap();
    plain.write_number(1, 0, 1.0).unwrap();
    book.save(path).unwrap();
}

#[test]
fn tables_on_one_sheet_are_listed_after_it_and_read_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.xlsx");
    three_tables_workbook(&path);

    let listed = ExcelReader.list_tables(&path).unwrap().unwrap();
    let listed: Vec<(&str, Vec<&str>, Option<usize>)> = listed
        .iter()
        .map(|t| (t.name.as_str(), names(&t.columns), t.row_count))
        .collect();
    assert_eq!(listed[0].0, "Report");
    assert_eq!(
        &listed[1..4],
        [
            ("Report, table 1", vec!["region", "sales"], Some(2)),
            ("Report, table 2", vec!["month", "visits", "share"], Some(1)),
            ("Report, table 3", vec!["item", "double"], Some(1)),
        ]
    );
    // An ordinary sheet lists just itself.
    assert_eq!(listed[4].0, "Plain");
    assert_eq!(listed.len(), 5);

    let second = ExcelReader.read_table(&path, "Report, table 2").unwrap();
    assert_eq!(names(&second.columns), ["month", "visits", "share"]);
    assert_eq!(second.columns[1].data_type, "Int64");
    assert_eq!(
        second.rows,
        [vec![
            CellValue::String("Jan".into()),
            CellValue::Int(100),
            CellValue::Float(0.5),
        ]]
    );
    let third = ExcelReader.read_table(&path, "Report, table 3").unwrap();
    assert_eq!(
        third.formulas.get(&(0, 1)).map(String::as_str),
        Some("=B4*2")
    );
    assert_eq!(third.formulas.len(), 1);

    assert!(ExcelReader.read_table(&path, "Report, table 4").is_err());
    // The sheet itself still reads whole, as it always did.
    let whole = ExcelReader.read_table(&path, "Report").unwrap();
    assert_eq!(whole.columns[0].name, "Quarterly report");
}

#[test]
fn reading_a_sheet_notes_its_tables_for_the_offer_to_open_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.xlsx");
    three_tables_workbook(&path);
    let names = ExcelReader.table_names(&path).unwrap().unwrap();
    let _ = ExcelReader.read_tables(&path, &names);
    assert_eq!(
        tables_in_sheet(&path, "Report"),
        ["Report, table 1", "Report, table 2", "Report, table 3"]
    );
    assert!(tables_in_sheet(&path, "Plain").is_empty());
}

/// Regenerates `samples/features/several_tables.xlsx`:
/// `cargo test --lib write_sheet_tables_sample -- --ignored`.
#[test]
#[ignore]
fn write_sheet_tables_sample() {
    three_tables_workbook(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/features/several_tables.xlsx"),
    );
}

#[test]
fn writing_an_excel_file_to_another_ending_is_refused_with_the_xlsx_name() {
    let dir = tempfile::tempdir().unwrap();
    let t = DataTable {
        columns: vec![ColumnInfo {
            name: "a".into(),
            data_type: "Int64".into(),
        }],
        rows: vec![vec![CellValue::Int(1)]],
        ..DataTable::empty()
    };
    for ext in ["xls", "xlsm", "xlsb", "xlm"] {
        let path = dir.path().join(format!("book.{ext}"));
        let err = ExcelReader.write_file(&path, &t).unwrap_err();
        assert!(format!("{err:#}").contains("book.xlsx"), "{err:#}");
        assert!(!path.exists());
    }
    ExcelReader
        .write_file(&dir.path().join("book.xlsx"), &t)
        .unwrap();
}

#[test]
fn xlsx_instead_names_the_xlsx_for_read_only_endings() {
    assert_eq!(
        xlsx_instead(Path::new("/d/Book.XLSM")),
        Some(PathBuf::from("/d/Book.xlsx"))
    );
    assert_eq!(xlsx_instead(Path::new("/d/b.xlsx")), None);
    assert_eq!(xlsx_instead(Path::new("/d/b.csv")), None);
}

#[test]
fn dates_times_and_durations_read_as_what_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dates.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let day = Format::new().set_num_format("yyyy-mm-dd");
    let stamp = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss");
    let clock = Format::new().set_num_format("hh:mm:ss");
    let span = Format::new().set_num_format("[h]:mm:ss");
    for (c, name) in ["day", "stamp", "clock", "span", "mixed"]
        .iter()
        .enumerate()
    {
        ws.write_string(0, c as u16, *name).unwrap();
    }
    ws.write_datetime_with_format(1, 0, ExcelDateTime::from_ymd(2024, 3, 15).unwrap(), &day)
        .unwrap();
    ws.write_datetime_with_format(
        1,
        1,
        ExcelDateTime::parse_from_str("2024-03-15 13:45:00").unwrap(),
        &stamp,
    )
    .unwrap();
    ws.write_datetime_with_format(1, 2, ExcelDateTime::from_hms(13, 45, 0).unwrap(), &clock)
        .unwrap();
    ws.write_number_with_format(1, 3, 26.5 / 24.0, &span)
        .unwrap();
    // A whole day and a date-time in one column: the column is a timestamp.
    ws.write_datetime_with_format(1, 4, ExcelDateTime::from_ymd(2024, 3, 15).unwrap(), &stamp)
        .unwrap();
    ws.write_datetime_with_format(
        2,
        4,
        ExcelDateTime::parse_from_str("2024-03-16 08:00:00").unwrap(),
        &stamp,
    )
    .unwrap();
    wb.save(&path).unwrap();

    let t = ExcelReader.read_file(&path).unwrap();
    assert_eq!(t.rows[0][0], CellValue::Date("2024-03-15".into()));
    assert_eq!(t.columns[0].data_type, "Date32");
    assert_eq!(
        t.rows[0][1],
        CellValue::DateTime("2024-03-15 13:45:00".into())
    );
    assert_eq!(t.columns[1].data_type, "Timestamp(Microsecond, None)");
    assert_eq!(t.rows[0][2], CellValue::Time(49_500_000_000_000));
    assert_eq!(t.rows[0][3], CellValue::Duration(95_400_000_000_000));
    assert_eq!(
        t.rows[0][4],
        CellValue::DateTime("2024-03-15 00:00:00".into())
    );
    assert_eq!(
        t.rows[1][4],
        CellValue::DateTime("2024-03-16 08:00:00".into())
    );
    assert_eq!(t.columns[4].data_type, "Timestamp(Microsecond, None)");
}

#[test]
fn a_1904_workbook_date_lands_on_the_same_day() {
    use calamine::ExcelDateTimeType::DateTime;
    // 2024-03-15 is serial 45366 counted from 1900 and 43904 counted from 1904.
    let d1900 = calamine::ExcelDateTime::new(45366.0, DateTime, false);
    let d1904 = calamine::ExcelDateTime::new(43904.0, DateTime, true);
    assert_eq!(
        excel_date_cell(&d1900),
        CellValue::Date("2024-03-15".into())
    );
    assert_eq!(
        excel_date_cell(&d1904),
        CellValue::Date("2024-03-15".into())
    );
    let ms = calamine::ExcelDateTime::new(45366.5 + 0.25 / 86_400.0, DateTime, false);
    assert_eq!(
        excel_date_cell(&ms),
        CellValue::DateTime("2024-03-15 12:00:00.250".into())
    );
}

#[test]
fn a_sheet_table_knows_where_it_sits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offset.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Data").unwrap();
    // Header at C3, two rows below it.
    ws.write_string(2, 2, "a").unwrap();
    ws.write_string(2, 3, "b").unwrap();
    for (r, (x, y)) in [(1.0, 2.0), (3.0, 4.0)].into_iter().enumerate() {
        ws.write_number(3 + r as u32, 2, x).unwrap();
        ws.write_number(3 + r as u32, 3, y).unwrap();
    }
    wb.save(&path).unwrap();

    let t = ExcelReader.read_table(&path, "Data").unwrap();
    let o = t.sheet_origin.expect("a sheet table has an origin");
    assert_eq!(o.sheet, "Data");
    assert_eq!(o.header_row, Some(2));
    assert_eq!(o.row_tags, vec![Some(3), Some(4)]);
    assert_eq!(o.col_tags, vec![Some(2), Some(3)]);
    // The baseline is the GUI's job, after its load passes.
    assert!(!o.has_baseline);
}

/// Excel stores every number as a float, so a column of 1, 2, 3 came back as
/// 1.0, 2.0, 3.0. A column whose every number is whole is a whole-number
/// column; one fraction, or a number past what a float holds exactly, keeps
/// the column a float.
#[test]
fn a_column_of_whole_numbers_reads_as_whole_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("whole.xlsx");
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    for (col, name) in ["qty", "price", "huge"].iter().enumerate() {
        sheet.write_string(0, col as u16, *name).unwrap();
    }
    for (row, (qty, price, huge)) in [(1.0, 1.5, 1e16), (2.0, 2.0, 3.0)].iter().enumerate() {
        let row = row as u32 + 1;
        sheet.write_number(row, 0, *qty).unwrap();
        sheet.write_number(row, 1, *price).unwrap();
        sheet.write_number(row, 2, *huge).unwrap();
    }
    // A gap stays empty and does not stop the column being whole.
    sheet.write_number(4, 0, -7.0).unwrap();
    book.save(&path).unwrap();

    let table = ExcelReader.read_file(&path).unwrap();
    let types: Vec<&str> = table.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["Int64", "Float64", "Float64"]);
    let qty: Vec<&CellValue> = table.rows.iter().map(|r| &r[0]).collect();
    assert_eq!(
        qty,
        [
            &CellValue::Int(1),
            &CellValue::Int(2),
            &CellValue::Null,
            &CellValue::Int(-7)
        ]
    );
    assert_eq!(table.rows[1][1], CellValue::Float(2.0));
}

/// An error cell reads as the text Excel shows, as an ODS one does.
#[test]
fn an_error_cell_reads_as_excel_shows_it() {
    use calamine::CellErrorType as E;
    let shown: Vec<CellValue> = [E::Div0, E::NA, E::Ref, E::Value, E::Name]
        .into_iter()
        .map(|e| cell_value(Data::Error(e)))
        .collect();
    let want = ["#DIV/0!", "#N/A", "#REF!", "#VALUE!", "#NAME?"];
    assert_eq!(shown, want.map(|t| CellValue::String(t.into())).to_vec());
}

/// Sheet `Data`: header `id, name, region, amount` in row 1 with `name` and
/// `region` merged over it (B1:C1, `region` kept in the covered cell), six
/// data rows, rows 4 and 6 hidden, column C hidden, and `North` merged down
/// C2:C4. Then a hidden sheet and a very hidden one.
fn hidden_and_merged_workbook(path: &Path) {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("Data").unwrap();
    sheet.write_string(0, 0, "id").unwrap();
    sheet
        .merge_range(0, 1, 0, 2, "name", &Format::new())
        .unwrap();
    sheet.write_string(0, 2, "region").unwrap();
    sheet.write_string(0, 3, "amount").unwrap();
    let rows = [
        ("Ana", "North", 10.0),
        ("Ben", "", 20.0),
        ("Cleo", "", 30.0),
        ("Dan", "South", 40.0),
        ("Eve", "East", 50.0),
        ("Finn", "West", 60.0),
    ];
    for (i, (name, region, amount)) in rows.iter().enumerate() {
        let r = i as u32 + 1;
        sheet.write_number(r, 0, f64::from(r)).unwrap();
        sheet.write_string(r, 1, *name).unwrap();
        if !region.is_empty() {
            sheet.write_string(r, 2, *region).unwrap();
        }
        sheet.write_number(r, 3, *amount).unwrap();
    }
    sheet
        .merge_range(1, 2, 3, 2, "North", &Format::new())
        .unwrap();
    sheet.set_row_hidden(3).unwrap();
    sheet.set_row_hidden(5).unwrap();
    sheet.set_column_hidden(2).unwrap();
    let secret = book.add_worksheet().set_name("Secret").unwrap();
    secret.write_string(0, 0, "code").unwrap();
    secret.write_number(1, 0, 7.0).unwrap();
    secret.set_hidden(true);
    let deep = book.add_worksheet().set_name("Deep").unwrap();
    deep.write_string(0, 0, "x").unwrap();
    deep.set_very_hidden(true);
    book.save(path).unwrap();
}

fn hidden_and_merged() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hidden.xlsx");
    hidden_and_merged_workbook(&path);
    (dir, path)
}

#[test]
fn merged_cells_repeat_their_value_below_the_header() {
    let (_dir, path) = hidden_and_merged();
    let t = ExcelReader.read_table(&path, "Data").unwrap();
    let region: Vec<&CellValue> = t.rows.iter().map(|r| &r[2]).collect();
    let north = CellValue::String("North".into());
    assert_eq!(
        &region[..4],
        [&north, &north, &north, &CellValue::String("South".into())]
    );
}

#[test]
fn a_merge_over_the_header_does_not_rename_columns() {
    let (_dir, path) = hidden_and_merged();
    let t = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(names(&t.columns), ["id", "name", "region", "amount"]);
}

#[test]
fn hidden_rows_are_hidden_in_the_table() {
    let (_dir, path) = hidden_and_merged();
    let t = ExcelReader.read_table(&path, "Data").unwrap();
    assert_eq!(t.hidden_rows, [2, 4].into());
    // Every row is still there, for the command line and the tools.
    assert_eq!(t.row_count(), 6);
}

#[test]
fn hidden_columns_are_reported_for_the_tab() {
    let (_dir, path) = hidden_and_merged();
    let names = ExcelReader.table_names(&path).unwrap().unwrap();
    let _ = ExcelReader.read_tables(&path, &names);
    let note = layout_in_sheet(&path, "Data").unwrap();
    assert_eq!(note.hidden_cols, vec![2]);
    assert_eq!(note.hidden_rows, 2);
    assert_eq!(note.sheet_state, SheetState::Visible);
    assert_eq!(
        layout_in_sheet(&path, "Secret").unwrap().sheet_state,
        SheetState::Hidden
    );
}

#[test]
fn hidden_sheets_are_counted() {
    let (_dir, path) = hidden_and_merged();
    let _ = ExcelReader.read_table(&path, "Data").unwrap();
    let note = layout_in_sheet(&path, "Data").unwrap();
    assert_eq!((note.hidden_sheets, note.very_hidden_sheets), (1, 1));
    let text = note.text().unwrap();
    assert!(
        text.contains("2 rows") && text.contains("1 column"),
        "{text}"
    );
}

/// A table found on a sheet gets the merges and hidden rows that fall in it,
/// counted from its own header.
#[test]
fn a_table_found_on_a_sheet_takes_its_own_hidden_rows_and_merges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two.xlsx");
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("Report").unwrap();
    for (c, h) in ["a", "b"].iter().enumerate() {
        sheet.write_string(0, c as u16, *h).unwrap();
        sheet.write_string(0, c as u16 + 3, *h).unwrap();
    }
    for r in 1..=3u32 {
        sheet.write_number(r, 0, f64::from(r)).unwrap();
        sheet.write_number(r, 1, f64::from(r)).unwrap();
        sheet.write_number(r, 3, f64::from(r)).unwrap();
    }
    // The second table's `b` is one merged cell over its three rows.
    sheet.merge_range(1, 4, 3, 4, "x", &Format::new()).unwrap();
    sheet.set_row_hidden(2).unwrap();
    book.save(&path).unwrap();

    let t = ExcelReader.read_table(&path, "Report, table 2").unwrap();
    let b: Vec<&CellValue> = t.rows.iter().map(|r| &r[1]).collect();
    let x = CellValue::String("x".into());
    assert_eq!(b, [&x, &x, &x]);
    assert_eq!(t.hidden_rows, [1].into());
    assert_eq!(
        layout_in_sheet(&path, "Report, table 2")
            .unwrap()
            .hidden_rows,
        1
    );
}

/// Regenerates `samples/features/hidden_and_merged.xlsx`:
/// `cargo test --lib write_hidden_and_merged_sample -- --ignored`.
#[test]
#[ignore]
fn write_hidden_and_merged_sample() {
    hidden_and_merged_workbook(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/features/hidden_and_merged.xlsx"),
    );
}

/// A title above a merged `2025` / `2026` row above `Q1 Q2` (the
/// two-row-header sample): the one-row merges are not filled, and the header
/// banner still offers both rows.
#[test]
fn a_merged_group_row_is_still_offered_as_part_of_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two_rows.xlsx");
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("Sales").unwrap();
    sheet.write_string(0, 0, "Sales by quarter").unwrap();
    sheet
        .merge_range(2, 1, 2, 2, "2025", &Format::new())
        .unwrap();
    sheet
        .merge_range(2, 3, 2, 4, "2026", &Format::new())
        .unwrap();
    for (c, h) in ["Region", "Q1", "Q2", "Q1", "Q2"].iter().enumerate() {
        sheet.write_string(3, c as u16, *h).unwrap();
    }
    sheet.write_string(4, 0, "North").unwrap();
    for c in 1..5u16 {
        sheet.write_number(4, c, f64::from(c)).unwrap();
    }
    book.save(&path).unwrap();

    let t = ExcelReader.read_file(&path).unwrap();
    assert_eq!(t.rows[1][1], CellValue::String("2025".into()));
    assert_eq!(t.rows[1][2], CellValue::Null);
    let s = crate::data::header_rows::suggest(&t).expect("a header suggestion");
    assert_eq!((s.first, s.last), (1, 2));
}

#[test]
fn both_kinds_of_hidden_sheet_read_as_one_sentence() {
    let note = SheetNote {
        hidden_rows: 0,
        hidden_cols: Vec::new(),
        hidden_sheets: 1,
        very_hidden_sheets: 2,
        sheet_state: SheetState::Visible,
    };
    let text = note.text().unwrap();
    assert_eq!(text.matches('.').count(), 1, "{text}");
    assert!(text.contains('1') && text.contains('2'), "{text}");
}

#[test]
fn the_note_drops_columns_the_user_showed_again() {
    let note = SheetNote {
        hidden_rows: 0,
        hidden_cols: vec![2],
        hidden_sheets: 0,
        very_hidden_sheets: 0,
        sheet_state: SheetState::Visible,
    };
    let hidden = std::collections::HashSet::from([2usize]);
    assert!(note.text_in_effect(&hidden, false, 5).is_some());
    assert!(
        note.text_in_effect(&std::collections::HashSet::new(), false, 5)
            .is_none()
    );
    // Excel hides every column: the tab shows all, the note stays.
    let all = SheetNote {
        hidden_cols: vec![0, 1],
        ..note
    };
    assert!(
        all.text_in_effect(&std::collections::HashSet::new(), false, 2)
            .is_some()
    );
}

/// Title in A1, a subtitle merged over A2:E2, the real header in row 3.
/// The one-row merge is not filled, so the subtitle row is not offered.
#[test]
fn a_merged_subtitle_is_not_offered_as_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("subtitle.xlsx");
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("S").unwrap();
    sheet.write_string(0, 0, "Report").unwrap();
    sheet
        .merge_range(1, 0, 1, 4, "Figures in euro", &Format::new())
        .unwrap();
    for (c, h) in ["Region", "Q1", "Q2", "Q3", "Q4"].iter().enumerate() {
        sheet.write_string(2, c as u16, *h).unwrap();
    }
    for r in 3..8u32 {
        sheet.write_string(r, 0, format!("R{r}")).unwrap();
        for c in 1..5u16 {
            sheet
                .write_number(r, c, f64::from(r) + f64::from(c))
                .unwrap();
        }
    }
    book.save(&path).unwrap();

    let t = ExcelReader.read_file(&path).unwrap();
    let want = ["Region", "Q1", "Q2", "Q3", "Q4"];
    match crate::data::header_rows::suggest(&t) {
        Some(s) => {
            let row =
                |i: usize| -> Vec<String> { t.rows[i].iter().map(|c| c.to_string()).collect() };
            assert_eq!(s.first, s.last, "one header row");
            assert_eq!(row(s.last), want);
        }
        None => assert_eq!(names(&t.columns), want),
    }
}

/// A section band merged across the full width between numeric data rows
/// leaves those columns numeric.
#[test]
fn a_section_band_keeps_number_columns_numeric() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("band.xlsx");
    let mut book = Workbook::new();
    let sheet = book.add_worksheet().set_name("S").unwrap();
    for (c, h) in ["Region", "Q1", "Q2"].iter().enumerate() {
        sheet.write_string(0, c as u16, *h).unwrap();
    }
    for r in 1..7u32 {
        if r == 3 {
            sheet
                .merge_range(r, 0, r, 2, "Section two", &Format::new())
                .unwrap();
            continue;
        }
        sheet.write_string(r, 0, "x").unwrap();
        sheet.write_number(r, 1, f64::from(r)).unwrap();
        sheet.write_number(r, 2, f64::from(r) + 0.5).unwrap();
    }
    book.save(&path).unwrap();

    let t = ExcelReader.read_file(&path).unwrap();
    assert_eq!(t.rows[2][1], CellValue::Null);
    assert!(
        matches!(t.columns[1].data_type.as_str(), "Int64" | "Float64"),
        "{:?}",
        t.columns[1].data_type
    );
    assert!(
        matches!(t.columns[2].data_type.as_str(), "Int64" | "Float64"),
        "{:?}",
        t.columns[2].data_type
    );
}
