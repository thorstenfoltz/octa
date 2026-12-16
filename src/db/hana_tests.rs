use super::*;

#[test]
fn a_select_without_from_reads_dummy() {
    assert_eq!(with_from("SELECT 1"), "SELECT 1 FROM DUMMY");
    assert_eq!(with_from("select 1 as one;"), "select 1 as one FROM DUMMY");
    assert_eq!(with_from("SELECT a FROM t"), "SELECT a FROM t");
    assert_eq!(
        with_from("INSERT INTO t VALUES (1)"),
        "INSERT INTO t VALUES (1)"
    );
}

#[test]
fn hana_times_read_as_octas_cells() {
    assert_eq!(
        datetime_cell("2024-01-02T03:04:05.1234567"),
        CellValue::DateTime("2024-01-02 03:04:05.1234567".into())
    );
    assert_eq!(
        datetime_cell("2024-01-02T03:04:05.0000000"),
        CellValue::DateTime("2024-01-02 03:04:05".into())
    );
    assert_eq!(
        arrow_type(TypeId::DECIMAL),
        crate::data::decimal::SERVER_DECIMAL
    );
    assert_eq!(arrow_type(TypeId::NVARCHAR), "Utf8");
    assert_eq!(arrow_type(TypeId::DAYDATE), "Date32");
}

/// HANA has no multi-row VALUES: one SELECT per row from DUMMY.
#[test]
fn many_rows_go_in_one_insert_select() {
    let sql = crate::db::sql_builders::insert_rows_sql(
        DbEngine::Hana,
        "\"S\".\"T\"",
        "\"a\", \"b\"",
        &["(1, 'x')".to_string(), "(2, 'it''s')".to_string()],
    );
    assert_eq!(
        sql,
        "INSERT INTO \"S\".\"T\" (\"a\", \"b\") SELECT 1, 'x' FROM DUMMY \
         UNION ALL SELECT 2, 'it''s' FROM DUMMY"
    );
}

#[test]
fn the_catalog_answers_in_the_shapes_octa_reads() {
    let key = crate::db::row_key_sql(DbEngine::Hana, None, "S", "o'rders");
    assert!(
        key.contains("SYS.CONSTRAINTS") && key.contains("'o''rders'"),
        "{key}"
    );
    let meta = crate::db::table_metadata_sql(DbEngine::Hana, None, "S", "T");
    assert!(meta.contains("SYS.TABLE_COLUMNS"), "{meta}");
    let drop = crate::db::sql_builders::drop_if_exists_sql(DbEngine::Hana, "\"S\".\"T\"");
    assert!(drop.contains("SQL_ERROR_CODE 259"), "{drop}");
    assert_eq!(
        crate::db::kill_sql(DbEngine::Hana, "300123"),
        Some("ALTER SYSTEM CANCEL SESSION '300123'".to_string())
    );
}
