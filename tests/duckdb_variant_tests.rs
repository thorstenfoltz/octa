//! `VARIANT` columns: every value carries its own type. Octa shows them as text and
//! never writes them, because no text says which type a value had: `42` written back
//! would be the text `42` and no longer a number, and a date would become text too.

use std::path::{Path, PathBuf};

use duckdb::Connection;
use octa::data::{CellValue, ColumnInfo, DataTable, DbRowMeta};
use octa::formats::duckdb_reader::DuckDbReader;
use octa::formats::{FormatReader, read_table_auto};
use octa::sql::{AttachKind, SqlWorkspace};

const SETUP: &str =
    "CREATE TABLE t (id INTEGER, name VARCHAR, v VARIANT, l VARIANT[], s STRUCT(a VARIANT));
    INSERT INTO t VALUES
      (1, 'one', 42::VARIANT, [1::VARIANT, 'x'::VARIANT], {'a': 1.50::DECIMAL(18,2)::VARIANT}),
      (2, 'two', DATE '2026-01-02'::VARIANT, NULL, NULL),
      (3, 'three', {'a': 1, 'b': 'x'}::VARIANT, [], {'a': NULL}),
      (4, 'four', NULL, NULL, NULL);";

/// The types behind the shown text, which a save must leave alone.
const TYPES: &str = "SELECT string_agg(coalesce(variant_typeof(v), '-'), ' ' ORDER BY id) FROM t";
const BEFORE: &str = "INT32 DATE OBJECT(a, b) VARIANT_NULL";

fn sample(dir: &Path) -> PathBuf {
    let path = dir.join("variant.duckdb");
    Connection::open(&path)
        .unwrap()
        .execute_batch(SETUP)
        .unwrap();
    path
}

fn read(path: &Path) -> DataTable {
    read_table_auto(path, None, u64::MAX).unwrap()
}

fn col(table: &DataTable, name: &str) -> usize {
    table.columns.iter().position(|c| c.name == name).unwrap()
}

fn texts(table: &DataTable, name: &str) -> Vec<String> {
    let c = col(table, name);
    (0..table.row_count())
        .map(|r| table.get(r, c).map(|v| v.to_string()).unwrap_or_default())
        .collect()
}

fn ask(path: &Path, sql: &str) -> String {
    Connection::open(path)
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

fn save(path: &Path, table: &DataTable) -> anyhow::Result<()> {
    let opts = octa::formats::write_options::WriteOptions::default();
    DuckDbReader
        .write_file_retagged(path, table, true, &opts)
        .map(|_| ())
}

#[test]
fn a_table_with_a_variant_column_opens() {
    let dir = tempfile::tempdir().unwrap();
    let t = read(&sample(dir.path()));
    assert_eq!(texts(&t, "v"), ["42", "2026-01-02", "{'a': 1, 'b': x}", ""]);
    assert_eq!(texts(&t, "l"), ["[1, x]", "", "[]", ""]);
    assert_eq!(texts(&t, "s")[0], "{'a': 1.50}");
    assert_eq!(t.get(3, col(&t, "v")), Some(&CellValue::Null));
    for (name, locked) in [
        ("id", false),
        ("name", false),
        ("v", true),
        ("l", true),
        ("s", true),
    ] {
        assert_eq!(t.column_is_locked(col(&t, name)), locked, "{name}");
    }
}

/// The type behind each value has to survive an edit of another column, a changed
/// column set and a new row.
#[test]
fn saving_other_edits_leaves_the_values_as_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let path = sample(dir.path());
    assert_eq!(ask(&path, TYPES), BEFORE);

    let mut t = read(&path);
    let name = col(&t, "name");
    t.set(0, name, CellValue::String("uno".into()));
    t.apply_edits();
    save(&path, &t).unwrap();
    assert_eq!(ask(&path, TYPES), BEFORE);
    assert_eq!(ask(&path, "SELECT name FROM t WHERE id = 1"), "uno");

    // A new column makes the writer send every row whole.
    let mut t = read(&path);
    t.insert_column(1, "extra".into(), "Utf8".into());
    t.set(1, 1, CellValue::String("new".into()));
    t.apply_edits();
    save(&path, &t).unwrap();
    assert_eq!(ask(&path, TYPES), BEFORE);
    assert_eq!(ask(&path, "SELECT extra FROM t WHERE id = 2"), "new");

    // A new row has none.
    let mut t = read(&path);
    let end = t.row_count();
    t.insert_row(end);
    t.set(end, col(&t, "id"), CellValue::Int(5));
    t.apply_edits();
    save(&path, &t).unwrap();
    assert_eq!(ask(&path, TYPES), format!("{BEFORE} VARIANT_NULL"));

    // And a deleted row goes.
    let mut t = read(&path);
    t.delete_row(0);
    save(&path, &t).unwrap();
    assert_eq!(
        ask(&path, TYPES),
        "DATE OBJECT(a, b) VARIANT_NULL VARIANT_NULL"
    );
}

