use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;

use super::*;
use crate::data::{CellValue, DataTable};
use crate::sql::SqlWorkspace;
use crate::sql::library::cache::CacheConfig;
use crate::sql::library::env::ConnectFn;

/// Every test shares the process-wide cache, so it gets one folder.
fn cache_ready() {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    LibraryCache::global().configure(CacheConfig {
        folder: dir.path().to_path_buf(),
        keep: false,
        limit: None,
    });
}

fn env(libraries: Vec<Library>, db: Vec<DbConnection>) -> LibraryEnv {
    cache_ready();
    LibraryEnv {
        libraries,
        db,
        cloud: Vec::new(),
        db_secrets: Default::default(),
        cloud_creds: Default::default(),
        cloud_hmac: Default::default(),
        row_cap: usize::MAX,
        reuse_minutes: 0,
        list_cap: usize::MAX,
        parquet: Default::default(),
        gui: false,
        connect: None,
    }
}

fn local(name: &str, path: &Path, table: Option<&str>) -> Library {
    Library::new(
        name,
        LibrarySource::Local {
            path: path.to_path_buf(),
            table: table.map(str::to_string),
        },
    )
}

/// Run `sql` with the libraries of `env`, the way the CLI does.
fn query(ws: &mut SqlWorkspace, env: LibraryEnv, sql: &str) -> DataTable {
    let used = ws.use_libraries(env, sql).unwrap();
    assert!(used.notes.is_empty(), "{:?}", used.notes);
    ws.execute(&used.query).unwrap().table
}

fn one(t: &DataTable) -> String {
    t.rows[0][0].to_string()
}

fn duck_file(dir: &Path) -> PathBuf {
    let path = dir.join("wh.duckdb");
    let c = duckdb::Connection::open(&path).unwrap();
    c.execute_batch(
        "CREATE SCHEMA sales; CREATE TABLE sales.orders AS SELECT range AS id FROM range(3);
         CREATE TABLE main.cust AS SELECT 7 AS id;",
    )
    .unwrap();
    path
}

#[test]
fn a_duckdb_file_library_reads_its_schemas_and_its_main_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = duck_file(dir.path());
    let lib = local("wh", &path, None);
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(vec![lib.clone()], vec![]);
    assert_eq!(
        one(&query(
            &mut ws,
            e.clone(),
            "SELECT count(*) FROM wh.sales.orders"
        )),
        "3"
    );
    assert_eq!(one(&query(&mut ws, e, "SELECT id FROM wh.cust")), "7");
    let members = ws.libraries()["wh"].members.clone().unwrap();
    assert!(members.contains(&Member {
        schema: Some("sales".into()),
        name: "orders".into()
    }));
}

#[test]
fn a_single_table_of_a_duckdb_file_is_written_by_the_library_name_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = duck_file(dir.path());
    let lib = local("big_orders", &path, Some("orders"));
    let mut lib_in_schema = lib.clone();
    lib_in_schema.source = LibrarySource::Db {
        connection: "db-f".into(),
        catalog: None,
        schema: Some("sales".into()),
        table: Some("orders".into()),
    };
    lib_in_schema.name = "o2".into();
    let conn = DbConnection::file(
        "db-f".into(),
        "File",
        DbEngine::DuckDb,
        &path.to_string_lossy(),
        false,
    );
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(vec![lib_in_schema], vec![conn]);
    assert_eq!(one(&query(&mut ws, e, "SELECT count(*) FROM o2")), "3");
}

#[test]
fn a_sqlite_file_library_is_two_part() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lite.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1),(2); CREATE TABLE u(b);",
        )
        .unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(vec![local("lite", &path, None)], vec![]);
    assert_eq!(one(&query(&mut ws, e, "SELECT sum(a) FROM lite.t")), "3");
}

#[test]
fn a_folder_library_reads_csv_and_parquet_in_place_and_copies_a_workbook() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Sales 2024.csv"),
        "id,amount\n1,2.5\n2,3.5\n",
    )
    .unwrap();
    let mut t = DataTable::empty();
    t.columns = vec![crate::data::ColumnInfo {
        name: "x".into(),
        data_type: "Int64".into(),
    }];
    t.rows = vec![vec![CellValue::Int(4)], vec![CellValue::Int(5)]];
    let registry = FormatRegistry::new();
    for name in ["p.parquet", "book.xlsx"] {
        let path = dir.path().join(name);
        registry
            .reader_for_path(&path)
            .unwrap()
            .write_file(&path, &t)
            .unwrap();
    }
    std::fs::write(dir.path().join("notes.md"), "# not a table").unwrap();
    let lib = local("raw", dir.path(), None);
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(vec![lib], vec![]);
    let sql = "SELECT (SELECT sum(amount) FROM raw.sales_2024) || '/' || \
               (SELECT sum(x) FROM raw.p) || '/' || (SELECT sum(x) FROM raw.book)";
    // The workbook's whole numbers read as whole numbers, as the Parquet's do.
    assert_eq!(one(&query(&mut ws, e, sql)), "6.0/9/9");
    let held: Vec<String> = ws.libraries()["raw"]
        .copies()
        .map(|(v, _)| v.clone())
        .collect();
    assert_eq!(
        held,
        ["\"raw\".main.\"book\""],
        "only the workbook is copied"
    );
}

