use super::*;

fn body(inner: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text>{inner}</office:text></office:body></office:document-content>"#
    )
}

fn cell(text: &str) -> String {
    format!("<table:table-cell><text:p>{text}</text:p></table:table-cell>")
}

#[test]
fn header_rows_spans_and_covered_cells() {
    let xml = body(&format!(
        "<text:p>Table <text:sequence text:name=\"Table\">1</text:sequence>: Sales</text:p>\
         <table:table table:name=\"Table1\"><table:table-column table:number-columns-repeated=\"3\"/>\
           <table:table-header-rows><table:table-row>{}{}<table:covered-table-cell/></table:table-row></table:table-header-rows>\
           <table:table-row><table:table-cell table:number-rows-spanned=\"2\"><text:p>North</text:p></table:table-cell>{}{}</table:table-row>\
           <table:table-row><table:covered-table-cell/>{}{}</table:table-row>\
         </table:table>",
        cell("Region"),
        "<table:table-cell table:number-columns-spanned=\"2\"><text:p>Sales</text:p></table:table-cell>",
        cell("10"),
        cell("12"),
        cell("7"),
        cell("9"),
    ));
    let t = &parse(&xml).unwrap()[0];
    assert_eq!(t.caption.as_deref(), Some("Table 1: Sales"));
    assert_eq!(t.header_rows, 1);
    assert_eq!(
        t.rows,
        vec![
            vec!["Region", "Sales", "Sales"],
            vec!["North", "10", "12"],
            vec!["North", "7", "9"]
        ]
    );
}

#[test]
fn spaces_tabs_breaks_and_tracked_deletions() {
    let xml = body(&format!(
        "<text:tracked-changes><text:changed-region text:id=\"c1\"><text:deletion><text:p>gone</text:p></text:deletion></text:changed-region></text:tracked-changes>\
         <table:table><table:table-row>{}</table:table-row></table:table>",
        cell(
            "a<text:s text:c=\"2\"/>b<text:tab/>c<text:line-break/>d<office:annotation><text:p>note</text:p></office:annotation>"
        )
    ));
    assert_eq!(parse(&xml).unwrap()[0].rows, vec![vec!["a  b\tc\nd"]]);
}

#[test]
fn nested_and_wrapper_tables() {
    let inner = format!(
        "<table:table><table:table-row>{}</table:table-row></table:table>",
        cell("k")
    );
    let xml = body(&format!(
        "<table:table><table:table-row><table:table-cell>{inner}</table:table-cell></table:table-row></table:table>"
    ));
    let tables = parse(&xml).unwrap();
    assert_eq!(tables.len(), 2);
    assert!(!tables[0].has_own_text);
    assert_eq!(doc_tables::keep_real(tables)[0].rows, vec![vec!["k"]]);
}
