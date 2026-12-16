use super::*;

#[test]
fn a_signed_query_string_is_in_canonical_order() {
    assert_eq!(
        canonical_query("h=index&format=json"),
        "format=json&h=index"
    );
    assert_eq!(canonical_query(""), "");
    assert_eq!(seg("logs+2026.12"), "logs%2B2026.12");
}

#[test]
fn search_hits_become_documents_with_the_id_first() {
    let v = json!({"hits": {"hits": [
        {"_index": "i", "_id": "a1", "_source": {"name": "x", "n": 1}},
        {"_index": "i", "_id": "a2"}
    ]}});
    let docs = hits(&v);
    assert_eq!(
        Value::Object(docs[0].clone()),
        json!({"_id": "a1", "name": "x", "n": 1})
    );
    assert_eq!(Value::Object(docs[1].clone()), json!({"_id": "a2"}));
    assert!(hits(&json!({})).is_empty());
}

#[test]
fn both_sql_answers_are_read() {
    let es = json!({
        "columns": [{"name": "a", "type": "long"}, {"name": "b", "type": "keyword"}],
        "rows": [[1, "x"], [2, null]],
        "cursor": "c1"
    });
    let page = sql_page(&es);
    assert_eq!(page.columns, Some(vec!["a".into(), "b".into()]));
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.cursor.as_deref(), Some("c1"));
    // A later Elasticsearch page: rows only, and the last one has no cursor.
    let last = sql_page(&json!({"rows": [[3, "z"]]}));
    assert_eq!(last.columns, None);
    assert_eq!(last.cursor, None);

    let os = json!({
        "schema": [{"name": "a", "type": "long"}, {"name": "b", "alias": "bee", "type": "text"}],
        "datarows": [[1, "x"]],
        "total": 1, "size": 1, "status": 200
    });
    let page = sql_page(&os);
    assert_eq!(page.columns, Some(vec!["a".into(), "bee".into()]));
    assert_eq!(page.rows, vec![vec![json!(1), json!("x")]]);
    assert_eq!(page.cursor, None);
}

#[test]
fn a_mapping_lists_every_field_dotted_with_its_types() {
    let v = json!({
        "logs-1": {"mappings": {"properties": {
            "msg": {"type": "text"},
            "host": {"properties": {"name": {"type": "keyword"}}}
        }}},
        "logs-2": {"mappings": {"properties": {
            "msg": {"type": "keyword"}
        }}}
    });
    assert_eq!(
        mapping_fields(&v),
        vec![
            (
                "msg".to_string(),
                vec!["text".to_string(), "keyword".to_string()]
            ),
            ("host".to_string(), vec!["object".to_string()]),
            ("host.name".to_string(), vec!["keyword".to_string()]),
        ]
    );
}

#[test]
fn a_bulk_body_takes_the_id_column_as_the_document_id() {
    let mut data = DataTable::empty();
    data.columns = vec![
        ColumnInfo {
            name: "_id".into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "n".into(),
            data_type: "Int64".into(),
        },
    ];
    data.rows = vec![
        vec![CellValue::String("k1".into()), CellValue::Int(1)],
        vec![CellValue::Null, CellValue::Int(2)],
    ];
    let body = String::from_utf8(bulk_body("idx", &data, 0..2, false)).unwrap();
    let lines: Vec<Value> = body
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![
            json!({"index": {"_index": "idx", "_id": "k1"}}),
            json!({"n": 1}),
            json!({"index": {"_index": "idx"}}),
            json!({"n": 2}),
        ]
    );
    // An update leaves a document its other fields, or makes it.
    let body = String::from_utf8(bulk_body("idx", &data, 0..1, true)).unwrap();
    let lines: Vec<Value> = body
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![
            json!({"update": {"_index": "idx", "_id": "k1"}}),
            json!({"doc": {"n": 1}, "doc_as_upsert": true}),
        ]
    );
    assert_eq!(ids_body(&data, &[0]), json!({"ids": ["k1"]}));
}

#[test]
fn a_bulk_answer_names_the_first_refused_document() {
    let ok = json!({"errors": false, "items": [{"index": {"status": 201}}]});
    assert_eq!(bulk_refusal(&ok), None);
    let bad = json!({"errors": true, "items": [
        {"index": {"status": 201}},
        {"index": {"status": 400, "error": {"type": "mapper_parsing_exception", "reason": "failed to parse field [n]"}}}
    ]});
    assert_eq!(
        bulk_refusal(&bad),
        Some((1, "failed to parse field [n]".to_string()))
    );
}

