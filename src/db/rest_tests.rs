use super::*;

/// The over-sized-body error is the one a user can act on, so it must name
/// the setting rather than repeat ureq's byte count. Everything else keeps
/// ureq's own words.
#[test]
fn oversized_body_error_names_the_page_size_setting() {
    let msg = body_read_error(ureq::Error::BodyExceedsLimit(10 * 1024 * 1024)).to_string();
    assert!(msg.contains("256 MB"), "{msg}");
    assert!(msg.contains("Live database page size"), "{msg}");

    let other = body_read_error(ureq::Error::HostNotFound).to_string();
    assert_eq!(other, "host not found");
}

#[test]
fn extract_error_message_from_body() {
    let v = serde_json::json!({"message":"bad token","code":"390144"});
    assert_eq!(rest_error_message(&v), "bad token");
}

#[test]
fn extract_nested_error_message() {
    let v = serde_json::json!({"error":{"message":"nope","status":401}});
    assert_eq!(rest_error_message(&v), "nope");
}

/// A Databricks statement failure, exactly as the API returns it. Without
/// the `status.error.message` arm this stringified the entire response
/// into the status bar.
#[test]
fn extract_databricks_statement_error_message() {
    let v = serde_json::json!({
        "statement_id": "01f1a783-5e31-18b9-9daa-c4aa79442a40",
        "status": {
            "state": "FAILED",
            "error": {
                "error_code": "BAD_REQUEST",
                "message": "Inline byte limit exceeded."
            }
        }
    });
    assert_eq!(rest_error_message(&v), "Inline byte limit exceeded.");
}

#[test]
fn poll_stops_on_success() {
    let states = std::cell::Cell::new(0);
    let out = poll(
        || {
            let s = states.get();
            states.set(s + 1);
            Ok(serde_json::json!({"status": if s < 2 {"RUNNING"} else {"SUCCEEDED"}}))
        },
        |v| v["status"] == "SUCCEEDED",
        |v| v["status"] == "FAILED",
        || false,
        3,
        Duration::from_millis(0),
    )
    .unwrap();
    assert_eq!(out["status"], "SUCCEEDED");
}

#[test]
fn poll_fails_on_error_state() {
    let out = poll(
        || Ok(serde_json::json!({"status":"FAILED","message":"boom"})),
        |v| v["status"] == "SUCCEEDED",
        |v| v["status"] == "FAILED",
        || false,
        3,
        Duration::from_millis(0),
    );
    assert_eq!(out.unwrap_err().to_string(), "boom");
}

/// The budget is stated in seconds because that is the unit the
/// connection's setting uses, and the message has to name the knob.
#[test]
fn poll_tries_convert_a_second_budget_into_attempts() {
    // 60s total, 30s of it already spent server-side: 30s of polling at
    // 500ms is 60 attempts, which is what the connectors did before the
    // timeout was configurable.
    assert_eq!(poll_tries(60, 30), 60);
    assert_eq!(poll_tries(60, 0), 120);
    // A budget entirely eaten by the server wait still asks once.
    assert_eq!(poll_tries(30, 30), 1);
    assert_eq!(poll_tries(1, 99), 1);
}

#[test]
fn poll_exhausts() {
    let out = poll(
        || Ok(serde_json::json!({"status":"RUNNING"})),
        |v| v["status"] == "SUCCEEDED",
        |_| false,
        || false,
        2,
        Duration::from_millis(0),
    );
    assert!(out.unwrap_err().to_string().contains("did not finish"));
}

#[test]
fn cancel_paths_match_each_vendor_api() {
    assert_eq!(
        snowflake_cancel_path("01b2-c3d4"),
        "api/v2/statements/01b2-c3d4/cancel"
    );
    assert_eq!(
        databricks_cancel_path("01ef-9a"),
        "api/2.0/sql/statements/01ef-9a"
    );
    assert_eq!(
        bigquery_cancel_path("my-proj", "job_123"),
        "bigquery/v2/projects/my-proj/jobs/job_123/cancel"
    );
}

#[test]
fn poll_stops_when_aborted() {
    let calls = std::cell::Cell::new(0);
    let out = poll(
        || {
            calls.set(calls.get() + 1);
            Ok(serde_json::json!({ "done": false }))
        },
        |v| v["done"].as_bool().unwrap_or(false),
        |_| false,
        || calls.get() >= 2,
        100,
        Duration::ZERO,
    );
    let err = out.expect_err("an aborted poll must be an error");
    assert!(
        err.to_string().contains("cancelled"),
        "message should name the cancellation, got: {err}"
    );
    assert_eq!(
        calls.get(),
        2,
        "poll must stop as soon as abort reports true"
    );
}

