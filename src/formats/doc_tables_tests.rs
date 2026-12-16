use super::*;

fn grid(build: impl FnOnce(&mut GridBuilder)) -> Vec<Vec<String>> {
    let mut g = GridBuilder::new();
    build(&mut g);
    g.finish()
}

#[test]
fn spans_repeat_their_value_into_every_covered_cell() {
    // Writer style: a 2x2 cell placed first, then a row whose first two
    // positions are already covered.
    let rows = grid(|g| {
        g.new_row();
        g.place("A".into(), 2, 2);
        g.place("B".into(), 1, 1);
        g.new_row();
        g.place("C".into(), 1, 1);
    });
    assert_eq!(rows, vec![vec!["A", "A", "B"], vec!["A", "A", "C"]]);
}

#[test]
fn word_vertical_merges_copy_from_the_row_above() {
    let rows = grid(|g| {
        g.new_row();
        g.place("Region".into(), 1, 1);
        g.place("Sales".into(), 2, 1);
        g.new_row();
        g.continue_above(1);
        g.place("Q1".into(), 1, 1);
        g.place("Q2".into(), 1, 1);
    });
    assert_eq!(
        rows,
        vec![vec!["Region", "Sales", "Sales"], vec!["Region", "Q1", "Q2"]]
    );
}

#[test]
fn short_rows_are_padded_and_dropped_rows_vanish() {
    let rows = grid(|g| {
        g.new_row();
        g.place("a".into(), 1, 1);
        g.place("b".into(), 1, 1);
        g.new_row();
        g.place("gone".into(), 1, 1);
        g.drop_row();
        g.new_row();
        g.place("c".into(), 1, 1);
    });
    assert_eq!(rows, vec![vec!["a", "b"], vec!["c", ""]]);
}

fn doc(caption: Option<&str>, header_rows: usize, rows: &[&[&str]]) -> DocTable {
    DocTable {
        caption: caption.map(str::to_string),
        header_rows,
        rows: rows
            .iter()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
            .collect(),
        has_own_text: true,
    }
}

#[test]
fn several_header_rows_join_per_column_without_repeats() {
    let t = doc(
        None,
        2,
        &[
            &["Region", "Sales", "Sales"],
            &["Region", "Q1", "Q2"],
            &["North", "10", "12"],
        ],
    );
    let dt = to_data_table(&t, "Word");
    let names: Vec<&str> = dt.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Region", "Sales Q1", "Sales Q2"]);
    assert_eq!(dt.row_count(), 1);
    assert_eq!(dt.format_name.as_deref(), Some("Word"));
}

#[test]
fn no_header_rows_means_the_first_row_and_names_are_made_unique() {
    let t = doc(None, 0, &[&["a", "", "a"], &["1", "2", "3"]]);
    let dt = to_data_table(&t, "Writer");
    let names: Vec<&str> = dt.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "Column 2", "a (2)"]);
}

#[test]
fn names_come_from_captions_else_numbers() {
    let tables = [
        doc(Some("Prices"), 0, &[&["x"]]),
        doc(None, 0, &[&["x"]]),
        doc(Some("Prices"), 0, &[&["x"]]),
    ];
    assert_eq!(table_names(&tables), ["Prices", "Table 2", "Prices (2)"]);
}

#[test]
fn wrappers_and_empty_tables_are_dropped() {
    let mut wrapper = doc(None, 0, &[&[""]]);
    wrapper.has_own_text = false;
    let empty = DocTable {
        rows: vec![],
        ..doc(None, 0, &[])
    };
    let kept = keep_real(vec![wrapper, doc(None, 0, &[&["k"]]), empty]);
    assert_eq!(kept.len(), 1);
}

#[test]
fn columns_are_typed_like_a_csv_and_mixed_ones_stay_text() {
    let t = doc(
        None,
        1,
        &[
            &["n", "price", "code", "mixed"],
            &["10", "1.20", "01067", "7"],
            &["7", "0.90", "01069", "x"],
            &["", "", "", ""],
        ],
    );
    let dt = to_data_table(&t, "Word");
    let types: Vec<&str> = dt.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types[0], "Int64");
    assert!(types[1].starts_with("Decimal"), "{types:?}");
    assert_eq!(types[2], "Utf8", "a zero-padded code stays text");
    assert_eq!(types[3], "Utf8");
    assert_eq!(dt.rows[0][0], CellValue::Int(10));
    assert_eq!(dt.rows[0][3], CellValue::String("7".into()));
    assert_eq!(dt.rows[2][0], CellValue::Null);
}
