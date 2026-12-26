use duckdb::Connection;
use octa::data::CellValue;
use octa::formats::FormatReader;
use octa::formats::duckdb_reader::DuckDbReader;
use tempfile::TempDir;

fn fresh_db_path(dir: &TempDir, name: &str) -> std::path::PathBuf {
    let p = dir.path().join(name);
    if p.exists() {
        std::fs::remove_file(&p).unwrap();
    }
    p
}

fn seed_users_db(path: &std::path::Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE users (id INTEGER, name VARCHAR, score DOUBLE, active BOOLEAN);
         INSERT INTO users VALUES (1, 'Alice', 9.5, TRUE);
         INSERT INTO users VALUES (2, 'Bob', 7.0, FALSE);
         INSERT INTO users VALUES (3, 'Charlie', 8.25, TRUE);",
    )
    .unwrap();
}

fn seed_two_table_db(path: &std::path::Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE alpha (x INTEGER);
         INSERT INTO alpha VALUES (1), (2);
         CREATE TABLE beta (y VARCHAR);
         INSERT INTO beta VALUES ('hi');",
    )
    .unwrap();
}

#[test]
fn test_list_tables() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "two.duckdb");
    seed_two_table_db(&path);
    let tables = DuckDbReader.list_tables(&path).unwrap().unwrap();
    let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "beta"]);
}

#[test]
fn test_read_table_populates_db_meta() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let table = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(table.row_count(), 3);
    assert_eq!(table.col_count(), 4);
    let meta = table.db_meta.as_ref().expect("db_meta must be populated");
    assert_eq!(meta.table_name, "users");
    assert_eq!(meta.row_tags.len(), 3);
    assert!(meta.row_tags.iter().all(|t| t.is_some()));
    // synthetic id column must be hidden from user-visible schema
    assert_eq!(meta.original_columns, vec!["id", "name", "score", "active"]);
    assert!(table.columns.iter().all(|c| c.name != "__octa_row_id"));
}

#[test]
fn test_timestamp_and_date_columns_are_formatted() {
    // Regression: the reader used to dump the raw epoch integer as the cell
    // text (e.g. "1769975775172766") instead of a readable datetime. A
    // TIMESTAMP must come back as a DateTime string and a DATE as a Date
    // string, not as raw numbers.
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "temporal.duckdb");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (ts TIMESTAMP, d DATE);
         INSERT INTO t VALUES (TIMESTAMP '2026-02-01 19:56:15.172766', DATE '2026-02-01');",
    )
    .unwrap();
    drop(conn);

    let table = DuckDbReader.read_table(&path, "t").unwrap();
    match table.get(0, 0) {
        Some(CellValue::DateTime(s)) => {
            assert!(
                s.starts_with("2026-02-01 19:56:15"),
                "timestamp should be a formatted datetime, got {s:?}"
            );
            assert!(
                !s.chars().all(|c| c.is_ascii_digit()),
                "timestamp must not be a raw integer string, got {s:?}"
            );
        }
        other => panic!("expected DateTime cell, got {other:?}"),
    }
    match table.get(0, 1) {
        Some(CellValue::Date(s)) => assert_eq!(s, "2026-02-01"),
        other => panic!("expected Date cell, got {other:?}"),
    }
}

#[test]
fn test_read_first_table_when_no_name_given() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "two.duckdb");
    seed_two_table_db(&path);
    let table = DuckDbReader.read_file(&path).unwrap();
    assert_eq!(table.db_meta.as_ref().unwrap().table_name, "alpha");
}

#[test]
fn test_diff_save_update_only_changed_row() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.set(0, 1, CellValue::String("Alicia".into()));
    table.apply_edits();
    DuckDbReader.write_file(&path, &table).unwrap();

    let reloaded = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(reloaded.row_count(), 3);
    assert_eq!(
        reloaded.get(0, 1),
        Some(&CellValue::String("Alicia".into()))
    );
    assert_eq!(reloaded.get(1, 1), Some(&CellValue::String("Bob".into())));
}

