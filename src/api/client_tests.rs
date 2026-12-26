use super::*;
use crate::api::{ApiAuth, ApiPaging};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

/// A one-shot HTTP stub on a loopback port.
///
/// Worth the forty lines: the page loop's whole job is deciding whether there
/// is a next page, and every mode decides it from something only a real
/// response carries - a short page, a cursor in the body, a `Link` header.
/// Testing that against hand-built `Value`s would test the wrong half.
struct Stub {
    port: u16,
    handle: Option<std::thread::JoinHandle<Vec<String>>>,
}

/// One answer of the stub.
struct Answer {
    status: u16,
    headers: Vec<String>,
    body: String,
}

impl Answer {
    fn ok(body: String) -> Answer {
        Answer {
            status: 200,
            headers: Vec::new(),
            body,
        }
    }

    fn status(status: u16, headers: &[&str]) -> Answer {
        Answer {
            status,
            headers: headers.iter().map(|h| h.to_string()).collect(),
            body: json!({"detail": "no"}).to_string(),
        }
    }
}

impl Stub {
    /// Bind a port without serving yet, so a test can build a `Link` header
    /// that points back at this stub before deciding what to serve.
    fn bind() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    /// `pages` is the body (and optional Link header) to serve, in order.
    fn serve(pages: Vec<(String, Option<String>)>) -> Stub {
        let (listener, port) = Stub::bind();
        Stub::serve_on(listener, port, pages)
    }

    fn serve_on(listener: TcpListener, port: u16, pages: Vec<(String, Option<String>)>) -> Stub {
        let answers = pages
            .into_iter()
            .map(|(body, link)| Answer {
                headers: link.map(|l| format!("Link: {l}")).into_iter().collect(),
                ..Answer::ok(body)
            })
            .collect();
        Stub::answer_on(listener, port, answers)
    }

    fn answer(answers: Vec<Answer>) -> Stub {
        let (listener, port) = Stub::bind();
        Stub::answer_on(listener, port, answers)
    }

    fn answer_on(listener: TcpListener, port: u16, answers: Vec<Answer>) -> Stub {
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for a in answers {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                // Drain the rest of the request head.
                loop {
                    let mut l = String::new();
                    if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                        break;
                    }
                    if l.to_ascii_lowercase().starts_with("authorization:") {
                        seen.push(l.trim().to_string());
                    }
                }
                seen.push(first.trim().to_string());
                let headers: String = a.headers.iter().map(|h| format!("{h}\r\n")).collect();
                let resp = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\n{headers}Connection: close\r\n\r\n{}",
                    a.status,
                    a.body.len(),
                    a.body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
            seen
        });
        Stub {
            port,
            handle: Some(handle),
        }
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn requests(mut self) -> Vec<String> {
        self.handle.take().unwrap().join().unwrap_or_default()
    }
}

fn conn(base: String, paging: ApiPaging) -> ApiConnection {
    ApiConnection {
        id: "api-t".into(),
        name: "t".into(),
        base_url: base,
        path: "rows".into(),
        paging,
        page_size: Some(2),
        timeout_secs: 5,
        ..Default::default()
    }
}

fn run(c: &ApiConnection) -> FetchOutcome {
    let cancel = Arc::new(AtomicBool::new(false));
    fetch_table(c, None, &FetchOptions::default(), &cancel).expect("fetch")
}

fn page(ids: &[i64]) -> String {
    let rows: Vec<_> = ids.iter().map(|i| json!({"id": i})).collect();
    Value::Array(rows).to_string()
}

#[test]
fn one_page_when_there_is_no_pagination() {
    let s = Stub::serve(vec![(page(&[1, 2]), None)]);
    let out = run(&conn(s.base(), ApiPaging::None));
    assert_eq!(out.table.row_count(), 2);
    assert_eq!(out.pages, 1);
    assert!(!out.capped);
}

#[test]
fn page_numbers_walk_until_a_page_is_empty() {
    let s = Stub::serve(vec![
        (page(&[1, 2]), None),
        (page(&[3, 4]), None),
        (page(&[]), None),
    ]);
    let c = conn(
        s.base(),
        ApiPaging::PageNumber {
            param: "page".into(),
            start: 1,
        },
    );
    let out = run(&c);
    assert_eq!(out.table.row_count(), 4);
    assert_eq!(out.pages, 3, "the empty page is what ends it");
    let reqs = s.requests();
    assert!(reqs.iter().any(|r| r.contains("page=1")), "{reqs:?}");
    assert!(reqs.iter().any(|r| r.contains("page=3")), "{reqs:?}");
}

