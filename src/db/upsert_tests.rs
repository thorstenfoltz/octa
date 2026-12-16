//! Against real SQLite and DuckDB files; what a file engine cannot show (the
//! batches and the MERGE of each warehouse) through a connector that records.

use super::*;
use crate::db::{DbConnection, DbWriteMode};
use std::path::Path;

fn table(columns: &[(&str, &str)], rows: Vec<Vec<CellValue>>) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = columns
        .iter()
        .map(|(n, d)| ColumnInfo {
            name: (*n).into(),
            data_type: (*d).into(),
        })
        .collect();
    t.rows = rows;
    t
}

fn text(s: &str) -> CellValue {
    CellValue::String(s.into())
}

const ITEMS: [(&str, &str); 3] = [("id", "Int64"), ("name", "Utf8"), ("price", "Float64")];

fn items(rows: &[(i64, &str, f64)]) -> DataTable {
    let row = |r: &(i64, &str, f64)| vec![CellValue::Int(r.0), text(r.1), CellValue::Float(r.2)];
    table(&ITEMS, rows.iter().map(row).collect())
}

fn open(path: &Path, engine: DbEngine) -> Box<dyn DbConnector> {
    let conn = DbConnection::file("f".into(), "f", engine, &path.to_string_lossy(), true);
    crate::db::connect(&conn, None, None).unwrap()
}

const SHOP: &str =
    "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, price DECIMAL(6, 2), note TEXT);
    INSERT INTO items VALUES (1, 'pen', 1.50, 'a'), (2, 'ink', 2, 'b'), (3, 'cap', 3, 'c');";

/// `sql` run into a new file of each file engine.
fn both(sql: &str) -> Vec<(tempfile::TempDir, Box<dyn DbConnector>)> {
    [DbEngine::Sqlite, DbEngine::DuckDb]
        .into_iter()
        .map(|engine| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("shop.db");
            match engine {
                DbEngine::Sqlite => rusqlite::Connection::open(&path)
                    .unwrap()
                    .execute_batch(sql)
                    .unwrap(),
                _ => duckdb::Connection::open(&path)
                    .unwrap()
                    .execute_batch(sql)
                    .unwrap(),
            }
            let conn = open(&path, engine);
            (dir, conn)
        })
        .collect()
}

fn plan(c: &mut dyn DbConnector, data: &DataTable, key: &[&str]) -> anyhow::Result<UpsertPlan> {
    let key: Vec<String> = key.iter().map(|k| k.to_string()).collect();
    plan_upsert(c, None, "main", "items", data, &key)
}

fn refusal(c: &mut dyn DbConnector, data: &DataTable, key: &[&str]) -> String {
    format!("{:#}", plan(c, data, key).unwrap_err())
}

#[test]
fn changed_new_and_unchanged_rows_are_counted() {
    // 1.5 is the 1.50 the server keeps, and the name of the key is found by
    // the table's own primary key.
    let data = items(&[(1, "pen", 1.5), (2, "ink", 2.25), (9, "new", 1.0)]);
    for (_dir, mut c) in both(SHOP) {
        for key in [&["id"][..], &["ID"], &[]] {
            let p = plan(c.as_mut(), &data, key).unwrap();
            assert_eq!(p.key_names(), ["id"]);
            assert_eq!((p.updates.len(), p.inserts.len(), p.unchanged), (1, 1, 1));
            assert_eq!(p.updates[0][0], CellValue::Int(2));
            assert_eq!(p.inserts[0][0], CellValue::Int(9));
        }
    }
}

#[test]
fn apply_writes_only_changed_and_new_rows_and_keeps_other_columns() {
    let data = items(&[(1, "pen", 1.5), (2, "o'ink", 2.25), (9, "new", 1.0)]);
    for (_dir, mut c) in both(SHOP) {
        let mode = DbWriteMode::Update(vec!["id".into()]);
        let report = c
            .write_table(None, "main", "items", mode.clone(), &data)
            .unwrap();
        assert_eq!(
            (
                report.rows_written,
                report.updated,
                report.inserted,
                report.unchanged
            ),
            (2, 1, 1, 1)
        );
        assert!(!report.created);
        let back = c
            .query("SELECT id, name, note FROM items ORDER BY id")
            .unwrap();
        let shown: Vec<String> = back
            .rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect();
        assert_eq!(shown, ["1|pen|a", "2|o'ink|b", "3|cap|c", "9|new|"]);
        // Again: nothing is left to do.
        let again = c.write_table(None, "main", "items", mode, &data).unwrap();
        assert_eq!((again.rows_written, again.unchanged), (0, 3));
    }
}

