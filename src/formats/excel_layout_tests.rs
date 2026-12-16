use super::*;
use rust_xlsxwriter::{Format, Workbook};

fn book(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("layout.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet().set_name("Data").unwrap();
    for r in 0..6u32 {
        for c in 0..4u16 {
            ws.write_string(r, c, format!("r{r}c{c}")).unwrap();
        }
    }
    ws.set_row_hidden(2).unwrap();
    ws.set_row_hidden(4).unwrap();
    ws.set_column_hidden(1).unwrap();
    ws.merge_range(5, 0, 5, 2, "merged", &Format::new())
        .unwrap();
    wb.add_worksheet()
        .set_name("Secret")
        .unwrap()
        .set_hidden(true);
    wb.add_worksheet()
        .set_name("Deep")
        .unwrap()
        .set_very_hidden(true);
    wb.add_worksheet().set_name("Plain").unwrap();
    wb.save(&path).unwrap();
    path
}

#[test]
fn hidden_rows_columns_and_merges_are_read_from_the_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let l = sheet_layout(&book(dir.path()), "Data").unwrap();
    assert_eq!(l.hidden_rows, vec![2, 4]);
    assert_eq!(l.hidden_cols, vec![1]);
    assert_eq!(l.merges, vec![((5, 0), (5, 2))]);
}

#[test]
fn sheet_states_name_hidden_and_very_hidden_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let s = sheet_states(&book(dir.path())).unwrap();
    assert_eq!(
        s,
        vec![
            ("Data".to_string(), SheetState::Visible),
            ("Secret".to_string(), SheetState::Hidden),
            ("Deep".to_string(), SheetState::VeryHidden),
            ("Plain".to_string(), SheetState::Visible),
        ]
    );
}

#[test]
fn a_sheet_without_any_of_it_has_an_empty_layout() {
    let dir = tempfile::tempdir().unwrap();
    let l = sheet_layout(&book(dir.path()), "Plain").unwrap();
    assert_eq!(l, SheetLayout::default());
}

#[test]
fn a_column_range_marked_hidden_hides_every_column_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cols.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet().set_name("S").unwrap();
    ws.write_string(0, 0, "x").unwrap();
    ws.set_column_range_hidden(1, 3).unwrap();
    wb.save(&path).unwrap();
    assert_eq!(sheet_layout(&path, "S").unwrap().hidden_cols, vec![1, 2, 3]);
}

#[test]
fn an_unknown_sheet_name_is_an_error_naming_it() {
    let dir = tempfile::tempdir().unwrap();
    let e = sheet_layout(&book(dir.path()), "Nope").unwrap_err();
    assert!(format!("{e:#}").contains("Nope"));
}

#[test]
fn a1_refs_parse_to_zero_based_positions() {
    assert_eq!(a1("A1"), Some((0, 0)));
    assert_eq!(a1("B3"), Some((2, 1)));
    assert_eq!(a1("AA10"), Some((9, 26)));
    assert_eq!(a1("$C$2"), Some((1, 2)));
    assert_eq!(a1("7"), None);
}
