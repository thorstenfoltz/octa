//! Classify with Jev on the user's own server (Kev, Laya, Von), through the
//! real binary: what such a server is sent, and what it is never sent.
//!
//! The TypeSafe switch stays OFF in every test here, so a mistake ends in a
//! refusal and not in a request to TypeSafe.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};

/// Answers every request with a yes, until the test ends. Hands over what each
/// request carried: its first line, its Authorization header, its body.
fn server() -> (String, std::sync::mpsc::Receiver<[String; 3]>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let (mut auth, mut len) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("authorization:") {
                    auth = line.trim().to_string();
                }
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            let _ = reader.read_exact(&mut body);
            let _ = tx.send([
                first.trim().to_string(),
                auth,
                String::from_utf8_lossy(&body).into_owned(),
            ]);
            let answer = r#"{"answers":{"q":{"noul":0.9}},"usage":{"input_tokens":3}}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (base, rx)
}

/// `--classify` over one row, with a stored TypeSafe key lying around.
fn classify(jev_toml: &str, env: &[(&str, &str)]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "city\nTokyo\n").unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir(&config).unwrap();
    std::fs::write(
        config.join("settings.toml"),
        format!("[jev]\n{jev_toml}\n[chat_api_keys]\njev = \"sk-typesafe-stored\"\n"),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_octa"))
        .args([
            "--classify",
            "In Asia?",
            "--classify-columns",
            "city",
            "a.csv",
        ])
        .current_dir(dir.path())
        .env("OCTA_CONFIG_DIR", &config)
        .env("OCTA_NO_KEYRING", "1")
        .env("TYPESAFE_API_KEY", "sk-typesafe-env")
        .env_remove("OCTA_JEV_ENABLED")
        .env_remove("OCTA_JEV_MODEL")
        .env_remove("OCTA_JEV_SERVER")
        .env_remove("OCTA_JEV_SERVER_KEY")
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

/// The model a request asks for.
fn model(body: &str) -> String {
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    body["model"].as_str().unwrap_or_default().to_string()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn an_own_server_answers_with_typesafe_off_and_never_sees_its_key() {
    let (base, seen) = server();
    let out = classify(&format!("server = \"{base}\"\nserver_model = \"kev\""), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let table = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(table.contains("true"), "{table}");
    assert!(
        stderr(&out).contains(base.strip_prefix("http://").unwrap()),
        "the report names the server: {}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("TypeSafe"), "{}", stderr(&out));

    let [line, auth, body] = seen.try_recv().expect("the server was asked");
    assert_eq!(line, "POST /v1/systemone HTTP/1.1");
    assert_eq!(auth, "", "no key of its own, so no header at all");
    assert_eq!(model(&body), "kev");
}

#[test]
fn an_own_server_is_sent_its_own_key() {
    let (base, seen) = server();
    let out = classify(
        "",
        &[
            ("OCTA_JEV_SERVER", &base),
            ("OCTA_JEV_SERVER_KEY", "sk-own"),
            ("OCTA_JEV_MODEL", "laya"),
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let [_, auth, body] = seen.try_recv().expect("the server was asked");
    assert_eq!(auth.to_ascii_lowercase(), "authorization: bearer sk-own");
    assert_eq!(model(&body), "laya");
}

/// "On this computer" has to stay true behind a company proxy.
#[test]
fn a_server_on_this_computer_is_not_asked_through_a_proxy() {
    let (base, seen) = server();
    let (proxy, through_proxy) = server();
    let out = classify(
        &format!("server = \"{base}\"\nserver_model = \"kev\""),
        &[
            ("HTTP_PROXY", &proxy),
            ("http_proxy", &proxy),
            ("ALL_PROXY", &proxy),
            ("NO_PROXY", ""),
            ("no_proxy", ""),
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        through_proxy.try_recv().is_err(),
        "the proxy saw the request"
    );
    assert!(seen.try_recv().is_ok());
}

#[test]
fn what_an_own_server_still_needs_is_said() {
    let no_model = classify("server = \"http://127.0.0.1:1\"", &[]);
    assert!(!no_model.status.success());
    assert!(
        stderr(&no_model).contains("OCTA_JEV_MODEL"),
        "{}",
        stderr(&no_model)
    );

    let bad = classify("server = \"localhost:8000\"\nserver_model = \"kev\"", &[]);
    assert!(!bad.status.success());
    assert!(stderr(&bad).contains("localhost:8000"), "{}", stderr(&bad));
    assert!(stderr(&bad).contains("http://"), "{}", stderr(&bad));
}