#[test]
fn test_diff_save_insert_new_row() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.insert_row(table.row_count());
    let new_idx = table.row_count() - 1;
    table.set(new_idx, 0, CellValue::Int(4));
    table.set(new_idx, 1, CellValue::String("Dave".into()));
    table.set(new_idx, 2, CellValue::Float(6.0));
    table.set(new_idx, 3, CellValue::Bool(true));
    table.apply_edits();
    DuckDbReader.write_file(&path, &table).unwrap();

    let reloaded = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(reloaded.row_count(), 4);
    assert_eq!(reloaded.get(3, 1), Some(&CellValue::String("Dave".into())));
    assert_eq!(reloaded.get(3, 2), Some(&CellValue::Float(6.0)));
}

#[test]
fn test_diff_save_delete_row() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.delete_row(1);
    DuckDbReader.write_file(&path, &table).unwrap();

    let reloaded = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(reloaded.row_count(), 2);
    let names: Vec<_> = (0..reloaded.row_count())
        .map(|r| reloaded.get(r, 1).cloned())
        .collect();
    assert_eq!(names[0], Some(CellValue::String("Alice".into())));
    assert_eq!(names[1], Some(CellValue::String("Charlie".into())));
}

#[test]
fn test_save_rejects_schema_change() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.columns[1].name = "renamed".into();
    let err = DuckDbReader.write_file(&path, &table).unwrap_err();
    assert!(err.to_string().to_lowercase().contains("schema"));
}

#[test]
fn test_save_rejects_table_without_db_meta() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.db_meta = None;
    let err = DuckDbReader.write_file(&path, &table).unwrap_err();
    assert!(err.to_string().to_lowercase().contains("database"));
}

#[test]
fn test_combined_insert_update_delete() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.set(0, 2, CellValue::Float(10.0));
    table.apply_edits();
    table.delete_row(1);
    table.insert_row(table.row_count());
    let new_idx = table.row_count() - 1;
    table.set(new_idx, 0, CellValue::Int(5));
    table.set(new_idx, 1, CellValue::String("Eve".into()));
    table.set(new_idx, 2, CellValue::Float(5.5));
    table.set(new_idx, 3, CellValue::Bool(false));
    table.apply_edits();

    DuckDbReader.write_file(&path, &table).unwrap();
    let reloaded = DuckDbReader.read_table(&path, "users").unwrap();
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
    assert_eq!(DuckDbReader.extensions(), &["duckdb", "ddb"]);
    assert!(DuckDbReader.supports_write());
}

/// The synthetic id column appears on SAVE only. Reading must never mutate
/// the file: users export a result to .duckdb, open it once in Octa, and
/// other tools must not suddenly see an `__octa_row_id` counter column.
#[test]
fn test_synthetic_row_id_added_on_save_not_on_read() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);

    let row_id_count = |path: &std::path::Path| -> i64 {
        let conn = Connection::open(path).unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM information_schema.columns \
             WHERE table_name='users' AND column_name='__octa_row_id'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };

    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(row_id_count(&path), 0, "reading must not mutate the file");

    // A save materialises the id column (diff-saves need row identity), and
    // the edit lands on the right row even though the tags were collected
    // before the column existed (backfill = rowid keeps them aligned).
    table.set(1, 1, CellValue::String("Edited".into()));
    table.apply_edits();
    DuckDbReader.write_file(&path, &table).unwrap();
    assert_eq!(row_id_count(&path), 1, "save materialises the id column");
    let reloaded = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(
        reloaded.get(1, 1),
        Some(&CellValue::String("Edited".into()))
    );
    assert_eq!(reloaded.get(0, 1), table.get(0, 1), "other rows untouched");
}

