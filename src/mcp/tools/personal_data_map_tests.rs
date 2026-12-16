use super::*;
use octa::db::{DbConnection, DbEngine};

#[test]
fn the_map_finds_the_email_columns_and_lists_what_it_checked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crm.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE customers (email VARCHAR); INSERT INTO customers VALUES ('a@b.de'), ('c@d.fr');
             CREATE TABLE orders (id INTEGER);",
        )
        .unwrap();
    let conn = DbConnection::file(
        "c".into(),
        "crm",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    );
    let ctx = ToolContext::for_mcp(None, 65_536, false, false, vec![conn], false, 0);
    let p = Params {
        databases: vec![DbPlace {
            connection: "crm".into(),
            catalog: None,
            schemas: vec![],
        }],
        cloud: vec![],
        folders: vec![],
        subfolders: false,
        sample_rows: Some(0),
        confirm: true,
        limit: None,
    };
    let v = run(&ctx, &p).unwrap();
    assert_eq!(v["ran"], true);
    assert_eq!(v["findings"]["row_count"], 1);
    assert_eq!(v["checked"]["row_count"], 2);
    assert!(v["note"].as_str().unwrap().contains("column name only"));
}