#[test]
fn a_changed_variant_cell_is_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    for (what, column, change) in [
        ("an edit", "v", 0),
        ("a nested edit", "l", 0),
        ("an emptied cell", "v", 1),
        ("a value in a new row", "v", 2),
        ("a renamed column", "v", 3),
        ("a copied column", "v", 4),
    ] {
        let path = dir.path().join(format!("{change}{column}.duckdb"));
        std::fs::copy(
            sample(&tempfile::tempdir_in(dir.path()).unwrap().keep()),
            &path,
        )
        .unwrap();
        let mut t = read(&path);
        let c = col(&t, column);
        t.set(1, col(&t, "name"), CellValue::String("edited too".into()));
        match change {
            0 => t.set(0, c, CellValue::String("43".into())),
            1 => t.set(0, c, CellValue::Null),
            2 => {
                t.insert_row(4);
                t.set(4, c, CellValue::String("42".into()));
            }
            3 => t.columns[c].name = "renamed".into(),
            _ => {
                t.insert_column(0, "copy".into(), "VARIANT".into());
                t.set(0, 0, CellValue::String("42".into()));
            }
        }
        t.apply_edits();
        let err = format!("{:#}", save(&path, &t).expect_err(what));
        assert!(err.contains("VARIANT"), "{what}: {err}");
        assert_eq!(ask(&path, TYPES), BEFORE, "{what}");
        assert_eq!(
            ask(&path, "SELECT name FROM t WHERE id = 2"),
            "two",
            "{what}"
        );
        assert_eq!(
            ask(
                &path,
                "SELECT string_agg(column_name, ',') FROM information_schema.columns"
            ),
            "id,name,v,l,s",
            "{what}: not even the row id column may be left behind"
        );
    }
}

/// Giving the column another type is the way out, and asking for it is explicit.
#[test]
fn a_column_turned_into_text_saves_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = sample(dir.path());
    let mut t = read(&path);
    let v = col(&t, "v");
    t.columns[v].data_type = "Utf8".into();
    assert!(!t.column_is_locked(v));
    t.set(0, v, CellValue::String("43".into()));
    t.apply_edits();
    save(&path, &t).unwrap();
    assert_eq!(
        ask(&path, "SELECT typeof(v) || v FROM t WHERE id = 1"),
        "VARCHAR43"
    );
}

#[test]
fn the_column_converts_to_other_formats_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let t = read(&sample(dir.path()));
    for ext in ["parquet", "csv", "xlsx", "arrow", "jsonl"] {
        let out = dir.path().join(format!("out.{ext}"));
        octa::formats::FormatRegistry::new()
            .reader_for_path(&out)
            .unwrap()
            .write_file(&out, &t)
            .unwrap_or_else(|e| panic!("{ext}: {e:#}"));
        let back = read(&out);
        assert_eq!(texts(&back, "v")[2], "{'a': 1, 'b': x}", "{ext}");
        // Nothing but a DuckDB table locks a column.
        assert!(
            (0..back.col_count()).all(|c| !back.column_is_locked(c)),
            "{ext}"
        );
    }
}

