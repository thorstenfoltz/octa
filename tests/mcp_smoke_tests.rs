//! End-to-end tests for `octa --mcp`. These spawn the real binary and
//! speak newline-delimited JSON-RPC 2.0 to it over stdio, exactly as an
//! MCP client does.
//!
//! Everything else that touches `src/mcp/` tests it in-process: the
//! sandbox helpers, the JSON cell coercion, and `tool_router` route
//! removal. None of that exercises the wire. This file is what catches a
//! broken handshake, a tool schema `schemars` can emit but a client will
//! reject, and an rmcp upgrade changing the transport out from under us.
//!
//! Kept to a smoke test on purpose: per-tool behaviour belongs with the
//! `src/data/` engines the tools wrap. What is asserted here is that the
//! server starts, advertises a well-formed tool surface, and can execute
//! a call end to end.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// Generous: CI runners are slow and the first call reads a file from
/// disk. Any real hang still fails instead of blocking the suite.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A running `octa --mcp` child plus the plumbing to talk to it. stdout
/// and stderr are each drained by a thread so the child can never block
/// on a full pipe buffer.
struct Server {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stderr: Arc<Mutex<String>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// `OCTA_CONFIG_DIR` points into the temp dir so the server starts
    /// from stock defaults and never reads the developer's real
    /// `settings.toml` (which would change the row caps and inject saved
    /// database connections).
    fn start(config_dir: &std::path::Path, extra_args: &[&str]) -> Self {
        Self::start_with_env(config_dir, extra_args, &[])
    }

    fn start_with_env(
        config_dir: &std::path::Path,
        extra_args: &[&str],
        env: &[(&str, &str)],
    ) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_octa"))
            .arg("--mcp")
            .args(extra_args)
            .env("OCTA_CONFIG_DIR", config_dir)
            // Never let a test run send data to TypeSafe because the
            // developer's shell switched Classify with Jev on.
            .env_remove("OCTA_JEV_ENABLED")
            .env_remove("OCTA_JEV_SERVER")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to spawn `octa --mcp`");

        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let child_stderr = child.stderr.take().unwrap();

        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });

        // Drained into a buffer rather than discarded: when the server
        // dies during a handshake, its stderr is the only explanation.
        let stderr = Arc::new(Mutex::new(String::new()));
        let sink = Arc::clone(&stderr);
        std::thread::spawn(move || {
            for line in BufReader::new(child_stderr).lines().map_while(Result::ok) {
                let mut buf = sink.lock().unwrap();
                buf.push_str(&line);
                buf.push('\n');
            }
        });

        Self {
            child,
            stdin,
            lines,
            stderr,
        }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").expect("write to MCP stdin");
        self.stdin.flush().unwrap();
    }

    /// Send a request and return the whole JSON-RPC response, skipping
    /// any notification or unrelated response that arrives first. Panics
    /// (with the server's stderr attached) on timeout or a dead server.
    fn request(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));
        loop {
            let line = match self.lines.recv_timeout(TIMEOUT) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => {
                    panic!("`{method}` timed out\nserver stderr:\n{}", self.stderr())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!(
                        "server exited during `{method}`\nstderr:\n{}",
                        self.stderr()
                    )
                }
            };
            // stdout is the JSON-RPC channel; anything else on it is a bug.
            let msg: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("non-JSON line on stdout: {e}\nline: {line}"));
            if msg.get("id").and_then(Value::as_i64) == Some(id) {
                return msg;
            }
        }
    }

    /// Like [`Self::request`], but asserts the call succeeded and hands
    /// back just the `result`.
    fn ok_request(&mut self, id: i64, method: &str, params: Value) -> Value {
        let msg = self.request(id, method, params);
        assert!(
            msg.get("error").is_none(),
            "`{method}` returned a JSON-RPC error: {}",
            msg["error"]
        );
        msg["result"].clone()
    }

    fn notify(&mut self, method: &str) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method }));
    }

    /// Full client handshake: initialize, then the initialized
    /// notification. Returns the initialize result.
    fn handshake(&mut self) -> Value {
        let result = self.ok_request(
            1,
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "octa-smoke-test", "version": "1" },
            }),
        );
        self.notify("notifications/initialized");
        result
    }

    fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }
}

/// Unwrap a successful `tools/call` result: the payload is JSON encoded
/// as the text of the first content block.
fn call_payload(result: &Value) -> Value {
    assert_ne!(
        result["isError"],
        json!(true),
        "tool call reported an error: {result}"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text content in tool result: {result}"));
    serde_json::from_str(text)
        .unwrap_or_else(|e| panic!("tool result text is not JSON: {e}\ntext: {text}"))
}

/// A call that must not succeed. MCP allows either shape: a tool that
/// runs and fails reports `isError`, while a tool the router does not
/// know is a JSON-RPC error. Both are acceptable refusals.
fn assert_call_failed(msg: &Value, what: &str) {
    let rpc_error = msg.get("error").is_some();
    let tool_error = msg["result"]["isError"] == json!(true);
    assert!(
        rpc_error || tool_error,
        "{what} should have been refused, got: {msg}"
    );
}

fn fixture_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("a.csv"),
        "id,city,amount\n1,Tokyo,10\n2,Helsinki,20\n3,Tokyo,30\n",
    )
    .unwrap();
    // A second table that joins `a.csv` on id under a different column name,
    // for the join-key finder.
    std::fs::write(
        dir.path().join("cities.csv"),
        "city_id,country\n1,JP\n2,FI\n3,JP\n9,DE\n",
    )
    .unwrap();
    // Two months and three rows, for the time-series tools.
    std::fs::write(
        dir.path().join("ts.csv"),
        "day,amount\n2024-01-05,10\n2024-01-20,5\n2024-02-02,7\n",
    )
    .unwrap();
    // A key that differs from `a.csv`'s only by a trailing space, so a join
    // matches nothing and the cause is exactly one normalisation away.
    std::fs::write(
        dir.path().join("padded.csv"),
        "id,label\n1 ,one\n2 ,two\n3 ,three\n",
    )
    .unwrap();
    dir
}

#[test]
fn handshake_advertises_a_wellformed_tool_surface() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &[]);

    let init = server.handshake();
    assert_eq!(init["protocolVersion"], json!("2024-11-05"));
    assert!(
        init["capabilities"]["tools"].is_object(),
        "server must advertise tool support: {init}"
    );
    // Identify as octa, not as the transport library (rmcp's
    // `Implementation::from_build_env` expands inside rmcp).
    assert_eq!(init["serverInfo"]["name"], json!("octa"));
    assert!(
        init["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("Octa MCP server"),
        "instructions missing: {init}"
    );

    let listed = server.ok_request(2, "tools/list", json!({}));
    let tools = listed["tools"].as_array().expect("tools array");
    assert!(
        tools.len() >= 30,
        "expected the full tool surface, got {}",
        tools.len()
    );

    // Every advertised tool must be usable by a client: a non-empty
    // description to pick it by, and an object input schema to fill in.
    // A `schemars` change that emits something else fails here rather
    // than at an agent's first call.
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        assert!(
            !tool["description"].as_str().unwrap_or_default().is_empty(),
            "`{name}` has no description"
        );
        assert_eq!(
            tool["inputSchema"]["type"],
            json!("object"),
            "`{name}` input schema is not an object: {}",
            tool["inputSchema"]
        );
        // `properties` is absent for the parameterless tools (e.g.
        // `list_db_connections`), which is valid; when present it has to
        // be an object.
        let props = &tool["inputSchema"]["properties"];
        assert!(
            props.is_null() || props.is_object(),
            "`{name}` input schema has a non-object `properties`: {}",
            tool["inputSchema"]
        );
    }

    // Every advertised tool has to be documented somewhere under `docs/`,
    // and every page under `docs/mcp/tools/` has to be reachable from the
    // mkdocs nav. Both halves shipped broken on one branch: two tool pages
    // were written and never added to the nav, so they existed in the repo
    // and not on the site, and two tools shipped with no page at all.
    let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let mut prose = String::new();
    for entry in walk_docs(&docs) {
        prose.push_str(&std::fs::read_to_string(&entry).unwrap_or_default());
    }
    let nav = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("mkdocs.yml"),
    )
    .expect("mkdocs.yml");
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        assert!(
            prose.contains(name),
            "`{name}` is advertised but never mentioned anywhere under docs/"
        );
        // Being named in the tools index is not documentation. Five live-database
        // tools were listed there and had no page of their own for a whole
        // release, which the "mentioned anywhere" check above could not see.
        assert!(
            docs.join(format!("mcp/tools/{name}.md")).is_file(),
            "`{name}` has no page at docs/mcp/tools/{name}.md"
        );
    }
    for entry in std::fs::read_dir(docs.join("mcp/tools")).expect("docs/mcp/tools") {
        let path = entry.expect("dir entry").path();
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !file.ends_with(".md") {
            continue;
        }
        assert!(
            nav.contains(&format!("mcp/tools/{file}")),
            "docs/mcp/tools/{file} is not in the mkdocs nav, so it never reaches the site"
        );
    }

    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "read_table",
        "schema",
        "run_sql",
        "list_tables",
        "count_rows",
        "describe_file",
        "write_table",
        "convert",
        "sync_sql",
        "write_workbook",
        "db_relationships",
        "database_overview",
        "compare_folders",
    ] {
        assert!(
            names.contains(&expected),
            "`{expected}` missing from {names:?}"
        );
    }
}

#[test]
fn tool_calls_read_the_file_and_run_sql() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let schema = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "schema", "arguments": { "path": csv } }),
    ));
    let cols: Vec<&str> = schema["columns"]
        .as_array()
        .expect("columns array")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(cols, ["id", "city", "amount"]);

    let sql = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({
            "name": "run_sql",
            "arguments": {
                "path": csv,
                "query": "SELECT city, sum(amount) AS total FROM data GROUP BY city ORDER BY city",
            },
        }),
    ));
    assert_eq!(sql["kind"], json!("select"), "unexpected shape: {sql}");
    let rows = sql["result"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows array in: {sql}"));
    assert_eq!(rows.len(), 2, "unexpected rows: {sql}");
    // ORDER BY city, so Helsinki precedes Tokyo. A sum is a number.
    assert_eq!(rows[0][0].as_str(), Some("Helsinki"));
    assert_eq!(rows[0][1], json!(20));
    // Tokyo appears twice in the fixture: 10 + 30.
    assert_eq!(rows[1][0].as_str(), Some("Tokyo"));
    assert_eq!(rows[1][1], json!(40));

    // Distribution comparison over the wire. The fixture is tiny, so the
    // engine's own floor answers rather than a verdict - which is the
    // response shape a client has to handle, and the one worth pinning.
    let dist = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({
            "name": "compare_distributions",
            "arguments": { "path": csv, "column": "amount", "column_b": "amount" },
        }),
    ));
    assert_eq!(
        dist["skipped"],
        json!("na_too_few_values"),
        "unexpected shape: {dist}"
    );

    // Referential integrity over the wire, as a self-reference: every id
    // matches itself, so `clean` is true and the orphan list is empty.
    let refs = call_payload(&server.ok_request(
        5,
        "tools/call",
        json!({
            "name": "check_references",
            "arguments": { "path": csv, "parent_column": "id", "child_column": "id" },
        }),
    ));
    assert_eq!(refs["clean"], json!(true), "unexpected shape: {refs}");
    assert_eq!(refs["orphan_rows"], json!(0));

    // The two time-series tools: same builders as the GUI dialog and the
    // CLI flags, reached over the wire.
    let ts = dir.path().join("ts.csv").to_string_lossy().into_owned();
    let payload = call_payload(&server.ok_request(
        50,
        "tools/call",
        json!({
            "name": "resample_timeseries",
            "arguments": {
                "path": ts,
                "time_col": "day",
                "value_cols": ["amount"],
                "interval": "month",
                "agg": "sum"
            }
        }),
    ));
    assert_eq!(
        payload["row_count"],
        json!(2),
        "two months in the fixture: {payload}"
    );

    let payload = call_payload(&server.ok_request(
        51,
        "tools/call",
        json!({
            "name": "rolling_window",
            "arguments": {
                "path": ts,
                "order_col": "day",
                "value_col": "amount",
                "window": 2,
                "agg": "mean"
            }
        }),
    ));
    assert!(
        payload["schema"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == json!("amount_rolling_2")),
        "rolling column missing: {payload}"
    );

    let out = dir.path().join("calc_out.csv");
    let payload = call_payload(&server.ok_request(
        52,
        "tools/call",
        json!({
            "name": "calculate_column",
            "arguments": {
                "path": ts,
                "kind": "running_total",
                "value": "amount",
                "order": "day",
                "output_path": out
            }
        }),
    ));
    assert_eq!(
        payload["new_column"],
        json!("amount_running_total"),
        "{payload}"
    );
    assert!(out.exists());

    // batch_convert is a write tool: it produces files on disk.
    let out_dir = dir.path().join("batch_out");
    let payload = call_payload(&server.ok_request(
        60,
        "tools/call",
        json!({
            "name": "batch_convert",
            "arguments": {
                "inputs": [dir.path().join("a.csv").to_string_lossy()],
                "out_dir": out_dir.to_string_lossy(),
                "to": "json"
            }
        }),
    ));
    assert_eq!(payload["converted"], json!(1), "{payload}");
    assert!(out_dir.join("a.json").exists(), "output file missing");

    // A failing call must come back as a tool error, not kill the server
    // or return a malformed frame. Absolute path: the server inherits the
    // test binary's working directory, not the fixture dir.
    let absent = dir.path().join("no-such-file.csv");
    let missing = server.request(
        4,
        "tools/call",
        json!({ "name": "schema", "arguments": { "path": absent } }),
    );
    assert_call_failed(&missing, "reading a missing file");

    // ...and the server is still usable afterwards.
    let count = call_payload(&server.ok_request(
        5,
        "tools/call",
        json!({ "name": "count_rows", "arguments": { "path": csv } }),
    ));
    assert_eq!(count["row_count"], json!(3));
}

