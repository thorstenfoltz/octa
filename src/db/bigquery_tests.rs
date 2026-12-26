use super::*;

/// The token is what tells the walk there is more; an absent or empty one
/// is the end of the result, not a page to fetch.
#[test]
fn page_token_marks_the_end_of_a_result() {
    assert_eq!(
        bq_page_token(&serde_json::json!({"pageToken": "abc"})),
        Some("abc".to_string())
    );
    assert_eq!(bq_page_token(&serde_json::json!({"pageToken": ""})), None);
    assert_eq!(bq_page_token(&serde_json::json!({})), None);
}

#[test]
fn page_path_carries_an_escaped_token() {
    assert_eq!(
        bq_page_path("proj", "job_1", 100, "a+b/c=="),
        "bigquery/v2/projects/proj/queries/job_1?maxResults=100&pageToken=a%2Bb%2Fc%3D%3D"
    );
}

#[test]
fn a_page_body_appends_to_the_rows_in_hand() {
    let columns = vec![ColumnInfo {
        name: "id".to_string(),
        data_type: "Int64".to_string(),
    }];
    let mut rows = vec![vec![CellValue::Int(1)]];
    append_bq_rows(
        &serde_json::json!([{"f":[{"v":"2"}]}, {"f":[{"v":null}]}]),
        &columns,
        &mut rows,
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1][0], CellValue::Int(2));
    assert_eq!(rows[2][0], CellValue::Null);
}

#[test]
fn parse_bigquery_query_response() {
    let v = serde_json::json!({
        "schema": { "fields": [
            {"name":"id","type":"INTEGER"},
            {"name":"name","type":"STRING"} ] },
        "rows": [
            {"f":[{"v":"1"},{"v":"alice"}]},
            {"f":[{"v":"2"},{"v":"bob"}]} ]
    });
    let t = parse_bq_result(&v).unwrap();
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["id", "name"]);
    assert_eq!(t.columns[0].data_type, "Int64");
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.rows[0][0], CellValue::Int(1));
    assert_eq!(t.rows[1][1], CellValue::String("bob".into()));
}

#[test]
fn bq_types_and_null_cell() {
    assert_eq!(bq_type_to_arrow("INT64"), "Int64");
    assert_eq!(
        bq_type_to_arrow("NUMERIC"),
        crate::data::decimal::SERVER_DECIMAL
    );
    assert_eq!(
        bq_type_to_arrow("TIMESTAMP"),
        "Timestamp(Microsecond, None)"
    );
    assert_eq!(bq_cell(&Value::Null, "Int64"), CellValue::Null);
}

/// TIMESTAMP arrives as float seconds, DATETIME as ISO text.
#[test]
fn timestamps_and_datetimes_become_datetime_text() {
    let ts = "Timestamp(Microsecond, None)";
    let cell = |s: &str| bq_cell(&serde_json::json!(s), ts);
    assert_eq!(
        cell("1.7036064E9"),
        CellValue::DateTime("2023-12-26 16:00:00".into())
    );
    assert_eq!(
        cell("1.703606400123456E9"),
        CellValue::DateTime("2023-12-26 16:00:00.123456".into())
    );
    assert_eq!(
        cell("-0.5"),
        CellValue::DateTime("1969-12-31 23:59:59.500".into())
    );
    assert_eq!(
        cell("2024-01-02T03:04:05"),
        CellValue::DateTime("2024-01-02 03:04:05".into())
    );
}

#[test]
fn time_and_interval_columns_read_typed() {
    let v = serde_json::json!({
        "schema": {"fields": [
            {"name": "t", "type": "TIME"}, {"name": "i", "type": "INTERVAL"}]},
        "rows": [
            {"f": [{"v": "14:30:00.250000"}, {"v": "0-0 2 3:0:0"}]},
            {"f": [{"v": "00:00:01"}, {"v": "1-0 0 0:0:0"}]}
        ]
    });
    let t = parse_bq_result(&v).unwrap();
    assert_eq!(t.columns[0].data_type, "Time64(µs)");
    assert_eq!(t.columns[1].data_type, "Duration(µs)");
    assert_eq!(t.rows[0][0], CellValue::Time(52_200_250_000_000));
    assert_eq!(
        t.rows[0][1],
        CellValue::Duration((2 * 86_400 + 3 * 3_600) * 1_000_000_000)
    );
    // A month part cannot be a Duration; it stays the original text.
    assert_eq!(t.rows[1][1], CellValue::String("1-0 0 0:0:0".into()));
}