/// DuckDB scans UTF-8 only: a Windows-1252 or UTF-16 file is queried
/// through a UTF-8 copy, a folder member and a bare file alike.
#[test]
fn a_library_reads_a_legacy_or_utf16_csv_through_a_utf8_copy() {
    let dir = tempfile::tempdir().unwrap();
    let text = "name\nM\u{fc}ller\nK\u{f6}ln\n";
    std::fs::write(
        dir.path().join("west.csv"),
        encoding_rs::WINDOWS_1252.encode(text).0,
    )
    .unwrap();
    let utf16 = dir.path().join("east.csv");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&utf16, bytes).unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(
        vec![local("raw", dir.path(), None), local("east", &utf16, None)],
        vec![],
    );
    let sql = "SELECT (SELECT string_agg(name, '/' ORDER BY name) FROM raw.west) || '|' || \
               (SELECT string_agg(name, '/' ORDER BY name) FROM east)";
    assert_eq!(
        one(&query(&mut ws, e, sql)),
        "K\u{f6}ln/M\u{fc}ller|K\u{f6}ln/M\u{fc}ller"
    );
}

#[test]
fn a_bare_csv_library_is_its_own_name_and_sees_the_file_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.csv");
    std::fs::write(&path, "v\n1\n").unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(vec![local("big", &path, None)], vec![]);
    assert_eq!(
        one(&query(&mut ws, e.clone(), "SELECT sum(v) FROM big")),
        "1"
    );
    std::fs::write(&path, "v\n1\n2\n").unwrap();
    assert_eq!(one(&query(&mut ws, e, "SELECT sum(v) FROM big")), "3");
}

#[test]
fn a_copied_workbook_is_reused_until_the_file_changes() {
    let dir = tempfile::tempdir().unwrap();
    // One table in a format DuckDB does not read: Octa reads and copies it.
    let path = dir.path().join("w.arrow");
    let write = |v: i64| {
        let mut t = DataTable::empty();
        t.columns = vec![crate::data::ColumnInfo {
            name: "x".into(),
            data_type: "Int64".into(),
        }];
        t.rows = vec![vec![CellValue::Int(v)]];
        FormatRegistry::new()
            .reader_for_path(&path)
            .unwrap()
            .write_file(&path, &t)
            .unwrap();
    };
    write(1);
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(vec![local("w", &path, None)], vec![]);
    let sql = "SELECT sum(x) FROM w";
    assert_eq!(one(&query(&mut ws, e.clone(), sql)), "1");
    let first = ws.libraries()["w"]
        .copy_of("\"w\"")
        .unwrap()
        .file
        .path
        .clone();
    query(&mut ws, e.clone(), sql);
    let again = ws.libraries()["w"]
        .copy_of("\"w\"")
        .unwrap()
        .file
        .path
        .clone();
    assert_eq!(first, again, "unchanged file, same copy");
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(2);
    assert_eq!(one(&query(&mut ws, e, sql)), "2");
    let third = ws.libraries()["w"]
        .copy_of("\"w\"")
        .unwrap()
        .file
        .path
        .clone();
    assert_ne!(first, third);
    assert!(!first.exists(), "the old copy goes once nothing holds it");
}

#[test]
fn a_library_the_query_does_not_name_is_never_touched() {
    let lib = local("gone", Path::new("/no/such/place.duckdb"), None);
    assert!(
        Prepare::new(
            env(vec![lib.clone()], vec![]),
            "SELECT 'gone.x' AS t -- gone.y"
        )
        .is_none()
    );
    let mut ws = SqlWorkspace::new().unwrap();
    assert!(
        ws.use_libraries(env(vec![lib], vec![]), "SELECT 1")
            .unwrap()
            .notes
            .is_empty()
    );
    assert!(ws.libraries().is_empty());
}

#[test]
fn a_failing_library_says_why_and_the_others_still_work() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("g.csv");
    std::fs::write(&good, "v\n5\n").unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    let e = env(
        vec![
            local("broken", Path::new("/no/such/place.duckdb"), None),
            local("good", &good, None),
        ],
        vec![],
    );
    let notes = ws
        .use_libraries(e, "SELECT * FROM broken.main.t, good")
        .unwrap()
        .notes;
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("broken"));
    assert!(matches!(
        ws.libraries()["broken"].state,
        LibraryState::Failed(_)
    ));
    assert_eq!(ws.libraries()["good"].state, LibraryState::Ready);
    assert_eq!(one(&ws.execute("SELECT v FROM good").unwrap().table), "5");
}

#[test]
fn a_sealed_workspace_still_reads_its_libraries_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("a.csv");
    std::fs::write(&csv, "v\n1\n").unwrap();
    let other = dir.path().join("secret.csv");
    std::fs::write(&other, "v\n9\n").unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    let sql = "SELECT sum(v) FROM a";
    ws.use_libraries(env(vec![local("a", &csv, None)], vec![]), sql)
        .unwrap();
    ws.seal(None).unwrap();
    assert_eq!(one(&ws.execute(sql).unwrap().table), "1");
    let refused = ws.execute(&format!("SELECT * FROM read_csv('{}')", other.display()));
    assert!(refused.is_err());
}

/// A server DuckDB cannot attach, answered by an in-memory DuckDB, that
/// counts connections and keeps every statement it got.
struct Fake {
    db: duckdb::Connection,
    log: Arc<Mutex<Vec<String>>>,
    /// A statement holding this text is refused, as a server refuses SQL
    /// it does not speak.
    refuse: Arc<Mutex<Option<&'static str>>>,
}