/// A program that appends to a table Octa saved before does not know the
/// hidden id column, so its rows have none. The table must still open, and a
/// save must reach each row it meant to, the appended ones included.
#[test]
fn rows_appended_without_an_octa_row_id_open_and_save() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    table.set(0, 1, CellValue::String("Alicia".into()));
    table.apply_edits();
    DuckDbReader.write_file(&path, &table).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO users (id, name, score, active)
             VALUES (4, 'Dora', 6.0, TRUE), (5, 'Eve', 5.5, FALSE);",
        )
        .unwrap();

    let mut table = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(table.row_count(), 5);
    table.set(1, 1, CellValue::String("Bobby".into()));
    table.set(3, 1, CellValue::String("Dorothy".into()));
    table.apply_edits();
    table.delete_row(4);
    DuckDbReader.write_file(&path, &table).unwrap();

    assert_eq!(
        text_rows(&path, "SELECT name FROM users ORDER BY id"),
        [["Alicia"], ["Bobby"], ["Charlie"], ["Dorothy"]]
            .map(|r| r.map(String::from).to_vec())
            .to_vec()
    );
    assert_eq!(
        text_rows(
            &path,
            "SELECT CAST(COUNT(__octa_row_id) AS VARCHAR), \
             CAST(COUNT(DISTINCT __octa_row_id) AS VARCHAR) FROM users"
        ),
        vec![vec!["4".to_string(), "4".to_string()]],
        "the save gave the appended rows ids of their own"
    );
}

#[test]
fn test_unchanged_save_preserves_data() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "users.duckdb");
    seed_users_db(&path);
    let table = DuckDbReader.read_table(&path, "users").unwrap();
    DuckDbReader.write_file(&path, &table).unwrap();
    let reloaded = DuckDbReader.read_table(&path, "users").unwrap();
    assert_eq!(reloaded.row_count(), 3);
    for r in 0..3 {
        for c in 0..4 {
            assert_eq!(reloaded.get(r, c), table.get(r, c), "row {r} col {c}");
        }
    }
}

#[test]
fn times_and_intervals_round_trip_through_a_duckdb_file() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "times.duckdb");
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t (a TIME, b INTERVAL);
             INSERT INTO t VALUES ('14:30:00.25', INTERVAL '30 hours 15 minutes');",
        )
        .unwrap();
    let mut table = DuckDbReader.read_table(&path, "t").unwrap();
    let ns = |h: i64, m: i64| (h * 3600 + m * 60) * 1_000_000_000;
    assert_eq!(table.rows[0][0], CellValue::Time(ns(14, 30) + 250_000_000));
    assert_eq!(table.rows[0][1], CellValue::Duration(ns(30, 15)));
    table.rows[0][0] = CellValue::Time(ns(8, 5));
    table.rows[0][1] = CellValue::Duration(-ns(1, 0));
    DuckDbReader.write_file(&path, &table).unwrap();
    let back = DuckDbReader.read_table(&path, "t").unwrap();
    assert_eq!(back.rows[0][0], CellValue::Time(ns(8, 5)));
    assert_eq!(back.rows[0][1], CellValue::Duration(-ns(1, 0)));
}

// ---- INTERVAL / TIME / TIME_NS survive a save --------------------------------

fn text_rows(path: &std::path::Path, sql: &str) -> Vec<Vec<String>> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    let mut rows = stmt.query([]).unwrap();
    let mut out = Vec::new();
    while let Some(r) = rows.next().unwrap() {
        let n = r.as_ref().column_count();
        out.push(
            (0..n)
                .map(|i| r.get::<_, Option<String>>(i).unwrap().unwrap_or_default())
                .collect(),
        );
    }
    out
}

fn seed_month_interval_db(path: &std::path::Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t (id INTEGER, label VARCHAR, i INTERVAL, tm TIME);
             INSERT INTO t VALUES (1, 'a', INTERVAL '1 month', '14:30:00'),
               (2, 'b', INTERVAL '25 hours', '00:00:00.5'),
               (3, 'c', INTERVAL '1 day', NULL);",
        )
        .unwrap();
}