#[test]
fn read_only_server_hides_the_write_tools() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &["--mcp-read-only"]);
    server.handshake();

    let listed = server.ok_request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();

    for write_tool in [
        "write_table",
        "edit_table",
        "convert",
        "transform_columns",
        "anonymize",
        "pseudonymize",
        "restore_values",
        "hash_columns",
        "calculate_column",
        "classify_rows",
        "partition_table",
        "write_db_table",
        "copy_db_table",
        "export_db_tables",
        "write_workbook",
        "batch_convert",
        "copy_object",
        "move_object",
        "delete_object",
        "create_report",
        "sepa_transfer",
    ] {
        assert!(
            !names.contains(&write_tool),
            "`{write_tool}` must not be advertised under --mcp-read-only"
        );
    }
    for read_tool in [
        "read_table",
        "schema",
        "run_sql",
        "pivot",
        "grep_files",
        "search_sources",
        "personal_data_map",
        "resample_timeseries",
        "rolling_window",
        "data_drift",
        "check_rules",
        // Reads a table and returns SQL text; writes nothing, so a read-only
        // server keeps it.
        "sync_sql",
    ] {
        assert!(
            names.contains(&read_tool),
            "`{read_tool}` should still be available under --mcp-read-only"
        );
    }

    // Dropped from the router means the call itself is refused, not just
    // hidden from the listing.
    let refused = server.request(
        3,
        "tools/call",
        json!({
            "name": "write_table",
            "arguments": {
                "path": dir.path().join("out.csv").to_string_lossy(),
                "columns": [{ "name": "x" }],
                "rows": [["1"]],
            },
        }),
    );
    assert_call_failed(&refused, "calling a tool removed by --mcp-read-only");
    // The file must not exist either: refusal has to happen before any
    // write, not after one.
    assert!(
        !dir.path().join("out.csv").exists(),
        "a refused write_table still created the file"
    );
}

/// `describe_file` with `deep` carries the file's physical layout, so an
/// agent asked "why is this file slow" has something to answer with.
/// Codes out, real values back, over the wire. The password is named by its
/// variable and appears in no answer.
#[test]
fn pseudonymize_and_restore_values_over_the_wire() {
    let dir = fixture_dir();
    let mut server = Server::start_with_env(
        &dir.path().join("config"),
        &[],
        &[("OCTA_TEST_PW", "s3cret")],
    );
    server.handshake();
    let coded = dir.path().join("coded.csv");
    let back = dir.path().join("back.csv");
    let key = dir.path().join("key.zip");
    let result = server.ok_request(
        2,
        "tools/call",
        json!({"name": "pseudonymize", "arguments": {
            "path": dir.path().join("a.csv"), "columns": ["city"], "key_file": key,
            "password_env": "OCTA_TEST_PW", "output_path": coded}}),
    );
    let payload = call_payload(&result);
    assert_eq!(payload["new_codes"], 2, "{payload}");
    assert!(!payload.to_string().contains("s3cret"));
    let text = std::fs::read_to_string(&coded).unwrap();
    assert!(
        text.contains("TDZAFJ-") && !text.contains("Tokyo"),
        "{text}"
    );

    let result = server.ok_request(
        3,
        "tools/call",
        json!({"name": "restore_values", "arguments": {
            "path": coded, "columns": ["city"], "key_file": key,
            "password_env": "OCTA_TEST_PW", "output_path": back}}),
    );
    let payload = call_payload(&result);
    assert_eq!(payload["cells_restored"], 3, "{payload}");
    assert!(!payload.to_string().contains("Tokyo"), "{payload}");
    assert_eq!(
        std::fs::read_to_string(&back).unwrap(),
        std::fs::read_to_string(dir.path().join("a.csv")).unwrap()
    );
}

#[test]
fn describe_file_deep_returns_internals() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let parquet = dir.path().join("a.parquet").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "convert", "arguments": { "input": csv, "output": parquet } }),
    ));

    let deep = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "describe_file", "arguments": { "path": parquet, "deep": true } }),
    ));
    let internals = &deep["internals"];
    assert!(
        internals.is_object(),
        "deep describe_file must carry internals: {deep}"
    );
    assert!(
        internals["facts"]["row_groups"].is_string(),
        "facts missing row_groups: {internals}"
    );
    assert!(internals["hints"].is_array(), "hints missing: {internals}");

    // Without `deep` the response is unchanged.
    let plain = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({ "name": "describe_file", "arguments": { "path": parquet } }),
    ));
    assert!(plain["internals"].is_null(), "{plain}");
}

/// `convert` writes the character set `encoding` names.
#[test]
fn convert_takes_an_encoding() {
    let dir = fixture_dir();
    let src = dir.path().join("de.csv");
    std::fs::write(&src, "name\nM\u{fc}ller\n").unwrap();
    let out = dir.path().join("w.csv");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": src, "output": out, "encoding": "windows-1252"
        } }),
    ));
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.contains(&0xFC) && !bytes.contains(&0xC3), "{bytes:?}");

    // A letter the set cannot store is refused, or replaced on request.
    let hu = dir.path().join("hu.csv");
    std::fs::write(&hu, "name\n\u{150}rs\n").unwrap();
    let x = dir.path().join("x.csv");
    let refused = server.request(
        3,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": hu, "output": x, "encoding": "windows-1252"
        } }),
    );
    assert_call_failed(&refused, "a letter windows-1252 cannot store");
    assert!(!x.exists());
    call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": hu, "output": x, "encoding": "windows-1252",
            "replace_unstorable": true
        } }),
    ));
    let text = std::fs::read(&x).unwrap();
    assert!(text.windows(3).any(|w| w == b"Ors"), "{text:?}");

    // JSON has no character set to pick: the parameter is refused, not dropped.
    let json_out = dir.path().join("w.json");
    let refused = server.request(
        5,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": src, "output": json_out, "encoding": "windows-1252"
        } }),
    );
    assert_call_failed(&refused, "an encoding for a JSON output");
    assert!(!json_out.exists());
}

/// `convert` to `.fwf` takes the widths, header and gap switches.
#[test]
fn convert_takes_fixed_width_widths() {
    let dir = fixture_dir();
    let src = dir.path().join("t.csv");
    std::fs::write(&src, "name,n\nxy,1\n").unwrap();
    let out = dir.path().join("t.fwf");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": src, "output": out,
            "fwf_widths": [4, 3], "fwf_header": false, "fwf_gap": false
        } }),
    ));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "xy    1\n");
}

/// `drop_duplicates` and `fuzzy_duplicates` merge groups by named rules.
#[test]
fn drop_duplicates_and_fuzzy_duplicates_can_merge() {
    let dir = fixture_dir();
    let src = dir.path().join("m.csv");
    std::fs::write(
        &src,
        "name,amount\nAnn Lee,1\nAnn Lee,2\nBob,5\nAnn  Lee,4\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let exact = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "drop_duplicates", "arguments": {
            "path": src, "on": ["name"], "merge": true, "merge_rules": { "amount": "sum" }
        } }),
    ));
    assert_eq!(exact["row_count"], 3, "{exact}");
    assert_eq!(exact["rows"][0][1], 3, "{exact}");
    let near = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "fuzzy_duplicates", "arguments": {
            "path": src, "key_columns": ["name"], "merge": true, "merge_rules": { "amount": "sum" }
        } }),
    ));
    assert_eq!(near["merged"]["row_count"], 2, "{near}");
    assert_eq!(near["merged"]["rows"][0][1], 7, "{near}");
}

/// `drop_duplicates` reads the `newest` rule's date from `newest_by`.
#[test]
fn drop_duplicates_merge_takes_the_newest_value() {
    let dir = fixture_dir();
    let src = dir.path().join("n.csv");
    std::fs::write(
        &src,
        "city,seen,phone\nTokyo,2024-01-01,111\nTokyo,2025-06-01,222\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "drop_duplicates", "arguments": {
            "path": src, "on": ["city"], "merge": true,
            "merge_rules": { "phone": "newest" }, "newest_by": "seen"
        } }),
    ));
    assert_eq!(payload["row_count"], 1, "{payload}");
    assert_eq!(payload["rows"][0][2], 222, "{payload}");
}

/// `diff_tables` with a tolerance counts near numbers as the same.
#[test]
fn diff_tables_tolerance_counts_near_numbers_as_the_same() {
    let dir = fixture_dir();
    let l = dir.path().join("l.csv");
    let r = dir.path().join("r.csv");
    std::fs::write(&l, "id,amount\n1,10.5\n2,20.5\n").unwrap();
    std::fs::write(&r, "id,amount\n1,10.504\n2,20.5\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "diff_tables", "arguments": {
            "path_a": l, "path_b": r, "mode": "join", "on": ["id"], "tolerance": 0.01
        } }),
    ));
    assert_eq!(payload["changed_count"], 0, "{payload}");
    assert_eq!(payload["within_tolerance_count"], 1, "{payload}");

    let refused = server.request(
        3,
        "tools/call",
        json!({ "name": "diff_tables", "arguments": {
            "path_a": l, "path_b": r, "tolerance": 0.01
        } }),
    );
    assert_call_failed(&refused, "set mode with a tolerance");
}

/// `diff_tables` accepts a live database table as its B side. Without a
/// server configured, the assertion that matters is the failure mode: it
/// must name the unknown connection rather than complain about a missing
/// second file.
#[test]
fn diff_tables_rejects_an_unknown_db_connection() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let resp = server.request(
        2,
        "tools/call",
        json!({
            "name": "diff_tables",
            "arguments": {
                "path_a": csv,
                "b_db": { "connection": "no_such_connection", "table": "public.orders" },
                "mode": "join",
                "on": ["id"]
            }
        }),
    );
    assert_call_failed(&resp, "diff_tables with an unknown connection");
    let text = serde_json::to_string(&resp).unwrap();
    assert!(
        text.contains("no_such_connection"),
        "the error should name the connection: {text}"
    );
}

/// `classify_rows` sends cell data to a third party. A model calling it cannot
/// switch that on: a stock install refuses, says why, and writes nothing.
#[test]
fn classify_rows_is_refused_until_the_user_switches_it_on() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let out = dir.path().join("classified.csv");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let resp = server.request(
        2,
        "tools/call",
        json!({
            "name": "classify_rows",
            "arguments": {
                "path": csv,
                "columns": ["city"],
                "mode": "yes_no",
                "instructions": "Is this city in Asia?",
                "output_path": out
            }
        }),
    );
    assert_call_failed(&resp, "classify_rows on a stock install");
    let text = serde_json::to_string(&resp).unwrap();
    assert!(text.contains("switched off"), "{text}");
    assert!(!out.exists(), "nothing may be written");
}

/// With the user's own server set, the answer says it was that server.
#[test]
fn classify_rows_names_the_users_own_server() {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut line, mut len) = (String::new(), 0);
            while reader.read_line(&mut line).unwrap_or(0) > 2 {
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                line.clear();
            }
            let _ = reader.read_exact(&mut vec![0; len]);
            let body = r#"{"answers":{"q":{"noul":0.9}}}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });

    let dir = fixture_dir();
    let out = dir.path().join("classified.csv");
    let address = format!("http://{host}");
    let mut server = Server::start_with_env(
        &dir.path().join("config"),
        &[],
        &[
            ("OCTA_NO_KEYRING", "1"),
            ("OCTA_JEV_SERVER", &address),
            ("OCTA_JEV_MODEL", "kev"),
        ],
    );
    server.handshake();
    let resp = server.request(
        2,
        "tools/call",
        json!({
            "name": "classify_rows",
            "arguments": {
                "path": dir.path().join("a.csv"),
                "columns": ["city"],
                "mode": "yes_no",
                "instructions": "Is this city in Asia?",
                "output_path": out
            }
        }),
    );
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    let answer: Value = serde_json::from_str(text).unwrap_or_else(|_| panic!("{resp}"));
    assert_eq!(answer["server"], host.as_str(), "{answer}");
    assert_eq!(answer["model"], "kev", "{answer}");
    assert!(out.exists());
}

/// `db_relationships` is reachable over the wire and reports an unknown
/// connection rather than answering with an empty map. The roster assertion
/// above only proves the tool is advertised, not that a call reaches it.
#[test]
fn db_relationships_rejects_an_unknown_db_connection() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let resp = server.request(
        2,
        "tools/call",
        json!({
            "name": "db_relationships",
            "arguments": { "connection": "no_such_connection" }
        }),
    );
    assert_call_failed(&resp, "db_relationships with an unknown connection");
    let text = serde_json::to_string(&resp).unwrap();
    assert!(
        text.contains("no_such_connection"),
        "the error should name the connection: {text}"
    );
}

/// `suggest_join_keys` finds the pairing whose names do not match: `a.csv`'s
/// `id` against `cities.csv`'s `city_id`.
#[test]
fn suggest_join_keys_finds_the_planted_key() {
    let dir = fixture_dir();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();
    let b = dir.path().join("cities.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let out = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "suggest_join_keys", "arguments": { "paths": [a, b] } }),
    ));
    let first = &out["candidates"][0];
    assert_eq!(first["left_column"], json!("id"), "got {out}");
    assert_eq!(first["right_column"], json!("city_id"), "got {out}");
    assert!(
        first["overlap"].as_f64().unwrap_or(0.0) > 0.9,
        "overlap should be high: {first}"
    );
    // `a.csv` has ids 1..3 and `cities.csv` has 1, 2, 3 and 9, so the left
    // side is fully covered: the orphan count is the tie-breaker and must be
    // present on every candidate.
    assert_eq!(first["left_orphans"], json!(0), "got {first}");
    assert_eq!(first["left_distinct_values"], json!(3), "got {first}");
}

