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
        let mut child = Command::new(env!("CARGO_BIN_EXE_octa"))
            .arg("--mcp")
            .args(extra_args)
            .env("OCTA_CONFIG_DIR", config_dir)
            // Never let a test run send data to TypeSafe because the
            // developer's shell switched Classify with Jev on.
            .env_remove("OCTA_JEV_ENABLED")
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
    // ORDER BY city, so Helsinki precedes Tokyo. The SQL workspace hands
    // every result column back as text, so compare on the string form
    // rather than a numeric type.
    assert_eq!(rows[0][0].as_str(), Some("Helsinki"));
    assert_eq!(rows[0][1].as_str(), Some("20"));
    // Tokyo appears twice in the fixture: 10 + 30.
    assert_eq!(rows[1][0].as_str(), Some("Tokyo"));
    assert_eq!(rows[1][1].as_str(), Some("40"));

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
        "room,start,end\nA,2026-01-01 09:00,2026-01-01 10:30\nA,2026-01-01 10:00,2026-01-01 11:00\n",
    )
    .unwrap();

    let mut server = Server::start(&dir.path().join("config"), &[]);
    server.handshake();
    let payload = call_payload(&server.ok_request(
        2,
        "tools/call",
        json!({
            "name": "find_overlaps",
            "arguments": { "path": f.to_string_lossy(), "lane": "room" },
        }),
    ));
    assert_eq!(payload["overlap_count"], 1, "{payload}");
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
    assert!(payload["strength"].as_f64().unwrap() > 0.9, "{payload}");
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

/// A saved DuckDB file over the wire: listed by its path, queried like a
/// server.
#[test]
fn a_saved_duckdb_file_is_listed_and_queried() {
    let dir = fixture_dir();
    let db = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen');",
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
