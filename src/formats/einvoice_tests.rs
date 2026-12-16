use std::io::Write;
use std::path::{Path, PathBuf};

use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};

use super::*;
use crate::data::CellValue;
use crate::formats::FormatRegistry;
use crate::formats::pdf_reader::PdfReader;

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("samples/documents")
        .join(name)
}

fn cell(t: &DataTable, row: usize, col: &str) -> CellValue {
    let i = t.columns.iter().position(|c| c.name == col).unwrap();
    t.rows[row][i].clone()
}

fn text(t: &DataTable, row: usize, col: &str) -> String {
    cell(t, row, col).to_string()
}

#[test]
fn both_syntaxes_give_the_same_tables() {
    let ubl = tables(&std::fs::read_to_string(sample("xrechnung-ubl.xml")).unwrap()).unwrap();
    let cii = tables(&std::fs::read_to_string(sample("xrechnung-cii.xml")).unwrap()).unwrap();
    for (a, b) in [(&ubl.0, &cii.0), (&ubl.1, &cii.1)] {
        assert_eq!(a.columns, b.columns);
        assert_eq!(a.rows, b.rows);
    }
}

#[test]
fn the_invoice_reads_as_one_row_with_names_dates_and_exact_amounts() {
    let (head, lines) =
        tables(&std::fs::read_to_string(sample("xrechnung-cii.xml")).unwrap()).unwrap();
    assert_eq!(head.row_count(), 1);
    assert_eq!(text(&head, 0, "invoice_number"), "RE-2026-0815");
    assert_eq!(text(&head, 0, "type"), "Invoice");
    assert_eq!(
        cell(&head, 0, "issue_date"),
        CellValue::Date("2026-10-05".into())
    );
    assert_eq!(
        cell(&head, 0, "due_date"),
        CellValue::Date("2026-11-04".into())
    );
    assert_eq!(text(&head, 0, "seller"), "Kontorbedarf Albrecht GmbH");
    assert_eq!(text(&head, 0, "seller_vat_id"), "DE298765432");
    assert_eq!(text(&head, 0, "seller_tax_number"), "143/250/60123");
    // A postcode keeps its leading zero.
    assert_eq!(text(&head, 0, "buyer_postcode"), "04177");
    assert_eq!(cell(&head, 0, "amount_due"), CellValue::Float(583.1));
    assert_eq!(cell(&head, 0, "vat_total"), CellValue::Float(101.3));
    assert_eq!(text(&head, 0, "iban"), "DE02120300000000202051");
    assert_eq!(cell(&head, 0, "allowances"), CellValue::Null);
    let ty = |t: &DataTable, c: &str| {
        t.columns
            .iter()
            .find(|x| x.name == c)
            .unwrap()
            .data_type
            .clone()
    };
    assert_eq!(ty(&head, "issue_date"), "Date32");
    assert_eq!(ty(&head, "buyer_postcode"), "Utf8");
    assert!(ty(&head, "amount_due").starts_with("Decimal128"));

    assert_eq!(lines.row_count(), 3);
    assert_eq!(text(&lines, 1, "invoice_number"), "RE-2026-0815");
    assert_eq!(text(&lines, 1, "unit"), "hour");
    assert_eq!(cell(&lines, 1, "quantity"), CellValue::Float(3.5));
    assert_eq!(text(&lines, 1, "vat_category"), "Standard rate");
    assert_eq!(
        cell(&lines, 1, "period_end"),
        CellValue::Date("2026-09-30".into())
    );
    assert_eq!(ty(&lines, "line"), "Utf8");
}

#[test]
fn the_ubl_note_loses_its_subject_code() {
    let (head, _) = tables(&std::fs::read_to_string(sample("xrechnung-ubl.xml")).unwrap()).unwrap();
    assert_eq!(
        text(&head, 0, "note"),
        "Lieferung gemäß Bestellung vom 15.09.2026"
    );
}

#[test]
fn a_ubl_credit_note_reads_its_own_element_names() {
    let xml = r#"<CreditNote xmlns="urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2"
        xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
        xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
      <cbc:ID>GS-7</cbc:ID>
      <cbc:CreditNoteTypeCode>381</cbc:CreditNoteTypeCode>
      <cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>
      <cac:TaxTotal><cbc:TaxAmount currencyID="USD">5.00</cbc:TaxAmount></cac:TaxTotal>
      <cac:TaxTotal><cbc:TaxAmount currencyID="EUR">4.75</cbc:TaxAmount></cac:TaxTotal>
      <cac:CreditNoteLine>
        <cbc:ID>1</cbc:ID>
        <cbc:CreditedQuantity unitCode="KGM">2.5</cbc:CreditedQuantity>
        <cac:Item><cbc:Name>Kaffee</cbc:Name></cac:Item>
      </cac:CreditNoteLine>
    </CreditNote>"#;
    let (head, lines) = tables(xml).unwrap();
    assert_eq!(text(&head, 0, "type"), "Credit note");
    // VAT stated in a second currency too: the invoice currency's amount.
    assert_eq!(cell(&head, 0, "vat_total"), CellValue::Float(4.75));
    assert_eq!(cell(&lines, 0, "quantity"), CellValue::Float(2.5));
    assert_eq!(text(&lines, 0, "unit"), "kg");
    assert_eq!(text(&lines, 0, "item"), "Kaffee");
}

