//! E-invoices as tables: XRechnung in either syntax (UBL, CII), ZUGFeRD 2
//! and Factur-X. Read-only.
//!
//! Both syntaxes carry the same EN 16931 fields under different element
//! names, so each has its own walk ([`ubl`], [`cii`]) filling one set of
//! columns, and the tables cannot tell the syntaxes apart: **Invoice**, one
//! row (number, dates, seller, buyer, totals, bank account), and **Invoice
//! lines**, one row per line, led by the invoice number so a folder of
//! invoices joins back up.
//!
//! An `.xml` file reaches [`EInvoiceReader`] through [`is_invoice_xml`],
//! which `FormatRegistry::known_reader_for_path` asks before the extension
//! decides: the XML reader would flatten the tree into a table nobody can
//! read, and it writes XML, so a plain Save would replace the invoice with
//! that table. This reader writes nothing. A ZUGFeRD or Factur-X PDF is the
//! PDF reader's: it finds the attached XML ([`embedded_invoice`]) and lists
//! the two tables before the page tables.
//!
//! Amounts stay exact (`decimal::number_cell`), dates are dates, codes for
//! the invoice type, unit and VAT category are given their names (the code
//! when it is not a common one). Element names are compared without their
//! namespace prefix, as the GPX and KML readers do.
//!
//! ponytail: ZUGFeRD 1.0 (`CrossIndustryDocument`, 2014) is not read and
//! opens as plain XML or PDF; one bank account, the first payment means;
//! document-level allowances and charges only as their totals. Read the
//! 1.0 tree or a Payments table if real files need it.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::xml_reader::{XmlElement, parse_tree};
use super::{FormatReader, TableInfo};
use crate::data::{CellValue, ColumnInfo, DataTable, column_type_from_cells};

/// The reader's name, also the tables' `format_name`.
pub const READER: &str = "E-invoice";
/// The one-row table.
pub const INVOICE: &str = "Invoice";
/// One row per invoice line.
pub const LINES: &str = "Invoice lines";

/// How a column's text becomes a cell.
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Amount,
    Date,
}

use Kind::{Amount, Date, Text};

const HEAD: &[(&str, Kind)] = &[
    ("invoice_number", Text),
    ("type", Text),
    ("issue_date", Date),
    ("due_date", Date),
    ("delivery_date", Date),
    ("currency", Text),
    ("seller", Text),
    ("seller_vat_id", Text),
    ("seller_tax_number", Text),
    ("seller_street", Text),
    ("seller_postcode", Text),
    ("seller_city", Text),
    ("seller_country", Text),
    ("buyer", Text),
    ("buyer_vat_id", Text),
    ("buyer_street", Text),
    ("buyer_postcode", Text),
    ("buyer_city", Text),
    ("buyer_country", Text),
    ("buyer_reference", Text),
    ("order_reference", Text),
    ("lines_total", Amount),
    ("allowances", Amount),
    ("charges", Amount),
    ("net_total", Amount),
    ("vat_total", Amount),
    ("gross_total", Amount),
    ("prepaid", Amount),
    ("amount_due", Amount),
    ("iban", Text),
    ("bic", Text),
    ("payment_terms", Text),
    ("note", Text),
];

const LINE: &[(&str, Kind)] = &[
    ("invoice_number", Text),
    ("line", Text),
    ("item", Text),
    ("description", Text),
    ("item_id", Text),
    ("quantity", Amount),
    ("unit", Text),
    ("unit_price", Amount),
    ("net_amount", Amount),
    ("vat_category", Text),
    ("vat_rate", Amount),
    ("period_start", Date),
    ("period_end", Date),
];

const SELLER: [&str; 7] = [
    "seller",
    "seller_vat_id",
    "seller_tax_number",
    "seller_street",
    "seller_postcode",
    "seller_city",
    "seller_country",
];
const BUYER: [&str; 7] = [
    "buyer",
    "buyer_vat_id",
    "",
    "buyer_street",
    "buyer_postcode",
    "buyer_city",
    "buyer_country",
];

/// The texts one walk found, by column name.
type Fields = HashMap<&'static str, String>;

pub struct EInvoiceReader;

impl FormatReader for EInvoiceReader {
    fn name(&self) -> &str {
        READER
    }

