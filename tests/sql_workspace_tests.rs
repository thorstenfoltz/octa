//! Integration tests for the multi-table SQL workspace.
//!
//! Covers cross-format JOIN, name de-duplication, ATTACH (DuckDB native),
//! write-back to fresh DuckDB and SQLite files, the cross-schema write
//! path, and the in-place "create new table inside the open file" flow.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use octa::data::{CellValue, ColumnInfo, DataTable};
use octa::sql::{
    AttachKind, QueryKind, SqlWorkspace, TableOrigin, WriteMode, WriteTarget, dedupe_sql_name,
};
use rusqlite::Connection;
use tempfile::TempDir;

fn table_with(columns: &[(&str, &str)], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: columns
            .iter()
            .map(|(n, t)| ColumnInfo {
                name: (*n).to_string(),
                data_type: (*t).to_string(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

fn sales_table() -> DataTable {
    table_with(
        &[("cid", "Int64"), ("amount", "Float64")],
        vec![
            vec![CellValue::Int(1), CellValue::Float(100.0)],
            vec![CellValue::Int(2), CellValue::Float(200.0)],
            vec![CellValue::Int(3), CellValue::Float(50.0)],
        ],
    )
}

fn customers_table() -> DataTable {
    table_with(
        &[("cid", "Int64"), ("name", "Utf8")],
        vec![
            vec![CellValue::Int(1), CellValue::String("Alice".into())],
            vec![CellValue::Int(2), CellValue::String("Bob".into())],
            vec![CellValue::Int(3), CellValue::String("Carla".into())],
        ],
    )
}

#[test]
fn join_across_active_and_registered_table() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.add_table("customers", &customers_table(), TableOrigin::ActiveTab)
        .unwrap();
    let out = ws
        .execute(
            "SELECT c.name, SUM(d.amount) AS total \
             FROM data d JOIN customers c ON d.cid = c.cid \
             GROUP BY c.name ORDER BY c.name",
        )
        .unwrap();
    assert_eq!(out.kind, QueryKind::Select);
    assert_eq!(out.table.row_count(), 3);
    assert_eq!(out.table.columns.len(), 2);
}

#[test]
fn dedupe_sql_name_resolves_collisions() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.add_table("customers", &customers_table(), TableOrigin::ActiveTab)
        .unwrap();
    let existing: std::collections::HashSet<String> = ws
        .list_tables()
        .iter()
        .map(|t| t.sql_name.clone())
        .collect();
    let unique = dedupe_sql_name("customers", |s| existing.contains(s));
    assert_eq!(unique, "customers_2");
    ws.add_table(&unique, &customers_table(), TableOrigin::ActiveTab)
        .unwrap();
    assert_eq!(ws.list_tables().len(), 2);
}

#[test]
fn add_table_from_csv_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("regions.csv");
    let mut f = fs::File::create(&path).unwrap();
    writeln!(f, "cid,region").unwrap();
    writeln!(f, "1,North").unwrap();
    writeln!(f, "2,South").unwrap();
    writeln!(f, "3,East").unwrap();
    drop(f);

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.add_table_from_file(&path, None, "regions").unwrap();
    let out = ws
        .execute(
            "SELECT r.region, SUM(d.amount) AS total \
             FROM data d JOIN regions r ON d.cid = r.cid \
             GROUP BY r.region ORDER BY r.region",
        )
        .unwrap();
    assert_eq!(out.table.row_count(), 3);
}

#[test]
fn attach_duckdb_file_and_join_cross_attachment() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("warehouse.duckdb");
    let conn = duckdb::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE products (cid BIGINT, sku TEXT); \
         INSERT INTO products VALUES (1, 'A'), (2, 'B'), (3, 'C');",
    )
    .unwrap();
    drop(conn);

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    let attachment = ws.attach(&path, "wh", AttachKind::DuckDb).unwrap();
    assert!(attachment.native);
    let out = ws
        .execute(
            "SELECT p.sku, SUM(d.amount) AS total \
             FROM data d JOIN wh.main.products p ON d.cid = p.cid \
             GROUP BY p.sku ORDER BY p.sku",
        )
        .unwrap();
    assert_eq!(out.table.row_count(), 3);
    let attached = ws.list_attached_tables("wh").unwrap();
    assert!(
        attached
            .iter()
            .any(|t| t.schema == "main" && t.table == "products")
    );

    ws.detach("wh").unwrap();
}

