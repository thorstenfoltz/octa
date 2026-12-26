use octa::data::{CellValue, DataTable};
use octa::formats::FormatReader;
use octa::formats::sqlite_reader::SqliteReader;
use rusqlite::Connection;
use tempfile::NamedTempFile;

fn seed_users_db(path: &std::path::Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, score REAL, active INTEGER);
         INSERT INTO users (name, score, active) VALUES ('Alice', 9.5, 1);
         INSERT INTO users (name, score, active) VALUES ('Bob', 7.0, 0);
         INSERT INTO users (name, score, active) VALUES ('Charlie', 8.25, 1);",
    )
    .unwrap();
}

fn seed_two_table_db(path: &std::path::Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE a (x INTEGER);
         INSERT INTO a VALUES (1), (2);
         CREATE TABLE b (y TEXT);
         INSERT INTO b VALUES ('hello');",
    )
    .unwrap();
}

#[test]
fn test_list_tables() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_two_table_db(f.path());
    let tables = SqliteReader.list_tables(f.path()).unwrap().unwrap();
    let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, vec!["a", "b"]);
}

#[test]
fn test_read_table_populates_db_meta() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let table = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(table.row_count(), 3);
    assert_eq!(table.col_count(), 4);
    let meta = table.db_meta.as_ref().expect("db_meta must be populated");
    assert_eq!(meta.table_name, "users");
    assert_eq!(meta.row_tags.len(), 3);
    assert!(meta.row_tags.iter().all(|t| t.is_some()));
    assert_eq!(meta.original.len(), 3);
    assert_eq!(meta.original_columns, vec!["id", "name", "score", "active"]);
}

#[test]
fn test_read_first_table_when_no_name_given() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_two_table_db(f.path());
    let table = SqliteReader.read_file(f.path()).unwrap();
    assert_eq!(table.db_meta.as_ref().unwrap().table_name, "a");
}

#[test]
fn test_diff_save_update_only_changed_row() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    table.set(0, 1, CellValue::String("Alicia".into()));
    table.apply_edits();
    SqliteReader.write_file(f.path(), &table).unwrap();

    let reloaded = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(reloaded.row_count(), 3);
    assert_eq!(
        reloaded.get(0, 1),
        Some(&CellValue::String("Alicia".into()))
    );
    assert_eq!(reloaded.get(1, 1), Some(&CellValue::String("Bob".into())));
}

#[test]
fn test_diff_save_insert_new_row() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    table.insert_row(table.row_count());
    let new_idx = table.row_count() - 1;
    table.set(new_idx, 1, CellValue::String("Dave".into()));
    table.set(new_idx, 2, CellValue::Float(6.0));
    table.set(new_idx, 3, CellValue::Int(1));
    table.apply_edits();
    SqliteReader.write_file(f.path(), &table).unwrap();

    let reloaded = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(reloaded.row_count(), 4);
    assert_eq!(reloaded.get(3, 1), Some(&CellValue::String("Dave".into())));
    assert_eq!(reloaded.get(3, 2), Some(&CellValue::Float(6.0)));
}

#[test]
fn test_diff_save_delete_row() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    table.delete_row(1);
    SqliteReader.write_file(f.path(), &table).unwrap();

    let reloaded = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(reloaded.row_count(), 2);
    let names: Vec<_> = (0..reloaded.row_count())
        .map(|r| reloaded.get(r, 1).cloned())
        .collect();
    assert_eq!(names[0], Some(CellValue::String("Alice".into())));
    assert_eq!(names[1], Some(CellValue::String("Charlie".into())));
}

#[test]
fn test_save_rejects_schema_change() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    table.columns[1].name = "renamed".into();
    let err = SqliteReader.write_file(f.path(), &table).unwrap_err();
    assert!(err.to_string().to_lowercase().contains("schema"));
}

#[test]
fn test_save_rejects_table_without_db_meta() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    table.db_meta = None;
    let err = SqliteReader.write_file(f.path(), &table).unwrap_err();
    assert!(err.to_string().to_lowercase().contains("database"));
}

#[test]
fn test_unchanged_save_is_noop() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let table = SqliteReader.read_table(f.path(), "users").unwrap();
    SqliteReader.write_file(f.path(), &table).unwrap();
    let reloaded = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(reloaded.row_count(), 3);
    for r in 0..3 {
        for c in 0..4 {
            assert_eq!(reloaded.get(r, c), table.get(r, c), "row {r} col {c}");
        }
    }
}

