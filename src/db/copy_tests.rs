use super::*;
use crate::db::DbWriteReport;

fn conn(engine: DbEngine, allow_writes: bool) -> DbConnection {
    DbConnection {
        id: format!("db-{engine:?}"),
        name: format!("{engine:?}"),
        engine,
        host: "h".into(),
        port: engine.default_port(),
        database: "d".into(),
        username: "u".into(),
        auth: super::super::DbAuth::Password,
        allow_writes,
        oauth_client_id: None,
        oauth_tenant: None,
        athena_workgroup: None,
        athena_output_location: None,
        datetimeoffset_as_timestamp: false,
        also_show: Vec::new(),
        srv: false,
        auth_database: None,
        ssh: None,
        query_timeout_secs: super::super::DEFAULT_QUERY_TIMEOUT_SECS,
        tls: Default::default(),
        tunnel_port: None,
    }
}

fn end(engine: DbEngine, allow_writes: bool) -> DbCopyEnd {
    DbCopyEnd {
        ssh_secret: None,
        conn: conn(engine, allow_writes),
        catalog: None,
        schema: "public".into(),
        table: "t".into(),
    }
}

#[test]
fn universal_source_name_qualifies_catalog() {
    // Three-part backtick form for a catalog engine source.
    let e = DbEngine::BigQuery;
    let q = |s: &str| e.quote_ident(s);
    assert_eq!(
        format!("{}.{}.{}", q("proj"), q("ds"), q("t")),
        "`proj`.`ds`.`t`"
    );
    // Two-part when no catalog.
    let e = DbEngine::Postgres;
    let q = |s: &str| e.quote_ident(s);
    assert_eq!(format!("{}.{}", q("public"), q("t")), "\"public\".\"t\"");
}

#[test]
fn statements_per_mode() {
    assert_eq!(
        copy_statements(&DbWriteMode::Create, "s", "t"),
        vec![
            "CREATE TABLE t AS SELECT * FROM s LIMIT 0".to_string(),
            "INSERT INTO t SELECT * FROM s".to_string(),
        ]
    );
    assert_eq!(
        copy_statements(&DbWriteMode::Append, "s", "t"),
        vec!["INSERT INTO t BY NAME SELECT * FROM s".to_string()]
    );
    assert_eq!(
        copy_statements(&DbWriteMode::Replace, "s", "t"),
        vec![
            "DROP TABLE IF EXISTS t".to_string(),
            "CREATE TABLE t AS SELECT * FROM s LIMIT 0".to_string(),
            "INSERT INTO t SELECT * FROM s".to_string(),
        ]
    );
}

#[test]
fn qualified_quotes_every_part() {
    assert_eq!(
        qualified("src", "we\"ird", "my table"),
        "\"src\".\"we\"\"ird\".\"my table\""
    );
}

#[test]
fn lane_selection() {
    assert_eq!(
        choose_lane(DbEngine::Postgres, DbEngine::MySql),
        CopyLane::Fast
    );
    assert_eq!(
        choose_lane(DbEngine::Postgres, DbEngine::Redshift),
        CopyLane::Fast
    );
    assert_eq!(
        choose_lane(DbEngine::Postgres, DbEngine::Snowflake),
        CopyLane::Universal
    );
    assert_eq!(
        choose_lane(DbEngine::Snowflake, DbEngine::Databricks),
        CopyLane::Universal
    );
    // MSSQL is no longer rejected: it rides the universal lane.
    assert_eq!(
        choose_lane(DbEngine::Mssql, DbEngine::Postgres),
        CopyLane::Universal
    );
}

/// A fake source yielding `batches` one-row batches (overrides the default
/// paging so no real query runs).
struct FakeSource {
    batches: usize,
}
impl DbConnector for FakeSource {
    fn engine(&self) -> DbEngine {
        DbEngine::Postgres
    }
    fn list_schemas(&mut self, _: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn query(&mut self, _: &str) -> anyhow::Result<crate::data::DataTable> {
        // Only an empty source is asked for its columns. The row stands for
        // one that arrived after the read.
        assert_eq!(self.batches, 0);
        let mut t = crate::data::DataTable::empty();
        t.columns = vec![crate::data::ColumnInfo {
            name: "a".into(),
            data_type: "Int64".into(),
        }];
        t.rows = vec![vec![crate::data::CellValue::Int(1)]];
        Ok(t)
    }
    fn execute(&mut self, _: &str) -> anyhow::Result<u64> {
        Ok(0)
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: DbWriteMode,
        _: &crate::data::DataTable,
    ) -> anyhow::Result<DbWriteReport> {
        unreachable!("source is never written")
    }
    fn fetch_batches(
        &mut self,
        _sql: &str,
        _n: usize,
        sink: &mut dyn FnMut(crate::data::DataTable) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        for _ in 0..self.batches {
            let mut t = crate::data::DataTable::empty();
            t.columns = vec![crate::data::ColumnInfo {
                name: "a".into(),
                data_type: "Int64".into(),
            }];
            t.rows = vec![vec![crate::data::CellValue::Int(1)]];
            sink(t)?;
        }
        Ok(())
    }
}

/// A fake target recording the write mode of each `write_table` call.
struct FakeTarget {
    modes: Vec<DbWriteMode>,
    rows: usize,
}
impl DbConnector for FakeTarget {
    fn engine(&self) -> DbEngine {
        DbEngine::Snowflake
    }
    fn list_schemas(&mut self, _: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec![])
    }
    fn query(&mut self, _: &str) -> anyhow::Result<crate::data::DataTable> {
        unreachable!()
    }
    fn execute(&mut self, _: &str) -> anyhow::Result<u64> {
        Ok(0)
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        mode: DbWriteMode,
        data: &crate::data::DataTable,
    ) -> anyhow::Result<DbWriteReport> {
        assert_eq!(data.columns.len(), 1);
        self.modes.push(mode);
        self.rows += data.row_count();
        Ok(DbWriteReport {
            rows_written: data.row_count(),
            updated: data.row_count(),
            ..Default::default()
        })
    }
}