impl DbConnector for Fake {
    fn list_schemas(&mut self, _: Option<&str>) -> Result<Vec<String>> {
        Ok(vec!["sales".into()])
    }
    fn list_tables(&mut self, _: Option<&str>, schema: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .db
            .prepare("SELECT table_name FROM information_schema.tables WHERE table_schema = ?")?;
        Ok(stmt.query_map([schema], |r| r.get(0))?.flatten().collect())
    }
    fn query(&mut self, sql: &str) -> Result<DataTable> {
        self.log.lock().unwrap().push(sql.to_string());
        if let Some(word) = *self.refuse.lock().unwrap()
            && sql.contains(word)
        {
            bail!("the server does not speak {word}");
        }
        crate::sql::query_table(&self.db, sql, true)
    }
    fn engine(&self) -> DbEngine {
        DbEngine::Exasol
    }
    fn fetch_batches(
        &mut self,
        sql: &str,
        _: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let t = self.query(sql)?;
        if t.row_count() > 0 {
            sink(t)?;
        }
        Ok(())
    }
    fn execute(&mut self, _: &str) -> Result<u64> {
        Ok(0)
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: crate::db::DbWriteMode,
        _: &DataTable,
    ) -> Result<crate::db::DbWriteReport> {
        bail!("read only")
    }
}

struct Server {
    connects: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
    connect: ConnectFn,
    refuse: Arc<Mutex<Option<&'static str>>>,
}

fn server(rows: i64) -> Server {
    server_with(&format!(
        "CREATE TABLE sales.orders AS \
         SELECT range AS id, range * 10 AS amount FROM range({rows}); \
         CREATE TABLE sales.items AS SELECT 1 AS n;"
    ))
}

/// A fake server whose schema `sales` holds what `tables` makes.
fn server_with(tables: &str) -> Server {
    let connects = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let refuse = Arc::new(Mutex::new(None));
    let (c, l, r) = (connects.clone(), log.clone(), refuse.clone());
    let tables = tables.to_string();
    let connect: ConnectFn = Arc::new(move |_| {
        c.fetch_add(1, Ordering::SeqCst);
        let db = duckdb::Connection::open_in_memory()?;
        db.execute_batch(&format!(
            "CREATE SCHEMA sales; {tables} \
             CREATE SCHEMA sys; CREATE VIEW sys.exa_all_columns AS SELECT \
             table_schema AS column_schema, table_name AS column_table, column_name, \
             ordinal_position AS column_ordinal_position, data_type AS column_type, \
             is_nullable = 'YES' AS column_is_nullable \
             FROM information_schema.columns;"
        ))?;
        Ok(Box::new(Fake {
            db,
            log: l.clone(),
            refuse: r.clone(),
        }) as Box<dyn DbConnector>)
    });
    Server {
        connects,
        log,
        connect,
        refuse,
    }
}

fn exasol(id: &str) -> DbConnection {
    let mut c = DbConnection::file(id.into(), "Warehouse", DbEngine::Exasol, "", false);
    c.engine = DbEngine::Exasol;
    c.host = "exa.example".into();
    c
}

fn schema_lib(name: &str, conn: &str) -> Library {
    Library::new(
        name,
        LibrarySource::Db {
            connection: conn.into(),
            catalog: None,
            schema: Some("sales".into()),
            table: None,
        },
    )
}

#[test]
fn a_fetched_table_reads_like_any_other_and_only_named_tables_travel() {
    let s = server(4);
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    let mut ws = SqlWorkspace::new().unwrap();
    assert_eq!(
        one(&query(&mut ws, e, "SELECT sum(amount) FROM wh.orders")),
        "60"
    );
    let log = s.log.lock().unwrap().clone();
    assert!(log.iter().all(|q| !q.contains("items")), "{log:?}");
    assert_eq!(s.connects.load(Ordering::SeqCst), 1);
    let members = ws.libraries()["wh"].members.clone().unwrap();
    assert_eq!(members.len(), 2, "the listing names every table");
}

#[test]
fn the_row_cap_cuts_a_fetch_and_says_so_unless_the_library_fetches_all() {
    let s = server(10);
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    e.row_cap = 4;
    let mut ws = SqlWorkspace::new().unwrap();
    // Rows the server sends, not a count it makes, so the cap shows.
    let sql = "SELECT count(*) FROM (SELECT id FROM wh.orders)";
    let _ = crate::formats::partial_reads::take();
    let notes = ws.use_libraries(e.clone(), sql).unwrap().notes;
    assert!(notes.is_empty(), "{notes:?}");
    let cut = crate::formats::partial_reads::take();
    assert_eq!(cut.len(), 1, "{cut:?}");
    assert_eq!(cut[0].path, std::path::PathBuf::from("wh.orders"));
    assert_eq!(cut[0].rows, 4);
    assert_eq!(ws.libraries()["wh"].cut, [("wh.orders".to_string(), 4)]);
    assert_eq!(one(&ws.execute(sql).unwrap().table), "4");

    e.libraries[0].fetch_all = true;
    let mut ws = SqlWorkspace::new().unwrap();
    assert_eq!(one(&query(&mut ws, e, sql)), "10");
}

#[test]
fn reuse_minutes_keep_a_copy_whose_source_cannot_tell_and_zero_fetches_again() {
    let s = server(3);
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    let mut ws = SqlWorkspace::new().unwrap();
    // A read, not a count: a count runs on the server and is never kept.
    let sql = "SELECT id FROM wh.orders";
    query(&mut ws, e.clone(), sql);
    query(&mut ws, e.clone(), sql);
    let fetches = |s: &Server| {
        s.log
            .lock()
            .unwrap()
            .iter()
            .filter(|q| q.contains("FROM \"sales\".\"orders\""))
            .count()
    };
    assert_eq!(fetches(&s), 2, "0 minutes: every query fetches");
    e.reuse_minutes = 10;
    query(&mut ws, e.clone(), sql);
    query(&mut ws, e, sql);
    assert_eq!(fetches(&s), 2, "within the minutes the copy is reused");
}