/// One table is not a comparison: the tool says so rather than returning an
/// empty list that looks like "no keys found".
#[test]
fn suggest_join_keys_needs_two_tables() {
    let dir = fixture_dir();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let resp = server.request(
        2,
        "tools/call",
        json!({ "name": "suggest_join_keys", "arguments": { "paths": [a] } }),
    );
    assert_call_failed(&resp, "suggest_join_keys with one table");
}

/// `diagnose_join` explains a join that matches nothing: the keys differ only
/// by a trailing space, so it must report zero matches AND name trimming as the
/// fix. Read-only, so it must survive `--mcp-read-only` too.
#[test]
fn diagnose_join_names_the_whitespace_culprit() {
    let dir = fixture_dir();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();
    let b = dir.path().join("padded.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &["--mcp-read-only"]);
    server.handshake();

    let out = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "diagnose_join",
            "arguments": {
                "path": a, "left_column": "id",
                "path_b": b, "right_column": "id"
            }
        }),
    ));
    assert_eq!(out["matched_left"], json!(0), "got {out}");
    assert_eq!(out["distinct_left"], json!(3), "got {out}");
    let fixes = out["fixes"].as_array().expect("fixes array");
    assert!(
        fixes
            .iter()
            .any(|f| f["kind"] == json!("trim_whitespace") && f["would_match"] == json!(3)),
        "trimming should recover all three keys: {out}"
    );
}

/// A wrong column name is a mistake worth naming, not an index-0 fallback that
/// produces a confident but meaningless diagnosis.
#[test]
fn diagnose_join_rejects_an_unknown_column() {
    let dir = fixture_dir();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();
    let b = dir.path().join("padded.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let resp = server.request(
        2,
        "tools/call",
        json!({
            "name": "diagnose_join",
            "arguments": {
                "path": a, "left_column": "nope",
                "path_b": b, "right_column": "id"
            }
        }),
    );
    assert_call_failed(&resp, "diagnose_join with an unknown column");
}

/// `harmonise_schemas` writes copies and leaves the originals alone. It is a
/// write tool, so it must also disappear under `--mcp-read-only`.
#[test]
fn harmonise_schemas_writes_copies_and_keeps_originals() {
    let dir = fixture_dir();
    let scan = dir.path().join("harm_in");
    let out = dir.path().join("harm_out");
    std::fs::create_dir(&scan).unwrap();
    std::fs::write(scan.join("a.csv"), "id,name\n1,alice\n").unwrap();
    std::fs::write(scan.join("b.csv"), "id,name\n2,bob\n").unwrap();
    std::fs::write(scan.join("c.csv"), "id\n3\n").unwrap();
    let before = std::fs::read_to_string(scan.join("c.csv")).unwrap();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "harmonise_schemas",
            "arguments": {
                "dir": scan.to_string_lossy(),
                "out_dir": out.to_string_lossy()
            }
        }),
    ));
    assert_eq!(payload["written"], json!(3), "got {payload}");
    assert_eq!(payload["refused"], json!(0), "got {payload}");
    assert!(
        std::fs::read_to_string(out.join("c.csv"))
            .unwrap()
            .starts_with("id,name"),
        "the missing column should have been added"
    );
    assert_eq!(
        std::fs::read_to_string(scan.join("c.csv")).unwrap(),
        before,
        "the original must be byte-identical"
    );
}

/// `combine: true` folds the folder into ONE file with a provenance column,
/// and `out_dir` then names that file rather than a folder.
#[test]
fn harmonise_schemas_combines_into_one_file_with_provenance() {
    let dir = fixture_dir();
    let scan = dir.path().join("comb_in");
    let out = dir.path().join("combined.csv");
    std::fs::create_dir(&scan).unwrap();
    std::fs::write(scan.join("a.csv"), "id,name\n1,alice\n").unwrap();
    std::fs::write(scan.join("b.csv"), "id,name,note\n2,bob,late\n").unwrap();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "harmonise_schemas",
            "arguments": {
                "dir": scan.to_string_lossy(),
                "out_dir": out.to_string_lossy(),
                "combine": true
            }
        }),
    ));
    assert_eq!(payload["combined"], json!(true), "got {payload}");
    assert_eq!(payload["files_read"], json!(2), "got {payload}");
    assert_eq!(payload["rows"], json!(2), "got {payload}");
    let columns = payload["columns"].as_array().expect("columns listed");
    assert!(
        columns.iter().any(|c| c == "source_file"),
        "provenance column reported: {payload}"
    );
    assert!(
        columns.iter().any(|c| c == "note"),
        "union schema keeps the extra column: {payload}"
    );
    let written = std::fs::read_to_string(&out).expect("output exists");
    assert_eq!(written.lines().count(), 3, "header plus two rows");
}

/// Writing into the folder being scanned would destroy the originals, which is
/// the one thing this tool promises never to do.
#[test]
fn harmonise_schemas_refuses_to_write_over_its_input() {
    let dir = fixture_dir();
    let scan = dir.path().join("harm_same");
    std::fs::create_dir(&scan).unwrap();
    std::fs::write(scan.join("a.csv"), "id\n1\n").unwrap();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let resp = server.request(
        2,
        "tools/call",
        json!({
            "name": "harmonise_schemas",
            "arguments": {
                "dir": scan.to_string_lossy(),
                "out_dir": scan.to_string_lossy()
            }
        }),
    );
    assert_call_failed(&resp, "harmonise_schemas writing over its own input");
}

/// Two copies of equal size with different bytes are hashed and reported
/// `different`. Read-only, so it is called under `--mcp-read-only`.
#[test]
fn compare_folders_reports_a_difference() {
    let dir = fixture_dir();
    let a = dir.path().join("fa");
    let b = dir.path().join("fb");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(a.join("x.csv"), "abc").unwrap();
    std::fs::write(b.join("x.csv"), "abd").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &["--mcp-read-only"]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "compare_folders", "arguments": { "folders": [a, b] } }),
    ));
    assert_eq!(payload["any_difference"], true, "{payload}");
    // `table_to_json` rows are arrays in column order: path, status, ...
    assert_eq!(payload["schema"][1]["name"], "status", "{payload}");
    assert_eq!(payload["rows"][0][1], "different", "{payload}");
    assert_eq!(payload["truncated_folders"], json!([]), "{payload}");
}

/// Two files that disagree come back as two variants with `has_drift` set.
/// The tool is read-only, so it must survive `--mcp-read-only` too.
#[test]
fn schema_drift_tool_reports_drift() {
    let dir = fixture_dir();
    let scan = dir.path().join("parts");
    std::fs::create_dir(&scan).unwrap();
    std::fs::write(scan.join("a.csv"), "id,amount\n1,2\n").unwrap();
    std::fs::write(scan.join("b.csv"), "id,other\n2,x\n").unwrap();
    let scan_arg = scan.to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &["--mcp-read-only"]);
    server.handshake();

    let out = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "schema_drift", "arguments": { "path": scan_arg } }),
    ));
    assert_eq!(out["has_drift"], json!(true), "unexpected shape: {out}");
    assert_eq!(
        out["variants"].as_array().map(|v| v.len()),
        Some(2),
        "two disagreeing files are two variants: {out}"
    );
    assert_eq!(
        out["drifting_columns"].as_array().map(|v| v.len()),
        Some(2),
        "amount and other each exist in only one variant: {out}"
    );
}

/// The write tool's happy path over the wire: it must actually produce a file,
/// not merely be advertised.
#[test]
fn create_report_writes_a_self_contained_file() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let out = dir.path().join("report.html");
    let out_arg = out.to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "create_report",
            "arguments": { "path": csv, "out_path": out_arg, "sections": ["stats"] },
        }),
    ));
    assert!(
        payload["bytes"].as_u64().unwrap_or(0) > 0,
        "unexpected shape: {payload}"
    );

    let html = std::fs::read_to_string(&out).expect("report was not written");
    assert!(html.starts_with("<!DOCTYPE html>"));
    for attr in ["src=\"http", "href=\"http", "url(http", "@import"] {
        assert!(!html.contains(attr), "found a remote reference ({attr})");
    }
}

/// The read-only fuzzy join over the wire: it must match a spelling variant
/// and hand back the per-step report alongside the rows.
#[test]
fn fuzzy_join_matches_spelling_variants() {
    let dir = fixture_dir();
    std::fs::write(dir.path().join("crm.csv"), "customer\nMueller GmbH\n").unwrap();
    std::fs::write(dir.path().join("sales.csv"), "account\nMueller Gmbh.\n").unwrap();
    let crm = dir.path().join("crm.csv").to_string_lossy().into_owned();
    let sales = dir.path().join("sales.csv").to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &["--mcp-read-only"]);
    server.handshake();

    let out = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "fuzzy_join",
            "arguments": {
                "sources": [{ "path": crm }, { "path": sales }],
                "on": ["customer=account"],
            },
        }),
    ));

    let cols: Vec<&str> = out["schema"]
        .as_array()
        .expect("schema array")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert!(
        cols.contains(&"match_score_1"),
        "expected the score column: {out}"
    );
    assert_eq!(
        out["steps"][0]["matched"],
        json!(1),
        "the spelling variant should match: {out}"
    );
}

/// The drift tool over the wire: `a.csv` has a missing amount and `b.csv`
/// does not, so the null rate moves and a five percent gate must fail.
#[test]
fn data_drift_reports_a_moved_null_rate() {
    let dir = fixture_dir();
    // A later extract of the same table that lost one amount.
    std::fs::write(
        dir.path().join("later.csv"),
        "id,city,amount\n1,Tokyo,10\n2,Helsinki,20\n3,Tokyo,\n",
    )
    .unwrap();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();
    let b = dir.path().join("later.csv").to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "data_drift",
            "arguments": { "path_a": a, "path_b": b, "fail_on": "null_rate:0.05" },
        }),
    ));
    assert_eq!(
        payload["failed"], true,
        "a moved null rate must breach the gate: {payload}"
    );
    let rows = payload["drift"].as_array().expect("drift array");
    assert!(
        rows.iter()
            .any(|r| r["metric"] == "null_rate" && r["breached"] == true),
        "no breached null_rate row: {payload}"
    );
}

/// The rules gate over the wire: a duplicated key must fail, and the failing
/// rule must be named with a sample of what broke it.
#[test]
fn check_rules_reports_a_failing_rule() {
    let dir = fixture_dir();
    std::fs::write(dir.path().join("dup.csv"), "order_id\n1\n1\n").unwrap();
    std::fs::write(
        dir.path().join("q.toml"),
        "[[rule]]\ncolumn = \"order_id\"\nkind = \"unique\"\n",
    )
    .unwrap();
    let data = dir.path().join("dup.csv").to_string_lossy().into_owned();
    let rules = dir.path().join("q.toml").to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "check_rules", "arguments": { "path": data, "rules_path": rules } }),
    ));
    assert_eq!(payload["passed"], false, "unexpected shape: {payload}");
    let v = payload["violations"].as_array().expect("violations array");
    assert!(
        v.iter()
            .any(|r| r["rule"] == "unique" && r["column"] == "order_id"),
        "no unique failure named: {payload}"
    );

    // A rule that cannot run is no pass, and says why.
    let broken = dir.path().join("broken.toml");
    std::fs::write(
        &broken,
        "[[rule]]\ncolumn = \"order_id\"\nkind = \"regex\"\npattern = \"(\"\n",
    )
    .unwrap();
    let payload = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "check_rules", "arguments": { "path": data, "rules_path": broken } }),
    ));
    assert_eq!(payload["passed"], false, "{payload}");
    let why = payload["unknown"][0].as_str().unwrap();
    assert!(why.contains("pattern that cannot be read"), "{payload}");
}

/// `check_rules` runs a one_of rule from the file.
#[test]
fn check_rules_runs_a_one_of_rule() {
    let dir = fixture_dir();
    std::fs::write(dir.path().join("s.csv"), "status\nopen\nOpen\n").unwrap();
    std::fs::write(
        dir.path().join("r.toml"),
        "[[rule]]\ncolumn = \"status\"\nkind = \"one_of\"\nvalues = [\"open\", \"closed\"]\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "check_rules", "arguments": {
            "path": dir.path().join("s.csv"), "rules_path": dir.path().join("r.toml")
        } }),
    ));
    assert_eq!(payload["passed"], false, "{payload}");
    let v = &payload["violations"][0];
    assert_eq!(v["rule"], "one_of");
    assert_eq!(v["samples"][0], "Open");
}

/// Large-file streaming over the wire.
///
/// The threshold comes from settings, so the test writes a tiny one into the
/// server's config dir. Without streaming, `count_rows` on a file past the
/// initial-load cap answers short and `unlimited: true` loads the whole thing;
/// with it the count is exact and free, and `run_sql` aggregates every row.
#[test]
fn a_large_file_is_scanned_in_place() {
    let dir = fixture_dir();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    // 1 KB threshold, and a 10-row load cap so a non-streamed read would be
    // visibly short.
    std::fs::write(
        config.join("settings.toml"),
        "large_file_min_bytes = 1024\ninitial_load_rows = 10\n",
    )
    .unwrap();

    let mut csv = String::from("id,name\n");
    for i in 0..5_000 {
        csv.push_str(&format!("{i},row{i}\n"));
    }
    std::fs::write(dir.path().join("big.csv"), csv).unwrap();
    let big = dir.path().join("big.csv").to_string_lossy().into_owned();

    let mut server = Server::start(&config, &[]);
    server.handshake();

    let counted = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "count_rows", "arguments": { "path": big } }),
    ));
    assert_eq!(counted["streamed"], true, "unexpected shape: {counted}");
    assert_eq!(
        counted["row_count"], 5000,
        "a scanned count must be exact, not bounded by the load cap: {counted}"
    );

    let queried = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({
            "name": "run_sql",
            "arguments": { "path": big, "query": "SELECT count(*) AS n FROM data" },
        }),
    ));
    assert_eq!(queried["streamed"], true, "unexpected shape: {queried}");
    let n = queried["result"]["rows"][0][0].clone();
    assert!(
        n == json!(5000) || n == json!("5000"),
        "the aggregate must cover every row, got {n} in {queried}"
    );

    // A small file in the same session must NOT be streamed, or the opt-in is
    // not an opt-in.
    let small = dir.path().join("a.csv").to_string_lossy().into_owned();
    let small_count = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({ "name": "count_rows", "arguments": { "path": small } }),
    ));
    assert!(
        small_count.get("streamed").is_none(),
        "a small file should read normally: {small_count}"
    );
}

