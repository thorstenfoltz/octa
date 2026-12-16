//! A whole Database overview over two saved file connections, as every
//! surface runs it: plan, then run, then the two tables.

use std::sync::atomic::AtomicBool;

use octa::data::CellValue;
use octa::data::sources::{CancelSlot, DbPick, Status, Work, plan_databases};
use octa::db::overview::{self, COLUMN_COLUMNS, TABLE_COLUMNS};
use octa::db::{DbConnection, DbConnector, DbEngine};

fn connect(c: &DbConnection) -> anyhow::Result<Box<dyn DbConnector>> {
    octa::db::connect(c, None, None)
}

fn cell<'a>(t: &'a octa::data::DataTable, row: usize, name: &str) -> &'a CellValue {
    let col = t.columns.iter().position(|c| c.name == name).unwrap();
    &t.rows[row][col]
}

fn row_of(t: &octa::data::DataTable, table: &str) -> usize {
    (0..t.rows.len())
        .find(|&r| *cell(t, r, "table") == CellValue::String(table.into()))
        .unwrap_or_else(|| panic!("{table} missing"))
}

#[test]
fn an_overview_of_two_file_databases() {
    let dir = tempfile::tempdir().unwrap();
    let duck = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&duck)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER NOT NULL, name VARCHAR, price DOUBLE);
             INSERT INTO items VALUES (1, 'pen', 1.5), (2, 'ink', 4.0);
             CREATE VIEW cheap AS SELECT * FROM items WHERE price < 2;",
        )
        .unwrap();
    let lite = dir.path().join("crm.sqlite");
    rusqlite::Connection::open(&lite)
        .unwrap()
        .execute_batch("CREATE TABLE people (id INTEGER NOT NULL, mail TEXT);")
        .unwrap();
    let shop = DbConnection::file(
        "a".into(),
        "shop",
        DbEngine::DuckDb,
        &duck.to_string_lossy(),
        false,
    );
    let crm = DbConnection::file(
        "b".into(),
        "crm",
        DbEngine::Sqlite,
        &lite.to_string_lossy(),
        false,
    );
    let picks = [
        DbPick {
            conn: shop,
            catalog: None,
            schemas: vec!["main".into()],
        },
        DbPick {
            conn: crm,
            catalog: None,
            schemas: vec![],
        },
    ];
    let cancel = AtomicBool::new(false);
    let plan = plan_databases(Work::Overview, &picks, &connect, &cancel).unwrap();
    let out = overview::run(
        &plan,
        &connect,
        &|_, _, _| {},
        &cancel,
        &CancelSlot::default(),
    );

    assert!(
        out.outcomes.iter().all(|o| o.status == Status::Done),
        "{:?}",
        out.outcomes
    );
    assert!(!out.cut);
    let names: Vec<&str> = out.tables.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, TABLE_COLUMNS.map(|(n, _)| n));

    let t = &out.tables;
    let items = row_of(t, "items");
    assert_eq!(
        *cell(t, items, "connection"),
        CellValue::String("shop".into())
    );
    assert_eq!(*cell(t, items, "catalog"), CellValue::Null);
    assert_eq!(*cell(t, items, "kind"), CellValue::String("table".into()));
    assert_eq!(*cell(t, items, "rows"), CellValue::Int(2));
    assert_eq!(*cell(t, items, "rows_exact"), CellValue::Bool(false));
    assert_eq!(*cell(t, items, "columns"), CellValue::Int(3));
    let cheap = row_of(t, "cheap");
    assert_eq!(*cell(t, cheap, "kind"), CellValue::String("view".into()));
    assert_eq!(*cell(t, cheap, "rows"), CellValue::Null);
    assert_eq!(*cell(t, cheap, "rows_exact"), CellValue::Null);
    let people = row_of(t, "people");
    assert_eq!(
        *cell(t, people, "connection"),
        CellValue::String("crm".into())
    );
    assert_eq!(
        *cell(t, people, "rows"),
        CellValue::Null,
        "SQLite keeps no count"
    );

    let c = &out.columns;
    let names: Vec<&str> = c.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, COLUMN_COLUMNS.map(|(n, _)| n));
    let id = (0..c.rows.len())
        .find(|&r| {
            *cell(c, r, "table") == CellValue::String("items".into())
                && *cell(c, r, "column") == CellValue::String("id".into())
        })
        .unwrap();
    assert_eq!(*cell(c, id, "position"), CellValue::Int(1));
    assert_eq!(*cell(c, id, "nullable"), CellValue::Bool(false));
    let price = (0..c.rows.len())
        .find(|&r| *cell(c, r, "column") == CellValue::String("price".into()))
        .unwrap();
    assert_eq!(*cell(c, price, "position"), CellValue::Int(3));
    assert_eq!(*cell(c, price, "nullable"), CellValue::Bool(true));
}

/// The SQLite file goes away between the plan and the run (SQLite refuses to
/// open a missing file): its schema fails with the reason, the DuckDB file is
/// still read.
#[test]
fn a_place_that_fails_is_reported_and_the_rest_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let duck = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&duck)
        .unwrap()
        .execute_batch("CREATE TABLE items (id INTEGER);")
        .unwrap();
    let lite = dir.path().join("crm.sqlite");
    rusqlite::Connection::open(&lite)
        .unwrap()
        .execute_batch("CREATE TABLE people (id INTEGER);")
        .unwrap();
    let shop = DbConnection::file(
        "a".into(),
        "shop",
        DbEngine::DuckDb,
        &duck.to_string_lossy(),
        false,
    );
    let crm = DbConnection::file(
        "b".into(),
        "crm",
        DbEngine::Sqlite,
        &lite.to_string_lossy(),
        false,
    );
    let picks = [
        DbPick {
            conn: shop,
            catalog: None,
            schemas: vec![],
        },
        DbPick {
            conn: crm,
            catalog: None,
            schemas: vec![],
        },
    ];
    let cancel = AtomicBool::new(false);
    let plan = plan_databases(Work::Overview, &picks, &connect, &cancel).unwrap();
    std::fs::remove_file(&lite).unwrap();
    let out = overview::run(
        &plan,
        &connect,
        &|_, _, _| {},
        &cancel,
        &CancelSlot::default(),
    );
    assert_eq!(out.tables.rows.len(), 1, "only shop's items");
    let crm = out.outcomes.iter().find(|o| o.connection == "crm").unwrap();
    assert!(
        matches!(&crm.status, Status::Failed(e) if !e.is_empty()),
        "{crm:?}"
    );
    let shop = out
        .outcomes
        .iter()
        .find(|o| o.connection == "shop")
        .unwrap();
    assert_eq!(shop.status, Status::Done);
    let problems = out.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("crm main could not be read."),
        "{problems:?}"
    );
}
