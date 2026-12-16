//! Word and Writer tables from files written by python-docx and odfpy (the
//! script that wrote them is below; rerun it from the repo root with uv).
//!
//! ```bash
//! uv run --with python-docx --with odfpy python -I - tests/fixtures/doc_tables.docx tests/fixtures/doc_tables.odt <<'PY'
//! import sys
//! from docx import Document
//! from docx.oxml import OxmlElement
//! from docx.oxml.ns import qn
//!
//! docx_path, odt_path = sys.argv[1], sys.argv[2]
//!
//! d = Document()
//! d.add_paragraph("Intro")
//! d.add_paragraph("Table 1: Prices", style="Caption")
//! t = d.add_table(rows=3, cols=2)
//! for r, row in enumerate([("Product", "Price"), ("Apple", "1.20"), ("Pear", "0.90")]):
//!     for c, v in enumerate(row):
//!         t.cell(r, c).text = v
//! t.rows[0]._tr.get_or_add_trPr().append(OxmlElement("w:tblHeader"))
//! d.add_paragraph("")
//! m = d.add_table(rows=4, cols=3)
//! m.cell(0, 0).text = "Region"
//! m.cell(0, 1).text = "Sales"
//! m.cell(0, 1).merge(m.cell(0, 2))
//! m.cell(0, 0).merge(m.cell(1, 0))
//! m.cell(1, 1).text = "Q1"
//! m.cell(1, 2).text = "Q2"
//! for r, row in enumerate([("North", "10", "12"), ("South", "7", "9")], start=2):
//!     for c, v in enumerate(row):
//!         m.cell(r, c).text = v
//! for i in (0, 1):
//!     m.rows[i]._tr.get_or_add_trPr().append(OxmlElement("w:tblHeader"))
//! d.add_paragraph("")
//! x = d.add_table(rows=2, cols=1)
//! x.cell(0, 0).text = "x"
//! x.cell(1, 0).text = "1"
//! d.add_paragraph("Totals", style="Caption")
//! d.save(docx_path)
//!
//! from odf.opendocument import OpenDocumentText
//! from odf.table import Table, TableColumn, TableRow, TableCell, CoveredTableCell, TableHeaderRows
//! from odf.text import P, Sequence
//!
//! o = OpenDocumentText()
//! cap = P(text="Table ")
//! cap.addElement(Sequence(name="Table", formula="ooow:Table+1", numformat="1", text="1"))
//! cap.addText(": Prices")
//! o.text.addElement(cap)
//! tab = Table(name="Table1")
//! tab.addElement(TableColumn(numbercolumnsrepeated=2))
//! head = TableHeaderRows()
//! def row(values, parent):
//!     tr = TableRow()
//!     for v in values:
//!         tc = TableCell()
//!         tc.addElement(P(text=v))
//!         tr.addElement(tc)
//!     parent.addElement(tr)
//! row(("Product", "Price"), head)
//! tab.addElement(head)
//! row(("Apple", "1.20"), tab)
//! row(("Pear", "0.90"), tab)
//! o.text.addElement(tab)
//! span = Table(name="Table2")
//! span.addElement(TableColumn(numbercolumnsrepeated=3))
//! tr = TableRow()
//! c = TableCell(numberrowsspanned=2); c.addElement(P(text="Region")); tr.addElement(c)
//! c = TableCell(numbercolumnsspanned=2); c.addElement(P(text="Sales")); tr.addElement(c)
//! tr.addElement(CoveredTableCell())
//! span.addElement(tr)
//! tr = TableRow()
//! tr.addElement(CoveredTableCell())
//! for v in ("Q1", "Q2"):
//!     c = TableCell(); c.addElement(P(text=v)); tr.addElement(c)
//! span.addElement(tr)
//! row(("North", "10", "12"), span)
//! o.text.addElement(span)
//! o.save(odt_path)
//! PY
//! cp tests/fixtures/doc_tables.docx samples/documents/tables.docx
//! cp tests/fixtures/doc_tables.odt samples/documents/tables.odt
//! ```

use octa::formats::FormatRegistry;
use std::path::Path;

fn names_and_first(path: &str) -> (Vec<String>, octa::data::DataTable) {
    let reg = FormatRegistry::new();
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let r = reg.reader_for_path(&p).unwrap();
    let names = r.table_names(&p).unwrap().unwrap();
    let first = r.read_table(&p, &names[0]).unwrap();
    (names, first)
}

#[test]
fn a_word_file_lists_its_tables_by_caption_and_number() {
    let (names, first) = names_and_first("tests/fixtures/doc_tables.docx");
    assert_eq!(names, ["Table 1: Prices", "Table 2", "Totals"]);
    let cols: Vec<&str> = first.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["Product", "Price"]);
    assert_eq!(first.row_count(), 2);
    assert_eq!(first.format_name.as_deref(), Some("Word"));
}

#[test]
fn a_word_merge_gives_joined_header_names() {
    let reg = FormatRegistry::new();
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/doc_tables.docx");
    let t = reg
        .reader_for_path(&p)
        .unwrap()
        .read_table(&p, "Table 2")
        .unwrap();
    let cols: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["Region", "Sales Q1", "Sales Q2"]);
    assert_eq!(t.row_count(), 2);
}

#[test]
fn a_writer_file_reads_the_same_way() {
    let (names, first) = names_and_first("tests/fixtures/doc_tables.odt");
    assert_eq!(names, ["Table 1: Prices", "Table 2"]);
    assert_eq!(first.columns[1].name, "Price");
    let reg = FormatRegistry::new();
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/doc_tables.odt");
    let t = reg
        .reader_for_path(&p)
        .unwrap()
        .read_table(&p, "Table 2")
        .unwrap();
    let cols: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["Region", "Sales", "Sales (2)"]);
}
