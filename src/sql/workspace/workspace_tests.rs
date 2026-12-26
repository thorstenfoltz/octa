//! Unit tests for [`workspace`](workspace). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::attach::{AttachStrategy, attach_kind_for, duckdb_attach_sql, mask_password};
use super::*;
use crate::data::{CellValue, ColumnInfo};
use crate::sql::QueryKind;

fn simple_table(name_col: &str, name_val: &str, score: f64) -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "id".into(),
                data_type: "Int64".into(),
            },
            ColumnInfo {
                name: name_col.into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "score".into(),
                data_type: "Float64".into(),
            },
        ],
        rows: vec![vec![
            CellValue::Int(1),
            CellValue::String(name_val.into()),
            CellValue::Float(score),
        ]],
        ..DataTable::empty()
    }
}

#[test]
fn dedupe_appends_suffix() {
    let existing: std::collections::HashSet<String> =
        ["customers".to_string()].into_iter().collect();
    let name = dedupe_sql_name("Customers", |s| existing.contains(s));
    assert_eq!(name, "customers_2");
}

#[test]
fn sanitize_replaces_unsafe_chars() {
    assert_eq!(sanitize_sql_name("My File 2024.csv"), "my_file_2024_csv");
    assert_eq!(sanitize_sql_name("2024 data"), "t_2024_data");
    assert_eq!(sanitize_sql_name("___"), "table");
}

#[test]
fn workspace_round_trips_single_table() {
    let mut ws = SqlWorkspace::new().unwrap();
    let t = simple_table("name", "Alice", 9.5);
    ws.set_active_table(&t).unwrap();
    let out = ws.execute("SELECT id, score FROM data").unwrap();
    assert_eq!(out.kind, QueryKind::Select);
    assert_eq!(out.table.row_count(), 1);
    assert_eq!(out.table.col_count(), 2);
}

#[test]
fn workspace_supports_join_across_two_tables() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "Alice", 9.5))
        .unwrap();
    ws.add_table(
        "extra",
        &simple_table("label", "Tier-1", 99.0),
        TableOrigin::TabClone("extra".into()),
    )
    .unwrap();
    let out = ws
        .execute("SELECT d.name, e.label FROM data d JOIN extra e ON d.id = e.id")
        .unwrap();
    assert_eq!(out.table.row_count(), 1);
    assert_eq!(out.table.col_count(), 2);
}

#[test]
fn add_table_replaces_existing_registration() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.add_table(
        "foo",
        &simple_table("name", "v1", 1.0),
        TableOrigin::ActiveTab,
    )
    .unwrap();
    ws.add_table(
        "foo",
        &simple_table("name", "v2", 2.0),
        TableOrigin::ActiveTab,
    )
    .unwrap();
    let out = ws.execute("SELECT name FROM foo").unwrap();
    assert_eq!(out.table.get(0, 0).unwrap().to_string(), "v2");
}

#[test]
fn duckdb_attach_sql_builds_each_dialect() {
    let mut conn = crate::db::DbConnection {
        id: "db-1".into(),
        name: "prod".into(),
        engine: crate::db::DbEngine::Postgres,
        host: "db.example.com".into(),
        port: 5432,
        database: "app".into(),
        username: "octa".into(),
        auth: crate::db::DbAuth::Password,
        allow_writes: false,
        oauth_client_id: None,
        oauth_tenant: None,
        athena_workgroup: None,
        athena_output_location: None,
        datetimeoffset_as_timestamp: false,
        also_show: Vec::new(),
        srv: false,
        auth_database: None,
        ssh: None,
        query_timeout_secs: crate::db::DEFAULT_QUERY_TIMEOUT_SECS,
        tls: Default::default(),
        tunnel_port: None,
    };
    assert_eq!(
        duckdb_attach_sql(&conn, "pw", "prod", true).unwrap(),
        "ATTACH 'host=db.example.com port=5432 dbname=app user=octa password=pw \
         sslmode=prefer' AS \"prod\" (TYPE postgres, READ_ONLY)"
    );
    conn.engine = crate::db::DbEngine::MySql;
    conn.port = 3306;
    assert_eq!(
        duckdb_attach_sql(&conn, "pw", "prod", true).unwrap(),
        "ATTACH 'host=db.example.com port=3306 database=app user=octa password=pw \
         ssl_mode=preferred' AS \"prod\" (TYPE mysql, READ_ONLY)"
    );
    // The writable form (the server-to-server copy's target) drops READ_ONLY.
    let writable = duckdb_attach_sql(&conn, "pw", "prod", false).unwrap();
    assert!(writable.ends_with("(TYPE mysql)"), "{writable}");
}

