//! SEPA credit transfer files (ISO 20022 `pain.001`): the rows of a table as
//! payments, written as the XML a bank's online banking imports. One payment
//! per row, one debtor account, one execution date, euro only.
//!
//! Everything is checked before anything is written: every IBAN by its
//! check digits, BIC shape, amounts above zero with at most two decimals,
//! name and reference lengths after the names are written in the SEPA
//! character set. Any problem means no file, and every problem is listed
//! with its row number, so a run is fixed in one go. Shared by the GUI
//! (File > SEPA transfer file...), `--sepa` and the MCP tool
//! `sepa_transfer`.

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::data::id_checks::IdKind;
use crate::data::num_parse::{NumberOutcome, infer_column};
use crate::data::reference::Pick;
use crate::data::{CellValue, DataTable};
use crate::i18n::t;

/// The two versions banks take. `.09` is the current one (German banks
/// since November 2025); `.03` is for banks that have not moved yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Version {
    #[default]
    V09,
    V03,
}

impl Version {
    pub const ALL: [Version; 2] = [Version::V09, Version::V03];

    pub fn id(self) -> &'static str {
        match self {
            Version::V09 => "pain.001.001.09",
            Version::V03 => "pain.001.001.03",
        }
    }

    /// `09`, `9`, `03`, `3` or the full name.
    pub fn parse(text: &str) -> Option<Version> {
        let t = text.trim().to_ascii_lowercase();
        let t = t.strip_prefix("pain.001.001.").unwrap_or(&t);
        match t {
            "09" | "9" => Some(Version::V09),
            "03" | "3" => Some(Version::V03),
            _ => None,
        }
    }
}

/// The account the money leaves. Kept in Settings after a file is written,
/// so the next file starts with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Debtor {
    pub name: String,
    pub iban: String,
    /// Empty when the bank needs none (any SEPA bank since 2016).
    pub bic: String,
}

/// Where each part of a payment comes from.
#[derive(Debug, Clone)]
pub struct SepaSpec {
    pub debtor: Debtor,
    pub execution: NaiveDate,
    pub version: Version,
    pub name: Pick,
    pub iban: Pick,
    pub amount: Pick,
    pub bic: Option<Pick>,
    pub reference: Option<Pick>,
    pub end_to_end: Option<usize>,
}

/// One reason not to write the file. `row` counts from 1, as the table's
/// row numbers do; `None` is about the debtor or the file as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub row: Option<usize>,
    pub key: &'static str,
    pub value: String,
}

impl Problem {
    pub fn text(&self) -> String {
        t(self.key)
            .replace("{row}", &self.row.map_or(String::new(), |r| r.to_string()))
            .replace("{value}", &self.value)
    }
}

/// A written file and what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub xml: String,
    pub payments: usize,
    pub total_cents: i64,
}

pub const NAME_MAX: usize = 70;
pub const REFERENCE_MAX: usize = 140;
pub const ID_MAX: usize = 35;
/// 999,999,999.99 EUR, the largest amount the schema allows.
const CENTS_MAX: i64 = 99_999_999_999;

struct Payment {
    name: String,
    iban: String,
    bic: Option<String>,
    cents: i64,
    reference: Option<String>,
    end_to_end: Option<String>,
}

/// `cents` as the schema writes it: `1234.50`.
pub fn format_amount(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// `text` in the SEPA character set (`a-z A-Z 0-9 / - ? : ( ) . , ' +` and
/// space), which every bank takes: German umlauts as two letters (`ä` as
/// `ae`), accents dropped, `&` as `+`, `€` as `EUR`, anything else a space.
pub fn latin(text: &str) -> String {
    let mut wide = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ä' => wide.push_str("ae"),
            'ö' => wide.push_str("oe"),
            'ü' => wide.push_str("ue"),
            'Ä' => wide.push_str("Ae"),
            'Ö' => wide.push_str("Oe"),
            'Ü' => wide.push_str("Ue"),
            'ß' => wide.push_str("ss"),
            'æ' => wide.push_str("ae"),
            'Æ' => wide.push_str("AE"),
            'œ' => wide.push_str("oe"),
            'Œ' => wide.push_str("OE"),
            'ø' => wide.push('o'),
            'Ø' => wide.push('O'),
            'ł' => wide.push('l'),
            'Ł' => wide.push('L'),
            'đ' | 'ð' => wide.push('d'),
            'Đ' | 'Ð' => wide.push('D'),
            'þ' => wide.push_str("th"),
            'Þ' => wide.push_str("Th"),
            'ı' => wide.push('i'),
            '&' => wide.push('+'),
            '€' => wide.push_str("EUR"),
            c => wide.push(c),
        }
    }
    let mut out = String::with_capacity(wide.len());
    for c in wide.nfd() {
        if unicode_normalization::char::is_combining_mark(c) {
            continue;
        }
        let keep = c.is_ascii_alphanumeric() || "/-?:().,'+ ".contains(c);
        let c = if keep { c } else { ' ' };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(c);
    }
    out.trim_end().to_string()
}

