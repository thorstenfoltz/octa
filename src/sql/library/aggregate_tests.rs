use super::*;

fn cols(spec: &[(&str, Class)]) -> Vec<Column> {
    spec.iter()
        .map(|(name, class)| Column {
            name: name.to_string(),
            class: *class,
        })
        .collect()
}

/// `region` text, `amount` whole numbers, `price` decimals, `day` dates,
/// `code` fixed-width text.
fn orders() -> Vec<Column> {
    cols(&[
        ("region", Class::Text),
        ("amount", Class::Int),
        ("price", Class::Decimal),
        ("day", Class::Temporal),
        ("code", Class::Char),
    ])
}

/// What `engine` is sent for each SELECT of `sql` over `wh.orders`.
fn sent(engine: DbEngine, sql: &str) -> Vec<String> {
    let conn = Connection::open_in_memory().unwrap();
    let tree = Tree::parse(&conn, sql).unwrap();
    let defaults = Defaults {
        descending: false,
        null_order: "NULLS_LAST".into(),
    };
    units(
        &tree,
        &["wh".into(), "orders".into()],
        engine,
        "S.ORDERS",
        &orders(),
        &scalar_functions(&conn),
        &defaults,
    )
    .into_iter()
    .map(|u| u.sql)
    .collect()
}

#[test]
fn every_engines_type_names_fall_into_a_class() {
    for (declared, class) in [
        ("integer", Class::Int),
        ("BIGINT", Class::Int),
        ("Nullable(UInt64)", Class::Int),
        ("INT64", Class::Int),
        ("NUMBER", Class::Decimal),
        ("decimal(10,2)", Class::Decimal),
        ("DECIMAL(18,0)", Class::Decimal),
        ("money", Class::Decimal),
        ("BIGNUMERIC", Class::Decimal),
        ("double precision", Class::Float),
        ("Float64", Class::Float),
        ("BINARY_DOUBLE", Class::Float),
        ("real", Class::Float),
        ("TIMESTAMP_NTZ", Class::Temporal),
        ("timestamp(6) with time zone", Class::Temporal),
        ("DateTime64(3)", Class::Temporal),
        ("datetime2", Class::Temporal),
        ("date", Class::Temporal),
        ("BOOLEAN", Class::Bool),
        ("bool", Class::Bool),
        ("character varying", Class::Text),
        ("VARCHAR(100) UTF8", Class::Text),
        ("VARCHAR2", Class::Text),
        ("nvarchar", Class::Text),
        ("STRING", Class::Text),
        ("LowCardinality(Nullable(String))", Class::Text),
        ("TEXT", Class::Text),
        ("char", Class::Char),
        ("character", Class::Char),
        ("CHAR(1) ASCII", Class::Char),
        ("FixedString(3)", Class::Char),
        ("uniqueidentifier", Class::Other),
        ("bit", Class::Other),
        ("interval", Class::Other),
        ("point", Class::Other),
        ("USER-DEFINED", Class::Other),
        ("Enum8('a' = 1)", Class::Other),
        ("", Class::Other),
    ] {
        assert_eq!(class_of(declared), class, "{declared}");
    }
}

#[test]
fn a_grouped_select_is_one_server_statement_in_each_dialect() {
    let sql = "SELECT region, count(*) AS n, sum(amount), avg(price) \
               FROM wh.orders WHERE amount > 5 GROUP BY region ORDER BY n DESC LIMIT 3";
    let q = |e: DbEngine, s: &str| e.quote_ident(s);
    let e = DbEngine::Snowflake;
    assert_eq!(
        sent(e, sql),
        [format!(
            "SELECT {r} AS octa_k0, COUNT(*) AS octa_a0, SUM({a}) AS octa_a1, \
             AVG({p}) AS octa_a2 FROM S.ORDERS WHERE {a} > 5 GROUP BY {r} \
             ORDER BY CASE WHEN COUNT(*) IS NULL THEN 1 ELSE 0 END, COUNT(*) DESC LIMIT 3",
            r = q(e, "region"),
            a = q(e, "amount"),
            p = as_float(e, &q(e, "price")),
        )]
    );
    let e = DbEngine::Oracle;
    assert!(sent(e, sql)[0].ends_with(" DESC FETCH FIRST 3 ROWS ONLY"));
    let e = DbEngine::ClickHouse;
    let ch = &sent(e, sql)[0];
    assert!(
        ch.contains(&format!("sumOrNull({})", q(e, "amount"))),
        "{ch}"
    );
    assert!(ch.contains("avgOrNull("), "{ch}");
    // SQL Server: no text key, but a whole number one, TOP, COUNT_BIG and a
    // sum that cannot overflow an int.
    let e = DbEngine::Mssql;
    assert!(sent(e, sql).is_empty());
    let by_amount = "SELECT amount, count(*), sum(amount) FROM wh.orders \
                     GROUP BY amount ORDER BY amount LIMIT 2";
    assert_eq!(
        sent(e, by_amount),
        [format!(
            "SELECT TOP 2 {a} AS octa_k0, COUNT_BIG(*) AS octa_a0, \
             SUM(CAST({a} AS BIGINT)) AS octa_a1 FROM S.ORDERS GROUP BY {a} \
             ORDER BY CASE WHEN {a} IS NULL THEN 1 ELSE 0 END, {a} ASC",
            a = q(e, "amount"),
        )]
    );
}

