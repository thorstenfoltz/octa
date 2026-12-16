use super::*;
use crate::data::ColumnInfo;

fn table(values: &[&str]) -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "level".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "n".into(),
                data_type: "Int64".into(),
            },
        ],
        rows: values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let cell = if v.is_empty() {
                    CellValue::Null
                } else {
                    CellValue::String((*v).into())
                };
                vec![cell, CellValue::Int(i as i64)]
            })
            .collect(),
        ..DataTable::empty()
    }
}

fn column(t: &DataTable) -> Vec<String> {
    t.rows.iter().map(|r| r[0].to_string()).collect()
}

fn order(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

#[test]
fn listed_values_follow_the_list_and_the_rest_come_after() {
    let mut t = table(&["medium", "zebra", "High", "", "low", "apple", "low"]);
    let key = SortSpec {
        col: 0,
        ascending: true,
        order: order(&["Low", "Medium", "high"]),
    };
    t.sort_rows_by(&[key], TextOrder::Letters);
    // Case does not matter; the unlisted follow in the usual order, which
    // puts an empty cell first, as a plain sort does.
    assert_eq!(
        column(&t),
        ["low", "low", "medium", "High", "", "apple", "zebra"]
    );
}

#[test]
fn descending_reverses_the_list_and_keeps_the_rest_after_it() {
    let mut t = table(&["medium", "zebra", "high", "low", "apple"]);
    let key = SortSpec {
        col: 0,
        ascending: false,
        order: order(&["low", "medium", "high"]),
    };
    t.sort_rows_by(&[key], TextOrder::Letters);
    assert_eq!(column(&t), ["high", "medium", "low", "zebra", "apple"]);
}

#[test]
fn a_later_key_breaks_ties_within_a_listed_value() {
    let mut t = table(&["b", "a", "b", "a"]);
    let keys = [
        SortSpec {
            col: 0,
            ascending: true,
            order: order(&["b", "a"]),
        },
        SortSpec::new(1, false),
    ];
    t.sort_rows_by(&keys, TextOrder::Letters);
    let n: Vec<String> = t.rows.iter().map(|r| r[1].to_string()).collect();
    assert_eq!(column(&t), ["b", "b", "a", "a"]);
    assert_eq!(n, ["2", "0", "3", "1"]);
}

#[test]
fn no_order_sorts_as_before() {
    let mut a = table(&["b", "c", "a"]);
    let mut b = a.clone();
    a.sort_rows_by(&[SortSpec::new(0, true)], TextOrder::Letters);
    b.sort_rows_by_columns(&[(0, true)], TextOrder::Letters);
    assert_eq!(a.rows, b.rows);
    assert_eq!(column(&a), ["a", "b", "c"]);
}

#[test]
fn the_value_list_is_distinct_ignoring_case_and_leaves_out_empties() {
    let t = table(&["b", "B", "", "a", " ", "c", "a"]);
    let (values, more) = values_of(&t, 0, TextOrder::Letters);
    assert_eq!(values, ["a", "b", "c"]);
    assert!(!more);
}

#[test]
fn a_long_value_list_says_there_were_more() {
    let many: Vec<String> = (0..MAX_VALUES + 5).map(|i| format!("v{i:05}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let (values, more) = values_of(&table(&refs), 0, TextOrder::Letters);
    assert_eq!(values.len(), MAX_VALUES);
    assert!(more);
}

fn names(list: &str) -> Vec<String> {
    list.split(',').map(String::from).collect()
}

#[test]
fn weekdays_are_found_by_short_and_long_names_in_two_languages() {
    let mut values = order(&["Sonntag", "Mittwoch", "Fri", "Monday", "Mon", "Holiday"]);
    let lists = [
        names("Mo,Di,Mi,Do,Fr,Sa,So"),
        names("Mon,Tue,Wed,Thu,Fri,Sat,Sun"),
    ];
    arrange(&mut values, &lists);
    assert_eq!(
        values,
        ["Monday", "Mon", "Mittwoch", "Fri", "Sonntag", "Holiday"]
    );
}

#[test]
fn months_with_dots_digits_and_prefixes_are_told_apart() {
    let mut values = order(&["10月", "1月", "Sept.", "juil.", "Juni", "Jan 2024"]);
    let lists = [
        names("1月,2月,3月,4月,5月,6月,7月,8月,9月,10月,11月,12月"),
        names("janv.,févr.,mars,avr.,mai,juin,juil.,août,sept.,oct.,nov.,déc."),
        names("Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec"),
    ];
    arrange(&mut values, &lists);
    // `Jan 2024` goes on with digits, so it is no month name.
    assert_eq!(
        values,
        ["1月", "Juni", "juil.", "Sept.", "10月", "Jan 2024"]
    );
}