#[test]
fn nothing_connects_until_a_query_names_the_library_and_then_only_that_one() {
    let a = server(1);
    let b = server(1);
    let mut e = env(
        vec![schema_lib("wa", "db-a"), schema_lib("wb", "db-b")],
        vec![exasol("db-a"), exasol("db-b")],
    );
    let (ca, cb) = (a.connect.clone(), b.connect.clone());
    e.connect = Some(Arc::new(
        move |db: &DbConnection| {
            if db.id == "db-a" { ca(db) } else { cb(db) }
        },
    ));
    let mut ws = SqlWorkspace::new().unwrap();
    // The name check, a query naming nothing, and listing what is known.
    let _ = crate::sql::library::usable(&e.libraries);
    query(&mut ws, e.clone(), "SELECT 1");
    let _ = ws.libraries();
    assert_eq!(
        a.connects.load(Ordering::SeqCst) + b.connects.load(Ordering::SeqCst),
        0
    );
    query(&mut ws, e, "SELECT count(*) FROM wa.orders");
    assert_eq!(a.connects.load(Ordering::SeqCst), 1);
    assert_eq!(b.connects.load(Ordering::SeqCst), 0);
}

#[test]
fn a_table_the_library_does_not_have_is_left_alone() {
    let s = server(1);
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    let mut ws = SqlWorkspace::new().unwrap();
    // `wh` is also an alias here; `wh.amount` names a column, not a table.
    let notes = ws
        .use_libraries(e, "SELECT wh.amount FROM wh.orders AS wh")
        .unwrap()
        .notes;
    assert!(notes.is_empty(), "{notes:?}");
    let log = s.log.lock().unwrap().clone();
    // Read as a table, `amount` would be fetched as `"sales"."amount"`.
    assert!(log.iter().all(|q| !q.contains(".\"amount\"")), "{log:?}");
}

/// The fetches the fake server got, in order.
fn fetches(s: &Server) -> Vec<String> {
    s.log
        .lock()
        .unwrap()
        .iter()
        .filter(|q| q.contains("FROM \"sales\".\"orders\""))
        .cloned()
        .collect()
}

/// Only the columns a query mentions travel, and the conditions on the
/// table alone; the answer is the one the whole table gives.
#[test]
fn a_fetch_carries_the_columns_and_conditions_the_query_puts_on_the_table() {
    let s = server(10);
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    let mut ws = SqlWorkspace::new().unwrap();
    let got = one(&query(
        &mut ws,
        e.clone(),
        "SELECT sum(amount) FROM wh.orders WHERE id >= 5 AND id + 0 < 8",
    ));
    assert_eq!(got, "180");
    let sent = fetches(&s);
    assert_eq!(
        sent,
        ["SELECT \"AMOUNT\", \"ID\" FROM \"sales\".\"orders\" WHERE \"ID\" >= 5"]
            .map(str::to_string)
            .map(|q| q.replace("AMOUNT", "amount").replace("ID", "id")),
        "{sent:?}"
    );

    // The same in a CTE joined to something local.
    let s = server(10);
    e.connect = Some(s.connect.clone());
    let mut ws = SqlWorkspace::new().unwrap();
    let got = one(&query(
        &mut ws,
        e,
        "WITH big AS (SELECT id FROM wh.orders WHERE amount > 50) \
         SELECT count(*) FROM big JOIN range(100) r ON r.range = big.id",
    ));
    assert_eq!(got, "4");
    assert!(
        fetches(&s)[0].ends_with("WHERE \"amount\" > 50"),
        "{:?}",
        fetches(&s)
    );
}

/// A two-column copy inside the reuse window does not serve a whole-table
/// query; a copy filtered by A serves A AND B.
#[test]
fn a_copy_is_reused_only_when_it_covers_the_query() {
    let s = server(10);
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    e.reuse_minutes = 10;
    let mut ws = SqlWorkspace::new().unwrap();
    query(
        &mut ws,
        e.clone(),
        "SELECT id FROM wh.orders WHERE amount > 10",
    );
    query(
        &mut ws,
        e.clone(),
        "SELECT id FROM wh.orders WHERE amount > 10 AND id < 5",
    );
    assert_eq!(
        fetches(&s).len(),
        1,
        "A AND B reuses the copy of A: {:?}",
        fetches(&s)
    );
    let all = query(&mut ws, e, "SELECT * FROM wh.orders");
    assert_eq!(all.row_count(), 10);
    let sent = fetches(&s);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1], "SELECT * FROM \"sales\".\"orders\"");
}

/// `wh.orders` for the aggregate tests: text with NULLs and mixed case,
/// whole numbers, and fractions with NULLs.
const GROUPED: &str = "SELECT range AS id, range * 10 AS amount, \
    CASE range % 3 WHEN 0 THEN 'a' WHEN 1 THEN 'B' END AS g, \
    CASE WHEN range % 4 = 0 THEN NULL ELSE range / 2 END AS v FROM range(20)";

fn grouped_server() -> (Server, LibraryEnv) {
    let s = server_with(&format!("CREATE TABLE sales.orders AS {GROUPED};"));
    let mut e = env(vec![schema_lib("wh", "db-x")], vec![exasol("db-x")]);
    e.connect = Some(s.connect.clone());
    (s, e)
}

