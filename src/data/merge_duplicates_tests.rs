use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

fn s(v: &str) -> CellValue {
    if v.is_empty() {
        CellValue::Null
    } else {
        CellValue::String(v.into())
    }
}

/// id, name, city, amount (Int64), seen (Date32), price (Decimal128(10, 2)), ratio (Float64)
fn table() -> DataTable {
    let col = |n: &str, t: &str| ColumnInfo {
        name: n.into(),
        data_type: t.into(),
    };
    let row = |id: &str,
               name: &str,
               city: &str,
               amount: Option<i64>,
               seen: &str,
               price: &str,
               ratio: Option<f64>| {
        vec![
            s(id),
            s(name),
            s(city),
            amount.map_or(CellValue::Null, CellValue::Int),
            if seen.is_empty() {
                CellValue::Null
            } else {
                CellValue::Date(seen.into())
            },
            s(price),
            ratio.map_or(CellValue::Null, CellValue::Float),
        ]
    };
    DataTable {
        columns: vec![
            col("id", "Utf8"),
            col("name", "Utf8"),
            col("city", "Utf8"),
            col("amount", "Int64"),
            col("seen", "Date32"),
            col("price", "Decimal128(10, 2)"),
            col("ratio", "Float64"),
        ],
        rows: vec![
            row("1", "Ann", "", Some(5), "2024-01-02", "0.10", Some(0.1)),
            row("2", "Bob", "Rome", Some(1), "2024-05-01", "1.00", None),
            row(
                "1",
                "Ann Lee",
                "Oslo",
                Some(7),
                "2024-03-01",
                "0.20",
                Some(0.2),
            ),
            row("", "", "", None, "", "", None),
            row("1", "", "Bergen", None, "", "", None),
            row("", "", "", None, "", "", None),
        ],
        ..DataTable::empty()
    }
}

fn merged(rules: &[(usize, MergeRule)], newest_by: Option<usize>) -> DataTable {
    let mut t = table();
    let mut all = vec![MergeRule::First; t.col_count()];
    for &(c, r) in rules {
        all[c] = r;
    }
    let groups = exact_groups(&t, &[0]);
    let p = plan(&t, &groups, &all, newest_by).unwrap();
    apply(&mut t, &p);
    t
}

fn text(t: &DataTable, r: usize, c: usize) -> String {
    t.get(r, c).map(|v| v.to_string()).unwrap_or_default()
}

#[test]
fn empty_keys_are_never_grouped() {
    // Rows 3 and 5 have an empty id: they stay, unmerged.
    assert_eq!(exact_groups(&table(), &[0]), vec![vec![0, 2, 4]]);
    // Whole-row key: the two blank rows are blank in every cell, so not grouped.
    assert!(exact_groups(&table(), &[]).is_empty());
}

#[test]
fn first_filled_is_the_default_and_the_merged_row_keeps_its_place() {
    let t = merged(&[], None);
    assert_eq!(t.row_count(), 4);
    assert_eq!(text(&t, 0, 1), "Ann");
    assert_eq!(text(&t, 0, 2), "Oslo"); // row 0's city is empty: first FILLED
    assert_eq!(text(&t, 1, 1), "Bob");
}

#[test]
fn last_longest_and_common() {
    let t = merged(&[(1, MergeRule::Last), (2, MergeRule::Longest)], None);
    assert_eq!(text(&t, 0, 1), "Ann Lee");
    assert_eq!(text(&t, 0, 2), "Bergen");
    let mut c = table();
    c.rows[4][1] = s("Ann");
    let groups = exact_groups(&c, &[0]);
    let mut rules = vec![MergeRule::First; 7];
    rules[1] = MergeRule::Common;
    rules[2] = MergeRule::Common; // Oslo and Bergen once each: the first seen wins
    let p = plan(&c, &groups, &rules, None).unwrap();
    apply(&mut c, &p);
    assert_eq!(text(&c, 0, 1), "Ann");
    assert_eq!(text(&c, 0, 2), "Oslo");
}

