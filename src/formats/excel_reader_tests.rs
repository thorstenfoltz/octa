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
    let (columns, rows, formulas) = read_xlsx_cells(xlsx, "Orders").unwrap().unwrap();
    let (twice_columns, twice_rows, twice_formulas) =
        read_cells_twice(&mut book, "Orders").unwrap().unwrap();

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
