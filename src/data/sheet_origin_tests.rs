use super::*;
use crate::data::ColumnInfo;

#[test]
fn at_tags_rows_below_the_header_and_columns_beside_it() {
    let o = SheetOrigin::at("S", (2, 3), 2, 2);
    assert_eq!(o.header_row, Some(2));
    assert_eq!(o.row_tags, vec![Some(3), Some(4)]);
    assert_eq!(o.col_tags, vec![Some(3), Some(4)]);
    assert!(!o.has_baseline);
}

/// Header in row 0, four rows below, three columns from column A, baseline taken.
pub(super) fn sheet_table() -> DataTable {
    let mut t = DataTable {
        columns: ["a", "b", "c"]
            .iter()
            .map(|n| ColumnInfo {
                name: n.to_string(),
                data_type: "Int64".into(),
            })
            .collect(),
        rows: (0..4)
            .map(|r| (0..3).map(|c| CellValue::Int(r * 10 + c)).collect())
            .collect(),
        ..DataTable::empty()
    };
    t.sheet_origin = Some(SheetOrigin::at("S", (0, 0), 4, 3));
    t.snapshot_sheet_origin();
    t
}

fn rows(t: &DataTable) -> Vec<Option<i64>> {
    t.sheet_origin.as_ref().unwrap().row_tags.clone()
}

fn cols(t: &DataTable) -> Vec<Option<u32>> {
    t.sheet_origin.as_ref().unwrap().col_tags.clone()
}

#[test]
fn row_tags_follow_inserts_deletes_moves_and_undo() {
    let mut t = sheet_table();
    t.insert_row(1);
    assert_eq!(rows(&t), vec![Some(1), None, Some(2), Some(3), Some(4)]);
    t.undo();
    assert_eq!(rows(&t), vec![Some(1), Some(2), Some(3), Some(4)]);
    t.delete_row(0);
    assert_eq!(rows(&t), vec![Some(2), Some(3), Some(4)]);
    t.undo();
    assert_eq!(rows(&t), vec![Some(1), Some(2), Some(3), Some(4)]);
    t.redo();
    assert_eq!(rows(&t), vec![Some(2), Some(3), Some(4)]);
    t.undo();
    t.move_row(0, 3);
    assert_eq!(rows(&t), vec![Some(2), Some(3), Some(4), Some(1)]);
    t.undo();
    assert_eq!(rows(&t), vec![Some(1), Some(2), Some(3), Some(4)]);
}

#[test]
fn column_tags_follow_inserts_deletes_moves_and_undo() {
    let mut t = sheet_table();
    t.insert_column(1, "x".into(), "Utf8".into());
    assert_eq!(cols(&t), vec![Some(0), None, Some(1), Some(2)]);
    t.undo();
    assert_eq!(cols(&t), vec![Some(0), Some(1), Some(2)]);
    t.redo();
    assert_eq!(cols(&t), vec![Some(0), None, Some(1), Some(2)]);
    t.undo();
    t.delete_column(2);
    assert_eq!(cols(&t), vec![Some(0), Some(1)]);
    t.undo();
    assert_eq!(cols(&t), vec![Some(0), Some(1), Some(2)]);
    t.redo();
    assert_eq!(cols(&t), vec![Some(0), Some(1)]);
    t.undo();
    t.move_column(0, 2);
    assert_eq!(cols(&t), vec![Some(1), Some(2), Some(0)]);
    t.undo();
    assert_eq!(cols(&t), vec![Some(0), Some(1), Some(2)]);
}

#[test]
fn the_baseline_is_the_table_as_it_is_now() {
    let mut t = sheet_table();
    t.rows[1][1] = CellValue::String("trimmed".into());
    t.columns[2].name = "c_clean".into();
    t.snapshot_sheet_origin();
    let o = t.sheet_origin.as_ref().unwrap();
    assert!(o.has_baseline);
    assert_eq!(o.original[&2][1], CellValue::String("trimmed".into()));
    assert_eq!(o.base_cols, vec![0, 1, 2]);
    assert_eq!(o.base_names, vec!["a", "b", "c_clean"]);
    // A row added in Octa has no sheet row, so nothing of it is in the baseline.
    t.insert_row(4);
    t.snapshot_sheet_origin();
    assert_eq!(t.sheet_origin.as_ref().unwrap().original.len(), 4);
}