    /// None: `.xml` belongs to the XML reader, and [`is_invoice_xml`] hands
    /// an invoice over.
    fn extensions(&self) -> &[&str] {
        &[]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        Ok(read_xml(path)?.0)
    }

    fn list_tables(&self, path: &Path) -> Result<Option<Vec<TableInfo>>> {
        Ok(Some(table_infos(&read_xml(path)?)))
    }

    fn read_table(&self, path: &Path, name: &str) -> Result<DataTable> {
        pick(read_xml(path)?, name)
    }

    /// One invoice is two small tables, both wanted.
    fn opens_all_tables(&self) -> bool {
        true
    }
}

fn read_xml(path: &Path) -> Result<(DataTable, DataTable)> {
    let text = crate::data::encoding::read_to_string_detected(path)
        .with_context(|| format!("reading {}", path.display()))?;
    tables(&text)
}

/// Whether the file at `path` is an XRechnung, ZUGFeRD 2 or Factur-X XML:
/// its root element, read from the first 8 KB. False for anything that cannot
/// be read, a missing file included (the path may be a write target).
pub fn is_invoice_xml(path: &Path) -> bool {
    let mut head = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(8192).read_to_end(&mut head));
    read.is_ok() && is_invoice_head(&crate::data::encoding::decode_bytes(&head).0)
}

/// The root element of an XML document's start says invoice: a UBL Invoice
/// or CreditNote, or a CII CrossIndustryInvoice.
pub(crate) fn is_invoice_head(head: &str) -> bool {
    let mut rest = head.trim_start_matches('\u{feff}');
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let skip_to = if rest.starts_with('?') {
            "?>"
        } else if rest.starts_with("!--") {
            "-->"
        } else if rest.starts_with('!') {
            ">"
        } else {
            let name: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
                .collect();
            return match local(&name) {
                "CrossIndustryInvoice" => true,
                "Invoice" | "CreditNote" => {
                    head.contains("urn:oasis:names:specification:ubl:schema:xsd:")
                }
                _ => false,
            };
        };
        match rest.find(skip_to) {
            Some(j) => rest = &rest[j + skip_to.len()..],
            None => return false,
        }
    }
    false
}

/// The Invoice and Invoice lines tables of one invoice document.
pub fn tables(xml: &str) -> Result<(DataTable, DataTable)> {
    let tree = parse_tree(xml)?;
    let Some(root) = tree.first() else {
        bail!("this XML file is empty");
    };
    let (head, lines) = match local(&root.name) {
        "Invoice" | "CreditNote" => ubl(root),
        "CrossIndustryInvoice" => cii(root),
        other => bail!("<{other}> is no XRechnung, ZUGFeRD or Factur-X invoice"),
    };
    Ok((table(HEAD, &[head]), table(LINE, &lines)))
}

/// What the picker lists: the invoice, and its lines when it has any (the
/// ZUGFeRD MINIMUM profile has none).
pub fn table_infos(tables: &(DataTable, DataTable)) -> Vec<TableInfo> {
    let info = |name: &str, t: &DataTable| TableInfo {
        name: name.to_string(),
        schema: None,
        columns: t.columns.clone(),
        row_count: Some(t.row_count()),
    };
    let mut out = vec![info(INVOICE, &tables.0)];
    if tables.1.row_count() > 0 {
        out.push(info(LINES, &tables.1));
    }
    out
}

/// One of the two tables by name.
pub fn pick(tables: (DataTable, DataTable), name: &str) -> Result<DataTable> {
    match name {
        INVOICE => Ok(tables.0),
        LINES => Ok(tables.1),
        _ => bail!("an e-invoice has the tables {INVOICE} and {LINES}, not `{name}`"),
    }
}

/// The invoice XML attached to a ZUGFeRD or Factur-X PDF: an attachment
/// with one of the standard names, else any XML attachment that reads as an
/// invoice. Attachments are listed in the document's EmbeddedFiles name tree
/// and, for PDF/A-3, in the catalog's AF array.
pub fn embedded_invoice(doc: &pdf_extract::Document) -> Option<String> {
    invoice_attachment(doc, super::compression::max_decompressed())
}