#[test]
fn inspect_registered_workspace_table_returns_columns_count_and_sample() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    let info = ws.inspect_registered_table("data", 5).unwrap();
    assert_eq!(info.qualified_name, "data");
    assert_eq!(info.row_count, Some(3));
    let col_names: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
    assert!(col_names.contains(&"cid".to_string()));
    assert!(col_names.contains(&"amount".to_string()));
    // DESCRIBE reports DuckDB type names, not Arrow names.
    assert!(info.columns.iter().any(|c| c.data_type.contains("BIGINT")));
    assert!(!info.sample_rows.is_empty());
    assert_eq!(info.sample_rows[0].len(), info.columns.len());
}

#[test]
fn collect_autocomplete_identifiers_spans_workspace_and_attachments() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("warehouse.duckdb");
    let conn = duckdb::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE products (cid BIGINT, sku TEXT); \
         INSERT INTO products VALUES (1, 'A'); \
         CREATE SCHEMA ledger; CREATE TABLE ledger.entries (x INT);",
    )
    .unwrap();
    drop(conn);

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.add_table("customers", &customers_table(), TableOrigin::ActiveTab)
        .unwrap();
    ws.attach(&path, "wh", AttachKind::DuckDb).unwrap();

    let idents = ws.collect_autocomplete_identifiers();
    // Registered tables surface as identifiers.
    assert!(idents.iter().any(|i| i == "data"));
    assert!(idents.iter().any(|i| i == "customers"));
    // Attachment alias surfaces.
    assert!(idents.iter().any(|i| i == "wh"));
    // Attached table name surfaces.
    assert!(idents.iter().any(|i| i == "products"));
    // Schemas of attached databases surface, so `wh.ledger.entries`
    // completes at every part.
    assert!(idents.iter().any(|i| i == "ledger"));
    // Columns from every workspace + attached table surface.
    assert!(idents.iter().any(|i| i == "cid"));
    assert!(idents.iter().any(|i| i == "amount"));
    assert!(idents.iter().any(|i| i == "name"));
    assert!(idents.iter().any(|i| i == "sku"));
    // Output is sorted and deduplicated.
    let mut sorted = idents.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(idents, sorted);
    ws.detach("wh").unwrap();
}

#[test]
fn inspect_unknown_registered_table_errors() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    let err = ws.inspect_registered_table("ghost", 5).unwrap_err();
    assert!(err.to_string().contains("ghost"));
}

#[test]
fn inspect_attached_table_returns_columns_count_and_sample() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("warehouse.duckdb");
    let conn = duckdb::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE products (cid BIGINT, sku TEXT); \
         INSERT INTO products VALUES (1, 'A'), (2, 'B'), (3, 'C');",
    )
    .unwrap();
    drop(conn);

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.attach(&path, "wh", AttachKind::DuckDb).unwrap();
    let info = ws
        .inspect_attached_table("wh", "main", "products", 5)
        .unwrap();
    assert_eq!(info.qualified_name, "wh.main.products");
    assert_eq!(info.row_count, Some(3));
    let names: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, vec!["cid", "sku"]);
    assert_eq!(info.sample_rows.len(), 3);
    ws.detach("wh").unwrap();
}

#[test]
fn inspect_attached_table_on_unknown_alias_errors() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    let err = ws
        .inspect_attached_table("ghost", "main", "products", 5)
        .unwrap_err();
    assert!(err.to_string().contains("ghost"));
}

