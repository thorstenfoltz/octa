//! Stands in for a query service that runs only in the cloud, so what Octa
//! sends it can be checked without an account.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

use super::DbConnector;

/// A server that refuses everything. Returns its address and the bodies it got.
pub(crate) fn refusing() -> (String, Arc<Mutex<Vec<String>>>) {
    answering(|_| None)
}

/// A server that sends the JSON `answer` makes of a request's body, and
/// refuses a request it makes none of.
pub(crate) fn answering(
    answer: impl Fn(&str) -> Option<String> + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let bodies = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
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
            let body = String::from_utf8(body).unwrap();
            let (status, json) = match answer(&body) {
                Some(json) => ("200 OK", json),
                None => ("400 Bad Request", String::new()),
            };
            bodies.lock().unwrap().push(body);
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{json}",
                json.len()
            );
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    (address, seen)
}

/// `BEGIN` alone has nothing to do on an engine without transactions. A script
/// that starts with it goes to the server: kept back, it was reported as done
/// and nothing had run.
pub(crate) fn only_scripts_are_sent(c: &mut dyn DbConnector, seen: &Mutex<Vec<String>>) {
    for sql in ["BEGIN", "COMMIT", "ROLLBACK;"] {
        c.execute(sql).unwrap();
    }
    assert!(seen.lock().unwrap().is_empty());
    c.execute("BEGIN UPDATE t SET a = 1; END")
        .expect_err("the server refused it");
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter()
            .any(|b| b.contains("BEGIN UPDATE t SET a = 1; END")),
        "{seen:?}"
    );
}
