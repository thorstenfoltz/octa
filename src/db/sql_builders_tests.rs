use super::*;
use crate::data::CellValue;

#[test]
fn paged_sql_dialects() {
    assert_eq!(
        paged_sql(DbEngine::Postgres, "SELECT * FROM t", 100, 200),
        "SELECT * FROM (SELECT * FROM t) AS _octa_page LIMIT 100 OFFSET 200"
    );
    assert!(
        paged_sql(DbEngine::Mssql, "SELECT * FROM t", 100, 0)
            .contains("OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY")
    );
    // Oracle takes the same OFFSET/FETCH but neither the `AS` nor the
    // leading underscore: an unquoted identifier must start with a letter
    // (ORA-00911), which cost a real page of every copied Oracle table.
    // Trino rejects LIMIT before OFFSET, which is the order everyone else
    // takes, so the clause order is the thing to pin here.
    assert!(
        paged_sql(DbEngine::Trino, "SELECT * FROM t", 100, 200).ends_with("OFFSET 200 LIMIT 100")
    );
    let oracle = paged_sql(DbEngine::Oracle, "SELECT * FROM t", 100, 0);
    assert!(oracle.contains(") octa_page OFFSET 0 ROWS FETCH NEXT 100 ROWS ONLY"));
    assert!(!oracle.contains("_octa_page"));
}

/// Oracle has neither `DROP TABLE IF EXISTS` (before 23c) nor a multi-row
/// `VALUES` list, and both are on the shared write path, so both need
/// their own spelling or every Replace and every insert batch fails.
#[test]
fn oracle_write_path_avoids_the_syntax_it_lacks() {
    let drop = drop_if_exists_sql(DbEngine::Oracle, "\"S\".\"T\"");
    assert!(drop.starts_with("BEGIN EXECUTE IMMEDIATE 'DROP TABLE"));
    assert!(drop.contains("-942"));
    assert_eq!(
        drop_if_exists_sql(DbEngine::Postgres, "s.t"),
        "DROP TABLE IF EXISTS s.t"
    );

    let rows = ["(1, 'a')".to_string(), "(2, 'b')".to_string()];
    assert_eq!(
        insert_rows_sql(DbEngine::Oracle, "T", "A, B", &rows),
        "INSERT ALL INTO T (A, B) VALUES (1, 'a') INTO T (A, B) VALUES (2, 'b') \
             SELECT * FROM dual"
    );
    assert_eq!(
        insert_rows_sql(DbEngine::Postgres, "t", "a, b", &rows),
        "INSERT INTO t (a, b) VALUES (1, 'a'), (2, 'b')"
    );
}

/// A quoted string reaching an Oracle DATE goes through NLS_DATE_FORMAT,
/// which is `DD-MON-RR` out of the box and rejects every value Octa
/// renders, so the literals carry their type.
#[test]
fn oracle_dates_and_booleans_are_literals_oracle_accepts() {
    use crate::data::CellValue;
    assert_eq!(
        sql_literal(DbEngine::Oracle, &CellValue::Date("2024-01-31".into())),
        "DATE '2024-01-31'"
    );
    assert_eq!(
        sql_literal(
            DbEngine::Oracle,
            &CellValue::DateTime("2024-01-31 10:00:00".into())
        ),
        "TIMESTAMP '2024-01-31 10:00:00'"
    );
    // No BOOLEAN before 23c: NUMBER(1) is what the DDL creates.
    assert_eq!(sql_literal(DbEngine::Oracle, &CellValue::Bool(true)), "1");
    assert_eq!(
        sql_literal(DbEngine::Postgres, &CellValue::Date("2024-01-31".into())),
        "'2024-01-31'"
    );
}

#[test]
fn kill_sql_per_engine() {
    assert_eq!(
        kill_sql(DbEngine::MySql, "42").as_deref(),
        Some("KILL QUERY 42")
    );
    assert_eq!(kill_sql(DbEngine::Mssql, "57").as_deref(), Some("KILL 57"));
    assert_eq!(
        kill_sql(DbEngine::Exasol, "1690000000000000000").as_deref(),
        Some("KILL STATEMENT IN SESSION 1690000000000000000")
    );
    // Engines that cancel some other way must not get a kill statement.
    assert!(kill_sql(DbEngine::Postgres, "1").is_none());
    assert!(kill_sql(DbEngine::BigQuery, "1").is_none());
}

