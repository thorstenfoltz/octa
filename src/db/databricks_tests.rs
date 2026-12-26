use super::*;

#[test]
fn parse_databricks_result() {
    let v = serde_json::json!({
        "manifest": { "schema": { "columns": [
            {"name":"id","type_name":"INT"},
            {"name":"name","type_name":"STRING"} ] } },
        "result": { "data_array": [ ["1","alice"], ["2","bob"] ] }
    });
    let t = parse_dbx_result(&v).unwrap();
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["id", "name"]);
    assert_eq!(t.columns[0].data_type, "Int64");
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.rows[0][0], CellValue::Int(1));
}

#[test]
fn external_links_are_read_from_either_shape() {
    // The statement response nests them under `result`.
    let stmt = serde_json::json!({
        "result": { "external_links": [
            {"chunk_index": 0, "external_link": "https://s3/chunk0",
             "next_chunk_internal_link": "/api/2.0/sql/statements/x/result/chunks/1"} ] }
    });
    let links = dbx_external_links(&stmt);
    assert_eq!(
        links,
        vec![DbxLink {
            index: 0,
            url: "https://s3/chunk0".to_string(),
            next_path: Some("/api/2.0/sql/statements/x/result/chunks/1".to_string()),
        }]
    );
    // The chunk-fetch response carries them at the top level, and the last
    // chunk names no successor.
    let chunk = serde_json::json!({
        "external_links": [
            {"chunk_index": 1, "external_link": "https://s3/chunk1"} ]
    });
    let links = dbx_external_links(&chunk);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].index, 1);
    assert_eq!(links[0].next_path, None);
}

#[test]
fn a_result_without_links_walks_nowhere() {
    assert!(dbx_external_links(&serde_json::json!({"result": {}})).is_empty());
    assert!(dbx_external_links(&serde_json::json!({})).is_empty());
}

/// The EXTERNAL_LINKS statement response carries the manifest but no
/// `data_array`, so the parse must still yield the columns.
#[test]
fn external_disposition_parses_columns_without_inline_rows() {
    let v = serde_json::json!({
        "manifest": { "schema": { "columns": [
            {"name":"id","type_name":"INT"} ] } },
        "result": { "external_links": [
            {"chunk_index": 0, "external_link": "https://s3/c0"} ] }
    });
    let t = parse_dbx_result(&v).unwrap();
    assert_eq!(t.columns.len(), 1);
    assert_eq!(t.row_count(), 0);
}

/// A downloaded chunk body is the same JSON_ARRAY shape as inline data,
/// and decodes through the same column types.
#[test]
fn a_chunk_body_decodes_like_inline_data() {
    let columns = vec![
        ColumnInfo {
            name: "id".to_string(),
            data_type: "Int64".to_string(),
        },
        ColumnInfo {
            name: "name".to_string(),
            data_type: "Utf8".to_string(),
        },
    ];
    let mut rows = Vec::new();
    append_dbx_rows(
        &serde_json::json!([["1", "alice"], ["2", null]]),
        &columns,
        &mut rows,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0], CellValue::Int(1));
    assert_eq!(rows[0][1], CellValue::String("alice".to_string()));
    assert_eq!(rows[1][1], CellValue::Null);
    // A second chunk appends rather than replaces.
    append_dbx_rows(&serde_json::json!([["3", "carol"]]), &columns, &mut rows);
    assert_eq!(rows.len(), 3);
}

#[test]
fn dbx_types_map() {
    assert_eq!(dbx_type_to_arrow("BIGINT"), "Int64");
    assert_eq!(
        dbx_type_to_arrow("decimal"),
        crate::data::decimal::SERVER_DECIMAL
    );
    assert_eq!(dbx_type_to_arrow("BOOLEAN"), "Boolean");
    assert_eq!(
        dbx_type_to_arrow("TIMESTAMP_NTZ"),
        "Timestamp(Microsecond, None)"
    );
    assert_eq!(dbx_type_to_arrow("STRUCT"), "Utf8");
}

