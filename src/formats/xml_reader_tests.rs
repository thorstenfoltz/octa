use super::*;

fn texts(xml: &str) -> Vec<(String, String)> {
    let tree = parse_tree(xml).unwrap();
    tree[0].children[0]
        .children
        .iter()
        .map(|c| (c.name.clone(), c.text.clone()))
        .collect()
}

/// quick-xml hands `&amp;` over as an event of its own; it used to be
/// dropped, so `Tom &amp; Jerry` read as `TomJerry`.
#[test]
fn references_and_cdata_keep_their_text() {
    let got = texts(
        "<rows><row><name>Tom &amp; Jerry</name><code>&#65;BC</code>\
         <html><![CDATA[a<b]]></html><raw>&nbsp;x</raw><pad>  y  </pad></row></rows>",
    );
    let want = [
        ("name", "Tom & Jerry"),
        ("code", "ABC"),
        ("html", "a<b"),
        ("raw", "&nbsp;x"),
        ("pad", "y"),
    ];
    let want: Vec<(String, String)> = want
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn attribute_values_are_unescaped() {
    let tree = parse_tree(r#"<r><c name="Doe &amp; Co"/></r>"#).unwrap();
    assert_eq!(tree[0].children[0].attributes[0].1, "Doe & Co");
    // An HTML entity is not XML's: it stays as written.
    let tree = parse_tree(r#"<r><c name="a&nbsp;b"/></r>"#).unwrap();
    assert_eq!(tree[0].children[0].attributes[0].1, "a&nbsp;b");
}

/// Element text is typed like a CSV column: `<id>22</id>` is a number.
#[test]
fn whole_numbers_are_typed() {
    let f = tempfile::Builder::new().suffix(".xml").tempfile().unwrap();
    std::fs::write(
        f.path(),
        "<rows><row><id>1</id><name>a</name></row><row><id>22</id><name>b</name></row></rows>",
    )
    .unwrap();
    let t = XmlFormatReader.read_file(f.path()).unwrap();
    let id = t.columns.iter().position(|c| c.name == "id").unwrap();
    assert_eq!(t.columns[id].data_type, "Int64");
    assert_eq!(t.rows[1][id], CellValue::Int(22));
}

/// A table cell keeps the spaces at its edges, as a CSV cell does; the
/// indentation between elements is still no value.
#[test]
fn a_cell_keeps_the_spaces_at_its_edges() {
    let f = tempfile::Builder::new().suffix(".xml").tempfile().unwrap();
    std::fs::write(
        f.path(),
        "<rows>\n  <row>\n    <pad>  y  </pad>\n    <name>a</name>\n  </row>\n  \
         <row>\n    <pad> z</pad>\n    <name>b </name>\n  </row>\n</rows>\n",
    )
    .unwrap();
    let t = XmlFormatReader.read_file(f.path()).unwrap();
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["pad", "name"]);
    assert_eq!(t.rows[0][0], CellValue::String("  y  ".into()));
    assert_eq!(t.rows[1][0], CellValue::String(" z".into()));
    assert_eq!(t.rows[1][1], CellValue::String("b ".into()));
    // What Octa writes reads back the same.
    let out = tempfile::Builder::new().suffix(".xml").tempfile().unwrap();
    XmlFormatReader.write_file(out.path(), &t).unwrap();
    let back = XmlFormatReader.read_file(out.path()).unwrap();
    assert_eq!(back.rows, t.rows);
}

/// A value on lines of its own is indented for the reader's eye, and an
/// element closed on the next line is empty.
#[test]
fn line_breaks_round_a_value_are_layout() {
    let f = tempfile::Builder::new().suffix(".xml").tempfile().unwrap();
    std::fs::write(
        f.path(),
        "<rows>\n  <row>\n    <name>\n      Anna Lee\n    </name>\n    <age>\n    </age>\n  \
         </row>\n  <row>\n    <name>Bo\n</name>\n    <age>7</age>\n  </row>\n</rows>\n",
    )
    .unwrap();
    let t = XmlFormatReader.read_file(f.path()).unwrap();
    assert_eq!(t.rows[0][0], CellValue::String("Anna Lee".into()));
    assert_eq!(t.rows[0][1], CellValue::Null);
    assert_eq!(t.rows[1][0], CellValue::String("Bo\n".into()));
    assert_eq!(t.columns[1].data_type, "Int64");
}
