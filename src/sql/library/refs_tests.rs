use super::*;

fn r(library: &str, parts: &[&str]) -> LibraryRef {
    LibraryRef {
        library: library.into(),
        parts: parts.iter().map(|p| p.to_string()).collect(),
    }
}

const NAMES: &[(&str, Shape)] = &[
    ("sales", Shape::Two),
    ("lake", Shape::Three),
    ("big_orders", Shape::Bare),
];

#[test]
fn dotted_names_whose_first_part_is_a_library_are_found_once_each() {
    let sql = "SELECT o.id FROM sales.orders o JOIN lake.raw.events e ON e.id = o.id \
               JOIN sales.orders o2 USING (id)";
    assert_eq!(
        find(sql, NAMES),
        [r("sales", &["orders"]), r("lake", &["raw", "events"])]
    );
}

#[test]
fn a_bare_library_is_found_by_its_name_and_case_does_not_count() {
    assert_eq!(
        find("select * from BIG_ORDERS", NAMES),
        [r("big_orders", &[])]
    );
    assert_eq!(
        find("SELECT * FROM Sales.Orders", NAMES),
        [r("sales", &["Orders"])]
    );
}

#[test]
fn quoted_parts_are_read_as_names() {
    assert_eq!(
        find(
            r#"SELECT * FROM sales."Odd ""Table""" JOIN "lake".x USING (a)"#,
            NAMES
        ),
        [r("sales", &["Odd \"Table\""]), r("lake", &["x"])]
    );
}

#[test]
fn strings_comments_and_dollar_text_name_nothing() {
    let sql = "SELECT 'sales.orders', E'it\\'s lake.x', $$big_orders$$, $t$ sales.y $t$ \
               -- lake.z\n /* big_orders /* nested sales.q */ still lake.w */ FROM other";
    assert_eq!(find(sql, NAMES), []);
}

#[test]
fn a_column_part_after_the_table_is_dropped() {
    assert_eq!(
        find("SELECT sales.orders.amount FROM sales.orders", NAMES),
        [r("sales", &["orders"])]
    );
    assert_eq!(
        find("SELECT lake.raw.events.ts FROM lake.raw.events", NAMES),
        [r("lake", &["raw", "events"])]
    );
    assert_eq!(
        find("SELECT big_orders.id FROM big_orders", NAMES),
        [r("big_orders", &[])]
    );
    // A three-part library named with two parts reads its default schema.
    assert_eq!(
        find("SELECT * FROM lake.events", NAMES),
        [r("lake", &["events"])]
    );
}

#[test]
fn numbers_and_parameters_do_not_join_names() {
    assert_eq!(find("SELECT 1.5, $1 FROM t WHERE x = 2.sales", NAMES), []);
}

#[test]
fn every_kind_of_statement_is_read() {
    assert_eq!(
        find("INSERT INTO t SELECT * FROM sales.orders", NAMES),
        [r("sales", &["orders"])]
    );
    assert_eq!(
        find(
            "CREATE TABLE x AS WITH s AS (SELECT * FROM lake.a) SELECT * FROM s",
            NAMES
        ),
        [r("lake", &["a"])]
    );
    assert_eq!(
        find("DESCRIBE sales.orders", NAMES),
        [r("sales", &["orders"])]
    );
}

#[test]
fn an_unclosed_string_ends_the_text_instead_of_panicking() {
    assert_eq!(
        find("SELECT * FROM sales.orders WHERE a = 'oops", NAMES),
        [r("sales", &["orders"])]
    );
    assert_eq!(find("SELECT \"unclosed", NAMES), []);
    assert_eq!(find("/* never closed sales.x", NAMES), []);
}

#[test]
fn non_ascii_names_and_text_are_walked_safely() {
    assert_eq!(
        find(
            "SELECT 'Gr\u{fc}\u{df}e' AS \u{e4}, sales.\u{fc}bersicht FROM sales.\u{fc}bersicht",
            NAMES
        ),
        [r("sales", &["\u{fc}bersicht"])]
    );
}

#[test]
fn a_missing_table_one_slip_from_a_library_names_that_library() {
    let names = ["titantic", "sales", "lake"];
    // The user's report: the library saved as `titantic`, typed `titanic`.
    let bare = "Catalog Error: Table with name titanic does not exist!\n\
                Did you mean \"pg_tablespace\"?";
    assert_eq!(
        meant_library(bare, &names),
        Some(("titanic".to_string(), "titantic"))
    );
    let dotted = "Catalog Error: Table with name \"sale.orders\" does not exist \
                  because schema \"sale\" does not exist.";
    assert_eq!(
        meant_library(dotted, &names),
        Some(("sale".to_string(), "sales"))
    );
    let quoted = "Catalog Error: Table with name Titanc does not exist!";
    assert_eq!(
        meant_library(quoted, &names),
        Some(("Titanc".to_string(), "titantic"))
    );
}

#[test]
fn no_library_is_suggested_when_none_is_close_or_the_library_exists() {
    let names = ["titantic", "sales"];
    // The library is there; its table is what is missing.
    let in_library = "Catalog Error: Table with name \"sales.order\" does not exist \
                      because schema \"sales\" does not exist.";
    assert_eq!(meant_library(in_library, &names), None);
    // Too far from every library.
    let far = "Catalog Error: Table with name customers does not exist!";
    assert_eq!(meant_library(far, &names), None);
    // A short name allows one slip only.
    assert_eq!(
        meant_library(
            "Catalog Error: Table with name sa does not exist!",
            &["sale"]
        ),
        None
    );
    // Any other error.
    assert_eq!(
        meant_library("Parser Error: syntax error at or near \"titanic\"", &names),
        None
    );
}

#[test]
fn the_hint_leads_the_error_and_names_both() {
    let lib = super::super::Library::new(
        "titantic",
        super::super::LibrarySource::Local {
            path: "/data/titanic.parquet".into(),
            table: None,
        },
    );
    let error = "Catalog Error: Table with name titanic does not exist!".to_string();
    let hinted = with_library_hint(
        error.clone(),
        &[lib],
        &BTreeMap::new(),
        crate::i18n::t_english,
    );
    assert_eq!(
        hinted,
        format!("No library is called titanic. Did you mean titantic?\n{error}")
    );
    assert_eq!(
        with_library_hint(error.clone(), &[], &BTreeMap::new(), crate::i18n::t_english),
        error
    );
}
