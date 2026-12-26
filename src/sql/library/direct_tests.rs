use super::*;
use crate::sql::library::pushdown::{Tree, need};

const MB: u64 = 1024 * 1024;

fn object(key: &str, size: Option<u64>) -> ObjectEntry {
    ObjectEntry {
        key: key.into(),
        name: key.rsplit('/').next().unwrap_or_default().into(),
        is_prefix: false,
        size,
        modified: None,
        etag: Some("a".into()),
        version: None,
    }
}

fn need_of(sql: &str) -> Need {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    need(
        &Tree::parse(&conn, sql).expect("a SELECT"),
        &["lake".into(), "orders".into()],
    )
}

#[test]
fn only_a_query_that_needs_a_part_is_read_in_the_bucket() {
    assert!(wants_part(&need_of("SELECT id FROM lake.orders")));
    assert!(wants_part(&need_of("SELECT count(*) FROM lake.orders")));
    assert!(wants_part(&need_of("SELECT * FROM lake.orders LIMIT 10")));
    assert!(wants_part(&need_of(
        "SELECT * FROM lake.orders WHERE id = 3"
    )));
    assert!(!wants_part(&need_of("SELECT * FROM lake.orders")));
    // Another table's query says nothing about this one.
    assert!(!wants_part(&need_of("SELECT id FROM lake.other")));
}

#[test]
fn only_large_plain_parquet_with_known_sizes_counts() {
    let big = object("t/a.parquet", Some(40 * MB));
    let other = object("t/b.parquet", Some(30 * MB));
    assert!(!large_parquet(&[&big], 64 * MB));
    // The files of one table count together.
    assert!(large_parquet(&[&big, &other], 64 * MB));
    for (key, size) in [
        ("t/c.csv", Some(500 * MB)),
        ("t/c.parquet.gz", Some(500 * MB)),
        ("t/c.parquet", None),
        ("t/part-*.parquet", Some(500 * MB)),
        ("t/a?b.parquet", Some(500 * MB)),
        ("t/[a].parquet", Some(500 * MB)),
        ("t/a%20b.parquet", Some(500 * MB)),
    ] {
        let odd = object(key, size);
        assert!(!large_parquet(&[&big, &odd], 64 * MB), "{key}");
    }
    assert!(!large_parquet(&[], 0));
}

fn columns(names: &[&str]) -> Option<std::collections::BTreeSet<String>> {
    Some(names.iter().map(|n| n.to_string()).collect())
}

#[test]
fn counting_rows_reads_no_column_and_its_copy_serves_no_other_query() {
    let all = ["id".to_string(), "name".to_string()];
    let stand_in = Request {
        columns: columns(&["id"]),
        ..Default::default()
    };
    let (request, select) = request_for(
        stand_in,
        "SELECT \"id\" FROM main.lake".into(),
        &need_of("SELECT count(*) FROM lake.orders"),
        &all,
    )
    .unwrap();
    assert_eq!(select, "SELECT NULL AS octa_row FROM main.lake");
    let reads_id = Request {
        columns: columns(&["id"]),
        ..Default::default()
    };
    assert!(!crate::sql::library::cache::covers(
        &request, false, &reads_id
    ));
    assert!(crate::sql::library::cache::covers(
        &request, false, &request
    ));
}

#[test]
fn a_query_of_every_column_is_downloaded() {
    let all = ["Id".to_string(), "name".to_string()];
    let ask = |request: Request, sql: &str| request_for(request, "S".into(), &need_of(sql), &all);
    let both = Request {
        columns: columns(&["Id", "name"]),
        ..Default::default()
    };
    assert!(ask(both.clone(), "SELECT id, name FROM lake.orders").is_none());
    assert!(ask(Request::default(), "SELECT * FROM lake.orders").is_none());
    // A column spelled another way is still the column.
    let one = Request {
        columns: columns(&["Id"]),
        ..Default::default()
    };
    assert_eq!(
        ask(one, "SELECT id FROM lake.orders").unwrap().1,
        "S",
        "not taken for count(*)"
    );
    let few = Request {
        limit: Some(5),
        ..both
    };
    assert!(ask(few, "SELECT id, name FROM lake.orders LIMIT 5").is_some());
}

#[test]
fn the_stamp_follows_every_object() {
    let of = |v: &[(&'static str, Option<&str>)]| {
        stamp_of(v.iter().map(|(k, s)| (*k, s.map(str::to_string))))
    };
    let base = of(&[("a", Some("1")), ("b", Some("2"))]);
    assert!(base.is_some());
    assert_eq!(base, of(&[("a", Some("1")), ("b", Some("2"))]));
    assert_ne!(base, of(&[("a", Some("1")), ("b", Some("3"))]));
    assert_ne!(base, of(&[("a", Some("1"))]));
    assert_eq!(of(&[("a", Some("1")), ("b", None)]), None);
}

#[test]
fn only_a_small_plain_limit_reads_block_by_block() {
    let limit = |n| Request {
        limit: Some(n),
        ..Default::default()
    };
    assert!(first_rows_only(&limit(10)));
    assert!(!first_rows_only(&limit(5_000_000)));
    assert!(!first_rows_only(&Request::default()));
    assert!(!first_rows_only(&Request {
        conditions: ["\"id\" = 3".to_string()].into(),
        ..limit(10)
    }));
}