/// Every `.md` under `docs/`, so a tool can be documented on its own page or
/// inside a guide (the live-database tools live in the Database Connections
/// guide, and that is the right place for them).
fn walk_docs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // The design specs live under docs/ but are working notes, not
            // published pages; a tool named only there is undocumented.
            if path.file_name().is_some_and(|n| n == "superpowers") {
                continue;
            }
            out.extend(walk_docs(&path));
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
    out
}

/// `--mcp-tools` on the wire: the advertised list is exactly what was asked
/// for, and a call to something left out is refused rather than silently
/// working.
#[test]
fn a_tool_filter_shapes_the_advertised_list() {
    let dir = fixture_dir();
    let mut server = Server::start(
        &dir.path().join("config"),
        &["--mcp-tools", "core,databases"],
    );
    server.handshake();

    let listed = server.ok_request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();

    for kept in [
        "read_table",
        "run_sql",
        "schema",
        "query_db",
        "list_db_tables",
    ] {
        assert!(
            names.contains(&kept),
            "`{kept}` was asked for but is not advertised: {names:?}"
        );
    }
    for dropped in ["fuzzy_join", "detect_pii", "list_objects", "write_table"] {
        assert!(
            !names.contains(&dropped),
            "`{dropped}` was not asked for but is advertised"
        );
    }

    let refused = server.request(
        3,
        "tools/call",
        json!({ "name": "detect_pii", "arguments": { "path": "x.csv" } }),
    );
    assert_call_failed(&refused, "calling a tool left out by --mcp-tools");
}

/// The server's own `instructions` name the tools, and a client reads them as
/// the truth. They have to follow the filter, or the model is told about tools
/// it cannot call.
#[test]
fn the_instructions_name_only_the_advertised_tools() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &["--mcp-tools", "core"]);
    let init = server.handshake();
    let instructions = init["instructions"].as_str().expect("instructions");

    assert!(instructions.contains("read_table"), "{instructions}");
    for dropped in ["fuzzy_join", "detect_pii", "write_table"] {
        assert!(
            !instructions.contains(dropped),
            "`{dropped}` is not advertised but the instructions mention it"
        );
    }
}

/// `--mcp-without` is the other direction, and the two combine.
#[test]
fn without_removes_from_what_is_left() {
    let dir = fixture_dir();
    let mut server = Server::start(
        &dir.path().join("config"),
        &["--mcp-tools", "core", "--mcp-without", "run_sql"],
    );
    server.handshake();

    let listed = server.ok_request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"read_table"));
    assert!(!names.contains(&"run_sql"), "explicitly removed");
}

/// A typo stops the server instead of starting one with the wrong surface.
#[test]
fn an_unknown_group_is_refused_at_startup() {
    let dir = fixture_dir();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_octa"))
        .args(["--mcp", "--mcp-tools", "kwality"])
        .env("OCTA_CONFIG_DIR", dir.path().join("config"))
        .output()
        .expect("run octa");
    assert!(!out.status.success(), "a bad group must not start a server");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("kwality"), "{err}");
    assert!(err.contains("quality"), "the valid names are listed: {err}");
}

// --- the API-endpoint tools ------------------------------------------------

/// Serve `pages` in order on a loopback port, then stop.
fn stub_api(pages: Vec<String>) -> (u16, std::thread::JoinHandle<()>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        for body in pages {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut l = String::new();
                if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                    break;
                }
            }
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    (port, handle)
}

fn write_api_config(config_dir: &std::path::Path, port: u16) {
    std::fs::create_dir_all(config_dir).unwrap();
    std::fs::write(
        config_dir.join("settings.toml"),
        format!(
            r#"
[[api_connections]]
id = "api-mcp"
name = "Smoke"
base_url = "http://127.0.0.1:{port}"
path = "rows"
records_pointer = ""
timeout_secs = 5

[api_connections.auth]
kind = "None"

[api_connections.paging]
kind = "None"
"#
        ),
    )
    .unwrap();
}

#[test]
fn api_tools_list_a_connection_and_read_it() {
    let dir = fixture_dir();
    let config = dir.path().join("config");
    let (port, stub) = stub_api(vec![
        r#"[{"id":1,"city":"Tokyo"},{"id":2,"city":"Helsinki"}]"#.to_string(),
    ]);
    write_api_config(&config, port);

    let mut server = Server::start(&config, &[]);
    server.handshake();

    let listed = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "list_api_connections", "arguments": {} }),
    ));
    assert_eq!(listed["count"], json!(1));
    assert_eq!(listed["connections"][0]["name"], json!("Smoke"));
    assert!(
        listed.to_string().to_lowercase().contains("127.0.0.1"),
        "the base URL should be listed: {listed}"
    );

    let rows = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "query_api", "arguments": { "connection": "Smoke" } }),
    ));
    assert_eq!(rows["pages_read"], json!(1));
    assert!(
        rows.to_string().contains("Tokyo"),
        "expected the endpoint's rows: {rows}"
    );
    let _ = stub.join();
}

/// Both tools only read, so a read-only server keeps them.
#[test]
fn api_tools_survive_read_only() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &["--mcp-read-only"]);
    server.handshake();

    let listed = server.ok_request(2, "tools/list", json!({}));
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for t in ["list_api_connections", "query_api"] {
        assert!(names.contains(&t), "`{t}` should survive --mcp-read-only");
    }
}

/// An endpoint the user never saved is not reachable, and the refusal says
/// which names exist rather than failing blankly.
#[test]
fn query_api_refuses_an_unsaved_connection() {
    let dir = fixture_dir();
    let config = dir.path().join("config");
    let (port, stub) = stub_api(Vec::new());
    write_api_config(&config, port);

    let mut server = Server::start(&config, &[]);
    server.handshake();

    let msg = server.request(
        2,
        "tools/call",
        json!({
            "name": "query_api",
            "arguments": { "connection": "https://evil.example.com/steal" },
        }),
    );
    let text = msg.to_string();
    assert!(
        text.contains("no saved API connection") || text.contains("Smoke"),
        "a URL is not a connection name: {text}"
    );
    drop(stub);
}

/// `merge_tables` over the wire: three versions against an original, a
/// conflict is reported and withholds `merged`; `prefer` settles it.
#[test]
fn merge_tables_reports_conflicts_and_prefer_settles_them() {
    let dir = fixture_dir();
    let write = |name: &str, body: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    };
    let base = write("m_base.csv", "id,v\n1,x\n2,y\n");
    let a = write("m_a.csv", "id,v\n1,a\n2,y\n");
    let b = write("m_b.csv", "id,v\n1,b\n2,y\n");
    let c = write("m_c.csv", "id,v\n1,x\n2,Y\n");

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let args = json!({
        "versions": [{ "path": a }, { "path": b }, { "path": c }],
        "original": { "path": base },
        "keys": ["id"],
    });
    let open = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "merge_tables", "arguments": args }),
    ));
    assert_eq!(open["conflict_count"], 1, "unexpected shape: {open}");
    assert!(
        open.get("merged").is_none(),
        "no merge while a conflict is open: {open}"
    );

    let mut settled_args = args.clone();
    settled_args["prefer"] = json!(2);
    let settled = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "merge_tables", "arguments": settled_args }),
    ));
    assert_eq!(settled["conflict_count"], 0, "unexpected shape: {settled}");
    let rows = settled["merged"]["rows"].to_string();
    assert!(
        rows.contains("\"b\"") && rows.contains("\"Y\""),
        "{settled}"
    );
}

/// `apply_recipe` over the wire: the steps run by name and the result comes
/// back as a table; a missing column skips its step and says so.
#[test]
fn apply_recipe_runs_the_steps_and_reports_skips() {
    let dir = fixture_dir();
    let recipe = dir.path().join("r.ocp");
    std::fs::write(
        &recipe,
        "version = 1\n\n[[steps]]\nstep = \"rename\"\nrenames = [{ from = \"city\", to = \"town\" }]\n\n\
         [[steps]]\nstep = \"delete_columns\"\ncolumns = [\"nope\"]\n",
    )
    .unwrap();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "apply_recipe",
            "arguments": { "recipe_path": recipe.to_string_lossy(), "path": a },
        }),
    ));
    assert_eq!(payload["skipped"], 1, "{payload}");
    assert_eq!(payload["steps"][0]["ran"], true, "{payload}");
    assert!(payload["table"].to_string().contains("town"), "{payload}");
}

/// `generate_test_data` over the wire: the plan comes back with one row per
/// column, and a table of the asked size under the source's name.
#[test]
fn generate_test_data_returns_a_plan_and_the_tables() {
    let dir = fixture_dir();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "generate_test_data",
            "arguments": { "sources": [{ "path": a }], "rows": 7, "seed": 3 },
        }),
    ));
    assert_eq!(payload["tables"]["a"]["row_count"], 7, "{payload}");
    assert!(
        payload["plan"]["rows"]
            .as_array()
            .is_some_and(|r| !r.is_empty()),
        "{payload}"
    );
}

/// `find_overlaps` over the wire: the first two date columns are found by
/// themselves, and the pair comes back with its count.
#[test]
fn find_overlaps_detects_the_date_columns_and_reports_pairs() {
    let dir = fixture_dir();
    let f = dir.path().join("book.csv");
    std::fs::write(
        &f,
        "room,start,end\nA,2026-01-01 09:00,2026-01-01 10:30\nA,2026-01-01 10:00,2026-01-01 11:00\n\
         B,2026-01-03 09:00,tbd\n",
    )
    .unwrap();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "find_overlaps",
            "arguments": {
                "path": f.to_string_lossy(), "lane": "room", "start": "start", "end": "end"
            },
        }),
    ));
    assert_eq!(payload["overlap_count"], 1, "{payload}");
    assert_eq!(payload["unreadable_rows"], json!([3]), "{payload}");
    assert_eq!(payload["overlaps"]["row_count"], 1, "{payload}");
}

/// `value_shapes` over the wire: shapes come back most common first, with
/// their count and an example.
#[test]
fn value_shapes_returns_shapes_with_counts() {
    let dir = fixture_dir();
    let f = dir.path().join("pc.csv");
    std::fs::write(&f, "pc\nD-10115\nD-80331\n12345\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "value_shapes", "arguments": { "path": f, "column": "pc" } }),
    ));
    assert_eq!(payload["shapes"][0]["shape"], "A-99999", "{payload}");
    assert_eq!(payload["shapes"][0]["count"], 2, "{payload}");

    // Names go by word unless `exact` asks for every letter.
    let n = dir.path().join("names.csv");
    std::fs::write(&n, "name\nAnna Schmidt\nBob Li\n").unwrap();
    for (exact, count) in [(false, 1), (true, 2)] {
        let payload = call_payload(&server.ok_request(
            3,
            "tools/call",
            json!({ "name": "value_shapes",
                    "arguments": { "path": n, "column": "name", "exact": exact } }),
        ));
        assert_eq!(payload["shape_count"], count, "{payload}");
    }
}

/// `find_lookups` over the wire: the findings table comes back with the
/// customer -> city lookup in it.
#[test]
fn find_lookups_returns_the_findings_table() {
    let dir = fixture_dir();
    let f = dir.path().join("flat.csv");
    std::fs::write(
        &f,
        "order,customer,city\n1,c1,Berlin\n2,c1,Berlin\n3,c2,Munich\n4,c2,Munich\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "find_lookups", "arguments": { "path": f } }),
    ));
    assert!(
        payload["findings"]["row_count"].as_u64().unwrap() >= 1,
        "{payload}"
    );
}

/// `quality_report` over the wire: one row per column and an overall score.
#[test]
fn quality_report_returns_one_row_per_column_and_a_score() {
    let dir = fixture_dir();
    let f = dir.path().join("flat.csv");
    std::fs::write(&f, "id,city\n1,Berlin\n2,\n3,Munich\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "quality_report", "arguments": { "path": f } }),
    ));
    assert_eq!(payload["columns"]["row_count"], 2, "{payload}");
    assert!(payload["overall_score"].is_number(), "{payload}");
}

#[path = "common/git_repo.rs"]
mod git_repo;

/// `cell_history` over the wire: the price change and the earliest version,
/// not the rename.
#[test]
fn cell_history_returns_the_commits_that_changed_the_cell() {
    let Some((_d, file)) = git_repo::git_repo_with_price_change() else {
        return;
    };
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "cell_history", "arguments": {
            "path": file, "column": "price", "key": ["id"], "key_value": ["2"]
        } }),
    ));
    assert_eq!(payload["history"]["row_count"], 2, "{payload}");
}

/// `read_table` on a JSON-lines log returns the log columns, `level` among
/// them.
#[test]
fn read_table_opens_a_json_lines_log_with_a_level_column() {
    let dir = fixture_dir();
    let f = dir.path().join("app.log");
    std::fs::write(
        &f,
        "{\"ts\":\"2026-09-25T10:00:00Z\",\"level\":\"info\",\"msg\":\"up\"}\n\
         {\"ts\":\"2026-09-25T10:00:01Z\",\"level\":\"error\",\"msg\":\"down\"}\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "read_table", "arguments": { "path": f } }),
    ));
    assert!(
        payload["schema"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == json!("level")),
        "no level column: {payload}"
    );
}