#[test]
fn offset_limit_stops_on_a_short_page() {
    let s = Stub::serve(vec![(page(&[1, 2]), None), (page(&[3]), None)]);
    let c = conn(
        s.base(),
        ApiPaging::OffsetLimit {
            offset_param: "offset".into(),
            limit_param: "limit".into(),
        },
    );
    let out = run(&c);
    assert_eq!(out.table.row_count(), 3);
    assert_eq!(out.pages, 2, "a short page is the last page");
    let reqs = s.requests();
    assert!(reqs.iter().any(|r| r.contains("offset=0")), "{reqs:?}");
    assert!(reqs.iter().any(|r| r.contains("offset=2")), "{reqs:?}");
}

#[test]
fn a_cursor_in_the_body_leads_to_the_next_page() {
    let first = json!({"rows": [{"id": 1}], "meta": {"next": "abc"}}).to_string();
    let second = json!({"rows": [{"id": 2}], "meta": {}}).to_string();
    let s = Stub::serve(vec![(first, None), (second, None)]);
    let mut c = conn(
        s.base(),
        ApiPaging::Cursor {
            pointer: "/meta/next".into(),
            param: "cursor".into(),
        },
    );
    c.records_pointer = "/rows".into();
    let out = run(&c);
    assert_eq!(out.table.row_count(), 2);
    assert_eq!(out.pages, 2);
    let reqs = s.requests();
    assert!(reqs.iter().any(|r| r.contains("cursor=abc")), "{reqs:?}");
}

#[test]
fn a_link_header_leads_to_the_next_page() {
    let (listener, port) = Stub::bind();
    let base = format!("http://127.0.0.1:{port}");
    let link = format!("<{base}/rows?page=2>; rel=\"next\"");
    let s = Stub::serve_on(
        listener,
        port,
        vec![(page(&[1]), Some(link)), (page(&[2]), None)],
    );
    let out = run(&conn(s.base(), ApiPaging::LinkHeader));
    assert_eq!(out.table.row_count(), 2);
    assert_eq!(out.pages, 2, "the header, then its absence, drove the loop");
    let reqs = s.requests();
    assert!(reqs.iter().any(|r| r.contains("page=2")), "{reqs:?}");
}

/// A next-link is data the server chose, so it must not be able to walk the
/// fetch loop onto a host the user never saved.
#[test]
fn a_next_link_that_leaves_the_origin_is_refused() {
    let s = Stub::serve(vec![(
        page(&[1]),
        Some("<https://evil.example.com/rows>; rel=\"next\"".to_string()),
    )]);
    let c = conn(s.base(), ApiPaging::LinkHeader);
    let cancel = Arc::new(AtomicBool::new(false));
    let err = fetch_table(&c, None, &FetchOptions::default(), &cancel)
        .err()
        .expect("refuses to leave the origin")
        .to_string();
    assert!(err.contains("evil.example.com"), "{err}");
    assert!(err.contains("not the host"), "{err}");
}

#[test]
fn the_row_cap_stops_the_loop_and_says_so() {
    let s = Stub::serve(vec![(page(&[1, 2, 3, 4, 5]), None)]);
    let c = conn(s.base(), ApiPaging::None);
    let cancel = Arc::new(AtomicBool::new(false));
    let out = fetch_table(
        &c,
        None,
        &FetchOptions {
            max_rows: Some(3),
            ..Default::default()
        },
        &cancel,
    )
    .expect("fetch");
    assert_eq!(out.table.row_count(), 3);
    assert!(out.capped, "a truncated read must not look complete");
}

#[test]
fn the_page_cap_stops_a_server_that_never_ends() {
    let s = Stub::serve(vec![(page(&[1]), None), (page(&[2]), None)]);
    let c = conn(
        s.base(),
        ApiPaging::PageNumber {
            param: "page".into(),
            start: 1,
        },
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let out = fetch_table(
        &c,
        None,
        &FetchOptions {
            max_pages: Some(2),
            ..Default::default()
        },
        &cancel,
    )
    .expect("fetch");
    assert_eq!(out.pages, 2);
    assert!(out.capped);
}

#[test]
fn a_http_error_names_the_status_and_the_message() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            // Read the request head before answering, as `Stub` does: closing
            // a socket with unread data makes macOS send a reset, and the
            // client then sees "connection reset" instead of this 401.
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut l = String::new();
                if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                    break;
                }
            }
            let body = json!({"message": "bad token"}).to_string();
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
            let _ = stream.flush();
        }
    });
    let c = conn(format!("http://127.0.0.1:{port}"), ApiPaging::None);
    let cancel = Arc::new(AtomicBool::new(false));
    // `{:#}`: the whole chain, so a failure shows the cause, not only
    // "requesting ...".
    let err = format!(
        "{:#}",
        fetch_table(&c, None, &FetchOptions::default(), &cancel)
            .err()
            .expect("a 401 is an error")
    );
    assert!(err.contains("401"), "{err}");
    assert!(
        err.contains("bad token"),
        "the server's reason survives: {err}"
    );
}