/// Databricks answers `2024-01-02T03:04:05.123Z` (seen live 2026-10-28).
#[test]
fn an_iso_timestamp_is_stored_in_octas_spelling() {
    assert_eq!(
        string_cell(
            &serde_json::json!("2024-01-02T03:04:05.123Z"),
            "Timestamp(Microsecond, None)"
        ),
        CellValue::DateTime("2024-01-02 03:04:05.123".into())
    );
}

#[test]
fn string_cell_reads_time_types() {
    let v = serde_json::json!("14:30:00");
    assert_eq!(
        string_cell(&v, "Time64(µs)"),
        CellValue::Time(52_200_000_000_000)
    );
    assert_eq!(
        string_cell(&v, "Duration(µs)"),
        CellValue::Duration(52_200_000_000_000)
    );
    assert_eq!(
        string_cell(&serde_json::json!("nope"), "Time64(µs)"),
        CellValue::String("nope".into())
    );
}

/// Elasticsearch and OpenSearch put the reason under `error`; DynamoDB spells
/// its message with a capital M on some errors.
#[test]
fn search_and_dynamodb_errors_give_their_reason() {
    let es = serde_json::json!({
        "error": {"root_cause": [], "type": "index_not_found_exception", "reason": "no such index [x]"},
        "status": 404
    });
    assert_eq!(rest_error_message(&es), "no such index [x]");
    let ddb = serde_json::json!({
        "__type": "com.amazon.coral.validate#ValidationException",
        "Message": "The table does not exist"
    });
    assert_eq!(rest_error_message(&ddb), "The table does not exist");
}

fn conn(host: &str, port: u16) -> super::super::DbConnection {
    use super::super::{DbConnection, DbEngine};
    let mut c = DbConnection::file("t".into(), "t", DbEngine::Elasticsearch, "", false);
    c.host = host.into();
    c.port = port;
    c
}

#[test]
fn the_address_follows_the_port_unless_a_scheme_is_given() {
    assert_eq!(base_url(&conn("localhost", 9200)), "http://localhost:9200");
    assert_eq!(
        base_url(&conn("deploy.es.cloud.example", 443)),
        "https://deploy.es.cloud.example"
    );
    assert_eq!(
        base_url(&conn("deploy.es.cloud.example", 9243)),
        "https://deploy.es.cloud.example:9243"
    );
    assert_eq!(
        base_url(&conn("https://search-x.eu-west-1.es.amazonaws.com/", 9200)),
        "https://search-x.eu-west-1.es.amazonaws.com"
    );
    assert_eq!(
        base_url(&conn("http://10.0.0.5:9201/ignored/path", 9200)),
        "http://10.0.0.5:9201"
    );
    assert_eq!(base_url(&conn("fe80::1", 8000)), "http://[fe80::1]:8000");
    // Through a jump host the loopback forward is dialled.
    let mut c = conn("es.internal", 9200);
    c.tunnel_port = Some(40000);
    assert_eq!(base_url(&c), "http://127.0.0.1:40000");
}

/// A listing in pages of 50, as Athena hands out tables: all 120 arrive,
/// each page asked for with the token the one before gave.
#[test]
fn every_page_follows_the_tokens_to_the_end() {
    let mut asked: Vec<Option<String>> = Vec::new();
    let all = every_page(|token| {
        asked.push(token.map(str::to_string));
        let from: usize = token.map_or(0, |t| t.parse().unwrap());
        let to = (from + 50).min(120);
        let next = (to < 120).then(|| to.to_string());
        Ok(((from..to).collect::<Vec<usize>>(), next))
    })
    .unwrap();
    assert_eq!(all, (0..120).collect::<Vec<_>>());
    assert_eq!(asked, [None, Some("50".into()), Some("100".into())]);
}

/// An empty token ends the listing, as no token does.
#[test]
fn every_page_stops_at_an_empty_token() {
    let mut calls = 0;
    let all = every_page(|_| {
        calls += 1;
        Ok((vec![1], Some(String::new())))
    })
    .unwrap();
    assert_eq!((all, calls), (vec![1], 1));
}

/// A service that never stops handing out tokens is stopped, with a reason.
#[test]
fn every_page_gives_up_on_a_listing_without_end() {
    let err = every_page(|_| Ok((Vec::<u8>::new(), Some("again".into())))).unwrap_err();
    assert!(err.to_string().contains("had not ended"), "{err}");
}