fn save_edit_label(path: &std::path::Path, allow: bool) {
    let mut table = DuckDbReader.read_table(path, "t").unwrap();
    table.set(1, 1, CellValue::String("B2".into()));
    table.apply_edits();
    DuckDbReader
        .write_file_schema_aware(path, &table, allow, &Default::default())
        .unwrap();
}

fn assert_month_interval_survives(allow: bool) {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "m.duckdb");
    seed_month_interval_db(&path);
    let q = "SELECT CAST(i AS VARCHAR), CAST(tm AS VARCHAR) FROM t ORDER BY id";
    let before = text_rows(&path, q);
    save_edit_label(&path, allow);
    assert_eq!(text_rows(&path, q), before);
    assert_eq!(
        text_rows(&path, "SELECT typeof(i), typeof(tm) FROM t LIMIT 1"),
        vec![vec!["INTERVAL".to_string(), "TIME".to_string()]]
    );
    assert_eq!(
        text_rows(&path, "SELECT label FROM t WHERE id = 2"),
        vec![vec!["B2".to_string()]]
    );
}

#[test]
fn a_month_interval_column_survives_an_unrelated_edit() {
    assert_month_interval_survives(true);
}

#[test]
fn a_month_interval_column_survives_an_unrelated_edit_with_write_protection() {
    assert_month_interval_survives(false);
}

#[test]
fn an_interval_without_months_keeps_its_day_part_after_an_edit() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "d.duckdb");
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t (id INTEGER, label VARCHAR, i INTERVAL);
             INSERT INTO t VALUES (1, 'a', INTERVAL '1 day'), (2, 'b', INTERVAL '24 hours');",
        )
        .unwrap();
    let mut table = DuckDbReader.read_table(&path, "t").unwrap();
    assert!(table.columns[2].data_type.starts_with("Duration"));
    table.set(0, 1, CellValue::String("x".into()));
    table.set(1, 1, CellValue::String("y".into()));
    table.apply_edits();
    DuckDbReader
        .write_file_schema_aware(&path, &table, false, &Default::default())
        .unwrap();
    assert_eq!(
        text_rows(&path, "SELECT CAST(i AS VARCHAR) FROM t ORDER BY id"),
        vec![vec!["1 day".to_string()], vec!["24:00:00".to_string()]]
    );
}

#[test]
fn editing_a_month_interval_cell_writes_it_back() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "e.duckdb");
    seed_month_interval_db(&path);
    let mut table = DuckDbReader.read_table(&path, "t").unwrap();
    table.set(0, 2, CellValue::String("2 months 3 days".into()));
    table.apply_edits();
    DuckDbReader
        .write_file_schema_aware(&path, &table, false, &Default::default())
        .unwrap();
    assert_eq!(
        text_rows(&path, "SELECT CAST(i AS VARCHAR) FROM t WHERE id = 1"),
        vec![vec!["2 months 3 days".to_string()]]
    );
}

#[test]
fn month_interval_text_is_what_duckdb_prints() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "p.duckdb");
    let vals = [
        "INTERVAL '1 month'",
        "INTERVAL '14 months'",
        "INTERVAL '1 year 2 months'",
        "INTERVAL '2 months 3 days 04:00:00'",
        "INTERVAL '-1 month -2 days'",
        "INTERVAL '1 month 00:00:00.5'",
        "INTERVAL '12 months'",
        "INTERVAL '1 month -03:00:00'",
    ];
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE t (id INTEGER, i INTERVAL)")
        .unwrap();
    for (n, v) in vals.iter().enumerate() {
        conn.execute_batch(&format!("INSERT INTO t VALUES ({n}, {v})"))
            .unwrap();
    }
    drop(conn);
    let expected = text_rows(&path, "SELECT CAST(i AS VARCHAR) FROM t ORDER BY id");
    let table = DuckDbReader.read_table(&path, "t").unwrap();
    let got: Vec<String> = (0..vals.len())
        .map(|r| table.get(r, 1).unwrap().to_string())
        .collect();
    let want: Vec<String> = expected.into_iter().map(|r| r[0].clone()).collect();
    assert_eq!(got, want);
}