#[test]
fn only_an_invoice_root_counts_as_an_invoice() {
    let ubl = r#"<?xml version="1.0"?><!-- made by hand --><!DOCTYPE x>
        <Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2">"#;
    assert!(is_invoice_head(ubl));
    assert!(is_invoice_head(
        "\u{feff}<rsm:CrossIndustryInvoice xmlns:rsm=\"x\">"
    ));
    assert!(!is_invoice_head(
        "<?xml version=\"1.0\"?><catalog><Invoice/></catalog>"
    ));
    // An `Invoice` element of some other vocabulary is plain XML.
    assert!(!is_invoice_head("<Invoice><Number>1</Number></Invoice>"));
    assert!(!is_invoice_head("<!-- never closed"));
    assert!(!is_invoice_xml(Path::new("/no/such/file.xml")));
}

#[test]
fn an_invoice_xml_opens_read_only_and_other_xml_stays_xml() {
    let registry = FormatRegistry::new();
    let reader = registry
        .reader_for_path(&sample("xrechnung-ubl.xml"))
        .unwrap();
    assert_eq!(reader.name(), READER);
    assert!(!reader.supports_write());
    assert!(reader.opens_all_tables());
    let names: Vec<String> = reader
        .list_tables(&sample("xrechnung-ubl.xml"))
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, [INVOICE, LINES]);

    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain.xml");
    std::fs::write(&plain, "<rows><row><a>1</a></row></rows>").unwrap();
    assert_eq!(registry.reader_for_path(&plain).unwrap().name(), "XML");
    // A file not written yet is a Save As target, which XML writes.
    let new = dir.path().join("new.xml");
    assert_eq!(registry.reader_for_path(&new).unwrap().name(), "XML");
}

#[test]
fn an_invoice_without_lines_lists_only_the_invoice() {
    let xml = r#"<rsm:CrossIndustryInvoice xmlns:rsm="urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100"
        xmlns:ram="urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100">
      <rsm:ExchangedDocument><ram:ID>M-1</ram:ID></rsm:ExchangedDocument>
    </rsm:CrossIndustryInvoice>"#;
    let t = tables(xml).unwrap();
    let names: Vec<String> = table_infos(&t).into_iter().map(|i| i.name).collect();
    assert_eq!(names, [INVOICE]);
    assert!(pick(t, "Sheet1").is_err());
}

/// A one-page PDF showing a few words, with `xml` attached as `name`: listed
/// in the EmbeddedFiles name tree, or only in the catalog's AF array.
fn invoice_pdf(xml: &[u8], name: &str, in_name_tree: bool) -> Vec<u8> {
    let (catalog, tree, page, font, contents, spec, file) = (
        Ref::new(1),
        Ref::new(2),
        Ref::new(3),
        Ref::new(4),
        Ref::new(5),
        Ref::new(6),
        Ref::new(7),
    );
    let mut pdf = Pdf::new();
    let mut cat = pdf.catalog(catalog);
    cat.pages(tree);
    if in_name_tree {
        cat.names()
            .embedded_files()
            .names()
            .insert(Str(name.as_bytes()), spec);
    }
    cat.insert(Name(b"AF")).array().item(spec);
    cat.finish();
    pdf.pages(tree).kids([page]).count(1);
    let mut p = pdf.page(page);
    p.media_box(Rect::new(0.0, 0.0, 595.0, 842.0))
        .parent(tree)
        .contents(contents);
    p.resources().fonts().pair(Name(b"F1"), font);
    p.finish();
    pdf.type1_font(font).base_font(Name(b"Helvetica"));
    let mut c = Content::new();
    let lines = invoice_page_lines();
    for (x, y, s) in &lines {
        c.begin_text()
            .set_font(Name(b"F1"), 10.0)
            .next_line(*x, *y)
            .show(Str(s.as_bytes()))
            .end_text();
    }
    pdf.stream(contents, &c.finish());
    let mut spec_dict = pdf.file_spec(spec);
    spec_dict
        .path(Str(name.as_bytes()))
        .unic_file(TextStr(name))
        .embedded_file(file);
    spec_dict.finish();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(xml).unwrap();
    let packed = z.finish().unwrap();
    pdf.embedded_file(file, &packed)
        .subtype(Name(b"text/xml"))
        .filter(Filter::FlateDecode);
    pdf.finish()
}