#[test]
fn duckdb_attach_sql_carries_the_ssl_mode_or_refuses() {
    use crate::db::tls::{DbTls, TlsMode};
    let mut conn = crate::db::DbConnection {
        id: "db-3".into(),
        name: "k8s".into(),
        engine: crate::db::DbEngine::Postgres,
        host: "db-rw.test.svc".into(),
        port: 55432,
        database: "app".into(),
        username: "u".into(),
        auth: crate::db::DbAuth::Password,
        allow_writes: false,
        oauth_client_id: None,
        oauth_tenant: None,
        athena_workgroup: None,
        athena_output_location: None,
        datetimeoffset_as_timestamp: false,
        also_show: Vec::new(),
        srv: false,
        auth_database: None,
        ssh: None,
        query_timeout_secs: crate::db::DEFAULT_QUERY_TIMEOUT_SECS,
        tls: DbTls {
            mode: TlsMode::VerifyFull,
            ca_file: Some("/ca.pem".into()),
            connect_via: Some("127.0.0.1".into()),
            ..Default::default()
        },
        tunnel_port: None,
    };
    // libpq checks the certificate for `host` and dials `hostaddr`.
    let sql = duckdb_attach_sql(&conn, "pw", "a", true).unwrap();
    assert!(
        sql.contains(
            "host=db-rw.test.svc hostaddr=127.0.0.1 port=55432 dbname=app user=u password=pw \
             sslmode=verify-full sslrootcert=/ca.pem"
        ),
        "{sql}"
    );
    // verify-full without a file checks the system's roots.
    conn.tls.ca_file = None;
    let sql = duckdb_attach_sql(&conn, "pw", "a", true).unwrap();
    assert!(
        sql.contains("sslmode=verify-full sslrootcert=system"),
        "{sql}"
    );
    // libpq refuses sslrootcert=system under verify-ca, so Octa says why.
    conn.tls.mode = TlsMode::VerifyCa;
    let err = duckdb_attach_sql(&conn, "pw", "a", true).unwrap_err();
    assert!(err.to_string().contains("CA file"), "{err}");
    // `require` with a root file would be verify-ca in libpq: not sent.
    conn.tls = DbTls {
        mode: TlsMode::Require,
        ca_file: Some("/ca.pem".into()),
        connect_via: None,
        ..Default::default()
    };
    let sql = duckdb_attach_sql(&conn, "pw", "a", true).unwrap();
    assert!(sql.contains("sslmode=require'"), "{sql}");
    // A token sign-in never goes unencrypted, on Attach either.
    conn.tls.mode = TlsMode::Prefer;
    conn.auth = crate::db::DbAuth::AzureAd;
    let sql = duckdb_attach_sql(&conn, "pw", "a", true).unwrap();
    assert!(sql.contains("sslmode=require'"), "{sql}");

    // DuckDB's MySQL extension checks a certificate only against a CA file.
    conn.engine = crate::db::DbEngine::MySql;
    conn.auth = crate::db::DbAuth::Password;
    conn.tls.mode = TlsMode::VerifyFull;
    conn.tls.ca_file = None;
    assert!(duckdb_attach_sql(&conn, "pw", "a", true).is_err());
    conn.tls.ca_file = Some("/ca.pem".into());
    let sql = duckdb_attach_sql(&conn, "pw", "a", true).unwrap();
    assert!(
        sql.contains("ssl_mode=verify_identity ssl_ca=/ca.pem"),
        "{sql}"
    );
}

#[test]
fn duckdb_attach_sql_escapes_awkward_values() {
    let mut conn = crate::db::DbConnection {
        id: "db-2".into(),
        name: "odd".into(),
        engine: crate::db::DbEngine::Postgres,
        host: "h".into(),
        port: 5432,
        database: "d b".into(),
        username: "u".into(),
        auth: crate::db::DbAuth::Password,
        allow_writes: false,
        oauth_client_id: None,
        oauth_tenant: None,
        athena_workgroup: None,
        athena_output_location: None,
        datetimeoffset_as_timestamp: false,
        also_show: Vec::new(),
        srv: false,
        auth_database: None,
        ssh: None,
        query_timeout_secs: crate::db::DEFAULT_QUERY_TIMEOUT_SECS,
        tls: Default::default(),
        tunnel_port: None,
    };
    let sql = duckdb_attach_sql(&conn, "p'w \\x", "a", true).unwrap();
    // libpq quoting inside ('' doubled for the outer SQL literal): the space
    // forces quotes, the quote and backslash are backslash-escaped.
    assert_eq!(
        sql,
        "ATTACH 'host=h port=5432 dbname=''d b'' user=u password=''p\\''w \\\\x'' \
         sslmode=prefer' AS \"a\" (TYPE postgres, READ_ONLY)"
    );
    // A failed ATTACH echoes the string as the extension parsed it ('' undone),
    // and a statement error would carry it doubled: neither shows the password.
    let parsed = sql["ATTACH '".len()..sql.find("' AS").unwrap()].replace("''", "'");
    let echo = format!("IO Error: Unable to connect to Postgres at \"{parsed}\": refused");
    for msg in [echo, sql] {
        let masked = mask_password(&msg, crate::db::DbEngine::Postgres, "p'w \\x");
        assert!(masked.contains("password=*** sslmode=prefer"), "{masked}");
        assert!(!masked.contains("\\x"), "{masked}");
    }
    // DuckDB's MySQL extension reads only "..." with \" and \\, and ends a
    // bare value at `=`, so its values are quoted its own way.
    conn.engine = crate::db::DbEngine::MySql;
    let sql = duckdb_attach_sql(&conn, "p\"w \\x=", "a", true).unwrap();
    assert!(
        sql.contains("database=\"d b\" user=u password=\"p\\\"w \\\\x=\" ssl_mode"),
        "{sql}"
    );
    let masked = mask_password(&sql, crate::db::DbEngine::MySql, "p\"w \\x=");
    assert!(masked.contains("password=*** ssl_mode"), "{masked}");
}

