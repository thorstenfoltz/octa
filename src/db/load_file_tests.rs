use super::*;
use crate::db::{DbConnection, DbEngine};

/// A SQLite file as the target: the universal lane, no server needed.
fn target(dir: &Path, table: &str) -> DbCopyEnd {
    let path = dir.join("target.sqlite");
    rusqlite::Connection::open(&path).unwrap();
    DbCopyEnd {
        conn: DbConnection::file(
            "t".into(),
            "t",
            DbEngine::Sqlite,
            &path.to_string_lossy(),
            true,
        ),
        ssh_secret: None,
        catalog: None,
        schema: "main".into(),
        table: table.into(),
    }
}

fn read_back(dir: &Path, sql: &str) -> Vec<Vec<String>> {
    let db = rusqlite::Connection::open(dir.join("target.sqlite")).unwrap();
    let mut stmt = db.prepare(sql).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..n)
            .map(|i| match r.get_ref(i).unwrap() {
                rusqlite::types::ValueRef::Null => "NULL".to_string(),
                rusqlite::types::ValueRef::Integer(v) => v.to_string(),
                rusqlite::types::ValueRef::Real(v) => v.to_string(),
                rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
                rusqlite::types::ValueRef::Blob(_) => "blob".into(),
            })
            .collect())
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

/// A CSV goes in with the types Open gives it: the postcode keeps its zero.
#[test]
fn a_csv_goes_in_with_the_types_open_gives_it() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("places.csv");
    std::fs::write(
        &csv,
        "postcode,city,people\n01067,Dresden,556000\n10115,Berlin,3800000\n",
    )
    .unwrap();
    let report = load_file(
        &csv,
        &target(dir.path(), "places"),
        None,
        DbWriteMode::Create,
        &|_| {},
        &never(),
    )
    .unwrap();
    assert_eq!(report.rows_copied, 2);
    assert!(report.created);
    assert_eq!(
        read_back(
            dir.path(),
            "SELECT postcode, city, people FROM places ORDER BY city"
        ),
        [
            ["10115", "Berlin", "3800000"],
            ["01067", "Dresden", "556000"]
        ]
    );
}

/// A Parquet file bigger than a batch arrives whole and once, the later
/// batches appended to the table the first one made; Append adds to it.
#[test]
fn a_parquet_file_is_written_in_batches_and_every_row_arrives_once() {
    let dir = tempfile::tempdir().unwrap();
    let parquet = dir.path().join("n.parquet");
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT range AS n, 'x' || range AS s FROM range(120001)) TO '{}' (FORMAT parquet)",
            parquet.display()
        ))
        .unwrap();
    let seen = std::sync::Mutex::new(Vec::new());
    let end = target(dir.path(), "n");
    let report = load_file(
        &parquet,
        &end,
        None,
        DbWriteMode::Create,
        &|n| seen.lock().unwrap().push(n),
        &never(),
    )
    .unwrap();
    assert_eq!(report.rows_copied, 120_001);
    assert_eq!(*seen.lock().unwrap(), [50_000, 100_000, 120_001]);
    assert_eq!(
        read_back(
            dir.path(),
            "SELECT count(*), count(DISTINCT n), min(n), max(n) FROM n"
        ),
        [["120001", "120001", "0", "120000"]]
    );
    load_file(&parquet, &end, None, DbWriteMode::Append, &|_| {}, &never()).unwrap();
    assert_eq!(
        read_back(dir.path(), "SELECT count(*) FROM n"),
        [["240002"]]
    );
}

/// An empty file still makes its table, with its columns.
#[test]
fn an_empty_file_still_makes_its_table() {
    let dir = tempfile::tempdir().unwrap();
    let parquet = dir.path().join("e.parquet");
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT 1 AS id, 'a' AS name WHERE false) TO '{}' (FORMAT parquet)",
            parquet.display()
        ))
        .unwrap();
    let report = load_file(
        &parquet,
        &target(dir.path(), "e"),
        None,
        DbWriteMode::Create,
        &|_| {},
        &never(),
    )
    .unwrap();
    assert_eq!(report.rows_copied, 0);
    assert_eq!(
        read_back(
            dir.path(),
            "SELECT name FROM pragma_table_info('e') ORDER BY cid"
        ),
        [["id"], ["name"]]
    );
}

/// A connection without Allow writes is refused before anything is read.
#[test]
fn a_read_only_connection_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut end = target(dir.path(), "t");
    end.conn.allow_writes = false;
    let err = load_file(
        &dir.path().join("missing.csv"),
        &end,
        None,
        DbWriteMode::Create,
        &|_| {},
        &never(),
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("Octa did not send"), "{err:#}");
}

/// Stopped is an outcome with a count, not an error.
#[test]
fn a_stopped_load_says_how_far_it_came() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("a.csv");
    std::fs::write(&csv, "id\n1\n2\n").unwrap();
    let report = load_file(
        &csv,
        &target(dir.path(), "a"),
        None,
        DbWriteMode::Create,
        &|_| {},
        &AtomicBool::new(true),
    )
    .unwrap();
    assert_eq!((report.stopped, report.rows_copied), (true, 0));
}
