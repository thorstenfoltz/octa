//! Heuristic PII (personal-data) column detection.
//!
//! For each column we combine two signals:
//!
//! 1. **Column name** - does the header look like a known PII field
//!    (`email`, `first_name`, `gender`, `country`, ...)?
//! 2. **Cell values** - for kinds with a recognisable shape (email, IP,
//!    credit card, IBAN, SSN, phone, date, postal code) we measure the
//!    fraction of sampled non-empty cells that match.
//!
//! ## Confidence
//!
//! `value_match` is that fraction (0.0 when the kind has no value pattern, e.g.
//! a person's name). `by_name` is whether the header matched. Confidence is:
//!
//! ```text
//! if value_match >= 0.6 : value_match (+0.2 if the name also matches, capped 1.0)
//! else if by_name       : 0.6 + 0.4 * value_match
//! else                  : value_match
//! ```
//!
//! Digits alone say little: an amount, a coordinate, a barcode or an order
//! number has as many as a phone number. So a card number and an IBAN must pass
//! their check digits, and digits count as a phone number by the way they are
//! written, or by any way under a header that says phone.
//!
//! A column is reported when its best kind scores >= 0.5. So a strong value
//! pattern alone is enough (`0.6+`), and a header match alone is enough
//! (`0.6`); the two together score highest. Some kinds (name, country,
//! birthdate, postal code, address) have an ambiguous or no value pattern, so
//! they are reported **only when the header matches** (`require_name`).

use crate::data::CellValue;
use crate::data::DataTable;
use crate::data::id_checks;
use crate::data::transform::{AnonRule, AnonStrategy, HashAlgo};
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PiiKind {
    Email,
    Phone,
    Ip,
    CreditCard,
    Iban,
    Ssn,
    Name,
    Gender,
    Country,
    BirthDate,
    PostalCode,
    Address,
}

impl PiiKind {
    /// Stable snake_case identifier (used by the CLI / MCP JSON output).
    pub fn id(self) -> &'static str {
        match self {
            PiiKind::Email => "email",
            PiiKind::Phone => "phone",
            PiiKind::Ip => "ip_address",
            PiiKind::CreditCard => "credit_card",
            PiiKind::Iban => "iban",
            PiiKind::Ssn => "ssn",
            PiiKind::Name => "name",
            PiiKind::Gender => "gender",
            PiiKind::Country => "country",
            PiiKind::BirthDate => "birth_date",
            PiiKind::PostalCode => "postal_code",
            PiiKind::Address => "address",
        }
    }
}

const ALL_KINDS: [PiiKind; 12] = [
    PiiKind::Email,
    PiiKind::Phone,
    PiiKind::Ip,
    PiiKind::CreditCard,
    PiiKind::Iban,
    PiiKind::Ssn,
    PiiKind::Name,
    PiiKind::Gender,
    PiiKind::Country,
    PiiKind::BirthDate,
    PiiKind::PostalCode,
    PiiKind::Address,
];

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnPii {
    pub column: usize,
    pub kind: PiiKind,
    pub confidence: f64,
    /// The column header matched this kind's keywords.
    pub by_name: bool,
    /// Fraction of sampled non-empty cells matching the kind's value pattern
    /// (0.0 for kinds without one, e.g. a person's name).
    pub value_match: f64,
    /// Non-empty values looked at.
    pub sampled: usize,
    /// Of those, how many fit the kind's value pattern; 0 for a kind found by
    /// its column name only.
    pub matched: usize,
}

/// Per-kind detection descriptor.
struct KindSpec {
    /// Header keywords, see [`name_hit`].
    keywords: &'static [&'static str],
    /// Header words that say the column is something else, whatever its
    /// values look like (`file name`, `version`).
    unless: &'static [&'static str],
    /// Only report this kind when the header matches (its value pattern is
    /// absent or too ambiguous to stand alone).
    require_name: bool,
    /// Whether the kind has a recognisable value pattern at all.
    has_value: bool,
}

