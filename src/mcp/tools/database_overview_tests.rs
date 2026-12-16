use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::*;
use crate::mcp::tools::run_gate::{RunBook, RunGate};
use octa::db::{DbConnection, DbEngine};

fn ctx_with_shop(dir: &std::path::Path) -> ToolContext {
    let path = dir.join("shop.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER NOT NULL, name VARCHAR);")
        .unwrap();
    let conn = DbConnection::file(
        "s".into(),
        "shop",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    );
    ToolContext::for_mcp(None, 65_536, false, false, vec![conn], false, 0)
}

fn params(confirm: bool) -> Params {
    Params {
        databases: vec![DbPlace {
            connection: "shop".into(),
            catalog: None,
            schemas: vec![],
        }],
        confirm,
        limit: None,
    }
}

#[test]
fn without_confirm_it_only_says_what_it_would_touch() {
    let dir = tempfile::tempdir().unwrap();
    let v = run(&ctx_with_shop(dir.path()), &params(false)).unwrap();
    assert_eq!(v["ran"], false);
    assert_eq!(v["plan"]["tables"], 1);
    assert_eq!(v["plan"]["connections"][0]["connection"], "shop");
    assert!(v.get("tables").is_none());
}

#[test]
fn with_confirm_it_answers_with_both_tables() {
    let dir = tempfile::tempdir().unwrap();
    let v = run(&ctx_with_shop(dir.path()), &params(true)).unwrap();
    assert_eq!(v["ran"], true);
    assert_eq!(v["tables"]["row_count"], 1);
    assert_eq!(v["columns"]["row_count"], 2);
    assert_eq!(v["problems"], serde_json::json!([]));
}

/// In the Assistant the window decides, never `confirm`.
#[test]
fn the_assistant_asks_the_window_whatever_confirm_says() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = ctx_with_shop(dir.path());
    let book = RunBook::default();
    ctx.run_gate = Some(RunGate::new(
        book.clone(),
        Arc::new(AtomicBool::new(false)),
        Arc::new(|| {}),
    ));
    let window = std::thread::spawn(move || {
        loop {
            if book.pending().is_some() {
                book.answer(false);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    let v = run(&ctx, &params(true)).unwrap();
    window.join().unwrap();
    assert_eq!(
        v["ran"], false,
        "Cancel in the window wins over confirm: true"
    );
}

#[test]
fn a_catalog_engine_needs_its_catalog() {
    let mut ctx = ToolContext::for_mcp(None, 65_536, false, false, vec![], false, 0);
    ctx.db_connections.push(DbConnection::file(
        "w".into(),
        "warehouse",
        DbEngine::Snowflake,
        "/nowhere",
        false,
    ));
    let mut p = params(true);
    p.databases[0].connection = "warehouse".into();
    let e = format!("{:#}", run(&ctx, &p).unwrap_err());
    assert!(e.contains("catalog"), "{e}");
}
