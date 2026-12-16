use super::*;

const DATETIME: &str = "yyyy-mm-dd hh:mm:ss";

fn styles(num_fmts: &str, xfs: &str, count: usize) -> Vec<u8> {
    format!(
        concat!(
            r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
            r#"{}<fonts count="1"><font/></fonts>"#,
            r#"<cellStyleXfs count="1"><xf numFmtId="14"/></cellStyleXfs>"#,
            r#"<cellXfs count="{}">{}</cellXfs>"#,
            r#"<dxfs count="1"><dxf><numFmt numFmtId="200" formatCode="yyyy"/></dxf></dxfs></styleSheet>"#
        ),
        num_fmts, count, xfs
    )
    .into_bytes()
}

fn text(f: CellFormats) -> String {
    String::from_utf8(f.into_xml().unwrap().expect("formats were added")).unwrap()
}

#[test]
fn a_code_shows_a_date_by_its_letters_outside_text() {
    for code in [
        "yyyy-mm-dd",
        "d.m.yy",
        "[h]:mm",
        "h:mm AM/PM",
        r#""on "dd"#,
        "[$-407]mmm",
    ] {
        assert!(shows_date(code), "{code}");
    }
    for code in [
        "General",
        "0.00",
        "#,##0.00 [$EUR]",
        r#"0 "days""#,
        r"0\d",
        "[Red]0",
        "@",
        "0.00E+00",
    ] {
        assert!(!shows_date(code), "{code}");
    }
}

#[test]
fn a_cell_that_shows_dates_keeps_its_format() {
    let xml = styles(
        r#"<numFmts count="1"><numFmt numFmtId="164" formatCode="dd.mm.yyyy"/></numFmts>"#,
        r#"<xf numFmtId="0"/><xf numFmtId="22"/><xf numFmtId="164"/>"#,
        3,
    );
    let mut f = CellFormats::read(xml).unwrap();
    assert_eq!(f.for_date(Some("1"), DATETIME).as_deref(), Some("1"));
    assert_eq!(f.for_date(Some("2"), DATETIME).as_deref(), Some("2"));
    assert!(f.into_xml().unwrap().is_none(), "nothing to write");
}

#[test]
fn an_added_format_keeps_font_and_alignment_and_is_added_once() {
    let xml = styles(
        "",
        r#"<xf numFmtId="0"/><xf numFmtId="49" fontId="3" applyNumberFormat="0"><alignment wrapText="1"/></xf>"#,
        2,
    );
    let mut f = CellFormats::read(xml).unwrap();
    assert_eq!(f.for_date(Some("1"), DATETIME).as_deref(), Some("2"));
    assert_eq!(f.for_date(None, "yyyy-mm-dd").as_deref(), Some("3"));
    assert_eq!(f.for_date(Some("1"), DATETIME).as_deref(), Some("2"));
    let out = text(f);
    assert!(
        out.contains(concat!(
            r#"<numFmts count="2"><numFmt numFmtId="164" formatCode="yyyy-mm-dd hh:mm:ss"/>"#,
            r#"<numFmt numFmtId="165" formatCode="yyyy-mm-dd"/></numFmts><fonts"#
        )),
        "{out}"
    );
    assert!(out.contains(r#"<cellXfs count="4">"#), "{out}");
    assert!(
        out.contains(concat!(
            r#"<xf fontId="3" numFmtId="164" applyNumberFormat="1"><alignment wrapText="1"/></xf>"#,
            r#"<xf numFmtId="165" applyNumberFormat="1"/></cellXfs>"#
        )),
        "{out}"
    );
    // Read again it says what was added, and the rest is as it was.
    let again = CellFormats::read(out.into_bytes()).unwrap();
    assert_eq!(again.formats.len(), 4);
    assert!(again.formats[2].shows_date && again.formats[3].shows_date);
}

#[test]
fn a_number_format_the_file_has_is_used_again() {
    let xml = styles(
        r#"<numFmts count="1"><numFmt numFmtId="170" formatCode="yyyy-mm-dd hh:mm:ss"/></numFmts>"#,
        r#"<xf numFmtId="0"/>"#,
        1,
    );
    let mut f = CellFormats::read(xml).unwrap();
    f.for_date(None, DATETIME);
    f.for_date(None, "hh:mm:ss");
    let out = text(f);
    assert!(
        out.contains(concat!(
            r#"<numFmts count="2"><numFmt numFmtId="170" formatCode="yyyy-mm-dd hh:mm:ss"/>"#,
            r#"<numFmt numFmtId="171" formatCode="hh:mm:ss"/></numFmts>"#
        )),
        "{out}"
    );
    assert!(
        out.contains(r#"<xf numFmtId="170" applyNumberFormat="1"/>"#),
        "{out}"
    );
}

#[test]
fn a_workbook_without_cell_formats_takes_none() {
    assert_eq!(CellFormats::default().for_date(None, DATETIME), None);
}