#[test]
fn write_back_create_table_in_new_duckdb() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.duckdb");
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.add_table("customers", &customers_table(), TableOrigin::ActiveTab)
        .unwrap();
    let report = ws
        .write_result_to_db(&WriteTarget {
            path: target.clone(),
            kind: AttachKind::DuckDb,
            schema: Some("reports".into()),
            table: "summary".into(),
            mode: WriteMode::Create,
            source_query:
                "SELECT c.name, SUM(d.amount) AS total FROM data d JOIN customers c ON d.cid = c.cid GROUP BY c.name"
                    .into(),
            create_schema_if_missing: true,
        })
        .unwrap();
    assert!(report.created_schema);
    assert_eq!(report.rows_written, 3);

    let verify = duckdb::Connection::open(&target).unwrap();
    let n: i64 = verify
        .query_row("SELECT COUNT(*) FROM reports.summary", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 3);
}

/// DuckDB 2.0 would give a new file a format no 1.x can open. Bytes 12 to 19 of the
/// header are the storage version, and 64 is the one every DuckDB since 1.0 reads.
#[test]
fn a_new_duckdb_file_opens_in_older_versions() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("shared.duckdb");
    let write = |mode, table: &str| {
        let mut ws = SqlWorkspace::new().unwrap();
        ws.set_active_table(&sales_table()).unwrap();
        ws.write_result_to_db(&WriteTarget {
            path: target.clone(),
            kind: AttachKind::DuckDb,
            schema: None,
            table: table.into(),
            mode,
            // 2.0 knows an untyped NULL, 1.x does not.
            source_query: "SELECT *, NULL AS nothing, [NULL] AS nothings FROM data".into(),
            create_schema_if_missing: false,
        })
        .unwrap();
        let bytes = fs::read(&target).unwrap();
        assert_eq!(&bytes[8..12], b"DUCK");
        assert_eq!(u64::from_le_bytes(bytes[12..20].try_into().unwrap()), 64);
    };
    write(WriteMode::Create, "first");
    // And a second write leaves the format alone.
    write(WriteMode::Create, "second");
}

#[test]
fn write_back_replace_drops_and_recreates_duckdb_target() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.duckdb");
    // Pre-populate the target so Create would fail and Replace must drop.
    {
        let c = duckdb::Connection::open(&target).unwrap();
        c.execute_batch("CREATE SCHEMA reports; CREATE TABLE reports.summary (x INT); INSERT INTO reports.summary VALUES (42);")
            .unwrap();
    }

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.write_result_to_db(&WriteTarget {
        path: target.clone(),
        kind: AttachKind::DuckDb,
        schema: Some("reports".into()),
        table: "summary".into(),
        mode: WriteMode::Replace,
        source_query: "SELECT cid, amount FROM data".into(),
        create_schema_if_missing: false,
    })
    .unwrap();

    let c = duckdb::Connection::open(&target).unwrap();
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM reports.summary", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 3);
}

#[test]
fn write_back_append_into_existing_duckdb_target() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.duckdb");
    {
        let c = duckdb::Connection::open(&target).unwrap();
        c.execute_batch(
            "CREATE TABLE main.tally (cid BIGINT, amount DOUBLE); INSERT INTO main.tally VALUES (99, 999.0);",
        )
        .unwrap();
    }

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.write_result_to_db(&WriteTarget {
        path: target.clone(),
        kind: AttachKind::DuckDb,
        schema: Some("main".into()),
        table: "tally".into(),
        mode: WriteMode::Append,
        source_query: "SELECT cid, amount FROM data".into(),
        create_schema_if_missing: false,
    })
    .unwrap();

    let c = duckdb::Connection::open(&target).unwrap();
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM main.tally", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 4);
}

