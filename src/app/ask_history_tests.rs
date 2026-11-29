use super::*;

#[test]
fn the_latest_question_comes_first_and_only_once() {
    let mut h = AskHistory::default();
    for q in ["a", " b ", "a", "  "] {
        h.record(AskBox::Sql, q, 50);
    }
    assert_eq!(h.sql, ["a", "b"]);
    assert!(h.filter.is_empty(), "each box has its own list");
}

#[test]
fn the_limit_holds_and_nought_keeps_nothing() {
    let mut h = AskHistory::default();
    for i in 0..5 {
        h.record(AskBox::Filter, &i.to_string(), 3);
    }
    assert_eq!(h.filter, ["4", "3", "2"]);
    h.record(AskBox::Filter, "5", 0);
    assert_eq!(h.filter, ["4", "3", "2"], "off records nothing");
    h.fit(2);
    assert_eq!(h.filter, ["4", "3"]);
    h.fit(0);
    assert!(h.filter.is_empty(), "and off empties what was kept");
}

#[test]
fn clearing_one_box_leaves_the_other() {
    let mut h = AskHistory::default();
    h.record(AskBox::Sql, "q", 5);
    h.record(AskBox::Filter, "f", 5);
    h.clear(AskBox::Sql);
    assert!(h.sql.is_empty());
    assert_eq!(h.filter, ["f"]);
}

/// A file written by another version, with a list missing or one too many.
#[test]
fn a_file_of_another_shape_still_reads() {
    let h: AskHistory = serde_json::from_str(r#"{"sql":["q"],"later":[]}"#).unwrap();
    assert_eq!(h.sql, ["q"]);
    assert!(h.filter.is_empty());
}