#[test]
fn bearer_auth_reaches_the_wire() {
    let s = Stub::serve(vec![(page(&[1]), None)]);
    let mut c = conn(s.base(), ApiPaging::None);
    c.auth = ApiAuth::Bearer;
    let cancel = Arc::new(AtomicBool::new(false));
    fetch_table(&c, Some("tok"), &FetchOptions::default(), &cancel).expect("fetch");
    let reqs = s.requests();
    assert!(
        reqs.iter()
            .any(|r| r.eq_ignore_ascii_case("Authorization: Bearer tok")),
        "{reqs:?}"
    );
}

#[test]
fn each_auth_mode_puts_the_secret_where_it_belongs() {
    let base = ApiConnection::default();
    let hdr = |a: ApiAuth| {
        let c = ApiConnection {
            auth: a,
            ..base.clone()
        };
        auth_parts(&c, Some("s"))
    };
    assert_eq!(hdr(ApiAuth::None), (vec![], vec![]));
    assert_eq!(
        hdr(ApiAuth::Bearer).0,
        vec![("Authorization".to_string(), "Bearer s".to_string())]
    );
    assert_eq!(
        hdr(ApiAuth::HeaderKey {
            name: "X-Key".into()
        })
        .0,
        vec![("X-Key".to_string(), "s".to_string())]
    );
    assert_eq!(
        hdr(ApiAuth::QueryKey { name: "k".into() }).1,
        vec![("k".to_string(), "s".to_string())]
    );
    // base64("u:s")
    assert_eq!(
        hdr(ApiAuth::Basic {
            username: "u".into()
        })
        .0,
        vec![("Authorization".to_string(), "Basic dTpz".to_string())]
    );
}

#[test]
fn query_parameters_are_escaped_and_appended() {
    assert_eq!(with_query("http://h/p", &[]), "http://h/p");
    assert_eq!(
        with_query("http://h/p", &[("a".into(), "b c".into())]),
        "http://h/p?a=b%20c"
    );
    assert_eq!(
        with_query("http://h/p?x=1", &[("a".into(), "&b".into())]),
        "http://h/p?x=1&a=%26b",
        "an existing query is kept and the value cannot inject a parameter"
    );
}

#[test]
fn link_header_parsing_finds_only_next() {
    let h = "<http://h/p?page=1>; rel=\"prev\", <http://h/p?page=3>; rel=\"next\"";
    assert_eq!(next_from_link(h).as_deref(), Some("http://h/p?page=3"));
    assert_eq!(next_from_link("<http://h/p>; rel=\"last\""), None);
    assert_eq!(next_from_link("nonsense"), None);
}

fn by_page_number(base: String) -> ApiConnection {
    conn(
        base,
        ApiPaging::PageNumber {
            param: "page".into(),
            start: 1,
        },
    )
}

fn fetch_error(c: &ApiConnection) -> String {
    let cancel = Arc::new(AtomicBool::new(false));
    format!(
        "{:#}",
        fetch_table(c, None, &FetchOptions::default(), &cancel)
            .err()
            .expect("an error")
    )
}

fn column_names(t: &DataTable) -> Vec<&str> {
    t.columns.iter().map(|c| c.name.as_str()).collect()
}

/// Every way a server may write the address of the next page. A comma inside
/// it, or a second header, ended the read after page one without a word.
#[test]
fn every_spelling_of_a_next_link_is_followed() {
    // Each is a list of headers for the stub at the given address.
    type Spelling = fn(&str) -> Vec<String>;
    let spellings: [Spelling; 6] = [
        |base| {
            vec![format!(
                "Link: <{base}/rows?ids=1,2,3&page=2>; rel=\"next\""
            )]
        },
        |base| {
            vec![
                format!("Link: <{base}/rows?page=9>; rel=\"last\""),
                format!("Link: <{base}/rows?page=2>; rel=\"next\""),
            ]
        },
        |base| {
            vec![format!(
                "Link: <{base}/rows?page=2>; title=\"a, b; c\"; rel=\"next\""
            )]
        },
        |base| vec![format!("Link: <{base}/rows?page=2>; rel=\"last next\"")],
        |_| vec!["Link: </rows?page=2>; rel=\"next\"".to_string()],
        |_| vec!["Link: <?page=2>; rel=next".to_string()],
    ];
    for spelling in spellings {
        let (listener, port) = Stub::bind();
        let headers = spelling(&format!("http://127.0.0.1:{port}"));
        let what = headers.join(" | ");
        let first = Answer {
            headers,
            ..Answer::ok(page(&[1]))
        };
        let s = Stub::answer_on(listener, port, vec![first, Answer::ok(page(&[2]))]);
        let out = run(&conn(s.base(), ApiPaging::LinkHeader));
        assert_eq!(out.table.row_count(), 2, "{what}");
        let asked = s.requests();
        assert!(asked.iter().any(|r| r.contains("page=2")), "{what}");
    }
}