/// A read-only Databricks connection runs a WITH query that only *mentions* a
/// write word (in a string, a comment, a backtick name, a column), and still
/// refuses one that leads into a write. Before 2026-10-22 any of the four
/// words anywhere refused the query.
#[test]
fn a_with_query_runs_unless_it_leads_into_a_write() {
    for q in [
        "WITH x AS (SELECT 1) SELECT * FROM x",
        "WITH h AS (SELECT * FROM hist WHERE operation IN ('MERGE', 'DELETE', 'UPDATE')) \
         SELECT * FROM h",
        "WITH x AS (SELECT 1) -- insert these later\nSELECT * FROM x",
        "WITH x AS (SELECT `update`, `delete` FROM t) SELECT * FROM x",
        "WITH x AS (SELECT 1 AS delete) SELECT delete FROM x",
        "WITH a (n) AS (SELECT 1), b AS (SELECT n FROM a) SELECT * FROM b",
        "WITH x (SELECT 1) SELECT * FROM x",
        "WITH RECURSIVE r AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM r WHERE n < 3) \
         SELECT * FROM r",
        "/* report */ WITH x AS (SELECT ')' AS p) (SELECT * FROM x)",
        "WITH x AS (SELECT 1) FROM x SELECT *",
        "WITH x AS (SELECT 'EUR', '€' AS sign) VALUES (1)",
        "with x as (select 1) select * from x;",
    ] {
        assert_eq!(with_write_risk(q), None, "{q}");
    }
    for q in [
        "WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x",
        "WITH x AS (SELECT 1) MERGE INTO t USING x ON t.id = x.id WHEN MATCHED THEN DELETE",
        "WITH x AS (SELECT 1) FROM x INSERT INTO t SELECT *",
        "WITH x AS (SELECT ')' AS p) INSERT INTO t SELECT * FROM x",
        "WITH x AS (SELECT 1) /* note */ INSERT INTO t SELECT 1",
        "WITH x AS (SELECT 1) CACHE TABLE c AS SELECT * FROM x",
        // Spark reads `\'` as an escaped quote, so the INSERT is code there;
        // a backslash anywhere falls back to refusing the words outright.
        "WITH x AS (SELECT 'a\\' INSERT INTO t SELECT 1 --') SELECT 1",
        // Nested comments, unclosed strings and stray brackets: no guessing.
        "WITH x AS (SELECT 1) /* /* */ INSERT INTO t SELECT 1 */ SELECT 1",
        "WITH x AS (SELECT 'open) INSERT INTO t SELECT 1",
        "WITH x AS SELECT 1 INSERT INTO t SELECT 1",
    ] {
        assert!(with_write_risk(q).is_some(), "{q}");
    }
    // The blunt fallback still lets a text through that names no write.
    assert_eq!(
        with_write_risk("WITH x AS (SELECT 'a\\b') SELECT * FROM x"),
        None
    );
}

/// Verified live 2026-10-29 on the saved warehouse: the manifest reports
/// `type_name` "INTERVAL" with the qualifier in `type_text`, and the value is
/// the SQL literal itself.
#[test]
fn day_time_intervals_read_as_durations() {
    let v = serde_json::json!({
        "manifest": { "schema": { "columns": [
            {"name":"i","type_text":"INTERVAL DAY TO SECOND","type_name":"INTERVAL"},
            {"name":"m","type_text":"INTERVAL MINUTE","type_name":"INTERVAL"},
            {"name":"h","type_text":"INTERVAL HOUR","type_name":"INTERVAL"},
            {"name":"ym","type_text":"INTERVAL YEAR TO MONTH","type_name":"INTERVAL"} ] } },
        "result": { "data_array": [ [
            "INTERVAL '1 02:03:04' DAY TO SECOND",
            "INTERVAL '-90' MINUTE",
            "INTERVAL '05' HOUR",
            "INTERVAL '1-2' YEAR TO MONTH" ] ] }
    });
    let t = parse_dbx_result(&v).unwrap();
    let types: Vec<&str> = t.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(
        types,
        ["Duration(µs)", "Duration(µs)", "Duration(µs)", "Utf8"]
    );
    let s = 1_000_000_000i64;
    assert_eq!(
        t.rows[0][0],
        CellValue::Duration((86_400 + 2 * 3_600 + 3 * 60 + 4) * s)
    );
    assert_eq!(t.rows[0][1], CellValue::Duration(-90 * 60 * s));
    assert_eq!(t.rows[0][2], CellValue::Duration(5 * 3_600 * s));
    assert_eq!(
        t.rows[0][3],
        CellValue::String("INTERVAL '1-2' YEAR TO MONTH".into())
    );
}