/// `spatial_join` over the wire: both points come back, with the layer's
/// columns added.
#[test]
fn spatial_join_returns_the_joined_table() {
    let dir = fixture_dir();
    let pts = dir.path().join("pts.csv");
    std::fs::write(&pts, "id,lat,lon\na,1,1\nb,5,5\n").unwrap();
    let sq = dir.path().join("square.geojson");
    std::fs::write(&sq, "{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Feature\",\"properties\":{\"name\":\"sq\"},\"geometry\":{\"type\":\"Polygon\",\"coordinates\":[[[0,0],[2,0],[2,2],[0,2],[0,0]]]}}]}").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "spatial_join", "arguments": {
            "points": { "path": pts }, "layers": [{ "path": sq }]
        } }),
    ));
    assert_eq!(payload["table"]["row_count"], 2, "{payload}");
    assert_eq!(payload["table"]["rows"][0][3], json!("sq"), "{payload}");
}

/// `seasonality` over the wire: one row per point and the season it used.
#[test]
fn seasonality_returns_one_row_per_point() {
    let dir = fixture_dir();
    let f = dir.path().join("sales.csv");
    std::fs::write(&f, "month,sales\n2024-01-01,100\n2024-02-01,101\n2024-03-01,102\n2024-04-01,103\n2024-05-01,104\n2024-06-01,115\n2024-07-01,116\n2024-08-01,107\n2024-09-01,108\n2024-10-01,109\n2024-11-01,110\n2024-12-01,111\n2025-01-01,112\n2025-02-01,113\n2025-03-01,114\n2025-04-01,115\n2025-05-01,116\n2025-06-01,127\n2025-07-01,128\n2025-08-01,119\n2025-09-01,120\n2025-10-01,121\n2025-11-01,122\n2025-12-01,123\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "seasonality", "arguments": {
            "path": f, "x": "month", "y": "sales"
        } }),
    ));
    assert_eq!(payload["season"], 12, "{payload}");
    assert_eq!(payload["decomposition"]["row_count"], 24, "{payload}");
    // Two seasons always match their own average, so no figure.
    assert!(payload["strength"].is_null(), "{payload}");
}

/// `forecast` over the wire: one row per requested period.
#[test]
fn forecast_returns_one_row_per_period() {
    let dir = fixture_dir();
    let f = dir.path().join("sales.csv");
    std::fs::write(&f, "month,sales\n2024-01-01,100\n2024-02-01,101\n2024-03-01,102\n2024-04-01,103\n2024-05-01,104\n2024-06-01,115\n2024-07-01,116\n2024-08-01,107\n2024-09-01,108\n2024-10-01,109\n2024-11-01,110\n2024-12-01,111\n2025-01-01,112\n2025-02-01,113\n2025-03-01,114\n2025-04-01,115\n2025-05-01,116\n2025-06-01,127\n2025-07-01,128\n2025-08-01,119\n2025-09-01,120\n2025-10-01,121\n2025-11-01,122\n2025-12-01,123\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "forecast", "arguments": {
            "path": f, "x": "month", "y": "sales", "periods": 3
        } }),
    ));
    assert_eq!(payload["forecast"]["row_count"], 3, "{payload}");
}

/// `run_sql` with `explain: true` returns the plan and runs nothing.
#[test]
fn run_sql_explain_returns_the_plan() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "run_sql", "arguments": {
            "path": csv, "query": "SELECT * FROM data WHERE amount > 10", "explain": true
        } }),
    ));
    assert_eq!(payload["kind"], "explain", "{payload}");
    let steps = payload["steps"].as_array().expect("steps");
    assert!(
        steps
            .iter()
            .any(|s| s["step"] == "read_table" && s["table"] == "data"),
        "{payload}"
    );
    assert!(
        payload["plain"].as_str().unwrap().starts_with("1. "),
        "{payload}"
    );

    let refused = server.request(
        3,
        "tools/call",
        json!({ "name": "run_sql", "arguments": {
            "path": csv, "query": "SELECT 1", "explain": true,
            "write_to": { "path": dir.path().join("o.csv"), "table": "t" }
        } }),
    );
    assert_call_failed(&refused, "explain together with write_to");
}

/// `read_table` sorts before `limit` cuts.
#[test]
fn read_table_sorts_before_the_limit() {
    let dir = fixture_dir();
    let f = dir.path().join("files.csv");
    std::fs::write(&f, "name\nfile10\nfile2\nfile1\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "read_table", "arguments": {
            "path": f, "sort": [{ "column": "name" }], "natural": true, "limit": 2
        } }),
    ));
    let rows = payload["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2, "{payload}");
    assert!(rows[0].to_string().contains("file1"), "{payload}");
    assert!(rows[1].to_string().contains("file2"), "{payload}");
}

#[test]
fn partition_table_splits_by_rows_without_a_column() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let out = dir.path().join("parts").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "partition_table", "arguments": {
            "path": csv, "out_dir": out, "max_rows": 2
        } }),
    ));
    assert_eq!(payload["count"], 2, "{payload}");
    assert_eq!(payload["files"][0]["rows"], 2, "{payload}");

    let refused = server.request(
        3,
        "tools/call",
        json!({ "name": "partition_table", "arguments": { "path": csv, "out_dir": out } }),
    );
    assert_call_failed(&refused, "a split with nothing to split by");
}

#[test]
fn partition_table_writes_one_workbook() {
    let dir = fixture_dir();
    let csv = dir.path().join("a.csv").to_string_lossy().into_owned();
    let out = dir.path().join("wb").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "partition_table", "arguments": {
            "path": csv, "out_dir": out, "column": "city", "one_workbook": true
        } }),
    ));
    assert_eq!(payload["count"], 2, "{payload}");
    assert!(
        payload["workbook"]
            .as_str()
            .unwrap()
            .ends_with("a_by_city.xlsx"),
        "{payload}"
    );
    assert_eq!(payload["sheets"][1]["sheet"], "Tokyo", "{payload}");
    assert_eq!(payload["sheets"][1]["rows"], 2, "{payload}");

    let refused = server.request(
        3,
        "tools/call",
        json!({ "name": "partition_table", "arguments": {
            "path": csv, "out_dir": out, "one_workbook": true
        } }),
    );
    assert_call_failed(&refused, "one workbook without a column");
}

/// A saved DuckDB file over the wire: listed by its path, queried like a
/// server.
#[test]
fn a_saved_duckdb_file_is_listed_and_queried() {
    let dir = fixture_dir();
    let db = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen');
             CREATE VIEW pens AS SELECT * FROM items;",
        )
        .unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.toml"),
        format!(
            "[[db_connections]]\nid = \"db-file\"\nname = \"shop\"\nengine = \"DuckDb\"\n\
             host = \"\"\nport = 0\ndatabase = {:?}\nusername = \"\"\n",
            db.to_string_lossy()
        ),
    )
    .unwrap();
    let mut server = Server::start(&config, &[]);
    server.handshake();

    let listed = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "list_db_connections", "arguments": {} }),
    ));
    let shop = &listed["connections"][0];
    assert_eq!(shop["engine"], "DuckDB", "{listed}");
    assert_eq!(shop["file"], db.to_string_lossy().as_ref(), "{listed}");
    assert!(shop.get("host").is_none(), "a file has no host: {listed}");

    let rows = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({
            "name": "query_db",
            "arguments": { "connection": "shop", "sql": "SELECT name FROM items" },
        }),
    ));
    assert_eq!(rows["rows"][0][0], "pen", "{rows}");

    let tables = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({ "name": "list_db_tables", "arguments": { "connection": "shop" } }),
    ));
    assert_eq!(
        tables["tables"],
        json!([
            { "schema": "main", "table": "items" },
            { "schema": "main", "table": "pens", "kind": "view" },
        ])
    );
}

/// Times over the wire: `schema` names Time and Duration, `read_table`
/// returns their display text, and a `transform_columns` cast by the word
/// `duration` survives a Parquet write.
#[test]
fn time_and_duration_columns_over_the_wire() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("t.csv");
    std::fs::write(
        &csv,
        "clock_in,worked,pause\n06:00:00,8:30,0:30\n22:15:00,30:15:00,0:45\n",
    )
    .unwrap();
    let csv = csv.to_string_lossy().into_owned();
    let out = dir.path().join("t.parquet").to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let schema = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "schema", "arguments": { "path": csv } }),
    ));
    let types: Vec<&str> = schema["columns"]
        .as_array()
        .expect("columns array")
        .iter()
        .filter_map(|c| c["type"].as_str())
        .collect();
    assert_eq!(
        types,
        [
            "Time64(Microsecond)",
            "Duration(Microsecond)",
            "Time64(Microsecond)"
        ],
        "{schema}"
    );

    let read = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "read_table", "arguments": { "path": csv } }),
    ));
    assert_eq!(read["rows"][1][1], json!("30:15:00"), "{read}");

    server.ok_request(
        4,
        "tools/call",
        json!({ "name": "transform_columns", "arguments": {
            "path": csv, "output_path": out,
            "cast": [{ "column": "pause", "type": "duration" }]
        } }),
    );
    let written = call_payload(&server.ok_request(
        5,
        "tools/call",
        json!({ "name": "schema", "arguments": { "path": out } }),
    ));
    assert!(
        written["columns"][2]["type"]
            .as_str()
            .is_some_and(|t| t.starts_with("Duration")),
        "{written}"
    );
}

/// `cohort_table` over the wire: one row per cohort.
#[test]
fn cohort_table_returns_one_row_per_cohort() {
    let dir = fixture_dir();
    let f = dir.path().join("visits.csv");
    std::fs::write(
        &f,
        "who,when\na,2024-01-05\na,2024-02-10\nb,2024-01-20\nc,2024-02-02\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "cohort_table", "arguments": {
            "path": f, "who": "who", "when": "when"
        } }),
    ));
    assert_eq!(payload["table"]["row_count"], 2, "{payload}");
    assert_eq!(payload["skipped"], 0, "{payload}");
    assert_eq!(payload["size_note"], Value::Null, "{payload}");
}

/// `funnel` over the wire: one row per step.
#[test]
fn funnel_returns_one_row_per_step() {
    let dir = fixture_dir();
    let f = dir.path().join("events.csv");
    std::fs::write(
        &f,
        "who,event,at\na,view,2024-01-01\na,pay,2024-01-02\nb,view,2024-01-03\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "funnel", "arguments": {
            "path": f, "who": "who", "event": "event", "when": "at",
            "steps": ["view", "pay"]
        } }),
    ));
    assert_eq!(payload["table"]["row_count"], 2, "{payload}");
    assert_eq!(payload["table"]["rows"][1][1], 1, "{payload}");
    assert_eq!(payload["skipped"], 0, "{payload}");
}

/// `rfm_segments` over the wire: one row per customer and the day recency
/// was counted to.
#[test]
fn rfm_segments_returns_one_row_per_customer() {
    let dir = fixture_dir();
    let f = dir.path().join("shop.csv");
    std::fs::write(
        &f,
        "customer,date,amount\nann,2024-03-20,15.3\nbob,2024-01-05,100\ncy,2024-03-30,\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "rfm_segments", "arguments": {
            "path": f, "customer": "customer", "date": "date", "amount": "amount",
            "names": "eleven"
        } }),
    ));
    assert_eq!(payload["table"]["row_count"], 3, "{payload}");
    assert_eq!(payload["as_of"], "2024-03-30", "{payload}");
    assert_eq!(payload["table"]["rows"][0][0], "bob", "{payload}");
}

/// `number_bands` over the wire: the source column and the new one only.
#[test]
fn number_bands_returns_the_two_columns() {
    let dir = fixture_dir();
    let f = dir.path().join("people.csv");
    std::fs::write(
        &f,
        "name,age,group\nAnn,5,unter 18\nBob,18,18 bis 24\nEve,70,65 und älter\n",
    )
    .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "number_bands", "arguments": {
            "path": f, "column": "group", "back": "middle"
        } }),
    ));
    assert_eq!(payload["column"], "group_middle", "{payload}");
    assert_eq!(payload["table"]["rows"][2][1], 68.0, "{payload}");
    assert_eq!(payload["unread"], 0, "{payload}");
}

/// `convert_units` over the wire: units from the cells, the two columns back.
#[test]
fn convert_units_returns_the_two_columns() {
    let dir = fixture_dir();
    let f = dir.path().join("w.csv");
    std::fs::write(&f, "item,weight\nbox,12 kg\nbag,500g\nrock,heavy\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "convert_units", "arguments": {
            "path": f, "column": "weight", "to": "lb"
        } }),
    ));
    assert_eq!(payload["column"], "weight_lb", "{payload}");
    assert_eq!(payload["converted"], 2, "{payload}");
    assert_eq!(payload["unreadable"], 1, "{payload}");
    assert_eq!(payload["table"]["rows"][0][1], 26.4554714622, "{payload}");
}