#[test]
fn a_dev_tools_request_is_read_and_anything_else_stays_sql() {
    let ok = |text: &str| parse_request(text).unwrap().unwrap();
    let r = ok(
        "GET orders/_search\n{\n  \"query\": { \"match\": { \"status\": \"A\" } },\n  \"size\": 5\n}",
    );
    assert_eq!(r.index.as_deref(), Some("orders"));
    assert!(!r.count);
    assert_eq!(
        r.body,
        Some(json!({"query": {"match": {"status": "A"}}, "size": 5}))
    );
    let r = ok("  post /logs-*,metrics/_count?q=level:error&pretty");
    assert_eq!(r.index.as_deref(), Some("logs-*,metrics"));
    assert!(r.count && r.body.is_none());
    assert_eq!(r.query, "pretty=&q=level%3Aerror");
    assert_eq!(ok("GET _search").index, None);
    // SQL, including SQL starting with a method's name.
    for sql in [
        "SELECT * FROM orders",
        "DELETE FROM orders",
        "GET",
        "select 1",
    ] {
        assert!(parse_request(sql).is_none(), "{sql}");
        assert!(!is_rest_request(sql), "{sql}");
    }
}

#[test]
fn a_request_that_writes_or_cannot_be_read_is_refused_in_words() {
    let why = |text: &str| parse_request(text).unwrap().unwrap_err();
    for text in [
        "DELETE orders",
        "PUT orders/_doc/1\n{\"a\": 1}",
        "POST orders/_delete_by_query\n{}",
        "POST _bulk",
        "GET orders/_mapping",
    ] {
        assert!(
            why(text).starts_with("Octa sends only a search or a count"),
            "{text}"
        );
    }
    assert_eq!(
        why("\nGET orders/_search\n{\n  \"size\": 5\n  \"from\": 1\n}"),
        "The body after the first line is not JSON: expected `,` or `}` (line 5, column 3)."
    );
    assert!(why("GET orders/_search\n[1]").contains("one JSON object"));
}

#[test]
fn aggregations_become_rows_when_no_document_is_asked_for() {
    let terms = json!({"by_status": {"buckets": [
        {"key": "A", "doc_count": 3, "total": {"value": 12.5}},
        {"key": "B", "doc_count": 1, "total": {"value": 2.0}}
    ]}});
    let rows = aggregation_rows(terms.as_object().unwrap());
    assert_eq!(
        Value::Array(rows.into_iter().map(Value::Object).collect()),
        json!([
            {"by_status": "A", "doc_count": 3, "total": 12.5},
            {"by_status": "B", "doc_count": 1, "total": 2.0}
        ])
    );
    let dates = json!({"per_day": {"buckets": [
        {"key": 1767225600000_i64, "key_as_string": "2026-01-01", "doc_count": 4}
    ]}});
    assert_eq!(
        aggregation_rows(dates.as_object().unwrap())[0]["per_day"],
        json!("2026-01-01")
    );
    let named = json!({"kinds": {"buckets": {"errors": {"doc_count": 2}}}});
    assert_eq!(
        aggregation_rows(named.as_object().unwrap())[0]["kinds"],
        json!("errors")
    );
    let metrics = json!({"avg_total": {"value": 7.25}, "spread": {"min": 1, "max": 9}});
    assert_eq!(
        Value::Object(aggregation_rows(metrics.as_object().unwrap()).remove(0)),
        json!({"avg_total": 7.25, "spread": {"min": 1, "max": 9}})
    );
}

#[test]
fn format_indents_a_request_body_and_leaves_sql_alone() {
    assert_eq!(
        format_request("get orders/_search\n{\"size\":1,\"query\":{\"match_all\":{}}}").as_deref(),
        Some(
            "GET orders/_search\n{\n  \"size\": 1,\n  \"query\": {\n    \"match_all\": {}\n  }\n}"
        )
    );
    assert_eq!(
        format_request("GET orders/_count").as_deref(),
        Some("GET orders/_count")
    );
    assert_eq!(format_request("SELECT 1"), None);
}

/// `_cat/indices` answers every figure as text, and nothing for a closed index.
#[test]
fn cat_indices_figures_are_read_from_text() {
    let v = serde_json::json!([
        { "index": "orders", "docs.count": "1200", "pri.store.size": "40960" },
        { "index": "closed", "docs.count": null, "pri.store.size": null }
    ]);
    let f = index_figures(&v);
    assert_eq!(f["orders"], (Some(1200), Some(40960)));
    assert_eq!(f["closed"], (None, None));
}