fn spec(kind: PiiKind) -> KindSpec {
    let (keywords, require_name, has_value): (&[&str], bool, bool) = match kind {
        PiiKind::Email => (&["email", "mail"], false, true),
        PiiKind::Phone => (
            &[
                "phone",
                "tel",
                "mobile",
                "cell",
                "fax",
                "telephone",
                "telefon",
                "handy",
                "mobil",
            ],
            false,
            true,
        ),
        PiiKind::Ip => (&["ip", "ipaddr", "ipaddress"], false, true),
        PiiKind::CreditCard => (
            &[
                "cc",
                "card",
                "creditcard",
                "cardnumber",
                "pan",
                "ccnum",
                "kreditkarte",
            ],
            false,
            true,
        ),
        PiiKind::Iban => (
            &[
                "iban",
                "account",
                "bank",
                "acct",
                "accountnumber",
                "konto",
                "kontonummer",
            ],
            false,
            true,
        ),
        PiiKind::Ssn => (&["ssn", "social", "nino", "nationalid"], false, true),
        PiiKind::Name => (
            &[
                "name",
                "firstname",
                "lastname",
                "surname",
                "givenname",
                "familyname",
                "fullname",
                "fname",
                "lname",
            ],
            true,
            false,
        ),
        PiiKind::Gender => (&["gender", "sex", "geschlecht"], false, true),
        PiiKind::Country => (&["country", "nation", "nationality", "land"], true, false),
        PiiKind::BirthDate => (
            &[
                "birth",
                "birthday",
                "birthdate",
                "dob",
                "dateofbirth",
                "geburt",
                "geburtsdatum",
            ],
            true,
            true,
        ),
        PiiKind::PostalCode => (&["zip", "zipcode", "postal", "postcode", "plz"], true, true),
        PiiKind::Address => (
            &[
                "address",
                "street",
                "addr",
                "strasse",
                "adresse",
                "anschrift",
            ],
            true,
            false,
        ),
    };
    let unless: &[&str] = match kind {
        PiiKind::Name => &[
            "file", "path", "table", "column", "field", "sheet", "host", "domain", "server",
            "database", "schema", "product", "item", "brand", "model", "event", "project", "datei",
            "tabelle", "spalte", "produkt", "artikel",
        ],
        PiiKind::Ip => &["version", "release", "build"],
        _ => &[],
    };
    KindSpec {
        keywords,
        unless,
        require_name,
        has_value,
    }
}

struct Patterns {
    email: Regex,
    ip: Regex,
    cc: Regex,
    iban: Regex,
    ssn: Regex,
    date: Regex,
    no_phone: Regex,
    postal: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        // Unanchored so a value embedded in free text (e.g. a comment) still
        // counts as a match.
        email: Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b").unwrap(),
        ip: Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").unwrap(),
        cc: Regex::new(r"\b\d{4}[ -]?\d{4}[ -]?\d{4}[ -]?\d{1,4}\b").unwrap(),
        iban: Regex::new(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]){10,30}\b").unwrap(),
        ssn: Regex::new(r"\b\d{3}-\d{2}-\d{4}\b").unwrap(),
        date: Regex::new(
            r"^\d{4}-\d{2}-\d{2}$|^\d{1,2}[./]\d{1,2}[./]\d{2,4}$|^\d{4}/\d{2}/\d{2}$",
        )
        .unwrap(),
        no_phone: Regex::new(concat!(
            r"^(?:19|20)\d{2}[-/. ]", // a year first: a date, a period, an invoice
            r"|^\d{1,2}[./]\d{1,2}[./](?:19|20)\d{2}\b", // 24.12.2024 18-30
            r"|^\d{1,3}(?:[ .]\d{3})+$", // 1 234 567
        ))
        .unwrap(),
        postal: Regex::new(r"^[A-Za-z0-9][A-Za-z0-9 -]{2,9}$").unwrap(),
    })
}

/// German + English gender tokens (the audience includes non-English locales).
const GENDER_TOKENS: &[&str] = &[
    "m",
    "f",
    "w",
    "d",
    "male",
    "female",
    "man",
    "woman",
    "männlich",
    "maennlich",
    "weiblich",
    "divers",
    "nonbinary",
    "non-binary",
    "nb",
    "other",
    "genderqueer",
    "trans",
];

/// Whether one cell value matches the kind's value pattern, in a column whose
/// header names the kind (`by_name`) or does not.
fn value_matches(kind: PiiKind, raw: &str, by_name: bool) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    let p = patterns();
    match kind {
        PiiKind::Email => p.email.is_match(s),
        PiiKind::Ip => p.ip.is_match(s),
        PiiKind::CreditCard => {
            !has_iban(s) && p.cc.find_iter(s).any(|m| id_checks::card_ok(m.as_str()))
        }
        PiiKind::Iban => has_iban(s),
        PiiKind::Ssn => p.ssn.is_match(s),
        PiiKind::BirthDate => p.date.is_match(s),
        PiiKind::PostalCode => p.postal.is_match(s) && s.chars().any(|c| c.is_ascii_digit()),
        PiiKind::Phone => is_phone(s, by_name),
        PiiKind::Gender => GENDER_TOKENS.contains(&s.to_lowercase().as_str()),
        // No value pattern.
        PiiKind::Name | PiiKind::Country | PiiKind::Address => false,
    }
}

/// An IBAN with its check digits right, together or in groups of four, alone
/// or inside a text.
fn has_iban(s: &str) -> bool {
    patterns().iban.find_iter(s).any(|m| {
        let found: String = m.as_str().split(' ').collect();
        // Words in capitals after it are caught too, so every length is tried.
        (15..=found.len()).any(|end| id_checks::iban_ok(&found[..end]))
    })
}