#[test]
fn text_is_grouped_and_matched_but_never_ordered_or_compared_on_sql_server() {
    let e = DbEngine::Snowflake;
    // A text order cannot go, so neither can the limit; the grouping can.
    let one = sent(
        e,
        "SELECT region, count(*) FROM wh.orders GROUP BY region ORDER BY region LIMIT 1",
    );
    assert!(
        !one[0].contains(" ORDER BY ") && !one[0].contains(" LIMIT "),
        "{one:?}"
    );
    // `ORDER BY 2` is the count: that order goes.
    let two = sent(
        e,
        "SELECT region, count(*) FROM wh.orders GROUP BY region ORDER BY 2 DESC LIMIT 1",
    );
    assert!(two[0].ends_with("COUNT(*) DESC LIMIT 1"), "{two:?}");
    assert!(sent(e, "SELECT min(region) FROM wh.orders").is_empty());
    assert_eq!(
        sent(
            e,
            "SELECT count(DISTINCT region) FROM wh.orders WHERE region LIKE 'N%'"
        )
        .len(),
        1
    );
    // Fixed-width text groups, but a comparison pads on some servers.
    assert_eq!(
        sent(e, "SELECT code, count(*) FROM wh.orders GROUP BY code").len(),
        1
    );
    assert!(sent(e, "SELECT count(*) FROM wh.orders WHERE code = 'A'").is_empty());
    let e = DbEngine::Mssql;
    for sql in [
        "SELECT count(DISTINCT region) FROM wh.orders",
        "SELECT count(*) FROM wh.orders WHERE region = 'N'",
        "SELECT code, count(*) FROM wh.orders GROUP BY code",
    ] {
        assert!(sent(e, sql).is_empty(), "{sql}");
    }
    assert_eq!(sent(e, "SELECT count(region) FROM wh.orders").len(), 1);
}

#[test]
fn a_limit_waits_for_having_and_nulls_go_where_duckdb_puts_them() {
    let e = DbEngine::Trino;
    let having = sent(
        e,
        "SELECT amount, count(*) FROM wh.orders GROUP BY amount HAVING count(*) > 1 \
         ORDER BY amount LIMIT 2",
    );
    assert!(!having[0].contains("LIMIT"), "{having:?}");
    let first = sent(
        e,
        "SELECT day, max(price) FROM wh.orders GROUP BY day ORDER BY day DESC NULLS FIRST LIMIT 5",
    );
    let d = e.quote_ident("day");
    assert!(
        first[0].ends_with(&format!(
            "ORDER BY CASE WHEN {d} IS NULL THEN 0 ELSE 1 END, {d} DESC LIMIT 5"
        )),
        "{first:?}"
    );
}

#[test]
fn only_a_select_that_only_groups_and_counts_one_table_goes() {
    let e = DbEngine::Snowflake;
    for sql in [
        // An aggregate of DuckDB's own, and a call the server may not have.
        "SELECT region, median(amount) FROM wh.orders GROUP BY region",
        "SELECT region, count(*) FROM wh.orders WHERE upper(region) = 'N' GROUP BY region",
        // A plain read, and a select that is not grouped by a column.
        "SELECT amount FROM wh.orders",
        "SELECT year(day), count(*) FROM wh.orders GROUP BY year(day)",
        // An output alias that is also a column, and a correlated subquery.
        "SELECT region AS amount, count(*) FROM wh.orders GROUP BY region",
        "SELECT count(*) FROM wh.orders WHERE amount > (SELECT 1)",
        "SELECT sum(price) FILTER (WHERE amount > 1) FROM wh.orders",
        "SELECT region, count(*) FROM wh.orders GROUP BY ROLLUP (region)",
        "SELECT region, count(*) FROM wh.orders GROUP BY ALL",
        "SELECT * FROM wh.orders GROUP BY region",
    ] {
        assert!(sent(e, sql).is_empty(), "{sql}");
    }
    // Every SELECT of the statement counts, the table read elsewhere too.
    assert_eq!(
        sent(
            e,
            "WITH a AS (SELECT region, sum(amount) s FROM wh.orders GROUP BY region) \
             SELECT * FROM a WHERE s > (SELECT avg(amount) FROM wh.orders)"
        )
        .len(),
        2
    );
}