/// [`embedded_invoice`], inflating no attachment past `cap` bytes.
fn invoice_attachment(doc: &pdf_extract::Document, cap: u64) -> Option<String> {
    use pdf_extract::Object;
    let catalog = doc.catalog().ok()?;
    let mut specs: Vec<&Object> = Vec::new();
    if let Ok(names) = catalog.get(b"Names").and_then(|o| deref(doc, o).as_dict())
        && let Ok(tree) = names.get(b"EmbeddedFiles")
    {
        name_tree_values(doc, deref(doc, tree), 0, &mut specs);
    }
    if let Ok(af) = catalog.get(b"AF").and_then(|o| deref(doc, o).as_array()) {
        specs.extend(af.iter());
    }
    let files: Vec<(String, String)> = specs
        .into_iter()
        .filter_map(|spec| {
            let spec = deref(doc, spec).as_dict().ok()?;
            let name = [b"UF".as_slice(), b"F"]
                .iter()
                .find_map(|k| spec.get(k).ok().and_then(|o| o.as_str().ok()))
                .map(pdf_text)
                .unwrap_or_default();
            // Only XML is inflated: a brochure's attached video is not.
            if !name.to_lowercase().ends_with(".xml") {
                return None;
            }
            let ef = deref(doc, spec.get(b"EF").ok()?).as_dict().ok()?;
            let stream = [b"UF".as_slice(), b"F"]
                .iter()
                .find_map(|k| ef.get(k).ok().and_then(|o| deref(doc, o).as_stream().ok()))?;
            let bytes = attachment_bytes(stream, cap)?;
            Some((name, crate::data::encoding::decode_bytes(&bytes).0))
        })
        .collect();
    const NAMES: [&str; 3] = ["factur-x.xml", "zugferd-invoice.xml", "xrechnung.xml"];
    files
        .iter()
        .find(|(n, x)| NAMES.contains(&n.to_lowercase().as_str()) && is_invoice_head(x))
        .or_else(|| files.iter().find(|(_, x)| is_invoice_head(x)))
        .map(|(_, x)| x.clone())
}

/// An attachment's bytes, inflated up to `cap` (the Settings decompression
/// limit); None past it. ZUGFeRD attachments are Flate or stored; any other filter
/// goes through lopdf, which has no limit (`ponytail:` LZW and friends are
/// unseen on invoices, cap them too if one turns up).
fn attachment_bytes(stream: &pdf_extract::Stream, cap: u64) -> Option<Vec<u8>> {
    let Ok(filter) = stream.dict.get(b"Filter") else {
        return Some(stream.content.clone());
    };
    let single = filter.as_name().ok().or_else(|| match filter.as_array() {
        Ok(a) if a.len() == 1 => a[0].as_name().ok(),
        _ => None,
    });
    // A predictor (DecodeParms) is lopdf's to undo.
    if single != Some(b"FlateDecode".as_slice()) || stream.dict.get(b"DecodeParms").is_ok() {
        return stream.decompressed_content().ok();
    }
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(stream.content.as_slice())
        .take(cap.saturating_add(1))
        .read_to_end(&mut out)
        .ok()?;
    (out.len() as u64 <= cap).then_some(out)
}

/// Follow a reference, or the object itself.
fn deref<'a>(
    doc: &'a pdf_extract::Document,
    o: &'a pdf_extract::Object,
) -> &'a pdf_extract::Object {
    doc.dereference(o).map(|(_, o)| o).unwrap_or(o)
}

/// The values of a PDF name tree: `Names` is `[key value key value ..]`,
/// `Kids` are subtrees. Depth-capped against a looping file.
fn name_tree_values<'a>(
    doc: &'a pdf_extract::Document,
    node: &'a pdf_extract::Object,
    depth: usize,
    out: &mut Vec<&'a pdf_extract::Object>,
) {
    let Ok(node) = node.as_dict() else { return };
    if depth > 8 {
        return;
    }
    if let Ok(names) = node.get(b"Names").and_then(|o| deref(doc, o).as_array()) {
        out.extend(names.iter().skip(1).step_by(2));
    }
    if let Ok(kids) = node.get(b"Kids").and_then(|o| deref(doc, o).as_array()) {
        for kid in kids {
            name_tree_values(doc, deref(doc, kid), depth + 1, out);
        }
    }
}