#[test]
fn a_time_ns_value_keeps_its_nanoseconds() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "n.duckdb");
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t (id INTEGER, label VARCHAR, tm TIME_NS);
             INSERT INTO t VALUES (1, 'a', '14:30:00.123456789'), (2, 'b', '01:00:00.000000001');",
        )
        .unwrap();
    let q = "SELECT CAST(tm AS VARCHAR) FROM t ORDER BY id";
    let before = text_rows(&path, q);
    let mut table = DuckDbReader.read_table(&path, "t").unwrap();
    table.set(0, 1, CellValue::String("x".into()));
    table.apply_edits();
    DuckDbReader
        .write_file_schema_aware(&path, &table, false, &Default::default())
        .unwrap();
    assert_eq!(text_rows(&path, q), before);
    // Editing the cell itself keeps nanoseconds too.
    let mut table = DuckDbReader.read_table(&path, "t").unwrap();
    table.set(1, 2, CellValue::String("01:00:00.000000007".into()));
    table.apply_edits();
    DuckDbReader
        .write_file_schema_aware(&path, &table, false, &Default::default())
        .unwrap();
    assert_eq!(
        text_rows(
            &path,
            "SELECT CAST(tm AS VARCHAR), typeof(tm) FROM t WHERE id = 2"
        ),
        vec![vec![
            "01:00:00.000000007".to_string(),
            "TIME_NS".to_string()
        ]]
    );
}

/// A table or schema whose name holds a dot: the picker hands over
/// `sales.2026`, which `read_table` used to split into schema `sales`,
/// table `2026`, and fail.
#[test]
fn test_read_table_with_a_dot_in_its_name() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "dotted.duckdb");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE \"sales.2026\" (x INTEGER);
             INSERT INTO \"sales.2026\" VALUES (1), (2), (3);
             CREATE SCHEMA crm;
             CREATE TABLE crm.people (n VARCHAR);
             INSERT INTO crm.people VALUES ('a');
             CREATE SCHEMA \"eu.west\";
             CREATE TABLE \"eu.west\".orders (n INTEGER);
             INSERT INTO \"eu.west\".orders VALUES (5), (6);",
        )
        .unwrap();
    }
    let tables = DuckDbReader.list_tables(&path).unwrap().unwrap();
    let dotted = tables.iter().find(|t| t.name == "sales.2026").unwrap();
    let table = DuckDbReader
        .read_table(&path, &dotted.qualified_name())
        .unwrap();
    assert_eq!(table.row_count(), 3);
    // A real schema-qualified name still reads its schema.
    let people = DuckDbReader.read_table(&path, "crm.people").unwrap();
    assert_eq!(people.row_count(), 1);
    // A schema whose name holds a dot: splitting on the first `.` read
    // schema `eu`, table `west.orders`.
    let orders = tables.iter().find(|t| t.name == "orders").unwrap();
    let table = DuckDbReader
        .read_table(&path, &orders.qualified_name())
        .unwrap();
    assert_eq!(table.row_count(), 2);
}

/// Reading a name that is not there must not leave an empty database behind:
/// `Connection::open` creates a missing file, so `--schema typo.duckdb` (or an
/// agent's `read_table`) made one and then said it held no tables.
#[test]
fn reading_a_missing_file_creates_nothing() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("typo.duckdb");
    let reader = DuckDbReader;

    let err = reader.read_file(&path).unwrap_err();
    assert!(format!("{err:#}").contains("does not exist"), "{err:#}");
    assert!(reader.list_tables(&path).is_err());
    assert!(reader.read_table(&path, "t").is_err());
    assert!(!path.exists(), "a read created {}", path.display());
}

