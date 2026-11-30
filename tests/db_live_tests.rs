//! Live-server integration tests for the DB connectors. Each engine's tests
//! run only when its env var is set (see the plan's docker rig):
//!
//! ```bash
//! export OCTA_TEST_POSTGRES_URL='host=127.0.0.1;port=5432;db=postgres;user=postgres;pass=pw'
//! export OCTA_TEST_MYSQL_URL='host=127.0.0.1;port=3306;db=mysql;user=root;pass=pw'
//! export OCTA_TEST_MSSQL_URL='host=127.0.0.1;port=1433;db=master;user=sa;pass=Str0ng!Pw'
//! export OCTA_TEST_ORACLE_URL='host=127.0.0.1;port=1521;db=FREEPDB1;user=system;pass=pw'
//! export OCTA_TEST_TRINO_URL='host=http://127.0.0.1;port=8080;db=tpch;user=octa'
//! ```
//!
//! Without the env var a test prints "skipped" and passes, so CI stays green
//! with no database available.

use octa::data::{CellValue, ColumnInfo, DataTable, TextOrder};
use octa::db::{DbAuth, DbConnection, DbEngine, DbWriteMode, connect, ensure_write_allowed};

/// Parse `host=..;port=..;db=..;user=..;pass=..` into a connection.
fn conn_from_env(var: &str, engine: DbEngine) -> Option<(DbConnection, String)> {
    let raw = std::env::var(var).ok()?;
    let mut host = String::new();
    let mut port = engine.default_port();
    let mut db = String::new();
    let mut user = String::new();
    let mut pass = String::new();
    for part in raw.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k.trim() {
            "host" => host = v.trim().to_string(),
            "port" => port = v.trim().parse().unwrap_or(port),
            "db" => db = v.trim().to_string(),
            "user" => user = v.trim().to_string(),
            "pass" => pass = v.trim().to_string(),
            _ => {}
        }
    }
    Some((
        DbConnection {
            id: format!("test-{var}"),
            name: format!("test {}", engine.label()),
            engine,
            host,
            port,
            database: db,
            username: user,
            auth: DbAuth::Password,
            allow_writes: true,
            oauth_client_id: None,
            oauth_tenant: None,
            athena_workgroup: None,
            athena_output_location: None,
            datetimeoffset_as_timestamp: false,
            query_timeout_secs: octa::db::DEFAULT_QUERY_TIMEOUT_SECS,
            ssh: None,
            tls: Default::default(),
            tunnel_port: None,
        },
        pass,
    ))
}

fn sample_table() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "name".into(),
            data_type: "Utf8".into(),
        },
    ];
    t.rows = vec![
        vec![CellValue::Int(1), CellValue::String("ada".into())],
        vec![CellValue::Int(2), CellValue::String("o'hara".into())],
    ];
    t
}

/// The shared engine exercise: connect, SELECT 1, list schemas/tables,
/// write-back round-trip (create + append), read-only gate.
fn exercise(engine: DbEngine, env_var: &str, expect_schema: &str, write_schema: &str) {
    let Some((mut conn, pass)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");

    let one = c.query("SELECT 1 AS one").expect("select 1");
    assert_eq!(one.row_count(), 1);

    let schemas = c.list_schemas(None).expect("list schemas");
    assert!(
        schemas.iter().any(|s| s == expect_schema),
        "{expect_schema} missing from {schemas:?}"
    );
    // Every listed schema must enumerate without error.
    let tables = c.list_tables(None, expect_schema).expect("list tables");
    let _ = tables;

    // Write-back round trip into a throwaway table.
    let table_name = format!(
        "octa_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    let data = sample_table();
    let report = c
        .write_table(None, write_schema, &table_name, DbWriteMode::Create, &data)
        .expect("create + write");
    assert!(report.created);
    assert_eq!(report.rows_written, 2);
    let report2 = c
        .write_table(None, write_schema, &table_name, DbWriteMode::Append, &data)
        .expect("append");
    assert!(!report2.created);
    let qt = format!(
        "SELECT COUNT(*) AS n FROM {}.{}",
        engine.quote_ident(write_schema),
        engine.quote_ident(&table_name)
    );
    let count = c.query(&qt).expect("count");
    assert_eq!(count.row_count(), 1);
    assert_eq!(count.rows[0][0], CellValue::Int(4));
    // Quoted value survived (the o'hara row).
    let names = c
        .query(&format!(
            "SELECT name FROM {}.{} WHERE id = 2",
            engine.quote_ident(write_schema),
            engine.quote_ident(&table_name)
        ))
        .expect("select names");
    assert_eq!(names.rows[0][0], CellValue::String("o'hara".into()));
    c.execute(&format!(
        "DROP TABLE {}.{}",
        engine.quote_ident(write_schema),
        engine.quote_ident(&table_name)
    ))
    .expect("drop");

    // The read-only gate refuses mutations without touching the server.
    conn.allow_writes = false;
    assert!(ensure_write_allowed(&conn, Some("DELETE FROM x")).is_err());
    assert!(ensure_write_allowed(&conn, Some("SELECT 1")).is_ok());
}

/// Live round-trip of the diff-based write-back: create a PK table, load it
/// as an editable tab does (rows + `DbRowMeta` baseline + PK discovery),
/// edit / insert / delete, build + apply the plan in one transaction,
/// re-query and assert the server matches; then force a failure (duplicate
/// PK insert) and assert the rollback left the table untouched.
fn exercise_write_back(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::db::write_back::{apply_write_back, build_write_back_plan};

    let Some((conn, pass)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let table_name = format!(
        "octa_wb_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    let target = format!(
        "{}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(&table_name)
    );
    let text_type = match engine {
        DbEngine::Mssql => "NVARCHAR(100)",
        _ => "VARCHAR(100)",
    };
    c.execute(&format!(
        "CREATE TABLE {target} (id BIGINT PRIMARY KEY, name {text_type})"
    ))
    .expect("create pk table");
    c.execute(&format!(
        "INSERT INTO {target} (id, name) VALUES (1, 'a'), (2, 'b'), (3, 'c')"
    ))
    .expect("seed rows");

    // Row-key discovery via the shared information_schema query: a primary
    // key when there is one, else a NOT NULL unique constraint.
    let keys = c
        .query(&octa::db::row_key_sql(engine, None, schema, &table_name))
        .expect("row key query");
    let candidates: Vec<octa::db::RowKeyCandidate> = keys
        .rows
        .iter()
        .filter_map(|r| {
            Some(octa::db::RowKeyCandidate {
                constraint_type: r.first()?.to_string(),
                constraint_name: r.get(1)?.to_string(),
                column_name: r.get(2)?.to_string(),
                nullable: r
                    .get(3)
                    .map(|v| v.to_string().eq_ignore_ascii_case("YES"))
                    .unwrap_or(true),
            })
        })
        .collect();
    let pk_cols = octa::db::choose_row_key(&candidates);
    assert_eq!(pk_cols, vec!["id".to_string()]);
    let identity = octa::db::write_back::RowIdentity::Key(pk_cols);

    // Load + baseline, exactly as the sidebar open worker builds it.
    let mut t = c
        .query(&octa::db::select_sample_sql(
            engine,
            None,
            schema,
            &table_name,
            1000,
        ))
        .expect("load");
    let original: std::collections::HashMap<i64, Vec<CellValue>> = t
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (i as i64, r.clone()))
        .collect();
    t.db_meta = Some(octa::data::DbRowMeta {
        table_name: table_name.clone(),
        schema: Some(schema.to_string()),
        row_tags: (0..t.rows.len()).map(|i| Some(i as i64)).collect(),
        original,
        original_columns: t.columns.iter().map(|c| c.name.clone()).collect(),
    });

    // Edit row id=2's name, delete row id=3, insert id=9.
    let name_col = t.columns.iter().position(|c| c.name == "name").unwrap();
    let row2 = t
        .rows
        .iter()
        .position(|r| r[0] == CellValue::Int(2))
        .unwrap();
    t.rows[row2][name_col] = CellValue::String("B".into());
    let row3 = t
        .rows
        .iter()
        .position(|r| r[0] == CellValue::Int(3))
        .unwrap();
    t.rows.remove(row3);
    t.db_meta.as_mut().unwrap().row_tags.remove(row3);
    t.rows
        .push(vec![CellValue::Int(9), CellValue::String("z".into())]);
    t.db_meta.as_mut().unwrap().row_tags.push(None);

    let plan = build_write_back_plan(&t, &identity).expect("plan");
    assert_eq!(
        plan.deletes.len() + plan.updates.len() + plan.inserts.len(),
        3
    );
    let report = apply_write_back(
        c.as_mut(),
        engine,
        schema,
        &table_name,
        &t.columns,
        &identity,
        &plan,
    )
    .expect("apply");
    assert_eq!((report.deleted, report.updated, report.inserted), (1, 1, 1));
    assert!(
        report.merged.is_empty(),
        "an untouched server must merge nothing: the re-read decodes differently from the load: {:?}",
        report.merged
    );

    let back = c
        .query(&format!("SELECT id, name FROM {target} ORDER BY id"))
        .expect("re-query");
    assert_eq!(back.row_count(), 3);
    assert_eq!(back.rows[0][0], CellValue::Int(1));
    assert_eq!(back.rows[1][1], CellValue::String("B".into()));
    assert_eq!(back.rows[2][0], CellValue::Int(9));

    // Rollback: a plan whose insert collides with an existing PK must leave
    // the table unchanged, including the update in the same transaction.
    let mut bad = octa::db::write_back::DbWriteBackPlan::default();
    bad.updates.push((
        vec![CellValue::Int(1)],
        vec![CellValue::Int(1), CellValue::String("MUTATED".into())],
    ));
    bad.inserts
        .push(vec![CellValue::Int(9), CellValue::String("dup".into())]);
    apply_write_back(
        c.as_mut(),
        engine,
        schema,
        &table_name,
        &t.columns,
        &identity,
        &bad,
    )
    .expect_err("duplicate PK insert must fail");
    let after = c
        .query(&format!("SELECT name FROM {target} WHERE id = 1"))
        .expect("post-rollback query");
    assert_eq!(
        after.rows[0][0],
        CellValue::String("a".into()),
        "rollback must undo the update"
    );

    c.execute(&format!("DROP TABLE {target}")).expect("drop");
}

/// Held while `query_row_cap_live` lowers the process-wide row cap to 5,
/// which would otherwise truncate a parallel test's results.
static ROW_CAP: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn row_cap_lock() -> std::sync::MutexGuard<'static, ()> {
    ROW_CAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// Held around `GRANT ... ON SCHEMA public`: two tests granting at the same
/// moment make Postgres fail one with "tuple concurrently updated".
static PG_SCHEMA_GRANT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn pg_schema_grant(c: &mut Box<dyn octa::db::DbConnector>, role: &str) {
    let _serial = PG_SCHEMA_GRANT.lock().unwrap_or_else(|e| e.into_inner());
    c.execute(&format!("GRANT CREATE, USAGE ON SCHEMA public TO {role}"))
        .expect("grant");
}

/// A huge SELECT must stop collecting at the initial-load row cap instead
/// of materialising every row (used to OOM-crash the app), and the
/// connection must stay usable afterwards (MySQL/MSSQL drain the remaining
/// wire packets after the early stop). One test fn for all three engines so
/// the process-wide guard is held once. The cap is process-wide, so tests
/// that read more than 5 rows in one query take [`ROW_CAP`] too.
#[test]
fn query_row_cap_live() {
    let _cap = row_cap_lock();
    let cases = [
        (
            DbEngine::Postgres,
            "OCTA_TEST_POSTGRES_URL",
            "SELECT * FROM generate_series(1, 100000)",
        ),
        (
            DbEngine::MySql,
            "OCTA_TEST_MYSQL_URL",
            // A cross join, not a recursive CTE: stock MySQL 8 defaults
            // cte_max_recursion_depth to 1000, which would abort a 10000-deep CTE
            // before the row cap is ever exercised.
            "SELECT a.table_name FROM information_schema.columns a \
             CROSS JOIN information_schema.columns b LIMIT 10000",
        ),
        (
            DbEngine::Mssql,
            "OCTA_TEST_MSSQL_URL",
            "SELECT TOP 10000 a.object_id FROM sys.objects a CROSS JOIN sys.objects b \
             CROSS JOIN sys.objects c",
        ),
    ];
    let _guard = octa::formats::InitialLoadRowsGuard::new(5);
    for (engine, env_var, big_sql) in cases {
        let Some((conn, pass)) = conn_from_env(env_var, engine) else {
            eprintln!("skipped: {env_var} not set");
            continue;
        };
        let mut c = connect(&conn, Some(&pass), None).expect("connect");
        let capped = c.query(big_sql).expect("capped query");
        assert_eq!(capped.row_count(), 5, "{engine:?} result capped");
        let again = c
            .query("SELECT 1 AS one")
            .expect("connection reusable after cap");
        assert_eq!(again.row_count(), 1, "{engine:?} second query works");
    }
}

/// A `cancel_handle()` from a second connection stops a long statement at the
/// vendor. Each engine runs a 30s no-op; the handle fires after 2s and the
/// query must return well before its natural end. Exercises `kill_sql` +
/// `kill_via_new_connection` (MySQL `KILL QUERY`, MSSQL `KILL`), the branch's
/// otherwise-untested cancellation path.
#[test]
fn cancel_running_query_live() {
    let cases = [
        (DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "SELECT SLEEP(30)"),
        (
            DbEngine::Mssql,
            "OCTA_TEST_MSSQL_URL",
            "WAITFOR DELAY '00:00:30'",
        ),
    ];
    // A read-only connection too: SQL Server runs its batch inside a
    // transaction there, and MySQL kills from a read-only session.
    for ((engine, env_var, slow_sql), allow_writes) in cases
        .into_iter()
        .flat_map(|case| [(case, true), (case, false)])
    {
        let Some((mut conn, pass)) = conn_from_env(env_var, engine) else {
            eprintln!("skipped: {env_var} not set");
            continue;
        };
        conn.allow_writes = allow_writes;
        let mut c = connect(&conn, Some(&pass), None).expect("connect");
        let cancel = c
            .cancel_handle()
            .unwrap_or_else(|| panic!("{engine:?} has a cancel handle"));
        let start = std::time::Instant::now();
        let runner = std::thread::spawn(move || {
            // Returns Ok or Err once the vendor kills the statement; we only
            // care that it stops promptly, not how it reports.
            let _ = c.query(slow_sql);
        });
        std::thread::sleep(std::time::Duration::from_secs(2));
        cancel();
        runner.join().expect("query thread");
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "{engine:?} (allow writes {allow_writes}) statement should be cancelled well before \
             30s, took {elapsed:?}"
        );
    }
}

/// A connection without "Allow writes" is held read-only by the server, not
/// only by Octa's check of the statement. Each write below goes straight to
/// the connector, past that check, as one the check misread would. The
/// server must refuse it, or on SQL Server undo it, and reads must still
/// work. On SQL Server the writes go through `query` only: that is where a
/// read-only batch runs, `execute` only ever gets what the check allowed.
#[test]
fn read_only_connections_are_held_read_only_by_the_server_live() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let t = format!("octa_ro_{stamp}");
    let cases: [(DbEngine, &str, &str, bool, Vec<String>); 4] = [
        (
            DbEngine::Postgres,
            "OCTA_TEST_POSTGRES_URL",
            "CREATE TABLE {t} (a int)",
            true,
            vec![
                format!("WITH x AS (DELETE FROM {t} RETURNING *) SELECT * FROM x"),
                format!("SELECT * INTO {t}_copy FROM {t}"),
                // Passes any check of the first word, and turns the
                // session's read-only default off.
                "SELECT set_config('default_transaction_read_only', 'off', false)".into(),
                format!("WITH x AS (DELETE FROM {t} RETURNING *) SELECT * FROM x"),
                format!("DELETE FROM {t}"),
            ],
        ),
        (
            DbEngine::MySql,
            "OCTA_TEST_MYSQL_URL",
            "CREATE TABLE {t} (a int)",
            true,
            vec![
                // MySQL 8; MariaDB refuses the syntax, which is fine too.
                format!("WITH x AS (SELECT 1) DELETE FROM {t}"),
                format!("CREATE TABLE {t}_copy AS SELECT * FROM {t}"),
                format!("DELETE FROM {t}"),
            ],
        ),
        (
            DbEngine::Mssql,
            "OCTA_TEST_MSSQL_URL",
            "CREATE TABLE {t} (a int)",
            false,
            vec![
                format!("SELECT 1 AS one DELETE FROM {t}"),
                format!("SELECT * INTO {t}_copy FROM {t} TRUNCATE TABLE {t}"),
            ],
        ),
        (
            DbEngine::ClickHouse,
            "OCTA_TEST_CLICKHOUSE_URL",
            "CREATE TABLE {t} (a Int32) ENGINE = Memory",
            true,
            vec![
                format!("INSERT INTO {t} VALUES (9)"),
                format!("RENAME TABLE {t} TO {t}_copy"),
                format!("TRUNCATE TABLE {t}"),
            ],
        ),
    ];
    for (engine, env_var, create, via_execute, writes) in cases {
        let Some((mut conn, pass)) = conn_from_env(env_var, engine) else {
            eprintln!("skipped: {env_var} not set");
            continue;
        };
        let mut rw = connect(&conn, Some(&pass), None).expect("connect");
        rw.execute(&create.replace("{t}", &t)).expect("create");
        rw.execute(&format!("INSERT INTO {t} VALUES (1), (2)"))
            .expect("insert");
        conn.allow_writes = false;
        let mut ro = connect(&conn, Some(&pass), None).expect("read-only connect");
        let count = |c: &mut Box<dyn octa::db::DbConnector>, table: &str| {
            c.query(&format!("SELECT COUNT(*) AS n FROM {table}"))
                .map(|r| r.rows[0][0].to_string())
        };
        for sql in &writes {
            let _ = ro.query(sql);
            if via_execute {
                let _ = ro.execute(sql);
            }
        }
        // Read twice: on SQL Server the rollback must leave the connection
        // usable.
        for _ in 0..2 {
            assert_eq!(
                count(&mut ro, &t).as_deref().ok(),
                Some("2"),
                "{engine:?}: a read-only connection changed {t}"
            );
        }
        assert!(
            count(&mut rw, &format!("{t}_copy")).is_err(),
            "{engine:?}: a read-only connection created {t}_copy"
        );
        assert!(ro.list_schemas(None).is_ok(), "{engine:?}: listing schemas");
        if engine == DbEngine::Mssql {
            let one = ro
                .query(&format!("SELECT 1 AS one DELETE FROM {t}"))
                .expect("the batch's first result");
            assert_eq!(one.rows[0][0], CellValue::Int(1));
        }
        if engine == DbEngine::ClickHouse {
            clickhouse_readonly_profile_still_reads(&mut rw, &conn, &t);
        }
        rw.execute(&format!("DROP TABLE {t}")).expect("drop");
    }
}

/// A ClickHouse user whose profile says `readonly=2` may not be sent
/// `readonly=1`; the connector must notice and read without it. Skipped when
/// the server does not let this user create users.
fn clickhouse_readonly_profile_still_reads(
    rw: &mut Box<dyn octa::db::DbConnector>,
    conn: &DbConnection,
    table: &str,
) {
    let user = format!("{table}_user");
    let made = rw
        .execute(&format!(
            "CREATE USER {user} IDENTIFIED BY 'octa_ro_pw' SETTINGS readonly = 2"
        ))
        .and_then(|_| rw.execute(&format!("GRANT SELECT ON {table} TO {user}")));
    if let Err(e) = made {
        eprintln!("skipped the readonly=2 user: {e:#}");
        return;
    }
    let as_user = DbConnection {
        username: user.clone(),
        ..conn.clone()
    };
    let mut c = connect(&as_user, Some("octa_ro_pw"), None).expect("connect as readonly=2");
    let read = c.query(&format!("SELECT COUNT(*) AS n FROM {table}"));
    let write = c.execute(&format!("INSERT INTO {table} VALUES (9)"));
    rw.execute(&format!("DROP USER {user}")).expect("drop user");
    assert_eq!(
        read.expect("read as readonly=2").rows[0][0].to_string(),
        "2"
    );
    assert!(write.is_err(), "a readonly=2 user wrote");
}

