//! Browsing Azure with an `az login` asks `az` for a token once, not on every
//! click: it takes a second or more each time, and flashed a console window
//! on Windows.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;

use octa::cloud::{CloudConnection, build_provider, resolve_ambient_creds};

const INSIDE: &str = "OCTA_TEST_FAKE_AZ_LOG";

/// A blob service with one empty container, for any number of requests.
/// Returns its address; a request without the fake token is refused.
fn blob_service() -> String {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let mut signed = false;
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let line = line.unwrap().to_lowercase();
                signed |= line == "authorization: bearer fake-token";
                if line.is_empty() {
                    break;
                }
            }
            let (status, body) = if signed {
                (
                    "200 OK",
                    "<EnumerationResults><Blobs></Blobs><NextMarker/></EnumerationResults>",
                )
            } else {
                ("403 Forbidden", "")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/xml\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

/// The test runs itself again with the fake `az` on its PATH: changing PATH
/// in this process would reach every test running beside it.
#[test]
fn az_is_asked_for_a_token_once_not_per_click() {
    if std::env::var_os(INSIDE).is_some() {
        for _ in 0..3 {
            let mut conn = CloudConnection::ephemeral_azure("acct", "box");
            conn.allow_http = true;
            let creds = resolve_ambient_creds(&conn);
            let listed = build_provider(&conn, &creds).unwrap().list("");
            assert!(listed.unwrap().is_empty());
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (az, log) = (dir.path().join("az"), dir.path().join("log"));
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{}'\necho '{{\"accessToken\":\"fake-token\",\
         \"expiresOn\":\"2099-01-01 00:00:00.000000\",\"expires_on\":4070908800,\
         \"tokenType\":\"Bearer\",\"subscription\":\"s\",\"tenant\":\"t\"}}'\n",
        log.display()
    );
    std::fs::write(&az, script).unwrap();
    std::fs::set_permissions(&az, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(dir.path().to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut inside = std::process::Command::new(std::env::current_exe().unwrap());
    for (name, _) in std::env::vars().filter(|(n, _)| n.starts_with("AZURE_")) {
        inside.env_remove(name);
    }
    let out = inside
        .args(["az_is_asked_for_a_token_once_not_per_click", "--exact"])
        .env("PATH", path)
        .env("AZURE_STORAGE_ENDPOINT", blob_service())
        .env(INSIDE, "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(calls.lines().count(), 1, "az ran for each click:\n{calls}");
}