fn ok(t: &DataTable) -> SheetPatch {
    plan(t).expect("origin").expect("no shape change")
}

fn err(t: &DataTable) -> Vec<ShapeChange> {
    plan(t).expect("origin").expect_err("a shape change")
}

fn cell(row: u32, col: u32, value: CellValue) -> CellPatch {
    CellPatch {
        row,
        col,
        value,
        style_from: None,
        was_temporal: false,
        must_be_empty: false,
    }
}

#[test]
fn an_unchanged_table_writes_nothing() {
    let p = ok(&sheet_table());
    assert!(p.cells.is_empty() && p.appended.is_empty());
    assert_eq!(p.sheet, "S");
}

#[test]
fn an_edited_cell_and_a_renamed_column_go_to_their_own_cells() {
    let mut t = sheet_table();
    t.set(1, 1, CellValue::Int(99));
    t.rename_column(0, "alpha".into());
    assert_eq!(
        ok(&t).cells,
        vec![
            cell(0, 0, CellValue::String("alpha".into())),
            cell(2, 1, CellValue::Int(99)),
        ]
    );
}

#[test]
fn sorting_and_moving_columns_change_nothing_in_the_file() {
    let mut t = sheet_table();
    t.move_row(0, 3);
    t.move_column(0, 2);
    assert!(ok(&t).cells.is_empty());
    // After the moves an edit still lands on the cell it came from: table row
    // 3 is sheet row 1 now, table column 2 is sheet column A.
    t.set(3, 2, CellValue::Int(-1));
    assert_eq!(ok(&t).cells, vec![cell(1, 0, CellValue::Int(-1))]);
}

#[test]
fn a_row_added_at_the_end_goes_below_the_last_row_with_its_style() {
    let mut t = sheet_table();
    t.insert_row(4);
    t.set(4, 0, CellValue::Int(7));
    let p = ok(&t);
    assert_eq!(p.appended, vec![(4, 5)]);
    assert_eq!(
        p.cells,
        vec![CellPatch {
            style_from: Some((4, 0)),
            must_be_empty: true,
            ..cell(5, 0, CellValue::Int(7))
        }]
    );
}

#[test]
fn after_sorting_a_new_row_anywhere_goes_to_the_end() {
    let mut t = sheet_table();
    t.move_row(0, 3);
    t.insert_row(0);
    t.set(0, 1, CellValue::Int(5));
    assert_eq!(ok(&t).appended, vec![(0, 5)]);
}

#[test]
fn rows_inserted_inside_or_deleted_are_shape_changes() {
    let mut t = sheet_table();
    t.insert_row(1);
    assert_eq!(err(&t), vec![ShapeChange::RowsInserted(1)]);
    let mut t = sheet_table();
    t.delete_row(2);
    assert_eq!(err(&t), vec![ShapeChange::RowsDeleted(1)]);
}

#[test]
fn columns_added_in_between_or_removed_are_shape_changes() {
    let mut t = sheet_table();
    t.insert_column(2, "x".into(), "Utf8".into());
    t.delete_column(0);
    assert_eq!(
        err(&t),
        vec![
            ShapeChange::ColumnsAdded(vec!["x".into()]),
            ShapeChange::ColumnsRemoved(vec!["a".into()]),
        ]
    );
}

#[test]
fn without_a_baseline_nothing_can_be_planned() {
    let mut t = sheet_table();
    t.sheet_origin.as_mut().unwrap().has_baseline = false;
    assert_eq!(err(&t), vec![ShapeChange::NoBaseline]);
    assert!(plan(&DataTable::empty()).is_none());
}

#[test]
fn a_rename_without_a_header_row_cannot_be_written() {
    let mut t = sheet_table();
    t.sheet_origin.as_mut().unwrap().header_row = None;
    t.rename_column(1, "bee".into());
    assert_eq!(err(&t), vec![ShapeChange::NamesNotInFile]);
}