/// A BIC as banks write it: 8 or 11 letters and digits, the first six
/// letters (bank and country).
pub fn bic_ok(bic: &str) -> bool {
    let b = bic.as_bytes();
    (b.len() == 8 || b.len() == 11)
        && b[..6].iter().all(u8::is_ascii_uppercase)
        && b[6..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_ascii_uppercase()
}

/// The amount text without a euro mark around it.
fn amount_core(text: &str) -> &str {
    let t = text.trim();
    let t = t.strip_prefix('€').unwrap_or(t);
    let t = t.strip_suffix('€').unwrap_or(t);
    let t = t
        .strip_prefix("EUR")
        .or_else(|| t.strip_prefix("eur"))
        .unwrap_or(t);
    let t = t
        .strip_suffix("EUR")
        .or_else(|| t.strip_suffix("eur"))
        .unwrap_or(t);
    t.trim()
}

/// A number as whole cents, or why it is no amount.
fn cents_of(v: f64) -> Result<i64, &'static str> {
    if v.is_nan() || v <= 0.0 {
        return Err("sepa.p_amount_positive");
    }
    let hundred = v * 100.0;
    let c = hundred.round();
    // Float noise (0.1 + 0.2) is far below a thousandth of a cent; a third
    // decimal is not.
    if (hundred - c).abs() > 1e-3 {
        return Err("sepa.p_amount_cents");
    }
    if c > CENTS_MAX as f64 {
        return Err("sepa.p_amount_large");
    }
    Ok(c as i64)
}

fn text_of(cell: Option<&CellValue>) -> String {
    match cell {
        None | Some(CellValue::Null) => String::new(),
        Some(v) => v.to_string().trim().to_string(),
    }
}

