use super::*;
use octa::db::{DbConnection, DbEngine};

/// A DuckDB connection with one "ada", and a folder with one more.
fn ctx_and_folder(dir: &std::path::Path) -> (ToolContext, String) {
    let path = dir.join("crm.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE people (name VARCHAR); INSERT INTO people VALUES ('ada'), ('bob');",
        )
        .unwrap();
    let files = dir.join("files");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(files.join("a.csv"), "name\nada\n").unwrap();
    let conn = DbConnection::file(
        "c".into(),
        "crm",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    );
    let ctx = ToolContext::for_mcp(None, 65_536, false, false, vec![conn], false, 0);
    (ctx, files.to_string_lossy().to_string())
}

fn params(folder: &str, confirm: bool) -> Params {
    Params {
        query: "ada".into(),
        mode: super::super::search::Mode::Plain,
        databases: vec![DbPlace {
            connection: "crm".into(),
            catalog: None,
            schemas: vec![],
        }],
        cloud: vec![],
        folders: vec![folder.into()],
        subfolders: false,
        confirm,
        limit: None,
        unlimited: false,
    }
}

#[test]
fn without_confirm_it_answers_with_the_plan() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, folder) = ctx_and_folder(dir.path());
    let v = run(&ctx, &params(&folder, false)).unwrap();
    assert_eq!(v["ran"], false);
    assert_eq!(v["plan"]["tables"], 1);
    assert_eq!(v["plan"]["folders"][0]["files"], 1);
}

#[test]
fn with_confirm_it_finds_the_text_everywhere() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, folder) = ctx_and_folder(dir.path());
    let v = run(&ctx, &params(&folder, true)).unwrap();
    assert_eq!(v["ran"], true);
    assert_eq!(v["hit_count"], 2);
    assert_eq!(v["hits"]["row_count"], 2);
    assert_eq!(v["problems"], serde_json::json!([]));
}

#[test]
fn a_regex_with_databases_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, folder) = ctx_and_folder(dir.path());
    let mut p = params(&folder, true);
    p.mode = super::super::search::Mode::Regex;
    let e = format!("{:#}", run(&ctx, &p).unwrap_err());
    assert!(e.contains("regular expression"), "{e}");
}

/// The Assistant's sandbox admits open files only: a folder is named as
/// not read, and the database is still searched.
#[test]
fn the_sandbox_keeps_local_folders_out() {
    let dir = tempfile::tempdir().unwrap();
    let (mut ctx, folder) = ctx_and_folder(dir.path());
    ctx.restrict_filesystem = true;
    let v = run(&ctx, &params(&folder, true)).unwrap();
    assert_eq!(v["hit_count"], 1);
    let problems = v["problems"].to_string();
    assert!(problems.contains("open in Octa"), "{problems}");
}