#[test]
fn kill_sql_rejects_a_non_numeric_session_id() {
    // Session ids come from the server as integers; anything else means
    // something is wrong, and it must never reach a concatenated
    // statement.
    assert!(kill_sql(DbEngine::MySql, "42; DROP TABLE t").is_none());
}

#[test]
fn qualified_name_prefixes_the_catalog() {
    let sql = create_table_sql(
        DbEngine::Snowflake,
        None,
        "analytics",
        "orders",
        &[crate::data::ColumnInfo {
            name: "id".to_string(),
            data_type: "Int64".to_string(),
        }],
    );
    // Quoted, because the INSERT that follows this DDL quotes too, and
    // Snowflake folds an unquoted identifier to upper case.
    assert!(sql.contains(r#""analytics"."orders""#), "got: {sql}");
    let qualified = qualified_name(
        DbEngine::Snowflake,
        Some("sales_prod"),
        "analytics",
        "orders",
    );
    assert_eq!(qualified, "\"sales_prod\".\"analytics\".\"orders\"");
}

#[test]
fn qualified_name_skips_empty_schema() {
    assert_eq!(
        qualified_name(DbEngine::Postgres, None, "", "orders"),
        "\"orders\""
    );
    assert_eq!(
        qualified_name(DbEngine::Snowflake, Some("db"), "", "orders"),
        "\"db\".\"orders\""
    );
}

#[test]
fn count_sql_qualifies_like_select() {
    assert_eq!(
        count_sql(DbEngine::Postgres, None, "public", "my table"),
        "SELECT COUNT(*) AS n FROM \"public\".\"my table\""
    );
    assert_eq!(
        count_sql(DbEngine::Mssql, None, "dbo", "t"),
        "SELECT COUNT(*) AS n FROM [dbo].[t]"
    );
}

#[test]
fn select_sample_sql_uses_each_dialect() {
    assert_eq!(
        select_sample_sql(DbEngine::Postgres, None, "public", "my table", 10),
        "SELECT * FROM \"public\".\"my table\" LIMIT 10"
    );
    assert_eq!(
        select_sample_sql(DbEngine::MySql, None, "app", "t", 5),
        "SELECT * FROM `app`.`t` LIMIT 5"
    );
    assert_eq!(
        select_sample_sql(DbEngine::Mssql, None, "dbo", "t", 5),
        "SELECT TOP 5 * FROM [dbo].[t]"
    );
}

/// The paged base query must carry no LIMIT of its own, or page two would
/// be sliced out of page one's rows instead of following it.
#[test]
fn select_all_sql_is_the_unlimited_base_for_paging() {
    assert_eq!(
        select_all_sql(DbEngine::Postgres, None, "public", "orders"),
        "SELECT * FROM \"public\".\"orders\""
    );
    let paged = paged_sql(
        DbEngine::Postgres,
        &select_all_sql(DbEngine::Postgres, None, "public", "orders"),
        100,
        200,
    );
    assert_eq!(
        paged,
        "SELECT * FROM (SELECT * FROM \"public\".\"orders\") AS _octa_page LIMIT 100 OFFSET 200"
    );
    assert!(!select_all_sql(DbEngine::Mssql, None, "dbo", "t").contains("TOP"));
}

#[test]
fn select_sample_sql_qualifies_catalog() {
    // Databricks three-part, backticks.
    assert_eq!(
        select_sample_sql(DbEngine::Databricks, Some("main"), "sales", "orders", 5),
        "SELECT * FROM `main`.`sales`.`orders` LIMIT 5"
    );
    // BigQuery three-part, backticks.
    assert_eq!(
        select_sample_sql(DbEngine::BigQuery, Some("proj"), "ds", "tbl", 7),
        "SELECT * FROM `proj`.`ds`.`tbl` LIMIT 7"
    );
    // Snowflake three-part, double quotes.
    assert_eq!(
        select_sample_sql(DbEngine::Snowflake, Some("DB"), "PUBLIC", "T", 3),
        "SELECT * FROM \"DB\".\"PUBLIC\".\"T\" LIMIT 3"
    );
}

/// `usize::MAX` is the "Unlimited" row cap (Settings -> Performance,
/// `--rows all`, MCP `unlimited`). Printed into a limit clause it becomes
/// 18446744073709551615, which no engine accepts: Databricks reads it as
/// DECIMAL(20,0) and refuses, Postgres overflows bigint. Unlimited means
/// no clause at all.
#[test]
fn an_unlimited_cap_emits_no_limit_clause() {
    for engine in [
        DbEngine::Databricks,
        DbEngine::Postgres,
        DbEngine::Mssql,
        DbEngine::Oracle,
        DbEngine::Snowflake,
        DbEngine::BigQuery,
    ] {
        let sql = select_sample_sql(engine, None, "s", "t", usize::MAX);
        assert!(
            !sql.contains("18446744073709551615"),
            "{engine:?} printed the sentinel: {sql}"
        );
        assert_eq!(sql, select_all_sql(engine, None, "s", "t"), "{engine:?}");
    }
    assert_eq!(
        select_sample_sql(
            DbEngine::Databricks,
            Some("main"),
            "sales",
            "orders",
            usize::MAX
        ),
        "SELECT * FROM `main`.`sales`.`orders`"
    );
}

fn cand(ty: &str, name: &str, col: &str, nullable: bool) -> RowKeyCandidate {
    RowKeyCandidate {
        constraint_type: ty.to_string(),
        constraint_name: name.to_string(),
        column_name: col.to_string(),
        nullable,
    }
}

#[test]
fn a_primary_key_always_wins() {
    let rows = vec![
        cand("UNIQUE", "uq_code", "code", false),
        cand("PRIMARY KEY", "pk_orders", "id", false),
    ];
    assert_eq!(choose_row_key(&rows), vec!["id".to_string()]);
}

#[test]
fn a_composite_primary_key_keeps_its_column_order() {
    let rows = vec![
        cand("PRIMARY KEY", "pk", "tenant", false),
        cand("PRIMARY KEY", "pk", "id", false),
    ];
    assert_eq!(
        choose_row_key(&rows),
        vec!["tenant".to_string(), "id".to_string()]
    );
}

/// A UNIQUE constraint over NOT NULL columns is the same server-enforced
/// one-row guarantee a primary key gives, so a table with one is editable.
#[test]
fn a_not_null_unique_constraint_stands_in_for_a_primary_key() {
    let rows = vec![cand("UNIQUE", "uq_code", "code", false)];
    assert_eq!(choose_row_key(&rows), vec!["code".to_string()]);
}

/// `WHERE col = NULL` matches nothing, so a nullable unique column would
/// silently update zero rows and report success.
#[test]
fn a_nullable_unique_constraint_is_refused() {
    let rows = vec![cand("UNIQUE", "uq_code", "code", true)];
    assert!(choose_row_key(&rows).is_empty());
}

/// The key is taken again at save time against a baseline snapshotted at
/// load, so a table with several unique constraints must always yield the
/// same one - otherwise the write addresses different rows than it read.
#[test]
fn several_unique_constraints_resolve_to_the_narrowest_one_deterministically() {
    let rows = vec![
        cand("UNIQUE", "uq_b_wide", "x", false),
        cand("UNIQUE", "uq_b_wide", "y", false),
        cand("UNIQUE", "uq_a_narrow", "code", false),
    ];
    assert_eq!(choose_row_key(&rows), vec!["code".to_string()]);
    // Same inputs in the other order must still pick the same key.
    let reversed: Vec<_> = rows.into_iter().rev().collect();
    assert_eq!(choose_row_key(&reversed), vec!["code".to_string()]);
}

#[test]
fn no_constraint_at_all_leaves_the_tab_read_only() {
    assert!(choose_row_key(&[]).is_empty());
}

#[test]
fn row_key_sql_quotes_literals_and_asks_for_both_constraint_kinds() {
    let sql = row_key_sql(DbEngine::Postgres, None, "pub'lic", "orders");
    assert!(sql.contains("tc.table_schema = 'pub''lic'"), "{sql}");
    assert!(sql.contains("tc.table_name = 'orders'"), "{sql}");
    assert!(
        sql.contains("constraint_type IN ('PRIMARY KEY', 'UNIQUE')"),
        "{sql}"
    );
    // Nullability decides whether a unique constraint can address a row.
    assert!(sql.contains("c.is_nullable"), "{sql}");
    assert!(
        sql.ends_with("ORDER BY tc.constraint_type, tc.constraint_name, kcu.ordinal_position"),
        "{sql}"
    );
}

#[test]
fn table_search_is_one_query_per_catalog_and_escapes_the_needle() {
    let pg = table_search_sql(DbEngine::Postgres, None, "o'r_1").unwrap();
    assert!(pg.contains("information_schema.tables"), "{pg}");
    assert!(pg.contains("o''r\\_1"), "{pg}");
    let sf = table_search_sql(DbEngine::Snowflake, Some("D\"B"), "x").unwrap();
    assert!(sf.contains("\"D\"\"B\".information_schema.tables"), "{sf}");
    let dbx = table_search_sql(DbEngine::Databricks, Some("main"), "x").unwrap();
    assert!(dbx.contains("`main`.information_schema.tables"), "{dbx}");
    // Oracle refuses `AS` before a derived table's alias.
    let ora = table_search_sql(DbEngine::Oracle, None, "x").unwrap();
    assert!(ora.contains(") found WHERE"), "{ora}");
    assert!(table_search_sql(DbEngine::BigQuery, Some("p"), "x").is_none());
    assert!(table_search_sql(DbEngine::Postgres, None, "  ").is_none());
}

#[test]
fn metadata_sql_dialects() {
    // Databricks: three-part backtick name, EXTENDED for the detail block.
    assert_eq!(
        table_metadata_sql(DbEngine::Databricks, Some("main"), "sales", "orders"),
        "DESCRIBE TABLE EXTENDED `main`.`sales`.`orders`"
    );
    // Snowflake / ClickHouse / Exasol keep their DESCRIBE forms.
    assert_eq!(
        table_metadata_sql(DbEngine::Snowflake, Some("DB"), "PUBLIC", "T"),
        "DESCRIBE TABLE \"DB\".\"PUBLIC\".\"T\""
    );
    assert!(table_metadata_sql(DbEngine::Exasol, None, "s", "t").starts_with("DESCRIBE "));
    // BigQuery: dataset INFORMATION_SCHEMA.COLUMNS, table filtered by name.
    let bq = table_metadata_sql(DbEngine::BigQuery, Some("proj"), "ds", "tbl");
    assert!(
        bq.contains("`proj`.`ds`.INFORMATION_SCHEMA.COLUMNS"),
        "{bq}"
    );
    assert!(bq.contains("table_name = 'tbl'"), "{bq}");
    // Generic engines: information_schema.columns, literals quoted.
    let pg = table_metadata_sql(DbEngine::Postgres, None, "pub'lic", "orders");
    assert!(pg.contains("FROM information_schema.columns"), "{pg}");
    assert!(pg.contains("table_schema = 'pub''lic'"), "{pg}");
    assert!(pg.contains("table_name = 'orders'"), "{pg}");
}

#[test]
fn metadata_column_names_across_engine_shapes() {
    use crate::data::{CellValue, ColumnInfo};
    let table = |col: &str, vals: &[&str]| {
        let mut t = DataTable::empty();
        t.columns = vec![
            ColumnInfo {
                name: "ordinal".into(),
                data_type: "Int64".into(),
            },
            ColumnInfo {
                name: col.into(),
                data_type: "Utf8".into(),
            },
        ];
        t.rows = vals
            .iter()
            .map(|v| vec![CellValue::Int(0), CellValue::String((*v).into())])
            .collect();
        t
    };
    // information_schema (Postgres, MySQL, MSSQL, Oracle upper-cased).
    assert_eq!(
        column_names_from_metadata(&table("COLUMN_NAME", &["id", "Gr\u{f6}\u{df}e"])),
        ["id", "Gr\u{f6}\u{df}e"]
    );
    // Snowflake / ClickHouse DESCRIBE.
    assert_eq!(column_names_from_metadata(&table("name", &["a"])), ["a"]);
    // Databricks DESCRIBE EXTENDED: the detail sections are not columns.
    assert_eq!(
        column_names_from_metadata(&table(
            "col_name",
            &["a", "b", "", "# Detailed Table Information", "Owner"]
        )),
        ["a", "b"]
    );
    // No recognisable name column: nothing rather than garbage.
    assert!(column_names_from_metadata(&table("other", &["a"])).is_empty());
}

#[test]
fn a_postgres_bytea_is_written_as_its_bytes() {
    let cell = crate::data::CellValue::Binary(vec![0xde, 0xad, 0x00]);
    assert_eq!(
        sql_literal(DbEngine::Postgres, &cell),
        "decode('dead00', 'hex')"
    );
}

#[test]
fn sql_server_and_mysql_binaries_are_written_as_their_bytes() {
    let cell = crate::data::CellValue::Binary(vec![0xde, 0xad, 0x00]);
    assert_eq!(sql_literal(DbEngine::Mssql, &cell), "0xdead00");
    assert_eq!(sql_literal(DbEngine::MySql, &cell), "X'dead00'");
}

#[test]
fn a_mysql_backslash_is_written_as_itself() {
    let cell = crate::data::CellValue::String("C:\\t".into());
    assert_eq!(sql_literal(DbEngine::MySql, &cell), "_utf8mb4 X'433a5c74'");
    // Without a backslash the plain literal stays, and other engines keep it.
    let plain = crate::data::CellValue::String("it's".into());
    assert_eq!(sql_literal(DbEngine::MySql, &plain), "'it''s'");
    assert_eq!(sql_literal(DbEngine::Postgres, &cell), "'C:\\t'");
}

#[test]
fn the_file_engines_list_tables_and_metadata_in_their_own_catalogues() {
    let sqlite = table_search_sql(DbEngine::Sqlite, None, "ord").unwrap();
    assert!(sqlite.contains("FROM sqlite_master"), "{sqlite}");
    let duck = table_search_sql(DbEngine::DuckDb, None, "ord").unwrap();
    assert!(duck.contains("information_schema.tables"), "{duck}");
    let meta = table_metadata_sql(DbEngine::Sqlite, None, "main", "o'rders");
    assert!(
        meta.contains("pragma_table_info('o''rders', 'main')"),
        "{meta}"
    );
    let meta = table_metadata_sql(DbEngine::DuckDb, None, "main", "orders");
    assert!(meta.contains("information_schema.columns"), "{meta}");
}

#[test]
fn file_engines_write_bytes_in_their_own_hex_form() {
    let b = crate::data::CellValue::Binary(vec![0, 255]);
    assert_eq!(sql_literal(DbEngine::DuckDb, &b), "from_hex('00ff')");
    assert_eq!(sql_literal(DbEngine::Sqlite, &b), "X'00ff'");
}

#[test]
fn time_and_duration_literals_per_engine() {
    let h = 3_600_000_000_000i64;
    let t = CellValue::Time(14 * h + h / 2);
    let d = CellValue::Duration(-(30 * h));
    assert_eq!(sql_literal(DbEngine::Postgres, &t), "TIME '14:30:00'");
    // Days kept apart from the time, as the Postgres reader requires.
    assert_eq!(
        sql_literal(DbEngine::Postgres, &d),
        "INTERVAL '-1 day -06:00:00'"
    );
    assert_eq!(
        sql_literal(DbEngine::DuckDb, &d),
        "INTERVAL '-1 day -06:00:00'"
    );
    assert_eq!(sql_literal(DbEngine::MySql, &d), "'-30:00:00'");
    assert_eq!(sql_literal(DbEngine::MySql, &t), "'14:30:00'");
    assert_eq!(
        sql_literal(DbEngine::Oracle, &d),
        "INTERVAL '-1 06:00:00' DAY(9) TO SECOND(9)"
    );
    assert_eq!(sql_literal(DbEngine::Oracle, &t), "'14:30:00'");
    for e in [DbEngine::Databricks, DbEngine::Exasol, DbEngine::BigQuery] {
        assert_eq!(
            sql_literal(e, &d),
            "INTERVAL '-1 06:00:00' DAY TO SECOND",
            "{e:?}"
        );
    }
    assert_eq!(sql_literal(DbEngine::Databricks, &t), "'14:30:00'");
    assert_eq!(sql_literal(DbEngine::Exasol, &t), "'14:30:00'");
    assert_eq!(sql_literal(DbEngine::Mssql, &t), "'14:30:00'");
    for e in [
        DbEngine::Mssql,
        DbEngine::Snowflake,
        DbEngine::ClickHouse,
        DbEngine::Trino,
        DbEngine::Athena,
        DbEngine::Sqlite,
        DbEngine::Redshift,
    ] {
        assert_eq!(sql_literal(e, &d), "'-30:00:00'", "{e:?}: text column");
    }
    for e in [
        DbEngine::Snowflake,
        DbEngine::Trino,
        DbEngine::Athena,
        DbEngine::BigQuery,
        DbEngine::Redshift,
    ] {
        assert_eq!(sql_literal(e, &t), "TIME '14:30:00'", "{e:?}");
    }
    // Sub-second parts and a 1+ day interval survive.
    let long = CellValue::Duration(26 * h + 500_000_000);
    assert_eq!(
        sql_literal(DbEngine::Oracle, &long),
        "INTERVAL '1 02:00:00.5' DAY(9) TO SECOND(9)"
    );
}

#[test]
fn redshift_has_no_interval_column() {
    let ddl = |e, t| crate::data::schema_export::sql::column_type_sql(live_dialect_for(e), t);
    assert_eq!(ddl(DbEngine::Redshift, "Duration(µs)"), "VARCHAR(64)");
    assert_eq!(ddl(DbEngine::Redshift, "Time64(µs)"), "TIME");
    assert_eq!(ddl(DbEngine::Postgres, "Duration(µs)"), "INTERVAL");
    assert_eq!(ddl(DbEngine::DuckDb, "Duration(µs)"), "INTERVAL");
}

#[test]
fn a_date_or_time_is_typed_for_the_engines_that_refuse_text() {
    use crate::data::CellValue;
    let (d, t) = (
        CellValue::Date("2026-01-02".into()),
        CellValue::DateTime("2026-01-02 10:00:00.5".into()),
    );
    for e in [
        DbEngine::Oracle,
        DbEngine::Trino,
        DbEngine::Athena,
        DbEngine::Databricks,
    ] {
        assert_eq!(sql_literal(e, &d), "DATE '2026-01-02'", "{e:?}");
        assert_eq!(
            sql_literal(e, &t),
            "TIMESTAMP '2026-01-02 10:00:00.5'",
            "{e:?}"
        );
    }
    // The rest read the text, in a text column too.
    assert_eq!(sql_literal(DbEngine::Postgres, &d), "'2026-01-02'");
    assert_eq!(sql_literal(DbEngine::MySql, &t), "'2026-01-02 10:00:00.5'");
}

#[test]
fn a_float_too_long_to_write_out_takes_an_exponent() {
    use crate::data::CellValue;
    let lit = |f: f64| sql_literal(DbEngine::Trino, &CellValue::Float(f));
    assert_eq!(lit(1.5), "1.5");
    assert_eq!(lit(0.30000000000000004), "0.30000000000000004");
    assert_eq!(lit(1e20), "100000000000000000000", "still under 38 digits");
    assert_eq!(lit(1e50), "1e50");
    assert_eq!(lit(-2.5e300), "-2.5e300");
    assert_eq!(lit(1e-50), "1e-50");
    assert_eq!(lit(f64::NAN), "NULL");
    // What was written reads back as the same number.
    for f in [1e50, -2.5e300, 1e-50, f64::MAX, f64::MIN_POSITIVE] {
        assert_eq!(lit(f).parse::<f64>().unwrap(), f);
    }
}

fn inserts(engine: DbEngine, rows: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for_each_insert(
        engine,
        "\"S\".\"T\"",
        "\"A\", \"B\"",
        rows.iter().cloned(),
        |statement| {
            out.push(statement.to_string());
            Ok(())
        },
    )
    .unwrap();
    out
}

#[test]
fn an_oracle_insert_stays_within_one_packet_and_loses_no_row() {
    let rows: Vec<String> = (0..2_000).map(|i| format!("({i}, 'row {i:04}')")).collect();
    let statements = inserts(DbEngine::Oracle, &rows);
    assert!(statements.len() > 1);
    for s in &statements {
        assert!(s.len() <= 8_000, "{} bytes", s.len());
        assert!(s.starts_with("INSERT ALL ") && s.ends_with(" SELECT * FROM dual"));
    }
    let all = statements.concat();
    for row in &rows {
        assert_eq!(all.matches(&format!("VALUES {row}")).count(), 1, "{row}");
    }

    // A row longer than the limit goes alone, not lost, and the next one follows.
    let huge = format!("(1, '{}')", "x".repeat(9_000));
    let statements = inserts(DbEngine::Oracle, &[huge.clone(), "(2, 'b')".into()]);
    assert_eq!(statements.len(), 2);
    assert!(statements[0].contains(&huge) && statements[1].contains("(2, 'b')"));
}

#[test]
fn other_engines_batch_by_rows_alone() {
    let rows: Vec<String> = (0..1_001)
        .map(|i| format!("({i}, '{}')", "x".repeat(100)))
        .collect();
    let statements = inserts(DbEngine::Postgres, &rows);
    assert_eq!(statements.len(), 3, "500, 500 and the one left");
    assert_eq!(statements[2].matches("(1000, ").count(), 1);
    assert!(
        inserts(DbEngine::Postgres, &[]).is_empty(),
        "no rows, no statement"
    );
}

/// A change stamp is a catalog read with the names as literals, per engine;
/// the engines a library reads live, and those that cannot tell, have none.
#[test]
fn stamp_sql_reads_the_catalog_with_quoted_names() {
    let sf = stamp_sql(DbEngine::Snowflake, Some("DB"), "S'X", "T").unwrap();
    assert!(
        sf.contains("\"DB\".INFORMATION_SCHEMA.TABLES") && sf.contains("'S''X'"),
        "{sf}"
    );
    let dbx = stamp_sql(DbEngine::Databricks, Some("main"), "s", "t").unwrap();
    assert_eq!(dbx, "DESCRIBE HISTORY `main`.`s`.`t` LIMIT 1");
    let bq = stamp_sql(DbEngine::BigQuery, Some("proj"), "ds", "t").unwrap();
    assert!(
        bq.contains("`proj`.`ds`.__TABLES__") && bq.contains("table_id = 't'"),
        "{bq}"
    );
    let ch = stamp_sql(DbEngine::ClickHouse, None, "db", "t").unwrap();
    assert!(
        ch.contains("system.parts") && ch.contains("count() = 0, NULL"),
        "{ch}"
    );
    let ms = stamp_sql(DbEngine::Mssql, None, "dbo", "t").unwrap();
    assert!(
        ms.contains("OBJECT_ID('[dbo].[t]')") && ms.contains("sqlserver_start_time"),
        "{ms}"
    );
    let ex = stamp_sql(DbEngine::Exasol, None, "s", "t").unwrap();
    assert!(
        ex.contains("EXA_ALL_OBJECTS") && ex.contains("UPPER(ROOT_NAME) = UPPER('s')"),
        "{ex}"
    );
    for e in [
        DbEngine::Oracle,
        DbEngine::Trino,
        DbEngine::Athena,
        DbEngine::Postgres,
        DbEngine::Redshift,
        DbEngine::MySql,
        DbEngine::DuckDb,
        DbEngine::Sqlite,
    ] {
        assert_eq!(stamp_sql(e, None, "s", "t"), None, "{e:?}");
    }
}

/// A zoned column's cells are clocks in its zone; a server reads a bare
/// literal as UTC (Postgres is pinned to it), so the moment goes out.
#[test]
fn a_zoned_date_and_time_is_written_as_its_moment() {
    let cell = CellValue::DateTime("2020-07-01 09:35:48".into());
    let zoned = r#"Timestamp(Microsecond, Some("+02:00"))"#;
    assert_eq!(
        sql_literal_in(DbEngine::Postgres, &cell, zoned),
        "'2020-07-01 07:35:48'"
    );
    assert_eq!(
        sql_literal_in(DbEngine::Trino, &cell, zoned),
        "TIMESTAMP '2020-07-01 07:35:48'"
    );
    assert_eq!(
        sql_literal_in(DbEngine::Postgres, &cell, "Timestamp(Microsecond, None)"),
        "'2020-07-01 09:35:48'"
    );
}

/// Exasol has no information_schema, so the generic question answered nothing
/// and every Exasol table opened read-only.
#[test]
fn exasols_key_comes_from_its_own_views() {
    let sql = row_key_sql(DbEngine::Exasol, None, "S", "o'rders");
    assert!(sql.contains("SYS.EXA_ALL_CONSTRAINT_COLUMNS"), "{sql}");
    assert!(sql.contains("c.CONSTRAINT_ENABLED"), "{sql}");
    assert!(sql.contains("'o''rders'"), "{sql}");
    assert!(!sql.contains("information_schema"), "{sql}");
}

/// Exasol takes no leading underscore in an alias, and no OFFSET without an
/// ORDER BY.
#[test]
fn exasols_page_has_an_order() {
    assert_eq!(
        paged_sql(DbEngine::Exasol, "SELECT 1", 5, 10),
        "SELECT * FROM (SELECT 1) AS octa_page ORDER BY NULL LIMIT 5 OFFSET 10"
    );
}