/// What DuckDB answers `sql` with when `wh.orders` is a table of its own.
fn local_answer(sql: &str) -> DataTable {
    let db = duckdb::Connection::open_in_memory().unwrap();
    db.execute_batch(&format!(
        "ATTACH ':memory:' AS wh; CREATE TABLE wh.orders AS {GROUPED}"
    ))
    .unwrap();
    crate::sql::query_table(&db, sql, false).unwrap()
}

fn assert_same(sql: &str, got: &DataTable, want: &DataTable) {
    let names = |t: &DataTable| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let rows = |t: &DataTable| {
        (0..t.row_count())
            .map(|r| {
                (0..t.col_count())
                    .map(|c| t.get(r, c).map(|v| v.to_string()).unwrap_or_default())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(names(got), names(want), "{sql}");
    assert_eq!(rows(got), rows(want), "{sql}");
}

/// The statements that went to the server as a grouped query.
fn grouped_sent(s: &Server) -> Vec<String> {
    fetches(s)
        .into_iter()
        .filter(|q| q.contains("AS octa_"))
        .collect()
}

#[test]
fn a_select_that_only_groups_runs_on_the_server_and_answers_as_duckdb_would() {
    for sql in [
        "SELECT g, count(*), count(v), count(DISTINCT g), sum(amount), avg(v), min(v), max(id) \
         FROM wh.orders GROUP BY g ORDER BY g",
        "SELECT count(*) AS n FROM wh.orders WHERE amount > 20 AND g = 'a'",
        "WITH t AS (SELECT g, sum(amount) AS s FROM wh.orders GROUP BY g) \
         SELECT * FROM t ORDER BY s DESC LIMIT 2",
        "SELECT max(s) FROM (SELECT g, sum(amount) AS s FROM wh.orders \
         WHERE v IS NOT NULL GROUP BY g)",
        "SELECT g, count(*) AS n FROM wh.orders GROUP BY g HAVING count(*) > 6 ORDER BY n DESC, g",
        "SELECT g, sum(amount) / count(*), rank() OVER (ORDER BY sum(amount) DESC) \
         FROM wh.orders GROUP BY g ORDER BY 3, 1",
        "SELECT o.g AS grp, max(o.v) FROM wh.orders AS o WHERE o.id IN (1, 2, 3, 7) \
         GROUP BY o.g ORDER BY grp",
        "SELECT o.g AS g, count(*) FROM wh.orders AS o GROUP BY o.g ORDER BY g",
        "SELECT id FROM wh.orders WHERE amount > (SELECT avg(amount) FROM wh.orders) ORDER BY id",
        "SELECT v, count(*) FROM wh.orders GROUP BY v ORDER BY count(*) DESC, v NULLS FIRST LIMIT 3",
    ] {
        let (s, e) = grouped_server();
        let mut ws = SqlWorkspace::new().unwrap();
        let used = ws.use_libraries(e, sql).unwrap();
        assert!(used.notes.is_empty(), "{sql}: {:?}", used.notes);
        assert_eq!(used.pushed, ["wh.orders"], "{sql}");
        assert_ne!(used.query, sql);
        assert_same(
            sql,
            &ws.execute(&used.query).unwrap().table,
            &local_answer(sql),
        );
        assert!(!grouped_sent(&s).is_empty(), "{sql}");
    }
}

#[test]
fn a_table_every_select_of_which_ran_on_the_server_is_not_fetched() {
    let (s, e) = grouped_server();
    let sql = "SELECT g, count(*) FROM wh.orders GROUP BY g ORDER BY g";
    let mut ws = SqlWorkspace::new().unwrap();
    query(&mut ws, e, sql);
    let sent = fetches(&s);
    assert!(sent.iter().all(|q| q.contains("AS octa_")), "{sent:?}");
    // Read elsewhere in the statement, it is fetched as well.
    let (s, e) = grouped_server();
    let sql = "SELECT id FROM wh.orders WHERE amount > (SELECT avg(amount) FROM wh.orders)";
    query(&mut SqlWorkspace::new().unwrap(), e, sql);
    assert_eq!(fetches(&s).len(), 2, "{:?}", fetches(&s));
}

#[test]
fn a_limit_goes_along_only_after_an_order_the_server_cannot_answer_differently() {
    let (s, e) = grouped_server();
    query(
        &mut SqlWorkspace::new().unwrap(),
        e,
        "SELECT v, count(*) AS n FROM wh.orders GROUP BY v ORDER BY n DESC, v LIMIT 3 OFFSET 1",
    );
    let sent = grouped_sent(&s);
    assert!(sent[0].ends_with(" LIMIT 4"), "{sent:?}");
    // Text sorts by each server's collation: the order and limit stay here.
    let (s, e) = grouped_server();
    let sql = "SELECT g, count(*) FROM wh.orders GROUP BY g ORDER BY g LIMIT 1";
    let got = query(&mut SqlWorkspace::new().unwrap(), e, sql);
    let sent = grouped_sent(&s);
    assert!(
        !sent[0].contains(" LIMIT ") && !sent[0].contains(" ORDER BY "),
        "{sent:?}"
    );
    assert_same(sql, &got, &local_answer(sql));
}

#[test]
fn a_select_a_server_could_answer_differently_stays_local() {
    for sql in [
        "SELECT min(g) FROM wh.orders",
        "SELECT g, median(v) FROM wh.orders GROUP BY g ORDER BY g",
        "SELECT g AS amount, count(*) FROM wh.orders GROUP BY g ORDER BY 1",
        "SELECT o.g, (SELECT count(*) FROM wh.orders AS i WHERE i.g = o.g) \
         FROM wh.orders AS o ORDER BY 1, 2",
        "SELECT g, count(*) FROM wh.orders WHERE upper(g) = 'A' GROUP BY g",
    ] {
        let (s, e) = grouped_server();
        let mut ws = SqlWorkspace::new().unwrap();
        let used = ws.use_libraries(e, sql).unwrap();
        assert!(used.pushed.is_empty(), "{sql}");
        assert_eq!(used.query, sql);
        assert!(grouped_sent(&s).is_empty(), "{sql}");
        assert_same(
            sql,
            &ws.execute(&used.query).unwrap().table,
            &local_answer(sql),
        );
    }
}

#[test]
fn a_server_that_refuses_the_grouped_query_gets_the_plain_fetch() {
    let (s, e) = grouped_server();
    *s.refuse.lock().unwrap() = Some("AS octa_");
    let sql = "SELECT g, count(*) FROM wh.orders GROUP BY g ORDER BY g";
    let mut ws = SqlWorkspace::new().unwrap();
    let used = ws.use_libraries(e, sql).unwrap();
    assert!(used.notes.is_empty(), "{:?}", used.notes);
    assert!(used.pushed.is_empty());
    assert_same(
        sql,
        &ws.execute(&used.query).unwrap().table,
        &local_answer(sql),
    );
}

#[test]
fn a_job_runs_what_reads_the_servers_answer_and_hands_it_back() {
    let (_s, e) = grouped_server();
    let sql = "SELECT g, count(*) AS n FROM wh.orders GROUP BY g ORDER BY g";
    let ws = SqlWorkspace::new().unwrap();
    let prepare = Prepare::new(e, sql).unwrap();
    let (job, _) = ws
        .run_job(
            None,
            Some(prepare),
            Some(crate::sql::JobQuery {
                sql: sql.to_string(),
                page_rows: 100,
                slot: 7,
            }),
        )
        .unwrap();
    let done = job();
    let ran = done.ran.expect("rewritten");
    assert!(ran.contains("__octa_push_"), "{ran}");
    assert_eq!(done.pushed.len(), 1);
    let got = done.query.unwrap().unwrap().outcome.table;
    assert_same(sql, &got, &local_answer(sql));
    // The answer stays for a later write-back until the editor lets it go.
    let mut ws = ws;
    assert!(ws.execute(&ran).is_ok());
    ws.drop_pushed(&done.pushed);
    assert!(ws.execute(&ran).is_err());
}

fn object(name: &str, prefix: bool) -> crate::cloud::ObjectEntry {
    crate::cloud::ObjectEntry {
        name: name.into(),
        key: format!("raw/{name}"),
        is_prefix: prefix,
        size: None,
        modified: None,
        etag: None,
        version: None,
    }
}

/// The tree names a cloud folder's tables as a query does: readable files
/// only, by stem, made plain and unique.
#[test]
fn a_cloud_folder_names_its_readable_files_like_a_query() {
    let members = object_members(&[
        object("orders.csv", false),
        object("orders.parquet", false),
        object("notes.unknownext", false),
        object("sub/", true),
    ]);
    let names: Vec<_> = members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0], "orders");
    assert_ne!(names[1], "orders", "{names:?}");
}

/// A DuckDB file lists schema and table; a missing file says why.
#[test]
fn a_duckdb_file_lists_its_tables_with_their_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE SCHEMA s; CREATE TABLE s.items(a INT); CREATE TABLE t(b INT);")
        .unwrap();
    let members = file_members_cached(&path).unwrap();
    let got: Vec<_> = members
        .iter()
        .map(|m| format!("{}.{}", m.schema.as_deref().unwrap_or("?"), m.name))
        .collect();
    assert_eq!(got, ["main.t", "s.items"]);
    assert!(file_members_cached(&dir.path().join("gone.duckdb")).is_err());
}