#[test]
fn attached_table_listing_serves_from_cache_until_invalidated() {
    // White-box: seed the cache directly (a real remote attachment would need
    // a live server). Cache keys are a subset of live attachments by
    // construction (detach removes its entry), so the cache is consulted
    // before the attachment lookup.
    let ws = SqlWorkspace::new().unwrap();
    ws.attached_tables_cache.borrow_mut().insert(
        "wh".to_string(),
        vec![AttachedTable {
            schema: "public".into(),
            table: "cached_tbl".into(),
            row_count: None,
        }],
    );
    let listed = ws.list_attached_tables("wh").unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].table, "cached_tbl");

    // Invalidation drops the entry; with no real attachment behind it the
    // next listing errors instead of re-serving stale data.
    ws.invalidate_attached_cache();
    assert!(ws.list_attached_tables("wh").is_err());
}

#[test]
fn attach_kind_native_vs_import() {
    use crate::db::DbEngine;
    assert!(matches!(
        attach_kind_for(DbEngine::Redshift),
        AttachStrategy::Native { ext: "postgres" }
    ));
    assert!(matches!(
        attach_kind_for(DbEngine::MySql),
        AttachStrategy::Native { ext: "mysql" }
    ));
    // SQL Server and the warehouse engines have no DuckDB extension.
    for e in [
        DbEngine::Mssql,
        DbEngine::ClickHouse,
        DbEngine::Exasol,
        DbEngine::Snowflake,
        DbEngine::Databricks,
        DbEngine::BigQuery,
    ] {
        assert!(
            matches!(attach_kind_for(e), AttachStrategy::Import),
            "{e:?}"
        );
    }
    for e in [DbEngine::DuckDb, DbEngine::Sqlite] {
        assert!(matches!(attach_kind_for(e), AttachStrategy::File), "{e:?}");
    }
}

#[test]
fn create_table_hands_over_the_new_table_and_drops_it() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "a", 1.0))
        .unwrap();
    let qo = ws
        .execute("CREATE TABLE people (id INTEGER, name VARCHAR, born DATE)")
        .unwrap();
    assert_eq!(qo.kind, QueryKind::Mutation);
    assert_eq!(qo.created.as_deref(), Some("people"));
    assert_eq!(qo.table.row_count(), 0);
    let types: Vec<(&str, &str)> = qo
        .table
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    assert_eq!(
        types,
        vec![("id", "Int64"), ("name", "Utf8"), ("born", "Date32")]
    );
    // The workspace no longer holds it: the caller owns the table now.
    assert!(ws.execute("SELECT * FROM people").is_err());
    // `data` is untouched.
    assert_eq!(
        ws.execute("SELECT * FROM data").unwrap().table.row_count(),
        1
    );
}

#[test]
fn create_table_as_select_and_view_carry_rows() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "a", 1.0))
        .unwrap();
    let qo = ws
        .execute("CREATE TEMP TABLE \"my copy\" AS SELECT id, score * 2 AS dbl FROM data")
        .unwrap();
    assert_eq!(qo.created.as_deref(), Some("my copy"));
    assert_eq!(qo.table.row_count(), 1);
    assert_eq!(qo.table.get(0, 1), Some(&CellValue::Float(2.0)));

    let qo = ws
        .execute("CREATE VIEW v AS SELECT name FROM data")
        .unwrap();
    assert_eq!(qo.created.as_deref(), Some("v"));
    assert_eq!(qo.table.get(0, 0), Some(&CellValue::String("a".into())));
    assert!(ws.execute("SELECT * FROM v").is_err());
}

#[test]
fn create_that_adds_nothing_new_takes_the_mutation_path() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "a", 1.0))
        .unwrap();
    // Replacing `data` itself is a mutation of `data`, not a new table.
    let qo = ws
        .execute("CREATE OR REPLACE TEMP TABLE data AS SELECT 7 AS id")
        .unwrap();
    assert_eq!(qo.created, None);
    assert_eq!(qo.table.get(0, 0), Some(&CellValue::Int(7)));
}

#[test]
fn create_inside_an_attached_database_is_refused_not_handed_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("side.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
        .unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "a", 1.0))
        .unwrap();
    ws.attach(&path, "side", AttachKind::DuckDb).unwrap();
    // Attachments are read-only, so DuckDB refuses; the error reaches the
    // caller and the catalog diff never runs.
    let err = ws
        .execute("CREATE TABLE side.u AS SELECT x + 1 AS y FROM side.t")
        .unwrap_err();
    assert!(format!("{err:#}").contains("read-only"), "{err:#}");
    assert!(ws.execute("SELECT * FROM side.u").is_err());
    assert_eq!(
        ws.execute("SELECT * FROM data").unwrap().table.row_count(),
        1
    );
}

#[test]
fn explain_names_the_table_it_reads() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "a", 1.5))
        .unwrap();
    let plan = ws.explain("SELECT * FROM data WHERE score > 1").unwrap();
    assert!(
        plan.steps
            .iter()
            .any(|s| s.kind == crate::sql::explain::StepKind::ReadTable
                && s.table.as_deref() == Some("data")),
        "{plan:?}"
    );
    assert!(
        plan.server_text.contains("Seq Scan"),
        "{}",
        plan.server_text
    );
    assert!(!plan.server_text.contains('\u{2500}'));
}

