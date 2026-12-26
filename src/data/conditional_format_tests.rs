//! Unit tests for [`conditional_format`](conditional_format). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;

fn rule(op: CondOp, value: &str) -> CondRule {
    CondRule {
        op,
        value: value.to_string(),
        ..CondRule::new()
    }
}

#[test]
fn numeric_ops_compare_numerically() {
    assert!(rule_matches(&rule(CondOp::Gt, "10"), "100"));
    assert!(!rule_matches(&rule(CondOp::Gt, "10"), "9"));
    assert!(rule_matches(&rule(CondOp::Le, "5"), "5"));
}

#[test]
fn text_ops_are_case_insensitive_by_default() {
    assert!(rule_matches(&rule(CondOp::Eq, "Done"), "done"));
    assert!(rule_matches(&rule(CondOp::Contains, "err"), "Fatal ERROR"));
}

#[test]
fn case_sensitive_when_requested() {
    let mut r = rule(CondOp::Eq, "Done");
    r.case_sensitive = true;
    assert!(!rule_matches(&r, "done"));
    assert!(rule_matches(&r, "Done"));
}

#[test]
fn empty_ops_ignore_value() {
    assert!(rule_matches(&rule(CondOp::Empty, ""), ""));
    assert!(rule_matches(&rule(CondOp::NotEmpty, ""), "x"));
}

#[test]
fn first_matching_rule_wins_and_column_scoping() {
    let rules = vec![
        CondRule {
            column: Some(1),
            op: CondOp::Eq,
            value: "x".into(),
            color: MarkColor::Red,
            case_sensitive: false,
        },
        CondRule {
            column: None,
            op: CondOp::Eq,
            value: "x".into(),
            color: MarkColor::Blue,
            case_sensitive: false,
        },
    ];
    // Column 0: the col-1 rule is skipped, the all-column rule matches.
    assert_eq!(match_color(&rules, 0, "x"), Some(MarkColor::Blue));
    // Column 1: the col-1 rule wins by order.
    assert_eq!(match_color(&rules, 1, "x"), Some(MarkColor::Red));
    assert_eq!(match_color(&rules, 0, "y"), None);
}

/// Clock times and durations compare as amounts of time, whatever style
/// they are written in; a value that is not one falls back to text.
#[test]
fn times_and_durations_compare_by_time() {
    assert!(rule_matches(&rule(CondOp::Gt, "08:30"), "09:00:00"));
    assert!(rule_matches(&rule(CondOp::Gt, "8:30 AM"), "09:00:00"));
    assert!(!rule_matches(&rule(CondOp::Lt, "1 day"), "30:00:00"));
    assert!(rule_matches(&rule(CondOp::Lt, "1 day"), "PT23H"));
    assert!(rule_matches(&rule(CondOp::Eq, "08:30"), "08:30:00"));
    assert!(rule_matches(&rule(CondOp::Gt, "lunch"), "09:00:00") == ("09:00:00" > "lunch"));
}

/// A Float column shows `1000.0`, and nobody types that. A leading zero makes
/// it a code, not a number.
#[test]
fn equals_compares_numbers_by_their_value() {
    for (value, cell, equal) in [
        ("1000", "1000.0", true),
        ("1000.0", "1000", true),
        ("1.50", "1.5", true),
        (" 7", "7.0", true),
        ("-3", "-3.0", true),
        ("1000", "1000.5", false),
        ("7", "007", false),
        ("007", "007", true),
        ("9007199254740993", "9007199254740992", false),
        ("1.2.3", "1.2.30", false),
        ("", "0", false),
        ("0", "", false),
    ] {
        assert_eq!(
            rule_matches(&rule(CondOp::Eq, value), cell),
            equal,
            "{cell} = {value}"
        );
        assert_eq!(
            rule_matches(&rule(CondOp::Ne, value), cell),
            !equal,
            "{cell} != {value}"
        );
    }
}

/// As in SQL, where a comparison with NULL is never true. `amount < 100` used
/// to list every row without an amount.
#[test]
fn an_empty_cell_is_neither_less_nor_more_than_anything() {
    for op in [CondOp::Lt, CondOp::Le, CondOp::Gt, CondOp::Ge] {
        for value in ["100", "0", "-5", "b", "08:30", "2024-01-01", ""] {
            assert!(!rule_matches(&rule(op, value), ""), "{op:?} {value:?}");
        }
    }
    // It still is not equal to a value, and does not contain it.
    assert!(rule_matches(&rule(CondOp::Ne, "100"), ""));
    assert!(rule_matches(&rule(CondOp::NotContains, "a"), ""));
}