// -- Subfolders ------------------------------------------------------------

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn parquet_file(path: &Path, select: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY ({select}) TO '{}' (FORMAT parquet)",
            path.display()
        ))
        .unwrap();
}

fn folder_lib(name: &str, dir: &Path, mode: Subfolders) -> Library {
    let mut lib = local(name, dir, None);
    lib.subfolders = mode;
    lib
}

fn columns(t: &DataTable) -> Vec<String> {
    t.columns.iter().map(|c| c.name.clone()).collect()
}

#[test]
fn each_file_is_a_table_with_its_folder_as_the_schema() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("customers.csv"), "id\n1\n2\n");
    write(&dir.path().join("crm/contacts.csv"), "id\n1\n2\n3\n");
    write(&dir.path().join("crm/leads.csv"), "id\n9\n");
    let lib = folder_lib("raw", dir.path(), Subfolders::Files);
    let mut ws = SqlWorkspace::new().unwrap();
    let t = query(
        &mut ws,
        env(vec![lib], vec![]),
        "SELECT (SELECT count(*) FROM raw.customers) * 100 \
               + (SELECT count(*) FROM raw.crm.contacts) * 10 \
               + (SELECT count(*) FROM raw.crm.leads)",
    );
    assert_eq!(one(&t), "231");
}