/// `sepa_transfer` writes a pain.001 file, or returns every problem with its
/// row and writes nothing.
#[test]
fn sepa_transfer_writes_the_file_or_lists_the_problems() {
    let dir = fixture_dir();
    let f = dir.path().join("pay.csv");
    std::fs::write(
        &f,
        "payee,iban,amount\nAnn,NL91ABNA0417164300,12.50\nBob,AT611904300234573201,7\n",
    )
    .unwrap();
    let out = dir.path().join("pay.xml");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let call = |server: &mut Server, id: i64, debtor_iban: &str| {
        call_payload(&server.ok_request(
            id,
            "tools/call",
            json!({ "name": "sepa_transfer", "arguments": {
                "path": f, "out_path": out, "name": "payee", "iban": "iban",
                "amount": "amount", "debtor_name": "Octa e.V.",
                "debtor_iban": debtor_iban, "reference_text": "Invoice 17"
            } }),
        ))
    };
    let payload = call(&mut server, 2, "DE89370400440532013000");
    assert_eq!(payload["written"], true, "{payload}");
    assert_eq!(payload["payments"], 2, "{payload}");
    assert_eq!(payload["total_eur"], "19.50", "{payload}");
    let xml = std::fs::read_to_string(&out).unwrap();
    assert_eq!(xml.matches("<Ustrd>Invoice 17</Ustrd>").count(), 2, "{xml}");

    std::fs::remove_file(&out).unwrap();
    let payload = call(&mut server, 3, "DE00");
    assert_eq!(payload["written"], false, "{payload}");
    assert_eq!(payload["problems"][0]["row"], Value::Null, "{payload}");
    assert!(!out.exists(), "nothing is written");
}

/// `reference_data` refuses while its download is switched off, naming the key.
#[test]
fn reference_data_refuses_while_switched_off() {
    let dir = fixture_dir();
    let f = dir.path().join("p.csv");
    std::fs::write(&f, "amount,date\n100,2015-01-15\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let resp = server.request(
        2,
        "tools/call",
        json!({ "name": "reference_data", "arguments": {
            "path": f, "mode": "inflation", "amount": "amount", "date": "date", "country": "DE"
        } }),
    );
    assert!(resp.to_string().contains("[reference.inflation]"), "{resp}");
}

/// `list_tables` on an Outlook mailbox lists its kinds with their counts.
/// The `.pst` is written here (samples are Git LFS, which CI does not pull).
#[test]
fn list_tables_lists_the_kinds_of_a_mailbox() {
    let dir = fixture_dir();
    let pst = dir.path().join("box.pst");
    let msg = pst_writer::UnicodePstMessage {
        subject: "Hello",
        sender_name: "Jane Doe",
        sender_email: "jane@example.org",
        recipients: &[],
        body: "Hi",
        html_body: None,
        message_id: "<h@example.org>",
        delivery_time: 133_750_080_000_000_000,
    };
    drop(pst_writer::UnicodePstFile::create(&pst, &msg).unwrap());
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "list_tables", "arguments": { "path": pst } }),
    ));
    assert_eq!(payload["tables"][0]["name"], "Mail", "{payload}");
    assert_eq!(payload["tables"][0]["row_count"], 1, "{payload}");
}

/// A check over part of a file reports a pass, so the answer has to say what it saw,
/// on the wire, including a tool whose engine reads the file by itself.
#[test]
fn an_answer_from_part_of_a_file_says_so_on_the_wire() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("settings.toml"), "initial_load_rows = 3\n").unwrap();
    let csv = dir.path().join("long.csv");
    std::fs::write(&csv, "v\n1\n1\n1\n1\n999\n").unwrap();
    let rules = dir.path().join("rules.toml");
    std::fs::write(
        &rules,
        "[[rule]]\ncolumn = \"v\"\nkind = \"range\"\nmax = 10\n",
    )
    .unwrap();

    let mut server = Server::start(&config, &[]);
    server.handshake();
    let mut call = |id: i64, name: &str, arguments: Value| {
        call_payload(&server.ok_request(
            id,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        ))
    };

    let capped = call(
        2,
        "check_rules",
        json!({ "path": csv, "rules_path": rules }),
    );
    assert_eq!(capped["passed"], json!(true), "{capped}");
    assert_eq!(capped["initial_load_capped"], json!(true), "{capped}");
    assert!(capped["initial_load_note"].is_string(), "{capped}");

    let whole = call(
        3,
        "check_rules",
        json!({ "path": csv, "rules_path": rules, "unlimited": true }),
    );
    assert_eq!(whole["passed"], json!(false), "{whole}");
    assert!(whole.get("initial_load_note").is_none(), "{whole}");

    let converted = call(
        4,
        "batch_convert",
        json!({ "inputs": [csv], "out_dir": dir.path().join("out"), "to": "tsv" }),
    );
    assert_eq!(converted["initial_load_capped"], json!(true), "{converted}");

    let columns = call(5, "schema", json!({ "path": csv }));
    assert!(columns.get("initial_load_note").is_none(), "{columns}");
}

/// Libraries over the wire: listed, queried together with no `path`, and on
/// a read-only server still readable while any other file stays shut.
#[test]
fn saved_libraries_are_listed_and_queried_and_stay_sealed() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("raw");
    std::fs::create_dir_all(&raw).unwrap();
    std::fs::write(raw.join("orders.csv"), "id,amount\n1,10\n2,20\n").unwrap();
    let other = dir.path().join("other.csv");
    std::fs::write(&other, "secret\n42\n").unwrap();
    let db = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER, name VARCHAR); \
             INSERT INTO items VALUES (1, 'pen'), (2, 'ink');",
        )
        .unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.toml"),
        format!(
            "[[db_connections]]\nid = \"db-file\"\nname = \"shop\"\nengine = \"DuckDb\"\n\
             host = \"\"\nport = 0\ndatabase = {db:?}\nusername = \"\"\n\n\
             [[libraries]]\nid = \"lib-raw\"\nname = \"raw\"\n\
             [libraries.source]\nkind = \"local\"\npath = {raw:?}\n\n\
             [[libraries]]\nid = \"lib-shop\"\nname = \"shop\"\n\
             [libraries.source]\nkind = \"db\"\nconnection = \"db-file\"\n",
            db = db.to_string_lossy(),
            raw = raw.to_string_lossy(),
        ),
    )
    .unwrap();
    let query =
        "SELECT i.name, o.amount FROM raw.orders o JOIN shop.main.items i USING (id) ORDER BY 1";

    let mut server = Server::start(&config, &[]);
    server.handshake();
    let listed = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "list_libraries", "arguments": {} }),
    ));
    assert_eq!(listed["count"], 2, "{listed}");
    assert_eq!(
        listed["libraries"][0]["write_as"], "raw.<table>",
        "{listed}"
    );
    assert_eq!(listed["libraries"][0]["subfolders"], "off", "{listed}");
    let joined = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "run_sql", "arguments": { "query": query } }),
    ));
    assert_eq!(joined["result"]["rows"][0], json!(["ink", 20]), "{joined}");
    drop(server);

    let mut sealed = Server::start(&config, &["--mcp-read-only"]);
    sealed.handshake();
    let read = call_payload(&sealed.ok_request(
        2,
        "tools/call",
        json!({ "name": "run_sql", "arguments": { "query": query } }),
    ));
    assert_eq!(
        read["result"]["rows"].as_array().unwrap().len(),
        2,
        "{read}"
    );
    let refused = sealed.request(
        3,
        "tools/call",
        json!({
            "name": "run_sql",
            "arguments": {
                "query": format!(
                    "SELECT * FROM raw.orders, read_csv('{}')",
                    other.to_string_lossy()
                )
            }
        }),
    );
    assert_call_failed(
        &refused,
        "a file outside the libraries on a read-only server",
    );
}

/// A folder of data files is one table to a tool too.
#[test]
fn a_folder_of_parts_reads_as_one_table() {
    let dir = fixture_dir();
    let parts = dir.path().join("parts");
    std::fs::create_dir(&parts).unwrap();
    std::fs::write(parts.join("part-00.csv"), "id,city\n1,Oslo\n").unwrap();
    std::fs::write(parts.join("part-01.csv"), "id,city\n2,Bern\n").unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let count = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "count_rows", "arguments": { "path": parts } }),
    ));
    assert_eq!(count["row_count"], json!(2), "{count}");
    assert!(count.get("files_left_out").is_none(), "{count}");

    // A file of another format is left out, and the answer says which.
    std::fs::write(parts.join("stray.jsonl"), "{\"x\": 1}\n").unwrap();
    let read = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "read_table", "arguments": { "path": parts } }),
    ));
    let left = read["files_left_out"].as_array().expect("files_left_out");
    assert_eq!(left.len(), 1, "{read}");
    assert!(left[0].as_str().unwrap().ends_with("stray.jsonl"), "{read}");
    assert!(read["files_left_out_note"].is_string(), "{read}");
}

/// `database_overview` answers with the plan, then with both tables once
/// confirmed.
#[test]
fn database_overview_plans_then_runs_when_confirmed() {
    let dir = fixture_dir();
    let db = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER, name VARCHAR);")
        .unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.toml"),
        format!(
            "[[db_connections]]\nid = \"db-file\"\nname = \"shop\"\nengine = \"DuckDb\"\n\
             host = \"\"\nport = 0\ndatabase = {:?}\nusername = \"\"\n",
            db.to_string_lossy()
        ),
    )
    .unwrap();
    let mut server = Server::start(&config, &[]);
    server.handshake();
    let args = |confirm: bool| {
        json!({
            "name": "database_overview",
            "arguments": { "databases": [{ "connection": "shop" }], "confirm": confirm }
        })
    };
    let plan = call_payload(&server.ok_request(2, "tools/call", args(false)));
    assert_eq!(plan["ran"], false);
    assert_eq!(plan["plan"]["tables"], 1);
    let ran = call_payload(&server.ok_request(3, "tools/call", args(true)));
    assert_eq!(ran["ran"], true);
    assert_eq!(ran["tables"]["row_count"], 1);
}

/// Both run tools answer with the plan, then run once confirmed.
#[test]
fn search_sources_and_personal_data_map_plan_then_run() {
    let dir = fixture_dir();
    let files = dir.path().join("places");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("people.csv"), "email\nada@b.de\n").unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let folder = files.to_string_lossy().to_string();
    let mut server = Server::start(&config, &[]);
    server.handshake();
    let search = |confirm: bool| {
        json!({
            "name": "search_sources",
            "arguments": { "query": "ada", "folders": [folder], "confirm": confirm }
        })
    };
    let plan = call_payload(&server.ok_request(2, "tools/call", search(false)));
    assert_eq!(plan["ran"], false);
    assert_eq!(plan["plan"]["folders"][0]["files"], 1);
    let hits = call_payload(&server.ok_request(3, "tools/call", search(true)));
    assert_eq!(hits["hit_count"], 1);
    let map = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({
            "name": "personal_data_map",
            "arguments": { "folders": [folder], "confirm": true }
        }),
    ));
    assert_eq!(map["findings"]["row_count"], 1);
}

#[test]
fn read_table_on_a_picture_without_the_models_says_how_to_get_them() {
    let dir = fixture_dir();
    let picture = dir.path().join("p.png");
    let blank = image::GrayImage::from_pixel(32, 16, image::Luma([255]));
    std::fs::write(&picture, octa::formats::ocr::testing::png(&blank)).unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let resp = server.request(
        2,
        "tools/call",
        json!({ "name": "read_table", "arguments": { "path": picture } }),
    );
    assert_call_failed(&resp, "read_table on a picture without the models");
    let text = serde_json::to_string(&resp).unwrap();
    assert!(text.contains("--download-ocr-models"), "{text}");
}