#[test]
fn a_failed_write_leaves_the_table_as_it_was() {
    let sql = "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price DOUBLE);
        INSERT INTO items VALUES (1, 'pen', 1);";
    let mut data = items(&[(1, "changed", 1.0), (2, "", 1.0)]);
    data.rows[1][1] = CellValue::Null;
    for (_dir, mut c) in both(sql) {
        let mode = DbWriteMode::Update(Vec::new());
        c.write_table(None, "main", "items", mode, &data)
            .unwrap_err();
        let back = c.query("SELECT name FROM items").unwrap();
        assert_eq!(back.rows, [[text("pen")]]);
    }
}

#[test]
fn a_key_twice_in_the_data_is_refused_with_its_count() {
    let twice = items(&[(1, "a", 1.0), (2, "b", 1.0), (2, "c", 1.0), (1, "d", 1.0)]);
    for (_dir, mut c) in both(SHOP) {
        let said = refusal(c.as_mut(), &twice, &["id"]);
        assert!(
            said.contains("2 keys are in the data more than once"),
            "{said}"
        );
        assert!(said.contains("id = 1"), "{said}");
        assert!(said.starts_with("Octa did not write anything"), "{said}");
    }
}

#[test]
fn a_key_matching_two_server_rows_is_refused() {
    let sql = "CREATE TABLE items (id INTEGER, name TEXT, price DOUBLE);
        INSERT INTO items VALUES (1, 'pen', 1), (2, 'pen', 2), (3, 'ink', 3);";
    let data = items(&[(1, "pen", 1.0), (3, "ink", 3.0)]);
    for (_dir, mut c) in both(sql) {
        let said = refusal(c.as_mut(), &data, &["name"]);
        assert!(said.contains("one key matches more than one row"), "{said}");
        assert!(said.contains("name = pen"), "{said}");
        // Two columns together name one.
        let p = plan(c.as_mut(), &data, &["name", "id"]).unwrap();
        assert_eq!(p.unchanged, 2);
        let said = refusal(c.as_mut(), &data, &[]);
        assert!(said.contains("no primary key"), "{said}");
    }
}

#[test]
fn an_empty_key_cell_is_refused() {
    let mut data = items(&[(1, "a", 1.0), (2, " ", 1.0)]);
    data.rows[0][0] = CellValue::Null;
    for (_dir, mut c) in both(SHOP) {
        let said = refusal(c.as_mut(), &data, &["id"]);
        assert!(said.contains("the key is empty in one row"), "{said}");
        let said = refusal(c.as_mut(), &data, &["name"]);
        assert!(said.contains("the key is empty in one row"), "{said}");
    }
}

#[test]
fn a_column_or_key_the_other_side_lacks_is_refused() {
    let mut data = items(&[(1, "a", 1.0)]);
    for (_dir, mut c) in both(SHOP) {
        let said = refusal(c.as_mut(), &data, &["nr"]);
        assert!(said.contains("the data has no key column 'nr'"), "{said}");
    }
    data.columns[2].name = "cost".into();
    for (_dir, mut c) in both(SHOP) {
        let said = refusal(c.as_mut(), &data, &["id"]);
        assert!(said.contains("the table has no column 'cost'"), "{said}");
    }
}

#[test]
fn numbers_find_the_text_a_key_column_keeps() {
    let sql = "CREATE TABLE items (id TEXT PRIMARY KEY, name TEXT, price DOUBLE);
        INSERT INTO items VALUES ('1', 'pen', 1), ('02', 'ink', 2);";
    let data = items(&[(1, "pen", 1.0), (2, "ink", 2.0)]);
    for (_dir, mut c) in both(sql) {
        let p = plan(c.as_mut(), &data, &[]).unwrap();
        assert_eq!((p.unchanged, p.inserts.len()), (1, 1), "02 is another text");
        assert_eq!(p.inserts[0][0], text("2"));
    }
}

#[test]
fn the_same_moment_in_another_spelling_is_unchanged() {
    let sql = "CREATE TABLE items (id INTEGER PRIMARY KEY, seen TIMESTAMP, day DATE);
        INSERT INTO items VALUES (1, '2024-03-01 09:00:00', '2024-03-01');";
    let columns = [
        ("id", "Int64"),
        ("seen", "Timestamp(Microsecond, Some(\"+02:00\"))"),
        ("day", "Date32"),
    ];
    let row = vec![
        CellValue::Int(1),
        CellValue::DateTime("2024-03-01 11:00:00".into()),
        CellValue::Date("2024-03-01".into()),
    ];
    let data = table(&columns, vec![row]);
    for (_dir, mut c) in both(sql) {
        assert_eq!(plan(c.as_mut(), &data, &[]).unwrap().unchanged, 1);
    }
}

/// Records what it is asked and gives `rows` whose first cell the statement
/// mentions, or says `fold`ed, as a server that ignores case would.
struct Recorder {
    engine: DbEngine,
    log: Vec<String>,
    rows: Vec<Vec<CellValue>>,
    fold: bool,
}