#[test]
fn a_column_turned_into_numbers_writes_numbers() {
    let mut t = sheet_table();
    for (r, v) in ["5.6", "0", "n/a", "7"].iter().enumerate() {
        t.rows[r][1] = CellValue::String(v.to_string());
    }
    t.columns[1].data_type = "Utf8".into();
    t.snapshot_sheet_origin();
    crate::data::retype::apply_retype_with(
        &mut t,
        1,
        crate::data::retype::TargetType::Float,
        crate::data::retype::Strictness::Mixed,
    );
    assert_eq!(
        ok(&t).cells,
        vec![
            cell(1, 1, CellValue::Float(5.6)),
            cell(2, 1, CellValue::Float(0.0)),
            // What is no number keeps its text, which the sheet has already.
            cell(4, 1, CellValue::Float(7.0)),
        ]
    );
}

#[test]
fn a_whole_number_read_as_a_fraction_is_the_same_number_to_excel() {
    let mut t = sheet_table();
    assert!(t.convert_column(1, "Float64"));
    assert!(matches!(t.rows[0][1], CellValue::Float(_)));
    assert!(ok(&t).cells.is_empty());
}

#[test]
fn a_formula_that_only_got_another_type_stays_a_formula() {
    let mut t = sheet_table();
    for (r, row) in t.rows.iter_mut().enumerate() {
        row[1] = CellValue::String(format!("{r}.5"));
    }
    t.columns[1].data_type = "Utf8".into();
    t.formulas.insert((0, 1), "=TEXT(A2,\"0.0\")".into());
    let mut o = SheetOrigin::at("S", (0, 0), 4, 3);
    o.has_baseline = false;
    t.sheet_origin = Some(o);
    t.snapshot_sheet_origin();
    assert!(t.convert_column(1, "Float64"));
    let rows: Vec<u32> = ok(&t).cells.iter().map(|c| c.row).collect();
    assert_eq!(rows, vec![2, 3, 4], "row 1 holds the formula");
    // Typing over it is a value, and from then on an ordinary cell.
    t.set(0, 1, CellValue::Float(9.0));
    let p = ok(&t);
    assert_eq!(p.cells[0], cell(1, 1, CellValue::Float(9.0)));
    t.apply_edits();
    commit(&mut t, &p);
    assert!(t.sheet_origin.as_ref().unwrap().formulas.is_empty());
}

#[test]
fn a_date_says_whether_the_table_held_one_there_before() {
    let mut t = sheet_table();
    t.rows[0][0] = CellValue::Date("2024-01-01".into());
    t.snapshot_sheet_origin();
    t.set(0, 0, CellValue::Date("2024-03-15".into()));
    t.set(0, 1, CellValue::Date("2024-03-15".into()));
    let p = ok(&t);
    assert!(p.cells[0].was_temporal);
    assert!(!p.cells[1].was_temporal);
}

#[test]
fn a_column_added_at_the_end_goes_beside_the_table() {
    let mut t = sheet_table();
    t.insert_column(3, "x".into(), "Utf8".into());
    t.set(0, 3, CellValue::String("new".into()));
    t.insert_row(4);
    t.set(4, 0, CellValue::Int(9));
    let p = ok(&t);
    let at_d: Vec<&CellPatch> = p.cells.iter().filter(|c| c.col == 3).collect();
    // The name, the four rows and the new one, empty cells included: each is
    // checked against what the sheet holds there.
    assert_eq!(
        at_d.iter().map(|c| c.row).collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4, 5]
    );
    assert!(at_d.iter().all(|c| c.must_be_empty));
    assert_eq!(at_d[0].value, CellValue::String("x".into()));
    assert_eq!(
        at_d[0].style_from,
        Some((0, 2)),
        "looks like the name beside it"
    );
    assert_eq!(at_d[1].value, CellValue::String("new".into()));
    assert_eq!(p.added_cols, vec![(3, 3)]);

    t.apply_edits();
    commit(&mut t, &p);
    assert_eq!(cols(&t), vec![Some(0), Some(1), Some(2), Some(3)]);
    assert!(ok(&t).cells.is_empty());
}

