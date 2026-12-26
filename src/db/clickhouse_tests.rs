use super::*;

#[test]
fn parse_jsoncompact_names_types_rows() {
    let body = r#"{
          "meta":[{"name":"id","type":"UInt32"},{"name":"name","type":"String"}],
          "data":[[1,"a"],[2,"b"]],
          "rows":2
        }"#;
    let t = parse_jsoncompact(body).unwrap();
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["id", "name"]);
    assert_eq!(t.columns[0].data_type, "Int64"); // UInt32 -> Int64
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.rows[0][0], CellValue::Int(1));
    assert_eq!(t.rows[1][1], CellValue::String("b".into()));
}

#[test]
fn ch_types_map_and_strip_wrappers() {
    assert_eq!(ch_type_to_arrow("Nullable(Int64)"), "Int64");
    assert_eq!(ch_type_to_arrow("LowCardinality(String)"), "Utf8");
    assert_eq!(ch_type_to_arrow("Float32"), "Float64");
    assert_eq!(
        ch_type_to_arrow("DateTime64(3)"),
        "Timestamp(Microsecond, None)"
    );
    assert_eq!(ch_type_to_arrow("Date"), "Date32");
}

#[test]
fn int64_as_string_is_parsed() {
    // ClickHouse serialises 64-bit ints as strings.
    let body =
        r#"{"meta":[{"name":"big","type":"UInt64"}],"data":[["9223372036854775807"]],"rows":1}"#;
    let t = parse_jsoncompact(body).unwrap();
    assert_eq!(t.rows[0][0], CellValue::Int(i64::MAX));
}

#[test]
fn kill_query_sql_escapes_the_id() {
    assert_eq!(
        kill_query_sql("abc-123"),
        "KILL QUERY WHERE query_id = 'abc-123'"
    );
    // A quote in the id must not break out of the literal.
    assert_eq!(kill_query_sql("a'b"), "KILL QUERY WHERE query_id = 'a''b'");
}

#[test]
fn time_types_read_typed() {
    assert_eq!(ch_type_to_arrow("Time"), "Time64(µs)");
    assert_eq!(ch_type_to_arrow("Nullable(Time)"), "Time64(µs)");
    assert_eq!(ch_type_to_arrow("Time64(6)"), "Time64(ns)");
    assert_eq!(ch_type_to_arrow("DateTime"), "Timestamp(Microsecond, None)");
    assert_eq!(
        json_to_cell(&serde_json::json!("14:30:00"), "Time64(µs)"),
        CellValue::Time(52_200_000_000_000)
    );
    assert_eq!(
        json_to_cell(&serde_json::json!("14:30:00.123456"), "Time64(ns)"),
        CellValue::Time(52_200_123_456_000)
    );
}

fn ch(host: &str, port: u16) -> DbConnection {
    DbConnection {
        engine: crate::db::DbEngine::ClickHouse,
        host: host.into(),
        port,
        username: "octa".into(),
        ..DbConnection::file("t".into(), "ch", crate::db::DbEngine::DuckDb, "", false)
    }
}

/// A bare host was plain HTTP on every port but 443 and 8443, so the password
/// on 8123 crossed the network readable, and a typed `http://` was not
/// understood at all (`https://http://..`). A typed address keeps its port,
/// else takes Port; a jump host keeps plain HTTP inside the tunnel.
#[test]
fn a_bare_host_is_https_and_a_typed_address_is_kept() {
    assert_eq!(
        address(&ch("ch.example.com", 8123)),
        "https://ch.example.com:8123/"
    );
    assert_eq!(
        address(&ch("http://10.0.0.5", 8123)),
        "http://10.0.0.5:8123/"
    );
    assert_eq!(
        address(&ch("http://10.0.0.5:9000/", 8123)),
        "http://10.0.0.5:9000/"
    );
    assert_eq!(address(&ch("https://[::1]", 8443)), "https://[::1]:8443/");
    assert_eq!(address(&ch("fe80::1", 8443)), "https://[fe80::1]:8443/");
    let mut tunnelled = ch("ch.internal", 8123);
    tunnelled.tunnel_port = Some(40123);
    assert_eq!(address(&tunnelled), "http://127.0.0.1:40123/");
    tunnelled.port = 8443;
    assert_eq!(address(&tunnelled), "https://127.0.0.1:40123/");
}

/// The password goes in every request's header, so plain HTTP to another
/// computer is refused before anything is sent, unless the connection trusts
/// the network. This computer, a tunnel's end and an empty password are fine.
#[test]
fn a_password_never_crosses_plain_http_to_another_computer_unasked() {
    let refused = |conn: &DbConnection, pw: &str| {
        ClickHouseConnector::connect(conn, Some(pw))
            .err()
            .map(|e| format!("{e:#}"))
    };
    let far = ch("http://10.0.0.5", 8123);
    let err = refused(&far, "pw").expect("a password over plain HTTP is refused");
    assert!(err.starts_with("Octa did not send this to 'ch'"), "{err}");
    assert!(err.contains("https://"), "{err}");
    assert_eq!(refused(&far, ""), None);
    assert_eq!(refused(&ch("http://localhost", 8123), "pw"), None);
    let mut tunnelled = ch("ch.internal", 8123);
    tunnelled.tunnel_port = Some(40123);
    assert_eq!(refused(&tunnelled, "pw"), None);
    let mut trusted = far;
    trusted.tls.password_over_http = true;
    assert_eq!(refused(&trusted, "pw"), None);
}

/// A bare host on a server without TLS failed with rustls' "corrupt message
/// of type InvalidContentType".
#[test]
fn a_bare_host_on_a_plain_http_server_says_to_write_http() {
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
    let mut c = ClickHouseConnector::connect(&ch("127.0.0.1", port), None).unwrap();
    let err = c.query("SELECT 1").unwrap_err();
    assert!(
        format!("{err:#}").contains(&format!("http://127.0.0.1:{port}")),
        "{err:#}"
    );
}

/// One row per line after a line of names and one of types; every batch
/// names the columns, and an error the server writes after the rows started
/// is its message, not a parse failure.
#[test]
fn each_row_lines_become_batches_and_a_late_error_is_the_servers() {
    let body =
        "[\"id\",\"name\"]\n[\"UInt64\",\"String\"]\n[\"1\",\"a\"]\n[\"2\",\"b\"]\n[\"3\",\"c\"]\n";
    let mut got = Vec::new();
    read_each_row(body.as_bytes(), 2, &mut |t| {
        got.push((t.columns.len(), t.row_count()));
        Ok(())
    })
    .unwrap();
    assert_eq!(got, [(2, 2), (2, 1)]);

    let body = "[\"n\"]\n[\"UInt64\"]\n[\"1\"]\nCode: 241. DB::Exception: Memory limit exceeded\n";
    let err = read_each_row(body.as_bytes(), 10, &mut |_| Ok(())).unwrap_err();
    assert!(format!("{err:#}").starts_with("Code: 241."), "{err:#}");
    let body = "[\"n\"]\n[\"UInt64\"]\n{\"exception\": \"Code: 160. too slow\"}\n";
    let err = read_each_row(body.as_bytes(), 10, &mut |_| Ok(())).unwrap_err();
    assert_eq!(format!("{err:#}"), "Code: 160. too slow");
}
