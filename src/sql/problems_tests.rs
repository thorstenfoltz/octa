//! The two problem finders: DuckDB's parser for local runs, the dialect-free
//! checks for servers.

use super::*;

fn at(sql: &str, p: &Problem) -> String {
    sql[p.at.clone()].to_string()
}

#[test]
fn duckdb_finds_two_commas_at_the_second_one() {
    let sql = "SELECT a,, b FROM t";
    let p = duckdb_problem(sql).expect("a problem");
    assert_eq!(p.at, 9..10);
    assert!(p.message.contains("syntax error"), "{}", p.message);
}

#[test]
fn duckdb_counts_bytes_not_chars() {
    // `ä` is two bytes: the range must still land on the second comma.
    let sql = "SELECT 'ää',, 1";
    let p = duckdb_problem(sql).expect("a problem");
    assert_eq!(at(sql, &p), ",");
}

#[test]
fn duckdb_marks_the_whole_word_it_stopped_at() {
    let sql = "SELECT a FROM";
    let p = duckdb_problem(sql).expect("a problem");
    assert_eq!(at(sql, &p), "FROM");
}

#[test]
fn valid_duckdb_is_left_alone() {
    // Anything but SELECT comes back "not implemented", which is not a
    // problem: it parsed. DuckDB's own syntax (trailing comma, FROM first,
    // PIVOT) is valid here.
    for sql in [
        "SELECT a, b FROM data",
        "SELECT a, FROM data",
        "FROM data SELECT a",
        "INSERT INTO t VALUES (1, 2)",
        "CREATE TABLE x (a INT, b INT)",
        "PIVOT data ON a USING sum(b)",
        "SELECT 1; SELECT 2",
        "-- only a comment",
        "",
    ] {
        assert_eq!(duckdb_problem(sql), None, "{sql}");
    }
}

#[test]
fn an_unclosed_string_points_at_its_quote() {
    let sql = "SELECT 'abc";
    let p = duckdb_problem(sql).expect("a problem");
    assert_eq!(p.at.start, 7);
}

#[test]
fn the_line_counts_from_one() {
    let sql = "SELECT a,\n  b,,\nFROM t";
    let p = duckdb_problem(sql).expect("a problem");
    assert_eq!(p.line(sql), 2);
}

#[test]
fn simple_checks_find_two_commas_across_blanks_and_comments() {
    let sql = "SELECT a, -- first\n  , b FROM t";
    let found = simple_problems(sql, false);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].at.start, sql.rfind(',').unwrap());
}

#[test]
fn simple_checks_judge_nothing_inside_quotes() {
    for sql in [
        "SELECT ',,' FROM t",
        "SELECT \"a,,b\" FROM t",
        "SELECT `a,,b` FROM t",
        "SELECT [a,,b] FROM t",
        "SELECT 'it''s (' FROM t",
        "SELECT $$ ( ,, $$",
        "SELECT $body$ ( ' $body$",
        "SELECT $1, $2 FROM t",
        "SELECT a /* ( ,, ' */ FROM t",
        "SELECT a -- ( ,, '\nFROM t",
    ] {
        assert_eq!(simple_problems(sql, false), [], "{sql}");
    }
}

#[test]
fn simple_checks_find_brackets_and_unclosed_text() {
    let keys = |sql: &str| -> Vec<usize> {
        simple_problems(sql, false)
            .into_iter()
            .map(|p| p.at.start)
            .collect()
    };
    assert_eq!(keys("SELECT (a FROM t"), [7]);
    assert_eq!(keys("SELECT a) FROM t"), [8]);
    assert_eq!(keys("SELECT 'abc FROM t"), [7]);
    assert_eq!(keys("SELECT a /* FROM t"), [9]);
}

#[test]
fn backslash_escapes_follow_the_engine() {
    // Databricks reads `\'` as a quote inside the string; Postgres reads the
    // backslash as a character, so there the same text closes early and the
    // last quote is left open.
    let sql = r"SELECT 'it\'s' FROM t";
    assert_eq!(simple_problems(sql, true), []);
    assert_eq!(simple_problems(sql, false).len(), 1);
    // ...and a Postgres path ending in a backslash is one whole string.
    assert_eq!(simple_problems(r"SELECT 'C:\' FROM t", false), []);
}

#[test]
fn a_server_never_meets_duckdbs_grammar() {
    // T-SQL's TOP is no DuckDB, and Databricks SQL gets the simple checks.
    assert_eq!(
        Finder::for_target(Some(DbEngine::Mssql)).find("SELECT TOP 5 * FROM t"),
        []
    );
    assert_eq!(
        Finder::for_target(Some(DbEngine::Databricks)),
        Finder::Simple {
            backslash_escapes: true
        }
    );
    assert_eq!(Finder::for_target(None), Finder::DuckDb);
    assert_eq!(Finder::for_target(Some(DbEngine::DuckDb)), Finder::DuckDb);
}

#[test]
fn a_mongodb_target_is_marked_by_octas_own_reader() {
    let finder = Finder::for_target(Some(crate::db::DbEngine::MongoDb));
    assert_eq!(finder, Finder::MongoShell);
    assert!(
        finder
            .find("db.orders.find({ name: 'it\\'s' })\n\ndb.b.find()")
            .is_empty()
    );
    let text = "db.orders.find({ total: { $gt: 1 }, })\ndb.orders.updateOne({}, {})";
    let marks = finder.find(text);
    assert_eq!(marks.len(), 1);
    assert!(
        marks[0].at.start >= text.find("updateOne").unwrap(),
        "{:?}",
        marks[0]
    );
    assert!(
        marks[0].message.contains("updateOne"),
        "{}",
        marks[0].message
    );
}

/// A thread that checked a query and then used another DuckDB database ends
/// cleanly. A parser owned by the thread closed while it ended, after DuckDB's
/// own per-thread state was gone, and took the whole process down.
#[test]
fn a_thread_that_checked_a_query_ends_cleanly() {
    for _ in 0..50 {
        std::thread::spawn(|| {
            assert!(duckdb_problem("SELECT 1,, 2").is_some());
            let other = duckdb::Connection::open_in_memory().unwrap();
            other.execute_batch("CREATE TABLE t AS SELECT 1").unwrap();
        })
        .join()
        .unwrap();
    }
}