#[test]
fn test_combined_insert_update_delete() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    // Update Alice
    table.set(0, 2, CellValue::Float(10.0));
    table.apply_edits();
    // Delete Bob
    table.delete_row(1);
    // Insert new row at the end
    table.insert_row(table.row_count());
    let new_idx = table.row_count() - 1;
    table.set(new_idx, 1, CellValue::String("Eve".into()));
    table.set(new_idx, 2, CellValue::Float(5.5));
    table.set(new_idx, 3, CellValue::Int(0));
    table.apply_edits();

    SqliteReader.write_file(f.path(), &table).unwrap();
    let reloaded = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(reloaded.row_count(), 3);
    assert_eq!(reloaded.get(0, 1), Some(&CellValue::String("Alice".into())));
    assert_eq!(reloaded.get(0, 2), Some(&CellValue::Float(10.0)));
    assert_eq!(
        reloaded.get(1, 1),
        Some(&CellValue::String("Charlie".into()))
    );
    assert_eq!(reloaded.get(2, 1), Some(&CellValue::String("Eve".into())));
}

#[test]
fn test_extension_recognition() {
    assert_eq!(SqliteReader.extensions(), &["sqlite", "sqlite3", "db"]);
    assert!(SqliteReader.supports_write());
}

#[test]
fn test_null_values_round_trip() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    let conn = Connection::open(f.path()).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (a TEXT, b INTEGER);
         INSERT INTO t VALUES ('x', NULL);
         INSERT INTO t VALUES (NULL, 7);",
    )
    .unwrap();
    drop(conn);

    let table = SqliteReader.read_table(f.path(), "t").unwrap();
    assert_eq!(table.get(0, 1), Some(&CellValue::Null));
    assert_eq!(table.get(1, 0), Some(&CellValue::Null));

    SqliteReader.write_file(f.path(), &table).unwrap();
    let reloaded = SqliteReader.read_table(f.path(), "t").unwrap();
    assert_eq!(reloaded.get(0, 1), Some(&CellValue::Null));
    assert_eq!(reloaded.get(1, 0), Some(&CellValue::Null));
}

#[test]
fn test_empty_database_read_errors() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    let conn = Connection::open(f.path()).unwrap();
    drop(conn);
    let result = SqliteReader.read_file(f.path());
    assert!(result.is_err());
}

// Sanity check that read_file works through DataTable's existing API.
fn _ensure_datatable_compiles(_t: &DataTable) {}

#[test]
fn a_second_save_does_not_insert_the_new_row_again() {
    // The bug: `write_file` leaves the added row tagged `None`, so every
    // later save INSERTs it again - invisible until the file is reopened.
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut table = SqliteReader.read_table(f.path(), "users").unwrap();
    table.insert_row(table.row_count());
    let new_idx = table.row_count() - 1;
    table.set(new_idx, 1, CellValue::String("Dave".into()));
    table.apply_edits();

    let tags = SqliteReader
        .write_file_retagged(f.path(), &table, false, &Default::default())
        .unwrap()
        .expect("SQLite reports row identity");
    assert!(
        tags.iter().all(|t| t.is_some()),
        "every saved row is tagged"
    );
    table.retag_db_rows(tags);

    // Second save: only a typo fix elsewhere, nothing about Dave.
    table.set(0, 1, CellValue::String("Alicia".into()));
    table.apply_edits();
    SqliteReader.write_file(f.path(), &table).unwrap();

    let reloaded = SqliteReader.read_table(f.path(), "users").unwrap();
    assert_eq!(reloaded.row_count(), 4, "Dave was inserted twice");
    assert_eq!(
        reloaded.get(0, 1),
        Some(&CellValue::String("Alicia".into()))
    );
}

#[test]
fn declared_time_column_reads_as_time() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    let conn = Connection::open(f.path()).unwrap();
    conn.execute_batch(
        "CREATE TABLE shifts (id INTEGER, starts time, note TEXT);
         INSERT INTO shifts VALUES (1, '09:30:00', '09:30:00'), (2, NULL, 'x');",
    )
    .unwrap();
    drop(conn);
    let t = SqliteReader.read_table(f.path(), "shifts").unwrap();
    assert_eq!(t.columns[1].data_type, "Time64(µs)");
    assert_eq!(t.get(0, 1), Some(&CellValue::Time(34_200_000_000_000)));
    assert_eq!(t.get(1, 1), Some(&CellValue::Null));
    assert_eq!(t.columns[2].data_type, "Utf8");
    assert_eq!(t.get(0, 2), Some(&CellValue::String("09:30:00".into())));
}

fn seed(path: &std::path::Path, sql: &str) {
    Connection::open(path).unwrap().execute_batch(sql).unwrap();
}