/// Google's project list names only projects the account belongs to, so a
/// public project named under Also show would never show in the sidebar.
#[test]
fn the_database_and_also_show_projects_are_always_catalogs() {
    let ids = vec!["b".to_string(), "a".to_string()];
    let shown = [
        "a".to_string(),
        " bigquery-public-data ".to_string(),
        String::new(),
    ];
    assert_eq!(
        with_projects(ids, &shown),
        ["a", "b", "bigquery-public-data"]
    );
}

#[test]
fn several_projects_split_at_commas_semicolons_and_spaces() {
    assert_eq!(
        split_projects(" bigquery-public-data, other;third  other\t"),
        ["bigquery-public-data", "other", "third"]
    );
    assert!(split_projects(" , ").is_empty());
}

/// Before 0.23.2 Database was the browsed project and `billing_project` the
/// paying one. Today Database pays and the browsed one is shown besides.
#[test]
fn an_old_billing_project_becomes_the_database() {
    assert_eq!(
        settle_billing_project("bigquery-public-data", "mine", &[]),
        ("mine".to_string(), vec!["bigquery-public-data".to_string()])
    );
    // Nothing to move: no billing project, or the same one.
    assert_eq!(
        settle_billing_project(" mine ", "  ", &["x".to_string()]),
        ("mine".to_string(), vec!["x".to_string()])
    );
    assert_eq!(
        settle_billing_project("mine", "mine", &[]),
        ("mine".to_string(), vec![])
    );
    // The paying project is not listed twice, nor is a repeat.
    assert_eq!(
        settle_billing_project(
            "bigquery-public-data",
            "mine",
            &["mine".to_string(), "bigquery-public-data".to_string()]
        ),
        ("mine".to_string(), vec!["bigquery-public-data".to_string()])
    );
}

/// `datasets.list` answers 50 at a time; bigquery-public-data holds hundreds.
#[test]
fn listings_follow_every_page() {
    let pages = [
        serde_json::json!({
            "datasets": [{"datasetReference": {"datasetId": "one"}}],
            "nextPageToken": "t2"
        }),
        serde_json::json!({"datasets": [{"datasetReference": {"datasetId": "two"}}]}),
    ];
    let mut asked: Vec<Option<String>> = Vec::new();
    let ids = collect_pages(
        |token| {
            asked.push(token.map(str::to_string));
            Ok(pages[asked.len() - 1].clone())
        },
        "datasets",
        "/datasetReference/datasetId",
    )
    .unwrap();
    assert_eq!(ids, ["one", "two"]);
    assert_eq!(asked, [None, Some("t2".to_string())]);
}

#[test]
fn a_page_query_joins_onto_a_path_with_or_without_a_query() {
    assert_eq!(
        with_page_token("v1/projects", "a+b"),
        "v1/projects?pageToken=a%2Bb"
    );
    assert_eq!(
        with_page_token("v1/x?maxResults=5", "t"),
        "v1/x?maxResults=5&pageToken=t"
    );
}

#[test]
fn a_missing_jobs_permission_points_at_database_and_also_show() {
    let e = anyhow::anyhow!(
        "HTTP 403: Access Denied: Project bigquery-public-data: User does not have \
         bigquery.jobs.create permission in project bigquery-public-data"
    );
    let said = format!("{:#}", jobs_create_hint(e));
    assert!(
        said.contains("Database") && said.contains("Also show projects"),
        "{said}"
    );
    let other = anyhow::anyhow!("HTTP 404: Not found");
    assert!(!format!("{:#}", jobs_create_hint(other)).contains("Also show"));
}

