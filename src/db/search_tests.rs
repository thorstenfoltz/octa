use super::*;
use crate::data::SearchMode;
use crate::db::{DbConnection, DbConnector};

fn find(text: &str, mode: SearchMode) -> Find {
    Find {
        text: text.into(),
        mode,
    }
}

fn shop() -> (tempfile::TempDir, Box<dyn DbConnector>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER, name VARCHAR);
             INSERT INTO items VALUES (1, 'Ada'), (2, 'o''hara'), (12, 'bob');",
        )
        .unwrap();
    let conn = DbConnection::file(
        "shop".into(),
        "shop",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    );
    let c = crate::db::connect(&conn, None, None).unwrap();
    (dir, c)
}

fn cols() -> Vec<String> {
    vec!["id".into(), "name".into()]
}

fn count(c: &mut Box<dyn DbConnector>, f: &Find, limit: usize) -> usize {
    let sql = search_sql(DbEngine::DuckDb, None, "main", "items", &cols(), f, limit).unwrap();
    c.query(&sql).unwrap().row_count()
}

/// Plain text is found in any column, numbers included, ignoring case.
#[test]
fn plain_text_is_found_in_any_column() {
    let (_dir, mut c) = shop();
    assert_eq!(count(&mut c, &find("ada", SearchMode::Plain), 100), 1);
    assert_eq!(
        count(&mut c, &find("2", SearchMode::Plain), 100),
        2,
        "2 and 12"
    );
}

#[test]
fn a_wildcard_matches_anywhere_and_the_limit_holds() {
    let (_dir, mut c) = shop();
    assert_eq!(count(&mut c, &find("o*a", SearchMode::Wildcard), 100), 1);
    assert_eq!(count(&mut c, &find("a", SearchMode::Plain), 1), 1);
}

#[test]
fn no_statement_for_a_regex_a_local_engine_or_no_columns() {
    let plain = find("a", SearchMode::Plain);
    assert!(
        search_sql(
            DbEngine::DuckDb,
            None,
            "main",
            "items",
            &cols(),
            &find("a.", SearchMode::Regex),
            9
        )
        .is_none()
    );
    assert!(search_sql(DbEngine::Sqlite, None, "main", "items", &cols(), &plain, 9).is_none());
    assert!(search_sql(DbEngine::DuckDb, None, "main", "items", &[], &plain, 9).is_none());
}