#[test]
fn write_back_create_sqlite_target_via_rusqlite() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.sqlite");
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    let report = ws
        .write_result_to_db(&WriteTarget {
            path: target.clone(),
            kind: AttachKind::Sqlite,
            schema: None,
            table: "summary".into(),
            mode: WriteMode::Create,
            source_query: "SELECT cid, amount FROM data".into(),
            create_schema_if_missing: false,
        })
        .unwrap();
    assert_eq!(report.rows_written, 3);

    let c = Connection::open(&target).unwrap();
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM summary", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 3);
}

#[test]
fn write_back_append_into_existing_sqlite_target() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.sqlite");
    {
        let c = Connection::open(&target).unwrap();
        c.execute_batch(
            "CREATE TABLE tally (cid INTEGER, amount REAL); \
             INSERT INTO tally VALUES (99, 999.0);",
        )
        .unwrap();
    }

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.write_result_to_db(&WriteTarget {
        path: target.clone(),
        kind: AttachKind::Sqlite,
        schema: None,
        table: "tally".into(),
        mode: WriteMode::Append,
        source_query: "SELECT cid, amount FROM data".into(),
        create_schema_if_missing: false,
    })
    .unwrap();

    let c = Connection::open(&target).unwrap();
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM tally", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 4);
}

#[test]
fn write_back_sqlite_rejects_non_main_schema() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.sqlite");
    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    let err = ws
        .write_result_to_db(&WriteTarget {
            path: target,
            kind: AttachKind::Sqlite,
            schema: Some("reports".into()),
            table: "summary".into(),
            mode: WriteMode::Create,
            source_query: "SELECT 1".into(),
            create_schema_if_missing: false,
        })
        .unwrap_err();
    assert!(err.to_string().contains("SQLite has no schemas"));
}

#[test]
fn write_back_create_into_open_duckdb_file_then_picker_sees_it() {
    use octa::formats::FormatReader;
    use octa::formats::duckdb_reader::DuckDbReader;

    // Create a DuckDB file with one table in main, then write back a new
    // table into a fresh schema and confirm `list_tables` returns both
    // (and the new entry carries `schema: Some("reports")`).
    let dir = TempDir::new().unwrap();
    let target: PathBuf = dir.path().join("open.duckdb");
    {
        let c = duckdb::Connection::open(&target).unwrap();
        c.execute_batch("CREATE TABLE main.base (x INT); INSERT INTO main.base VALUES (1);")
            .unwrap();
    }

    let mut ws = SqlWorkspace::new().unwrap();
    ws.set_active_table(&sales_table()).unwrap();
    ws.write_result_to_db(&WriteTarget {
        path: target.clone(),
        kind: AttachKind::DuckDb,
        schema: Some("reports".into()),
        table: "q4".into(),
        mode: WriteMode::Create,
        source_query: "SELECT cid, amount FROM data".into(),
        create_schema_if_missing: true,
    })
    .unwrap();

    let listing = DuckDbReader.list_tables(&target).unwrap().unwrap();
    let schemas: Vec<Option<String>> = listing.iter().map(|t| t.schema.clone()).collect();
    assert!(schemas.contains(&Some("main".into())));
    assert!(schemas.contains(&Some("reports".into())));
    assert!(
        listing
            .iter()
            .any(|t| t.schema.as_deref() == Some("reports") && t.name == "q4")
    );
}

