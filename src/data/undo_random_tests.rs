//! Random edits of every kind, undone one by one and redone again: each step
//! has to bring back exactly the table it left.

use super::*;
use crate::data::TextOrder;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::collections::{BTreeMap, HashMap};

/// Everything of a table the user can see, or a save reads.
type State = (
    Vec<(String, String)>,
    Vec<Vec<CellValue>>,
    BTreeMap<String, String>,
    Option<Vec<Option<i64>>>,
);

fn state(t: &DataTable) -> State {
    let cell = |r, c| t.get(r, c).cloned().unwrap_or(CellValue::Null);
    (
        t.columns
            .iter()
            .map(|c| (c.name.clone(), c.data_type.clone()))
            .collect(),
        (0..t.rows.len())
            .map(|r| (0..t.columns.len()).map(|c| cell(r, c)).collect())
            .collect(),
        t.marks
            .iter()
            .map(|(k, v)| (format!("{k:?}"), format!("{v:?}")))
            .collect(),
        t.db_meta.as_ref().map(|m| m.row_tags.clone()),
    )
}

fn table() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = ["a", "b", "c"]
        .map(|n| ColumnInfo {
            name: n.into(),
            data_type: "Int64".into(),
        })
        .to_vec();
    t.rows = (0..5)
        .map(|r| (0..3).map(|c| CellValue::Int((r * 7 + c) % 5)).collect())
        .collect();
    t.db_meta = Some(crate::data::DbRowMeta {
        table_name: "t".into(),
        schema: None,
        row_tags: (0..5).map(Some).collect(),
        original: HashMap::new(),
        original_columns: vec!["a".into(), "b".into(), "c".into()],
        is_view: false,
    });
    t
}

fn change(t: &mut DataTable, rng: &mut StdRng, n: usize) -> &'static str {
    let (rows, cols) = (t.rows.len().max(1), t.columns.len().max(1));
    let (r, c) = (rng.random_range(0..rows), rng.random_range(0..cols));
    let (r2, c2) = (rng.random_range(0..rows), rng.random_range(0..cols));
    let color = [MarkColor::Red, MarkColor::Green, MarkColor::Blue][n % 3];
    match rng.random_range(0..17) {
        0 | 1 => {
            let value = match t.columns.get(c).map(|c| c.data_type.as_str()) {
                Some("Utf8") => CellValue::String(n.to_string()),
                _ => CellValue::Int(n as i64),
            };
            t.set(r, c, value);
            "set"
        }
        2 => {
            t.insert_row(r);
            "insert row"
        }
        3 => {
            t.delete_row(r);
            "delete row"
        }
        14 => {
            t.insert_row(rows);
            "append row"
        }
        15 => {
            let some: Vec<usize> = (0..rows + 1).filter(|_| rng.random()).collect();
            t.delete_rows(&some);
            "delete rows"
        }
        4 => {
            t.insert_column(c, format!("n{n}"), "Int64".into());
            "insert column"
        }
        5 if cols > 1 => {
            t.delete_column(c);
            "delete column"
        }
        6 => {
            t.move_row(r, r2);
            "move row"
        }
        7 => {
            t.move_column(c, c2);
            "move column"
        }
        8 => {
            t.sort_rows_by_columns(&[(c, n.is_multiple_of(2))], TextOrder::Letters);
            "sort"
        }
        // A mark needs its row: every one of them can be gone by now.
        9 | 10 if t.rows.is_empty() => "nothing",
        9 => {
            t.set_mark(MarkKey::Cell(r, c), color);
            "mark cell"
        }
        10 => {
            t.set_mark(MarkKey::Row(r), color);
            "mark row"
        }
        11 => {
            t.set_mark(MarkKey::Column(c), color);
            "mark column"
        }
        12 => {
            let text = t.columns.get(c).is_some_and(|c| c.data_type == "Utf8");
            t.convert_column(c, if text { "Int64" } else { "Utf8" });
            "convert"
        }
        13 => {
            t.rename_column(c, format!("r{n}"));
            "rename"
        }
        _ => {
            t.apply_edits();
            t.clear_modified();
            "save"
        }
    }
}

#[test]
fn undo_and_redo_bring_back_every_step() {
    for seed in 0..3000 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut t = table();
        let mut steps: Vec<(&str, State)> = vec![("start", state(&t))];
        for n in 0..12 {
            let before = t.undo_stack.len();
            let what = change(&mut t, &mut rng, n);
            t.coalesce_undo_since(before);
            if t.undo_stack.len() > before {
                steps.push((what, state(&t)));
            }
        }
        let names: Vec<&str> = steps.iter().map(|s| s.0).collect();
        for i in (0..steps.len() - 1).rev() {
            assert!(t.undo());
            assert_eq!(
                state(&t),
                steps[i].1,
                "seed {seed}: undo of step {} of {names:?}",
                i + 1
            );
        }
        for (i, step) in steps.iter().enumerate().skip(1) {
            assert!(t.redo());
            assert_eq!(
                state(&t),
                step.1,
                "seed {seed}: redo of step {i} of {names:?}"
            );
        }
    }
}

/// A table saved and then changed by an undo no longer matches its file.
#[test]
fn an_undo_after_a_save_leaves_the_table_unsaved() {
    for seed in 0..2000 {
        let mut rng = StdRng::seed_from_u64(seed);
        let mut t = table();
        let what = change(&mut t, &mut rng, 3);
        t.apply_edits();
        t.clear_modified();
        let saved = state(&t);
        let undone = t.undo() && (state(&t).0, state(&t).1) != (saved.0.clone(), saved.1.clone());
        assert!(!undone || t.is_modified(), "seed {seed}: undo of {what}");
        t.apply_edits();
        t.clear_modified();
        let redone = t.redo() && undone;
        assert!(!redone || t.is_modified(), "seed {seed}: redo of {what}");
    }
}

/// A formula names cells by place: after a row was put in above it, it belongs
/// to no cell, and saving must not bring it back on another one.
#[test]
fn a_formula_does_not_come_back_on_another_cell_after_a_save() {
    let changes: [fn(&mut DataTable); 5] = [
        |t| t.insert_row(0),
        |t| t.delete_row(0),
        |t| t.delete_column(0),
        |t| t.move_row(0, 3),
        |t| t.sort_rows_by_columns(&[(0, false)], TextOrder::Letters),
    ];
    for change in changes {
        let mut t = table();
        t.formulas.insert((2, 2), "=A3+B3".into());
        change(&mut t);
        t.apply_edits();
        t.clear_modified();
        let shown = (0..5).flat_map(|r| (0..3).map(move |c| (r, c)));
        assert_eq!(shown.filter(|&(r, c)| t.formula(r, c).is_some()).count(), 0);
    }
}

/// Rows dropped off the front take the history with them: it names rows by
/// their old place, and an undo would change another row.
#[test]
fn an_undo_never_reaches_a_row_that_moved_up() {
    let mut t = table();
    t.set(3, 0, CellValue::Int(99));
    t.apply_edits();
    t.clear_modified();
    t.evict_front_rows(2);
    let before = state(&t);
    assert!(!t.undo());
    assert_eq!(state(&t), before);
}