/// A PDF text string: UTF-16BE behind its byte order mark, else bytes.
fn pdf_text(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xFE, 0xFF]) {
        Some(utf16) => String::from_utf16_lossy(
            &utf16
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect::<Vec<_>>(),
        ),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Build a table from the walks' fields, one row per entry.
fn table(cols: &[(&str, Kind)], rows: &[Fields]) -> DataTable {
    let rows: Vec<Vec<CellValue>> = rows
        .iter()
        .map(|f| {
            cols.iter()
                .map(|(name, kind)| match (f.get(name), kind) {
                    (None, _) => CellValue::Null,
                    (Some(v), Text) => CellValue::String(v.clone()),
                    (Some(v), Amount) => crate::data::decimal::number_cell(v)
                        .unwrap_or_else(|| CellValue::String(v.clone())),
                    (Some(v), Date) => match chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d") {
                        Ok(_) => CellValue::Date(v.clone()),
                        Err(_) => CellValue::String(v.clone()),
                    },
                })
                .collect()
        })
        .collect();
    let columns = cols
        .iter()
        .enumerate()
        .map(|(i, (name, kind))| ColumnInfo {
            name: name.to_string(),
            // Line numbers, item numbers and postcodes are codes, never sums.
            data_type: match kind {
                Text => "Utf8".to_string(),
                Date if rows
                    .iter()
                    .all(|r| matches!(r[i], CellValue::Date(_) | CellValue::Null)) =>
                {
                    "Date32".to_string()
                }
                _ => column_type_from_cells(rows.iter().map(|r| &r[i])),
            },
        })
        .collect();
    DataTable {
        columns,
        rows,
        format_name: Some(READER.to_string()),
        ..DataTable::empty()
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn child<'a>(e: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    e.children.iter().find(|c| local(&c.name) == name)
}

fn children<'a>(e: &'a XmlElement, name: &'a str) -> impl Iterator<Item = &'a XmlElement> {
    e.children.iter().filter(move |c| local(&c.name) == name)
}

fn at<'a>(e: &'a XmlElement, path: &[&str]) -> Option<&'a XmlElement> {
    path.iter().try_fold(e, |e, name| child(e, name))
}

fn text<'a>(e: Option<&'a XmlElement>, path: &[&str]) -> Option<&'a str> {
    at(e?, path)
        .map(|e| e.text.trim())
        .filter(|t| !t.is_empty())
}

fn attr<'a>(e: &'a XmlElement, name: &str) -> Option<&'a str> {
    e.attributes
        .iter()
        .find(|(k, _)| local(k) == name)
        .map(|(_, v)| v.as_str())
}

fn put(f: &mut Fields, key: &'static str, value: Option<&str>) {
    if let Some(v) = value
        .map(str::trim)
        .filter(|v| !v.is_empty() && !key.is_empty())
    {
        f.insert(key, v.to_string());
    }
}

/// Every text at `path` under each of `elems`, one per line.
fn joined<'a>(elems: impl Iterator<Item = &'a XmlElement>, path: &[&str]) -> Option<String> {
    let parts: Vec<&str> = elems.filter_map(|e| text(Some(e), path)).collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The tax amount in the invoice currency: an invoice whose VAT is also
/// stated in another currency (BT-111) carries it twice.
fn in_currency<'a>(amounts: Vec<&'a XmlElement>, currency: Option<&str>) -> Option<&'a str> {
    amounts
        .iter()
        .copied()
        .find(|a| currency.is_some() && attr(a, "currencyID") == currency)
        .or(amounts.first().copied())
        .map(|a| a.text.trim())
}