/// An imported table is named after itself so a `FROM` clause is short, and
/// the row can be renamed to whatever the user wants to type. The rename has
/// to move the DuckDB table too, or the registry would point at nothing.
#[test]
fn a_workspace_table_can_be_renamed_and_keeps_its_rows() {
    let mut ws = SqlWorkspace::new().unwrap();
    ws.add_table(
        "orders",
        &sales_table(),
        TableOrigin::Db("wh main.sales.orders".into()),
    )
    .unwrap();
    ws.add_table(
        "customers",
        &customers_table(),
        TableOrigin::Db("wh main.sales.c".into()),
    )
    .unwrap();

    ws.rename_table("orders", "o").unwrap();
    let out = ws.execute("SELECT * FROM o").unwrap();
    assert_eq!(out.table.row_count(), 3, "the rows travel with the name");
    assert!(
        ws.execute("SELECT * FROM orders").is_err(),
        "the old name must be gone"
    );
    assert!(ws.list_tables().iter().any(|t| t.sql_name == "o"));

    // A name someone else holds is refused, and the refusal changes nothing.
    let err = ws
        .rename_table("customers", "o")
        .expect_err("name is taken");
    assert!(format!("{err:#}").contains('o'), "{err:#}");
    assert_eq!(
        ws.execute("SELECT * FROM customers")
            .unwrap()
            .table
            .row_count(),
        3
    );

    // Typed names are sanitised, so a FROM clause never needs quoting.
    ws.rename_table("customers", "My Customers").unwrap();
    assert_eq!(
        ws.execute("SELECT * FROM my_customers")
            .unwrap()
            .table
            .row_count(),
        3
    );

    // An empty name is refused rather than sanitised into "table".
    assert!(ws.rename_table("my_customers", "   ").is_err());
    assert!(
        ws.list_tables()
            .iter()
            .any(|t| t.sql_name == "my_customers")
    );

    // `data` keeps its name: refresh, the edit path and the mutation flow all
    // address the active tab's table by it. Refused in the workspace itself,
    // not only by hiding the affordance in the panel.
    ws.set_active_table(&sales_table()).unwrap();
    let err = ws
        .rename_table("data", "rows")
        .expect_err("the active tab's table cannot be renamed");
    assert!(format!("{err:#}").contains("data"), "{err:#}");
    assert_eq!(
        ws.execute("SELECT * FROM data").unwrap().table.row_count(),
        3
    );
}

// --- Paged results -------------------------------------------------------

/// A table of `n` rows whose `i` column counts 0..n, so a page can be checked
/// against the exact rows it should hold.
fn counting_table(n: usize) -> DataTable {
    table_with(
        &[("i", "Int64")],
        (0..n).map(|i| vec![CellValue::Int(i as i64)]).collect(),
    )
}

fn page_values(ws: &SqlWorkspace, offset: usize, len: usize) -> Vec<String> {
    let page = ws.result_page(0, offset, len).expect("page");
    (0..page.row_count())
        .map(|r| page.get(r, 0).expect("cell").to_string())
        .collect()
}

#[test]
fn a_paged_select_reports_the_exact_total_and_hands_back_one_page() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(2500))
        .expect("register");

    let paged = ws
        .execute_paged("SELECT * FROM data", 1000, 0)
        .expect("run");

    assert_eq!(
        paged.total_rows,
        Some(2500),
        "count must be exact, not capped"
    );
    assert_eq!(
        paged.outcome.table.row_count(),
        1000,
        "one page, not all rows"
    );
    assert!(matches!(paged.outcome.kind, QueryKind::Select));
    assert_eq!(
        paged.outcome.table.columns.len(),
        1,
        "the ordering key must not reach the caller: {:?}",
        paged
            .outcome
            .table
            .columns
            .iter()
            .map(|c| &c.name)
            .collect::<Vec<_>>()
    );
}

#[test]
fn pages_tile_the_result_without_repeating_or_skipping_a_row() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(2500))
        .expect("register");
    ws.execute_paged("SELECT * FROM data", 1000, 0)
        .expect("run");

    let mut seen: Vec<String> = Vec::new();
    for offset in (0..2500).step_by(1000) {
        seen.extend(page_values(&ws, offset, 1000));
    }
    assert_eq!(seen.len(), 2500, "every row exactly once");
    let expected: Vec<String> = (0..2500).map(|i| i.to_string()).collect();
    assert_eq!(seen, expected, "pages must tile in order");
}

#[test]
fn paging_follows_the_querys_own_order_by() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(300)).expect("register");
    ws.execute_paged("SELECT * FROM data ORDER BY i DESC", 100, 0)
        .expect("run");

    assert_eq!(
        page_values(&ws, 0, 3),
        vec!["299", "298", "297"],
        "the first page must be the query's own first rows"
    );
    assert_eq!(
        page_values(&ws, 299, 1),
        vec!["0"],
        "and the last page its last row"
    );
}

