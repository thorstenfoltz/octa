use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::db::{DbConnection, DbEngine};

fn file_db(dir: &std::path::Path, engine: DbEngine, setup: &str) -> Box<dyn DbConnector> {
    let path = dir.join(if engine == DbEngine::Sqlite {
        "s.sqlite"
    } else {
        "s.duckdb"
    });
    match engine {
        DbEngine::Sqlite => rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(setup)
            .unwrap(),
        _ => duckdb::Connection::open(&path)
            .unwrap()
            .execute_batch(setup)
            .unwrap(),
    }
    let conn = DbConnection::file("id".into(), "shop", engine, &path.to_string_lossy(), false);
    crate::db::connect(&conn, None, None).unwrap()
}

/// The document stores answer through their own calls, Cassandra, Cosmos DB
/// and Firestore with names only; every other engine has a statement.
#[test]
fn every_sql_engine_has_a_catalogue_statement() {
    let names_only = [
        DbEngine::Cassandra,
        DbEngine::MongoDb,
        DbEngine::Elasticsearch,
        DbEngine::OpenSearch,
        DbEngine::DynamoDb,
        DbEngine::CosmosDb,
        DbEngine::Firestore,
    ];
    for &engine in DbEngine::ALL {
        let catalog = engine.has_catalogs().then_some("cat");
        let stmts = facts_sql(engine, catalog, "o'dd");
        if names_only.contains(&engine) {
            assert!(stmts.is_empty(), "{engine:?}");
            continue;
        }
        assert!(!stmts.is_empty(), "{engine:?} has no statement");
        let quoted = engine.quote_ident("o'dd");
        for s in &stmts {
            assert!(
                s.contains("o''dd") || s.contains(&quoted),
                "{engine:?} lost or mangled the schema name: {s}"
            );
            assert!(s.to_lowercase().contains("table_name"), "{engine:?}: {s}");
        }
    }
}

fn answer(columns: &[&str], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: columns
            .iter()
            .map(|n| ColumnInfo {
                name: n.to_string(),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

/// Oracle answers in capitals, Postgres' `reltuples` is a float and -1 when
/// never analysed, and an empty figure stays empty.
#[test]
fn an_answer_is_read_by_name_in_any_case() {
    let t = answer(
        &[
            "TABLE_SCHEMA",
            "TABLE_NAME",
            "TABLE_KIND",
            "ROW_COUNT",
            "SIZE_BYTES",
        ],
        vec![
            vec![
                CellValue::String("APP".into()),
                CellValue::String("ORDERS".into()),
                CellValue::String("table".into()),
                CellValue::Float(1234.0),
                CellValue::Int(8192),
            ],
            vec![
                CellValue::String("APP".into()),
                CellValue::String("RECENT".into()),
                CellValue::String("view".into()),
                CellValue::Null,
                CellValue::Null,
            ],
            vec![
                CellValue::String("APP".into()),
                CellValue::String("FRESH".into()),
                CellValue::String("table".into()),
                CellValue::Float(-1.0),
                CellValue::Int(0),
            ],
        ],
    );
    let rows = read_rows(&t, "APP").unwrap();
    assert_eq!(rows[0].rows, Some(1234));
    assert_eq!(rows[0].size_bytes, Some(8192));
    assert_eq!(rows[1].kind, Some(TableKind::View));
    assert_eq!(rows[1].rows, None);
    assert_eq!(rows[2].rows, None, "-1 means never analysed");
    assert_eq!(rows[2].size_bytes, Some(0));
}

#[test]
fn a_later_statement_fills_what_an_earlier_one_left_empty() {
    let mut out = Vec::new();
    merge(
        &mut out,
        read_rows(
            &answer(
                &["table_name", "table_kind"],
                vec![
                    vec![
                        CellValue::String("a".into()),
                        CellValue::String("table".into()),
                    ],
                    vec![
                        CellValue::String("v".into()),
                        CellValue::String("view".into()),
                    ],
                ],
            ),
            "s",
        )
        .unwrap(),
    );
    merge(
        &mut out,
        read_rows(
            &answer(
                &["table_name", "row_count"],
                vec![vec![CellValue::String("a".into()), CellValue::Int(7)]],
            ),
            "s",
        )
        .unwrap(),
    );
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].table, "a");
    assert_eq!(out[0].rows, Some(7));
    assert_eq!(out[0].kind, TableKind::Table);
    assert_eq!(out[1].kind, TableKind::View);
    assert_eq!(
        out[1].schema, "s",
        "a missing schema column takes the asked one"
    );
}

#[test]
fn duckdb_gives_kinds_and_row_estimates() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = file_db(
        dir.path(),
        DbEngine::DuckDb,
        "CREATE TABLE items (id INTEGER NOT NULL, name VARCHAR);
         INSERT INTO items VALUES (1, 'pen'), (2, 'ink'), (3, 'cap');
         CREATE VIEW cheap AS SELECT * FROM items;",
    );
    let f = c.table_facts(None, "main").unwrap();
    assert!(f.names_only.is_none(), "{:?}", f.names_only);
    let items = f.tables.iter().find(|t| t.table == "items").expect("items");
    assert_eq!(items.kind, TableKind::Table);
    assert_eq!(items.rows, Some(3));
    let cheap = f.tables.iter().find(|t| t.table == "cheap").expect("cheap");
    assert_eq!(cheap.kind, TableKind::View);
    assert_eq!(cheap.rows, None);
}