#[test]
fn queries_show_it_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = sample(dir.path());
    let mut ws = SqlWorkspace::new().unwrap();
    ws.attach(&path, "a", AttachKind::DuckDb).unwrap();

    let all = ws
        .execute("SELECT * FROM a.t ORDER BY id DESC")
        .unwrap()
        .table;
    assert_eq!(texts(&all, "id"), ["4", "3", "2", "1"]);
    assert_eq!(texts(&all, "v")[3], "42");
    assert_eq!(texts(&all, "l")[3], "[1, x]");

    // What cannot be rewritten says what to do instead.
    let err = ws.execute("SELECT v FROM a.t; -- done").unwrap_err();
    assert!(
        format!("{err:#}").contains("CAST(.. AS VARCHAR)"),
        "{err:#}"
    );

    // Names that clash or need quoting, a CTE and a comment.
    let odd = ws
        .execute(
            "WITH x AS (SELECT * FROM a.t) SELECT id, v AS \"a \"\"b\", v AS id, v FROM x \
             WHERE id = 1 -- done",
        )
        .unwrap()
        .table;
    let names: Vec<&str> = odd.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "a \"b", "id", "v"]);
    assert_eq!(odd.get(0, 1).unwrap().to_string(), "42");

    // Page by page, as the SQL panel reads.
    let paged = ws
        .execute_paged("SELECT v FROM a.t ORDER BY id", 2, 7)
        .unwrap();
    assert_eq!(paged.total_rows, Some(4));
    assert_eq!(texts(&paged.outcome.table, "v"), ["42", "2026-01-02"]);
    let next = ws.result_page(7, 2, 2).unwrap();
    assert_eq!(texts(&next, "v"), ["{'a': 1, 'b': x}", ""]);

    // The same for a nanosecond time, on which the driver panics.
    let ns = ws
        .execute("SELECT '12:34:56.123456789'::TIME_NS AS t")
        .unwrap()
        .table;
    assert_eq!(texts(&ns, "t"), ["12:34:56.123456789"]);

    // And for what it hands over as something else.
    let odd = ws
        .execute(
            "SELECT '10:00:00+05'::TIMETZ AS tz, '101'::BIT AS b, 5::BIGNUM AS n, ['01'::BIT] AS l",
        )
        .unwrap()
        .table;
    for (name, text) in [
        ("tz", "10:00:00+05"),
        ("b", "101"),
        ("n", "5"),
        ("l", "[01]"),
    ] {
        assert_eq!(texts(&odd, name), [text], "{name}");
    }
}

#[test]
fn a_query_that_made_a_variant_table_hands_it_over() {
    let mut ws = SqlWorkspace::new().unwrap();
    let made = ws
        .execute("CREATE TABLE made AS SELECT 42::VARIANT AS v")
        .unwrap();
    assert_eq!(made.created.as_deref(), Some("made"));
    assert_eq!(texts(&made.table, "v"), ["42"]);
}

/// A result written to a new DuckDB file keeps the values' types, in the oldest
/// format that can hold them. One without a VARIANT stays readable for 1.0.
#[test]
fn a_result_written_to_a_new_file_keeps_its_types() {
    let dir = tempfile::tempdir().unwrap();
    let path = sample(dir.path());
    for (sql, format) in [("SELECT * FROM a.t", 68), ("SELECT id FROM a.t;", 64)] {
        let target = dir.path().join(format!("{format}.duckdb"));
        let mut ws = SqlWorkspace::new().unwrap();
        ws.attach(&path, "a", AttachKind::DuckDb).unwrap();
        ws.write_result_to_db(&octa::sql::WriteTarget {
            path: target.clone(),
            kind: AttachKind::DuckDb,
            schema: None,
            table: "t".into(),
            mode: octa::sql::WriteMode::Create,
            source_query: sql.into(),
            create_schema_if_missing: false,
        })
        .unwrap();
        drop(ws);
        let bytes = std::fs::read(&target).unwrap();
        assert_eq!(
            u64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            format
        );
        if format == 68 {
            assert_eq!(ask(&target, TYPES), BEFORE);
        }
    }
}

/// A statement that changes data runs once, also when it hands a VARIANT back.
#[test]
fn a_returning_statement_is_not_run_twice() {
    let dir = tempfile::tempdir().unwrap();
    let path = sample(dir.path());
    let conn = octa::db::DbConnection::file(
        "d".into(),
        "shop",
        octa::db::DbEngine::DuckDb,
        &path.to_string_lossy(),
        true,
    );
    let mut c = octa::db::connect(&conn, None, None).unwrap();
    // A BIT is read the driver's way where the statement cannot be wrapped: that
    // worked before, so it is no reason to refuse it.
    c.query("INSERT INTO t (id) VALUES (13) RETURNING '1'::BIT AS b")
        .unwrap();
    for (id, sql) in [
        (13, "SELECT 1"),
        (
            9,
            "INSERT INTO t (id, v) VALUES (9, 9::VARIANT) RETURNING v",
        ),
        (
            10,
            "INSERT INTO t (id, v) VALUES (10, 1::VARIANT); SELECT v FROM t",
        ),
        (
            11,
            "SELECT 1; INSERT INTO t (id) VALUES (11) RETURNING '12:34'::TIME_NS AS t",
        ),
        (
            12,
            "SELECT E'\\''; INSERT INTO t (id) VALUES (12) RETURNING '12:34'::TIME_NS AS t",
        ),
    ] {
        let _ = c.query(sql);
        let n = c
            .query(&format!("SELECT count(*) AS n FROM t WHERE id = {id}"))
            .unwrap();
        let n: i32 = n.get(0, 0).unwrap().to_string().parse().unwrap();
        assert!(n <= 1, "{sql} ran {n} times");
    }
}