#[test]
fn result_all_returns_every_row_while_only_one_page_is_loaded() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(2500))
        .expect("register");
    let paged = ws.execute_paged("SELECT * FROM data", 10, 0).expect("run");

    assert_eq!(paged.outcome.table.row_count(), 10);
    // Export and write-back read this, not the loaded page.
    assert_eq!(ws.result_all(0).expect("all").row_count(), 2500);
}

#[test]
fn a_mutation_is_not_paged_and_still_reports_its_effect() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(10)).expect("register");

    let paged = ws
        .execute_paged("UPDATE data SET i = i + 1", 1000, 0)
        .expect("run");

    assert_eq!(paged.total_rows, None, "mutations take the unpaged path");
    assert!(matches!(paged.outcome.kind, QueryKind::Mutation));
    assert_eq!(paged.outcome.affected, Some(10));
}

#[test]
fn a_cte_still_pages() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(500)).expect("register");

    let paged = ws
        .execute_paged(
            "WITH big AS (SELECT * FROM data WHERE i >= 400) SELECT * FROM big",
            10,
            0,
        )
        .expect("run");

    assert_eq!(paged.total_rows, Some(100));
    assert_eq!(paged.outcome.table.row_count(), 10);
}

#[test]
fn a_trailing_semicolon_does_not_defeat_paging() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(50)).expect("register");

    let paged = ws
        .execute_paged("SELECT * FROM data;  ", 10, 0)
        .expect("run");

    assert_eq!(paged.total_rows, Some(50));
    assert_eq!(paged.outcome.table.row_count(), 10);
}

/// Side-by-side editors page through their own results: a second run in
/// another slot must not replace the first slot's materialised rows, which
/// Load more and Export read back later.
#[test]
fn paged_results_in_different_slots_stay_apart() {
    let mut ws = SqlWorkspace::new().expect("workspace");
    ws.set_active_table(&counting_table(300)).expect("register");
    ws.execute_paged("SELECT * FROM data WHERE i < 50", 10, 1)
        .expect("slot 1");
    ws.execute_paged("SELECT * FROM data WHERE i >= 250", 10, 2)
        .expect("slot 2");
    assert_eq!(ws.result_all(1).expect("slot 1 all").row_count(), 50);
    assert_eq!(
        ws.result_page(1, 10, 1)
            .expect("page")
            .get(0, 0)
            .expect("cell")
            .to_string(),
        "10"
    );
    assert_eq!(
        ws.result_page(2, 0, 1)
            .expect("page")
            .get(0, 0)
            .expect("cell")
            .to_string(),
        "250"
    );
    ws.drop_result(1);
    assert!(ws.result_all(1).is_err(), "a dropped slot is gone");
}

#[test]
fn a_saved_duckdb_file_connection_attaches_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.duckdb");
    duckdb::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen');",
        )
        .unwrap();
    let conn = octa::db::DbConnection::file(
        "d".into(),
        "shop",
        octa::db::DbEngine::DuckDb,
        &path.to_string_lossy(),
        true,
    );
    let mut ws = SqlWorkspace::new().unwrap();
    use_library(&mut ws, &conn, "SELECT name FROM shop.main.items");
    let out = ws.execute("SELECT name FROM shop.main.items").unwrap();
    assert_eq!(out.table.rows[0][0].to_string(), "pen");
    // Every library is read-only, even with Allow writes on.
    assert!(
        ws.execute("INSERT INTO shop.main.items VALUES (2, 'ink')")
            .is_err()
    );
}