#[test]
fn explaining_a_delete_deletes_nothing() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "a", 1.5))
        .unwrap();
    ws.explain("DELETE FROM data").unwrap();
    let left = ws.execute("SELECT count(*) AS n FROM data").unwrap();
    assert_eq!(left.table.rows[0][0].to_string(), "1");
}

/// A large-file tab's `data` is a view over the whole file, listed with the
/// file's row count, and `data` swaps between that view and a copied table
/// either way round: DuckDB refuses to `DROP TABLE` a view.
#[test]
fn active_scan_reads_the_whole_file_and_swaps_with_a_copied_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.csv");
    let mut csv = String::from("id,name\n");
    for i in 0..5000 {
        csv.push_str(&format!("{i},row {i}\n"));
    }
    std::fs::write(&path, csv).unwrap();
    let count = |ws: &mut SqlWorkspace| {
        ws.execute("SELECT count(*) AS n FROM data")
            .unwrap()
            .table
            .rows[0][0]
            .to_string()
    };

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_scan(&path, 5000).unwrap();
    assert_eq!(count(&mut ws), "5000");
    let listed = ws.list_tables();
    assert!(
        listed
            .iter()
            .any(|t| t.sql_name == "data" && t.row_count == 5000)
    );
    // The inspector takes the count from the registration, not a scan.
    assert_eq!(
        ws.inspect_registered_table("data", 3).unwrap().row_count,
        Some(5000)
    );

    ws.set_active_table(&simple_table("name", "a", 1.5))
        .unwrap();
    assert_eq!(count(&mut ws), "1");
    ws.set_active_scan(&path, 5000).unwrap();
    assert_eq!(count(&mut ws), "5000");
}

/// A job copies `data` a slice at a time on the runner connection, swaps it
/// in whole, and runs the query after it; the window's connection sees the
/// result. A copy whose feed is dropped leaves the old `data` in place.
#[test]
fn a_job_copies_data_then_runs_the_query_off_the_window_connection() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&simple_table("name", "old", 1.0))
        .unwrap();
    let t = simple_table("name", "a", 1.0);

    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    for i in 0..3 {
        let mut slice = t.clone();
        slice.rows[0][0] = CellValue::Int(i);
        tx.send(Some(slice)).unwrap();
    }
    tx.send(None).unwrap();
    let feed = DataFeed {
        columns: t.columns.clone(),
        rows: rx,
    };
    let query = JobQuery {
        sql: "SELECT id FROM data ORDER BY id".to_string(),
        page_rows: 2,
        slot: 9,
    };
    let (job, _) = ws.run_job(Some(feed), None, Some(query));
    let done = std::thread::spawn(job).join().unwrap();
    assert_eq!(done.copied, Some(Ok(3)));
    let paged = done.query.unwrap().unwrap();
    assert_eq!(paged.total_rows, Some(3));
    assert_eq!(paged.outcome.table.row_count(), 2);
    // The window's own connection pages the same result and sees `data`.
    assert_eq!(ws.result_page(9, 2, 2).unwrap().row_count(), 1);
    ws.note_active_table(3);
    assert_eq!(
        ws.execute("SELECT count(*) FROM data")
            .unwrap()
            .table
            .get(0, 0),
        Some(&CellValue::Int(3))
    );

    // Stopped half way: the old `data` stays.
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    tx.send(Some(t.clone())).unwrap();
    drop(tx);
    let feed = DataFeed {
        columns: t.columns.clone(),
        rows: rx,
    };
    let (job, _) = ws.run_job(Some(feed), None, None);
    let done = std::thread::spawn(job).join().unwrap();
    assert!(matches!(done.copied, Some(Err(_))));
    assert!(done.query.is_none());
    assert_eq!(
        ws.execute("SELECT count(*) FROM data")
            .unwrap()
            .table
            .get(0, 0),
        Some(&CellValue::Int(3))
    );
}

/// DuckDB keeps ATTACHed databases per database instance, not per
/// connection: one attached on the runner is queryable from the workspace's
/// own connection. The background ATTACH relies on it.
#[test]
fn an_attach_on_the_runner_is_seen_by_the_window_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.duckdb");
    {
        let c = duckdb::Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE t AS SELECT 42 AS v").unwrap();
    }
    let mut ws = SqlWorkspace::new().unwrap();
    ws.runner
        .lock()
        .unwrap()
        .execute_batch(&format!("ATTACH '{}' AS other (READ_ONLY)", path.display()))
        .unwrap();
    let out = ws.execute("SELECT v FROM other.t").unwrap();
    assert_eq!(out.table.get(0, 0).unwrap().to_string(), "42");
}