#[test]
fn a_column_called_rowid_is_not_taken_for_the_rows_identity() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "rowid.duckdb");
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t (rowid INTEGER, name TEXT);
             INSERT INTO t VALUES (1, 'a'), (1, 'b'), (NULL, 'c');",
        )
        .unwrap();
    let mut t = DuckDbReader.read_table(&path, "t").unwrap();
    assert_eq!(t.row_count(), 3);
    t.set(0, 1, CellValue::String("changed".into()));
    t.apply_edits();
    DuckDbReader.write_file(&path, &t).unwrap();
    assert_eq!(
        text_rows(&path, "SELECT name FROM t ORDER BY 1"),
        [["b"], ["c"], ["changed"]]
    );
}

#[test]
fn a_row_that_is_gone_from_the_file_stops_the_save() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "gone.duckdb");
    seed_users_db(&path);
    let mut t = DuckDbReader.read_table(&path, "users").unwrap();
    t.set(0, 1, CellValue::String("First".into()));
    t.apply_edits();
    DuckDbReader.write_file(&path, &t).unwrap();

    let mut t = DuckDbReader.read_table(&path, "users").unwrap();
    let name = t.get(1, 1).unwrap().to_string();
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM users WHERE name = ?", [&name])
        .unwrap();
    t.set(1, 1, CellValue::String("Robert".into()));
    t.apply_edits();
    let err = DuckDbReader.write_file(&path, &t).unwrap_err();
    assert!(format!("{err:#}").contains("row 2"), "{err:#}");
}

/// A `TIMESTAMP_NS` was read as microseconds, so a Parquet copy of the table
/// lost the last three digits, and a nanosecond column went into a new DuckDB
/// file without them.
#[test]
fn nanoseconds_go_into_a_duckdb_file_and_out_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.duckdb");
    let conn = duckdb::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE t (seen TIMESTAMP_NS); INSERT INTO t VALUES ('2024-07-01 09:00:00.123456789')",
    )
    .unwrap();
    drop(conn);
    let t = DuckDbReader.read_table(&path, "t").unwrap();
    assert!(octa::data::counts_nanoseconds(&t.columns[0].data_type));
    let copy = dir.path().join("copy.parquet");
    let parquet = octa::formats::FormatRegistry::new();
    parquet
        .reader_for_path(&copy)
        .unwrap()
        .write_file(&copy, &t)
        .unwrap();
    let back = octa::formats::read_table_auto(&copy, None, u64::MAX).unwrap();
    assert_eq!(back.rows[0][0].to_string(), "2024-07-01 09:00:00.123456789");
}

/// The driver hands these three over as something else: a `TIMETZ` without its
/// offset, a `BIT` and a `BIGNUM` as the bytes they are stored in. A cell edited
/// in Octa then went back as a value the file never held.
#[test]
fn a_zoned_time_a_bit_string_and_a_bignum_are_read_as_written() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "odd.duckdb");
    let big = "-123456789012345678901234567890123456789012";
    Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "CREATE TABLE t (id INTEGER, tz TIMETZ, bits BIT, big BIGNUM, many BIT[],
                 st STRUCT(\"bit\" INTEGER, clock TIMETZ));
             INSERT INTO t VALUES
                 (1, '10:00:00.5+05:30', '00101', {big}, ['11', '0'], {{'bit': 1, 'clock': '08:00:00-03'}}),
                 (2, NULL, NULL, NULL, NULL, NULL);"
        ))
        .unwrap();
    let mut table = DuckDbReader.read_table(&path, "t").unwrap();
    let shown: Vec<String> = table.rows[0].iter().map(ToString::to_string).collect();
    assert_eq!(
        shown,
        [
            "1",
            "10:00:00.5+05:30",
            "00101",
            big,
            "[11, 0]",
            "{'bit': 1, 'clock': '08:00:00-03'}",
        ]
    );
    assert!(table.rows[1][1..].iter().all(|c| *c == CellValue::Null));

    // An edit of each goes into the file as that value, in the column's own type.
    for (col, text) in [(1, "11:15:00+01"), (2, "1110"), (3, "42"), (4, "[101]")] {
        table.set(1, col, CellValue::String(text.into()));
    }
    table.apply_edits();
    DuckDbReader
        .write_file_schema_aware(&path, &table, false, &Default::default())
        .unwrap();
    let all = "SELECT tz::VARCHAR, bits::VARCHAR, big::VARCHAR, many::VARCHAR, typeof(tz), \
               typeof(bits), typeof(big), typeof(many) FROM t ORDER BY id";
    let types = ["TIME WITH TIME ZONE", "BIT", "BIGNUM", "BIT[]"];
    assert_eq!(
        text_rows(&path, all),
        [
            [&["10:00:00.5+05:30", "00101", big, "[11, 0]"][..], &types].concat(),
            [&["11:15:00+01", "1110", "42", "[101]"][..], &types].concat(),
        ]
    );
}