/// The UBL syntax: `Invoice` or `CreditNote`.
fn ubl(root: &XmlElement) -> (Fields, Vec<Fields>) {
    let credit = local(&root.name) == "CreditNote";
    let r = Some(root);
    let mut f = Fields::new();
    let number = text(r, &["ID"]);
    put(&mut f, "invoice_number", number);
    let code = text(
        r,
        &[if credit {
            "CreditNoteTypeCode"
        } else {
            "InvoiceTypeCode"
        }],
    );
    put(&mut f, "type", code.map(type_name));
    put(&mut f, "issue_date", text(r, &["IssueDate"]));
    put(
        &mut f,
        "due_date",
        text(r, &["DueDate"]).or_else(|| text(r, &["PaymentMeans", "PaymentDueDate"])),
    );
    put(
        &mut f,
        "delivery_date",
        text(r, &["Delivery", "ActualDeliveryDate"]),
    );
    let currency = text(r, &["DocumentCurrencyCode"]);
    put(&mut f, "currency", currency);
    put(&mut f, "buyer_reference", text(r, &["BuyerReference"]));
    put(
        &mut f,
        "order_reference",
        text(r, &["OrderReference", "ID"]),
    );
    for (keys, path) in [
        (SELLER, ["AccountingSupplierParty", "Party"]),
        (BUYER, ["AccountingCustomerParty", "Party"]),
    ] {
        let p = at(root, &path);
        put(
            &mut f,
            keys[0],
            text(p, &["PartyLegalEntity", "RegistrationName"])
                .or_else(|| text(p, &["PartyName", "Name"])),
        );
        for scheme in p.into_iter().flat_map(|p| children(p, "PartyTaxScheme")) {
            let vat = text(Some(scheme), &["TaxScheme", "ID"]) == Some("VAT");
            put(
                &mut f,
                keys[if vat { 1 } else { 2 }],
                text(Some(scheme), &["CompanyID"]),
            );
        }
        put(&mut f, keys[3], text(p, &["PostalAddress", "StreetName"]));
        put(&mut f, keys[4], text(p, &["PostalAddress", "PostalZone"]));
        put(&mut f, keys[5], text(p, &["PostalAddress", "CityName"]));
        put(
            &mut f,
            keys[6],
            text(p, &["PostalAddress", "Country", "IdentificationCode"]),
        );
    }
    let totals = child(root, "LegalMonetaryTotal");
    for (key, name) in [
        ("lines_total", "LineExtensionAmount"),
        ("allowances", "AllowanceTotalAmount"),
        ("charges", "ChargeTotalAmount"),
        ("net_total", "TaxExclusiveAmount"),
        ("gross_total", "TaxInclusiveAmount"),
        ("prepaid", "PrepaidAmount"),
        ("amount_due", "PayableAmount"),
    ] {
        put(&mut f, key, text(totals, &[name]));
    }
    let vat = children(root, "TaxTotal")
        .filter_map(|t| child(t, "TaxAmount"))
        .collect();
    put(&mut f, "vat_total", in_currency(vat, currency));
    let account = at(root, &["PaymentMeans", "PayeeFinancialAccount"]);
    put(&mut f, "iban", text(account, &["ID"]));
    put(
        &mut f,
        "bic",
        text(account, &["FinancialInstitutionBranch", "ID"]),
    );
    put(&mut f, "payment_terms", text(r, &["PaymentTerms", "Note"]));
    // XRechnung writes a note's subject code in front (`#ADU#text`), where
    // CII has an element for it.
    let note = joined(children(root, "Note"), &[]).map(|n| {
        n.lines()
            .map(
                |l| match l.strip_prefix('#').and_then(|r| r.split_once('#')) {
                    Some((code, rest))
                        if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) =>
                    {
                        rest
                    }
                    _ => l,
                },
            )
            .collect::<Vec<_>>()
            .join("\n")
    });
    put(&mut f, "note", note.as_deref());

    let line_name = if credit {
        "CreditNoteLine"
    } else {
        "InvoiceLine"
    };
    let lines = children(root, line_name)
        .map(|l| {
            let l = Some(l);
            let mut g = Fields::new();
            put(&mut g, "invoice_number", number);
            put(&mut g, "line", text(l, &["ID"]));
            put(&mut g, "item", text(l, &["Item", "Name"]));
            put(&mut g, "description", text(l, &["Item", "Description"]));
            put(
                &mut g,
                "item_id",
                text(l, &["Item", "SellersItemIdentification", "ID"]),
            );
            let qty = l.and_then(|l| {
                child(
                    l,
                    if credit {
                        "CreditedQuantity"
                    } else {
                        "InvoicedQuantity"
                    },
                )
            });
            put(&mut g, "quantity", text(qty, &[]));
            put(
                &mut g,
                "unit",
                qty.and_then(|q| attr(q, "unitCode")).map(unit_name),
            );
            put(&mut g, "unit_price", text(l, &["Price", "PriceAmount"]));
            put(&mut g, "net_amount", text(l, &["LineExtensionAmount"]));
            let tax = l.and_then(|l| at(l, &["Item", "ClassifiedTaxCategory"]));
            put(
                &mut g,
                "vat_category",
                text(tax, &["ID"]).map(vat_category_name),
            );
            put(&mut g, "vat_rate", text(tax, &["Percent"]));
            put(
                &mut g,
                "period_start",
                text(l, &["InvoicePeriod", "StartDate"]),
            );
            put(&mut g, "period_end", text(l, &["InvoicePeriod", "EndDate"]));
            g
        })
        .collect();
    (f, lines)
}