/// Other open tabs are copied by a worker, one table per
/// feed; a feed that is dropped (its tab changed) fails alone and leaves
/// nothing behind, the rest still land.
#[test]
fn other_tabs_copy_on_a_worker_and_one_failure_stays_alone() {
    let mut ws = SqlWorkspace::new().unwrap();
    let cols = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Int64".into(),
    }];
    let (tx_ok, rx_ok) = std::sync::mpsc::sync_channel(4);
    let (tx_gone, rx_gone) = std::sync::mpsc::sync_channel::<Option<DataTable>>(4);
    let mut slice = DataTable::empty();
    slice.columns = cols.clone();
    slice.rows = vec![vec![CellValue::Int(7)], vec![CellValue::Int(8)]];
    tx_ok.send(Some(slice)).unwrap();
    tx_ok.send(None).unwrap();
    drop(tx_gone);
    let job = ws.copy_tables_job(vec![
        (
            "sales".into(),
            DataFeed {
                columns: cols.clone(),
                rows: rx_ok,
            },
        ),
        (
            "gone".into(),
            DataFeed {
                columns: cols,
                rows: rx_gone,
            },
        ),
    ]);
    let done = std::thread::spawn(job).join().unwrap();
    assert_eq!(done[0].1.as_ref().copied(), Ok(2));
    assert!(done[1].1.is_err());
    ws.note_table("sales", TableOrigin::TabClone("sales.csv".into()), 2);
    let out = ws.execute("SELECT sum(v) FROM sales").unwrap();
    assert_eq!(out.table.get(0, 0).unwrap().to_string(), "15");
    assert!(ws.execute("SELECT * FROM gone").is_err());
    assert!(ws.execute("SELECT * FROM __octa_next_gone").is_err());
}

/// A one-column feed the test holds the sending end of.
fn open_feed() -> (std::sync::mpsc::SyncSender<Option<DataTable>>, DataFeed) {
    let columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Int64".into(),
    }];
    let (tx, rows) = std::sync::mpsc::sync_channel(4);
    let mut slice = DataTable::empty();
    slice.columns = columns.clone();
    slice.rows = vec![vec![CellValue::Int(7)]];
    tx.send(Some(slice)).unwrap();
    (tx, DataFeed { columns, rows })
}

/// Everything the window does while another tab's copy waits for rows only
/// the window can send: none of it may wait for that copy. Opening the SQL
/// panel beside three tabs froze Octa for good (0.23.0 and 0.23.1).
#[test]
fn the_window_never_waits_for_a_copy_that_waits_for_it() {
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut ws = SqlWorkspace::new().unwrap();
        let (tx, feed) = open_feed();
        let copy = std::thread::spawn(ws.copy_tables_job(vec![("sales".into(), feed)]));
        // Its first rows are in, so it is waiting for the next.
        while tx.try_send(None).is_err() {}
        let (tx, feed) = open_feed();
        let copy2 = std::thread::spawn(ws.copy_tables_job(vec![("costs".into(), feed)]));
        std::thread::sleep(std::time::Duration::from_millis(100));
        ws.drop_pushed(&[]);
        ws.drop_pushed(&["__octa_push_1".to_string()]);
        ws.set_by_moment(true).unwrap();
        let query = |sql: &str| {
            Some(JobQuery {
                sql: sql.to_string(),
                page_rows: 10,
                slot: 1,
            })
        };
        // A query of its own runs beside the copy.
        let (job, _) = ws.run_job(None, None, query("SELECT 1"));
        assert!(job().query.unwrap().is_ok());
        // One that names the table waits for it, on its worker.
        let (job, _) = ws.run_job(None, None, query("SELECT sum(v) FROM Costs"));
        let run = std::thread::spawn(job);
        // And one that is cancelled meanwhile stops waiting.
        let (job, stop) = ws.run_job(None, None, query("SELECT v FROM costs"));
        stop.interrupt();
        drop(job);
        tx.send(None).unwrap();
        let answer = run.join().unwrap().query.unwrap().unwrap();
        assert_eq!(answer.outcome.table.get(0, 0).unwrap().to_string(), "7");
        assert_eq!(copy.join().unwrap()[0].1, Ok(1));
        assert_eq!(copy2.join().unwrap()[0].1, Ok(1));
        said.send(()).unwrap();
    });
    heard
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the window waited for the copy, or an assertion above failed");
}

/// Cancel reaches a query that is still waiting for another tab's copy, and
/// a copy that never ran keeps nobody waiting.
#[test]
fn a_waiting_query_can_be_stopped_and_a_dropped_copy_holds_none() {
    let mut ws = SqlWorkspace::new().unwrap();
    let query = || {
        Some(JobQuery {
            sql: "SELECT v FROM costs".to_string(),
            page_rows: 10,
            slot: 1,
        })
    };
    let (_tx, feed) = open_feed();
    let copy = ws.copy_tables_job(vec![("costs".into(), feed)]);
    let (job, stop) = ws.run_job(None, None, query());
    let run = std::thread::spawn(job);
    stop.interrupt();
    let said = run.join().unwrap().query.unwrap().err().unwrap();
    assert!(said.contains("Interrupted"), "{said}");
    let (job, _) = ws.run_job(None, None, query());
    let run = std::thread::spawn(job);
    drop(copy);
    let said = run.join().unwrap().query.unwrap().err().unwrap();
    assert!(said.contains("costs"), "{said}");
}

/// One row past the cap tells a result that was cut from one that only just fits.
#[test]
fn a_query_says_whether_the_row_cap_cut_it() {
    let _cap = crate::formats::ThreadRowCap::new(3);
    let mut ws = SqlWorkspace::new().unwrap();
    let cut = ws.execute("SELECT i FROM range(5) t(i)").unwrap();
    assert_eq!(cut.table.row_count(), 3);
    assert!(cut.cut);
    let fits = ws.execute("SELECT i FROM range(3) t(i)").unwrap();
    assert_eq!(fits.table.row_count(), 3);
    assert!(!fits.cut);
}

