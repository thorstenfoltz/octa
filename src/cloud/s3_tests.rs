use super::*;
use crate::cloud::CloudKind;

fn s3_compatible_conn() -> CloudConnection {
    CloudConnection {
        id: "t".into(),
        name: "MinIO".into(),
        kind: CloudKind::S3,
        bucket: "bucket".into(),
        region: Some("us-east-1".into()),
        endpoint: Some("http://localhost:9000".into()),
        force_path_style: true,
        allow_http: true,
        allow_writes: true,
        ..Default::default()
    }
}

#[test]
fn builds_s3_compatible_provider_without_network() {
    // build() configures the client; it does not connect, so this is
    // hermetic. We only assert construction succeeds.
    let keys = StaticKeys {
        access_key_id: "AKIA".into(),
        secret_access_key: "secret".into(),
        token: None,
    };
    let provider = build_s3_provider(&s3_compatible_conn(), Some(&keys));
    assert!(provider.is_ok());
}

/// S3 can answer a copy with "200 OK" and report the failure in the body.
/// `object_store` before 0.14.3 read the status alone, so a move went on to
/// delete the only copy there was.
#[test]
fn a_move_whose_copy_fails_behind_a_200_keeps_the_original() {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::{Arc, Mutex};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut conn = s3_compatible_conn();
    conn.endpoint = Some(format!("http://{}", listener.local_addr().unwrap()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = BufReader::new(stream.try_clone().unwrap()).lines();
            let first = request.next().unwrap().unwrap();
            let method = first.split(' ').next().unwrap().to_string();
            // The headers, up to the empty line. Neither request has a body.
            for line in request.by_ref() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let body = match &method[..] {
                "PUT" => "<Error><Code>AccessDenied</Code><Message>no</Message></Error>",
                _ => "",
            };
            log.lock().unwrap().push(method);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let keys = StaticKeys {
        access_key_id: "AKIA".into(),
        secret_access_key: "secret".into(),
        token: None,
    };
    let store = build_s3_provider(&conn, Some(&keys)).unwrap();
    let moved = crate::cloud::ops::move_(&store, "a.csv", &store, "b.csv", 1);
    // A refused copy asks the size once (HEAD), in case the object is over
    // the 5 GiB a single copy takes; it deletes nothing.
    assert_eq!(
        *seen.lock().unwrap(),
        ["PUT", "HEAD"],
        "copied once, deleted nothing"
    );
    let err = format!("{:#}", moved.unwrap_err());
    assert!(err.contains("AccessDenied"), "{err}");
}