#[test]
fn each_folder_is_a_table_with_folder_keys_as_columns_and_says_what_it_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let orders = dir.path().join("orders");
    parquet_file(
        &orders.join("year=2026/month=10/a.parquet"),
        "SELECT 1 AS id",
    );
    parquet_file(
        &orders.join("year=2026/month=11/b.parquet"),
        "SELECT 2 AS id UNION ALL SELECT 3",
    );
    write(&orders.join("_SUCCESS"), "");
    write(&dir.path().join("customers/part-0.csv"), "id\n7\n");
    let lib = folder_lib("lake", dir.path(), Subfolders::Folders);
    let mut ws = SqlWorkspace::new().unwrap();
    let sql = "SELECT month, count(*) AS n FROM lake.orders GROUP BY month ORDER BY month";
    let used = ws
        .use_libraries(env(vec![lib.clone()], vec![]), sql)
        .unwrap();
    assert_eq!(used.notes.len(), 1, "{:?}", used.notes);
    assert!(used.notes[0].contains("1 "), "{:?}", used.notes);
    let t = ws.execute(&used.query).unwrap().table;
    assert_eq!(columns(&t), ["month", "n"]);
    let got: Vec<String> = t
        .rows
        .iter()
        .map(|r| format!("{}={}", r[0], r[1]))
        .collect();
    assert_eq!(got, ["10=1", "11=2"]);
    let t = query(
        &mut ws,
        env(vec![lib], vec![]),
        "SELECT id FROM lake.customers",
    );
    assert_eq!(one(&t), "7");
}

#[test]
fn files_of_one_name_get_a_folder_column_that_never_hides_a_real_one() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("orders.csv"), "id,folder\n1,mine\n");
    write(
        &dir.path().join("2026-11-01/orders.csv"),
        "id,folder\n2,mine\n",
    );
    write(&dir.path().join("2026-11-02/refunds.csv"), "id\n5\n");
    let lib = folder_lib("exports", dir.path(), Subfolders::Names);
    let mut ws = SqlWorkspace::new().unwrap();
    let t = query(
        &mut ws,
        env(vec![lib], vec![]),
        "SELECT id, folder, folder_2 FROM exports.orders ORDER BY id",
    );
    let got: Vec<String> = t
        .rows
        .iter()
        .map(|r| format!("{}|{}|{}", r[0], r[1], r[2]))
        .collect();
    assert_eq!(got, ["1|mine|", "2|mine|2026-11-01"]);
}

#[test]
fn the_folder_is_one_table_under_the_library_name() {
    let dir = tempfile::tempdir().unwrap();
    parquet_file(&dir.path().join("year=2025/a.parquet"), "SELECT 1 AS id");
    parquet_file(&dir.path().join("year=2026/b.parquet"), "SELECT 2 AS id");
    let lib = folder_lib("sales", dir.path(), Subfolders::OneTable);
    let mut ws = SqlWorkspace::new().unwrap();
    let t = query(
        &mut ws,
        env(vec![lib], vec![]),
        "SELECT string_agg(year || ':' || id, ',' ORDER BY year) FROM sales",
    );
    assert_eq!(one(&t), "2025:1,2026:2");
}

#[test]
fn a_delta_folder_read_any_other_way_is_refused_never_read_as_parts() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("_delta_log/00000000000000000000.json"),
        "{}\n",
    );
    parquet_file(&dir.path().join("part-0.parquet"), "SELECT 1 AS id");
    for mode in [Subfolders::Off, Subfolders::Files] {
        let lib = folder_lib("t", dir.path(), mode);
        let mut ws = SqlWorkspace::new().unwrap();
        let used = ws
            .use_libraries(env(vec![lib], vec![]), "SELECT * FROM t.part_0")
            .unwrap();
        let note = used.notes.join(" ");
        assert!(
            note.contains(
                &crate::i18n::t_english("library.lake_needs_one_table")
                    .replace("{format}", "Delta")
            ),
            "{mode:?}: {note}"
        );
        assert!(ws.execute(&used.query).is_err(), "{mode:?} read a part");
    }
}

#[test]
fn a_sealed_workspace_reads_every_file_of_a_union() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("a/x.csv"), "v\n1\n");
    write(&dir.path().join("b/x.csv"), "v\n2\n");
    let lib = folder_lib("d", dir.path(), Subfolders::Names);
    let mut ws = SqlWorkspace::new().unwrap();
    let sql = "SELECT sum(v) FROM d.x";
    ws.use_libraries(env(vec![lib], vec![]), sql).unwrap();
    ws.seal(None).unwrap();
    assert_eq!(one(&ws.execute(sql).unwrap().table), "3");
}

#[test]
fn test_connection_counts_the_tables_each_choice_maps() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("top.csv"), "v\n1\n");
    write(&dir.path().join("a/x.csv"), "v\n1\n");
    write(&dir.path().join("b/x.csv"), "v\n1\n");
    for (mode, n) in [
        (Subfolders::Off, super::super::reach::Reached::Tables(1)),
        (Subfolders::Files, super::super::reach::Reached::Tables(3)),
        (Subfolders::Folders, super::super::reach::Reached::Tables(3)),
        (Subfolders::Names, super::super::reach::Reached::Tables(2)),
        (Subfolders::OneTable, super::super::reach::Reached::Table),
    ] {
        let lib = folder_lib("d", dir.path(), mode);
        let e = env(vec![lib.clone()], vec![]);
        assert_eq!(super::super::reach::reach(&lib, &e).unwrap(), n, "{mode:?}");
    }
}