/// Explain plans a statement and names the table it reads; explaining a
/// DELETE deletes nothing. PostgreSQL reads the JSON plan; MySQL 8 the TREE
/// format (MariaDB would take the JSON fallback).
#[test]
fn explain_names_the_table_and_runs_nothing_live() {
    for (engine, env_var) in [
        (DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL"),
        (DbEngine::MySql, "OCTA_TEST_MYSQL_URL"),
    ] {
        let Some((conn, pass)) = conn_from_env(env_var, engine) else {
            eprintln!("skipped: {env_var} not set");
            continue;
        };
        let mut c = connect(&conn, Some(&pass), None).expect("connect");
        let _ = c.execute("DROP TABLE IF EXISTS octa_explain_probe");
        c.execute("CREATE TABLE octa_explain_probe (id int primary key, v int)")
            .expect("create");
        c.execute("INSERT INTO octa_explain_probe VALUES (1, 1), (2, 2), (3, 3)")
            .expect("insert");

        let plan =
            octa::sql::explain::explain_db(&mut *c, "SELECT * FROM octa_explain_probe WHERE v > 1")
                .expect("explain");
        assert!(
            plan.steps
                .iter()
                .any(|s| s.table.as_deref() == Some("octa_explain_probe")),
            "{engine:?}: {plan:?}"
        );
        assert!(!plan.server_text.is_empty(), "{engine:?}");

        octa::sql::explain::explain_db(&mut *c, "DELETE FROM octa_explain_probe")
            .expect("explain a delete");
        let left = c
            .query("SELECT count(*) AS n FROM octa_explain_probe")
            .expect("count");
        assert_eq!(
            left.rows[0][0].to_string(),
            "3",
            "{engine:?}: Explain must not run the DELETE"
        );
        c.execute("DROP TABLE octa_explain_probe").expect("drop");
    }
}

#[test]
fn postgres_write_back_live() {
    exercise_write_back(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_write_back_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_wb_db")
        .expect("create db");
    drop(c);
    exercise_write_back(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_wb_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_wb_db").expect("drop db");
}

#[test]
fn mssql_write_back_live() {
    exercise_write_back(DbEngine::Mssql, "OCTA_TEST_MSSQL_URL", "dbo");
}

/// Two sessions on one table: B changes the server between A's load and A's
/// save. A different cell merges, the same cell is a conflict that writes
/// nothing, a row B deleted is a deleted-on-server conflict, and a save that
/// adds a column (DDL commits on MySQL/MariaDB and Oracle) adds it only when
/// the check passes.
fn exercise_write_conflicts(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::db::write_back::{WriteConflicts, apply_write_back, build_write_back_plan};
    let Some((conn, pass)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut a = connect(&conn, Some(&pass), None).expect("connect A");
    let mut b = connect(&conn, Some(&pass), None).expect("connect B");
    let table_name = format!(
        "octa_wc_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    let target = format!(
        "{}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(&table_name)
    );
    // Quoted everywhere: Oracle folds unquoted names to upper case.
    let (id, x, y, z) = (
        engine.quote_ident("id"),
        engine.quote_ident("x"),
        engine.quote_ident("y"),
        engine.quote_ident("z"),
    );
    let (id_type, text_type) = match engine {
        DbEngine::Mssql => ("BIGINT", "NVARCHAR(100)"),
        DbEngine::Oracle => ("NUMBER(19)", "VARCHAR2(100)"),
        _ => ("BIGINT", "VARCHAR(100)"),
    };
    a.execute(&format!(
        "CREATE TABLE {target} ({id} {id_type} PRIMARY KEY, {x} {text_type}, {y} {text_type})"
    ))
    .expect("create");
    a.execute(&format!(
        "INSERT INTO {target} ({id}, {x}, {y}) VALUES (1, 'x0', 'y0')"
    ))
    .expect("seed");
    let identity = octa::db::write_back::RowIdentity::Key(vec!["id".to_string()]);
    // Load + baseline exactly as the sidebar open worker builds it.
    let load = |c: &mut Box<dyn octa::db::DbConnector>| {
        let mut t = c
            .query(&octa::db::select_sample_sql(
                engine,
                None,
                schema,
                &table_name,
                1000,
            ))
            .expect("load");
        let original: std::collections::HashMap<i64, Vec<CellValue>> = t
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (i as i64, r.clone()))
            .collect();
        t.db_meta = Some(octa::data::DbRowMeta {
            table_name: table_name.clone(),
            schema: Some(schema.to_string()),
            row_tags: (0..t.rows.len()).map(|i| Some(i as i64)).collect(),
            original,
            original_columns: t.columns.iter().map(|c| c.name.clone()).collect(),
        });
        t
    };
    let save = |c: &mut Box<dyn octa::db::DbConnector>, t: &DataTable| {
        let plan = build_write_back_plan(t, &identity).unwrap();
        apply_write_back(
            c.as_mut(),
            engine,
            schema,
            &table_name,
            &t.columns,
            &identity,
            &plan,
        )
    };
    let text = |v: &str| CellValue::String(v.into());
    let mut t = load(&mut a);
    let x_col = t.columns.iter().position(|c| c.name == "x").unwrap();
    // Steps 1-3 never re-baseline (the app would): step 2 deliberately saves
    // from the stale load-time baseline.

    // 1. B changes y, A changes x: both survive.
    b.execute(&format!("UPDATE {target} SET {y} = 'yB' WHERE {id} = 1"))
        .unwrap();
    t.rows[0][x_col] = text("xA");
    let report = save(&mut a, &t).unwrap();
    assert_eq!(report.merged.len(), 1);
    let back = a
        .query(&format!("SELECT {x}, {y} FROM {target} WHERE {id} = 1"))
        .unwrap();
    assert_eq!(back.rows[0], vec![text("xA"), text("yB")]);

    // 2. A edits x again from its now stale baseline (still x0/y0) while B
    // changed x too: a conflict, and nothing is written.
    b.execute(&format!("UPDATE {target} SET {x} = 'xB' WHERE {id} = 1"))
        .unwrap();
    t.rows[0][x_col] = text("xA2");
    let err = save(&mut a, &t).unwrap_err();
    assert!(err.downcast_ref::<WriteConflicts>().is_some(), "{err:#}");
    let back = a
        .query(&format!("SELECT {x} FROM {target} WHERE {id} = 1"))
        .unwrap();
    assert_eq!(back.rows[0][0], text("xB"), "nothing written");

    // 3. B deletes the row; A's edit is a deleted-on-server conflict.
    b.execute(&format!("DELETE FROM {target} WHERE {id} = 1"))
        .unwrap();
    let err = save(&mut a, &t).unwrap_err();
    let c = err.downcast_ref::<WriteConflicts>().expect("typed");
    assert_eq!(
        c.conflicts[0].kind,
        octa::db::write_back::ConflictKind::DeletedOnServer
    );

    // 4. A column added in the tab. Where the ALTER commits, the check runs
    // before it as well as after it: a conflict must add no column.
    a.execute(&format!(
        "INSERT INTO {target} ({id}, {x}, {y}) VALUES (2, 'x0', 'y0')"
    ))
    .expect("seed row 2");
    let add_column = |t: &mut DataTable| {
        t.columns.push(ColumnInfo {
            name: "z".into(),
            data_type: "Utf8".into(),
        });
        for r in &mut t.rows {
            r.push(CellValue::String("z1".into()));
        }
    };
    let mut t = load(&mut a);
    b.execute(&format!("UPDATE {target} SET {x} = 'xB' WHERE {id} = 2"))
        .unwrap();
    t.rows[0][x_col] = text("xA");
    add_column(&mut t);
    let err = save(&mut a, &t).unwrap_err();
    assert!(err.downcast_ref::<WriteConflicts>().is_some(), "{err:#}");
    let now = a.query(&format!("SELECT * FROM {target}")).unwrap();
    assert!(
        now.columns.iter().all(|c| c.name != "z"),
        "a conflict before the ALTER must add no column"
    );
    // A clean save adds the column and keeps B's change to another cell.
    let mut t = load(&mut a);
    b.execute(&format!("UPDATE {target} SET {y} = 'yB' WHERE {id} = 2"))
        .unwrap();
    t.rows[0][x_col] = text("xA");
    add_column(&mut t);
    let report = save(&mut a, &t).unwrap();
    assert_eq!(report.merged.len(), 1);
    let back = a
        .query(&format!(
            "SELECT {x}, {y}, {z} FROM {target} WHERE {id} = 2"
        ))
        .unwrap();
    assert_eq!(back.rows[0], vec![text("xA"), text("yB"), text("z1")]);

    a.execute(&format!("DROP TABLE {target}")).unwrap();
}

#[test]
fn postgres_write_conflicts_live() {
    exercise_write_conflicts(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_write_conflicts_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_wc_db")
        .expect("create db");
    drop(c);
    exercise_write_conflicts(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_wc_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_wc_db").expect("drop db");
}

#[test]
fn mssql_write_conflicts_live() {
    exercise_write_conflicts(DbEngine::Mssql, "OCTA_TEST_MSSQL_URL", "dbo");
}

/// Oracle commits on DDL like MySQL, and types an unconstrained NUMBER per
/// result. Runs in the connecting user's own schema.
#[test]
fn oracle_write_conflicts_live() {
    let Some((conn, _)) = conn_from_env("OCTA_TEST_ORACLE_URL", DbEngine::Oracle) else {
        eprintln!("skipped: OCTA_TEST_ORACLE_URL not set");
        return;
    };
    let schema = conn.username.to_uppercase();
    exercise_write_conflicts(DbEngine::Oracle, "OCTA_TEST_ORACLE_URL", &schema);
}

#[test]
fn postgres_live() {
    exercise(
        DbEngine::Postgres,
        "OCTA_TEST_POSTGRES_URL",
        "public",
        "public",
    );
}

#[test]
fn mysql_live() {
    // MySQL "schemas" are databases, and a bare server has only the system
    // ones (which list_schemas hides on purpose) - create a real one first.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_test_db")
        .expect("create db");
    drop(c);
    exercise(
        DbEngine::MySql,
        "OCTA_TEST_MYSQL_URL",
        "octa_test_db",
        "octa_test_db",
    );
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_test_db").expect("drop db");
}

#[test]
fn mssql_live() {
    exercise(DbEngine::Mssql, "OCTA_TEST_MSSQL_URL", "dbo", "dbo");
}

/// Asks SQL Server itself whether the connection is encrypted.
///
/// The whole TDS session is, not merely the login packet: tiberius'
/// `Config::default()` sets `EncryptionLevel::Required` whenever a TLS feature
/// is compiled in, and `MssqlConnector::connect` never lowers it. The
/// `trust_cert()` call on the password branch disables certificate
/// *validation*, not encryption.
///
/// Worth having permanently, and not covered by the other MSSQL tests: a TLS
/// stack that silently degraded to plaintext would still connect, still return
/// rows, and still pass every one of them. This is the assertion that fails
/// instead. It guards the `[patch.crates-io]` tiberius fork in Cargo.toml,
/// whose whole purpose is replacing the TLS implementation underneath.
#[test]
fn mssql_session_encryption_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MSSQL_URL", DbEngine::Mssql) else {
        eprintln!("skipped: OCTA_TEST_MSSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");

    let t = c
        .query("SELECT encrypt_option FROM sys.dm_exec_connections WHERE session_id = @@SPID")
        .expect("query dm_exec_connections");
    assert_eq!(t.row_count(), 1, "no row for the current session");

    let got = t.rows[0][0].to_string();
    assert_eq!(got, "TRUE", "MSSQL session is not encrypted");
}

#[test]
fn redshift_live() {
    // Redshift rides the Postgres connector with the Redshift catalogue
    // dialect; env-gated on a real Redshift cluster URL.
    exercise(
        DbEngine::Redshift,
        "OCTA_TEST_REDSHIFT_URL",
        "public",
        "public",
    );
}

#[test]
fn clickhouse_read_roundtrip() {
    // Read-only: ClickHouse CREATE needs an ENGINE clause the generic DDL
    // doesn't emit, so skip the write-back exercise and check the read path.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_CLICKHOUSE_URL", DbEngine::ClickHouse) else {
        eprintln!("skipped: OCTA_TEST_CLICKHOUSE_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let one = c.query("SELECT 1 AS one").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));

    let schemas = c.list_schemas(None).expect("list schemas");
    assert!(
        schemas.iter().any(|s| s == "system"),
        "system db missing from {schemas:?}"
    );
    let tables = c.list_tables(None, "system").expect("list tables");
    assert!(tables.iter().any(|t| t == "databases"));
}

#[test]
fn exasol_read_roundtrip() {
    // The sqlx driver owns the wire protocol, so this is a read smoke test:
    // connect + SELECT 1. Env-gated on a real Exasol instance URL.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_EXASOL_URL", DbEngine::Exasol) else {
        eprintln!("skipped: OCTA_TEST_EXASOL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let one = c.query("SELECT 1 AS ONE").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));
}

/// Oracle: read plus a full write round trip, because the DDL mapping (NUMBER
/// precisions, VARCHAR2 widths) and the ANSI date literals are new here and a
/// SELECT alone would exercise neither. Runs in the connecting user's own
/// schema, which is the one Oracle grants CREATE TABLE on by default.
#[test]
fn oracle_read_write_roundtrip() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_ORACLE_URL", DbEngine::Oracle) else {
        eprintln!("skipped: OCTA_TEST_ORACLE_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    // Pre-23c Oracle has no FROM-less SELECT.
    let one = c.query("SELECT 1 AS one FROM dual").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));

    // The catalog folds an unquoted user name to upper case.
    let schema = conn.username.to_uppercase();
    let _ = c.list_tables(None, &schema).expect("list tables");

    let table_name = format!(
        "OCTA_TEST_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    let report = c
        .write_table(
            None,
            &schema,
            &table_name,
            DbWriteMode::Create,
            &sample_table(),
        )
        .expect("create + write");
    assert!(report.created);
    assert_eq!(report.rows_written, 2);
    let target = format!(
        "{}.{}",
        DbEngine::Oracle.quote_ident(&schema),
        DbEngine::Oracle.quote_ident(&table_name)
    );
    // Octa's DDL quotes every identifier, so the columns it created are
    // lower case on a server that would otherwise fold them to upper: the
    // read back has to quote them too.
    let names = c
        .query(&format!(
            "SELECT {} FROM {target} WHERE {} = 2",
            DbEngine::Oracle.quote_ident("name"),
            DbEngine::Oracle.quote_ident("id")
        ))
        .expect("select names");
    assert_eq!(names.rows.len(), 1);
    assert_eq!(names.rows[0][0], CellValue::String("o'hara".into()));
    let count = c
        .query(&format!("SELECT COUNT(*) AS n FROM {target}"))
        .expect("count");
    assert_eq!(count.rows[0][0], CellValue::Int(2));
    c.execute(&format!("DROP TABLE {target}")).expect("drop");
}

/// The Oracle-only SQL Octa generates, against a real server: the FETCH FIRST
/// sample, the OFFSET/FETCH page, the ALL_* catalogue queries that stand in
/// for `information_schema`, the PL/SQL drop behind Replace mode, and the
/// ANSI date literals. Each of these is a dialect arm no other engine
/// exercises, so a unit test can only check the text, never that Oracle
/// accepts it.
#[test]
fn oracle_dialect_paths_live() {
    use octa::db::{choose_row_key, select_sample_sql};

    let Some((conn, pass)) = conn_from_env("OCTA_TEST_ORACLE_URL", DbEngine::Oracle) else {
        eprintln!("skipped: OCTA_TEST_ORACLE_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let schema = conn.username.to_uppercase();
    let q = |s: &str| DbEngine::Oracle.quote_ident(s);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let parent = format!("OCTA_P_{stamp}");
    let child = format!("OCTA_C_{stamp}");

    // Unquoted DDL, i.e. the upper-case names an Oracle schema really has.
    c.execute(&format!(
        "CREATE TABLE {parent} (id NUMBER(10) PRIMARY KEY, born DATE, seen TIMESTAMP)"
    ))
    .expect("create parent");
    c.execute(&format!(
        "CREATE TABLE {child} (id NUMBER(10) PRIMARY KEY, parent_id NUMBER(10)          CONSTRAINT {child}_FK REFERENCES {parent} (id))"
    ))
    .expect("create child");
    for i in 1..=7 {
        c.execute(&format!(
            "INSERT INTO {parent} (id, born, seen) VALUES              ({i}, DATE '2024-01-0{i}', TIMESTAMP '2024-01-0{i} 10:00:00')"
        ))
        .expect("seed parent");
    }
    c.execute("COMMIT").expect("commit");

    // FETCH FIRST, not LIMIT: Oracle has no LIMIT clause.
    let sample = c
        .query(&select_sample_sql(
            DbEngine::Oracle,
            None,
            &schema,
            &parent,
            3,
        ))
        .expect("sample");
    assert_eq!(sample.row_count(), 3);
    // Oracle DATE carries a time, so it reads as a timestamp, and the ANSI
    // literals above survived the round trip.
    let born = sample
        .columns
        .iter()
        .position(|c| c.name == "BORN")
        .unwrap();
    assert_eq!(
        sample.rows[0][born],
        CellValue::DateTime("2024-01-01 00:00:00".into())
    );
    let seen = sample
        .columns
        .iter()
        .position(|c| c.name == "SEEN")
        .unwrap();
    assert_eq!(
        sample.rows[0][seen],
        CellValue::DateTime("2024-01-01 10:00:00".into())
    );

    // OFFSET/FETCH paging, through the copy lane's own entry point: 7 rows
    // in pages of 3. Oracle rejects the `AS` alias every other engine takes,
    // so this is the arm that would fail with the shared text.
    let mut pages = Vec::new();
    let mut first_of_last = CellValue::Null;
    c.fetch_batches(
        &format!("SELECT id FROM {parent} ORDER BY id"),
        3,
        &mut |t| {
            pages.push(t.row_count());
            first_of_last = t.rows[0][0].clone();
            Ok(())
        },
    )
    .expect("fetch_batches");
    assert_eq!(pages, vec![3, 3, 1]);
    assert_eq!(first_of_last, CellValue::Int(7));

    // Row-key discovery out of ALL_CONSTRAINTS instead of information_schema.
    let keys = c
        .query(&octa::db::row_key_sql(
            DbEngine::Oracle,
            None,
            &schema,
            &parent,
        ))
        .expect("row key query");
    let candidates: Vec<octa::db::RowKeyCandidate> = keys
        .rows
        .iter()
        .filter_map(|r| {
            Some(octa::db::RowKeyCandidate {
                constraint_type: r.first()?.to_string(),
                constraint_name: r.get(1)?.to_string(),
                column_name: r.get(2)?.to_string(),
                nullable: r
                    .get(3)
                    .map(|v| v.to_string().eq_ignore_ascii_case("YES"))
                    .unwrap_or(true),
            })
        })
        .collect();
    assert_eq!(choose_row_key(&candidates), vec!["ID".to_string()]);

    // Column metadata for the "Show metadata..." tab.
    let meta = c
        .query(&octa::db::table_metadata_sql(
            DbEngine::Oracle,
            None,
            &schema,
            &parent,
        ))
        .expect("metadata");
    assert_eq!(meta.row_count(), 3);

    // The declared foreign key, read from ALL_CONSTRAINTS + ALL_CONS_COLUMNS.
    let (columns, fks) =
        octa::db::relationships::scan(c.as_mut(), None, std::slice::from_ref(&schema))
            .expect("scan");
    assert!(
        columns
            .iter()
            .any(|(_, t, col)| t == &child && col == "PARENT_ID")
    );
    let fk = fks
        .iter()
        .find(|f| f.child_table == child)
        .expect("the declared foreign key");
    assert_eq!(fk.parent_table, parent);
    assert_eq!(fk.child_column, "PARENT_ID");
    assert_eq!(fk.parent_column, "ID");

    // Replace mode drops through the PL/SQL wrapper: once with the table
    // there, once without, and only ORA-00942 may be swallowed.
    let data = sample_table();
    let repl = format!("OCTA_R_{stamp}");
    for _ in 0..2 {
        let report = c
            .write_table(None, &schema, &repl, DbWriteMode::Replace, &data)
            .expect("replace");
        assert!(report.created);
        assert_eq!(report.rows_written, 2);
    }

    // Every cell kind Octa can write, through the Oracle DDL mapping and the
    // Oracle literal forms, read back as what it went in as. This is the
    // round trip the docs promise: NUMBER(1) booleans, ANSI date literals,
    // and decimals as NUMBER rather than the BINARY_DOUBLE this driver
    // cannot read back.
    let mut mixed = DataTable::empty();
    mixed.columns = ["n", "x", "flag", "d", "ts", "txt"]
        .iter()
        .zip([
            "Int64",
            "Float64",
            "Boolean",
            "Date32",
            "Timestamp(Microsecond, None)",
            "Utf8",
        ])
        .map(|(name, ty)| ColumnInfo {
            name: (*name).into(),
            data_type: ty.into(),
        })
        .collect();
    mixed.rows = vec![vec![
        CellValue::Int(-7),
        CellValue::Float(1.5),
        CellValue::Bool(true),
        CellValue::Date("2024-01-31".into()),
        CellValue::DateTime("2024-01-31 10:00:00".into()),
        CellValue::String("o'hara".into()),
    ]];
    let types = format!("OCTA_T_{stamp}");
    c.write_table(None, &schema, &types, DbWriteMode::Create, &mixed)
        .expect("write every cell kind");
    let back = c
        .query(&format!(
            "SELECT {} FROM {}.{}",
            mixed
                .columns
                .iter()
                .map(|c| q(&c.name))
                .collect::<Vec<_>>()
                .join(", "),
            q(&schema),
            q(&types)
        ))
        .expect("read back");
    assert_eq!(back.rows[0][0], CellValue::Int(-7));
    assert_eq!(back.rows[0][1], CellValue::Float(1.5));
    // A boolean is NUMBER(1) on a server older than 23c, so it comes back as
    // the 1 that was written, not as true.
    assert_eq!(back.rows[0][2], CellValue::Int(1));
    assert_eq!(
        back.rows[0][3],
        CellValue::DateTime("2024-01-31 00:00:00".into())
    );
    assert_eq!(
        back.rows[0][4],
        CellValue::DateTime("2024-01-31 10:00:00".into())
    );
    assert_eq!(back.rows[0][5], CellValue::String("o'hara".into()));

    for t in [&types, &repl, &child, &parent] {
        c.execute(&format!("DROP TABLE {}.{}", q(&schema), q(t)))
            .expect("drop");
    }
}

/// Trino: the statement API end to end. A local coordinator has the `tpch`
/// catalog built in, so the catalogue listings and a real query both have
/// something to find without any setup.
///
/// `OCTA_TEST_TRINO_URL='host=http://127.0.0.1,port=8080,db=tpch,user=octa'`
/// against `docker run -p 8080:8080 trinodb/trino`; the `http://` prefix is
/// what selects plaintext, and a coordinator with no authentication takes any
/// password.
#[test]
fn trino_read_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_TRINO_URL", DbEngine::Trino) else {
        eprintln!("skipped: OCTA_TEST_TRINO_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");

    let one = c.query("SELECT 1 AS one").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));

    // Three-level: catalogs, then schemas within one, then tables.
    let catalogs = c.list_catalogs().expect("list catalogs");
    assert!(catalogs.iter().any(|c| c == "tpch"), "{catalogs:?}");
    let schemas = c.list_schemas(Some("tpch")).expect("list schemas");
    assert!(schemas.iter().any(|s| s == "tiny"), "{schemas:?}");
    let tables = c.list_tables(Some("tpch"), "tiny").expect("list tables");
    assert!(tables.iter().any(|t| t == "nation"), "{tables:?}");

    // Types: tpch.tiny.nation is (bigint, varchar, bigint, varchar).
    let nation = c
        .query("SELECT nationkey, name FROM tpch.tiny.nation ORDER BY nationkey LIMIT 3")
        .expect("query nation");
    assert_eq!(nation.row_count(), 3);
    assert_eq!(nation.columns[0].data_type, "Int64");
    assert_eq!(nation.columns[1].data_type, "Utf8");
    assert_eq!(nation.rows[0][0], CellValue::Int(0));
    assert_eq!(nation.rows[0][1], CellValue::String("ALGERIA".into()));

    // Paging through the copy lane: 25 nations in pages of 10. Trino takes
    // the standard LIMIT/OFFSET form, which is what `paged_sql` emits.
    let mut pages = Vec::new();
    c.fetch_batches(
        "SELECT nationkey FROM tpch.tiny.nation ORDER BY nationkey",
        10,
        &mut |t| {
            pages.push(t.row_count());
            Ok(())
        },
    )
    .expect("fetch_batches");
    assert_eq!(pages, vec![10, 10, 5]);

    // A failed statement must report Trino's own message, which arrives in
    // the result body rather than as an HTTP status.
    let err = c
        .query("SELECT nope FROM tpch.tiny.nation")
        .expect_err("a bad column must fail");
    let text = format!("{err:#}");
    assert!(text.contains("COLUMN_NOT_FOUND"), "{text}");
    // And the connection is still usable afterwards.
    assert_eq!(c.query("SELECT 2 AS two").expect("reuse").row_count(), 1);
}

/// Athena, against a real AWS account. Unlike the other engines there is no
/// container to run it in, so this one only ever runs where someone points it
/// at an account:
/// `OCTA_TEST_ATHENA_URL='host=athena.eu-central-1.amazonaws.com;db=default'`
/// with credentials in the environment or the aws CLI, and a workgroup that
/// sets its own result location (or `athena_output_location` on the saved
/// connection).
#[test]
fn athena_read_live() {
    let Some((mut conn, _)) = conn_from_env("OCTA_TEST_ATHENA_URL", DbEngine::Athena) else {
        eprintln!("skipped: OCTA_TEST_ATHENA_URL not set");
        return;
    };
    // Athena signs every request; there is no password to resolve, and the
    // region rides on the auth mode.
    conn.auth = DbAuth::AwsIam {
        region: std::env::var("AWS_REGION").ok(),
        sso_start_url: None,
        sso_region: None,
        sso_account_id: None,
        sso_role: None,
    };
    conn.athena_output_location = std::env::var("OCTA_TEST_ATHENA_OUTPUT").ok();
    let mut c = connect(&conn, None, None).expect("connect");

    let one = c.query("SELECT 1 AS one").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));

    // The Glue catalogue answers the sidebar's two levels.
    let schemas = c.list_schemas(None).expect("list databases");
    assert!(!schemas.is_empty(), "no Glue databases visible");
    let _ = c.list_tables(None, &schemas[0]).expect("list tables");
}

#[test]
fn snowflake_read_roundtrip() {
    // Read-only smoke test over the SQL API v2 (auth via the connection's
    // configured mode). Env-gated on a real Snowflake account URL.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_SNOWFLAKE_URL", DbEngine::Snowflake) else {
        eprintln!("skipped: OCTA_TEST_SNOWFLAKE_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let one = c.query("SELECT 1 AS ONE").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));
}

#[test]
fn databricks_read_roundtrip() {
    // Read-only smoke test over the Statement Execution API. The `db` field of
    // the URL is the SQL warehouse id. Env-gated on a real workspace URL.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_DATABRICKS_URL", DbEngine::Databricks) else {
        eprintln!("skipped: OCTA_TEST_DATABRICKS_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let one = c.query("SELECT 1 AS one").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));
}

#[test]
fn bigquery_read_roundtrip() {
    // Read-only smoke test over the REST API. The `db` field of the URL is the
    // GCP project id; auth via the connection's ADC / service-account mode.
    // Env-gated on OCTA_TEST_BIGQUERY_URL.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_BIGQUERY_URL", DbEngine::BigQuery) else {
        eprintln!("skipped: OCTA_TEST_BIGQUERY_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let one = c.query("SELECT 1 AS one").expect("select 1");
    assert_eq!(one.row_count(), 1);
    assert_eq!(one.rows[0][0], CellValue::Int(1));
}

/// Live server-to-server copy MySQL -> Postgres through DuckDB (Create,
/// Append, Replace), asserting row counts and values on the Postgres side.
/// Needs BOTH env vars; installs the DuckDB postgres+mysql extensions over
/// the network on first run.
#[test]
fn mysql_to_postgres_copy_live() {
    use octa::db::copy::{DbCopyEnd, copy_table};

    let Some((my_conn, my_pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let Some((mut pg_conn, pg_pass)) = conn_from_env("OCTA_TEST_POSTGRES_URL", DbEngine::Postgres)
    else {
        eprintln!("skipped: OCTA_TEST_POSTGRES_URL not set");
        return;
    };

    // Seed a source table in MySQL.
    let mut my = connect(&my_conn, Some(&my_pass), None).expect("connect mysql");
    my.execute("CREATE DATABASE IF NOT EXISTS octa_copy_db")
        .expect("create db");
    my.execute("DROP TABLE IF EXISTS octa_copy_db.people")
        .expect("pre-clean");
    my.execute("CREATE TABLE octa_copy_db.people (id BIGINT PRIMARY KEY, name VARCHAR(50))")
        .expect("create source");
    my.execute("INSERT INTO octa_copy_db.people VALUES (1, 'ada'), (2, 'o''hara'), (3, 'zoe')")
        .expect("seed");

    let source = DbCopyEnd {
        ssh_secret: None,
        conn: my_conn.clone(),
        catalog: None,
        schema: "octa_copy_db".into(),
        table: "people".into(),
    };
    let target = DbCopyEnd {
        ssh_secret: None,
        conn: pg_conn.clone(),
        catalog: None,
        schema: "public".into(),
        table: "octa_copied_people".into(),
    };

    // Create: table appears on Postgres with all rows.
    let report = copy_table(
        &source,
        Some(&my_pass),
        &target,
        Some(&pg_pass),
        DbWriteMode::Create,
        &|_| {},
    )
    .expect("create copy");
    assert_eq!(report.rows_copied, 3);
    assert!(report.created);

    let mut pg = connect(&pg_conn, Some(&pg_pass), None).expect("connect pg");
    let back = pg
        .query("SELECT id, name FROM public.octa_copied_people ORDER BY id")
        .expect("read back");
    assert_eq!(back.row_count(), 3);
    assert_eq!(back.rows[1][1], CellValue::String("o'hara".into()));

    // Append doubles the rows; Replace brings it back to the source count.
    let report = copy_table(
        &source,
        Some(&my_pass),
        &target,
        Some(&pg_pass),
        DbWriteMode::Append,
        &|_| {},
    )
    .expect("append copy");
    assert_eq!(report.rows_copied, 3);
    let n = pg
        .query("SELECT COUNT(*) FROM public.octa_copied_people")
        .expect("count");
    assert_eq!(n.rows[0][0], CellValue::Int(6));

    copy_table(
        &source,
        Some(&my_pass),
        &target,
        Some(&pg_pass),
        DbWriteMode::Replace,
        &|_| {},
    )
    .expect("replace copy");
    let n = pg
        .query("SELECT COUNT(*) FROM public.octa_copied_people")
        .expect("recount");
    assert_eq!(n.rows[0][0], CellValue::Int(3));

    // The target's write gate is enforced.
    pg_conn.allow_writes = false;
    let gated = DbCopyEnd {
        ssh_secret: None,
        conn: pg_conn,
        ..target.clone()
    };
    let err = copy_table(
        &source,
        Some(&my_pass),
        &gated,
        Some(&pg_pass),
        DbWriteMode::Replace,
        &|_| {},
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("Allow writes"), "{err}");

    pg.execute("DROP TABLE public.octa_copied_people")
        .expect("drop pg");
    my.execute("DROP DATABASE octa_copy_db")
        .expect("drop mysql");
}

/// A file compared against a live Postgres table, through the same
/// `compare_join` engine the file-vs-file diff uses. Seeds three rows, then
/// builds a "file" side with one changed row, one dropped and one added, and
/// asserts the diff reports exactly that.
#[test]
fn file_vs_postgres_table_diff_live() {
    let Some((conn, secret)) = conn_from_env("OCTA_TEST_POSTGRES_URL", DbEngine::Postgres) else {
        println!("skipped: OCTA_TEST_POSTGRES_URL");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS octa_diff_live").unwrap();
    c.execute("CREATE TABLE octa_diff_live (id INT PRIMARY KEY, name TEXT)")
        .unwrap();
    c.execute("INSERT INTO octa_diff_live VALUES (1,'a'),(2,'b'),(3,'c')")
        .unwrap();

    let db_side = octa::db::fetch_table::fetch_table(
        &conn,
        Some(&secret),
        None,
        None,
        "public",
        "octa_diff_live",
    )
    .expect("fetch_table");
    assert_eq!(db_side.row_count(), 3, "seeded rows must come back");

    // The "file" side: row 2 changed, row 3 gone, row 4 new.
    let mut file_side = db_side.clone();
    file_side.rows[1][1] = CellValue::String("B".into());
    file_side.rows.retain(|r| r[0] != CellValue::Int(3));
    file_side
        .rows
        .push(vec![CellValue::Int(4), CellValue::String("d".into())]);

    let result = octa::data::compare::compare_join(
        &file_side,
        &db_side,
        &["id".to_string()],
        &octa::data::compare::CompareOptions::default(),
    )
    .expect("compare_join");
    assert_eq!(result.changed.len(), 1, "one changed row");
    assert_eq!(result.only_in_a.len(), 1, "id 4 is file-only");
    assert_eq!(result.only_in_b.len(), 1, "id 3 is database-only");

    c.execute("DROP TABLE octa_diff_live").unwrap();
}

/// An unqualified table name falls back to the connection's own database
/// rather than guessing a schema.
#[test]
fn fetch_table_defaults_the_schema_live() {
    let Some((conn, secret)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        println!("skipped: OCTA_TEST_MYSQL_URL");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS octa_fetch_live").unwrap();
    c.execute("CREATE TABLE octa_fetch_live (id INT PRIMARY KEY)")
        .unwrap();
    c.execute("INSERT INTO octa_fetch_live VALUES (1),(2)")
        .unwrap();

    let t =
        octa::db::fetch_table::fetch_table(&conn, Some(&secret), None, None, "", "octa_fetch_live")
            .expect("fetch_table with an empty schema");
    assert_eq!(t.row_count(), 2);

    c.execute("DROP TABLE octa_fetch_live").unwrap();
}

/// Postgres `numeric` must survive the round trip exactly.
///
/// Regression test for a silent data-loss bug: tokio-postgres has no
/// `FromSql<String>` for NUMERIC, the generic fallback swallowed the error,
/// and every decimal column read as NULL. Because a database tab writes back
/// full rows, saving any edit then replaced real values on the server with
/// NULL. Money columns are the common case, so this asserts every value
/// arrives as exactly the number stored (`99.50` is the number 99.5).
#[test]
fn postgres_numeric_round_trip_live() {
    let env_var = "OCTA_TEST_POSTGRES_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Postgres) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");

    c.execute("DROP TABLE IF EXISTS octa_numeric_probe").ok();
    c.execute(
        "CREATE TABLE octa_numeric_probe (\
             id int PRIMARY KEY, money numeric(12,2), tiny numeric, \
             big numeric, neg numeric(10,4), nul numeric)",
    )
    .expect("create probe table");
    c.execute(
        "INSERT INTO octa_numeric_probe VALUES \
         (1, 99.50, 0.05, 10000, -1234.5678, NULL), \
         (2, 120.50, 0.000005, 123456789, -0.0001, NULL), \
         (3, 0.00, 12345678.87654321, 1, 0.0000, NULL)",
    )
    .expect("insert probe rows");

    let got = c
        .query("SELECT id, money, tiny, big, neg, nul FROM octa_numeric_probe ORDER BY id")
        .expect("select");
    c.execute("DROP TABLE octa_numeric_probe").ok();

    let cell = |row: usize, col: usize| -> String {
        got.get(row, col).map(|v| v.to_string()).unwrap_or_default()
    };

    assert_eq!(got.row_count(), 3, "expected three probe rows");
    assert_eq!(cell(0, 1), "99.5");
    assert_eq!(cell(1, 1), "120.5");
    assert_eq!(cell(2, 1), "0.0");
    // Values below one exercise a negative weight in the wire format.
    assert_eq!(cell(0, 2), "0.05");
    assert_eq!(cell(1, 2), "0.000005");
    // More than one base-10000 group, integer and fractional.
    assert_eq!(cell(2, 2), "12345678.87654321");
    assert_eq!(cell(0, 3), "10000");
    assert_eq!(cell(1, 3), "123456789");
    // Negatives keep their sign and scale.
    assert_eq!(cell(0, 4), "-1234.5678");
    assert_eq!(cell(1, 4), "-0.0001");
    assert_eq!(cell(2, 4), "0.0");
    // A real NULL must still read as NULL, not as an empty decimal.
    assert!(
        matches!(got.get(0, 5), Some(CellValue::Null) | None),
        "NULL numeric should stay NULL, got {:?}",
        got.get(0, 5)
    );
}

/// Every Postgres type outside the handful Octa decodes natively (integers,
/// floats, booleans, dates, timestamps, NUMERIC) must read as the text
/// Postgres itself prints, never as NULL. The expected values come from the
/// server: the same columns cast to `::text` in a second query. `bytea` is
/// the exception, it must arrive as real bytes.
#[test]
fn postgres_every_column_type_reads_as_postgres_prints_it_live() {
    let env_var = "OCTA_TEST_POSTGRES_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Postgres) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS octa_types_probe").ok();
    c.execute("DROP TYPE IF EXISTS octa_mood").ok();
    c.execute("CREATE TYPE octa_mood AS ENUM ('sad', 'happy')")
        .expect("create enum");
    c.execute(
        "CREATE TABLE octa_types_probe (\
             id int PRIMARY KEY, u uuid, j json, jb jsonb, b bytea, t time, \
             tz timetz, iv interval, ip inet, net cidr, mac macaddr, \
             arr int[], tarr text[], m money, x xml, mood octa_mood, \
             bits varbit, tsv tsvector, pt point, rng int4range)",
    )
    .expect("create probe table");
    c.execute(
        "INSERT INTO octa_types_probe VALUES (1, \
             'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '{\"a\": [1, 2]}', \
             '{\"b\": {\"c\": null}}', '\\xdeadbeef00', '12:34:56.789', \
             '12:34:56+02', '1 year 2 mons 3 days 04:05:06.5', \
             '192.168.0.1/24', '10.0.0.0/8', '08:00:2b:01:02:03', \
             '{1,2,NULL}', '{\"a,b\",\"x\\\"y\",plain}', '12.34', \
             '<r><i>1</i></r>', 'happy', B'1011', 'fat cat sat', \
             '(1.5,2)', '[1,10)'), (2, NULL, NULL, NULL, NULL, NULL, NULL, \
             NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, \
             NULL, NULL, NULL)",
    )
    .expect("insert probe rows");

    let got = c
        .query("SELECT * FROM octa_types_probe ORDER BY id")
        .expect("select");
    let names: Vec<String> = got.columns.iter().map(|c| c.name.clone()).collect();
    let text_select = names
        .iter()
        .map(|n| format!("{n}::text"))
        .collect::<Vec<_>>()
        .join(", ");
    let want = c
        .query(&format!(
            "SELECT {text_select} FROM octa_types_probe ORDER BY id"
        ))
        .expect("select as text");
    c.execute("DROP TABLE octa_types_probe").ok();
    c.execute("DROP TYPE octa_mood").ok();

    assert_eq!(got.row_count(), 2, "expected two probe rows");
    for (col, name) in names.iter().enumerate().skip(1) {
        let got_cell = got.get(0, col).cloned().unwrap_or(CellValue::Null);
        if name == "b" {
            assert_eq!(
                got_cell,
                CellValue::Binary(vec![0xde, 0xad, 0xbe, 0xef, 0x00]),
                "bytea must arrive as bytes"
            );
        } else {
            let want_text = want.get(0, col).map(|v| v.to_string()).unwrap_or_default();
            assert_eq!(
                got_cell.to_string(),
                want_text,
                "column {name} must read as Postgres prints it, got {got_cell:?}"
            );
        }
        assert_eq!(
            got.get(1, col).cloned().unwrap_or(CellValue::Null),
            CellValue::Null,
            "a real NULL in {name} must stay NULL"
        );
    }
}

/// Saving an edit to one cell must leave every other column on the server
/// exactly as it was. A writable tab writes back whole rows, so any column
/// that was read wrongly is overwritten with the wrong value; a `uuid` key
/// read wrongly addresses no row at all.
#[test]
fn postgres_editing_one_cell_keeps_every_other_column_live() {
    use octa::db::write_back::{RowIdentity, apply_write_back, build_write_back_plan};
    let env_var = "OCTA_TEST_POSTGRES_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Postgres) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    // A server in a zone other than UTC: initdb takes the machine's zone, so
    // an on-premises server in Germany runs Europe/Berlin. A role of its own
    // carries that default, so no other test's session sees it.
    let mut admin = connect(&conn, Some(&secret), None).expect("connect");
    admin
        .execute(
            "DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'octa_tz') \
             THEN CREATE ROLE octa_tz LOGIN PASSWORD 'octa_tz_pw'; END IF; END $$",
        )
        .expect("create role");
    admin
        .execute("ALTER ROLE octa_tz SET timezone = 'Europe/Berlin'")
        .expect("role zone");
    pg_schema_grant(&mut admin, "octa_tz");
    let mut berlin = conn.clone();
    berlin.username = "octa_tz".to_string();
    let mut c = connect(&berlin, Some("octa_tz_pw"), None).expect("connect as octa_tz");
    let table = "octa_types_wb";
    c.execute(&format!("DROP TABLE IF EXISTS {table}")).ok();
    c.execute(&format!(
        "CREATE TABLE {table} (id uuid PRIMARY KEY, name text, jb jsonb, \
         b bytea, iv interval, arr int[], ip inet, ts timestamp, \
         tstz timestamptz)"
    ))
    .expect("create table");
    c.execute(&format!(
        "INSERT INTO {table} VALUES ('a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', \
         'before', '{{\"k\": 1}}', '\\x00ff10', '2 days 03:00:00', '{{4,5}}', \
         '10.1.2.3', '2024-01-02 03:04:05.789012', \
         '2024-01-02 03:04:05.5+02')"
    ))
    .expect("seed row");
    let oracle = format!(
        "SELECT id::text, name, jb::text, encode(b, 'hex'), iv::text, \
         arr::text, ip::text, ts::text, (tstz AT TIME ZONE 'UTC')::text \
         FROM {table}"
    );
    let before = c.query(&oracle).expect("before");

    let mut t = c
        .query(&octa::db::select_sample_sql(
            DbEngine::Postgres,
            None,
            "public",
            table,
            1000,
        ))
        .expect("load");
    t.db_meta = Some(octa::data::DbRowMeta {
        table_name: table.to_string(),
        schema: Some("public".to_string()),
        row_tags: vec![Some(0)],
        original: std::collections::HashMap::from([(0, t.rows[0].clone())]),
        original_columns: t.columns.iter().map(|c| c.name.clone()).collect(),
    });
    let name_col = t.columns.iter().position(|c| c.name == "name").unwrap();
    t.rows[0][name_col] = CellValue::String("after".into());
    let identity = RowIdentity::Key(vec!["id".to_string()]);
    let plan = build_write_back_plan(&t, &identity).expect("plan");
    let report = apply_write_back(
        c.as_mut(),
        DbEngine::Postgres,
        "public",
        table,
        &t.columns,
        &identity,
        &plan,
    )
    .expect("apply");
    let after = c.query(&oracle).expect("after");
    c.execute(&format!("DROP TABLE {table}")).ok();

    assert_eq!(report.updated, 1, "the uuid key must address the row");
    assert!(
        report.merged.is_empty(),
        "the conflict re-read decoded a column differently from the load: {:?}",
        report.merged
    );
    assert_eq!(after.row_count(), 1);
    for col in 0..after.col_count() {
        let name = &after.columns[col].name;
        let (b, a) = (before.get(0, col).unwrap(), after.get(0, col).unwrap());
        if col == 1 {
            assert_eq!(a, &CellValue::String("after".into()), "the edit itself");
        } else {
            assert_eq!(a, b, "column {name} changed although only name was edited");
        }
    }
}

/// Read one row from `table` through Octa, edit `edit_col`, write the whole
/// row back the way a database tab saves, and return the server's own text
/// for every column before and after (from `oracle`, one column each).
fn edit_one_cell_round_trip(
    c: &mut Box<dyn octa::db::DbConnector>,
    engine: DbEngine,
    schema: &str,
    table: &str,
    edit_col: &str,
    oracle: &str,
) -> (DataTable, DataTable) {
    use octa::db::write_back::{RowIdentity, apply_write_back, build_write_back_plan};
    let before = c.query(oracle).expect("before");
    let mut t = c
        .query(&octa::db::select_sample_sql(
            engine, None, schema, table, 1000,
        ))
        .expect("load");
    t.db_meta = Some(octa::data::DbRowMeta {
        table_name: table.to_string(),
        schema: Some(schema.to_string()),
        row_tags: vec![Some(0)],
        original: std::collections::HashMap::from([(0, t.rows[0].clone())]),
        original_columns: t.columns.iter().map(|c| c.name.clone()).collect(),
    });
    let col = t.columns.iter().position(|c| c.name == edit_col).unwrap();
    t.rows[0][col] = CellValue::String("after".into());
    let identity = RowIdentity::Key(vec!["id".to_string()]);
    let plan = build_write_back_plan(&t, &identity).expect("plan");
    let report = apply_write_back(
        c.as_mut(),
        engine,
        schema,
        table,
        &t.columns,
        &identity,
        &plan,
    )
    .expect("apply");
    assert_eq!(report.updated, 1, "the key must address the row");
    assert!(
        report.merged.is_empty(),
        "the conflict re-read decoded a column differently from the load: {:?}",
        report.merged
    );
    (before, c.query(oracle).expect("after"))
}

/// Every column but `edited` must be identical before and after the save.
fn assert_only_edit_changed(before: &DataTable, after: &DataTable, edited: usize) {
    assert_eq!(after.row_count(), 1);
    for col in 0..after.col_count() {
        let name = &after.columns[col].name;
        let (b, a) = (before.get(0, col).unwrap(), after.get(0, col).unwrap());
        if col == edited {
            assert_eq!(a.to_string(), "after", "the edit itself");
        } else {
            assert_eq!(
                a, b,
                "column {name} changed although only one cell was edited"
            );
        }
    }
}

/// Load `table` the way a database tab does, set `edits` (id, column, value)
/// and save them through the write-back, keyed on `id`.
fn save_cells(
    c: &mut Box<dyn octa::db::DbConnector>,
    engine: DbEngine,
    schema: &str,
    table: &str,
    edits: &[(i64, &str, CellValue)],
) -> anyhow::Result<()> {
    use octa::db::write_back::{RowIdentity, apply_write_back, build_write_back_plan};
    let mut t = c.query(&octa::db::select_sample_sql(
        engine, None, schema, table, 1000,
    ))?;
    t.db_meta = Some(octa::data::DbRowMeta {
        table_name: table.to_string(),
        schema: Some(schema.to_string()),
        row_tags: (0..t.row_count() as i64).map(Some).collect(),
        original: (0..).zip(t.rows.iter().cloned()).collect(),
        original_columns: t.columns.iter().map(|c| c.name.clone()).collect(),
    });
    for (id, name, value) in edits {
        let col = t.columns.iter().position(|c| c.name == *name).unwrap();
        let row = t
            .rows
            .iter()
            .position(|r| r[0] == CellValue::Int(*id))
            .unwrap();
        t.rows[row][col] = value.clone();
    }
    let identity = RowIdentity::Key(vec!["id".to_string()]);
    let plan = build_write_back_plan(&t, &identity)?;
    apply_write_back(
        c.as_mut(),
        engine,
        schema,
        table,
        &t.columns,
        &identity,
        &plan,
    )
    .map(|_| ())
}

/// `time` reads as Time and an interval stored as whole days plus under a
/// day as Duration; editing both writes what Postgres then prints. An
/// interval stored any other way (`51:00:00`) or with a month makes the
/// column text, and saving those rows leaves the server values as they were.
#[test]
fn postgres_time_and_interval_round_trip_live() {
    let env_var = "OCTA_TEST_POSTGRES_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Postgres) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let h = 3_600_000_000_000i64;

    c.execute("DROP TABLE IF EXISTS octa_tt").ok();
    c.execute("CREATE TABLE octa_tt (id int PRIMARY KEY, t time, i interval)")
        .expect("create");
    c.execute("INSERT INTO octa_tt VALUES (1, '14:30:00.25', '1 day 06:15:00')")
        .expect("seed");
    let got = c.query("SELECT t, i FROM octa_tt").expect("load");
    assert_eq!(
        got.get(0, 0),
        Some(&CellValue::Time(14 * h + h / 2 + 250_000_000))
    );
    assert_eq!(got.get(0, 1), Some(&CellValue::Duration(30 * h + h / 4)));
    let edits = [
        (1, "t", CellValue::Time(8 * h + 500_000_000)),
        (1, "i", CellValue::Duration(-(30 * h + h / 2))),
    ];
    save_cells(&mut c, DbEngine::Postgres, "public", "octa_tt", &edits).expect("save");
    let server = c
        .query("SELECT t::text, i::text FROM octa_tt")
        .expect("server text");
    let reread = c.query("SELECT i FROM octa_tt").expect("reread");
    c.execute("DROP TABLE octa_tt").ok();
    assert_eq!(
        server.get(0, 0),
        Some(&CellValue::String("08:00:00.5".into()))
    );
    assert_eq!(
        server.get(0, 1),
        Some(&CellValue::String("-1 days -06:30:00".into()))
    );
    assert_eq!(
        reread.get(0, 0),
        Some(&CellValue::Duration(-(30 * h + h / 2)))
    );

    c.execute("DROP TABLE IF EXISTS octa_tt_text").ok();
    c.execute("CREATE TABLE octa_tt_text (id int PRIMARY KEY, i interval, note text)")
        .expect("create");
    c.execute(
        "INSERT INTO octa_tt_text VALUES (1, '51:00:00', 'a'), (2, '1 mon', 'b'), \
         (3, '2 days 03:00:00', 'c')",
    )
    .expect("seed");
    let got = c
        .query("SELECT i FROM octa_tt_text ORDER BY id")
        .expect("load");
    let oracle = "SELECT i::text FROM octa_tt_text ORDER BY id";
    let before = c.query(oracle).expect("before");
    let edits = [1, 2, 3].map(|id| (id, "note", CellValue::String("z".into())));
    save_cells(&mut c, DbEngine::Postgres, "public", "octa_tt_text", &edits).expect("save");
    let after = c.query(oracle).expect("after");
    c.execute("DROP TABLE octa_tt_text").ok();
    assert_eq!(got.columns[0].data_type, "Utf8");
    assert_eq!(got.get(0, 0), Some(&CellValue::String("51:00:00".into())));
    assert_eq!(
        after.rows, before.rows,
        "saving the rows changed an interval"
    );
}

/// MySQL's TIME is a Duration (-838:59:59 to 838:59:59). A save writes it
/// back as MySQL prints it; a value outside that range is refused before
/// anything is sent, since MySQL would clip it without a word.
#[test]
fn mysql_time_beyond_a_day_and_the_refusal_live() {
    let env_var = "OCTA_TEST_MYSQL_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::MySql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let schema = conn.database.clone();
    let (h, m, s) = (3_600_000_000_000i64, 60_000_000_000i64, 1_000_000_000i64);
    c.execute("DROP TABLE IF EXISTS octa_tt").ok();
    c.execute("CREATE TABLE octa_tt (id int PRIMARY KEY, d time(6))")
        .expect("create");
    c.execute("INSERT INTO octa_tt VALUES (1, '-838:59:59'), (2, '30:15:00.5')")
        .expect("seed");
    let got = c.query("SELECT d FROM octa_tt ORDER BY id").expect("load");
    let server_text = |c: &mut Box<dyn octa::db::DbConnector>| {
        c.query("SELECT CAST(d AS CHAR) FROM octa_tt WHERE id = 1")
            .expect("server text")
            .get(0, 0)
            .cloned()
    };
    save_cells(
        &mut c,
        DbEngine::MySql,
        &schema,
        "octa_tt",
        &[(1, "d", CellValue::Duration(100 * h))],
    )
    .expect("save");
    let saved = server_text(&mut c);
    let refused = save_cells(
        &mut c,
        DbEngine::MySql,
        &schema,
        "octa_tt",
        &[(1, "d", CellValue::Duration(900 * h))],
    );
    let after_refusal = server_text(&mut c);
    c.execute("DROP TABLE octa_tt").ok();

    assert_eq!(
        got.get(0, 0),
        Some(&CellValue::Duration(-(838 * h + 59 * m + 59 * s)))
    );
    assert_eq!(
        got.get(1, 0),
        Some(&CellValue::Duration(30 * h + 15 * m + s / 2))
    );
    let hundred = Some(CellValue::String("100:00:00.000000".into()));
    assert_eq!(saved, hundred);
    let err = format!("{:#}", refused.expect_err("900 h must be refused"));
    assert!(err.contains("outside MySQL's TIME range"), "{err}");
    assert_eq!(after_refusal, hundred, "the refused save changed the row");
}

/// SQL Server types outside the plain numbers, text, booleans and dates must
/// read as their values, never as NULL, and times keep their fractions.
#[test]
fn mssql_every_column_type_reads_back_live() {
    let env_var = "OCTA_TEST_MSSQL_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Mssql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS octa_types_probe").ok();
    c.execute(
        "CREATE TABLE octa_types_probe (id int PRIMARY KEY, d decimal(12,2), \
         n numeric(20,6), z decimal(10,0), m money, g uniqueidentifier, \
         vb varbinary(10), t time(7), dto datetimeoffset(7), dt2 datetime2(7), \
         dtl datetime, x xml, nv nvarchar(20))",
    )
    .expect("create probe table");
    c.execute(
        "INSERT INTO octa_types_probe VALUES (1, 99.50, -0.000123, 123, 12.34, \
         'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11', 0xDEADBEEF00, '12:34:56.1234567', \
         '2024-01-02 03:04:05.1234567 +02:00', '2024-01-02 03:04:05.1234567', \
         '2024-01-02 03:04:05.003', '<r>1</r>', N'Grüße'), (2, NULL, NULL, NULL, \
         NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
    )
    .expect("insert probe rows");
    let got = c
        .query("SELECT * FROM octa_types_probe ORDER BY id")
        .expect("select");
    c.execute("DROP TABLE octa_types_probe").ok();

    let want = [
        // Exact: a Float where it is the same number, a whole one an Int.
        CellValue::Float(99.5),
        CellValue::Float(-0.000123),
        CellValue::Int(123),
        CellValue::Float(12.34),
        CellValue::String("A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11".into()),
        CellValue::Binary(vec![0xde, 0xad, 0xbe, 0xef, 0x00]),
        // 12:34:56.1234567 as nanoseconds since midnight: `time` keeps its 100 ns.
        CellValue::Time(45_296_123_456_700),
        CellValue::String("2024-01-02 03:04:05.1234567 +02:00".into()),
        CellValue::DateTime("2024-01-02 03:04:05.1234567".into()),
        CellValue::DateTime("2024-01-02 03:04:05.003".into()),
        CellValue::String("<r>1</r>".into()),
        CellValue::String("Grüße".into()),
    ];
    assert_eq!(got.row_count(), 2);
    for (k, expected) in want.iter().enumerate() {
        let col = k + 1;
        let name = &got.columns[col].name;
        assert_eq!(got.get(0, col), Some(expected), "column {name}");
        assert_eq!(
            got.get(1, col),
            Some(&CellValue::Null),
            "NULL {name} stays NULL"
        );
    }
}

/// Saving one edited cell must leave every other SQL Server column as it was.
#[test]
fn mssql_editing_one_cell_keeps_every_other_column_live() {
    let env_var = "OCTA_TEST_MSSQL_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Mssql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let table = "octa_types_wb";
    c.execute(&format!("DROP TABLE IF EXISTS dbo.{table}")).ok();
    c.execute(&format!(
        "CREATE TABLE dbo.{table} (id int PRIMARY KEY, name nvarchar(20), \
         d decimal(12,2), m money, g uniqueidentifier, vb varbinary(10), \
         t time(7), dto datetimeoffset(7), dt2 datetime2(7), dtl datetime, x xml)"
    ))
    .expect("create table");
    c.execute(&format!(
        "INSERT INTO dbo.{table} VALUES (1, 'before', 99.50, 12.34, \
         'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11', 0x00FF10, '12:34:56.1234567', \
         '2024-01-02 03:04:05.1234567 +02:00', '2024-01-02 03:04:05.1234567', \
         '2024-01-02 03:04:05.003', '<r>1</r>')"
    ))
    .expect("seed row");
    let oracle = format!(
        "SELECT CAST(id AS nvarchar(20)), name, CAST(d AS nvarchar(50)), \
         CONVERT(nvarchar(50), m, 2), CAST(g AS nvarchar(50)), \
         CONVERT(nvarchar(50), vb, 1), CAST(t AS nvarchar(50)), \
         CONVERT(nvarchar(60), dto, 121), CONVERT(nvarchar(60), dt2, 121), \
         CONVERT(nvarchar(60), dtl, 121), CAST(x AS nvarchar(max)) FROM dbo.{table}"
    );
    let (before, after) =
        edit_one_cell_round_trip(&mut c, DbEngine::Mssql, "dbo", table, "name", &oracle);
    c.execute(&format!("DROP TABLE dbo.{table}")).ok();
    assert_only_edit_changed(&before, &after, 1);
}

/// With the connection's `datetimeoffset_as_timestamp` option, DATETIMEOFFSET
/// reads as the moment in UTC, typed as a timestamp, and a save keeps that
/// moment (SQL Server stores it back at +00:00, which the option documents).
#[test]
fn mssql_datetimeoffset_as_timestamp_keeps_the_moment_live() {
    let env_var = "OCTA_TEST_MSSQL_URL";
    let Some((mut conn, secret)) = conn_from_env(env_var, DbEngine::Mssql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    conn.datetimeoffset_as_timestamp = true;
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let table = "octa_dto_ts";
    c.execute(&format!("DROP TABLE IF EXISTS dbo.{table}")).ok();
    c.execute(&format!(
        "CREATE TABLE dbo.{table} (id int PRIMARY KEY, name nvarchar(20), \
         dto datetimeoffset(7))"
    ))
    .expect("create table");
    c.execute(&format!(
        "INSERT INTO dbo.{table} VALUES (1, 'before', '2024-01-02 03:04:05.1234567 +02:00')"
    ))
    .expect("seed row");
    let got = c
        .query(&format!("SELECT dto FROM dbo.{table}"))
        .expect("select");
    assert_eq!(got.columns[0].data_type, "Timestamp(Microsecond, None)");
    assert_eq!(
        got.get(0, 0),
        Some(&CellValue::DateTime("2024-01-02 01:04:05.1234567".into()))
    );

    let oracle = format!(
        "SELECT CAST(id AS nvarchar(20)), name, \
         CONVERT(nvarchar(60), SWITCHOFFSET(dto, '+00:00'), 121) FROM dbo.{table}"
    );
    let (before, after) =
        edit_one_cell_round_trip(&mut c, DbEngine::Mssql, "dbo", table, "name", &oracle);
    c.execute(&format!("DROP TABLE dbo.{table}")).ok();
    assert_only_edit_changed(&before, &after, 1);
}

/// MySQL binary columns must arrive as bytes, not as text with every
/// invalid byte replaced, and a save must write the same bytes back.
#[test]
fn mysql_binary_columns_keep_their_bytes_live() {
    let env_var = "OCTA_TEST_MYSQL_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::MySql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let schema = conn.database.clone();
    let table = "octa_types_wb";
    c.execute(&format!("DROP TABLE IF EXISTS {table}")).ok();
    c.execute(&format!(
        "CREATE TABLE {table} (id int PRIMARY KEY, name varchar(20), b blob, \
         vb varbinary(10), bn binary(4), bits bit(8), t text, dt datetime(6), \
         tm time(6), dec_col decimal(12,2))"
    ))
    .expect("create table");
    c.execute(&format!(
        "INSERT INTO {table} VALUES (1, 'before', X'00FFFE80', X'DEAD', X'01020304', \
         b'1011', 'Grüße C:\\\\temp', '2024-01-02 03:04:05.123456', '12:34:56.5', 99.50)"
    ))
    .expect("seed row");
    let got = c
        .query(&format!("SELECT b, vb, bn, t FROM {table}"))
        .expect("select");
    assert_eq!(
        got.get(0, 0),
        Some(&CellValue::Binary(vec![0x00, 0xff, 0xfe, 0x80]))
    );
    assert_eq!(got.get(0, 1), Some(&CellValue::Binary(vec![0xde, 0xad])));
    assert_eq!(got.get(0, 2), Some(&CellValue::Binary(vec![1, 2, 3, 4])));
    assert_eq!(
        got.get(0, 3),
        Some(&CellValue::String("Grüße C:\\temp".into()))
    );

    let oracle = format!(
        "SELECT CAST(id AS CHAR), name, HEX(b), HEX(vb), HEX(bn), HEX(bits), t, \
         CAST(dt AS CHAR), CAST(tm AS CHAR), CAST(dec_col AS CHAR) FROM {table}"
    );
    let (before, after) =
        edit_one_cell_round_trip(&mut c, DbEngine::MySql, &schema, table, "name", &oracle);
    c.execute(&format!("DROP TABLE {table}")).ok();
    assert_only_edit_changed(&before, &after, 1);
}

/// A statement that keeps the server silent for longer than 30 s still
/// returns. tiberius 0.13 added a 30 s `command_timeout` by default; the
/// connector turns it off, because a big sort or aggregate routinely goes
/// that long without a token and the user already has Cancel.
#[test]
fn mssql_long_query_no_timeout_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MSSQL_URL", DbEngine::Mssql) else {
        eprintln!("skipped: OCTA_TEST_MSSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    let t = c
        .query("WAITFOR DELAY '00:00:35'; SELECT 1 AS one")
        .expect("a 35 s statement must not time out");
    assert_eq!(t.row_count(), 1);
}

/// 30 rows covering what the server path special-cases: an id, a float, a
/// Boolean (correlated as 1/0), a nullable integer with one far outlier, and
/// nullable lowercase text (no collation differences, one clear mode).
fn pushdown_table() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = [
        ("id", "Int64"),
        ("price", "Float64"),
        ("flag", "Boolean"),
        ("qty", "Int64"),
        ("name", "Utf8"),
    ]
    .iter()
    .map(|(n, d)| ColumnInfo {
        name: (*n).into(),
        data_type: (*d).into(),
    })
    .collect();
    let names = ["ada", "bob", "cy", "dee", "ada", "eve"];
    t.rows = (0..30i64)
        .map(|i| {
            vec![
                CellValue::Int(i),
                CellValue::Float((i * 37 % 23) as f64 * 1.25 + 0.5),
                CellValue::Bool(i % 3 != 0),
                match i {
                    _ if i % 7 == 2 => CellValue::Null,
                    29 => CellValue::Int(10_000),
                    _ => CellValue::Int(i % 5 + i / 4),
                },
                if i % 9 == 4 {
                    CellValue::Null
                } else {
                    CellValue::String(names[(i % 6) as usize].into())
                },
            ]
        })
        .collect();
    t
}

fn assert_cells_match(what: &str, a: &CellValue, b: &CellValue) {
    let f = |v: &CellValue| v.to_string().trim().parse::<f64>().ok();
    match (f(a), f(b)) {
        (Some(x), Some(y)) => assert!(
            (x - y).abs() <= 1e-9 * x.abs().max(1.0),
            "{what}: {x} vs {y}"
        ),
        _ => assert_eq!(a.to_string(), b.to_string(), "{what}"),
    }
}

/// Server Summary, Data quality, Value frequency and Correlation against
/// the in-memory engines over the same seeded rows. Runs in the db-live CI
/// job for Postgres and MySQL; a no-op without the env var.
fn pushdown_parity(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::data::summary::SummaryStat;
    use octa::db::pushdown as p;
    let _cap = row_cap_lock();

    let Some((conn, secret)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let data = pushdown_table();
    let target = format!(
        "{}.{}",
        engine.quote_ident(schema),
        engine.quote_ident("octa_pushdown")
    );
    c.execute(&format!("DROP TABLE IF EXISTS {target}")).ok();
    c.write_table(None, schema, "octa_pushdown", DbWriteMode::Create, &data)
        .expect("seed");
    let src = p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: schema.into(),
        table: "octa_pushdown".into(),
        filter: None,
        derived: Vec::new(),
    };
    let stop = std::sync::atomic::AtomicBool::new(false);
    let total = p::count_rows(c.as_mut(), &src, &stop).unwrap();
    assert_eq!(total, data.row_count());
    let flag = 2;

    // Summary: every statistic both paths compute exactly. The Boolean's
    // value statistics are text on the server ("true" on Postgres, "1" on
    // MySQL), so only its counts are compared.
    let exact = [
        SummaryStat::Min,
        SummaryStat::Max,
        SummaryStat::Sum,
        SummaryStat::Mean,
        SummaryStat::Std,
        SummaryStat::Median,
        SummaryStat::Q25,
        SummaryStat::Q75,
        SummaryStat::Mode,
        SummaryStat::ModeCount,
        SummaryStat::NotNullCount,
        SummaryStat::NullCount,
        SummaryStat::NullPercent,
        SummaryStat::UniqueCount,
        SummaryStat::DistinctRatio,
        SummaryStat::TextLenMin,
        SummaryStat::TextLenMax,
        SummaryStat::TotalRows,
    ];
    let counts_only = [
        "not_null",
        "null_count",
        "null_percent",
        "unique_count",
        "distinct_ratio",
        "total_rows",
    ];
    let local = octa::data::summary::build_summary_table(&data, &exact).unwrap();
    let (server, _) = p::summary::run(c.as_mut(), &src, &data, total, &exact, &stop).unwrap();
    assert_eq!(server.columns.len(), local.columns.len());
    for r in 0..local.row_count() {
        // Column 0 is the name, 1 the type (BIGINT in memory, Int64 here).
        for col in 2..local.col_count() {
            let id = local.columns[col].name.as_str();
            // The in-memory quartiles are approximate; the server's
            // interpolate (`quartiles_interpolate_on_the_server` pins them).
            if matches!(id, "median" | "q25" | "q75") || (r == flag && !counts_only.contains(&id)) {
                continue;
            }
            assert_cells_match(
                &format!("summary {} {id}", local.get(r, 0).unwrap()),
                local.get(r, col).unwrap(),
                server.get(r, col).unwrap(),
            );
        }
    }

    // Data quality: the server-counted columns.
    let want = octa::data::quality::build_quality_report(&data, Default::default()).unwrap();
    let (got, local_parts) =
        p::quality::run(c.as_mut(), &src, &data, total, Default::default(), &stop).unwrap();
    assert!(!local_parts.by_design.is_empty());
    let ids = octa::data::quality::quality_column_ids();
    for id in [
        "null_percentage",
        "distinct_ratio",
        "outlier_count",
        "score",
    ] {
        let k = ids.iter().position(|x| *x == id).unwrap();
        for (r, column) in data.columns.iter().enumerate() {
            assert_cells_match(
                &format!("quality {} {id}", column.name),
                want.table.get(r, k).unwrap(),
                got.table.get(r, k).unwrap(),
            );
        }
    }

    for col in 0..data.col_count() {
        let local = octa::data::value_frequency::compute_value_frequency(
            &data,
            col,
            None,
            Default::default(),
        )
        .unwrap();
        let server = p::value_frequency::run(
            c.as_mut(),
            &src,
            &data.columns[col],
            None,
            Default::default(),
            &stop,
        )
        .unwrap();
        assert_eq!(
            (local.nulls, local.total_non_null, local.unique_count),
            (server.nulls, server.total_non_null, server.unique_count),
            "column {col}"
        );
    }

    // Correlation over the columns the app picks (the text one stays out:
    // Postgres refuses CAST('ada' AS DOUBLE PRECISION)), Boolean included.
    let cols: Vec<ColumnInfo> = octa::data::correlation::numeric_columns(&data)
        .into_iter()
        .map(|i| data.columns[i].clone())
        .collect();
    assert_eq!(cols.len(), 4);
    for method in [
        octa::data::correlation::CorrMethod::Pearson,
        octa::data::correlation::CorrMethod::Spearman,
    ] {
        let want = octa::data::correlation::correlation_matrix(&data, method);
        let m = p::correlation::run(c.as_mut(), &src, &cols, method, &stop).unwrap();
        assert_eq!(m.columns, want.columns);
        for i in 0..cols.len() {
            for j in 0..cols.len() {
                match (want.matrix[i][j], m.matrix[i][j]) {
                    (Some(x), Some(y)) => {
                        assert!((x - y).abs() < 1e-9, "{method:?} [{i}][{j}] {x} vs {y}")
                    }
                    (x, y) => assert_eq!(x, y, "{method:?} [{i}][{j}]"),
                }
            }
        }
    }
    c.execute(&format!("DROP TABLE {target}")).ok();
}

#[test]
fn postgres_pushdown_parity_live() {
    pushdown_parity(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_pushdown_parity_live() {
    // MySQL "schemas" are databases: create a real one, as mysql_live does.
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_pushdown_db")
        .expect("create db");
    drop(c);
    pushdown_parity(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_pushdown_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_pushdown_db")
        .expect("drop db");
}

/// Join key finder, relationship Measure, Join diagnostics (regex fixes
/// included), Find lookup tables and its row fetch, and the row count, on
/// the server against the in-memory engines, over the same rows.
/// Keys are lowercase with no padding, so MySQL's case-insensitive
/// collation cannot make the two paths disagree.
fn key_pushdown_parity(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::db::pushdown as p;
    let _cap = row_cap_lock();
    let Some((conn, secret)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let text_col = |n: &str| ColumnInfo {
        name: n.into(),
        data_type: "Utf8".into(),
    };
    let s = |v: &str| CellValue::String(v.into());
    let mut customers = DataTable::empty();
    customers.columns = vec![text_col("id"), text_col("city")];
    customers.rows = (1..=6)
        .map(|i| vec![s(&format!("{i:03}")), s(["x", "y"][i % 2])])
        .collect();
    let mut orders = DataTable::empty();
    orders.columns = vec![text_col("cust"), text_col("city"), text_col("note")];
    orders.rows = (0..40)
        .map(|i| {
            let cust = 1 + i % 8; // 7 and 8 have no customer
            // 3 and 6 only ever appear unpadded, so ignoring leading zeros
            // is a fix; the last row gives 008 a second city, so it breaks
            // the cust -> city lookup.
            vec![
                s(&if cust % 3 == 0 {
                    cust.to_string()
                } else {
                    format!("{cust:03}")
                }),
                s(if i == 39 { "z" } else { ["x", "y"][cust % 2] }),
                s(&format!("n{}", i % 3)),
            ]
        })
        .collect();
    let src = |t: &str| p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: schema.into(),
        table: t.into(),
        filter: None,
        derived: Vec::new(),
    };
    for (name, t) in [
        ("octa_pd_customers", &customers),
        ("octa_pd_orders", &orders),
    ] {
        c.execute(&format!(
            "DROP TABLE IF EXISTS {}.{}",
            engine.quote_ident(schema),
            engine.quote_ident(name)
        ))
        .ok();
        c.write_table(None, schema, name, DbWriteMode::Create, t)
            .expect("seed");
    }
    let stop = std::sync::atomic::AtomicBool::new(false);

    let want = octa::data::join_keys::suggest_keys(&[&orders, &customers], usize::MAX);
    assert!(!want.is_empty(), "the fixture must yield key candidates");
    let tables = vec![
        (src("octa_pd_orders"), orders.columns.clone()),
        (src("octa_pd_customers"), customers.columns.clone()),
    ];
    assert_eq!(p::join_keys::run(c.as_mut(), &tables, &stop).unwrap(), want);

    let named = vec![
        ("orders".to_string(), orders.clone()),
        ("customers".to_string(), customers.clone()),
    ];
    let refs: Vec<(String, &DataTable)> = named.iter().map(|(n, t)| (n.clone(), t)).collect();
    let mut want_map = octa::data::rel_map::build_map(
        &refs,
        &octa::data::rel_map::RelMapOptions {
            min_score: 0.0,
            ..Default::default()
        },
    );
    assert!(
        !want_map.edges.is_empty(),
        "the map must have lines to measure"
    );
    let mut got_map = want_map.clone();
    octa::data::rel_map::score_edges(&named, &mut want_map, usize::MAX);
    let froms = vec![
        src("octa_pd_orders").from_sql(),
        src("octa_pd_customers").from_sql(),
    ];
    p::rel_measure::run(c.as_mut(), engine, &froms, &mut got_map, &stop).unwrap();
    assert_eq!(got_map, want_map);

    let mut want_diag = octa::data::join_diag::diagnose(&orders, 0, &customers, 0, usize::MAX);
    let (got_diag, not_checked) = p::join_diag::run(
        c.as_mut(),
        &src("octa_pd_orders"),
        "cust",
        &src("octa_pd_customers"),
        "id",
        &stop,
    )
    .unwrap();
    want_diag.fixes.retain(|f| !not_checked.contains(&f.kind));
    assert!(!want_diag.fixes.is_empty(), "leading zeros must be a fix");
    assert_eq!(got_diag, want_diag);

    let want_lk = octa::data::lookups::find_lookups(&orders, 0.95, &stop);
    assert!(!want_lk.is_empty(), "cust -> city must be a lookup");
    let got_lk = p::lookups::run(
        c.as_mut(),
        &src("octa_pd_orders"),
        &orders.columns,
        orders.row_count(),
        0.95,
        &stop,
    )
    .unwrap();
    assert_eq!(got_lk, want_lk);

    let deps = ["city".to_string()];
    let (got_b, _) = p::lookups::breaking_rows(
        c.as_mut(),
        &src("octa_pd_orders"),
        "cust",
        &deps,
        usize::MAX,
        &stop,
    )
    .unwrap();
    let want_b = octa::data::lookups::breaking_rows(&orders, 0, &[1]).len();
    assert!(want_b > 0, "008 has two cities");
    assert_eq!(got_b.row_count(), want_b);

    // A fresh table may have no statistics yet; then it is counted exactly.
    let rc = p::row_estimate::row_count(c.as_mut(), &src("octa_pd_orders"), &stop).unwrap();
    assert!(rc.estimate || rc.rows == orders.row_count(), "{rc:?}");

    for name in ["octa_pd_customers", "octa_pd_orders"] {
        c.execute(&format!(
            "DROP TABLE {}.{}",
            engine.quote_ident(schema),
            engine.quote_ident(name)
        ))
        .ok();
    }
}

#[test]
fn postgres_key_pushdown_parity_live() {
    key_pushdown_parity(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_key_pushdown_parity_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_pd_keys_db")
        .expect("create db");
    drop(c);
    key_pushdown_parity(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_pd_keys_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_pd_keys_db").expect("drop db");
}

/// Sort, filters, the value list and the exact sample on the server against
/// the in-memory engines, over the same rows.
fn view_pushdown_parity(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::data::conditional_format::CondOp;
    use octa::data::predicate_filter::{PredicateFilter, row_passes};
    use octa::data::search::RowMatcher;
    use octa::db::pushdown as p;
    use octa::db::pushdown::view::{ServerView, SortKey, ViewFilter, page_sql};
    let _cap = row_cap_lock();
    let Some((conn, secret)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "name".into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "n".into(),
            data_type: "Int64".into(),
        },
    ];
    // "APPLE" beside "Apple": MySQL's default collation folds case, which
    // must not merge them in the value list.
    let names = [
        "Apple",
        "apple pie",
        "Banana",
        "",
        "50% off",
        "a_b",
        "Cherry",
        "O'Brien",
        "APPLE",
    ];
    t.rows = (0..400)
        .map(|i| {
            let name = if i % 11 == 4 {
                CellValue::Null
            } else {
                CellValue::String(names[i % names.len()].into())
            };
            let n = if i % 7 == 3 {
                CellValue::Null
            } else {
                CellValue::Int((i as i64 * 37) % 101 - 50)
            };
            vec![CellValue::Int(i as i64), name, n]
        })
        .collect();
    let name = "octa_view_parity";
    c.execute(&format!(
        "DROP TABLE IF EXISTS {}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    ))
    .ok();
    c.write_table(None, schema, name, DbWriteMode::Create, &t)
        .expect("seed");
    let src = p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: schema.into(),
        table: name.into(),
        filter: None,
        derived: Vec::new(),
    };
    let ids = |table: &DataTable| -> Vec<String> {
        (0..table.row_count())
            .map(|r| table.get(r, 0).map(|v| v.to_string()).unwrap_or_default())
            .collect()
    };
    let server = |c: &mut Box<dyn octa::db::DbConnector>, view: &ServerView| -> Vec<String> {
        ids(&c
            .query(&page_sql(
                engine,
                view,
                &src.table_sql(),
                &["id".into()],
                1000,
                0,
            ))
            .unwrap())
    };
    let local = |keep: &dyn Fn(usize) -> bool| -> Vec<String> {
        (0..t.row_count())
            .filter(|&r| keep(r))
            .map(|r| t.get(r, 0).unwrap().to_string())
            .collect()
    };
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };

    // Value filters, comparisons and both search modes.
    let allowed = [
        "apple".to_string(),
        String::new(),
        "O'Brien".to_string(),
        "APPLE".to_string(),
    ];
    let v = ServerView {
        order: vec![],
        filters: vec![ViewFilter::values("name", allowed.clone())],
        derived: Vec::new(),
    };
    assert_eq!(
        sorted(server(&mut c, &v)),
        sorted(local(
            &|r| allowed.contains(&t.get(r, 1).unwrap().to_string())
        ))
    );
    for (col, ty, op, value) in [
        (1, "Utf8", CondOp::Eq, "apple"),
        (1, "Utf8", CondOp::Contains, "%"),
        (1, "Utf8", CondOp::NotContains, "an"),
        (2, "Int64", CondOp::Lt, "0"),
        (2, "Int64", CondOp::Ge, "25"),
        (1, "Utf8", CondOp::Empty, ""),
    ] {
        let pf = PredicateFilter {
            col,
            op,
            value: value.into(),
            case_sensitive: false,
        };
        let f = ViewFilter::compare(&t.columns[col].name, ty, op, value, false).unwrap();
        let v = ServerView {
            order: vec![],
            filters: vec![f],
            derived: Vec::new(),
        };
        assert_eq!(
            sorted(server(&mut c, &v)),
            sorted(local(&|r| row_passes(std::slice::from_ref(&pf), &t, r))),
            "{op:?} {value:?}"
        );
    }
    for (wild, q) in [(false, "APP"), (false, "'b"), (true, "a*e"), (true, "a_b")] {
        let mode = if wild {
            octa::data::SearchMode::Wildcard
        } else {
            octa::data::SearchMode::Plain
        };
        let m = RowMatcher::with_options(q, mode, false, false);
        let cols = vec!["name".to_string(), "n".to_string()];
        let f = if wild {
            ViewFilter::Wildcard {
                columns: cols,
                pattern: q.into(),
                case_sensitive: false,
            }
        } else {
            ViewFilter::Contains {
                columns: cols,
                needle: q.into(),
                case_sensitive: false,
            }
        };
        let v = ServerView {
            order: vec![],
            filters: vec![f],
            derived: Vec::new(),
        };
        assert_eq!(
            sorted(server(&mut c, &v)),
            sorted(local(&|r| [1, 2]
                .iter()
                .any(|&k| m.matches(&t.get(r, k).unwrap().to_string())))),
            "search {q:?}"
        );
    }

    // The sort, with `id` as the tie-break: Octa's stable sort keeps id order.
    for keys in [
        vec![(1usize, true)],
        vec![(1, false)],
        vec![(2, true), (1, false)],
    ] {
        let mut local_sorted = t.clone();
        local_sorted.sort_rows_by_columns(&keys, TextOrder::Letters);
        let order = keys
            .iter()
            .map(|&(k, asc)| SortKey {
                column: t.columns[k].name.clone(),
                ascending: asc,
                text: p::view::is_text_type(&t.columns[k].data_type),
            })
            .collect();
        let v = ServerView {
            order,
            filters: vec![],
            derived: Vec::new(),
        };
        assert_eq!(server(&mut c, &v), ids(&local_sorted), "{keys:?}");
    }

    // The value list (counted by exact text), and the exact sample.
    let stop = std::sync::atomic::AtomicBool::new(false);
    let want = octa::data::value_frequency::compute_value_frequency(
        &t,
        1,
        None,
        octa::data::value_frequency::BinningMode::None,
    )
    .unwrap();
    let got = p::facets::run(c.as_mut(), &src, &t.columns[1], "", 50, &stop).unwrap();
    assert_eq!(got.unique_count, want.unique_count, "APPLE and Apple apart");
    assert_eq!(got.nulls, want.nulls);
    let label_counts = |rows: &[octa::data::value_frequency::ValueFrequencyRow]| {
        let mut v: Vec<(String, usize)> = rows.iter().map(|r| (r.label.clone(), r.count)).collect();
        v.sort();
        v
    };
    assert_eq!(label_counts(&got.rows), label_counts(&want.rows));
    let (s, capped, _) = p::sample::run(
        c.as_mut(),
        &src,
        25,
        p::sample::SampleMethod::Exact,
        1_000,
        &stop,
    )
    .unwrap();
    assert!(!capped);
    let mut picked = ids(&s);
    picked.sort();
    picked.dedup();
    assert_eq!(picked.len(), 25, "25 distinct rows");
    // Fast runs: block sampling where the catalog has a figure, else exact.
    let (f, _, ran) = p::sample::run(
        c.as_mut(),
        &src,
        10,
        p::sample::SampleMethod::Fast,
        1_000,
        &stop,
    )
    .unwrap();
    assert!(f.row_count() <= 10);
    if engine == DbEngine::MySql {
        assert_eq!(
            ran,
            p::sample::SampleMethod::Exact,
            "MySQL has no block sampling"
        );
    }

    c.execute(&format!(
        "DROP TABLE {}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    ))
    .ok();
}

#[test]
fn postgres_view_pushdown_parity_live() {
    view_pushdown_parity(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_view_pushdown_parity_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_view_db")
        .expect("create db");
    drop(c);
    view_pushdown_parity(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_view_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_view_db").expect("drop db");
}

/// Pivot, Resample and Rolling on the server against the file path's DuckDB
/// SQL over the same rows (see the DuckConn parity tests for the shapes).
fn reshape_pushdown_parity(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::data::pivot::{PivotAgg, pivot_sql};
    use octa::data::timeseries::{
        Interval, ResampleSpec, RollingSpec, TimeAgg, build_resample_sql, build_rolling_sql,
    };
    use octa::db::pushdown as p;
    let _cap = row_cap_lock();
    let Some((conn, secret)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let mut t = DataTable::empty();
    let col = |name: &str, ty: &str| ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    };
    t.columns = vec![
        col("id", "Int64"),
        col("ts", "Timestamp(Microsecond, None)"),
        col("region", "Utf8"),
        col("kind", "Utf8"),
        col("n", "Int64"),
    ];
    // Distinct times (hour and minute pin i mod 120), so the window order
    // has no ties; "B" beside "b" and "10" beside "9" in kind.
    let kinds = ["a", "b", "B", "10", "9"];
    t.rows = (0..120)
        .map(|i: i64| {
            let day = 1 + (i * 7919 % 360);
            let ts = format!(
                "2024-{:02}-{:02} {:02}:{:02}:00",
                1 + (day - 1) / 30,
                1 + (day - 1) % 28,
                i % 24,
                i % 60
            );
            vec![
                CellValue::Int(i),
                CellValue::DateTime(ts),
                CellValue::String(if i % 3 == 0 { "north" } else { "south" }.into()),
                CellValue::String(kinds[i as usize % kinds.len()].into()),
                if i % 11 == 5 {
                    CellValue::Null
                } else {
                    CellValue::Int((i * 37) % 101 - 50)
                },
            ]
        })
        .collect();
    let name = "octa_reshape_parity";
    c.execute(&format!(
        "DROP TABLE IF EXISTS {}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    ))
    .ok();
    c.write_table(None, schema, name, DbWriteMode::Create, &t)
        .expect("seed");
    let src = p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: schema.into(),
        table: name.into(),
        filter: None,
        derived: Vec::new(),
    };
    let cols: Vec<String> = t.columns.iter().map(|c| c.name.clone()).collect();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let norm = |t: &DataTable| -> Vec<Vec<String>> {
        let mut rows: Vec<Vec<String>> = t
            .rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| match p::cell_f64(c) {
                        Some(x) => format!("{x:.6}"),
                        None => c.to_string().chars().take(19).collect(),
                    })
                    .collect()
            })
            .collect();
        rows.sort();
        rows
    };
    let names = |t: &DataTable| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();

    for agg in [PivotAgg::Count, PivotAgg::Sum, PivotAgg::Max] {
        let want = octa::sql::run_query(
            &t,
            &pivot_sql("kind", agg, "n", &["region".into()], &t.columns),
        )
        .unwrap()
        .table;
        let spec = p::pivot::PivotSpec {
            columns: cols.clone(),
            on: "kind".into(),
            agg,
            value: "n".into(),
            value_type: "Int64".into(),
            group: vec!["region".into()],
        };
        let (got, _) = p::pivot::run(c.as_mut(), &src, &spec, 2, 1_000, &stop).unwrap();
        assert_eq!(names(&got), names(&want), "pivot {agg:?}");
        assert_eq!(norm(&got), norm(&want), "pivot {agg:?}");
    }
    for &agg in TimeAgg::ALL {
        for interval in [Interval::Week, Interval::Month, Interval::Quarter] {
            let spec = ResampleSpec {
                time_col: "ts".into(),
                value_cols: vec!["n".into()],
                interval,
                agg,
                group_by: vec!["region".into()],
            };
            let want = octa::sql::run_query(&t, &build_resample_sql(&spec, &t.columns).unwrap())
                .unwrap()
                .table;
            let (got, _) =
                p::timeseries::resample(c.as_mut(), &src, &t.columns, &spec, 1_000, &stop).unwrap();
            assert_eq!(norm(&got), norm(&want), "resample {agg:?} {interval:?}");
        }
        let spec = RollingSpec {
            order_col: "ts".into(),
            value_col: "n".into(),
            window: 3,
            agg,
            partition_by: vec!["region".into()],
        };
        let want = octa::sql::run_query(&t, &build_rolling_sql(&spec, &t.columns).unwrap())
            .unwrap()
            .table;
        let (got, _) = p::timeseries::rolling(
            c.as_mut(),
            &src,
            &t.columns,
            &spec,
            &["id".into()],
            1_000,
            &stop,
        )
        .unwrap();
        assert_eq!(norm(&got), norm(&want), "rolling {agg:?}");
    }

    c.execute(&format!(
        "DROP TABLE {}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    ))
    .ok();
}

#[test]
fn postgres_reshape_pushdown_parity_live() {
    reshape_pushdown_parity(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_reshape_pushdown_parity_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_reshape_db")
        .expect("create db");
    drop(c);
    reshape_pushdown_parity(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_reshape_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_reshape_db").expect("drop db");
}

/// Charts on the server against the local builder over the same rows:
/// Histogram (number and date), Bar per aggregate, Line, and Box (MySQL:
/// not expressible).
fn chart_pushdown_parity(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::data::chart::{
        Aggregation, ChartConfig, ChartData, ChartKind, ChartLimits, build_chart,
    };
    use octa::db::pushdown as p;
    use octa::db::pushdown::chart::{ChartKey, ChartRequest, ServerChart, column_reads};
    let _cap = row_cap_lock();
    let Some((conn, secret)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let col = |name: &str, ty: &str| ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    };
    let mut t = DataTable::empty();
    t.columns = vec![
        col("g", "Utf8"),
        col("n", "Int64"),
        col("f", "Float64"),
        col("d", "Date32"),
    ];
    // Sorted by g then f, g lowercase (MySQL's collation cannot reorder it),
    // distinct f, a NULL n now and then.
    let groups = ["alpha", "beta", "gamma", "delta"];
    let mut rows: Vec<Vec<CellValue>> = (0..80i64)
        .map(|i| {
            vec![
                CellValue::String(groups[(i % 4) as usize].into()),
                if i % 9 == 4 {
                    CellValue::Null
                } else {
                    CellValue::Int((i * 37) % 101 - 50)
                },
                CellValue::Float(i as f64 + 0.5),
                CellValue::Date(format!("2024-{:02}-{:02}", 1 + i % 12, 1 + i % 28)),
            ]
        })
        .collect();
    rows.sort_by(|a, b| a[0].to_string().cmp(&b[0].to_string()));
    t.rows = rows;
    let name = "octa_chart_parity";
    c.execute(&format!(
        "DROP TABLE IF EXISTS {}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    ))
    .ok();
    c.write_table(None, schema, name, DbWriteMode::Create, &t)
        .expect("seed");
    let src = p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: schema.into(),
        table: name.into(),
        filter: None,
        derived: Vec::new(),
    };
    let limits = ChartLimits {
        max_points: 10_000,
        max_categories: 200,
    };
    let all: Vec<usize> = (0..t.row_count()).collect();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let ask = |c: &mut Box<dyn octa::db::DbConnector>, cfg: &ChartConfig| {
        let req = ChartRequest {
            key: ChartKey::of(cfg, limits),
            columns: t.columns.clone(),
            reads: column_reads(&t),
            tie: Vec::new(),
        };
        p::chart::run(c.as_mut(), &src, &req, &stop).unwrap()
    };
    let drawn = |s: ServerChart| match s {
        ServerChart::Drawn { chart, .. } => chart.unwrap(),
        ServerChart::NotExpressible => panic!("expected a chart"),
    };

    for x in [1, 3] {
        let cfg = ChartConfig {
            kind: ChartKind::Histogram,
            x_col: Some(x),
            ..ChartConfig::default()
        };
        let want = build_chart(&t, &all, &cfg, limits).unwrap();
        assert_eq!(drawn(ask(&mut c, &cfg)), want, "histogram x {x}");
    }
    for agg in Aggregation::ALL.iter().copied() {
        let cfg = ChartConfig {
            kind: ChartKind::Bar,
            x_col: Some(0),
            y_cols: vec![1],
            agg,
            ..ChartConfig::default()
        };
        let mut want = build_chart(&t, &all, &cfg, limits).unwrap();
        let mut got = drawn(ask(&mut c, &cfg));
        // Avg / Sum over doubles: compare to six places.
        for prep in [&mut want, &mut got] {
            if let ChartData::Bars { series, .. } = &mut prep.data {
                for s in series {
                    for pt in &mut s.points {
                        pt[1] = (pt[1] * 1e6).round() / 1e6;
                    }
                }
            }
        }
        assert_eq!(got, want, "bar {agg:?}");
    }
    let cfg = ChartConfig {
        kind: ChartKind::Line,
        x_col: Some(2),
        y_cols: vec![1],
        ..ChartConfig::default()
    };
    assert_eq!(
        drawn(ask(&mut c, &cfg)),
        build_chart(&t, &all, &cfg, limits).unwrap(),
        "line"
    );
    let cfg = ChartConfig {
        kind: ChartKind::Box,
        y_cols: vec![1, 2],
        ..ChartConfig::default()
    };
    match (engine, ask(&mut c, &cfg)) {
        (DbEngine::MySql, got) => assert_eq!(got, ServerChart::NotExpressible),
        (_, got) => {
            let (ChartData::Boxes(got), ChartData::Boxes(want)) = (
                drawn(got).data,
                build_chart(&t, &all, &cfg, limits).unwrap().data,
            ) else {
                panic!("boxes");
            };
            assert_eq!(got.len(), want.len(), "boxes");
            for (g, w) in got.iter().zip(&want) {
                for (a, b) in [
                    (g.lower_whisker, w.lower_whisker),
                    (g.q1, w.q1),
                    (g.median, w.median),
                    (g.q3, w.q3),
                    (g.upper_whisker, w.upper_whisker),
                ] {
                    assert!((a - b).abs() < 1e-9, "box {}: {a} vs {b}", g.name);
                }
            }
        }
    }

    c.execute(&format!(
        "DROP TABLE {}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    ))
    .ok();
}

#[test]
fn postgres_chart_pushdown_parity_live() {
    chart_pushdown_parity(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

/// The database's hash of every row (MD5, SHA-256, SHA-512, with trim,
/// upper-case and a NULL text) is the local engine's hash of the same text,
/// and a page of a view with the hash column filters on it.
fn hash_pushdown_parity(engine: DbEngine, env_var: &str, schema: &str) {
    use octa::data::transform::hash_columns::{
        HashColumnsAlgo, HashColumnsSpec, hash_columns_row, row_input,
    };
    use octa::db::pushdown as p;
    use octa::db::pushdown::hash::ServerHash;
    use octa::db::pushdown::view::{ServerView, ViewFilter, page_sql};
    let _cap = row_cap_lock();
    let Some((conn, secret)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let mut t = DataTable::empty();
    t.columns = ["a", "b"]
        .iter()
        .map(|n| ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    let cell = |v: Option<&str>| v.map_or(CellValue::Null, |s| CellValue::String(s.into()));
    t.rows = [
        (Some("x"), Some("y")),
        (Some("  Mixed Case "), None),
        (None, Some("tail ")),
        (Some("o'quote"), Some("caf\u{e9} \u{fc}ber")),
    ]
    .into_iter()
    .map(|(a, b)| vec![cell(a), cell(b)])
    .collect();
    let name = "octa_hash_parity";
    let table = format!(
        "{}.{}",
        engine.quote_ident(schema),
        engine.quote_ident(name)
    );
    c.execute(&format!("DROP TABLE IF EXISTS {table}")).ok();
    c.write_table(None, schema, name, DbWriteMode::Create, &t)
        .expect("seed");
    let src = p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: schema.into(),
        table: name.into(),
        filter: None,
        derived: Vec::new(),
    };
    let names = vec!["a".to_string(), "b".to_string()];
    let stop = std::sync::atomic::AtomicBool::new(false);
    for algo in HashColumnsAlgo::ALL {
        for (trim, upper) in [(false, false), (true, true)] {
            let spec = HashColumnsSpec {
                columns: vec![0, 1],
                algo,
                delimiter: "|".into(),
                null_text: "-".into(),
                trim,
                upper,
            };
            let h = ServerHash::of(&spec, &names, "h");
            let mut got = p::hash::preview(c.as_mut(), &src, &h, 10, &stop).unwrap();
            let mut want: Vec<(String, String)> = (0..t.row_count())
                .map(|r| (row_input(&t, r, &spec), hash_columns_row(&t, r, &spec)))
                .collect();
            got.sort();
            want.sort();
            assert_eq!(got, want, "{algo:?} trim {trim} upper {upper}");
        }
    }
    // A page of a view carrying the hash, filtered on it.
    let spec = HashColumnsSpec {
        columns: vec![0, 1],
        ..HashColumnsSpec::default()
    };
    let digest = hash_columns_row(&t, 3, &spec);
    let view = ServerView {
        filters: vec![ViewFilter::values("h", [digest.clone()])],
        derived: vec![octa::db::pushdown::derived::ServerColumn::Hash(
            ServerHash::of(&spec, &names, "h"),
        )],
        ..Default::default()
    };
    let sql = page_sql(engine, &view, &view.from_item(engine, &table), &[], 10, 0);
    let page = c.query(&sql).unwrap();
    let col = page.columns.iter().position(|c| c.name == "h").expect("h");
    assert_eq!(page.row_count(), 1, "{sql}");
    assert_eq!(page.get(0, col).unwrap().to_string(), digest);
    c.execute(&format!("DROP TABLE {table}")).ok();
}

#[test]
fn postgres_hash_pushdown_parity_live() {
    hash_pushdown_parity(DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public");
}

#[test]
fn mysql_hash_pushdown_parity_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_hash_db")
        .expect("create db");
    drop(c);
    hash_pushdown_parity(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_hash_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_hash_db").expect("drop db");
}

/// A TIMESTAMPTZ X under a non-UTC session: the histogram follows the UTC
/// time the connector shows, not the session's zone; a DATE stays at its
/// midnight.
#[test]
fn postgres_chart_timestamptz_follows_the_shown_time_live() {
    use octa::data::chart::{ChartConfig, ChartKind, ChartLimits, build_chart};
    use octa::db::pushdown as p;
    use octa::db::pushdown::chart::{ChartKey, ChartRequest, ServerChart, column_reads};
    let _cap = row_cap_lock();
    let Some((conn, secret)) = conn_from_env("OCTA_TEST_POSTGRES_URL", DbEngine::Postgres) else {
        eprintln!("skipped: OCTA_TEST_POSTGRES_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS public.octa_chart_tz").ok();
    c.execute("CREATE TABLE public.octa_chart_tz (ts TIMESTAMPTZ, d DATE)")
        .expect("create");
    c.execute(
        "INSERT INTO public.octa_chart_tz VALUES \
         ('2024-01-07 13:45:12+00', '2024-02-29'), \
         ('2024-07-01 08:00:00+00', '2024-07-01'), \
         ('2024-12-31 23:30:00+00', '2024-12-31')",
    )
    .expect("insert");
    c.execute("SET TIME ZONE 'Europe/Berlin'").expect("zone");
    let t = c
        .query("SELECT ts, d FROM public.octa_chart_tz")
        .expect("read");
    let src = p::ServerSource {
        conn: conn.clone(),
        catalog: None,
        schema: "public".into(),
        table: "octa_chart_tz".into(),
        filter: None,
        derived: Vec::new(),
    };
    let limits = ChartLimits {
        max_points: 1_000,
        max_categories: 200,
    };
    let all: Vec<usize> = (0..t.row_count()).collect();
    let stop = std::sync::atomic::AtomicBool::new(false);
    for x in [0, 1] {
        let cfg = ChartConfig {
            kind: ChartKind::Histogram,
            x_col: Some(x),
            ..ChartConfig::default()
        };
        let req = ChartRequest {
            key: ChartKey::of(&cfg, limits),
            columns: t.columns.clone(),
            reads: column_reads(&t),
            tie: Vec::new(),
        };
        let ServerChart::Drawn { chart, .. } =
            p::chart::run(c.as_mut(), &src, &req, &stop).unwrap()
        else {
            panic!("expected a chart");
        };
        assert_eq!(
            chart.unwrap(),
            build_chart(&t, &all, &cfg, limits).unwrap(),
            "histogram x {x}"
        );
    }
    c.execute("DROP TABLE public.octa_chart_tz").ok();
}

#[test]
fn mysql_chart_pushdown_parity_live() {
    let Some((conn, pass)) = conn_from_env("OCTA_TEST_MYSQL_URL", DbEngine::MySql) else {
        eprintln!("skipped: OCTA_TEST_MYSQL_URL not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    c.execute("CREATE DATABASE IF NOT EXISTS octa_chart_db")
        .expect("create db");
    drop(c);
    chart_pushdown_parity(DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_chart_db");
    let mut c = connect(&conn, Some(&pass), None).expect("reconnect");
    c.execute("DROP DATABASE octa_chart_db").expect("drop db");
}

/// Export a table of more than two pages, and an empty one, through a real
/// driver: every row reaches the file once, in Parquet and CSV alike, and the
/// empty table still gets its columns.
fn exercise_export(engine: DbEngine, env_var: &str, schema: &str, seed: &[&str]) {
    use octa::db::export::{ExportFormat, ExportRequest, TableOutcome, export_tables};

    let Some((conn, pass)) = conn_from_env(env_var, engine) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&pass), None).expect("connect");
    for sql in seed {
        c.execute(sql).unwrap_or_else(|e| panic!("{sql}: {e:#}"));
    }

    let dir = tempfile::tempdir().unwrap();
    for format in [ExportFormat::Parquet, ExportFormat::Csv] {
        let request = ExportRequest {
            catalog: None,
            schema: schema.into(),
            tables: vec!["octa_export_items".into(), "octa_export_empty".into()],
            dir: dir.path().to_path_buf(),
            format,
            overwrite: true,
            options: Default::default(),
        };
        let out = export_tables(
            c.as_mut(),
            &request,
            &|_| {},
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("export");
        assert!(
            matches!(&out[0], TableOutcome::Written { rows: 120_003, .. }),
            "{format:?}: {out:?}"
        );
        assert!(
            matches!(&out[1], TableOutcome::Written { rows: 0, .. }),
            "{format:?}: {out:?}"
        );

        let ext = format.extension();
        let items = octa::formats::read_table_auto(
            &dir.path().join(format!("octa_export_items.{ext}")),
            None,
            u64::MAX,
        )
        .expect("read items back");
        assert_eq!(items.row_count(), 120_003, "{format:?}");
        // Every id exactly once: pages neither overlap nor skip.
        let mut ids: Vec<i64> = (0..items.row_count())
            .map(|r| match items.get(r, 0) {
                Some(CellValue::Int(n)) => *n,
                other => panic!("{format:?}: id {other:?}"),
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 120_003, "{format:?}");
        assert_eq!((ids[0], ids[ids.len() - 1]), (1, 120_003), "{format:?}");

        let empty = octa::formats::read_table_auto(
            &dir.path().join(format!("octa_export_empty.{ext}")),
            None,
            u64::MAX,
        )
        .expect("read empty back");
        assert_eq!(empty.row_count(), 0, "{format:?}");
        let names: Vec<&str> = empty.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "label"], "{format:?}");
    }
}

#[test]
fn postgres_export_tables_live() {
    exercise_export(
        DbEngine::Postgres,
        "OCTA_TEST_POSTGRES_URL",
        "public",
        &[
            "DROP TABLE IF EXISTS public.octa_export_items",
            "DROP TABLE IF EXISTS public.octa_export_empty",
            "CREATE TABLE public.octa_export_items (id BIGINT PRIMARY KEY, label TEXT)",
            "INSERT INTO public.octa_export_items SELECT g, 'n' || g FROM generate_series(1, 120003) g",
            "CREATE TABLE public.octa_export_empty (id BIGINT, label TEXT)",
        ],
    );
}

#[test]
fn mysql_export_tables_live() {
    exercise_export(
        DbEngine::MySql,
        "OCTA_TEST_MYSQL_URL",
        "octa_export_db",
        &[
            "CREATE DATABASE IF NOT EXISTS octa_export_db",
            "DROP TABLE IF EXISTS octa_export_db.octa_export_items",
            "DROP TABLE IF EXISTS octa_export_db.octa_export_empty",
            "CREATE TABLE octa_export_db.octa_export_items (id BIGINT PRIMARY KEY, label VARCHAR(20))",
            "SET SESSION cte_max_recursion_depth = 200000",
            "INSERT INTO octa_export_db.octa_export_items \
             WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 120003) \
             SELECT n, CONCAT('n', n) FROM s",
            "CREATE TABLE octa_export_db.octa_export_empty (id BIGINT, label VARCHAR(20))",
        ],
    );
}

/// Text that every quoting rule has to get right: backslashes (escapes on
/// Snowflake, ClickHouse, Databricks, BigQuery, MySQL and Redshift), an
/// apostrophe (`''` is two joined literals on Databricks), a newline (not
/// allowed raw in a BigQuery literal), a backslash at the end of a line (a
/// line continuation in SQL Server), text outside Latin-1 (SQL Server needs
/// `N'..'`), and quote pairs.
const TRICKY_TEXT: &[&str] = &[
    "C:\\temp\\new",
    "it's",
    "line one\nline two",
    "ends in a backslash\\\nnext line",
    "中文 Grüße 😀",
    "\\'",
    "''",
    "x\\\\y",
];

/// Write `TRICKY_TEXT` through `DbConnector::write_table` (the INSERT path
/// every engine without its own loader uses) into an existing `(id, t)`
/// table, read it back with `select` (`id, t` ordered by id) and require
/// every value unchanged.
fn assert_text_survives_a_write(
    c: &mut Box<dyn octa::db::DbConnector>,
    catalog: Option<&str>,
    schema: &str,
    table: &str,
    select: &str,
) {
    let mut data = DataTable::empty();
    data.columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "t".into(),
            data_type: "Utf8".into(),
        },
    ];
    data.rows = TRICKY_TEXT
        .iter()
        .enumerate()
        .map(|(i, s)| vec![CellValue::Int(i as i64), CellValue::String(s.to_string())])
        .collect();
    c.write_table(catalog, schema, table, DbWriteMode::Append, &data)
        .expect("write");
    let back = c.query(select).expect("read back");
    let got: Vec<String> = back.rows.iter().map(|r| r[1].to_string()).collect();
    let want: Vec<String> = TRICKY_TEXT.iter().map(|s| s.to_string()).collect();
    assert_eq!(got, want);
}

/// Postgres reads a backslash as an escape while `standard_conforming_strings`
/// is off. It has been on by default since 9.1; this is a server where it is
/// not, set on a role of its own so no other test's session sees it.
#[test]
fn postgres_text_survives_a_write_live() {
    let env_var = "OCTA_TEST_POSTGRES_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Postgres) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut admin = connect(&conn, Some(&secret), None).expect("connect");
    admin
        .execute(
            "DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'octa_scs') \
             THEN CREATE ROLE octa_scs LOGIN PASSWORD 'octa_scs_pw'; END IF; END $$",
        )
        .expect("create role");
    admin
        .execute("ALTER ROLE octa_scs SET standard_conforming_strings = off")
        .expect("role setting");
    pg_schema_grant(&mut admin, "octa_scs");
    let mut role = conn.clone();
    role.username = "octa_scs".to_string();
    let mut c = connect(&role, Some("octa_scs_pw"), None).expect("connect as octa_scs");
    c.execute("DROP TABLE IF EXISTS octa_text_probe").ok();
    c.execute("CREATE TABLE octa_text_probe (id bigint, t text)")
        .expect("create");
    assert_text_survives_a_write(
        &mut c,
        None,
        "public",
        "octa_text_probe",
        "SELECT id, t FROM octa_text_probe ORDER BY id",
    );
    c.execute("DROP TABLE octa_text_probe").ok();
}

#[test]
fn mysql_text_survives_a_write_live() {
    let env_var = "OCTA_TEST_MYSQL_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::MySql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let schema = conn.database.clone();
    c.execute("DROP TABLE IF EXISTS octa_text_probe").ok();
    c.execute("CREATE TABLE octa_text_probe (id bigint, t text) CHARACTER SET utf8mb4")
        .expect("create");
    assert_text_survives_a_write(
        &mut c,
        None,
        &schema,
        "octa_text_probe",
        "SELECT id, t FROM octa_text_probe ORDER BY id",
    );
    c.execute("DROP TABLE octa_text_probe").ok();
}

#[test]
fn mssql_text_survives_a_write_live() {
    let env_var = "OCTA_TEST_MSSQL_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Mssql) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS dbo.octa_text_probe").ok();
    c.execute("CREATE TABLE dbo.octa_text_probe (id bigint, t nvarchar(200))")
        .expect("create");
    assert_text_survives_a_write(
        &mut c,
        None,
        "dbo",
        "octa_text_probe",
        "SELECT id, t FROM dbo.octa_text_probe ORDER BY id",
    );
    c.execute("DROP TABLE dbo.octa_text_probe").ok();
}

#[test]
fn clickhouse_text_survives_a_write_live() {
    let env_var = "OCTA_TEST_CLICKHOUSE_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::ClickHouse) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("DROP TABLE IF EXISTS default.octa_text_probe")
        .ok();
    c.execute("CREATE TABLE default.octa_text_probe (id Int64, t String) ENGINE = Memory")
        .expect("create");
    assert_text_survives_a_write(
        &mut c,
        None,
        "default",
        "octa_text_probe",
        "SELECT id, t FROM default.octa_text_probe ORDER BY id",
    );
    c.execute("DROP TABLE default.octa_text_probe").ok();
}

#[test]
fn trino_text_survives_a_write_live() {
    let env_var = "OCTA_TEST_TRINO_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Trino) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("CREATE SCHEMA IF NOT EXISTS memory.octa").ok();
    c.execute("DROP TABLE IF EXISTS memory.octa.octa_text_probe")
        .ok();
    c.execute("CREATE TABLE memory.octa.octa_text_probe (id bigint, t varchar)")
        .expect("create");
    assert_text_survives_a_write(
        &mut c,
        Some("memory"),
        "octa",
        "octa_text_probe",
        "SELECT id, t FROM memory.octa.octa_text_probe ORDER BY id",
    );
    c.execute("DROP TABLE memory.octa.octa_text_probe").ok();
}

#[test]
fn oracle_text_survives_a_write_live() {
    let env_var = "OCTA_TEST_ORACLE_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Oracle) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let schema = conn.username.to_uppercase();
    // A failed DROP leaves this driver's connection "not ready", so drop the
    // way Oracle scripts do: ignore ORA-00942 inside PL/SQL.
    c.execute(
        "BEGIN EXECUTE IMMEDIATE 'DROP TABLE octa_text_probe'; \
         EXCEPTION WHEN OTHERS THEN IF SQLCODE != -942 THEN RAISE; END IF; END;",
    )
    .expect("drop if exists");
    // Unquoted DDL, so the server stores `ID` and `T` while the data names
    // its columns `id` and `t`: the append has to find the real names.
    c.execute("CREATE TABLE octa_text_probe (id NUMBER(19), t VARCHAR2(400))")
        .expect("create");
    assert_text_survives_a_write(
        &mut c,
        None,
        &schema,
        // Lower case on purpose: the table is `OCTA_TEXT_PROBE` too.
        "octa_text_probe",
        "SELECT id, t FROM octa_text_probe ORDER BY id",
    );
    c.execute("DROP TABLE octa_text_probe").ok();
}

/// Save to database on Oracle: a statement over one packet used to make the server
/// hang up, at about 180 rows (the driver hides the reason behind ORA-00000).
#[test]
fn oracle_writes_more_rows_than_fit_one_statement_live() {
    let env_var = "OCTA_TEST_ORACLE_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Oracle) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let schema = conn.username.to_uppercase();
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute(
        "BEGIN EXECUTE IMMEDIATE 'DROP TABLE octa_many_probe'; \
         EXCEPTION WHEN OTHERS THEN IF SQLCODE != -942 THEN RAISE; END IF; END;",
    )
    .expect("drop if exists");
    c.execute("CREATE TABLE octa_many_probe (id NUMBER(19), t VARCHAR2(400), d DATE)")
        .expect("create");
    const ROWS: i64 = 2_500;
    let mut data = DataTable::empty();
    data.columns = [("id", "Int64"), ("t", "Utf8"), ("d", "Date32")]
        .map(|(name, data_type)| ColumnInfo {
            name: name.into(),
            data_type: data_type.into(),
        })
        .to_vec();
    data.rows = (1..=ROWS)
        .map(|i| {
            vec![
                CellValue::Int(i),
                // Long enough that a statement fills up well before its row limit.
                CellValue::String(format!("row {i} {}", "x".repeat(120))),
                CellValue::Date("2026-01-02".into()),
            ]
        })
        .collect();
    let report = c
        .write_table(None, &schema, "OCTA_MANY_PROBE", DbWriteMode::Append, &data)
        .expect("write");
    assert_eq!(report.rows_written, ROWS as usize);
    let back = c
        .query("SELECT COUNT(*), SUM(id), COUNT(DISTINCT t) FROM octa_many_probe")
        .expect("read back");
    let cell = |i: usize| back.get(0, i).unwrap().to_string();
    assert_eq!(cell(0), ROWS.to_string(), "every row, once");
    assert_eq!(cell(1), (ROWS * (ROWS + 1) / 2).to_string());
    assert_eq!(cell(2), ROWS.to_string());
    c.execute("DROP TABLE octa_many_probe").ok();
}

/// A long statement of any kind: a wide table's analyses send one.
#[test]
fn oracle_takes_a_statement_longer_than_the_default_packet_live() {
    let env_var = "OCTA_TEST_ORACLE_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Oracle) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    let long = format!("SELECT 1 AS n FROM DUAL /* {} */", "x".repeat(40_000));
    let back = c.query(&long).expect("a 40 KB statement");
    assert_eq!(back.row_count(), 1);
    let again = c
        .query("SELECT 2 AS n FROM DUAL")
        .expect("and the next one");
    assert_eq!(again.row_count(), 1);
}

/// Trino types a literal strictly: plain text into a DATE or TIMESTAMP column was a
/// TYPE_MISMATCH, and a very large or small float a literal too long to parse.
#[test]
fn trino_writes_dates_times_and_extreme_floats_live() {
    let env_var = "OCTA_TEST_TRINO_URL";
    let Some((conn, secret)) = conn_from_env(env_var, DbEngine::Trino) else {
        eprintln!("skipped: {env_var} not set");
        return;
    };
    let mut c = connect(&conn, Some(&secret), None).expect("connect");
    c.execute("CREATE SCHEMA IF NOT EXISTS memory.octa").ok();
    c.execute("DROP TABLE IF EXISTS memory.octa.octa_types_probe")
        .ok();
    let mut data = DataTable::empty();
    data.columns = [
        ("id", "Int64"),
        ("d", "Date32"),
        ("ts", "Timestamp(Microsecond, None)"),
        ("f", "Float64"),
        ("ok", "Boolean"),
        ("t", "Utf8"),
    ]
    .map(|(name, data_type)| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    })
    .to_vec();
    let row = |id: i64, f: f64| {
        vec![
            CellValue::Int(id),
            CellValue::Date("2026-01-02".into()),
            CellValue::DateTime("2026-01-02 10:00:00.5".into()),
            CellValue::Float(f),
            CellValue::Bool(true),
            CellValue::String("x".into()),
        ]
    };
    data.rows = vec![row(1, 1.5), row(2, 1e50), row(3, 1e-50), row(4, -2.5e300)];
    // Create, and again into the table that now exists.
    for mode in [DbWriteMode::Create, DbWriteMode::Append] {
        c.write_table(Some("memory"), "octa", "octa_types_probe", mode, &data)
            .unwrap_or_else(|e| panic!("{mode:?}: {e:#}"));
    }
    let back = c
        .query(
            "SELECT COUNT(*), COUNT(d), COUNT(ts), COUNT(f), \
             MAX(f) = 1e50, MIN(f) = -2.5e300, CAST(MIN(d) AS VARCHAR) \
             FROM memory.octa.octa_types_probe",
        )
        .expect("read back");
    let cell = |i: usize| back.get(0, i).unwrap().to_string();
    assert_eq!(cell(0), "8", "{back:?}");
    assert_eq!(cell(1), "8");
    assert_eq!(cell(2), "8");
    assert_eq!(cell(3), "8");
    assert_eq!(cell(4), "true", "{back:?}");
    assert_eq!(cell(5), "true", "{back:?}");
    assert_eq!(cell(6), "2026-01-02");
    c.execute("DROP TABLE memory.octa.octa_types_probe").ok();
}

/// 1e50 written out is 51 digits, past the 38 several engines take as a literal.
#[test]
fn an_extreme_float_survives_a_write_on_every_engine_live() {
    for (var, engine, create, schema, table) in [
        (
            "OCTA_TEST_POSTGRES_URL",
            DbEngine::Postgres,
            "CREATE TABLE public.octa_float_probe (f DOUBLE PRECISION)",
            "public",
            "public.octa_float_probe",
        ),
        (
            "OCTA_TEST_MYSQL_URL",
            DbEngine::MySql,
            "CREATE TABLE octa_float_probe (f DOUBLE)",
            "",
            "octa_float_probe",
        ),
        (
            "OCTA_TEST_MSSQL_URL",
            DbEngine::Mssql,
            "CREATE TABLE dbo.octa_float_probe (f FLOAT)",
            "dbo",
            "dbo.octa_float_probe",
        ),
        (
            "OCTA_TEST_CLICKHOUSE_URL",
            DbEngine::ClickHouse,
            "CREATE TABLE default.octa_float_probe (f Float64) ENGINE = Memory",
            "default",
            "default.octa_float_probe",
        ),
    ] {
        let Some((conn, secret)) = conn_from_env(var, engine) else {
            continue;
        };
        let schema = if schema.is_empty() {
            conn.database.clone()
        } else {
            schema.to_string()
        };
        let mut c = connect(&conn, Some(&secret), None).expect("connect");
        c.execute(&format!("DROP TABLE IF EXISTS {table}")).ok();
        c.execute(create).expect("create");
        let mut data = DataTable::empty();
        data.columns = vec![ColumnInfo {
            name: "f".into(),
            data_type: "Float64".into(),
        }];
        data.rows = [1e50, 1e-50, 1.5]
            .map(|f| vec![CellValue::Float(f)])
            .to_vec();
        c.write_table(
            None,
            &schema,
            "octa_float_probe",
            DbWriteMode::Append,
            &data,
        )
        .unwrap_or_else(|e| panic!("{engine:?}: {e:#}"));
        let back = c
            .query(&format!("SELECT MAX(f), MIN(f), COUNT(*) FROM {table}"))
            .expect("read back");
        let number = |i: usize| back.get(0, i).unwrap().to_string().parse::<f64>().unwrap();
        // Close, not equal: ClickHouse's own parser lands one step off 1e-50.
        let close = |got: f64, want: f64| ((got - want) / want).abs() < 1e-12;
        assert!(close(number(0), 1e50), "{engine:?}: {back:?}");
        assert!(close(number(1), 1e-50), "{engine:?}: {back:?}");
        assert_eq!(number(2), 3.0, "{engine:?}: {back:?}");
        c.execute(&format!("DROP TABLE {table}")).ok();
    }
}

/// A server's decimals keep every digit: read, a one-cell save (which writes
/// the whole row), and a copy into a new table. Before, every engine read DECIMAL as a float, so a long
/// amount came back rounded and a save wrote the rounded value back.
#[test]
fn decimals_keep_every_digit_on_a_server_live() {
    const LONG: &str = "123456789012345678901234567890123456.78";
    let engines = [
        (DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public", ""),
        (DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_wb_db", ""),
        (DbEngine::Mssql, "OCTA_TEST_MSSQL_URL", "dbo", ""),
        (
            DbEngine::ClickHouse,
            "OCTA_TEST_CLICKHOUSE_URL",
            "default",
            " ENGINE = MergeTree ORDER BY id",
        ),
    ];
    for (engine, env_var, schema, engine_clause) in engines {
        let Some((conn, secret)) = conn_from_env(env_var, engine) else {
            eprintln!("skipped: {env_var} not set");
            continue;
        };
        let label = engine.label();
        let mut c = connect(&conn, Some(&secret), None).expect("connect");
        if engine == DbEngine::MySql {
            c.execute("CREATE DATABASE IF NOT EXISTS octa_wb_db").ok();
        }
        let (int, dec) = match engine {
            DbEngine::ClickHouse => ("Int64", "Decimal"),
            _ => ("int", "decimal"),
        };
        let probe = format!("{schema}.octa_dec_probe");
        let copy = format!("{schema}.octa_dec_copy");
        c.execute(&format!("DROP TABLE IF EXISTS {probe}")).ok();
        c.execute(&format!("DROP TABLE IF EXISTS {copy}")).ok();
        let key = if engine == DbEngine::ClickHouse {
            ""
        } else {
            " PRIMARY KEY"
        };
        c.execute(&format!(
            "CREATE TABLE {probe} (id {int}{key}, amount {dec}(38, 2), rate {dec}(10, 4)){engine_clause}"
        ))
        .unwrap_or_else(|e| panic!("{label} create: {e:#}"));
        c.execute(&format!(
            "INSERT INTO {probe} VALUES (1, {LONG}, 1.5), (2, 99.5, -0.0001)"
        ))
        .unwrap_or_else(|e| panic!("{label} insert: {e:#}"));

        let select = |c: &mut Box<dyn octa::db::DbConnector>, table: &str| {
            c.query(&format!("SELECT id, amount, rate FROM {table} ORDER BY id"))
                .unwrap_or_else(|e| panic!("{label} select {table}: {e:#}"))
        };
        let texts = |t: &DataTable| -> Vec<String> {
            t.rows
                .iter()
                .flat_map(|r| [r[1].to_string(), r[2].to_string()])
                .collect()
        };
        let got = select(&mut c, &probe);
        assert_eq!(
            texts(&got),
            [LONG, "1.5", "99.5", "-0.0001"],
            "{label} read"
        );
        assert_eq!(got.columns[1].data_type, "Decimal128(38, 2)", "{label}");
        assert_eq!(got.columns[2].data_type, "Decimal128(5, 4)", "{label}");

        // A one-cell save writes the whole row: the long amount beside it
        // must go back exactly. ClickHouse tabs are read-only.
        if engine != DbEngine::ClickHouse {
            save_cells(
                &mut c,
                engine,
                schema,
                "octa_dec_probe",
                &[(1, "rate", CellValue::String("2.25".into()))],
            )
            .unwrap_or_else(|e| panic!("{label} save: {e:#}"));
            assert_eq!(
                texts(&select(&mut c, &probe)),
                [LONG, "2.25", "99.5", "-0.0001"],
                "{label} after a save"
            );
        }

        // Save to database: a new table typed DECIMAL, every digit written.
        let mut data = select(&mut c, &probe);
        if engine == DbEngine::ClickHouse {
            c.execute(&format!(
                "CREATE TABLE {copy} (id Int64, amount Decimal(38, 2), rate Decimal(10, 4)){engine_clause}"
            ))
            .unwrap_or_else(|e| panic!("{label} create copy: {e:#}"));
        }
        let mode = if engine == DbEngine::ClickHouse {
            DbWriteMode::Append
        } else {
            DbWriteMode::Create
        };
        data.db_meta = None;
        c.write_table(None, schema, "octa_dec_copy", mode, &data)
            .unwrap_or_else(|e| panic!("{label} write: {e:#}"));
        assert_eq!(texts(&select(&mut c, &copy)), texts(&data), "{label} copy");
        c.execute(&format!("DROP TABLE {copy}")).ok();
        c.execute(&format!("DROP TABLE {probe}")).ok();
    }
}

/// Sums of a server DECIMAL column are exact in every analysis a database tab
/// sends to the server. Before, each value was cast to a float first, so 0.10
/// + 0.20 + 0.30 came back as 0.6000000000000001.
#[test]
fn decimal_sums_are_exact_on_a_server_live() {
    use octa::data::calculated::{CalcKind, CalcSpec};
    use octa::data::cohort::{Period, Show};
    use octa::data::pivot::PivotAgg;
    use octa::data::summary::SummaryStat;
    use octa::data::timeseries::{Interval, ResampleSpec, RollingSpec, TimeAgg};
    use octa::db::pushdown as p;

    let engines = [
        (DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public", ""),
        (DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_wb_db", ""),
        (DbEngine::Mssql, "OCTA_TEST_MSSQL_URL", "dbo", ""),
        (
            DbEngine::ClickHouse,
            "OCTA_TEST_CLICKHOUSE_URL",
            "default",
            " ENGINE = MergeTree ORDER BY id",
        ),
    ];
    for (engine, env_var, schema, engine_clause) in engines {
        let Some((conn, secret)) = conn_from_env(env_var, engine) else {
            eprintln!("skipped: {env_var} not set");
            continue;
        };
        let label = engine.label();
        let mut c = connect(&conn, Some(&secret), None).expect("connect");
        if engine == DbEngine::MySql {
            c.execute("CREATE DATABASE IF NOT EXISTS octa_wb_db").ok();
        }
        let (int, text, time, dec) = match engine {
            DbEngine::ClickHouse => ("Int64", "String", "DateTime", "Decimal"),
            DbEngine::Mssql => ("int", "varchar(10)", "datetime2", "decimal"),
            DbEngine::MySql => ("int", "varchar(10)", "datetime", "decimal"),
            _ => ("int", "varchar(10)", "timestamp", "decimal"),
        };
        let table = format!("{schema}.octa_dec_sums");
        c.execute(&format!("DROP TABLE IF EXISTS {table}")).ok();
        c.execute(&format!(
            "CREATE TABLE {table} (id {int}, g {text}, k {text}, ts {time}, amount {dec}(10, 2)){engine_clause}"
        ))
        .unwrap_or_else(|e| panic!("{label} create: {e:#}"));
        c.execute(&format!(
            "INSERT INTO {table} VALUES \
             (1, 'a', 'x', '2024-01-01 10:00:00', 0.10), \
             (2, 'a', 'x', '2024-01-02 10:00:00', 0.20), \
             (3, 'a', 'x', '2024-01-03 10:00:00', 0.30)"
        ))
        .unwrap_or_else(|e| panic!("{label} insert: {e:#}"));
        let loaded = c
            .query(&format!(
                "SELECT id, g, k, ts, amount FROM {table} ORDER BY id"
            ))
            .unwrap_or_else(|e| panic!("{label} load: {e:#}"));
        assert!(
            loaded.columns[4].data_type.starts_with("Decimal128"),
            "{label}: {:?}",
            loaded.columns
        );
        let src = p::ServerSource {
            conn: conn.clone(),
            catalog: None,
            schema: schema.into(),
            table: "octa_dec_sums".into(),
            filter: None,
            derived: Vec::new(),
        };
        let stop = std::sync::atomic::AtomicBool::new(false);
        let six = |what: &str, v: Option<&CellValue>| {
            assert_eq!(
                v.map(|v| v.to_string()).as_deref(),
                Some("0.6"),
                "{label} {what}"
            );
        };

        let stats = [SummaryStat::ColumnName, SummaryStat::Sum];
        let (s, _) = p::summary::run(c.as_mut(), &src, &loaded, 3, &stats, &stop)
            .unwrap_or_else(|e| panic!("{label} summary: {e:#}"));
        let sum = s.columns.iter().position(|c| c.name == "sum").unwrap();
        six("summary", s.get(4, sum));

        let spec = p::pivot::PivotSpec {
            columns: vec![],
            on: "k".into(),
            agg: PivotAgg::Sum,
            value: "amount".into(),
            value_type: loaded.columns[4].data_type.clone(),
            group: vec!["g".into()],
        };
        let (t, _) = p::pivot::run(c.as_mut(), &src, &spec, 10, 100, &stop)
            .unwrap_or_else(|e| panic!("{label} pivot: {e:#}"));
        six("pivot", t.get(0, 1));

        let spec = ResampleSpec {
            time_col: "ts".into(),
            value_cols: vec!["amount".into()],
            interval: Interval::Month,
            agg: TimeAgg::Sum,
            group_by: vec![],
        };
        let (t, _) = p::timeseries::resample(c.as_mut(), &src, &loaded.columns, &spec, 100, &stop)
            .unwrap_or_else(|e| panic!("{label} resample: {e:#}"));
        six("resample", t.get(0, 1));

        let spec = RollingSpec {
            order_col: "ts".into(),
            value_col: "amount".into(),
            window: 3,
            agg: TimeAgg::Sum,
            partition_by: vec![],
        };
        let (t, _) = p::timeseries::rolling(
            c.as_mut(),
            &src,
            &loaded.columns,
            &spec,
            &["id".into()],
            100,
            &stop,
        )
        .unwrap_or_else(|e| panic!("{label} rolling: {e:#}"));
        six("rolling", t.get(2, t.col_count() - 1));

        let spec = CalcSpec {
            kind: CalcKind::RunningTotal,
            value: Some(4),
            order: Some(0),
            descending: false,
            groups: vec![],
            extras: Default::default(),
        };
        let calc = p::derived::ServerColumn::Calc(p::calc::ServerCalc::of(
            &spec,
            &loaded.columns,
            "octa_x",
        ));
        let t = c
            .query(&format!(
                "{} ORDER BY id",
                p::derived::select_with(engine, &src.table_sql(), &[calc])
            ))
            .unwrap_or_else(|e| panic!("{label} running total: {e:#}"));
        six("running total", t.get(2, t.col_count() - 1));

        let spec = p::cohort::ServerCohort {
            who: "g",
            when: "ts",
            sum: Some("amount"),
            sum_type: &loaded.columns[4].data_type,
            period: Period::Month,
            show: Show::Sum,
        };
        let cells = p::cohort::run(c.as_mut(), &src, &spec, &stop)
            .unwrap_or_else(|e| panic!("{label} cohort: {e:#}"));
        let wide = octa::data::cohort::wide(&cells);
        let first = wide
            .columns
            .iter()
            .position(|c| c.name.ends_with("_0"))
            .unwrap();
        six("cohort", wide.get(0, first));

        c.execute(&format!("DROP TABLE {table}")).ok();
    }
}

/// A server attached to the SQL panel's DuckDB as a library, through the
/// extensions a new DuckDB brings a new build of. Read, joined with a local
/// table, and never written, whatever a statement looks like.
#[test]
fn an_attached_server_reads_and_is_never_written_live() {
    use octa::sql::SqlWorkspace;
    use octa::sql::library::{Library, LibraryEnv, LibrarySource, LibraryState};

    for (engine, var, schema) in [
        (DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL", "public"),
        (DbEngine::MySql, "OCTA_TEST_MYSQL_URL", "octa_attach_db"),
    ] {
        let Some((conn, pass)) = conn_from_env(var, engine) else {
            eprintln!("skipped: {var} not set");
            continue;
        };
        let mut server = connect(&conn, Some(&pass), None).expect("connect");
        if engine == DbEngine::MySql {
            server
                .execute("CREATE DATABASE IF NOT EXISTS octa_attach_db")
                .expect("create db");
        }
        let table = format!("{schema}.octa_attached");
        server
            .execute(&format!("DROP TABLE IF EXISTS {table}"))
            .expect("pre-clean");
        server
            .execute(&format!(
                "CREATE TABLE {table} (id BIGINT PRIMARY KEY, name VARCHAR(50), n DECIMAL(10,2))"
            ))
            .expect("create");
        server
            .execute(&format!(
                "INSERT INTO {table} VALUES (1, 'ada', 1.50), (2, 'o''hara', NULL), (3, '列', -2.25)"
            ))
            .expect("seed");

        let mut ws = SqlWorkspace::new().unwrap();
        ws.set_active_table(&sample_table()).unwrap();
        let lib = Library::new(
            "srv",
            LibrarySource::Db {
                connection: conn.id.clone(),
                catalog: None,
                schema: Some(schema.to_string()),
                table: None,
            },
        );
        let env = LibraryEnv {
            libraries: vec![lib],
            db: vec![conn.clone()],
            cloud: Vec::new(),
            db_secrets: [(conn.id.clone(), (Some(pass.clone()), None))].into(),
            cloud_creds: Default::default(),
            cloud_hmac: Default::default(),
            row_cap: usize::MAX,
            reuse_minutes: 0,
            list_cap: usize::MAX,
            parquet: Default::default(),
            gui: false,
            connect: None,
        };
        let notes = ws
            .use_libraries(env, "SELECT * FROM srv.octa_attached")
            .expect("attach")
            .notes;
        assert!(notes.is_empty(), "{engine:?} {notes:?}");
        assert_eq!(
            ws.libraries()["srv"].state,
            LibraryState::Ready,
            "{engine:?}"
        );
        let attached = "srv.octa_attached".to_string();
        let rows = |ws: &mut SqlWorkspace, sql: &str| -> Vec<Vec<String>> {
            let t = ws.execute(sql).expect(sql).table;
            (0..t.row_count())
                .map(|r| {
                    (0..t.col_count())
                        .map(|c| t.get(r, c).map(|v| v.to_string()).unwrap_or_default())
                        .collect()
                })
                .collect()
        };
        assert_eq!(
            rows(
                &mut ws,
                &format!("SELECT id, name, n FROM {attached} WHERE id <> 2 ORDER BY id DESC")
            ),
            [["3", "列", "-2.25"], ["1", "ada", "1.50"]],
            "{engine:?}"
        );
        // One query over the server and a local table.
        assert_eq!(
            rows(
                &mut ws,
                &format!("SELECT count(*), sum(s.n) FROM data d JOIN {attached} s ON s.id = d.id")
            )[0][0],
            rows(
                &mut ws,
                &format!("SELECT count(*) FROM data WHERE id IN (SELECT id FROM {attached})")
            )[0][0],
            "{engine:?}"
        );
        for write in [
            format!("DELETE FROM {attached}"),
            format!("UPDATE {attached} SET name = 'x'"),
            format!("INSERT INTO {attached} VALUES (9, 'x', 0)"),
            format!("DROP TABLE {attached}"),
            // DuckDB 2.0 lets a WITH change data.
            format!("WITH g AS (DELETE FROM {attached} RETURNING id) SELECT * FROM g"),
        ] {
            assert!(ws.execute(&write).is_err(), "{engine:?} {write}");
        }
        drop(ws);
        assert_eq!(
            server
                .query(&format!("SELECT id FROM {table}"))
                .unwrap()
                .row_count(),
            3,
            "{engine:?}"
        );
        server
            .execute(&format!("DROP TABLE {table}"))
            .expect("clean up");
    }
}

/// Libraries over live servers are ATTACHed, never copied: a schema reads
/// as `lib.table`, a whole database as `lib.schema.table`, a single table by
/// the library's own name, and a MySQL connection's database is its schema.
#[test]
fn libraries_attach_postgres_and_mysql_live() {
    use octa::sql::SqlWorkspace;
    use octa::sql::library::{Library, LibraryEnv, LibrarySource};
    let cases = [
        (DbEngine::Postgres, "OCTA_TEST_POSTGRES_URL"),
        (DbEngine::MySql, "OCTA_TEST_MYSQL_URL"),
    ];
    for (engine, var) in cases {
        let Some((conn, pass)) = conn_from_env(var, engine) else {
            eprintln!("skipped: {var} not set");
            continue;
        };
        let mut c = connect(&conn, Some(&pass), None).unwrap();
        let (schema, setup) = match engine {
            DbEngine::Postgres => (
                "octa_lib_s",
                "DROP SCHEMA IF EXISTS octa_lib_s CASCADE; CREATE SCHEMA octa_lib_s; \
                 CREATE TABLE octa_lib_s.orders(id int); INSERT INTO octa_lib_s.orders VALUES (1),(2)",
            ),
            _ => (
                conn.database.as_str(),
                "DROP TABLE IF EXISTS orders; CREATE TABLE orders(id int); INSERT INTO orders VALUES (1),(2)",
            ),
        };
        for stmt in setup.split("; ") {
            c.execute(stmt).unwrap();
        }
        let db =
            |catalog: Option<&str>, schema: Option<&str>, table: Option<&str>| LibrarySource::Db {
                connection: conn.id.clone(),
                catalog: catalog.map(str::to_string),
                schema: schema.map(str::to_string),
                table: table.map(str::to_string),
            };
        let libs = match engine {
            DbEngine::Postgres => vec![
                Library::new("s", db(None, Some(schema), None)),
                Library::new("whole", db(None, None, None)),
                Library::new("just", db(None, Some(schema), Some("orders"))),
            ],
            _ => vec![
                Library::new("s", db(None, None, None)),
                Library::new("just", db(None, None, Some("orders"))),
            ],
        };
        let env = LibraryEnv {
            libraries: libs,
            db: vec![conn.clone()],
            cloud: Vec::new(),
            db_secrets: [(conn.id.clone(), (Some(pass.clone()), None))].into(),
            cloud_creds: Default::default(),
            cloud_hmac: Default::default(),
            row_cap: usize::MAX,
            reuse_minutes: 0,
            list_cap: usize::MAX,
            parquet: Default::default(),
            gui: false,
            connect: None,
        };
        let mut queries = vec!["SELECT count(*) FROM s.orders", "SELECT count(*) FROM just"];
        if engine == DbEngine::Postgres {
            queries.push("SELECT count(*) FROM whole.octa_lib_s.orders");
        }
        for sql in queries {
            let mut ws = SqlWorkspace::new().unwrap();
            let notes = ws.use_libraries(env.clone(), sql).unwrap().notes;
            assert!(notes.is_empty(), "{engine:?} {sql}: {notes:?}");
            let t = ws.execute(sql).unwrap().table;
            assert_eq!(t.rows[0][0].to_string(), "2", "{engine:?} {sql}");
        }
    }
}