fn run_universal_with_fakes(batches: usize, mode: DbWriteMode) -> Vec<DbWriteMode> {
    let mut src = FakeSource { batches };
    let mut tgt = FakeTarget {
        modes: Vec::new(),
        rows: 0,
    };
    copy_batches(&mut src, &mut tgt, "SELECT 1", "s", "t", mode, Steer::NONE).unwrap();
    assert_eq!(tgt.rows, batches);
    tgt.modes
}

#[test]
fn an_empty_source_still_makes_the_table() {
    for mode in [DbWriteMode::Create, DbWriteMode::Replace] {
        assert_eq!(run_universal_with_fakes(0, mode.clone()), vec![mode]);
    }
    for mode in [DbWriteMode::Append, DbWriteMode::Update(vec!["a".into()])] {
        assert_eq!(run_universal_with_fakes(0, mode), vec![]);
    }
}

#[test]
fn universal_lane_creates_then_appends() {
    assert_eq!(
        run_universal_with_fakes(3, DbWriteMode::Replace),
        vec![
            DbWriteMode::Replace,
            DbWriteMode::Append,
            DbWriteMode::Append
        ]
    );
    assert_eq!(
        run_universal_with_fakes(1, DbWriteMode::Create),
        vec![DbWriteMode::Create]
    );
}

#[test]
fn copy_batches_keep_update_on_every_batch() {
    let update = DbWriteMode::Update(vec!["a".into()]);
    assert_eq!(
        run_universal_with_fakes(3, update.clone()),
        vec![update.clone(), update.clone(), update.clone()]
    );
    let mut src = FakeSource { batches: 3 };
    let mut tgt = FakeTarget {
        modes: Vec::new(),
        rows: 0,
    };
    let (report, _) = copy_batches(
        &mut src,
        &mut tgt,
        "SELECT 1",
        "s",
        "t",
        update,
        Steer::NONE,
    )
    .unwrap();
    assert_eq!((report.rows_written, report.updated), (3, 3));
}

#[test]
fn readonly_target_is_refused_before_any_network() {
    let err = copy_table(
        &end(DbEngine::MySql, false),
        None,
        &end(DbEngine::Postgres, false),
        None,
        DbWriteMode::Create,
        Steer::NONE,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("Allow writes"), "{err}");
}

#[test]
fn same_table_is_refused() {
    let mut src = end(DbEngine::Postgres, true);
    src.conn.id = "same".into();
    let mut tgt = src.clone();
    tgt.conn.allow_writes = true;
    let err = copy_table(&src, None, &tgt, None, DbWriteMode::Append, Steer::NONE)
        .unwrap_err()
        .to_string();
    assert!(err.contains("same table"), "{err}");
}

/// Oracle's driver leaves a cursor open per statement, so a batch goes there
/// in parts, each row once and in order. Other engines take it whole.
#[test]
fn an_oracle_batch_is_written_in_parts() {
    use crate::data::{CellValue, ColumnInfo, DataTable};
    let mut batch = DataTable::empty();
    batch.columns = vec![ColumnInfo {
        name: "t".into(),
        data_type: "Utf8".into(),
    }];
    // 5,000 bytes a row: a statement each, so 100 to a part.
    batch.rows = (0..250)
        .map(|i| vec![CellValue::String(format!("{i:05000}"))])
        .collect();
    let rows = batch.rows.clone();
    let whole = write_parts(DbEngine::Postgres, batch.clone());
    assert_eq!(whole.len(), 1);
    let parts = write_parts(DbEngine::Oracle, batch.clone());
    let sizes: Vec<usize> = parts.iter().map(DataTable::row_count).collect();
    assert_eq!(sizes, [100, 100, 50]);
    let joined: Vec<_> = parts.into_iter().flat_map(|p| p.rows).collect();
    assert!(joined == rows);
    batch.rows.clear();
    assert_eq!(write_parts(DbEngine::Oracle, batch).len(), 1);
}