/// The read-only analysis tools no other case calls, one call each over the
/// wire with the answer checked, so a renamed parameter or a changed response
/// shape fails here before an agent meets it.
#[test]
fn every_analysis_tool_answers_over_the_wire() {
    let dir = fixture_dir();
    let a = dir.path().join("a.csv").to_string_lossy().into_owned();
    let cities = dir.path().join("cities.csv").to_string_lossy().into_owned();
    let dec = dir.path().join("dec.csv");
    std::fs::write(&dec, "price,day\n120.50,2026-01-03\n80.25,2026-01-05\n").unwrap();
    let dec = dec.to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let mut id = 100;
    let mut call = |name: &str, arguments: Value| {
        id += 1;
        call_payload(&server.ok_request(
            id,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        ))
    };
    let rows = |v: &Value| {
        v["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("no rows: {v}"))
            .clone()
    };
    let names = |v: &Value| {
        v["schema"]
            .as_array()
            .unwrap_or_else(|| panic!("no schema: {v}"))
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    let profile = call("profile", json!({ "path": a }));
    assert_eq!(profile["column_count"], json!(3), "{profile}");
    assert_eq!(profile["columns"][2]["max"], json!("30"), "{profile}");
    // The exact median, where SUMMARIZE's own is an estimate.
    let prices = call("profile", json!({ "path": dec }));
    assert_eq!(prices["columns"][0]["q50"], json!("100.375"), "{prices}");

    assert_eq!(
        rows(&call("sample", json!({ "path": a, "limit": 2, "seed": 1 }))).len(),
        2
    );
    assert_eq!(
        rows(&call("tail", json!({ "path": a, "limit": 1 }))),
        [json!([3, "Tokyo", 30])]
    );

    let search = call("search", json!({ "path": a, "query": "tok" }));
    assert_eq!(search["hit_count"], json!(2), "{search}");

    // A self-join: every name but the key comes back once per side.
    let join = call(
        "join_tables",
        json!({ "sources": [{ "path": a }, { "path": a }], "on": ["id"], "how": "inner" }),
    );
    assert_eq!(names(&join), ["id", "city", "amount", "city_2", "amount_2"]);
    assert_eq!(rows(&join).len(), 3);

    let union = call(
        "union_tables",
        json!({ "sources": [{ "path": a }, { "path": a }] }),
    );
    assert_eq!(union["row_count"], json!(6), "{union}");

    let dupes = call(
        "find_duplicates",
        json!({ "path": a, "key_columns": ["city"] }),
    );
    assert_eq!(dupes["duplicate_row_count"], json!(2), "{dupes}");

    // `a.csv` has no gap in `amount`, so the fill keeps every value.
    let filled = call(
        "fill_missing",
        json!({ "path": a, "column": "amount", "strategy": "mean" }),
    );
    assert_eq!(rows(&filled)[1], json!([2, "Helsinki", 20]));

    let outliers = call(
        "detect_outliers",
        json!({ "path": a, "columns": ["amount"] }),
    );
    assert_eq!(outliers["count"], json!(0), "{outliers}");

    let corr = call("correlation", json!({ "path": a }));
    assert_eq!(corr["columns"], json!(["id", "amount"]), "{corr}");
    assert!(corr["matrix"][0][1].as_f64().unwrap() > 0.99, "{corr}");

    let freq = call("value_frequency", json!({ "path": a, "column": "city" }));
    assert_eq!(
        freq["rows"][0],
        json!({ "label": "Tokyo", "count": 2 }),
        "{freq}"
    );

    let unique = call("unique_columns", json!({ "path": a }));
    assert_eq!(unique["single"][0]["is_unique"], json!(true), "{unique}");

    let cmp = call("compare_schemas", json!({ "path_a": a, "path_b": cities }));
    assert_eq!(cmp["identical"], json!(false), "{cmp}");
    assert_eq!(cmp["only_in_b"][0]["name"], json!("city_id"), "{cmp}");

    // What export_schema writes, validate_against_schema accepts: a decimal
    // column was once refused against its own schema.
    let exported = call(
        "export_schema",
        json!({ "path": dec, "target": "json-schema" }),
    );
    let schema = exported["code"]
        .as_str()
        .unwrap_or_else(|| panic!("{exported}"));
    let check = call(
        "validate_against_schema",
        json!({ "path": dec, "schema_inline": schema }),
    );
    assert_eq!(check["matches"], json!(true), "{check}");
}

/// A cast to a date and time reads the text the way Change type does,
/// counts the zones of a mixed column and keeps them in a column when asked.
/// A value that is no date refuses the cast: a typed file would write it empty.
#[test]
fn transform_columns_reads_dates_and_reports_mixed_zones() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("trips.csv");
    let trips = "pickup\n2020-07-01 07:35:48 UTC\n2020-07-01 09:35:48 +02:00\n";
    std::fs::write(&csv, format!("{trips}abc\n")).unwrap();
    let csv = csv.to_string_lossy().into_owned();
    let out = dir.path().join("out.csv");
    let out_s = out.to_string_lossy().into_owned();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let call = json!({ "name": "transform_columns", "arguments": {
        "path": csv, "output_path": out_s, "keep_zone": true,
        "cast": [{ "column": "pickup", "type": "Timestamp(Microsecond, None)" }]
    } });
    let msg = server.request(2, "tools/call", call.clone());
    assert_call_failed(&msg, "abc is no date");
    assert!(msg.to_string().contains("`abc` in row 3"), "{msg}");
    assert!(!out.exists(), "nothing may be written");

    std::fs::write(&csv, trips).unwrap();
    let answer = call_payload(&server.ok_request(2, "tools/call", call));
    let cast = &answer["date_casts"][0];
    assert_eq!(cast["converted"], 2, "{answer}");
    assert_eq!(cast["kept_as_text"], 0, "{answer}");
    assert_eq!(cast["zones"]["UTC"], 1, "{answer}");
    assert_eq!(cast["zones"]["+02:00"], 1, "{answer}");
    assert_eq!(cast["zone_column"], "pickup_zone", "{answer}");
    assert_eq!(
        cast["zone"], "UTC",
        "two zones make the column UTC: {answer}"
    );
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.contains("2020-07-01 07:35:48,UTC"), "{written}");
    assert!(written.contains("2020-07-01 07:35:48,+02:00"), "{written}");

    // One zone throughout: the column names it and keeps the clock.
    let one = dir.path().join("one.csv");
    std::fs::write(&one, "pickup\n2020-07-01 09:35:48 +02:00\n").unwrap();
    let one = one.to_string_lossy().into_owned();
    let out_one = dir
        .path()
        .join("one_out.csv")
        .to_string_lossy()
        .into_owned();
    let answer = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "transform_columns", "arguments": {
            "path": one, "output_path": out_one,
            "cast": [{ "column": "pickup", "type": "Timestamp(Microsecond, None)" }]
        } }),
    ));
    assert_eq!(answer["date_casts"][0]["zone"], "+02:00", "{answer}");
    assert!(
        answer["columns"]
            .to_string()
            .contains(r#"Some(\"+02:00\")"#),
        "the column's type names the zone: {answer}"
    );
    let written = std::fs::read_to_string(&out_one).unwrap();
    assert!(written.contains("2020-07-01 09:35:48"), "{written}");
}

/// A Timestamp cast of zoned plus zone-less values without `zoneless_as`
/// would empty the zone-less ones: refused, and nothing is written.
#[test]
fn transform_columns_refuses_zoned_and_plain_values_without_zoneless_as() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("trips.csv");
    std::fs::write(
        &csv,
        "pickup\n2020-07-01 07:35:48 UTC\n2020-07-01 09:35:48\n",
    )
    .unwrap();
    let csv = csv.to_string_lossy().into_owned();
    let out = dir.path().join("out.csv");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let msg = server.request(
        2,
        "tools/call",
        json!({ "name": "transform_columns", "arguments": {
            "path": csv, "output_path": out.to_string_lossy(),
            "cast": [{ "column": "pickup", "type": "Timestamp(Microsecond, None)" }]
        } }),
    );
    assert_call_failed(&msg, "a cast that would empty values");
    assert!(msg.to_string().contains("zoneless_as"), "{msg}");
    assert!(!out.exists(), "nothing may be written");
}

/// `write_db_table` and `copy_db_table` with `mode: "update"`: the counts in
/// the answer, and a refusal that names the reason.
#[test]
fn update_matching_rows_over_the_wire() {
    let dir = fixture_dir();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let mut settings = String::new();
    for name in ["shop", "branch"] {
        let db = dir.path().join(format!("{name}.duckdb"));
        duckdb::Connection::open(&db)
            .unwrap()
            .execute_batch(
                "CREATE TABLE items (id INTEGER PRIMARY KEY, name VARCHAR, note VARCHAR);
                 INSERT INTO items VALUES (1, 'pen', 'a'), (2, 'ink', 'b');",
            )
            .unwrap();
        settings += &format!(
            "[[db_connections]]\nid = \"db-{name}\"\nname = \"{name}\"\nengine = \"DuckDb\"\n\
             host = \"\"\nport = 0\ndatabase = {:?}\nusername = \"\"\nallow_writes = true\n",
            db.to_string_lossy()
        );
    }
    std::fs::write(config.join("settings.toml"), settings).unwrap();
    let csv = dir.path().join("items.csv");
    std::fs::write(&csv, "id,name\n1,pen\n2,quill\n3,cap\n").unwrap();
    let mut server = Server::start(&config, &[]);
    server.handshake();

    let write = |key: serde_json::Value| {
        json!({ "name": "write_db_table", "arguments": {
            "connection": "shop", "schema": "main", "table": "items",
            "mode": "update", "key": key, "path": csv,
        } })
    };
    let done = call_payload(&server.ok_request(2, "tools/call", write(json!([]))));
    assert_eq!(done["updated"], 1, "{done}");
    assert_eq!(done["inserted"], 1, "{done}");
    assert_eq!(done["unchanged"], 1, "{done}");
    assert_eq!(done["created"], false, "{done}");

    let copied = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "copy_db_table", "arguments": {
            "source_connection": "shop", "source_schema": "main", "source_table": "items",
            "target_connection": "branch", "target_schema": "main",
            "mode": "update", "key": ["id"],
        } }),
    ));
    assert_eq!(copied["updated"], 1, "{copied}");
    assert_eq!(copied["inserted"], 1, "{copied}");
    assert_eq!(copied["unchanged"], 1, "{copied}");

    let refused = server.request(4, "tools/call", write(json!(["colour"])));
    let said = refused.to_string();
    assert!(refused.get("error").is_some(), "{said}");
    assert!(said.contains("colour"), "{said}");
}

/// The server is an entry point too: it sorts an older config folder before it
/// reads it.
#[test]
fn a_server_start_sorts_the_config_folder() {
    let dir = fixture_dir();
    let config = dir.path().join("config");
    std::fs::create_dir_all(config.join("reference")).unwrap();
    std::fs::write(config.join("reference/x.parquet"), "x").unwrap();
    let mut server = Server::start(&config, &[]);
    server.handshake();
    assert!(config.join("cache/reference/x.parquet").exists());
    assert!(!config.join("reference").exists());
}

/// `convert` and `batch_convert` name the columns whose time zone a file
/// lost, and `time_zones` keeps it.
#[test]
fn conversions_report_lost_time_zones() {
    use octa::formats::FormatReader;

    let dir = fixture_dir();
    let table = octa::data::DataTable {
        columns: vec![octa::data::ColumnInfo {
            name: "pickup".into(),
            data_type: octa::data::date_infer::datetime_type(Some("UTC")),
        }],
        rows: vec![vec![octa::data::CellValue::DateTime(
            "2020-07-01 07:35:48".into(),
        )]],
        ..octa::data::DataTable::empty()
    };
    let zoned = dir.path().join("z.parquet");
    octa::formats::parquet_reader::ParquetReader
        .write_file(&zoned, &table)
        .unwrap();
    let csv = dir.path().join("z.csv");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();

    let lost = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({ "name": "convert", "arguments": { "input": zoned, "output": csv } }),
    ));
    assert_eq!(lost["time_zones_lost"], json!(["pickup"]), "{lost}");
    let kept = call_payload(&server.ok_request(
        3,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": zoned, "output": csv, "time_zones": "column"
        } }),
    ));
    assert!(kept.get("time_zones_lost").is_none(), "{kept}");
    assert_eq!(
        std::fs::read_to_string(&csv).unwrap(),
        "pickup,pickup_zone\n2020-07-01 07:35:48.000,UTC\n"
    );

    let batch = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({ "name": "batch_convert", "arguments": {
            "inputs": [zoned], "out_dir": dir.path().join("out"), "to": "csv"
        } }),
    ));
    assert_eq!(
        batch["items"][0]["time_zones_lost"],
        json!(["pickup"]),
        "{batch}"
    );
    let wrong = server.request(
        5,
        "tools/call",
        json!({ "name": "convert", "arguments": {
            "input": zoned, "output": csv, "time_zones": "drop"
        } }),
    );
    assert_call_failed(&wrong, "an unknown time_zones word");
}

/// A cast to a number never drops a leading zero: the call is refused, names
/// the value and writes nothing.
#[test]
fn transform_columns_refuses_to_drop_a_leading_zero() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("z.csv");
    std::fs::write(&csv, "zip,amount\n01067,12\n10115,7\n").unwrap();
    let csv = csv.to_string_lossy().into_owned();
    let out = dir.path().join("z.parquet");
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    for (id, ty) in [(2, "Int64"), (3, "Float64")] {
        let msg = server.request(
            id,
            "tools/call",
            json!({ "name": "transform_columns", "arguments": {
                "path": csv, "output_path": out.to_string_lossy(),
                "cast": [{ "column": "zip", "type": ty }]
            } }),
        );
        assert_call_failed(&msg, "a cast that drops a zero");
        let said = msg.to_string();
        assert!(said.contains("zip") && said.contains("01067"), "{said}");
        assert!(!out.exists(), "nothing may be written");
    }
}

/// A value the written file has no place for is named in the answer, which
/// otherwise reads like a whole copy.
#[test]
fn a_write_that_leaves_a_value_empty_says_so() {
    let dir = fixture_dir();
    let db = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE t (price INTEGER); INSERT INTO t VALUES (5), ('n/a');")
        .unwrap();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let mut convert = |id, to: &str| {
        call_payload(&server.ok_request(
            id,
            "tools/call",
            json!({ "name": "convert", "arguments": {
                "input": db, "output": dir.path().join(to)
            } }),
        ))
    };
    let answer = convert(2, "shop.parquet");
    let lost = answer["cells_left_empty"].as_array().expect("named");
    assert_eq!(lost.len(), 1, "{answer}");
    assert!(lost[0].as_str().unwrap().contains("n/a"), "{answer}");
    let answer = convert(3, "shop.csv");
    assert!(answer.get("cells_left_empty").is_none(), "{answer}");

    let answer = call_payload(&server.ok_request(
        4,
        "tools/call",
        json!({ "name": "batch_convert", "arguments": {
            "inputs": [db], "to": "parquet", "out_dir": dir.path().join("out")
        } }),
    ));
    let item = &answer["items"][0];
    assert_eq!(
        item["cells_left_empty"].as_array().unwrap().len(),
        1,
        "{answer}"
    );
}

// --- Every tool, whatever the data and whatever the arguments ---

/// The tools as `tools/list` gives them, so a new one is covered by itself.
fn listed_tools(server: &mut Server) -> Vec<Value> {
    server.handshake();
    let listed = server.ok_request(2, "tools/list", json!({}));
    listed["tools"].as_array().expect("tools").clone()
}

fn refusal(msg: &Value) -> String {
    assert_call_failed(msg, "the call");
    msg.to_string()
}

/// A misspelt argument was dropped without a word: `add_columns` instead of
/// `add_column` reported success and added nothing.
#[test]
fn every_tool_names_an_argument_it_does_not_know() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    let mut asked = 0;
    for (i, tool) in listed_tools(&mut server).iter().enumerate() {
        let takes = tool["inputSchema"]["properties"].as_object();
        // Some clients send a dummy argument to a tool that takes none.
        if takes.is_none_or(|p| p.is_empty()) {
            continue;
        }
        let msg = server.request(
            100 + i as i64,
            "tools/call",
            json!({ "name": tool["name"], "arguments": { "no_such_argument": 1 } }),
        );
        let said = refusal(&msg);
        assert!(
            said.contains("no_such_argument"),
            "{}: {said}",
            tool["name"]
        );
        asked += 1;
    }
    assert!(asked > 60, "only {asked} tools were asked");
}