#[test]
fn a_column_added_where_the_names_are_no_row_of_the_sheet_cannot_be_named() {
    let mut t = sheet_table();
    t.sheet_origin.as_mut().unwrap().header_row = None;
    t.insert_column(3, "x".into(), "Utf8".into());
    assert_eq!(err(&t), vec![ShapeChange::NamesNotInFile]);
}

const UTC: &str = r#"Timestamp(Microsecond, Some("UTC"))"#;

/// Column `a` holds dates and times with UTC written behind them, as text.
fn zoned_sheet() -> DataTable {
    let mut t = sheet_table();
    for (r, row) in t.rows.iter_mut().enumerate() {
        row[0] = CellValue::String(format!("2020-07-0{} 07:35:48 UTC", r + 1));
    }
    t.columns[0].data_type = "Utf8".into();
    t.snapshot_sheet_origin();
    t
}

fn to_datetime(t: &mut DataTable) {
    crate::data::retype::apply_retype_with(
        t,
        0,
        crate::data::retype::TargetType::DateTime,
        crate::data::retype::Strictness::Mixed,
    );
    assert_eq!(t.columns[0].data_type, UTC);
}

#[test]
fn a_column_given_a_zone_has_to_be_settled_and_as_text_changes_nothing() {
    let mut t = zoned_sheet();
    assert!(zones_to_settle(&t).is_empty());
    to_datetime(&mut t);
    assert_eq!(zones_to_settle(&t), vec![0]);
    // Kept as text it is what the sheet holds already.
    let p = ok(&t);
    assert!(p.cells.is_empty());
    commit(&mut t, &p);
    // Saved that way, an untouched column is not asked about again.
    assert!(zones_to_settle(&t).is_empty());
    t.set(2, 0, CellValue::DateTime("2021-01-01 00:00:00".into()));
    assert_eq!(zones_to_settle(&t), vec![0]);
    assert_eq!(
        ok(&t).cells,
        vec![cell(
            3,
            0,
            CellValue::String("2021-01-01 00:00:00 UTC".into())
        )]
    );
}

#[test]
fn without_its_zone_every_cell_becomes_a_real_date() {
    use crate::data::zone_save::{ZONE_ENDING, ZoneFix, ZoneSave};
    for way in [ZoneSave::Lose, ZoneSave::Column] {
        let mut t = zoned_sheet();
        to_datetime(&mut t);
        ZoneFix::new(way, vec![0], &t.columns, ZONE_ENDING).apply_undoable(&mut t);
        assert!(zones_to_settle(&t).is_empty());
        let p = ok(&t);
        let dates: Vec<_> = p.cells.iter().filter(|c| c.col == 0).collect();
        assert_eq!(dates.len(), 4, "{way:?}");
        assert_eq!(
            dates[0].value,
            CellValue::DateTime("2020-07-01 07:35:48".into())
        );
        let zones: Vec<_> = p.cells.iter().filter(|c| c.col == 3).collect();
        assert_eq!(zones.len(), if way == ZoneSave::Column { 5 } else { 0 });
        if way == ZoneSave::Column {
            assert_eq!(zones[0].value, CellValue::String("a_zone".into()));
            assert_eq!(zones[1].value, CellValue::String("UTC".into()));
        }
    }
}

#[test]
fn a_zone_found_on_opening_stays_the_sheets_text() {
    // Detect dates on opening: the baseline is taken after it.
    let mut t = zoned_sheet();
    t.sheet_origin.as_mut().unwrap().has_baseline = false;
    to_datetime(&mut t);
    t.snapshot_sheet_origin();
    assert!(zones_to_settle(&t).is_empty());
    t.set(0, 1, CellValue::Int(99));
    assert!(zones_to_settle(&t).is_empty(), "another column changed");
    assert_eq!(ok(&t).cells, vec![cell(1, 1, CellValue::Int(99))]);
}

#[test]
fn after_a_commit_the_next_plan_is_empty_and_new_rows_have_their_sheet_row() {
    let mut t = sheet_table();
    t.set(0, 0, CellValue::Int(1000));
    t.insert_row(4);
    t.set(4, 2, CellValue::Int(1));
    let p = ok(&t);
    t.apply_edits();
    commit(&mut t, &p);
    assert_eq!(t.sheet_origin.as_ref().unwrap().row_tags[4], Some(5));
    assert!(ok(&t).cells.is_empty());
}