#[test]
fn a_cloud_folder_past_the_listing_limit_stops_and_says_so() {
    use crate::cloud::CloudProvider as _;
    let provider = crate::cloud::ObjectStoreProvider::new(std::sync::Arc::new(
        object_store::memory::InMemory::new(),
    ));
    for i in 0..5 {
        provider
            .put(&format!("raw/d{i}/p.csv"), b"a\n1\n".to_vec())
            .unwrap();
    }
    let stop = AtomicBool::new(false);
    let err = cloud_tree(&provider, "raw/", Subfolders::Folders, &stop, 3)
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        crate::i18n::t("library.too_many_objects").replace("{count}", "3")
    );
    // Exactly at the limit is not past it.
    let (_, files) = cloud_tree(&provider, "raw/", Subfolders::Folders, &stop, 5).unwrap();
    assert_eq!(files.len(), 5);
}

fn gz(path: &Path, text: &str) {
    use std::io::Write as _;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut e = flate2::write::GzEncoder::new(
        std::fs::File::create(path).unwrap(),
        flate2::Compression::default(),
    );
    e.write_all(text.as_bytes()).unwrap();
    e.finish().unwrap();
}

#[test]
fn a_gzipped_file_is_a_table_like_its_plain_twin() {
    let dir = tempfile::tempdir().unwrap();
    gz(&dir.path().join("orders.csv.gz"), "id,name\n1,a\n2,b\n");
    write(&dir.path().join("plain.csv"), "id\n3\n");
    gz(
        &dir.path().join("events.jsonl.gz"),
        "{\"id\":1}\n{\"id\":2}\n{\"id\":3}\n",
    );
    // Each file a table, named without `.csv.gz`.
    let folder = folder_lib("raw", dir.path(), Subfolders::Off);
    let mut ws = SqlWorkspace::new().unwrap();
    let t = query(
        &mut ws,
        env(vec![folder], vec![]),
        "SELECT (SELECT count(*) FROM raw.orders) * 100 \
               + (SELECT count(*) FROM raw.plain) * 10 \
               + (SELECT count(*) FROM raw.events)",
    );
    assert_eq!(one(&t), "213");
    // A library on the file itself reads its rows, not its bytes.
    let file = local("orders", &dir.path().join("orders.csv.gz"), None);
    let t = query(
        &mut ws,
        env(vec![file], vec![]),
        "SELECT * FROM orders ORDER BY id",
    );
    assert_eq!(columns(&t), ["id", "name"]);
    assert_eq!(t.rows.len(), 2);
}

#[test]
fn a_gzipped_file_duckdb_cannot_scan_is_unpacked_for_octas_reader() {
    let dir = tempfile::tempdir().unwrap();
    let xml = "<rows><row><id>1</id></row><row><id>2</id></row></rows>";
    write(&dir.path().join("t.xml"), xml);
    gz(&dir.path().join("packed/t.xml.gz"), xml);
    let mut ws = SqlWorkspace::new().unwrap();
    let plain = local("plain", &dir.path().join("t.xml"), None);
    let packed = local("packed", &dir.path().join("packed/t.xml.gz"), None);
    let a = query(&mut ws, env(vec![plain], vec![]), "SELECT * FROM plain");
    let b = query(&mut ws, env(vec![packed], vec![]), "SELECT * FROM packed");
    assert_eq!(columns(&b), columns(&a));
    assert_eq!(b.rows.len(), a.rows.len());
}

#[test]
fn a_gzipped_cloud_object_is_a_member_named_without_its_extensions() {
    let e = crate::cloud::ObjectEntry {
        name: "US1.csv.gz".into(),
        key: "csv.gz/by_station/US1.csv.gz".into(),
        is_prefix: false,
        size: None,
        modified: None,
        etag: None,
        version: None,
    };
    assert!(is_member_object(&FormatRegistry::new(), &e));
    // Named as its plain twin `US1.csv` would be.
    assert_eq!(object_names(&[e])[0].0, "us1");
    assert_eq!(scannable(Path::new("x.csv.gz")), Some(ScanKind::Csv));
    assert_eq!(scannable(Path::new("x.json.zst")), Some(ScanKind::Json));
    // DuckDB reads no gzipped Parquet: Octa unpacks that one.
    assert_eq!(scannable(Path::new("x.parquet.gz")), None);
    // A downloaded copy keeps both, so DuckDB still knows what it holds.
    assert_eq!(kept_ext("US1.csv.gz"), "csv.gz");
    assert_eq!(kept_ext("a.parquet"), "parquet");
}

/// The user's report, 2026-11-29: a workbook library of two sheets queried
/// by its name alone answered `Table with name test does not exist! Did you
/// mean "sqlite_temp_master"?`.
#[test]
fn a_library_of_tables_named_alone_says_to_name_one_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    let mut book = rust_xlsxwriter::Workbook::new();
    for sheet in ["Sheet1", "Sheet2"] {
        book.add_worksheet()
            .set_name(sheet)
            .unwrap()
            .write(0, 0, "a")
            .unwrap()
            .write(1, 0, 1)
            .unwrap();
    }
    book.save(&path).unwrap();
    let lib = local("test", &path, None);
    let mut ws = SqlWorkspace::new().unwrap();
    let sql = "SELECT * FROM test";
    let used = ws
        .use_libraries(env(vec![lib.clone()], vec![]), sql)
        .unwrap();
    let error = format!("{:#}", ws.execute(&used.query).unwrap_err());
    let told = crate::sql::library::refs::with_library_hint(
        error,
        &[lib],
        ws.libraries(),
        crate::i18n::t_english,
    );
    assert_eq!(
        told,
        "test is a library, not a table. Name one of its tables, for example test.sheet1."
    );
    // Named in full, the same library answers.
    assert_eq!(
        one(&query(
            &mut ws,
            env(vec![local("test", &path, None)], vec![]),
            "SELECT a FROM test.sheet2"
        )),
        "1"
    );
}
