#[test]
fn source_named_quotes_the_given_table() {
    assert_eq!(super::source_named("other").from_sql(), "\"other\"");
}