#[test]
fn a_saved_sqlite_file_connection_attaches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shop.sqlite");
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items (id INTEGER, name TEXT); INSERT INTO items VALUES (1, 'pen');",
        )
        .unwrap();
    let conn = octa::db::DbConnection::file(
        "s".into(),
        "shop",
        octa::db::DbEngine::Sqlite,
        &path.to_string_lossy(),
        false,
    );
    let mut ws = SqlWorkspace::new().unwrap();
    // With DuckDB's sqlite extension the table is attached; without it (no
    // network) it is copied. Either way a query writes it `shop.items`.
    use_library(&mut ws, &conn, "SELECT name FROM shop.items");
    let out = ws.execute("SELECT name FROM shop.items").unwrap();
    assert_eq!(out.table.rows[0][0].to_string(), "pen");
}

/// Make the saved connection `conn` a library named after it and set up
/// what `query` names.
fn use_library(ws: &mut SqlWorkspace, conn: &octa::db::DbConnection, query: &str) {
    use octa::sql::library::{Library, LibraryEnv, LibrarySource};
    let env = LibraryEnv {
        libraries: vec![Library::new(
            conn.name.clone(),
            LibrarySource::Db {
                connection: conn.id.clone(),
                catalog: None,
                schema: None,
                table: None,
            },
        )],
        db: vec![conn.clone()],
        cloud: Vec::new(),
        db_secrets: Default::default(),
        cloud_creds: Default::default(),
        cloud_hmac: Default::default(),
        row_cap: usize::MAX,
        reuse_minutes: 0,
        list_cap: usize::MAX,
        direct_from: u64::MAX,
        parquet: Default::default(),
        gui: false,
        connect: None,
    };
    let notes = ws.use_libraries(env, query).unwrap().notes;
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn sql_computes_with_times_and_durations() {
    let t = DataTable {
        columns: vec![
            ColumnInfo {
                name: "start".into(),
                data_type: "Time64(Microsecond)".into(),
            },
            ColumnInfo {
                name: "worked".into(),
                data_type: "Duration(Microsecond)".into(),
            },
        ],
        rows: vec![
            vec![
                CellValue::Time(8 * 3_600_000_000_000),
                CellValue::Duration(30 * 3_600_000_000_000),
            ],
            vec![
                CellValue::Time(9 * 3_600_000_000_000),
                CellValue::Duration(-3_600_000_000_000),
            ],
        ],
        ..DataTable::empty()
    };
    let r = octa::sql::run_query(
        &t,
        "SELECT max(start) AS s, max(worked) - min(worked) AS w, typeof(max(start)) AS ty FROM data",
    )
    .unwrap()
    .table;
    assert_eq!(r.rows[0][0], CellValue::Time(9 * 3_600_000_000_000));
    assert_eq!(r.rows[0][1], CellValue::Duration(31 * 3_600_000_000_000));
    assert_eq!(r.rows[0][2], CellValue::String("TIME".into()));
    assert!(octa::data::times::TimeKind::of_type(&r.columns[1].data_type).is_some());
}

#[test]
fn a_month_interval_result_stays_text() {
    let r = octa::sql::run_query(
        &DataTable::empty(),
        "SELECT INTERVAL 1 MONTH AS m, INTERVAL 2 HOUR AS h",
    )
    .unwrap()
    .table;
    assert_eq!(r.columns[0].data_type, "Utf8");
    assert_eq!(r.rows[0][1], CellValue::Duration(2 * 3_600_000_000_000));
}

#[test]
fn schema_overview_describes_only_the_tables_wanted() {
    let mut ws = SqlWorkspace::new().unwrap();
    for name in ["sales", "users"] {
        ws.add_table(name, &sales_table(), TableOrigin::ActiveTab)
            .unwrap();
    }
    let names = |list: Vec<(String, Vec<_>)>| -> Vec<String> {
        list.into_iter().map(|(name, _)| name).collect()
    };
    assert_eq!(names(ws.schema_overview(12, |n| n == "users")), ["users"]);
    assert_eq!(
        names(ws.schema_overview(12, |_| false)),
        Vec::<String>::new()
    );
    assert_eq!(names(ws.schema_overview(12, |_| true)).len(), 2);
    assert_eq!(
        names(ws.schema_overview(1, |_| true)).len(),
        1,
        "the cap holds"
    );
}

/// Every result column was `Utf8`, so `run_sql` into a Parquet file, a join, a pivot
/// and a resample wrote their numbers and dates as text.
#[test]
fn a_result_keeps_its_column_types() {
    let r = octa::sql::run_query(
        &DataTable::empty(),
        "SELECT 1::INTEGER AS i, 1.5::DOUBLE AS d, 120.50::DECIMAL(10,2) AS m, TRUE AS b, \
         DATE '2026-01-02' AS day, TIMESTAMP '2026-01-02 03:04:05' AS t, 'x' AS s, \
         [1, 2] AS l, sum(v) AS total, 18446744073709551615::UBIGINT AS big \
         FROM (VALUES (1), (2)) AS x(v)",
    )
    .unwrap()
    .table;
    let types: Vec<&str> = r.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(
        types,
        [
            "Int64",
            "Float64",
            "Decimal128(10, 2)",
            "Boolean",
            "Date32",
            "Timestamp(µs)",
            "Utf8",
            "Utf8",
            "Int64",
            "UInt64",
        ]
    );
    // A sum of whole numbers is a number, not its digits as text.
    assert_eq!(r.rows[0][8], CellValue::Int(3));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.parquet");
    let registry = octa::formats::FormatRegistry::new();
    let parquet = registry.reader_for_path(&path).unwrap();
    parquet.write_file(&path, &r).unwrap();
    let back = parquet.read_file(&path).unwrap();
    let shown =
        |t: &DataTable| -> Vec<String> { t.rows[0].iter().map(octa::data::value_text).collect() };
    assert_eq!(shown(&back), shown(&r));
    assert_eq!(back.columns[8].data_type, "Int64");
    assert_eq!(back.columns[4].data_type, "Date32");
}

/// Unsigned columns entered DuckDB as text: the largest of 9, 10 and 100 was 9, and
/// `sum` was refused.
#[test]
fn unsigned_columns_are_numbers_in_sql() {
    for data_type in ["UInt8", "UInt16", "UInt32", "UInt64"] {
        let t = DataTable {
            columns: vec![ColumnInfo {
                name: "n".into(),
                data_type: data_type.into(),
            }],
            rows: [9, 10, 100].map(|n| vec![CellValue::Int(n)]).into(),
            ..DataTable::empty()
        };
        let r = octa::sql::run_query(&t, "SELECT max(n), sum(n), min(n) - max(n) FROM data")
            .unwrap()
            .table;
        assert_eq!(
            r.rows[0],
            [
                CellValue::Int(100),
                CellValue::Int(119),
                CellValue::Int(-91)
            ],
            "{data_type}"
        );
    }
}

/// A SQLite file took a result's numbers into TEXT columns, which turned them into text.
#[test]
fn a_result_written_to_sqlite_keeps_its_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.sqlite");
    let mut ws = SqlWorkspace::new().unwrap();
    ws.write_result_to_db(&WriteTarget {
        path: path.clone(),
        kind: AttachKind::Sqlite,
        schema: None,
        table: "r".into(),
        mode: WriteMode::Create,
        create_schema_if_missing: false,
        source_query: "SELECT 1 AS i, 1.5::DOUBLE AS d, 120.50::DECIMAL(10,2) AS m, \
                       12345678901234567.89::DECIMAL(19,2) AS exact, 'x' AS s"
            .into(),
    })
    .unwrap();
    let conn = Connection::open(&path).unwrap();
    let kinds: String = conn
        .query_row(
            "SELECT typeof(i) || ',' || typeof(d) || ',' || typeof(m) || ',' || typeof(exact) \
             || ',' || exact || ',' || typeof(s) FROM r",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kinds, "integer,real,real,text,12345678901234567.89,text");
}