/// As `a_deleted_row_undone_after_a_save_is_added_again` for SQLite.
#[test]
fn a_deleted_row_undone_after_a_save_is_added_again() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "undo_after_save.duckdb");
    seed_users_db(&path);
    let mut t = DuckDbReader.read_table(&path, "users").unwrap();
    let before = t.rows.clone();
    let save = |t: &mut octa::data::DataTable| {
        t.apply_edits();
        let tags = DuckDbReader
            .write_file_retagged(&path, t, false, &Default::default())
            .unwrap()
            .unwrap();
        t.retag_db_rows(tags);
    };
    t.delete_row(1);
    save(&mut t);
    assert!(t.undo());
    save(&mut t);
    let mut after = DuckDbReader.read_table(&path, "users").unwrap().rows;
    after.sort_by_key(|r| r[0].to_string());
    assert_eq!(after, before);
}

/// A view asked for by name failed with "column rowid not found". A view over
/// a table Octa saved carries its row number, which stays out of sight.
#[test]
fn a_view_is_listed_apart_read_and_never_written() {
    let dir = TempDir::new().unwrap();
    let path = fresh_db_path(&dir, "views.duckdb");
    seed_users_db(&path);
    let mut users = DuckDbReader.read_table(&path, "users").unwrap();
    users.set(0, 1, CellValue::String("Ann".into()));
    users.apply_edits();
    DuckDbReader.write_file(&path, &users).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE SCHEMA an;
             CREATE VIEW everyone AS SELECT * FROM users ORDER BY id DESC;
             CREATE VIEW an.high AS SELECT name, TIMETZ '10:00:00+05' AS t FROM users
             WHERE score > 9;",
        )
        .unwrap();
    let names = |tables: Vec<octa::formats::TableInfo>| -> Vec<String> {
        tables.iter().map(|t| t.qualified_name()).collect()
    };
    assert_eq!(
        names(DuckDbReader.list_tables(&path).unwrap().unwrap()),
        ["users"]
    );
    let views = DuckDbReader.list_views(&path).unwrap();
    assert_eq!(views[1].row_count, None);
    assert_eq!(names(views), ["everyone", "an.high"]);

    let everyone = DuckDbReader.read_table(&path, "everyone").unwrap();
    let columns: Vec<&str> = everyone.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(columns, ["id", "name", "score", "active"]);
    let ids: Vec<String> = everyone.rows.iter().map(|r| r[0].to_string()).collect();
    assert_eq!(ids, ["3", "2", "1"], "the order its query gives");

    let mut high = DuckDbReader.read_table(&path, "an.high").unwrap();
    let row: Vec<String> = high.rows[0].iter().map(CellValue::to_string).collect();
    assert_eq!(row, ["Ann", "10:00:00+05"]);
    high.set(0, 0, CellValue::String("x".into()));
    high.apply_edits();
    let e = DuckDbReader.write_file(&path, &high).unwrap_err();
    assert!(e.to_string().contains("'high' is a view"), "{e:#}");
}