/// The whole round trip of a connection tab: load, edit another cell, save.
#[test]
fn a_connection_tab_saves_around_it() {
    use octa::db::write_back;
    let dir = tempfile::tempdir().unwrap();
    let path = sample(dir.path());
    let conn = octa::db::DbConnection::file(
        "d".into(),
        "shop",
        octa::db::DbEngine::DuckDb,
        &path.to_string_lossy(),
        true,
    );
    let mut c = octa::db::connect(&conn, None, None).unwrap();
    let load = |c: &mut Box<dyn octa::db::DbConnector>| {
        let mut t = c.query("SELECT * FROM t ORDER BY id").unwrap();
        t.db_meta = Some(DbRowMeta {
            table_name: "t".into(),
            schema: Some("main".into()),
            row_tags: (0..t.row_count() as i64).map(Some).collect(),
            original: t
                .rows
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, r)| (i as i64, r))
                .collect(),
            original_columns: t.columns.iter().map(|c| c.name.clone()).collect(),
            is_view: false,
        });
        t
    };
    for keyed in [true, false] {
        let mut t = load(&mut c);
        assert_eq!(t.columns[2].data_type, "VARIANT");
        assert!(t.column_is_locked(2) && t.column_is_locked(3) && t.column_is_locked(4));
        let identity = if keyed {
            write_back::RowIdentity::Key(vec!["id".into()])
        } else {
            write_back::RowIdentity::FullRow(t.columns.iter().map(|c| c.name.clone()).collect())
        };
        t.set(0, 1, CellValue::String(format!("uno {keyed}")));
        t.insert_row(4);
        t.set(4, 0, CellValue::Int(if keyed { 5 } else { 6 }));
        t.apply_edits();
        let locked = ["v", "l", "s"].map(String::from);
        // A retype in the tab changes nothing on the server, so nothing unlocks.
        t.columns[2].data_type = "Utf8".into();
        let identity = write_back::leave_out_locked(&mut t, identity, &locked).unwrap();
        let plan = write_back::build_write_back_plan(&t, &identity).unwrap();
        write_back::apply_write_back(
            c.as_mut(),
            octa::db::DbEngine::DuckDb,
            "main",
            "t",
            &t.columns,
            &identity,
            &plan,
        )
        .unwrap();
    }
    drop(c);
    assert_eq!(
        ask(&path, TYPES),
        format!("{BEFORE} VARIANT_NULL VARIANT_NULL")
    );
    assert_eq!(ask(&path, "SELECT name FROM t WHERE id = 1"), "uno false");

    // An edited value is refused.
    let mut c = octa::db::connect(&conn, None, None).unwrap();
    let mut t = load(&mut c);
    t.set(0, 2, CellValue::String("43".into()));
    t.columns[2].data_type = "Utf8".into();
    t.apply_edits();
    let key = write_back::RowIdentity::Key(vec!["id".into()]);
    let err = write_back::leave_out_locked(&mut t, key.clone(), &["v".to_string()]).unwrap_err();
    assert!(format!("{err:#}").contains("VARIANT"), "{err:#}");

    // Someone else changed a row of it meanwhile: the conflict and its answer still
    // line up with the tab, and a VARIANT they changed is theirs.
    let mut t = load(&mut c);
    c.execute("UPDATE t SET name = 'theirs', v = TIME '10:00:00'::VARIANT WHERE id = 2")
        .unwrap();
    t.set(1, 1, CellValue::String("mine".into()));
    t.apply_edits();
    let locked = ["v", "l", "s"].map(String::from);
    let plan_of = |t: &DataTable| {
        let mut snapshot = t.clone();
        let identity = write_back::leave_out_locked(&mut snapshot, key.clone(), &locked).unwrap();
        let plan = write_back::build_write_back_plan(&snapshot, &identity).unwrap();
        (snapshot, identity, plan)
    };
    let mut write = |t: &DataTable| {
        let (snapshot, identity, plan) = plan_of(t);
        let engine = octa::db::DbEngine::DuckDb;
        let columns = &snapshot.columns;
        write_back::apply_write_back(c.as_mut(), engine, "main", "t", columns, &identity, &plan)
    };
    let err = write(&t).unwrap_err();
    let found = err
        .downcast_ref::<write_back::WriteConflicts>()
        .expect("a conflict");
    write_back::apply_resolutions(
        &mut t,
        &found.conflicts,
        &[write_back::Resolution::KeepMine],
    );
    t.apply_edits();
    write(&t).unwrap();
    drop(c);
    assert_eq!(
        ask(
            &path,
            "SELECT name || ' ' || variant_typeof(v) FROM t WHERE id = 2"
        ),
        "mine TIME_MICROS"
    );
}