/// Two saved connections to one database, its address written differently. A
/// Replace of a table with itself dropped it before (fast lane) or while
/// (universal lane) it was read. Refused before anything connects.
#[test]
fn one_table_through_two_connections_is_refused_on_both_lanes() {
    // Postgres copies on the fast lane, SQL Server on the universal one.
    for engine in [DbEngine::Postgres, DbEngine::Mssql] {
        for (one, other) in [("localhost", "127.0.0.1"), ("DB.example", "db.example ")] {
            let (mut src, mut tgt) = (end(engine, false), end(engine, true));
            (src.conn.id, src.conn.host) = ("a".into(), one.into());
            (tgt.conn.id, tgt.conn.host) = ("b".into(), other.into());
            tgt.conn.username = "somebody else".into();
            for mode in [DbWriteMode::Replace, DbWriteMode::Append] {
                let err = copy_table(&src, None, &tgt, None, mode, Steer::NONE).unwrap_err();
                assert!(
                    err.to_string().contains("same table"),
                    "{engine:?}: {err:#}"
                );
            }
        }
    }
}

#[test]
fn tables_of_one_name_in_two_places_can_be_copied() {
    let pair = |engine| {
        let (mut a, mut b) = (end(engine, false), end(engine, true));
        (a.conn.id, b.conn.id) = ("a".into(), "b".into());
        (a, b)
    };
    let (a, mut b) = pair(DbEngine::Postgres);
    assert!(one_database(&a, &b));
    b.conn.port += 1;
    assert!(!one_database(&a, &b));
    let (a, mut b) = pair(DbEngine::Postgres);
    b.conn.database = "staging".into();
    assert!(!one_database(&a, &b));
    // A cloud gateway: two servers may answer at one address.
    let (mut a, mut b) = pair(DbEngine::Postgres);
    (a.conn.host, b.conn.host) = ("prod.invalid".into(), "test.invalid".into());
    assert!(!one_database(&a, &b));
    // `localhost` behind two jump hosts is two computers.
    let (mut a, b) = pair(DbEngine::Postgres);
    a.conn.ssh = Some(crate::ssh::SshTarget {
        host: "jump".into(),
        port: 22,
        username: "u".into(),
        auth: Default::default(),
        accept_new_host_key: false,
    });
    assert!(!one_database(&a, &b));
    // Without a host the sign-in says which account it is.
    let (mut a, mut b) = pair(DbEngine::DynamoDb);
    (a.conn.host, b.conn.host) = (String::new(), String::new());
    b.conn.username = "other".into();
    assert!(!one_database(&a, &b));
    // MySQL names the database in the schema.
    let (a, mut b) = pair(DbEngine::MySql);
    b.conn.database = String::new();
    assert!(one_database(&a, &b));
    // Two catalogs of one connection are two databases.
    let (mut a, mut b) = (
        end(DbEngine::Snowflake, true),
        end(DbEngine::Snowflake, true),
    );
    (a.catalog, b.catalog) = (Some("PROD".into()), Some("TEST".into()));
    assert!(!one_database(&a, &b));
}

/// The universal lane stops between two batches: what was written stays and
/// is counted.
#[test]
fn a_stopped_universal_copy_keeps_the_written_batches() {
    let mut src = FakeSource { batches: 5 };
    let mut tgt = FakeTarget {
        modes: Vec::new(),
        rows: 0,
    };
    let stop = AtomicBool::new(false);
    let steer = Steer {
        progress: &|rows| stop.store(rows == 2, Ordering::Relaxed),
        stop: &stop,
    };
    let mode = DbWriteMode::Create;
    let (report, stopped) =
        copy_batches(&mut src, &mut tgt, "SELECT 1", "s", "t", mode, steer).unwrap();
    assert_eq!((report.rows_written, stopped, tgt.rows), (2, true, 2));
}

/// The fast lane is interrupted inside its one long INSERT, which takes its
/// rows back; the table made before it stays, and the report says so.
#[test]
fn a_stopped_fast_copy_leaves_the_table_empty() {
    let duck = duckdb::Connection::open_in_memory().unwrap();
    let statements = [
        "CREATE TABLE t (n BIGINT)".to_string(),
        "INSERT INTO t SELECT a.range FROM range(1000000) a, range(1000000) b".to_string(),
    ];
    let stop = AtomicBool::new(false);
    let report = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            stop.store(true, Ordering::Relaxed);
        });
        run_statements(&duck, &statements, true, &stop, || {}).unwrap()
    });
    assert_eq!((report.stopped, report.created), (true, true));
    assert_eq!(report.rows_copied, 0);
    let left: i64 = duck
        .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);

    // Stopped before it began: nothing was made.
    let report = run_statements(&duck, &statements, true, &stop, || {}).unwrap();
    assert_eq!((report.stopped, report.created), (true, false));
    // A statement that fails by itself is still an error.
    let wrong = ["INSERT INTO missing VALUES (1)".to_string()];
    assert!(run_statements(&duck, &wrong, false, &AtomicBool::new(false), || {}).is_err());
}