/// A SQLite target goes through the capped read, a DuckDB one never leaves DuckDB.
#[test]
fn a_write_says_whether_the_row_cap_cut_it() {
    let _cap = crate::formats::ThreadRowCap::new(3);
    let dir = tempfile::tempdir().unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    let mut write = |file: &str, query: &str| {
        let path = dir.path().join(file);
        ws.write_result_to_db(&WriteTarget {
            kind: AttachKind::from_path(&path),
            path,
            schema: None,
            table: "t".to_string(),
            mode: WriteMode::Create,
            source_query: query.to_string(),
            create_schema_if_missing: false,
        })
        .unwrap()
    };

    let cut = write("cut.sqlite", "SELECT i FROM range(5) t(i)");
    assert_eq!(cut.rows_written, 3);
    assert!(cut.cut);
    let fits = write("fits.sqlite", "SELECT i FROM range(3) t(i)");
    assert_eq!(fits.rows_written, 3);
    assert!(!fits.cut);
    let whole = write("whole.duckdb", "SELECT i FROM range(5) t(i)");
    assert_eq!(whole.rows_written, 5);
    assert!(!whole.cut);
}

/// The pushdown walks DuckDB's own parse tree: `json_serialize_sql` must give
/// a tree, and serialise -> deserialise must hand back SQL that means the
/// same, on every shape a query can take. Run each original and its round
/// trip over the same tables and compare the answers.
#[test]
fn the_parse_tree_round_trips_every_query_shape() {
    let c = duckdb::Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE TABLE t AS SELECT range AS id, range % 3 AS g, 'x' || range AS \"Odd Name\" FROM range(10);",
    )
    .unwrap();
    let shapes = [
        "WITH a AS (SELECT g, count(*) AS n FROM t GROUP BY g) SELECT * FROM a ORDER BY g",
        "SELECT id FROM t WHERE g IN (SELECT g FROM t WHERE id > 5) ORDER BY id",
        "SELECT id FROM t WHERE id < 2 UNION ALL SELECT id FROM t WHERE id > 8 ORDER BY 1",
        "SELECT id, row_number() OVER (PARTITION BY g ORDER BY id DESC) AS r FROM t ORDER BY id",
        "SELECT id, g FROM t QUALIFY row_number() OVER (PARTITION BY g ORDER BY id) = 1 ORDER BY g",
        "SELECT list_transform([1, 2, 3], lambda x: x * id) AS l FROM t ORDER BY id LIMIT 2",
        "SELECT \"Odd Name\" FROM t WHERE \"Odd Name\" LIKE 'x1%' ORDER BY 1",
        "SELECT (SELECT max(id) FROM t AS u WHERE u.g = t.g) AS m FROM t ORDER BY id",
        "SELECT g, sum(id) FROM t GROUP BY g HAVING sum(id) > 10 ORDER BY g NULLS FIRST",
    ];
    let answer = |sql: &str| -> Vec<String> {
        let mut stmt = c.prepare(sql).unwrap();
        let n = stmt.column_count();
        let _ = n;
        stmt.query_map([], |r| {
            let cols = r.as_ref().column_count();
            Ok((0..cols)
                .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                .collect::<Vec<_>>()
                .join(","))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    for sql in shapes {
        let tree: String = c
            .query_row("SELECT json_serialize_sql(?)", [sql], |r| r.get(0))
            .unwrap();
        assert!(tree.contains("\"error\":false"), "{sql}: {tree}");
        let back: String = c
            .query_row(
                "SELECT json_deserialize_sql(json_serialize_sql(?))",
                [sql],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(answer(sql), answer(&back), "{sql}\n=> {back}");
    }
}

#[test]
fn only_an_agents_workspace_leaves_the_stored_secrets_out() {
    let setting = |mut ws: SqlWorkspace| {
        ws.execute("SELECT current_setting('allow_persistent_secrets')::VARCHAR AS s")
            .unwrap()
            .table
            .rows[0][0]
            .to_string()
    };
    assert_eq!(setting(SqlWorkspace::new_for_agent().unwrap()), "false");
    assert_eq!(setting(SqlWorkspace::new().unwrap()), "true");
}

/// Without DuckDB's SQLite extension the file's tables are copied in as
/// `alias__table`. Detaching took every table with such a name, also one that
/// came from elsewhere.
#[test]
fn detaching_drops_only_the_tables_it_copied() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.sqlite");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1);")
        .unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    ws.sqlite_extension = Some(false);
    ws.attach(&path, "shop", AttachKind::Sqlite).unwrap();
    let mine = DataTable {
        columns: vec![ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        }],
        rows: vec![vec![CellValue::Int(7)]],
        ..DataTable::empty()
    };
    ws.add_table("shop__notes", &mine, TableOrigin::TabClone("notes".into()))
        .unwrap();
    assert!(ws.tables.contains_key("shop__orders"));
    ws.detach("shop").unwrap();
    let left: Vec<&String> = ws.tables.keys().collect();
    assert_eq!(left, ["shop__notes"]);
}