/// `//host/path` has no scheme and still names another host.
#[test]
fn a_next_link_without_a_scheme_cannot_leave_the_origin_either() {
    let s = Stub::serve(vec![(
        page(&[1]),
        Some("<//evil.example.com/rows>; rel=\"next\"".to_string()),
    )]);
    let err = fetch_error(&conn(s.base(), ApiPaging::LinkHeader));
    assert!(err.contains("evil.example.com"), "{err}");
    assert!(err.contains("not the host"), "{err}");
}

/// Many servers answer 404 for the page after the last one. The rows already
/// read were thrown away with it.
#[test]
fn a_404_after_the_last_page_ends_the_read() {
    let s = Stub::answer(vec![
        Answer::ok(page(&[1, 2])),
        Answer::ok(page(&[3, 4])),
        Answer::status(404, &[]),
    ]);
    let out = run(&by_page_number(s.base()));
    assert_eq!(out.table.row_count(), 4);
    assert!(!out.capped, "everything was read");

    let s = Stub::answer(vec![Answer::ok(page(&[1, 2])), Answer::status(404, &[])]);
    let c = conn(
        s.base(),
        ApiPaging::OffsetLimit {
            offset_param: "offset".into(),
            limit_param: "limit".into(),
        },
    );
    assert_eq!(run(&c).table.row_count(), 2);
}

/// Only a page Octa made up may be missing. A wrong address, or a page the
/// server itself named, is an error.
#[test]
fn a_404_anywhere_else_stays_an_error() {
    let s = Stub::answer(vec![Answer::status(404, &[])]);
    assert!(fetch_error(&by_page_number(s.base())).contains("404"));

    let s = Stub::answer(vec![
        Answer {
            headers: vec!["Link: </rows?page=2>; rel=\"next\"".into()],
            ..Answer::ok(page(&[1]))
        },
        Answer::status(404, &[]),
    ]);
    assert!(fetch_error(&conn(s.base(), ApiPaging::LinkHeader)).contains("404"));

    let s = Stub::answer(vec![Answer::ok(page(&[1])), Answer::status(500, &[])]);
    assert!(fetch_error(&by_page_number(s.base())).contains("500"));
}

/// With no records path Octa finds the rows itself, on every page, and an
/// empty one ends the read. They came back as one row of `results[0].id`, and
/// the read went on for thousands of pages.
#[test]
fn rows_in_a_wrapper_are_found_without_a_path() {
    let wrap: [fn(usize, Value) -> String; 2] = [
        |n, rows| json!({"meta": {"page": n}, "results": rows}).to_string(),
        |n, rows| json!({"meta": {"page": n}, "data": {"items": rows}}).to_string(),
    ];
    for wrapped in wrap {
        let s = Stub::answer(vec![
            Answer::ok(wrapped(1, json!([{"id": 1}, {"id": 2}]))),
            Answer::ok(wrapped(2, json!([{"id": 3}]))),
            Answer::ok(wrapped(3, json!([]))),
        ]);
        let out = run(&by_page_number(s.base()));
        assert_eq!(out.table.row_count(), 3);
        assert_eq!(column_names(&out.table), ["id"]);
        assert_eq!(out.pages, 3, "the empty page ends it");
    }
}

/// A search without a hit: no rows, and no endless search for them.
#[test]
fn a_wrapper_without_any_row_is_an_empty_table() {
    let body = json!({"meta": {"page": 1}, "results": []}).to_string();
    let s = Stub::answer(vec![Answer::ok(body)]);
    let out = run(&by_page_number(s.base()));
    assert_eq!(out.table.row_count(), 0);
    assert_eq!(out.pages, 1);
}

/// One record is one row, empty list in it or not.
#[test]
fn a_single_record_stays_one_row() {
    let body = json!({"id": 7, "tags": []}).to_string();
    let s = Stub::answer(vec![Answer::ok(body)]);
    let out = run(&conn(s.base(), ApiPaging::None));
    assert_eq!(out.table.row_count(), 1);
    assert_eq!(out.table.columns[0].name, "id");
}

