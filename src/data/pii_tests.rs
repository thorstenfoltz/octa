//! Unit tests for [`pii`](super). Included via `#[path]` so it stays an inner
//! `tests` module with access to private helpers.

use super::*;
use crate::data::ColumnInfo;

fn table(cols: &[&str], rows: Vec<Vec<CellValue>>) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = cols
        .iter()
        .map(|n| ColumnInfo {
            name: n.to_string(),
            data_type: "Utf8".to_string(),
        })
        .collect();
    t.rows = rows;
    t
}

fn s(v: &str) -> CellValue {
    CellValue::String(v.to_string())
}

fn find(found: &[ColumnPii], col: usize) -> Option<&ColumnPii> {
    found.iter().find(|f| f.column == col)
}

#[test]
fn email_detected_by_value_and_name() {
    let t = table(
        &["email"],
        vec![vec![s("a@b.com")], vec![s("c@d.org")], vec![s("e@f.net")]],
    );
    let f = scan_pii(&t, 100);
    let e = find(&f, 0).unwrap();
    assert_eq!(e.kind, PiiKind::Email);
    assert!(e.by_name && e.value_match > 0.9);
    assert!(e.confidence > 0.9);
}

#[test]
fn name_detected_by_header_only() {
    // No reliable value pattern for names; the header carries the signal.
    let t = table(
        &["first_name", "last_name"],
        vec![vec![s("Alice"), s("Smith")], vec![s("Bob"), s("Jones")]],
    );
    let f = scan_pii(&t, 100);
    assert_eq!(find(&f, 0).unwrap().kind, PiiKind::Name);
    assert_eq!(find(&f, 1).unwrap().kind, PiiKind::Name);
    // Name-only -> the 0.6 header-match floor.
    assert!((find(&f, 0).unwrap().confidence - 0.6).abs() < 1e-9);
}

#[test]
fn gender_detected_by_value_domain() {
    let t = table(
        &["g"],
        vec![vec![s("m")], vec![s("f")], vec![s("m")], vec![s("w")]],
    );
    let f = scan_pii(&t, 100);
    assert_eq!(find(&f, 0).unwrap().kind, PiiKind::Gender);
}

#[test]
fn country_and_birthdate_need_header() {
    let t = table(
        &["country", "birthdate"],
        vec![
            vec![s("Germany"), s("1990-04-12")],
            vec![s("France"), s("1985-11-03")],
        ],
    );
    let f = scan_pii(&t, 100);
    assert_eq!(find(&f, 0).unwrap().kind, PiiKind::Country);
    assert_eq!(find(&f, 1).unwrap().kind, PiiKind::BirthDate);
}

#[test]
fn salary_is_not_a_phone() {
    // Plain integers must not register as phones (the old false positive).
    let t = table(
        &["salary"],
        vec![vec![s("85000")], vec![s("92000")], vec![s("120000")]],
    );
    let f = scan_pii(&t, 100);
    assert!(find(&f, 0).is_none());
}

#[test]
fn ip_column_classified_as_ip_not_phone() {
    let t = table(
        &["ip_address"],
        vec![
            vec![s("192.168.0.1")],
            vec![s("10.0.0.5")],
            vec![s("8.8.8.8")],
        ],
    );
    let f = scan_pii(&t, 100);
    assert_eq!(find(&f, 0).unwrap().kind, PiiKind::Ip);
}

#[test]
fn phone_with_separators_detected() {
    let t = table(
        &["contact"],
        vec![vec![s("+49 151 23456789")], vec![s("(555) 123-4567")]],
    );
    let f = scan_pii(&t, 100);
    assert_eq!(find(&f, 0).unwrap().kind, PiiKind::Phone);
}

#[test]
fn plain_text_column_not_flagged() {
    let t = table(
        &["comments"],
        vec![vec![s("great product")], vec![s("works fine")]],
    );
    let f = scan_pii(&t, 100);
    assert!(find(&f, 0).is_none());
}

/// The finding carries its counts: 3 of the 4 non-empty values are email
/// addresses, the empty one is not looked at.
#[test]
fn a_finding_counts_what_it_looked_at_and_matched() {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "email".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = ["a@b.de", "c@d.fr", "not one", "", "e@f.it"]
        .iter()
        .map(|s| vec![CellValue::String((*s).into())])
        .collect();
    let found = scan_pii(&t, 500);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].matched, found[0].sampled), (3, 4));
}