/// The payments of `rows` (indices into `table`, in that order) as a
/// `pain.001` file, or every problem found. `now` names the file and is the
/// earliest execution date.
pub fn build(
    table: &DataTable,
    rows: &[usize],
    spec: &SepaSpec,
    now: NaiveDateTime,
) -> Result<Built, Vec<Problem>> {
    let mut problems = Vec::new();
    let mut whole = |key, value: &str| {
        problems.push(Problem {
            row: None,
            key,
            value: value.to_string(),
        })
    };

    let debtor_name = latin(&spec.debtor.name);
    if debtor_name.is_empty() {
        whole("sepa.p_debtor_name", "");
    } else if debtor_name.chars().count() > NAME_MAX {
        whole("sepa.p_debtor_name_long", &debtor_name);
    }
    let debtor_iban = compact(&spec.debtor.iban);
    if !IdKind::Iban.check(&debtor_iban) {
        whole("sepa.p_debtor_iban", spec.debtor.iban.trim());
    }
    let debtor_bic = compact(&spec.debtor.bic);
    if !debtor_bic.is_empty() && !bic_ok(&debtor_bic) {
        whole("sepa.p_debtor_bic", spec.debtor.bic.trim());
    }
    if spec.execution < now.date() {
        whole("sepa.p_date_past", &spec.execution.to_string());
    }
    let pick_ok = |p: &Pick| match p {
        Pick::Column(c) => *c < table.col_count(),
        Pick::Fixed(_) => true,
    };
    let picks = [Some(&spec.name), Some(&spec.iban), Some(&spec.amount)];
    let optional = [spec.bic.as_ref(), spec.reference.as_ref()];
    if picks
        .iter()
        .chain(optional.iter())
        .flatten()
        .any(|p| !pick_ok(p))
        || spec.end_to_end.is_some_and(|c| c >= table.col_count())
    {
        whole("sepa.p_no_column", "");
        return Err(problems);
    }

    // The decimal style of a text amount column is settled over the whole
    // column, as on load: `1,200` is twelve hundred or one point two only
    // by what the other values say.
    let amount_texts: Vec<Option<String>> = match &spec.amount {
        Pick::Column(c) => rows
            .iter()
            .map(|&r| match table.get(r, *c) {
                Some(CellValue::String(s)) => Some(amount_core(s).to_string()),
                _ => None,
            })
            .collect(),
        Pick::Fixed(_) => Vec::new(),
    };
    let refs: Vec<Option<&str>> = amount_texts.iter().map(|v| v.as_deref()).collect();
    let style = match infer_column(&refs) {
        NumberOutcome::Promote(s) => Some(s),
        _ => None,
    };

    let value = |pick: &Pick, r: usize| match pick {
        Pick::Column(c) => text_of(table.get(r, *c)),
        Pick::Fixed(v) => v.trim().to_string(),
    };
    let mut payments = Vec::new();
    for (i, &r) in rows.iter().enumerate() {
        let name = value(&spec.name, r);
        let iban = value(&spec.iban, r);
        let amount_cell = match &spec.amount {
            Pick::Column(c) => table.get(r, *c).cloned().unwrap_or(CellValue::Null),
            Pick::Fixed(v) => CellValue::String(v.clone()),
        };
        let amount_text = text_of(Some(&amount_cell));
        // A row with nothing to pay is a blank line, not a mistake.
        if name.is_empty() && iban.is_empty() && amount_text.is_empty() {
            continue;
        }
        let row = Some(r + 1);
        let mut say = |key, value: &str| {
            problems.push(Problem {
                row,
                key,
                value: value.to_string(),
            })
        };

        let name = latin(&name);
        if name.is_empty() {
            say("sepa.p_name", "");
        } else if name.chars().count() > NAME_MAX {
            say("sepa.p_name_long", &name);
        }
        let iban_c = compact(&iban);
        if iban_c.is_empty() {
            say("sepa.p_iban_empty", "");
        } else if !IdKind::Iban.check(&iban_c) {
            say("sepa.p_iban", &iban);
        }
        let bic = spec.bic.as_ref().map(|p| compact(&value(p, r)));
        if let Some(b) = &bic
            && !b.is_empty()
            && !bic_ok(b)
        {
            say("sepa.p_bic", b);
        }
        let number = match &amount_cell {
            CellValue::Int(n) => Some(*n as f64),
            CellValue::Float(f) => Some(*f),
            CellValue::String(_) => {
                let core = match &spec.amount {
                    Pick::Column(_) => amount_texts[i].clone().unwrap_or_default(),
                    Pick::Fixed(v) => amount_core(v).to_string(),
                };
                crate::data::units::number(&core, style)
            }
            _ => None,
        };
        let cents = match number.map(cents_of) {
            Some(Ok(c)) => Some(c),
            Some(Err(key)) => {
                say(key, &amount_text);
                None
            }
            None if amount_text.is_empty() => {
                say("sepa.p_amount_empty", "");
                None
            }
            None => {
                say("sepa.p_amount", &amount_text);
                None
            }
        };
        let reference = spec
            .reference
            .as_ref()
            .map(|p| latin(&value(p, r)))
            .filter(|s| !s.is_empty());
        if let Some(text) = &reference
            && text.chars().count() > REFERENCE_MAX
        {
            say("sepa.p_reference_long", text);
        }
        let end_to_end = spec
            .end_to_end
            .map(|c| latin(&text_of(table.get(r, c))))
            .filter(|s| !s.is_empty());
        if let Some(id) = &end_to_end
            && id.chars().count() > ID_MAX
        {
            say("sepa.p_end_to_end", id);
        }
        if let Some(cents) = cents {
            payments.push(Payment {
                name,
                iban: iban_c,
                bic: bic.filter(|b| !b.is_empty()),
                cents,
                reference,
                end_to_end,
            });
        }
    }
    if payments.is_empty() && problems.iter().all(|p| p.row.is_none()) {
        problems.push(Problem {
            row: None,
            key: "sepa.p_no_rows",
            value: String::new(),
        });
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let total_cents: i64 = payments.iter().map(|p| p.cents).sum();
    let debtor = Debtor {
        name: debtor_name,
        iban: debtor_iban,
        bic: debtor_bic,
    };
    Ok(Built {
        xml: write_xml(spec, &debtor, &payments, total_cents, now),
        payments: payments.len(),
        total_cents,
    })
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
}

fn write_xml(
    spec: &SepaSpec,
    debtor: &Debtor,
    payments: &[Payment],
    total_cents: i64,
    now: NaiveDateTime,
) -> String {
    let v = spec.version;
    let bic_tag = match v {
        Version::V09 => "BICFI",
        Version::V03 => "BIC",
    };
    let agent = |bic: &str| {
        if bic.is_empty() {
            "<FinInstnId><Othr><Id>NOTPROVIDED</Id></Othr></FinInstnId>".to_string()
        } else {
            format!("<FinInstnId><{bic_tag}>{bic}</{bic_tag}></FinInstnId>")
        }
    };
    let date = match v {
        Version::V09 => format!("<Dt>{}</Dt>", spec.execution),
        Version::V03 => spec.execution.to_string(),
    };
    let msg_id = format!("OCTA-{}", now.format("%Y%m%d-%H%M%S"));
    let count = payments.len();
    let total = format_amount(total_cents);
    let name = esc(&debtor.name);
    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    x.push_str(&format!(
        "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:{}\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n",
        v.id()
    ));
    x.push_str("  <CstmrCdtTrfInitn>\n    <GrpHdr>\n");
    x.push_str(&format!("      <MsgId>{msg_id}</MsgId>\n"));
    x.push_str(&format!(
        "      <CreDtTm>{}</CreDtTm>\n",
        now.format("%Y-%m-%dT%H:%M:%S")
    ));
    x.push_str(&format!("      <NbOfTxs>{count}</NbOfTxs>\n"));
    x.push_str(&format!("      <CtrlSum>{total}</CtrlSum>\n"));
    x.push_str(&format!("      <InitgPty><Nm>{name}</Nm></InitgPty>\n"));
    x.push_str("    </GrpHdr>\n    <PmtInf>\n");
    x.push_str(&format!("      <PmtInfId>{msg_id}-1</PmtInfId>\n"));
    x.push_str("      <PmtMtd>TRF</PmtMtd>\n");
    x.push_str(&format!("      <NbOfTxs>{count}</NbOfTxs>\n"));
    x.push_str(&format!("      <CtrlSum>{total}</CtrlSum>\n"));
    x.push_str("      <PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl></PmtTpInf>\n");
    x.push_str(&format!("      <ReqdExctnDt>{date}</ReqdExctnDt>\n"));
    x.push_str(&format!("      <Dbtr><Nm>{name}</Nm></Dbtr>\n"));
    x.push_str(&format!(
        "      <DbtrAcct><Id><IBAN>{}</IBAN></Id></DbtrAcct>\n",
        debtor.iban
    ));
    x.push_str(&format!(
        "      <DbtrAgt>{}</DbtrAgt>\n",
        agent(&debtor.bic)
    ));
    x.push_str("      <ChrgBr>SLEV</ChrgBr>\n");
    for p in payments {
        x.push_str("      <CdtTrfTxInf>\n");
        x.push_str(&format!(
            "        <PmtId><EndToEndId>{}</EndToEndId></PmtId>\n",
            esc(p.end_to_end.as_deref().unwrap_or("NOTPROVIDED"))
        ));
        x.push_str(&format!(
            "        <Amt><InstdAmt Ccy=\"EUR\">{}</InstdAmt></Amt>\n",
            format_amount(p.cents)
        ));
        if let Some(bic) = &p.bic {
            x.push_str(&format!("        <CdtrAgt>{}</CdtrAgt>\n", agent(bic)));
        }
        x.push_str(&format!("        <Cdtr><Nm>{}</Nm></Cdtr>\n", esc(&p.name)));
        x.push_str(&format!(
            "        <CdtrAcct><Id><IBAN>{}</IBAN></Id></CdtrAcct>\n",
            p.iban
        ));
        if let Some(r) = &p.reference {
            x.push_str(&format!(
                "        <RmtInf><Ustrd>{}</Ustrd></RmtInf>\n",
                esc(r)
            ));
        }
        x.push_str("      </CdtTrfTxInf>\n");
    }
    x.push_str("    </PmtInf>\n  </CstmrCdtTrfInitn>\n</Document>\n");
    x
}

/// A plain account of `problems` for stderr and tool errors: one line each.
pub fn problem_lines(problems: &[Problem]) -> String {
    problems
        .iter()
        .map(Problem::text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The status line after a file was written.
pub fn summary(built: &Built) -> String {
    t("sepa.done")
        .replace("{n}", &built.payments.to_string())
        .replace("{total}", &format_amount(built.total_cents))
}

#[cfg(test)]
#[path = "sepa_tests.rs"]
mod tests;