/// The CII syntax: `CrossIndustryInvoice` (XRechnung CII, ZUGFeRD 2,
/// Factur-X).
fn cii(root: &XmlElement) -> (Fields, Vec<Fields>) {
    let doc = child(root, "ExchangedDocument");
    let tx = child(root, "SupplyChainTradeTransaction");
    let agreement = tx.and_then(|t| child(t, "ApplicableHeaderTradeAgreement"));
    let settlement = tx.and_then(|t| child(t, "ApplicableHeaderTradeSettlement"));
    let mut f = Fields::new();
    let number = text(doc, &["ID"]);
    put(&mut f, "invoice_number", number);
    put(&mut f, "type", text(doc, &["TypeCode"]).map(type_name));
    put(
        &mut f,
        "issue_date",
        cii_date(doc, &["IssueDateTime"]).as_deref(),
    );
    put(
        &mut f,
        "due_date",
        cii_date(
            settlement,
            &["SpecifiedTradePaymentTerms", "DueDateDateTime"],
        )
        .as_deref(),
    );
    put(
        &mut f,
        "delivery_date",
        cii_date(
            tx,
            &[
                "ApplicableHeaderTradeDelivery",
                "ActualDeliverySupplyChainEvent",
                "OccurrenceDateTime",
            ],
        )
        .as_deref(),
    );
    let currency = text(settlement, &["InvoiceCurrencyCode"]);
    put(&mut f, "currency", currency);
    put(
        &mut f,
        "buyer_reference",
        text(agreement, &["BuyerReference"]),
    );
    put(
        &mut f,
        "order_reference",
        text(
            agreement,
            &["BuyerOrderReferencedDocument", "IssuerAssignedID"],
        ),
    );
    for (keys, name) in [(SELLER, "SellerTradeParty"), (BUYER, "BuyerTradeParty")] {
        let p = agreement.and_then(|a| child(a, name));
        put(&mut f, keys[0], text(p, &["Name"]));
        for reg in p
            .into_iter()
            .flat_map(|p| children(p, "SpecifiedTaxRegistration"))
        {
            let Some(id) = child(reg, "ID") else { continue };
            match attr(id, "schemeID") {
                Some("VA") => put(&mut f, keys[1], Some(&id.text)),
                Some("FC") => put(&mut f, keys[2], Some(&id.text)),
                _ => {}
            }
        }
        put(&mut f, keys[3], text(p, &["PostalTradeAddress", "LineOne"]));
        put(
            &mut f,
            keys[4],
            text(p, &["PostalTradeAddress", "PostcodeCode"]),
        );
        put(
            &mut f,
            keys[5],
            text(p, &["PostalTradeAddress", "CityName"]),
        );
        put(
            &mut f,
            keys[6],
            text(p, &["PostalTradeAddress", "CountryID"]),
        );
    }
    let sums = settlement.and_then(|s| child(s, "SpecifiedTradeSettlementHeaderMonetarySummation"));
    for (key, name) in [
        ("lines_total", "LineTotalAmount"),
        ("allowances", "AllowanceTotalAmount"),
        ("charges", "ChargeTotalAmount"),
        ("net_total", "TaxBasisTotalAmount"),
        ("gross_total", "GrandTotalAmount"),
        ("prepaid", "TotalPrepaidAmount"),
        ("amount_due", "DuePayableAmount"),
    ] {
        put(&mut f, key, text(sums, &[name]));
    }
    let vat = sums
        .into_iter()
        .flat_map(|s| children(s, "TaxTotalAmount"))
        .collect();
    put(&mut f, "vat_total", in_currency(vat, currency));
    let means = settlement.and_then(|s| child(s, "SpecifiedTradeSettlementPaymentMeans"));
    put(
        &mut f,
        "iban",
        text(means, &["PayeePartyCreditorFinancialAccount", "IBANID"]),
    );
    put(
        &mut f,
        "bic",
        text(
            means,
            &["PayeeSpecifiedCreditorFinancialInstitution", "BICID"],
        ),
    );
    put(
        &mut f,
        "payment_terms",
        text(settlement, &["SpecifiedTradePaymentTerms", "Description"]),
    );
    let note = doc.and_then(|d| joined(children(d, "IncludedNote"), &["Content"]));
    put(&mut f, "note", note.as_deref());

    let lines = tx
        .into_iter()
        .flat_map(|t| children(t, "IncludedSupplyChainTradeLineItem"))
        .map(|l| {
            let product = child(l, "SpecifiedTradeProduct");
            let lset = child(l, "SpecifiedLineTradeSettlement");
            let tax = lset.and_then(|s| child(s, "ApplicableTradeTax"));
            let qty = at(l, &["SpecifiedLineTradeDelivery", "BilledQuantity"]);
            let mut g = Fields::new();
            put(&mut g, "invoice_number", number);
            put(
                &mut g,
                "line",
                text(Some(l), &["AssociatedDocumentLineDocument", "LineID"]),
            );
            put(&mut g, "item", text(product, &["Name"]));
            put(&mut g, "description", text(product, &["Description"]));
            put(&mut g, "item_id", text(product, &["SellerAssignedID"]));
            put(&mut g, "quantity", text(qty, &[]));
            put(
                &mut g,
                "unit",
                qty.and_then(|q| attr(q, "unitCode")).map(unit_name),
            );
            put(
                &mut g,
                "unit_price",
                text(
                    Some(l),
                    &[
                        "SpecifiedLineTradeAgreement",
                        "NetPriceProductTradePrice",
                        "ChargeAmount",
                    ],
                ),
            );
            put(
                &mut g,
                "net_amount",
                text(
                    lset,
                    &[
                        "SpecifiedTradeSettlementLineMonetarySummation",
                        "LineTotalAmount",
                    ],
                ),
            );
            put(
                &mut g,
                "vat_category",
                text(tax, &["CategoryCode"]).map(vat_category_name),
            );
            put(&mut g, "vat_rate", text(tax, &["RateApplicablePercent"]));
            let period = lset.and_then(|s| child(s, "BillingSpecifiedPeriod"));
            put(
                &mut g,
                "period_start",
                cii_date(period, &["StartDateTime"]).as_deref(),
            );
            put(
                &mut g,
                "period_end",
                cii_date(period, &["EndDateTime"]).as_deref(),
            );
            g
        })
        .collect();
    (f, lines)
}