/// The kind found for a column of these values, under this header.
fn kind_of(header: &str, values: &[&str]) -> Option<PiiKind> {
    let t = table(&[header], values.iter().map(|v| vec![s(v)]).collect());
    scan_pii(&t, 100).first().map(|f| f.kind)
}

#[test]
fn numbers_that_are_no_phone_numbers_stay_unreported() {
    for (header, values) in [
        ("revenue", ["123456.78", "98765.40", "1234567.89"]),
        ("latitude", ["52.520008", "48.137154", "53.551086"]),
        ("weight", ["12.34567890", "7.00000001", "88.12345678"]),
        ("order_no", ["4500017381", "4500017382", "4500017399"]),
        (
            "article",
            ["4006381333931", "4012345678901", "4260000000004"],
        ),
        (
            "epoch_ms",
            ["1700000000000", "1700000060000", "1700000120000"],
        ),
        ("invoice", ["2024-000123", "2024-000124", "2025-000001"]),
        ("period", ["2001-2004", "2005-2011", "2012-2024"]),
        (
            "logged",
            ["24.12.2024 18-30", "25.12.2024 09-05", "01.01.2025 00-01"],
        ),
        ("people", ["1 234 567", "612 345 678", "80 000 000"]),
        (
            "isbn",
            [
                "978-3-16-148410-0",
                "978-0-306-40615-7",
                "978-3-446-46052-4",
            ],
        ),
        ("version", ["1.20.3.45", "10.4.22.1", "2.0.0.7"]),
    ] {
        assert_eq!(kind_of(header, &values), None, "{header}");
    }
}

#[test]
fn phone_numbers_are_found_the_ways_they_are_written() {
    for values in [
        ["+49 151 23456789", "+33 1 23 45 67 89", "+14155550123"],
        ["(555) 123-4567", "555-123-4567", "555.123.4567"],
        ["0151 1234567", "030/1234567", "01511234567"],
        ["01.23.45.67.89", "06 12 34 56 78", "12 34 56 78"],
    ] {
        assert_eq!(
            kind_of("contact", &values),
            Some(PiiKind::Phone),
            "{values:?}"
        );
    }
    // Under a phone header digits alone are enough.
    let bare = ["5551234567", "5559876543", "1234567"];
    assert_eq!(kind_of("Telefon", &bare), Some(PiiKind::Phone));
    assert_eq!(kind_of("contact", &bare), None);
}

/// An IBAN in groups of four holds four groups of digits, as a card does.
#[test]
fn ibans_cards_and_ssns_are_told_apart() {
    let ibans = ["DE89 3704 0044 0532 0130 00", "GB29NWBK60161331926819"];
    assert_eq!(kind_of("a", &ibans), Some(PiiKind::Iban));
    let in_text = ["pay to DE89 3704 0044 0532 0130 00 BIC COBADEFF today"];
    assert_eq!(kind_of("a", &in_text), Some(PiiKind::Iban));
    let cards = ["4111 1111 1111 1111", "5500-0000-0000-0004"];
    assert_eq!(kind_of("a", &cards), Some(PiiKind::CreditCard));
    assert_eq!(kind_of("a", &["4111 1111 1111 1112"]), None);
    assert_eq!(kind_of("a", &["123-45-6789"]), Some(PiiKind::Ssn));
    assert_eq!(kind_of("a", &["192.168.100.200"]), Some(PiiKind::Ip));
}

#[test]
fn headers_are_read_word_by_word() {
    for (header, kind) in [
        ("Straße", PiiKind::Address),
        ("Geburtstag", PiiKind::BirthDate),
        ("Kundenname", PiiKind::Name),
        ("firstName", PiiKind::Name),
        ("USER_NAME", PiiKind::Name),
        ("e_mail", PiiKind::Email),
        ("customerEmail", PiiKind::Email),
        ("ship to country", PiiKind::Country),
    ] {
        assert_eq!(kind_of(header, &["x"]), Some(kind), "{header}");
    }
    for header in [
        "filename",
        "file_name",
        "product name",
        "cancelled",
        "destination",
        "tournament",
        "recipient",
        "discard",
        "blackmailed",
    ] {
        assert_eq!(kind_of(header, &["x"]), None, "{header}");
    }
}