/// `tables.list` names each item's type; views and materialised views are
/// marked, tables, external tables and snapshots are not.
#[test]
fn listed_tables_carry_their_type() {
    use crate::db::overview::TableKind;
    let items: Vec<Value> = serde_json::from_str(
        r#"[
          {"tableReference": {"tableId": "orders"}, "type": "TABLE"},
          {"tableReference": {"tableId": "v_daily"}, "type": "VIEW"},
          {"tableReference": {"tableId": "mv_sum"}, "type": "MATERIALIZED_VIEW"},
          {"tableReference": {"tableId": "ext"}, "type": "EXTERNAL"},
          {"tableReference": {"tableId": "snap"}, "type": "SNAPSHOT"},
          {"type": "TABLE"}
        ]"#,
    )
    .unwrap();
    assert_eq!(
        table_kinds(&items),
        vec![
            ("orders".to_string(), TableKind::Table),
            ("v_daily".to_string(), TableKind::View),
            ("mv_sum".to_string(), TableKind::View),
            ("ext".to_string(), TableKind::Table),
            ("snap".to_string(), TableKind::Table),
        ]
    );
}

/// A copy or export runs ONE query job and reads its pages: a job per
/// 50,000 rows billed the whole table once per page. The fake server hands
/// out the numbers 1 to 7 in pages of the size asked, and counts jobs.
#[test]
fn fetch_batches_runs_one_job_and_reads_its_pages() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const TOTAL: usize = 7;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let jobs = Arc::new(AtomicUsize::new(0));
    let counted = jobs.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let target = first.split(' ').nth(1).unwrap().to_string();
            let (page, from) = if first.starts_with("POST") {
                counted.fetch_add(1, Ordering::SeqCst);
                let v: Value = serde_json::from_slice(&body).unwrap();
                (v["maxResults"].as_u64().unwrap() as usize, 0)
            } else {
                let arg = |k: &str| {
                    target
                        .split(['?', '&'])
                        .find_map(|kv| kv.strip_prefix(k))
                        .unwrap()
                        .parse::<usize>()
                        .unwrap()
                };
                (arg("maxResults="), arg("pageToken="))
            };
            let to = (from + page).min(TOTAL);
            let rows: Vec<Value> = (from..to)
                .map(|i| serde_json::json!({ "f": [{ "v": (i + 1).to_string() }] }))
                .collect();
            let mut answer = serde_json::json!({
                "jobComplete": true,
                "jobReference": { "jobId": "j" },
                "schema": { "fields": [{ "name": "n", "type": "INTEGER" }] },
                "rows": rows,
            });
            if to < TOTAL {
                answer["pageToken"] = to.to_string().into();
            }
            let text = answer.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    let mut c = BigQueryConnector {
        client: RestClient::new(format!("http://{addr}")),
        bearer: "token".into(),
        project: "p".into(),
        also_show: Vec::new(),
        conn_label: "bq".into(),
        timeout_secs: 5,
        cancel: CancelFlag::new(),
        in_flight: InFlight::default(),
    };
    let mut batches = Vec::new();
    c.fetch_batches("SELECT n FROM t", 3, &mut |t| {
        batches.push(t.rows.iter().map(|r| r[0].to_string()).collect::<Vec<_>>());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        batches,
        vec![vec!["1", "2", "3"], vec!["4", "5", "6"], vec!["7"]]
    );
    assert_eq!(jobs.load(Ordering::SeqCst), 1, "one job");
}

#[test]
fn a_script_is_sent_and_a_lone_begin_is_not() {
    let (address, seen) = crate::db::test_server::refusing();
    let mut c = BigQueryConnector {
        client: RestClient::new(address),
        bearer: "token".into(),
        project: "p".into(),
        also_show: Vec::new(),
        conn_label: "bq".into(),
        timeout_secs: 5,
        cancel: CancelFlag::new(),
        in_flight: InFlight::default(),
    };
    crate::db::test_server::only_scripts_are_sent(&mut c, &seen);
}
