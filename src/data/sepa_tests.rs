use super::*;
use crate::data::ColumnInfo;

const IBAN_DE: &str = "DE89 3704 0044 0532 0130 00";
const IBAN_NL: &str = "NL91ABNA0417164300";
const IBAN_AT: &str = "AT611904300234573201";

fn table(cols: &[&str], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: cols
            .iter()
            .map(|c| ColumnInfo {
                name: c.to_string(),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

fn s(v: &str) -> CellValue {
    CellValue::String(v.into())
}

fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 3)
        .unwrap()
        .and_hms_opt(10, 30, 0)
        .unwrap()
}

fn spec(version: Version) -> SepaSpec {
    SepaSpec {
        debtor: Debtor {
            name: "Müller & Söhne GmbH".into(),
            iban: IBAN_DE.into(),
            bic: String::new(),
        },
        execution: NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(),
        version,
        name: Pick::Column(0),
        iban: Pick::Column(1),
        amount: Pick::Column(2),
        bic: None,
        reference: Some(Pick::Column(3)),
        end_to_end: None,
    }
}

fn payees() -> DataTable {
    table(
        &["name", "iban", "amount", "reference"],
        vec![
            vec![
                s("Jörg Ærø"),
                s(IBAN_NL),
                CellValue::Float(1234.5),
                s("Rechnung 17 €"),
            ],
            vec![CellValue::Null, CellValue::Null, CellValue::Null, s("")],
            vec![s("Café Ñandú"), s(IBAN_AT), CellValue::Int(20), s("")],
        ],
    )
}

fn well_formed(xml: &str) {
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Eof) => break,
            Ok(_) => {}
            Err(e) => panic!("not well-formed: {e}\n{xml}"),
        }
    }
}

#[test]
fn names_are_written_in_the_sepa_character_set() {
    assert_eq!(latin("Müller & Söhne GmbH"), "Mueller + Soehne GmbH");
    assert_eq!(latin("Café Ñandú"), "Cafe Nandu");
    assert_eq!(latin("Łódź, Straße 5"), "Lodz, Strasse 5");
    assert_eq!(latin("Rechnung 17 €"), "Rechnung 17 EUR");
    assert_eq!(latin("a_b*c  d"), "a b c d");
    assert_eq!(latin("  "), "");
}

#[test]
fn a_clean_table_becomes_a_version_09_file() {
    let t = payees();
    let built = build(&t, &[0, 1, 2], &spec(Version::V09), now()).unwrap();
    assert_eq!(built.payments, 2, "the blank row is skipped");
    assert_eq!(built.total_cents, 125_450);
    let x = &built.xml;
    well_formed(x);
    assert!(x.contains("urn:iso:std:iso:20022:tech:xsd:pain.001.001.09"));
    assert!(x.contains("<MsgId>OCTA-20261203-103000</MsgId>"));
    assert!(x.contains("<CreDtTm>2026-12-03T10:30:00</CreDtTm>"));
    assert_eq!(x.matches("<NbOfTxs>2</NbOfTxs>").count(), 2);
    assert_eq!(x.matches("<CtrlSum>1254.50</CtrlSum>").count(), 2);
    assert!(x.contains("<ReqdExctnDt><Dt>2026-12-04</Dt></ReqdExctnDt>"));
    assert!(x.contains("<Dbtr><Nm>Mueller + Soehne GmbH</Nm></Dbtr>"));
    assert!(x.contains("<IBAN>DE89370400440532013000</IBAN>"));
    assert!(
        x.contains("<DbtrAgt><FinInstnId><Othr><Id>NOTPROVIDED</Id></Othr></FinInstnId></DbtrAgt>")
    );
    assert!(x.contains("<InstdAmt Ccy=\"EUR\">1234.50</InstdAmt>"));
    assert!(x.contains("<InstdAmt Ccy=\"EUR\">20.00</InstdAmt>"));
    assert!(x.contains("<Cdtr><Nm>Joerg AEro</Nm></Cdtr>"));
    assert!(x.contains("<Ustrd>Rechnung 17 EUR</Ustrd>"));
    assert_eq!(
        x.matches("<RmtInf>").count(),
        1,
        "an empty reference is left out"
    );
    assert_eq!(x.matches("<EndToEndId>NOTPROVIDED</EndToEndId>").count(), 2);
    assert!(!x.contains("<CdtrAgt>"), "no creditor BIC, no agent");
}

