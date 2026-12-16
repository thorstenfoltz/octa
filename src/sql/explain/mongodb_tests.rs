//! Unit tests for [`mongodb`](super). Fixtures are MongoDB 8's real answers
//! to `explain` at `queryPlanner`.

use super::*;
use crate::sql::explain::StepKind::*;

fn steps(fixture: &str) -> Vec<PlanStep> {
    parse(&serde_json::from_str(fixture).unwrap()).unwrap()
}

fn shape(steps: &[PlanStep]) -> Vec<(usize, StepKind, Option<&str>)> {
    steps
        .iter()
        .map(|s| (s.depth, s.kind, s.table.as_deref()))
        .collect()
}

#[test]
fn a_find_without_an_index_reads_the_collection_and_keeps_the_top_rows() {
    let s = steps(include_str!("fixtures/mongodb_find_collscan.json"));
    assert_eq!(
        shape(&s),
        vec![(0, TopN, None), (1, ReadTable, Some("shop.orders"))]
    );
    assert_eq!(s[0].fact.as_deref(), Some("n DESC"));
    assert_eq!(s[1].fact.as_deref(), Some(r#"{"customer":{"$eq":"c7"}}"#));
}

#[test]
fn a_find_on_an_index_names_it() {
    let s = steps(include_str!("fixtures/mongodb_find_index.json"));
    assert_eq!(
        shape(&s),
        vec![
            (0, Limit, None),
            (1, Other, None),
            (2, Other, None),
            (3, ReadIndex, Some("shop.orders")),
        ]
    );
    assert_eq!(s[0].fact.as_deref(), Some("20"));
    assert!(
        s[3].detail.contains("indexName: status_1_total_-1"),
        "{}",
        s[3].detail
    );
}

#[test]
fn an_aggregation_puts_its_later_stages_above_the_query_layer() {
    let s = steps(include_str!("fixtures/mongodb_aggregate_group.json"));
    assert_eq!(
        shape(&s),
        vec![
            (0, TopN, None),
            (1, Group, None),
            (2, Other, None),
            (3, ReadIndex, Some("shop.orders")),
        ]
    );
    assert_eq!(s[0].fact.as_deref(), Some("spent DESC"));

    let s = steps(include_str!("fixtures/mongodb_aggregate_lookup.json"));
    let kinds: Vec<_> = s.iter().map(|s| (s.depth, s.kind)).collect();
    assert_eq!(
        kinds,
        vec![
            (0, Other),
            (1, Group),
            (2, Join),
            (3, Other),
            (4, ReadTable)
        ]
    );
    assert_eq!(s[2].table.as_deref(), Some("orders"));
    assert_eq!(s[1].fact, None, "a group of everything has no key");
}

#[test]
fn count_and_distinct_read_only_the_index() {
    let s = steps(include_str!("fixtures/mongodb_count.json"));
    assert_eq!(
        shape(&s),
        vec![(0, Other, None), (1, ReadIndex, Some("shop.orders"))]
    );
    let s = steps(include_str!("fixtures/mongodb_distinct.json"));
    assert_eq!(shape(&s), vec![(0, Other, None), (1, ReadIndex, None)]);
}

#[test]
fn plain_words_read_a_mongodb_plan_in_the_order_it_runs() {
    let plan = Plan {
        steps: steps(include_str!("fixtures/mongodb_aggregate_group.json")),
        ..Plan::default()
    };
    let text = crate::sql::explain::plain_text(&plan);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines[0].contains("shop.orders"), "{text}");
    assert!(lines[2].contains("spent DESC"), "{text}");
}

#[test]
fn an_answer_without_a_plan_is_an_error() {
    assert!(parse(&serde_json::json!({ "ok": 1 })).is_err());
}
