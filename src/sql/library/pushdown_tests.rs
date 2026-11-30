use super::*;

fn tree(sql: &str) -> Tree {
    let c = duckdb::Connection::open_in_memory().unwrap();
    Tree::parse(&c, sql).unwrap_or_else(|| panic!("no tree for {sql}"))
}

fn of(sql: &str, written: &[&str]) -> Need {
    let w: Vec<String> = written.iter().map(|s| s.to_string()).collect();
    need(&tree(sql), &w)
}

fn cols(n: &Need) -> Vec<&str> {
    n.columns
        .as_ref()
        .unwrap()
        .iter()
        .map(String::as_str)
        .collect()
}

#[test]
fn only_a_select_has_a_tree() {
    let c = duckdb::Connection::open_in_memory().unwrap();
    assert!(Tree::parse(&c, "SELECT 1").is_some());
    assert!(Tree::parse(&c, "SELECT 1; SELECT 2").is_none());
    assert!(Tree::parse(&c, "SELEC 1").is_none());
}

#[test]
fn the_columns_are_every_name_the_statement_mentions() {
    let n = of(
        "SELECT a.x, b.y FROM lib.t a JOIN other b ON a.id = b.id WHERE a.z > 5",
        &["lib", "t"],
    );
    for c in ["x", "id", "z"] {
        assert!(cols(&n).contains(&c), "{c}: {n:?}");
    }
    // In a CTE and a subquery too.
    let n = of(
        "WITH c AS (SELECT q FROM lib.t) SELECT * FROM c WHERE q IN (SELECT r FROM lib.t)",
        &["lib", "t"],
    );
    assert!(cols(&n).contains(&"q") && cols(&n).contains(&"r"), "{n:?}");
}

#[test]
fn a_star_or_the_row_as_a_value_takes_every_column() {
    assert_eq!(of("SELECT * FROM lib.t", &["lib", "t"]).columns, None);
    assert_eq!(of("SELECT t.* FROM lib.t", &["lib", "t"]).columns, None);
    assert_eq!(
        of(
            "SELECT x FROM lib.t AS t2, (SELECT * FROM lib.t) s",
            &["lib", "t"]
        )
        .columns,
        None
    );
    assert_eq!(
        of(
            "SELECT x FROM lib.t AS r WHERE r IS NOT NULL",
            &["lib", "t"]
        )
        .columns,
        None
    );
    // A star over something else leaves the table's columns alone.
    let n = of(
        "SELECT o.* FROM lib.t a JOIN other o ON a.id = o.id",
        &["lib", "t"],
    );
    assert!(n.columns.is_some(), "{n:?}");
}

#[test]
fn conditions_on_the_table_alone_go_along() {
    let n = of(
        "SELECT x FROM lib.t WHERE x > 5 AND name = 'a''b' AND k IN (1, 2) AND v BETWEEN 1 AND 3 \
         AND s LIKE 'ab%' AND d IS NOT NULL AND x + 1 > 2",
        &["lib", "t"],
    );
    let sql: Vec<String> = n
        .conditions
        .iter()
        .map(|c| c.sql(DbEngine::Postgres, c.column()))
        .collect();
    assert_eq!(
        sql,
        [
            "\"x\" > 5",
            "\"name\" = 'a''b'",
            "\"k\" IN (1, 2)",
            "\"v\" BETWEEN 1 AND 3",
            "\"s\" LIKE 'ab%'",
            "\"d\" IS NOT NULL"
        ],
        "{n:?}"
    );
}

#[test]
fn text_is_only_compared_for_equality() {
    for sql in [
        "SELECT x FROM lib.t WHERE name > 'm'",
        "SELECT x FROM lib.t WHERE name <> 'm'",
        "SELECT x FROM lib.t WHERE s LIKE 'a\\%'",
        "SELECT x FROM lib.t WHERE name BETWEEN 'a' AND 'm'",
    ] {
        assert!(of(sql, &["lib", "t"]).conditions.is_empty(), "{sql}");
    }
    // A number written on the left turns round.
    let n = of("SELECT x FROM lib.t WHERE 5 < x", &["lib", "t"]);
    assert_eq!(n.conditions[0].sql(DbEngine::Postgres, "x"), "\"x\" > 5");
}

#[test]
fn another_tables_condition_and_an_outer_joins_is_null_stay_local() {
    let n = of(
        "SELECT a.x FROM lib.t a JOIN other o ON a.id = o.id WHERE o.y = 1 AND a.x = 2 AND y = 3",
        &["lib", "t"],
    );
    assert_eq!(n.conditions.len(), 1, "{n:?}");
    let n = of(
        "SELECT a.x FROM other o LEFT JOIN lib.t a ON a.id = o.id WHERE a.x IS NULL AND a.y = 1",
        &["lib", "t"],
    );
    assert_eq!(n.conditions.len(), 1, "only a.y: {n:?}");
    assert_eq!(n.conditions[0].column(), "y");
}

#[test]
fn a_table_read_twice_gets_no_conditions_and_no_limit() {
    let n = of(
        "SELECT x FROM lib.t WHERE x = 1 UNION ALL SELECT x FROM lib.t WHERE x = 2",
        &["lib", "t"],
    );
    assert!(n.conditions.is_empty() && n.limit.is_none(), "{n:?}");
}

#[test]
fn a_plain_read_sends_its_limit() {
    assert_eq!(
        of("SELECT x FROM lib.t WHERE x > 1 LIMIT 10", &["lib", "t"]).limit,
        Some(10)
    );
    assert_eq!(
        of("SELECT x FROM lib.t LIMIT 10 OFFSET 5", &["lib", "t"]).limit,
        Some(15)
    );
    for sql in [
        "SELECT x FROM lib.t ORDER BY x LIMIT 10",
        "SELECT DISTINCT x FROM lib.t LIMIT 10",
        "SELECT count(*) FROM lib.t LIMIT 10",
        "SELECT x FROM lib.t WHERE x + 1 > 2 LIMIT 10",
        "SELECT x FROM lib.t a JOIN other o ON a.x = o.x LIMIT 10",
        "SELECT * FROM (SELECT x FROM lib.t LIMIT 10)",
    ] {
        assert_eq!(of(sql, &["lib", "t"]).limit, None, "{sql}");
    }
}

#[test]
fn the_fetch_statement_is_spelled_per_engine() {
    let cols = vec!["Id".to_string(), "name".to_string()];
    assert_eq!(
        select_sql(
            DbEngine::Mssql,
            "[dbo].[t]",
            Some(&cols),
            &["[Id] > 1".into()],
            Some(5)
        ),
        "SELECT TOP 5 [Id], [name] FROM [dbo].[t] WHERE [Id] > 1"
    );
    assert_eq!(
        select_sql(DbEngine::Oracle, "\"T\"", None, &[], Some(5)),
        "SELECT * FROM \"T\" FETCH FIRST 5 ROWS ONLY"
    );
    assert_eq!(
        select_sql(DbEngine::Snowflake, "\"T\"", None, &[], None),
        "SELECT * FROM \"T\""
    );
}

#[test]
fn a_star_in_a_join_condition_subquery_is_seen() {
    let n = of(
        "SELECT o.k FROM other o JOIN x ON o.k IN (SELECT * FROM lib.t)",
        &["lib", "t"],
    );
    assert_eq!(n.columns, None, "{n:?}");
    let n = of(
        "WITH c AS (SELECT id FROM lib.t WHERE v > 2) SELECT * FROM c",
        &["lib", "t"],
    );
    assert_eq!(n.conditions.len(), 1, "a CTE body is read: {n:?}");
}