/// What `sql` gives, each value as SQLite's own literal, so a value that
/// changed its storage class shows.
fn literals(path: &std::path::Path, sql: &str) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Save the way the app does: the writer's tags become the new identity.
fn save_again(path: &std::path::Path, table: &mut DataTable) {
    table.apply_edits();
    let tags = SqliteReader
        .write_file_retagged(path, table, false, &Default::default())
        .unwrap()
        .unwrap();
    table.retag_db_rows(tags);
}

#[test]
fn a_table_without_rowid_opens_and_saves() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed(
        f.path(),
        "CREATE TABLE prices (shop TEXT, item INTEGER, price REAL, PRIMARY KEY (item, shop))
             WITHOUT ROWID;
         INSERT INTO prices VALUES ('a', 1, 1.5), ('a', 2, 2.5), ('b', 1, 3.5), ('b', 2, 4.5);",
    );
    let mut t = SqliteReader.read_table(f.path(), "prices").unwrap();
    assert_eq!(t.row_count(), 4);
    let row = |t: &DataTable, shop: &str, item: i64| {
        (0..t.row_count())
            .find(|&r| {
                t.get(r, 0) == Some(&CellValue::String(shop.into()))
                    && t.get(r, 1) == Some(&CellValue::Int(item))
            })
            .unwrap()
    };
    let changed = row(&t, "a", 1);
    t.set(changed, 2, CellValue::Float(9.5));
    let moved = row(&t, "b", 1);
    t.set(moved, 0, CellValue::String("c".into()));
    t.delete_row(row(&t, "b", 2));
    let new = t.row_count();
    t.insert_row(new);
    for (c, v) in [
        CellValue::String("d".into()),
        CellValue::Int(7),
        CellValue::Float(7.5),
    ]
    .into_iter()
    .enumerate()
    {
        t.set(new, c, v);
    }
    save_again(f.path(), &mut t);
    let all = "SELECT shop || item || ' ' || price FROM prices ORDER BY shop, item";
    assert_eq!(
        literals(f.path(), all),
        ["a1 9.5", "a2 2.5", "c1 3.5", "d7 7.5"]
    );

    // The new key and the new row are both known to the next save.
    let (moved, new) = (row(&t, "c", 1), row(&t, "d", 7));
    t.set(moved, 2, CellValue::Float(0.5));
    t.set(new, 2, CellValue::Float(1.25));
    save_again(f.path(), &mut t);
    assert_eq!(
        literals(f.path(), all),
        ["a1 9.5", "a2 2.5", "c1 0.5", "d7 1.25"]
    );
}

#[test]
fn a_column_called_rowid_is_not_taken_for_the_rows_identity() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed(
        f.path(),
        "CREATE TABLE t (rowid INTEGER, name TEXT);
         INSERT INTO t VALUES (1, 'a'), (1, 'b'), (NULL, 'c');",
    );
    let mut t = SqliteReader.read_table(f.path(), "t").unwrap();
    t.set(0, 1, CellValue::String("changed".into()));
    save_again(f.path(), &mut t);
    assert_eq!(
        literals(f.path(), "SELECT name FROM t ORDER BY _rowid_"),
        ["changed", "b", "c"]
    );
}

#[test]
fn a_changed_integer_key_is_known_to_the_next_save() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut t = SqliteReader.read_table(f.path(), "users").unwrap();
    t.set(0, 0, CellValue::Int(10));
    save_again(f.path(), &mut t);
    t.set(0, 1, CellValue::String("Alicia".into()));
    save_again(f.path(), &mut t);
    assert_eq!(
        literals(f.path(), "SELECT id || name FROM users ORDER BY id"),
        ["2Bob", "3Charlie", "10Alicia"]
    );
}

#[test]
fn a_row_that_is_gone_from_the_file_stops_the_save() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let mut t = SqliteReader.read_table(f.path(), "users").unwrap();
    seed(f.path(), "DELETE FROM users WHERE name = 'Bob'");
    t.set(0, 1, CellValue::String("Alicia".into()));
    t.set(1, 1, CellValue::String("Robert".into()));
    t.apply_edits();
    let err = SqliteReader.write_file(f.path(), &t).unwrap_err();
    assert!(format!("{err:#}").contains("row 2"), "{err:#}");
    assert_eq!(
        literals(f.path(), "SELECT name FROM users ORDER BY id"),
        ["Alice", "Charlie"],
        "nothing is written"
    );
}

