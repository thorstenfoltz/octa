use super::*;

fn body(inner: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>{inner}</w:body></w:document>"#
    )
}

fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>")
}

fn tc(inner: &str) -> String {
    format!("<w:tc>{inner}</w:tc>")
}

#[test]
fn cells_join_paragraphs_and_keep_spaces() {
    let xml = body(&format!(
        "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
        tc(&p("a")),
        tc(&p("b")),
        tc(&format!("{}{}", p("line 1"), p("line 2"))),
        tc(
            "<w:p><w:r><w:t xml:space=\"preserve\">Tom </w:t></w:r><w:r><w:t>&amp; Jerry</w:t></w:r></w:p>"
        ),
    ));
    let t = &parse(&xml).unwrap()[0];
    assert_eq!(
        t.rows,
        vec![vec!["a", "b"], vec!["line 1\nline 2", "Tom & Jerry"]]
    );
    assert_eq!(t.header_rows, 0);
}

#[test]
fn spans_header_rows_and_captions() {
    let header = "<w:trPr><w:tblHeader/></w:trPr>";
    let xml = body(&format!(
        "<w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>Sales by region</w:t></w:r></w:p>\
         <w:tbl>\
           <w:tr>{header}{}{}</w:tr>\
           <w:tr>{header}{}{}{}</w:tr>\
           <w:tr>{}{}{}</w:tr>\
         </w:tbl>",
        tc(&format!(
            "<w:tcPr><w:vMerge w:val=\"restart\"/></w:tcPr>{}",
            p("Region")
        )),
        tc(&format!(
            "<w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>{}",
            p("Sales")
        )),
        tc("<w:tcPr><w:vMerge/></w:tcPr><w:p/>"),
        tc(&p("Q1")),
        tc(&p("Q2")),
        tc(&p("North")),
        tc(&p("10")),
        tc(&p("12")),
    ));
    let t = &parse(&xml).unwrap()[0];
    assert_eq!(t.caption.as_deref(), Some("Sales by region"));
    assert_eq!(t.header_rows, 2);
    assert_eq!(t.rows[0], vec!["Region", "Sales", "Sales"]);
    assert_eq!(t.rows[1], vec!["Region", "Q1", "Q2"]);
}

#[test]
fn a_caption_below_counts_when_none_is_above_and_seq_fields_mark_captions() {
    let xml = body(&format!(
        "<w:tbl><w:tr>{}</w:tr></w:tbl>\
         <w:p><w:r><w:t>Tabelle </w:t></w:r><w:fldSimple w:instr=\" SEQ Tabelle \\* ARABIC \"><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t>: Umsatz</w:t></w:r></w:p>",
        tc(&p("x"))
    ));
    assert_eq!(
        parse(&xml).unwrap()[0].caption.as_deref(),
        Some("Tabelle 1: Umsatz")
    );
}

#[test]
fn tracked_changes_read_as_accepted() {
    let xml = body(&format!(
        "<w:tbl>\
           <w:tr>{}</w:tr>\
           <w:tr><w:trPr><w:del w:id=\"9\" w:author=\"x\"/></w:trPr>{}</w:tr>\
         </w:tbl>",
        tc(
            "<w:p><w:r><w:t>kept</w:t></w:r><w:ins w:id=\"1\"><w:r><w:t> new</w:t></w:r></w:ins><w:del w:id=\"2\"><w:r><w:delText> old</w:delText></w:r></w:del></w:p>"
        ),
        tc(&p("deleted row")),
    ));
    assert_eq!(parse(&xml).unwrap()[0].rows, vec![vec!["kept new"]]);
}

#[test]
fn nested_tables_are_listed_and_a_wrapper_has_no_own_text() {
    let inner = format!("<w:tbl><w:tr>{}{}</w:tr></w:tbl>", tc(&p("k")), tc(&p("v")));
    let xml = body(&format!(
        "<w:tbl><w:tr>{}</w:tr></w:tbl>",
        tc(&format!("{inner}<w:p/>"))
    ));
    let tables = parse(&xml).unwrap();
    assert_eq!(tables.len(), 2);
    assert!(!tables[0].has_own_text, "the outer one only wraps");
    assert_eq!(tables[1].rows, vec![vec!["k", "v"]]);
    assert_eq!(doc_tables::keep_real(tables).len(), 1);
}

#[test]
fn fallback_content_is_not_read_twice_and_tabs_and_breaks_show() {
    let xml = body(&format!(
        "<w:tbl><w:tr>{}</w:tr></w:tbl>",
        tc(
            "<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r>\
            <mc:AlternateContent><mc:Choice Requires=\"wps\"><w:r><w:t>X</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>X</w:t></w:r></mc:Fallback></mc:AlternateContent></w:p>"
        )
    ));
    assert_eq!(parse(&xml).unwrap()[0].rows, vec![vec!["a\tb\ncX"]]);
}

#[test]
fn a_document_without_tables_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("none.docx");
    write_docx(&path, &body(&p("just text")));
    let err = DocxReader.read_file(&path).unwrap_err();
    assert!(format!("{err:#}").contains("no tables"), "{err:#}");
}

#[test]
fn a_protected_document_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locked.docx");
    let mut ole = cfb::create(&path).unwrap();
    std::io::Write::write_all(&mut ole.create_stream("EncryptedPackage").unwrap(), b"x").unwrap();
    ole.flush().unwrap();
    drop(ole);
    let err = DocxReader.read_file(&path).unwrap_err();
    assert!(format!("{err:#}").contains("password-protected"), "{err:#}");
}

/// A minimal .docx: only `word/document.xml`, which is all the reader opens.
fn write_docx(path: &std::path::Path, xml: &str) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap();
}

#[test]
fn tab_stops_in_paragraph_properties_are_not_tabs() {
    let xml = body(&format!(
        "<w:tbl><w:tr>{}</w:tr></w:tbl>",
        tc(
            "<w:p><w:pPr><w:tabs><w:tab w:val=\"left\" w:pos=\"720\"/></w:tabs></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"
        )
    ));
    assert_eq!(parse(&xml).unwrap()[0].rows, vec![vec!["a"]]);
}