#[test]
fn version_03_writes_bic_and_a_plain_date() {
    let t = payees();
    let mut sp = spec(Version::V03);
    sp.debtor.bic = "cobadeff xxx".into();
    sp.bic = Some(Pick::Fixed("INGDDEFFXXX".into()));
    let x = build(&t, &[0, 2], &sp, now()).unwrap().xml;
    well_formed(&x);
    assert!(x.contains("pain.001.001.03"));
    assert!(x.contains("<ReqdExctnDt>2026-12-04</ReqdExctnDt>"));
    assert!(x.contains("<DbtrAgt><FinInstnId><BIC>COBADEFFXXX</BIC></FinInstnId></DbtrAgt>"));
    assert_eq!(
        x.matches("<CdtrAgt><FinInstnId><BIC>INGDDEFFXXX</BIC></FinInstnId></CdtrAgt>")
            .count(),
        2
    );
    assert!(!x.contains("BICFI"));
}

#[test]
fn every_problem_is_listed_with_its_row_and_nothing_is_built() {
    let t = table(
        &["name", "iban", "amount", "reference", "e2e"],
        vec![
            vec![s("Ann"), s(IBAN_NL), s("12.345"), s(""), s("ok-1")],
            vec![s("Bob"), s("NL91ABNA0417164301"), s("-5"), s(""), s("")],
            vec![s(""), s(IBAN_AT), s("ten"), s(&"x".repeat(141)), s("")],
            vec![
                s(&"N".repeat(71)),
                s(IBAN_AT),
                s("5"),
                s(""),
                s(&"E".repeat(36)),
            ],
        ],
    );
    let mut sp = spec(Version::V09);
    sp.debtor.iban = "DE00 0000".into();
    sp.debtor.bic = "BANK".into();
    sp.execution = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
    sp.bic = Some(Pick::Fixed("BAD".into()));
    sp.end_to_end = Some(4);
    let problems = build(&t, &[0, 1, 2, 3], &sp, now()).unwrap_err();
    let got: Vec<(Option<usize>, &str)> = problems.iter().map(|p| (p.row, p.key)).collect();
    for want in [
        (None, "sepa.p_debtor_iban"),
        (None, "sepa.p_debtor_bic"),
        (None, "sepa.p_date_past"),
        (Some(1), "sepa.p_amount_cents"),
        (Some(1), "sepa.p_bic"),
        (Some(2), "sepa.p_iban"),
        (Some(2), "sepa.p_amount_positive"),
        (Some(3), "sepa.p_name"),
        (Some(3), "sepa.p_amount"),
        (Some(3), "sepa.p_reference_long"),
        (Some(4), "sepa.p_name_long"),
        (Some(4), "sepa.p_end_to_end"),
    ] {
        assert!(got.contains(&want), "{want:?} missing from {got:?}");
    }
    assert!(problems.iter().all(|p| !p.text().is_empty()));
}

#[test]
fn text_amounts_settle_their_decimal_style_over_the_column() {
    let t = table(
        &["name", "iban", "amount"],
        vec![
            vec![s("A"), s(IBAN_NL), s("1.234,50")],
            vec![s("B"), s(IBAN_AT), s("12,00 €")],
            vec![s("C"), s(IBAN_AT), s("EUR 0,10")],
        ],
    );
    let mut sp = spec(Version::V09);
    sp.reference = None;
    let built = build(&t, &[0, 1, 2], &sp, now()).unwrap();
    assert_eq!(built.total_cents, 123_450 + 1_200 + 10);
    assert!(built.xml.contains(">1234.50<"));
}

#[test]
fn fixed_values_pay_one_account_from_many_rows() {
    let t = table(
        &["invoice", "amount"],
        vec![
            vec![s("R-1"), CellValue::Float(0.1 + 0.2)],
            vec![s("R-2"), CellValue::Float(99.99)],
        ],
    );
    let sp = SepaSpec {
        name: Pick::Fixed("Lieferant AG".into()),
        iban: Pick::Fixed(IBAN_NL.into()),
        amount: Pick::Column(1),
        reference: Some(Pick::Column(0)),
        end_to_end: Some(0),
        ..spec(Version::V09)
    };
    let built = build(&t, &[0, 1], &sp, now()).unwrap();
    assert_eq!(
        built.total_cents,
        30 + 9_999,
        "float noise is not a third decimal"
    );
    assert!(built.xml.contains("<EndToEndId>R-2</EndToEndId>"));
    assert_eq!(built.xml.matches("Lieferant AG").count(), 2);
}

#[test]
fn an_empty_selection_is_a_problem_not_an_empty_file() {
    let t = payees();
    let problems = build(&t, &[1], &spec(Version::V09), now()).unwrap_err();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].key, "sepa.p_no_rows");
}

#[test]
fn versions_parse_short_and_long() {
    assert_eq!(Version::parse("09"), Some(Version::V09));
    assert_eq!(Version::parse("3"), Some(Version::V03));
    assert_eq!(Version::parse("pain.001.001.03"), Some(Version::V03));
    assert_eq!(Version::parse("12"), None);
    assert!(bic_ok("DEUTDEFF"));
    assert!(bic_ok("DEUTDEFF500"));
    assert!(!bic_ok("DEUT1EFF"));
    assert_eq!(format_amount(5), "0.05");
}