#[test]
fn a_whole_write_to_xlsx_starts_a_fresh_sheet1_origin() {
    let mut t = sheet_table();
    t.move_column(0, 2);
    rebase_after_whole_write(&mut t, std::path::Path::new("/x/out.xlsx"));
    let o = t.sheet_origin.as_ref().unwrap();
    assert_eq!((o.sheet.as_str(), o.header_row), ("Sheet1", Some(0)));
    assert_eq!(o.col_tags, vec![Some(0), Some(1), Some(2)]);
    assert!(o.has_baseline);
    rebase_after_whole_write(&mut t, std::path::Path::new("/x/out.csv"));
    assert!(t.sheet_origin.is_none());
}

#[test]
fn a_title_block_above_the_header_is_not_a_change() {
    let mut t = sheet_table();
    // Table row 0 (sheet row 1) holds the real names.
    for (c, v) in t.rows[0].iter_mut().enumerate() {
        *v = CellValue::String(format!("n{c}"));
    }
    t.snapshot_sheet_origin();
    crate::data::header_rows::use_header_rows(&mut t, 0, 0, false).unwrap();
    assert_eq!(t.sheet_origin.as_ref().unwrap().header_row, Some(1));
    assert!(ok(&t).cells.is_empty());
    t.rename_column(0, "first".into());
    assert_eq!(
        ok(&t).cells,
        vec![cell(1, 0, CellValue::String("first".into()))]
    );
    t.undo();
    t.undo();
    assert!(err(&t).contains(&ShapeChange::HeaderChanged));
}

#[test]
fn first_row_is_data_turns_the_header_row_into_a_data_row() {
    let mut t = sheet_table();
    crate::data::header_rows::header_is_data(&mut t, false).unwrap();
    let o = t.sheet_origin.as_ref().unwrap();
    assert_eq!((o.header_row, o.row_tags[0]), (None, Some(0)));
    assert!(ok(&t).cells.is_empty());
    t.set(0, 1, CellValue::String("bee".into()));
    assert_eq!(
        ok(&t).cells,
        vec![cell(0, 1, CellValue::String("bee".into()))]
    );
}

#[test]
fn a_row_added_to_a_header_only_sheet_is_still_marked_new() {
    let mut t = sheet_table();
    t.rows.clear();
    t.sheet_origin = Some(SheetOrigin::at("S", (0, 0), 0, 3));
    t.snapshot_sheet_origin();
    t.insert_row(0);
    t.set(0, 0, CellValue::Int(7));
    let p = ok(&t);
    assert_eq!(p.cells.len(), 1);
    assert!(p.cells[0].must_be_empty && p.cells[0].style_from.is_none());
}

/// Written whole, the rows and columns got new places on the sheet. One that
/// Undo brought back kept its old place, and the next save wrote it over the
/// row or column standing there now.
#[test]
fn what_undo_brings_back_after_a_whole_write_has_no_place_on_the_sheet() {
    let out = std::path::Path::new("/x/out.xlsx");
    let mut t = sheet_table();
    t.delete_row(0);
    rebase_after_whole_write(&mut t, out);
    t.undo();
    assert_eq!(rows(&t), vec![None, Some(1), Some(2), Some(3)]);
    assert!(err(&t).contains(&ShapeChange::RowsInserted(1)));

    let mut t = sheet_table();
    t.delete_column(0);
    rebase_after_whole_write(&mut t, out);
    t.undo();
    assert_eq!(cols(&t), vec![None, Some(0), Some(1)]);
    assert!(err(&t).contains(&ShapeChange::ColumnsAdded(vec!["a".into()])));

    // Saved while it stood in the table, then deleted again and brought back:
    // the place it has now, not the one it had when it was deleted first.
    let mut t = sheet_table();
    t.move_column(0, 2);
    t.delete_column(2);
    t.undo();
    rebase_after_whole_write(&mut t, out);
    t.redo();
    t.undo();
    assert_eq!(cols(&t), vec![Some(0), Some(1), Some(2)]);
}