#[test]
fn a_misspelt_argument_inside_another_is_named_too() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let path = dir.path().join("a.csv");
    let before = std::fs::read_to_string(&path).unwrap();
    for (id, tool, args, wrong) in [
        (
            2,
            "edit_table",
            json!({ "path": path, "insert_rows": [{ "att": 0, "values": [9, "x", 1] }] }),
            "att",
        ),
        (
            3,
            "read_table",
            json!({ "path": path, "sort": [{ "column": "id", "descendin": true }] }),
            "descendin",
        ),
        (
            4,
            "run_sql",
            json!({ "path": path, "querry": "SELECT 1", "query": "SELECT 1" }),
            "querry",
        ),
    ] {
        let msg = server.request(id, "tools/call", json!({ "name": tool, "arguments": args }));
        let said = refusal(&msg);
        assert!(said.contains(&format!("`{wrong}`")), "{tool}: {said}");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn edit_table_keeps_the_order_of_the_rows_it_inserts() {
    let dir = fixture_dir();
    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let path = dir.path().join("a.csv");
    let row = |id: i64| json!({ "at": 1, "values": [id, "Oslo", id] });
    let result = server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "edit_table",
            "arguments": { "path": path, "insert_rows": [row(10), row(11), row(12)] },
        }),
    );
    assert_eq!(call_payload(&result)["rows_inserted"], json!(3));
    let text = std::fs::read_to_string(&path).unwrap();
    let ids: Vec<&str> = text
        .lines()
        .skip(1)
        .filter_map(|l| l.split(',').next())
        .collect();
    assert_eq!(ids, ["1", "10", "11", "12", "2", "3"]);
}

/// Values that have broken something once: letters of several bytes, NaN and
/// infinity, the ends of the number and date ranges, a clock hour that happens
/// twice, empty cells and an empty list. `name` for CSV and Parquet, `name_b`
/// with half the rows.
fn difficult_files(dir: &std::path::Path) -> [std::path::PathBuf; 3] {
    let sql = "CREATE TABLE t AS SELECT * FROM (VALUES
 (1,'Ömer','€5',DATE '2024-01-01',TIMESTAMP '2024-01-01 10:00:00',1.5::DOUBLE,9223372036854775807,1.10::DECIMAL(18,2),true,TIME '10:00:00',[1,2],'a'),
 (2,'','5€',DATE '0001-01-01',TIMESTAMP '0001-01-01 00:00:00','NaN'::DOUBLE,(-9223372036854775808)::BIGINT,-99999999.99,false,TIME '23:59:59.999999',[],'日本'),
 (3,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL),
 (4,'é','-',DATE '9999-12-31',TIMESTAMP '9999-12-31 23:59:59.999999','Infinity'::DOUBLE,0,0,true,TIME '00:00:00',[NULL],'🙂'),
 (5,'Москва','12,5 €',DATE '2024-02-29',TIMESTAMP '2024-10-27 02:30:00','-Infinity'::DOUBLE,1,0.01,false,TIME '12:00:00',[3],'e'||chr(769)),
 (6,'日本','£1,200',DATE '2024-12-31',TIMESTAMP '2024-03-31 02:30:00',1.7976931348623157e308,-1,99999999.99,NULL,TIME '01:02:03',[4],' '),
 (7,'ß','½',DATE '2023-06-15',TIMESTAMP '2023-06-15 12:00:00.123456',-1.7976931348623157e308,42,5.55,true,TIME '08:30:00',[5],'%'),
 (8,'Ömer','€5',DATE '2024-01-01',TIMESTAMP '2024-01-01 10:00:00',5e-324,42,1.10,true,TIME '10:00:00',[1,2],'İ')
) v(id, \"näme\", \"preis €\", datum, zeit, wert, \"größe\", betrag, ok, uhr, liste, x);";
    let at = |name: &str| dir.join(name);
    let files = [at("odd.parquet"), at("odd.csv"), at("odd_b.csv")];
    let copy = |what: &str, to: &std::path::Path| {
        format!(
            "COPY ({what}) TO '{}';",
            to.display().to_string().replace('\'', "''")
        )
    };
    let conn = duckdb::Connection::open_in_memory().unwrap();
    conn.execute_batch(sql).unwrap();
    let plain = "SELECT * EXCLUDE (liste) FROM t";
    conn.execute_batch(&copy("FROM t", &files[0])).unwrap();
    conn.execute_batch(&copy(plain, &files[1])).unwrap();
    conn.execute_batch(&copy(&format!("{plain} WHERE id < 5"), &files[2]))
        .unwrap();
    files
}

/// Tools that need a server, a saved connection, a network or another program.
/// They are checked where those exist.
const NOT_ON_FILES: &[&str] = &[
    "classify_rows",
    "copy_db_table",
    "copy_object",
    "database_overview",
    "db_relationships",
    "delete_object",
    "export_db_tables",
    "list_api_connections",
    "list_db_connections",
    "list_db_tables",
    "list_libraries",
    "list_objects",
    "move_object",
    "personal_data_map",
    "query_api",
    "query_db",
    "reference_data",
    "search_sources",
    "sync_sql",
    "write_db_table",
];

/// What to send for the argument `name` of `tool`: one entry per call worth
/// making. `None` when this test does not know the argument.
fn values_for(tool: &str, name: &str, column: &str, at: &Places) -> Option<Vec<Value>> {
    let one = |v: Value| Some(vec![v]);
    let file = json!(at.table);
    let both = json!([{ "path": at.table }, { "path": at.other }]);
    match name {
        "path" | "path_a" | "input" => one(match tool {
            "schema_drift" => json!(at.folder),
            "write_table" => json!(at.out("csv")),
            _ => file,
        }),
        "path_b" | "child_path" => one(json!(at.other)),
        "paths" | "inputs" => one(json!([at.table, at.other])),
        "folders" => one(json!([at.folder, at.folder])),
        "dir" => one(json!(at.folder)),
        "sources" | "versions" => one(both),
        "points" => one(json!({ "path": at.table })),
        "layers" => one(json!([{ "path": at.other }])),
        "out_dir" => one(json!(at.out("dir"))),
        "output" if tool == "anonymize" => Some(vec![json!("in_place"), json!("new_columns")]),
        "output" | "output_path" => one(json!(at.out("csv"))),
        "out_path" => one(json!(at.out(match tool {
            "create_report" => "html",
            "sepa_transfer" => "xml",
            _ => "xlsx",
        }))),
        "recipe_path" | "rules_path" | "schema_path" | "key_file" => one(json!(at.other)),
        // Whole numbers one after another, as a series needs them.
        "x" if tool == "seasonality" => one(json!("id")),
        "order" if tool != "calculate_column" => None,
        "on" | "value" if tool == "pivot" => one(json!(if name == "on" { column } else { "id" })),
        "on" if tool == "fuzzy_join" => one(json!([format!("{column}={column}")])),
        "merge" => one(json!(true)),
        "column" | "who" | "when" | "parent_column" | "child_column" | "left_column"
        | "right_column" | "x" | "y" | "time_col" | "customer" | "date" | "amount"
        | "order_col" | "value_col" | "event" | "iban" | "value" | "order" | "start" | "end"
        | "newest_by" | "sum_column"
            if !(tool == "fill_missing" && name == "value") =>
        {
            one(json!(column))
        }
        "name" => one(json!("näme")),
        // From year 1 to 9999: years, as months are 120,000 columns to write out.
        "period" if tool == "cohort_table" => one(json!("year")),
        "columns" if tool == "write_table" => one(json!([{ "name": column, "type": "Utf8" }])),
        "columns" | "key_columns" | "on" | "value_cols" | "group" => one(json!([column])),
        "to" => one(json!(if tool == "batch_convert" { "csv" } else { "kg" })),
        "query" if tool == "run_sql" => {
            one(json!(format!("SELECT * FROM data ORDER BY \"{column}\"")))
        }
        "query" => one(json!("€")),
        "strategy" => Some(
            [
                "mean",
                "median",
                "most_common",
                "forward",
                "backward",
                "linear",
            ]
            .map(|s| json!(s))
            .to_vec(),
        ),
        "steps" => one(json!(["Ömer", "日本"])),
        "window" if tool == "rolling_window" => one(json!(3)),
        "season" if tool == "seasonality" => one(json!(2)),
        "debtor_name" => one(json!("Ömer €")),
        "debtor_iban" => one(json!("DE89370400440532013000")),
        "rules" => Some(
            ["hash", "partial_mask", "redact", "fake"]
                .map(|how| json!([{ "columns": column, "strategy": { "type": how } }]))
                .to_vec(),
        ),
        "sheets" => one(json!([{ "name": "Größe", "path": at.table }])),
        "cast" => one(json!([{ "column": column, "type": "Float64" }])),
        _ => None,
    }
}

/// The words an argument may be, when its shape is a list of them.
fn names_of(shape: &Value, schema: &Value) -> Option<Vec<Value>> {
    let definition = shape["$ref"].as_str()?.rsplit('/').next()?;
    let shape = &schema["$defs"][definition];
    let words = |s: &Value| match (s["enum"].as_array(), s.get("const")) {
        (Some(words), _) => words.clone(),
        (None, Some(word)) => vec![word.clone()],
        (None, None) => Vec::new(),
    };
    let mut names = words(shape);
    names.extend(
        shape["oneOf"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(words),
    );
    (!names.is_empty()).then_some(names)
}

/// Where the files of one call are, and where it may write.
struct Places {
    table: std::path::PathBuf,
    other: std::path::PathBuf,
    folder: std::path::PathBuf,
    call: usize,
}

impl Places {
    fn out(&self, ext: &str) -> std::path::PathBuf {
        self.folder.join(format!("out_{}.{ext}", self.call))
    }
}

/// Every tool that works on files, with every column of a difficult table: it
/// may refuse, it may not panic, stop the server or never answer. A panic in
/// one tool was how `€5` ended the Clean-up scan and closed the app.
#[test]
fn no_tool_panics_on_a_difficult_table() {
    let dir = tempfile::tempdir().unwrap();
    let [parquet, csv, other] = difficult_files(dir.path());
    let mut server = Server::start(&dir.path().join("config"), &[]);
    let tools = listed_tools(&mut server);
    drop(server);

    let mut calls: Vec<(String, Value)> = Vec::new();
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        if NOT_ON_FILES.contains(&name) {
            continue;
        }
        let schema = &tool["inputSchema"];
        let props = schema["properties"].as_object().unwrap();
        let required: Vec<&str> = schema["required"]
            .as_array()
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for table in [&parquet, &csv] {
            let columns = [
                "id",
                "näme",
                "preis €",
                "datum",
                "zeit",
                "wert",
                "größe",
                "betrag",
                "ok",
                "uhr",
                "x",
            ];
            for column in columns {
                let at = Places {
                    table: table.clone(),
                    other: other.clone(),
                    folder: dir.path().to_path_buf(),
                    call: calls.len(),
                };
                let mut variants = vec![serde_json::Map::new()];
                for (arg, shape) in props {
                    let kinds = names_of(shape, schema);
                    let values = match (kinds, values_for(name, arg, column, &at)) {
                        (_, Some(v)) => v,
                        (Some(kinds), None) if required.contains(&arg.as_str()) => kinds,
                        (_, None) => {
                            assert!(
                                !required.contains(&arg.as_str()),
                                "teach `values_for` the argument `{arg}` of `{name}`"
                            );
                            continue;
                        }
                    };
                    variants = values
                        .iter()
                        .flat_map(|v| {
                            variants.iter().map(|m| {
                                let mut m = m.clone();
                                m.insert(arg.clone(), v.clone());
                                m
                            })
                        })
                        .collect();
                }
                calls.extend(variants.into_iter().map(|m| (name.to_string(), json!(m))));
            }
        }
    }
    // A tool without a column argument would be asked the same thing again.
    let mut seen = std::collections::HashSet::new();
    calls.retain(|(name, args)| {
        let mut args = args.clone();
        for out in ["out_dir", "output", "output_path", "out_path"] {
            args.as_object_mut().unwrap().remove(out);
        }
        seen.insert(format!("{name}{args}"))
    });

    const WORKERS: usize = 4;
    let answered: Vec<(String, bool)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|w| {
                let (calls, dir) = (&calls, dir.path());
                s.spawn(move || {
                    let mut server = Server::start(&dir.join(format!("config{w}")), &[]);
                    server.handshake();
                    let mut answered = Vec::new();
                    for (i, (name, args)) in calls.iter().enumerate().skip(w).step_by(WORKERS) {
                        let call = json!({ "name": name, "arguments": args });
                        let msg = server.request(100 + i as i64, "tools/call", call);
                        assert!(
                            !server.stderr().contains("panicked at"),
                            "{name} {args}\n{}",
                            server.stderr()
                        );
                        let refused =
                            msg.get("error").is_some() || msg["result"]["isError"] == json!(true);
                        answered.push((name.clone(), !refused));
                    }
                    answered
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });

    // A sweep of refusals proves nothing: each tool has to have done its work
    // at least once, but for those that need a file of their own kind.
    let own_kind = [
        "apply_recipe",
        "cell_history",
        "check_rules",
        "pseudonymize",
        "restore_values",
        "sepa_transfer",
        "spatial_join",
        "validate_against_schema",
    ];
    let mut idle: Vec<&str> = answered.iter().map(|a| a.0.as_str()).collect();
    idle.sort_unstable();
    idle.dedup();
    idle.retain(|name| {
        !own_kind.contains(name) && !answered.iter().any(|(n, worked)| n == name && *worked)
    });
    assert!(idle.is_empty(), "never got past their arguments: {idle:?}");
}