/// A CII date: a `DateTimeString`, format 102 (`20240115`) given as
/// `2024-01-15`; another format is kept as written.
fn cii_date(e: Option<&XmlElement>, path: &[&str]) -> Option<String> {
    let s = text(at(e?, path), &["DateTimeString"])?;
    Some(
        match s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
            true => format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..]),
            false => s.to_string(),
        },
    )
}

/// UNTDID 1001 document types an invoice uses.
fn type_name(code: &str) -> &str {
    match code {
        "380" => "Invoice",
        "381" => "Credit note",
        "384" => "Corrected invoice",
        "389" => "Self-billed invoice",
        "326" => "Partial invoice",
        "386" => "Prepayment invoice",
        "875" => "Partial construction invoice",
        "876" => "Partial final construction invoice",
        "877" => "Final construction invoice",
        other => other,
    }
}

/// UN/ECE Recommendation 20 unit codes seen on invoices.
fn unit_name(code: &str) -> &str {
    match code {
        "C62" | "H87" | "XPP" | "EA" => "piece",
        "HUR" => "hour",
        "MIN" => "minute",
        "DAY" => "day",
        "WEE" => "week",
        "MON" => "month",
        "ANN" => "year",
        "KGM" => "kg",
        "GRM" => "g",
        "TNE" => "t",
        "MTR" => "m",
        "KMT" => "km",
        "MTK" => "m2",
        "MTQ" => "m3",
        "LTR" => "l",
        "KWH" => "kWh",
        "SET" => "set",
        "PR" => "pair",
        "LS" => "lump sum",
        "P1" => "percent",
        other => other,
    }
}

/// UNTDID 5305 VAT categories (EN 16931).
fn vat_category_name(code: &str) -> &str {
    match code {
        "S" => "Standard rate",
        "Z" => "Zero rated",
        "E" => "Exempt",
        "AE" => "Reverse charge",
        "K" => "Intra-community supply",
        "G" => "Export outside the EU",
        "O" => "Not subject to VAT",
        "L" => "Canary Islands",
        "M" => "Ceuta and Melilla",
        other => other,
    }
}

#[cfg(test)]
#[path = "einvoice_tests.rs"]
mod tests;