/// Whether `s` reads as a phone number: digits with a phone's punctuation.
///
/// Under a header that says phone, any 7 to 15 of them. Without one, only what
/// is written as a phone number is and nothing else: a `+` in front, a leading
/// zero, or groups that are no amount, date, coordinate, IP address, SSN or
/// barcode. Digits in one run are as good an order number.
fn is_phone(s: &str, by_name: bool) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^\+?\(?\d[\d\s()./-]{5,}\d$").unwrap());
    let p = patterns();
    if !re.is_match(s) || p.date.is_match(s) {
        return false;
    }
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count();
    if by_name || s.starts_with('+') {
        return (7..=15).contains(&digits);
    }
    if s.len() == digits {
        let national = s.starts_with('0') && !s.starts_with("00");
        return national && (10..=12).contains(&digits);
    }
    (8..=15).contains(&digits)
        && s.parse::<f64>().is_err()
        && !p.no_phone.is_match(s)
        && !p.ip.is_match(s)
        && !p.ssn.is_match(s)
        && !id_checks::gtin_ok(s)
}

/// The words of a header, folded: `Straße`, `firstName` and `KUNDEN_NAME` are
/// `strasse`, `first name` and `kunden name`.
fn header_words(header: &str) -> Vec<String> {
    let mut spaced = String::new();
    let mut before = ' ';
    for c in header.chars() {
        if c.is_uppercase() && before.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(c);
        before = c;
    }
    let folded = crate::data::country_match::normalise(&spaced).replace('\u{df}', "ss");
    folded
        .split(' ')
        .flat_map(|word| match word.strip_suffix("name") {
            Some(whose) => vec![whose, "name"],
            None => vec![word],
        })
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether the column header matches any of the kind's keywords: as a word, as
/// neighbouring words written together (`e_mail`), or, for a longer keyword,
/// as the start or end of a word (`Geburtstag`, `homephone`). Never in the
/// middle, which found `cell` in `cancelled` and `nation` in `destination`.
fn name_hit(keywords: &[&str], words: &[String]) -> bool {
    let joined = (0..words.len())
        .flat_map(|from| (from + 1..=words.len()).map(move |to| (from, to)))
        .map(|(from, to)| words[from..to].concat());
    let joined: Vec<String> = joined.collect();
    keywords.iter().any(|kw| {
        let part = kw.len() >= 5 && !["nation", "social", "account"].contains(kw);
        joined.iter().any(|w| w == kw)
            || (part && words.iter().any(|w| w.starts_with(kw) || w.ends_with(kw)))
    })
}

fn confidence(by_name: bool, value_match: f64) -> f64 {
    if value_match >= 0.6 {
        (value_match + if by_name { 0.2 } else { 0.0 }).min(1.0)
    } else if by_name {
        0.6 + 0.4 * value_match
    } else {
        value_match
    }
}

/// Scan every column; report the best-scoring PII kind (confidence >= 0.5) per
/// column. `sample_rows` caps how many non-empty cells are inspected per column.
pub fn scan_pii(table: &DataTable, sample_rows: usize) -> Vec<ColumnPii> {
    let mut out = Vec::new();
    for col in 0..table.col_count() {
        let header = table
            .columns
            .get(col)
            .map(|c| c.name.as_str())
            .unwrap_or("");
        let words = header_words(header);
        let cells: Vec<String> = (0..table.row_count())
            .filter_map(|r| match table.get(r, col) {
                Some(CellValue::Null) | None => None,
                Some(v) => {
                    let s = v.to_string();
                    if s.trim().is_empty() { None } else { Some(s) }
                }
            })
            .take(sample_rows)
            .collect();

        let mut best: Option<ColumnPii> = None;
        for kind in ALL_KINDS {
            let sp = spec(kind);
            if words.iter().any(|w| sp.unless.contains(&w.as_str())) {
                continue;
            }
            let by_name = name_hit(sp.keywords, &words);
            if sp.require_name && !by_name {
                continue;
            }
            let matched = if sp.has_value {
                cells
                    .iter()
                    .filter(|c| value_matches(kind, c, by_name))
                    .count()
            } else {
                0
            };
            let value_match = if cells.is_empty() {
                0.0
            } else {
                matched as f64 / cells.len() as f64
            };
            let conf = confidence(by_name, value_match);
            if conf >= 0.5 && best.as_ref().map(|b| conf > b.confidence).unwrap_or(true) {
                best = Some(ColumnPii {
                    column: col,
                    kind,
                    confidence: conf,
                    by_name,
                    value_match,
                    sampled: cells.len(),
                    matched,
                });
            }
        }
        if let Some(b) = best {
            out.push(b);
        }
    }
    out
}

/// Map findings to default anonymise rules (all kinds -> full Hash).
pub fn suggested_anon_rules(findings: &[ColumnPii]) -> Vec<AnonRule> {
    findings
        .iter()
        .map(|f| AnonRule {
            columns: vec![f.column],
            strategy: AnonStrategy::Hash {
                algo: HashAlgo::default(),
                length: None,
            },
            new_column: None,
        })
        .collect()
}

#[cfg(test)]
#[path = "pii_tests.rs"]
mod tests;