/// Without DuckDB's SQLite extension a table Octa's reader cannot read was
/// left out without a word, and a query on it failed with only "does not
/// exist". It is named with the reason now, and the rest still attach.
#[test]
fn a_table_the_sqlite_fallback_cannot_read_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1);")
        .unwrap();
    // A virtual table of a module this SQLite lacks: listed, never readable.
    conn.execute_batch(
        "PRAGMA writable_schema = ON; \
         INSERT INTO sqlite_master VALUES \
           ('table', 'ghost', 'ghost', 0, 'CREATE VIRTUAL TABLE ghost USING nosuchmodule(x)'); \
         PRAGMA writable_schema = OFF;",
    )
    .unwrap();
    drop(conn);
    let mut ws = SqlWorkspace::new().unwrap();
    ws.sqlite_extension = Some(false);
    let attached = ws.attach(&path, "shop", AttachKind::Sqlite).unwrap();
    assert!(ws.tables.contains_key("shop__orders"));
    assert!(!ws.tables.contains_key("shop__ghost"));
    let [(table, why)] = attached.left_out.as_slice() else {
        panic!("{:?}", attached.left_out);
    };
    assert_eq!(table, "ghost");
    assert!(why.contains("nosuchmodule"), "{why}");
    let notes = attached.left_out_notes();
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].starts_with("table 'ghost' of 'shop' was left out, because"),
        "{}",
        notes[0]
    );
}

const UTC: &str = "Timestamp(Microsecond, Some(\"UTC\"))";
const BERLIN: &str = "Timestamp(Microsecond, Some(\"Europe/Berlin\"))";

/// Clocks in one column `at` of type `ty`, numbered in `n`.
fn clocks(ty: &str, at: &[&str]) -> DataTable {
    let column = |name: &str, ty: &str| ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    };
    DataTable {
        columns: vec![column("at", ty), column("n", "Int64")],
        rows: at
            .iter()
            .enumerate()
            .map(|(i, s)| {
                vec![
                    CellValue::DateTime((*s).into()),
                    CellValue::Int(i as i64 + 1),
                ]
            })
            .collect(),
        ..DataTable::empty()
    }
}

