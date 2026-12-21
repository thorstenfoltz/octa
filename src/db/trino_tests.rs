use super::*;

#[test]
fn types_map_including_parameterised_ones() {
    assert_eq!(trino_type_to_arrow("bigint"), "Int64");
    assert_eq!(trino_type_to_arrow("varchar(10)"), "Utf8");
    assert_eq!(
        trino_type_to_arrow("decimal(38,2)"),
        crate::data::decimal::SERVER_DECIMAL
    );
    assert_eq!(
        trino_type_to_arrow("timestamp(6) with time zone"),
        "Timestamp(Microsecond, None)"
    );
    // A time has no date part, so it is not a timestamp.
    assert_eq!(trino_type_to_arrow("time(3)"), "Time64(µs)");
    assert_eq!(trino_type_to_arrow("array(varchar)"), "Utf8");
}

/// Trino sends real JSON types, and a decimal as text so it keeps its
/// precision on the wire: both have to land in the same bucket.
#[test]
fn cells_take_json_types_and_text_numbers() {
    assert_eq!(trino_cell(&Value::Null, "Int64"), CellValue::Null);
    assert_eq!(
        trino_cell(&serde_json::json!(42), "Int64"),
        CellValue::Int(42)
    );
    assert_eq!(
        trino_cell(&serde_json::json!("1.50"), "Float64"),
        CellValue::Float(1.5)
    );
    assert_eq!(
        trino_cell(&serde_json::json!(["a", "b"]), "Utf8"),
        CellValue::Nested("[\"a\",\"b\"]".into())
    );
}

/// A failed Trino statement comes back as HTTP 200 with an `error` object,
/// so the body is the only place the failure shows.
#[test]
fn statement_error_is_read_from_the_body() {
    let v = serde_json::json!({
        "error": {"message": "line 1:8: Column 'nope' cannot be resolved",
                  "errorName": "COLUMN_NOT_FOUND"}
    });
    assert_eq!(
        trino_error(&v).unwrap(),
        "COLUMN_NOT_FOUND: line 1:8: Column 'nope' cannot be resolved"
    );
    assert!(trino_error(&serde_json::json!({"stats": {"state": "RUNNING"}})).is_none());
}

#[test]
fn time_and_interval_types_read_typed() {
    assert_eq!(trino_type_to_arrow("time"), "Time64(µs)");
    assert_eq!(trino_type_to_arrow("time(3)"), "Time64(µs)");
    assert_eq!(trino_type_to_arrow("time(3) with time zone"), "Utf8");
    assert_eq!(trino_type_to_arrow("time with time zone"), "Utf8");
    assert_eq!(
        trino_type_to_arrow("interval day to second"),
        "Duration(µs)"
    );
    assert_eq!(trino_type_to_arrow("interval year to month"), "Utf8");
    assert_eq!(
        trino_cell(&serde_json::json!("14:30:00.250"), "Time64(µs)"),
        CellValue::Time(52_200_250_000_000)
    );
    assert_eq!(
        trino_cell(&serde_json::json!("2 03:04:05.000"), "Duration(µs)"),
        CellValue::Duration((2 * 86_400 + 3 * 3_600 + 4 * 60 + 5) * 1_000_000_000)
    );
    assert_eq!(
        trino_cell(&serde_json::json!("oops"), "Duration(µs)"),
        CellValue::String("oops".into())
    );
}

/// The samples' coordinator speaks plain HTTP: typed as a bare host, Test
/// connection failed with "received corrupt message of type
/// InvalidContentType", which names neither TLS nor what to change.
#[test]
fn a_bare_host_on_a_plain_http_coordinator_says_to_write_http() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            // Read on until Octa hangs up. Closing with the rest of its TLS
            // greeting unread resets the connection, and Windows then drops
            // this answer before Octa has read it (os error 10054).
            while matches!(s.read(&mut buf), Ok(n) if n > 0) {}
        }
    });
    let conn = DbConnection {
        engine: DbEngine::Trino,
        host: "127.0.0.1".into(),
        port,
        ..DbConnection::file("t".into(), "t", DbEngine::DuckDb, "", false)
    };
    let err = TrinoConnector::connect(&conn, None)
        .unwrap()
        .run("SELECT 1", 1)
        .unwrap_err();
    assert!(format!("{err:#}").contains("http://"), "{err:#}");
}