#[test]
fn a_server_that_asks_to_slow_down_is_asked_again() {
    let s = Stub::answer(vec![
        Answer::ok(page(&[1, 2])),
        Answer::status(429, &["Retry-After: 0"]),
        Answer::status(503, &["Retry-After: 0"]),
        Answer::ok(page(&[3])),
        Answer::ok(page(&[])),
    ]);
    let out = run(&by_page_number(s.base()));
    assert_eq!(out.table.row_count(), 3);
    assert_eq!(out.pages, 3, "a refused request is not a page");
}

#[test]
fn a_server_that_never_gives_in_ends_with_its_answer() {
    let s = Stub::answer(
        (0..20)
            .map(|_| Answer::status(429, &["Retry-After: 0"]))
            .collect(),
    );
    let err = fetch_error(&conn(s.base(), ApiPaging::None));
    assert!(err.contains("429"), "{err}");

    // A wait nobody sits out is named instead of slept through.
    let s = Stub::answer(vec![Answer::status(429, &["Retry-After: 86400"])]);
    let err = fetch_error(&conn(s.base(), ApiPaging::None));
    assert!(err.contains("429") && err.contains("86400"), "{err}");
}

#[test]
fn stop_ends_the_wait_for_a_slow_server() {
    let s = Stub::answer(vec![
        Answer::ok(page(&[1, 2])),
        Answer::status(429, &["Retry-After: 50"]),
    ]);
    let c = by_page_number(s.base());
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::Relaxed);
    });
    let begun = std::time::Instant::now();
    let out = fetch_table(&c, None, &FetchOptions::default(), &cancel).expect("what it had");
    assert!(begun.elapsed() < Duration::from_secs(10));
    assert_eq!(out.table.row_count(), 2);
    assert!(out.capped, "a stopped read must not look complete");
}

/// The last page can be the last one allowed: then nothing is missing.
#[test]
fn a_read_that_ends_on_the_page_limit_is_complete() {
    let s = Stub::serve(vec![(page(&[1]), None)]);
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = FetchOptions {
        max_pages: Some(1),
        ..Default::default()
    };
    let c = conn(s.base(), ApiPaging::LinkHeader);
    let out = fetch_table(&c, None, &opts, &cancel).expect("fetch");
    assert!(!out.capped, "there was no next page");
}

#[test]
fn retry_after_is_seconds_or_a_time() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-24T10:00:00Z")
        .unwrap()
        .to_utc();
    let secs = |h: &str| retry_after(h, now).map(|d| d.as_secs());
    assert_eq!(secs(" 7 "), Some(7));
    assert_eq!(secs("Thu, 24 Dec 2026 10:00:30 GMT"), Some(30));
    assert_eq!(secs("Thu, 24 Dec 2026 09:00:00 GMT"), Some(0), "long past");
    assert_eq!(secs("soon"), None);
}

/// A server may hand out fewer rows than it was asked for. That is its limit,
/// not the end: Octa stopped after the first page and called it everything.
#[test]
fn a_server_with_a_smaller_page_is_read_to_the_end() {
    let stub = Stub::serve(vec![
        (page(&[1, 2]), None),
        (page(&[3, 4]), None),
        (page(&[5]), None),
    ]);
    let mut c = conn(
        stub.base(),
        ApiPaging::OffsetLimit {
            offset_param: "offset".into(),
            limit_param: "limit".into(),
        },
    );
    c.page_size = Some(500);
    let out = run(&c);
    assert_eq!((out.table.row_count(), out.capped), (5, false));
    let asked = stub.requests();
    for (request, offset) in asked.iter().zip(["offset=0&", "offset=2&", "offset=4&"]) {
        assert!(request.contains(offset), "{request}");
    }
}

/// A server that does not know the page parameter answers with the same page
/// every time. Octa read it 10,000 times.
#[test]
fn the_same_page_again_ends_the_read() {
    let stub = Stub::serve(vec![(page(&[1, 2]), None); 2]);
    let out = run(&by_page_number(stub.base()));
    assert_eq!((out.table.row_count(), out.capped), (2, false));
    assert_eq!(stub.requests().len(), 2);

    // Equal rows inside different pages stay.
    let stub = Stub::serve(vec![
        (page(&[7, 1]), None),
        (page(&[7, 2]), None),
        (page(&[]), None),
    ]);
    assert_eq!(run(&by_page_number(stub.base())).table.row_count(), 4);
}