#[test]
fn interval_literal_forms() {
    let s = 1_000_000_000i64;
    assert_eq!(
        dbx_interval("INTERVAL '-1 02:03:04.5' DAY TO SECOND"),
        Some(CellValue::Duration(
            -(86_400 + 2 * 3_600 + 3 * 60 + 4) * s - s / 2
        ))
    );
    assert_eq!(
        dbx_interval("INTERVAL '3' DAY"),
        Some(CellValue::Duration(3 * 86_400 * s))
    );
    assert_eq!(
        dbx_interval("INTERVAL '02:03' HOUR TO MINUTE"),
        Some(CellValue::Duration((2 * 3_600 + 3 * 60) * s))
    );
    assert_eq!(
        dbx_interval("INTERVAL '03:04.25' MINUTE TO SECOND"),
        Some(CellValue::Duration((3 * 60 + 4) * s + s / 4))
    );
    assert_eq!(
        dbx_interval("INTERVAL '7.5' SECOND"),
        Some(CellValue::Duration(7 * s + s / 2))
    );
    assert_eq!(dbx_interval("INTERVAL '1-2' YEAR TO MONTH"), None);
    assert_eq!(dbx_interval("plain"), None);
}

#[test]
fn a_script_is_sent_and_a_lone_begin_is_not() {
    let (address, seen) = crate::db::test_server::refusing();
    let mut c = DatabricksConnector {
        client: RestClient::new(address),
        bearer: "token".into(),
        warehouse_id: "w".into(),
        conn_label: "dbx".into(),
        timeout_secs: 5,
        cancel: CancelFlag::new(),
        in_flight: InFlight::default(),
    };
    crate::db::test_server::only_scripts_are_sent(&mut c, &seen);
}

/// What a warehouse answers: `columns`, then the rows.
fn answer(columns: &[&str], rows: &[&[&str]]) -> String {
    let columns: Vec<Value> = columns
        .iter()
        .map(|c| serde_json::json!({"name": c, "type_name": "STRING"}))
        .collect();
    serde_json::json!({
        "status": {"state": "SUCCEEDED"},
        "manifest": {"schema": {"columns": columns}},
        "result": {"data_array": rows}
    })
    .to_string()
}

fn kinds_listed(
    answers: impl Fn(&str) -> Option<String> + Send + 'static,
) -> Vec<(String, crate::db::overview::TableKind)> {
    let (address, _) = crate::db::test_server::answering(answers);
    let mut c = DatabricksConnector {
        client: RestClient::new(address),
        bearer: "token".into(),
        warehouse_id: "warehouse".into(),
        conn_label: "dbx".into(),
        timeout_secs: 5,
        cancel: CancelFlag::new(),
        in_flight: InFlight::default(),
    };
    c.list_tables_with_kind(Some("main"), "sales").unwrap()
}

const SHOWN: &[&[&str]] = &[
    &["sales", "daily", "false"],
    &["sales", "margin", "false"],
    &["sales", "orders", "false"],
    &["sales", "recent", "false"],
];

/// SHOW VIEWS is documented for plain views only, the information schema for
/// every kind.
#[test]
fn every_kind_of_view_is_told_from_a_table() {
    use crate::db::overview::TableKind::{Table, View};
    let listed = kinds_listed(|body| {
        if body.contains("SHOW TABLES") {
            Some(answer(&["database", "tableName", "isTemporary"], SHOWN))
        } else if body.contains("`main`.information_schema.tables") {
            Some(answer(
                &["table_name", "table_type"],
                &[
                    &["daily", "MATERIALIZED_VIEW"],
                    &["margin", "METRIC_VIEW"],
                    &["orders", "MANAGED"],
                    &["recent", "VIEW"],
                ],
            ))
        } else {
            None
        }
    });
    let kinds: Vec<_> = listed.iter().map(|(n, k)| (n.as_str(), *k)).collect();
    assert_eq!(
        kinds,
        [
            ("daily", View),
            ("margin", View),
            ("orders", Table),
            ("recent", View)
        ]
    );
}

/// A `hive_metastore` has no information schema.
#[test]
fn without_an_information_schema_show_views_names_them() {
    use crate::db::overview::TableKind::{Table, View};
    let listed = kinds_listed(|body| {
        if body.contains("SHOW TABLES") {
            Some(answer(&["database", "tableName", "isTemporary"], SHOWN))
        } else if body.contains("SHOW VIEWS") {
            Some(answer(
                &["namespace", "viewName", "isTemporary"],
                &[&["sales", "recent", "false"]],
            ))
        } else {
            None
        }
    });
    let kinds: Vec<_> = listed.iter().map(|(_, k)| *k).collect();
    assert_eq!(kinds, [Table, Table, Table, View]);
}