/// The rows of `sql` over `data` and `other`, as text.
fn over(ws: &mut SqlWorkspace, data: &DataTable, other: &DataTable, sql: &str) -> Vec<String> {
    ws.set_active_table(data).unwrap();
    ws.add_table("other", other, TableOrigin::TabClone("other".into()))
        .unwrap();
    let out = ws.execute(sql).unwrap().table;
    out.rows
        .iter()
        .map(|r| {
            r.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

/// 07:00 in UTC and 09:00 in Berlin are one summer moment: two clocks in SQL by
/// default, one moment with the setting on.
#[test]
fn two_zones_compare_by_the_clock_or_by_the_moment() {
    let utc = clocks(UTC, &["2024-07-01 07:00:00", "2024-07-01 09:00:00"]);
    let berlin = clocks(BERLIN, &["2024-07-01 09:00:00"]);
    let sql = "SELECT d.n, d.at, o.at FROM data d JOIN other o ON d.at = o.at";
    let mut ws = SqlWorkspace::new().unwrap();
    assert_eq!(
        over(&mut ws, &utc, &berlin, sql),
        ["2|2024-07-01 09:00:00|2024-07-01 09:00:00"]
    );

    assert!(ws.set_by_moment(true).unwrap());
    assert!(!ws.set_by_moment(true).unwrap(), "already on");
    assert_eq!(
        over(&mut ws, &utc, &berlin, sql),
        ["1|2024-07-01 07:00:00|2024-07-01 07:00:00"]
    );
    // The result says it is in UTC, and so does a clock the query spells out.
    let out = ws
        .execute(
            "SELECT o.at, extract(hour FROM o.at) FROM other o WHERE o.at = '2024-07-01 07:00:00'",
        )
        .unwrap()
        .table;
    assert_eq!(
        crate::data::timestamp_timezone(&out.columns[0].data_type),
        Some("UTC")
    );
    assert_eq!(out.rows[0][1], CellValue::Int(7));
    // A column that names no zone counts as UTC.
    let naive = clocks("Timestamp(Microsecond, None)", &["2024-07-01 07:00:00"]);
    assert_eq!(
        over(&mut ws, &naive, &berlin, sql),
        ["1|2024-07-01 07:00:00|2024-07-01 07:00:00"]
    );
}

/// pandas counts in nanoseconds. As text, every date function refused them.
#[test]
fn a_nanosecond_column_is_a_date_and_time_in_sql() {
    for ty in ["Timestamp(ns)", "Timestamp(Nanosecond, Some(\"UTC\"))"] {
        let table = clocks(
            ty,
            &["2024-01-15 10:00:00.123456789", "2024-02-15 00:00:00"],
        );
        let mut ws = SqlWorkspace::new().unwrap();
        ws.set_active_table(&table).unwrap();
        let out = ws
            .execute(
                "SELECT d.at, year(d.at), CAST(date_trunc('month', d.at) AS DATE) AS m
                 FROM data d WHERE d.at < DATE '2024-02-01'",
            )
            .unwrap()
            .table;
        let cells: Vec<String> = out.rows[0].iter().map(|c| c.to_string()).collect();
        assert_eq!(
            cells,
            ["2024-01-15 10:00:00.123456789", "2024", "2024-01-01"]
        );
        assert!(crate::data::counts_nanoseconds(&out.columns[0].data_type));
    }
}

/// By the moment a nanosecond column is text, and still meets its own moment.
#[test]
fn nanoseconds_in_two_zones_compare_by_the_moment_too() {
    let ns = |zone: &str| format!("Timestamp(Nanosecond, Some(\"{zone}\"))");
    let a = clocks(&ns("UTC"), &["2024-07-01 07:00:00.123456789"]);
    let b = clocks(&ns("Europe/Berlin"), &["2024-07-01 09:00:00.123456789"]);
    let micros = clocks(BERLIN, &["2024-07-01 09:00:00.5"]);
    let sql = "SELECT count(*) FROM data d JOIN other o ON d.at = o.at";
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_by_moment(true).unwrap();
    assert_eq!(over(&mut ws, &a, &b, sql), ["1"]);
    let half = clocks(&ns("UTC"), &["2024-07-01 07:00:00.5"]);
    assert_eq!(over(&mut ws, &half, &micros, sql), ["1"]);
}

/// An UPDATE by the moment hands the table back on its own clock, unchanged where
/// the statement changed nothing.
#[test]
fn a_change_by_the_moment_keeps_the_columns_own_clock() {
    let ns = "Timestamp(Nanosecond, Some(\"Europe/Berlin\"))";
    for (ty, clock) in [
        (BERLIN, "2024-07-01 09:00:00"),
        (ns, "2024-07-01 09:00:00.123456789"),
    ] {
        let table = clocks(ty, &[clock, "2024-01-01 09:00:00"]);
        let mut ws = SqlWorkspace::new().unwrap();
        ws.set_by_moment(true).unwrap();
        ws.set_active_table(&table).unwrap();
        let mut out = ws.execute("UPDATE data SET n = n + 10").unwrap().table;
        crate::data::date_infer::take_types(&mut out, &table.columns);
        assert_eq!(out.columns[0].data_type, ty);
        let cells: Vec<_> = out.rows.iter().map(|r| r[0].clone()).collect();
        assert_eq!(
            cells,
            [
                CellValue::DateTime(clock.into()),
                CellValue::DateTime("2024-01-01 09:00:00".into())
            ]
        );
        assert_eq!(out.rows[0][1], CellValue::Int(11));
    }
}

/// The worker's connection, where the panel runs its queries, follows the setting,
/// and switching it off gives both connections their own zone back.
#[test]
fn both_connections_follow_the_setting() {
    let zone = |ws: &SqlWorkspace| {
        let query = JobQuery {
            sql: "SELECT current_setting('TimeZone')".into(),
            page_rows: 0,
            slot: 1,
        };
        let (job, _) = ws.run_job(None, None, Some(query));
        let runner = job().query.unwrap().unwrap().outcome.table;
        let own = execute_query(&ws.conn, "SELECT current_setting('TimeZone')").unwrap();
        [runner, own].map(|t| t.rows[0][0].to_string())
    };
    let mut ws = SqlWorkspace::new().unwrap();
    let before = zone(&ws);
    ws.set_by_moment(true).unwrap();
    assert_eq!(zone(&ws), ["UTC", "UTC"]);

    let berlin = clocks(BERLIN, &["2024-07-01 09:00:00"]);
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    tx.send(Some(berlin.clone())).unwrap();
    tx.send(None).unwrap();
    let feed = DataFeed {
        columns: berlin.columns.clone(),
        rows: rx,
    };
    let query = JobQuery {
        sql: "SELECT d.at FROM data d".into(),
        page_rows: 10,
        slot: 2,
    };
    let (job, _) = ws.run_job(Some(feed), None, Some(query));
    let out = job().query.unwrap().unwrap().outcome.table;
    assert_eq!(out.rows[0][0].to_string(), "2024-07-01 07:00:00");

    ws.set_by_moment(false).unwrap();
    assert_eq!(zone(&ws), before);
}

/// DuckDB reads its own files' zoned columns as moments. Beside a loaded table that
/// works in every zone this computer can be in once the setting is on.
#[test]
fn an_attached_files_moments_meet_a_loaded_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("z.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE t AS SELECT TIMESTAMPTZ '2024-07-01 07:00:00+00' AS at")
        .unwrap();
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_by_moment(true).unwrap();
    ws.attach(&path, "z", AttachKind::DuckDb).unwrap();
    ws.set_active_table(&clocks(BERLIN, &["2024-07-01 09:00:00"]))
        .unwrap();
    let out = ws
        .execute("SELECT count(*) FROM data d JOIN z.main.t t ON d.at = t.at")
        .unwrap();
    assert_eq!(out.table.rows[0][0], CellValue::Int(1));
}

/// Each surface says which columns SQL knows by another name, so the
/// workspace keeps them per table until the table goes.
#[test]
fn the_workspace_lists_the_columns_it_renamed() {
    let mut ws = SqlWorkspace::new().unwrap();
    let mut t = simple_table("name", "Alice", 9.5);
    t.columns[1].name = "ID".into();
    ws.add_table("extra", &t, TableOrigin::TabClone("extra".into()))
        .unwrap();
    ws.set_active_table(&simple_table("name", "Alice", 9.5))
        .unwrap();
    assert_eq!(
        ws.renamed_columns(),
        [("extra".to_string(), "ID".to_string(), "ID_2".to_string())]
    );
    assert!(ws.renamed_notes()[0].contains("\"ID_2\""));
    ws.execute("SELECT ID_2 FROM extra").unwrap();
    ws.remove_table("extra").unwrap();
    assert!(ws.renamed_columns().is_empty());
}