impl Recorder {
    fn new(engine: DbEngine) -> Self {
        Self {
            engine,
            log: Vec::new(),
            rows: Vec::new(),
            fold: false,
        }
    }

    fn lookups(&self) -> Vec<&String> {
        self.log.iter().filter(|s| s.contains(" IN (")).collect()
    }
}

impl DbConnector for Recorder {
    fn engine(&self) -> DbEngine {
        self.engine
    }
    fn list_schemas(&mut self, _: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn query(&mut self, sql: &str) -> anyhow::Result<DataTable> {
        if !sql.contains("items") || sql.to_lowercase().contains("schema") {
            return Ok(DataTable::empty());
        }
        self.log.push(sql.to_string());
        let asked = match self.fold {
            true => sql.to_lowercase(),
            false => sql.to_string(),
        };
        let wanted = |row: &&Vec<CellValue>| {
            let key = row[0].to_string();
            let key = key.trim_end();
            asked.contains(&match self.fold {
                true => format!("'{}'", key.to_lowercase()),
                false => format!("'{key}'"),
            })
        };
        let mut t = items(&[]);
        t.rows = self.rows.iter().filter(wanted).cloned().collect();
        Ok(t)
    }
    fn execute(&mut self, sql: &str) -> anyhow::Result<u64> {
        self.log.push(sql.to_string());
        Ok(1)
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: DbWriteMode,
        _: &DataTable,
    ) -> anyhow::Result<DbWriteReport> {
        unreachable!("the plan is applied by hand")
    }
}

fn many(n: i64) -> DataTable {
    let rows: Vec<_> = (0..n).map(|i| (i, "x", 1.0)).collect();
    items(&rows)
}

#[test]
fn the_key_lookup_runs_in_batches() {
    for (engine, rows, statements) in [
        (DbEngine::Postgres, 1_250, 3),
        // oracle-rs gives 100 rows at most.
        (DbEngine::Oracle, 250, 3),
        // A warehouse is asked as seldom as it goes.
        (DbEngine::Snowflake, 4_000, 1),
    ] {
        let mut c = Recorder::new(engine);
        let p = plan(&mut c, &many(rows), &["id"]).unwrap();
        assert_eq!(p.inserts.len() as i64, rows);
        assert_eq!(c.lookups().len(), statements, "{engine:?}");
    }
}

fn named(rows: &[(&str, f64)]) -> DataTable {
    let columns = [("name", "Utf8"), ("price", "Float64")];
    let row = |r: &(&str, f64)| vec![text(r.0), CellValue::Float(r.1)];
    table(&columns, rows.iter().map(row).collect())
}

#[test]
fn a_server_that_ignores_case_and_padding_finds_its_rows() {
    let mut c = Recorder::new(DbEngine::MySql);
    c.fold = true;
    c.rows = named(&[("PEN  ", 1.0), ("ink", 5.0)]).rows;
    let p = plan(
        &mut c,
        &named(&[("pen", 1.0), ("Ink", 2.0), ("cap", 3.0)]),
        &["name"],
    )
    .unwrap();
    assert_eq!((p.updates.len(), p.inserts.len(), p.unchanged), (1, 1, 1));
    // Two keys that are one to the server would update one row twice.
    let said = refusal(&mut c, &named(&[("ink", 1.0), ("INK", 2.0)]), &["name"]);
    assert!(said.contains("more than once"), "{said}");
}

#[test]
fn clickhouse_is_refused() {
    let mut c = Recorder::new(DbEngine::ClickHouse);
    let said = refusal(&mut c, &many(1), &["id"]);
    assert!(
        said.contains("ClickHouse has no way to update rows"),
        "{said}"
    );
    assert!(c.log.is_empty());
}

fn merged(engine: DbEngine, server_types: [&str; 3]) -> String {
    let data = items(&[(1, "o'pen", 1.5), (2, "ink", 2.0)]);
    let plan = UpsertPlan {
        table: "items".into(),
        columns: data.columns.clone(),
        server_types: server_types.map(String::from).to_vec(),
        key: vec![0],
        updates: data.rows[..1].to_vec(),
        inserts: data.rows[1..].to_vec(),
        unchanged: 0,
    };
    let mut c = Recorder::new(engine);
    let report = apply_upsert(&mut c, None, "shop", &plan).unwrap();
    assert_eq!((report.updated, report.inserted), (1, 1));
    let merges: Vec<_> = c.log.iter().filter(|s| s.starts_with("MERGE")).collect();
    assert_eq!(merges.len(), 1, "{:?}", c.log);
    merges[0].clone()
}

#[test]
fn merge_sql_per_dialect() {
    let rest = |q: &str| {
        let n = |c: &str| format!("{q}{c}{q}");
        format!(
            " ON t.{id} = s.{id} WHEN MATCHED THEN UPDATE SET {name} = s.{name}, \
             {price} = s.{price} WHEN NOT MATCHED THEN INSERT ({id}, {name}, {price}) \
             VALUES (s.{id}, s.{name}, s.{price})",
            id = n("id"),
            name = n("name"),
            price = n("price")
        )
    };
    assert_eq!(
        merged(DbEngine::Snowflake, ["NUMBER", "TEXT", "FLOAT"]),
        format!(
            "MERGE INTO \"shop\".\"items\" AS t USING (SELECT 1 AS \"id\", 'o''pen' AS \
             \"name\", 1.5 AS \"price\" UNION ALL SELECT 2 AS \"id\", 'ink' AS \"name\", 2 AS \
             \"price\") AS s{}",
            rest("\"")
        )
    );
    assert_eq!(
        merged(DbEngine::Databricks, ["BIGINT", "STRING", "DOUBLE"]),
        format!(
            "MERGE INTO `shop`.`items` AS t USING (SELECT * FROM VALUES (1, 'o\\'pen', 1.5), \
             (2, 'ink', 2) AS v (`id`, `name`, `price`)) AS s{}",
            rest("`")
        )
    );
    // Both convert nothing by themselves.
    assert_eq!(
        merged(DbEngine::BigQuery, ["INT64", "STRING(20)", "NUMERIC(6, 2)"]),
        format!(
            "MERGE INTO `shop`.`items` AS t USING (SELECT CAST('1' AS INT64) AS `id`, \
             CAST('o\\'pen' AS STRING) AS `name`, CAST('1.5' AS NUMERIC) AS `price` UNION ALL \
             SELECT CAST('2' AS INT64) AS `id`, CAST('ink' AS STRING) AS `name`, CAST('2' AS \
             NUMERIC) AS `price`) AS s{}",
            rest("`")
        )
    );
    assert_eq!(
        merged(DbEngine::Trino, ["bigint", "varchar", "decimal(6,2)"]),
        format!(
            "MERGE INTO \"shop\".\"items\" AS t USING (VALUES (CAST(1 AS bigint), CAST('o''pen' \
             AS varchar), CAST(1.5 AS decimal(6,2))), (CAST(2 AS bigint), CAST('ink' AS \
             varchar), CAST(2 AS decimal(6,2)))) AS s (\"id\", \"name\", \"price\"){}",
            rest("\"")
        )
    );
}

/// A store with its own key that has the rows with even ids.
struct Store;

impl DbConnector for Store {
    fn engine(&self) -> DbEngine {
        DbEngine::MongoDb
    }
    fn list_schemas(&mut self, _: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn query(&mut self, _: &str) -> anyhow::Result<DataTable> {
        unreachable!("a store is asked through present")
    }
    fn execute(&mut self, _: &str) -> anyhow::Result<u64> {
        unreachable!("counting writes nothing")
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: DbWriteMode,
        _: &DataTable,
    ) -> anyhow::Result<DbWriteReport> {
        unreachable!("counting writes nothing")
    }
    fn own_key(&mut self, _: &str, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec!["_id".into()])
    }
    fn present(&mut self, _: &str, _: &str, data: &DataTable) -> anyhow::Result<HashSet<usize>> {
        let even = |r: &usize| matches!(data.rows[*r][0], CellValue::Int(i) if i % 2 == 0);
        Ok((0..data.row_count()).filter(even).collect())
    }
}

#[test]
fn a_store_counts_by_its_own_id_and_takes_no_other_key() {
    let mut data = items(&[(1, "a", 1.0), (2, "b", 1.0), (3, "c", 1.0)]);
    let count = |data: &DataTable, key: &[&str]| {
        let key: Vec<String> = key.iter().map(|k| k.to_string()).collect();
        count_upsert(&mut Store, None, "db", "items", data, &key)
    };
    let said = format!("{:#}", count(&data, &[]).unwrap_err());
    assert!(said.contains("the data has no column '_id'"), "{said}");
    data.columns[0].name = "_id".into();
    for key in [&[][..], &["_id"]] {
        let counts = count(&data, key).unwrap();
        assert_eq!((counts.updated, counts.inserted), (1, 2));
        assert_eq!(counts.unchanged, None, "a store does not compare");
    }
    let said = format!("{:#}", count(&data, &["name"]).unwrap_err());
    assert!(
        said.contains("MongoDB finds what to update by _id alone"),
        "{said}"
    );
    data.rows[2][0] = CellValue::Int(1);
    let said = format!("{:#}", count(&data, &[]).unwrap_err());
    assert!(
        said.contains("one key is in the data more than once"),
        "{said}"
    );
}