#[test]
fn newest_takes_the_newest_row_whose_own_cell_is_filled() {
    // Newest by `seen`: row 2 (2024-03-01) is newest; row 4 has no date (oldest).
    let t = merged(&[(1, MergeRule::Newest), (2, MergeRule::Newest)], Some(4));
    assert_eq!(text(&t, 0, 1), "Ann Lee");
    assert_eq!(text(&t, 0, 2), "Oslo");
}

#[test]
fn largest_smallest_and_sums_are_exact() {
    let t = merged(
        &[
            (3, MergeRule::Sum),
            (4, MergeRule::Largest),
            (5, MergeRule::Sum),
            (6, MergeRule::Sum),
        ],
        None,
    );
    assert_eq!(t.get(0, 3), Some(&CellValue::Int(12)));
    assert_eq!(text(&t, 0, 4), "2024-03-01");
    assert_eq!(text(&t, 0, 5), "0.3");
    assert_eq!(t.get(0, 6), Some(&CellValue::Float(0.3)));
    let t = merged(&[(3, MergeRule::Smallest)], None);
    assert_eq!(t.get(0, 3), Some(&CellValue::Int(5)));
}

#[test]
fn all_joins_distinct_values_and_makes_a_number_column_text() {
    let t = merged(&[(2, MergeRule::All), (3, MergeRule::All)], None);
    assert_eq!(text(&t, 0, 2), "Oslo, Bergen");
    assert_eq!(text(&t, 0, 3), "5, 7");
    assert_eq!(t.columns[3].data_type, "Utf8");
    assert_eq!(text(&t, 1, 3), "1");
}

#[test]
fn rules_that_do_not_fit_say_why() {
    assert_eq!(
        why_not(MergeRule::Sum, "Utf8", false),
        Some("merge.needs_number")
    );
    assert_eq!(
        why_not(MergeRule::Largest, "Utf8", false),
        Some("merge.needs_order")
    );
    assert_eq!(why_not(MergeRule::Largest, "Date32", false), None);
    assert_eq!(
        why_not(MergeRule::Newest, "Utf8", false),
        Some("merge.needs_newest_by")
    );
    assert_eq!(why_not(MergeRule::Newest, "Utf8", true), None);
    let t = table();
    let mut rules = vec![MergeRule::First; 7];
    rules[1] = MergeRule::Sum;
    let err = plan(&t, &exact_groups(&t, &[0]), &rules, None).unwrap_err();
    assert!(format!("{err:#}").contains("name"), "{err:#}");
}

#[test]
fn one_undo_step_restores_the_table() {
    let mut t = table();
    let before = t.rows.clone();
    let start = t.undo_stack.len();
    let p = plan(&t, &exact_groups(&t, &[0]), &[MergeRule::All; 7], None).unwrap();
    apply(&mut t, &p);
    t.coalesce_undo_since(start);
    t.undo();
    t.apply_edits();
    assert_eq!(t.rows, before);
}

#[test]
fn rule_words_and_pairs_parse() {
    for r in MergeRule::ALL {
        assert_eq!(MergeRule::from_word(r.word()).unwrap(), r);
    }
    assert_eq!(
        parse_rule_pair("a=b=sum").unwrap(),
        ("a=b".to_string(), MergeRule::Sum)
    );
    assert!(parse_rule_pair("city").is_err());
    assert!(MergeRule::from_word("avg").is_err());
    let (rules, newest) =
        rules_by_name(&table(), &[("city".into(), MergeRule::Last)], Some("seen")).unwrap();
    assert_eq!(
        (rules[2], rules[1], newest),
        (MergeRule::Last, MergeRule::First, Some(4))
    );
    assert!(rules_by_name(&table(), &[("nope".into(), MergeRule::Last)], None).is_err());
}