/// What the sample PDF shows on its page: the invoice a person reads,
/// Latin-1 only (Helvetica in a PDF has no other letters).
fn invoice_page_lines() -> Vec<(f32, f32, String)> {
    let mut out = vec![
        (
            50.0,
            790.0,
            "Kontorbedarf Albrecht GmbH - Rechnung RE-2026-0815".to_string(),
        ),
        (
            50.0,
            772.0,
            "Datum 05.10.2026, zahlbar bis 04.11.2026".to_string(),
        ),
    ];
    let rows = [
        ["Pos", "Artikel", "Menge", "Preis", "Betrag"],
        ["1", "Archivkarton A4", "12", "23,40", "280,80"],
        ["2", "Wartung Kopierer", "3,5", "64,00", "224,00"],
        ["3", "Fachbuch Bestandserhaltung", "2", "38,50", "77,00"],
    ];
    for (i, row) in rows.iter().enumerate() {
        let y = 730.0 - 15.0 * i as f32;
        for (x, cell) in [50.0, 80.0, 300.0, 360.0, 430.0].iter().zip(row) {
            out.push((*x, y, cell.to_string()));
        }
    }
    out.push((
        50.0,
        650.0,
        "Netto 581,80 EUR, USt 101,30 EUR, Brutto 683,10 EUR".into(),
    ));
    out
}

fn write_tmp(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut f = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
    f.write_all(bytes).unwrap();
    f
}

#[test]
fn a_zugferd_pdf_lists_its_invoice_before_the_page_tables() {
    let xml = std::fs::read(sample("xrechnung-cii.xml")).unwrap();
    let f = write_tmp(&invoice_pdf(&xml, "factur-x.xml", true));
    let names: Vec<String> = PdfReader
        .list_tables(f.path())
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(&names[..2], [INVOICE, LINES]);
    assert!(
        names.len() > 2,
        "the page's own table is still listed: {names:?}"
    );
    let first = PdfReader.read_file(f.path()).unwrap();
    assert_eq!(first.format_name.as_deref(), Some(READER));
    assert_eq!(text(&first, 0, "invoice_number"), "RE-2026-0815");
    let lines = PdfReader.read_table(f.path(), LINES).unwrap();
    assert_eq!(lines.row_count(), 3);
}

#[test]
fn an_attachment_listed_only_in_af_is_found_too() {
    let xml = std::fs::read(sample("xrechnung-cii.xml")).unwrap();
    let f = write_tmp(&invoice_pdf(&xml, "rechnung.xml", false));
    let first = PdfReader.read_file(f.path()).unwrap();
    assert_eq!(text(&first, 0, "seller"), "Kontorbedarf Albrecht GmbH");
}

#[test]
fn a_pdf_attachment_that_is_no_invoice_leaves_the_pdf_alone() {
    let f = write_tmp(&invoice_pdf(b"<notes><n>hi</n></notes>", "notes.xml", true));
    let first = PdfReader.read_file(f.path()).unwrap();
    assert_ne!(first.format_name.as_deref(), Some(READER));
}

/// Writes `samples/documents/zugferd.pdf`. Run by hand:
/// `cargo test --lib write_zugferd_sample -- --ignored`.
#[test]
#[ignore]
fn write_zugferd_sample() {
    let xml = std::fs::read(sample("xrechnung-cii.xml")).unwrap();
    std::fs::write(
        sample("zugferd.pdf"),
        invoice_pdf(&xml, "factur-x.xml", true),
    )
    .unwrap();
}

#[test]
fn an_attachment_past_the_decompression_limit_is_not_inflated() {
    let xml = std::fs::read(sample("xrechnung-cii.xml")).unwrap();
    let f = write_tmp(&invoice_pdf(&xml, "factur-x.xml", true));
    let doc = pdf_extract::Document::load(f.path()).unwrap();
    assert!(invoice_attachment(&doc, 1000).is_none());
    assert!(invoice_attachment(&doc, xml.len() as u64).is_some());
}

/// An invoice in the character set its declaration names, or in UTF-16, is
/// still an invoice with its letters: XRechnung asks for UTF-8, but a UBL or
/// CII file from elsewhere may declare ISO-8859-1, and was read as damaged
/// UTF-8 (`gem??`), a UTF-16 one as generic XML.
#[test]
fn an_invoice_in_another_character_set_reads_its_letters() {
    let utf8 = std::fs::read_to_string(sample("xrechnung-ubl.xml")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let latin1 = utf8.replacen("encoding=\"UTF-8\"", "encoding=\"ISO-8859-1\"", 1);
    let latin1_bytes: Vec<u8> = latin1
        .chars()
        .map(|c| u8::try_from(c as u32).unwrap())
        .collect();
    let utf16 = utf8.replacen("encoding=\"UTF-8\"", "encoding=\"UTF-16\"", 1);
    let mut utf16_bytes = vec![0xFF, 0xFE];
    utf16_bytes.extend(utf16.encode_utf16().flat_map(u16::to_le_bytes));
    for (name, bytes) in [("latin1.xml", latin1_bytes), ("utf16.xml", utf16_bytes)] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        assert!(is_invoice_xml(&path), "{name} is an invoice");
        let registry = FormatRegistry::new();
        let reader = registry.reader_for_path(&path).unwrap();
        assert_eq!(reader.name(), READER, "{name}");
        let head = reader.read_file(&path).unwrap();
        assert_eq!(
            text(&head, 0, "note"),
            "Lieferung gemäß Bestellung vom 15.09.2026",
            "{name}"
        );
    }
}
