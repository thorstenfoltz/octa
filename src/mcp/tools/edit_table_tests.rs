use serde_json::json;

use super::*;

fn ctx() -> ToolContext {
    // Column changes in database files refused, as the setting ships.
    ToolContext::for_mcp(Some(1000), 65536, false, false, vec![], false, 0)
}

fn params(value: Value) -> Params {
    serde_json::from_value(value).unwrap()
}

/// `output_path` used to be dropped without a word, so the source was edited
/// in its place.
#[test]
fn an_output_path_gets_the_edit_and_the_source_stays() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("in.csv");
    let out = dir.path().join("out.csv");
    let before = "id,name\n1,a\n2,b\n";
    std::fs::write(&src, before).unwrap();
    let res = run(
        &ctx(),
        &params(json!({"path": src, "output_path": out,
                       "set": [{"row": 0, "col": "name", "value": "z"}],
                       "delete_rows": [1]})),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&src).unwrap(), before);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "id,name\n1,z\n");
    assert_eq!(res["path"], out.display().to_string());
}

/// A database source written to a plain file: the refusal of column changes
/// guards the database, which is not written to.
#[test]
fn a_database_table_edited_into_a_file_may_lose_a_column() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("app.sqlite");
    let out = dir.path().join("people.csv");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE people (id INTEGER, name TEXT, notes TEXT);
         INSERT INTO people VALUES (1, 'ann', 'x'), (2, 'bob', 'y');",
    )
    .unwrap();
    drop(conn);
    let before = std::fs::read(&db).unwrap();
    run(
        &ctx(),
        &params(json!({"path": db, "table": "people", "output_path": out,
                       "drop_column": ["notes"]})),
    )
    .unwrap();
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "id,name\n1,ann\n2,bob\n"
    );
}