/// Only an existing DuckDB table's own column is locked.
#[test]
fn a_column_is_locked_by_its_type_and_its_table() {
    let mut t = DataTable {
        columns: [
            "VARIANT",
            "STRUCT(a VARIANT)",
            "STRUCT(\"VARIANT\" INTEGER)",
            "Utf8",
        ]
        .iter()
        .enumerate()
        .map(|(i, ty)| ColumnInfo {
            name: format!("c{i}"),
            data_type: (*ty).to_string(),
        })
        .collect(),
        rows: vec![vec![CellValue::Null; 4]],
        ..DataTable::empty()
    };
    assert!(
        (0..4).all(|c| !t.column_is_locked(c)),
        "no database table behind it"
    );
    t.db_meta = Some(DbRowMeta {
        table_name: "t".into(),
        schema: None,
        row_tags: vec![Some(0)],
        original: [(0, vec![CellValue::Null; 4])].into(),
        original_columns: (0..4).map(|i| format!("c{i}")).collect(),
        is_view: false,
    });
    let locked: Vec<bool> = (0..5).map(|c| t.column_is_locked(c)).collect();
    assert_eq!(locked, [true, true, false, false, false]);
}

/// Parquet has the type too (Spark, Databricks and Iceberg write it). Arrow hands
/// over its encoded bytes, which is what the cells showed.
#[test]
fn a_parquet_files_variant_column_reads_as_its_values() {
    use octa::formats::parquet_reader::ParquetReader;
    let dir = tempfile::tempdir().unwrap();
    // A name DuckDB would otherwise read as a pattern, and a column it renames.
    // No `*` or `?`: Windows refuses both in a file name.
    let path = dir.path().join("it's [1].parquet");
    Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT i AS id, CASE i % 3 WHEN 0 THEN i::VARIANT WHEN 1 THEN ('t' || i)::VARIANT
                     ELSE {{'a': i, 'b': 'x'}}::VARIANT END AS v,
                   -i AS \"V\", i * 2 AS plain
               FROM range(30000) t(i)) TO '{}' (FORMAT parquet, ROW_GROUP_SIZE 5000)",
            path.to_string_lossy().replace('\'', "''")
        ))
        .unwrap();

    let t = ParquetReader.read_file(&path).unwrap();
    assert_eq!(t.row_count(), 30000);
    let types: Vec<&str> = t.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["Int64", "VARIANT", "Int64", "Int64"]);
    assert_eq!(ParquetReader.read_schema(&path).unwrap(), t.columns);
    for (r, v) in [
        (0, "0"),
        (1, "t1"),
        (2, "{'a': 2, 'b': x}"),
        (29997, "29997"),
    ] {
        assert_eq!(t.get(r, 1).unwrap().to_string(), v);
        assert_eq!(t.get(r, 2), Some(&CellValue::Int(-(r as i64))));
        assert_eq!(t.get(r, 3), Some(&CellValue::Int(r as i64 * 2)));
    }
    assert!((0..4).all(|c| !t.column_is_locked(c)), "a file saves whole");

    // Only part of the file, as a capped open reads it.
    let _cap = octa::formats::ThreadRowCap::new(7);
    let part = ParquetReader.read_file(&path).unwrap();
    assert_eq!((part.row_count(), part.total_rows), (7, Some(30000)));
    assert_eq!(part.get(6, 1).unwrap().to_string(), "6");

    // Saved, it is text.
    let out = dir.path().join("out.parquet");
    ParquetReader.write_file(&out, &part).unwrap();
    let back = ParquetReader.read_file(&out).unwrap();
    assert_eq!(back.columns[1].data_type, "Utf8");
    assert_eq!(back.get(2, 1).unwrap().to_string(), "{'a': 2, 'b': x}");
}
