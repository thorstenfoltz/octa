use super::*;
use octa::data::{CellValue, ColumnInfo};

/// Columns `a` (1, 2, 3) and `b` (10, 20, 30), and a dialog asking for `formula`
/// at `at` (`None` = behind the last column).
fn app_with(formula: &str, at: Option<usize>) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let tab = &mut app.tabs[0];
    tab.table.columns = ["a", "b"]
        .map(|n| ColumnInfo {
            name: n.into(),
            data_type: "Int64".into(),
        })
        .to_vec();
    tab.table.rows = (1..=3)
        .map(|i| vec![CellValue::Int(i), CellValue::Int(10 * i)])
        .collect();
    tab.new_col_name = "sum".into();
    tab.new_col_type = "Int64".into();
    tab.new_col_formula = formula.into();
    tab.insert_col_at = at;
    app
}

/// The values of column `col`, empty ones as "".
fn column(app: &OctaApp, col: usize) -> Vec<String> {
    let t = &app.tabs[0].table;
    (0..t.row_count())
        .map(|r| t.get(r, col).map(ToString::to_string).unwrap_or_default())
        .collect()
}

/// One Ctrl+Z takes the whole formula column back, not one cell of it.
#[test]
fn a_formula_column_is_one_undo_step() {
    let mut app = app_with("=A1+B1", None);
    add_formula_column(&mut app);
    let table = &app.tabs[0].table;
    assert_eq!(table.columns[2].name, "sum");
    assert_eq!(table.get(2, 2), Some(&CellValue::Int(33)));

    app.tabs[0].table.undo();
    assert_eq!(app.tabs[0].table.col_count(), 2);
}

/// The letters are the ones on screen while the formula is typed. The new
/// column used to go in first and pushed them along: `B` was then the new,
/// empty column, and `A1+B1` gave `A1`.
#[test]
fn a_formula_means_the_same_wherever_the_column_goes() {
    for (at, col) in [(None, 2), (Some(0), 0), (Some(1), 1), (Some(2), 2)] {
        let mut app = app_with("=A1+B1", at);
        add_formula_column(&mut app);
        assert_eq!(app.tabs[0].table.columns[col].name, "sum", "at {at:?}");
        assert_eq!(column(&app, col), ["11", "22", "33"], "at {at:?}");
    }
}

/// Without the `=` the column came out empty and nothing said why.
#[test]
fn the_equals_sign_is_optional() {
    let mut app = app_with("A1*2", None);
    add_formula_column(&mut app);
    assert_eq!(column(&app, 2), ["2", "4", "6"]);
}

/// `e6` in `1e6` looks like a cell name, and every row down the table made it
/// ten times larger.
#[test]
fn a_number_in_a_formula_is_the_same_in_every_row() {
    let mut app = app_with("=A1*1e3", None);
    add_formula_column(&mut app);
    assert_eq!(column(&app, 2), ["1000", "2000", "3000"]);
}

#[test]
fn a_division_by_zero_is_said_and_not_only_left_empty() {
    let mut app = app_with("=B1/(A1-2)", None);
    add_formula_column(&mut app);
    assert_eq!(column(&app, 2), ["-10", "", "30"]);
    let said = app.tabs[0].parse_error_banner.clone();
    assert_eq!(
        said,
        Some(octa::i18n::t("dialog.formula_div_zero").replace("{n}", "1"))
    );
}

/// A formula Octa cannot read adds nothing, least of all an empty column.
#[test]
fn a_formula_that_cannot_be_read_adds_no_column() {
    for formula in ["=A1+B1) * 2", "=SUM(A1)", "A1+", "="] {
        let mut app = app_with(formula, None);
        app.tabs[0].show_add_column_dialog = true;
        assert!(formula_problem(formula).is_some(), "{formula}");
        add_formula_column(&mut app);
        assert_eq!(app.tabs[0].table.col_count(), 2, "{formula}");
        assert!(app.tabs[0].show_add_column_dialog, "{formula}");
    }
    assert!(
        formula_problem("").is_none(),
        "no formula is an empty column"
    );
    assert!(formula_problem("=A1").is_none());
}