#[test]
fn sqlite_gives_names_and_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = file_db(
        dir.path(),
        DbEngine::Sqlite,
        "CREATE TABLE items (id INTEGER); CREATE VIEW v AS SELECT * FROM items;",
    );
    let f = c.table_facts(None, "main").unwrap();
    assert!(f.names_only.is_none());
    let kinds: Vec<(&str, TableKind)> = f
        .tables
        .iter()
        .map(|t| (t.table.as_str(), t.kind))
        .collect();
    assert_eq!(kinds, [("items", TableKind::Table), ("v", TableKind::View)]);
}

/// A connector whose catalogue refuses every query but which can list names.
struct Refusing;

impl DbConnector for Refusing {
    fn list_schemas(&mut self, _: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(vec!["public".into()])
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> anyhow::Result<Vec<String>> {
        Ok(vec!["orders".into()])
    }
    fn query(&mut self, _: &str) -> anyhow::Result<DataTable> {
        anyhow::bail!("permission denied for table pg_class")
    }
    fn engine(&self) -> DbEngine {
        DbEngine::Postgres
    }
    fn execute(&mut self, _: &str) -> anyhow::Result<u64> {
        unreachable!("the overview never writes")
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: crate::db::DbWriteMode,
        _: &DataTable,
    ) -> anyhow::Result<crate::db::DbWriteReport> {
        unreachable!("the overview never writes")
    }
}

#[test]
fn a_refused_catalogue_falls_back_to_the_names_and_says_why() {
    let f = Refusing.table_facts(None, "public").unwrap();
    assert_eq!(f.tables, [TableFacts::named("public", "orders".into())]);
    assert!(
        f.names_only
            .as_deref()
            .unwrap()
            .contains("permission denied"),
        "{:?}",
        f.names_only
    );
}

/// Exasol's driver names no columns for an answer without rows, so a schema
/// without views read as a refusal.
#[test]
fn an_answer_without_rows_is_no_refusal() {
    assert!(read_rows(&DataTable::empty(), "S").unwrap().is_empty());
}

/// Every catalogue's own word for a view reads as one, every word for a table
/// as a table.
#[test]
fn a_type_word_says_view_or_table() {
    for w in [
        "VIEW",
        "view",
        "MATERIALIZED VIEW",
        "MaterializedView",
        "VIRTUAL_VIEW",
    ] {
        assert_eq!(TableKind::of_type(w), TableKind::View, "{w}");
    }
    for w in [
        "BASE TABLE",
        "TABLE",
        "FOREIGN",
        "EXTERNAL_TABLE",
        "MergeTree",
        "table",
        "",
    ] {
        assert_eq!(TableKind::of_type(w), TableKind::Table, "{w}");
    }
}

#[test]
fn a_listing_of_names_and_types_reads_as_names_with_kinds() {
    let s = |v: &str| CellValue::String(v.into());
    let t = answer(
        &["name", "type"],
        vec![
            vec![s("orders"), s("BASE TABLE")],
            vec![s("v_sales"), s("VIEW")],
            vec![s("odd"), CellValue::Null],
            vec![s(""), s("VIEW")],
        ],
    );
    let listed = named_kinds(&t);
    assert_eq!(
        listed,
        vec![
            ("orders".to_string(), TableKind::Table),
            ("v_sales".to_string(), TableKind::View),
            ("odd".to_string(), TableKind::Table),
        ],
        "an empty name is dropped"
    );
    assert_eq!(names_only(listed), vec!["orders", "v_sales", "odd"]);
}