#[test]
fn an_edit_leaves_the_other_cells_of_its_row_as_they_were() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed(
        f.path(),
        "CREATE TABLE shifts (name TEXT, starts TIME, odd TEXT, at TIME);
         INSERT INTO shifts VALUES ('a', '9:05', CAST(x'ff41' AS TEXT), '08:00:00.500');",
    );
    let others = "SELECT quote(starts) || quote(at) || typeof(odd) || hex(odd) FROM shifts";
    let before = literals(f.path(), others);
    let mut t = SqliteReader.read_table(f.path(), "shifts").unwrap();
    t.set(0, 0, CellValue::String("b".into()));
    save_again(f.path(), &mut t);
    assert_eq!(literals(f.path(), others), before);
    assert_eq!(literals(f.path(), "SELECT name FROM shifts"), ["b"]);
}

#[test]
fn a_table_whose_name_only_starts_like_sqlites_own_is_listed() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed(
        f.path(),
        "CREATE TABLE sqlitestats (id INTEGER PRIMARY KEY AUTOINCREMENT);
         INSERT INTO sqlitestats DEFAULT VALUES;",
    );
    let names: Vec<String> = SqliteReader
        .list_tables(f.path())
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, ["sqlitestats"]);
}

/// The edit a script makes: the file opened the way every surface but the
/// window opens it, one cell changed, saved with column changes refused.
#[test]
fn a_text_column_of_numbers_does_not_stop_an_edit_beside_it() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed(
        f.path(),
        "CREATE TABLE v (id INTEGER PRIMARY KEY, version TEXT, n INT);
         INSERT INTO v VALUES (1, '1.10', 5), (2, '1.20', 6), (3, '2.0', 7);",
    );
    let mut t = octa::formats::read_table_auto(f.path(), None, u64::MAX).unwrap();
    t.set(0, 2, CellValue::Int(99));
    save_again(f.path(), &mut t);
    let t = SqliteReader.read_table(f.path(), "v").unwrap();
    let version = |r: usize| t.rows[r][1].to_string();
    assert_eq!(
        [version(0), version(1), version(2)],
        ["1.10", "1.20", "2.0"]
    );
    assert_eq!(t.rows[0][2], CellValue::Int(99));
}

/// The save took the row out of the file. Undo brings it back into the tab, and
/// the next save has to add it: it used to look for the row under its old
/// number, find none and refuse, on every try.
#[test]
fn a_deleted_row_undone_after_a_save_is_added_again() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed_users_db(f.path());
    let all = "SELECT id || ' ' || name || ' ' || score FROM users ORDER BY id";
    let before = literals(f.path(), all);
    let mut t = SqliteReader.read_table(f.path(), "users").unwrap();
    t.delete_row(1);
    save_again(f.path(), &mut t);
    assert_eq!(literals(f.path(), all).len(), 2);
    assert!(t.undo());
    save_again(f.path(), &mut t);
    assert_eq!(literals(f.path(), all), before);
}

/// A view asked for by name failed with "no such column: rowid".
#[test]
fn a_view_is_listed_apart_read_and_never_written() {
    let f = NamedTempFile::with_suffix(".sqlite").unwrap();
    seed(
        f.path(),
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, price REAL);
         INSERT INTO items VALUES (1, 'pen', 2.5), (2, 'desk', 90), (3, 'ink', 4);
         CREATE VIEW totals AS SELECT name, price * 2 AS twice, id + 1 AS next, NULL AS none
         FROM items WHERE price < 10 ORDER BY id DESC;",
    );
    let names = |tables: Vec<octa::formats::TableInfo>| -> Vec<String> {
        tables.into_iter().map(|t| t.name).collect()
    };
    assert_eq!(
        names(SqliteReader.list_tables(f.path()).unwrap().unwrap()),
        ["items"]
    );
    let views = SqliteReader.list_views(f.path()).unwrap();
    assert_eq!((views[0].columns.len(), views[0].row_count), (4, None));
    assert_eq!(names(views), ["totals"]);

    let mut t = SqliteReader.read_table(f.path(), "totals").unwrap();
    // In the order its query gives, each expression typed by its values.
    assert_eq!(
        t.rows[0][..3],
        [
            CellValue::String("ink".into()),
            CellValue::Float(8.0),
            CellValue::Int(4)
        ]
    );
    let types: Vec<&str> = t.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["Utf8", "Float64", "Int64", "Utf8"]);

    let before = std::fs::read(f.path()).unwrap();
    t.set(0, 0, CellValue::String("x".into()));
    t.apply_edits();
    let e = SqliteReader.write_file(f.path(), &t).unwrap_err();
    assert!(e.to_string().contains("'totals' is a view"), "{e:#}");
    assert_eq!(std::fs::read(f.path()).unwrap(), before);
}
