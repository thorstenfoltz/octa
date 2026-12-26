//! Write changed cells into an existing `.xlsx` / `.xlsm` instead of over it.
//!
//! `data::sheet_origin::plan` says which cells; this streams the sheet's XML
//! through quick-xml rewriting only those `<c>` elements (the cell's `s` style
//! kept, an edited formula cell becomes a value), adds new rows below, updates
//! `<dimension>`, asks Excel to recalculate on open and drops the stale
//! calculation chain. A date going where text or a number stood adds a date
//! format to the workbook's cell formats (`xlsx_cell_formats`). A new name for a
//! column of an Excel table goes wherever the old one stood
//! (`xlsx_table_columns`). Every other part of the package (other sheets,
//! charts, pivot tables, macros) is copied byte for byte.

use crate::data::CellValue;
use crate::data::sheet_origin::{CellPatch, SheetPatch};
use crate::formats::xlsx_cell_formats::CellFormats;
use crate::formats::xlsx_table_columns::Renames;
use quick_xml::Reader;
use quick_xml::Writer;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Write};

/// Why a workbook cannot take a save into it. Nothing has been written.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    NotAWorkbook,
    Encrypted,
    /// Strict Open XML (ISO 29500 strict), whose namespaces this writer does not speak.
    Strict,
    NoSheet(String),
    /// The cell holds the formula other cells share (`B2` of `B2:B9`).
    SharedFormula(String),
    /// A new row or column would land on a cell that already holds something.
    Occupied(String),
    /// The cell names a column of an Excel table, which takes no empty, no
    /// repeated and no overlong name.
    TableName(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NotAWorkbook => write!(f, "the file is not a readable workbook"),
            Refusal::Encrypted => write!(f, "the workbook is protected with a password"),
            Refusal::Strict => write!(f, "the workbook is saved as Strict Open XML"),
            Refusal::NoSheet(s) => write!(f, "the sheet {s} is no longer in the file"),
            Refusal::SharedFormula(c) => write!(f, "cell {c} holds a formula other cells share"),
            Refusal::Occupied(c) => write!(
                f,
                "cell {c} beside or below the table already holds a value"
            ),
            Refusal::TableName(c) => write!(
                f,
                "cell {c} names a column of an Excel table, and such a name must be \
                 filled, used once and at most {} characters long",
                crate::formats::xlsx_table_columns::MAX_NAME
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// `A1`-style name of a 0-based cell position.
pub fn cell_name(row: u32, col: u32) -> String {
    let mut letters = Vec::new();
    let mut n = col + 1;
    while n > 0 {
        let rem = (n - 1) % 26;
        letters.push(b'A' + rem as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", String::from_utf8_lossy(&letters), row + 1)
}

/// 0-based position of an `A1`-style name.
pub(crate) fn parse_cell_name(name: &str) -> Option<(u32, u32)> {
    let split = name.bytes().position(|b| b.is_ascii_digit())?;
    let (letters, digits) = name.split_at(split);
    if letters.is_empty() {
        return None;
    }
    let mut col = 0u32;
    for b in letters.bytes() {
        let d = u32::from(b.to_ascii_uppercase().checked_sub(b'A')?);
        col = col.checked_mul(26)?.checked_add(d)?.checked_add(1)?;
    }
    let row: u32 = digits.parse().ok()?;
    Some((row.checked_sub(1)?, col - 1))
}

/// Excel's serial number for a date, time or duration cell. `None` for a date
/// before Excel's first day, which is written as text.
pub(crate) fn serial(value: &CellValue, date1904: bool) -> Option<f64> {
    use chrono::{NaiveDate, NaiveDateTime};
    let epoch = if date1904 {
        NaiveDate::from_ymd_opt(1904, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(1899, 12, 30)?
    };
    // Excel counts a 29 February 1900 that never was, so the days before it have
    // one less. Its day 0 is no date: it reads back as a time.
    let day = |n: f64| Some(if !date1904 && n < 61.0 { n - 1.0 } else { n }).filter(|n| *n >= 1.0);
    let days = |d: NaiveDate| day((d - epoch).num_days() as f64);
    match value {
        CellValue::Date(s) => days(NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?),
        CellValue::DateTime(s) => {
            let dt = [
                "%Y-%m-%d %H:%M:%S%.f",
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%d %H:%M",
            ]
            .iter()
            .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())?;
            let ms = (dt - epoch.and_hms_opt(0, 0, 0)?).num_milliseconds() as f64;
            day(ms / 86_400_000.0)
        }
        CellValue::Time(ns) | CellValue::Duration(ns) => {
            Some(*ns as f64 / 86_400e9).filter(|n| *n >= 0.0)
        }
        _ => None,
    }
}

pub(crate) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The prefix of an element name, with its colon (`x:`), or empty.
pub(crate) fn prefix_of(name: &str) -> String {
    match name.rfind(':') {
        Some(i) => name[..=i].to_string(),
        None => String::new(),
    }
}

pub(crate) fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .and_then(|a| unescaped(&a))
}

fn unescaped(a: &quick_xml::events::attributes::Attribute<'_>) -> Option<String> {
    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .ok()
        .map(|v| v.into_owned())
}

/// The package path a relationship `target` names, from the part folder
/// `base` (`xl`): absolute from the root, else relative with `..` collapsed.
pub(crate) fn resolve_target(base: &str, target: &str) -> String {
    let (start, rest) = match target.strip_prefix('/') {
        Some(abs) => (Vec::new(), abs),
        None => (base.split('/').filter(|s| !s.is_empty()).collect(), target),
    };
    let mut parts = start;
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Text as Excel stores it in XML: characters XML cannot hold (and a carriage
/// return, which a parser would turn into a line feed) as `_xHHHH_`, and the
/// underscore of a literal `_xHHHH_` as `_x005F_` so it survives the round trip.
pub(crate) fn xml_safe(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        let b = s.as_bytes();
        let literal = c == '_'
            && b.len() >= i + 7
            && b[i + 1] == b'x'
            && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
            && b[i + 6] == b'_';
        match c {
            _ if literal => out.push_str("_x005F_"),
            '\u{0}'..='\u{8}'
            | '\u{B}'
            | '\u{C}'
            | '\r'
            | '\u{E}'..='\u{1F}'
            | '\u{FFFE}'
            | '\u{FFFF}' => out.push_str(&format!("_x{:04X}_", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// The cells of one row still to write, by column.
type RowCells<'a> = BTreeMap<u32, &'a CellPatch>;

/// What the sheet says about a cell besides its value.
#[derive(Debug, Clone, Default)]
struct Own {
    style: Option<String>,
    is_text: bool,
}

impl Own {
    fn of(e: &BytesStart<'_>) -> Self {
        Self {
            style: attr(e, "s"),
            is_text: attr(e, "t").is_some_and(|t| matches!(&t[..], "s" | "inlineStr" | "str")),
        }
    }
}

struct Out<'f, W: Write> {
    w: Writer<W>,
    prefix: String,
    date1904: bool,
    formats: &'f mut CellFormats,
    /// The cells new ones copy their style from.
    styles: HashMap<(u32, u32), Own>,
}

impl<W: Write> Out<'_, W> {
    fn q(&self, local: &str) -> String {
        format!("{}{local}", self.prefix)
    }

    fn write_cell(&mut self, p: &CellPatch, own: Own) -> anyhow::Result<()> {
        let Own { mut style, is_text } = match p.style_from {
            Some(at) => self.styles.get(&at).cloned().unwrap_or_default(),
            None => own,
        };
        let number = |v: f64| v.is_finite().then(|| format!("{v}"));
        // Text Octa read as a date on opening: the column is text in the file
        // and stays it. Any other date is a real one, under a date format.
        let mut date = None;
        if !(p.was_temporal && is_text)
            && let Some(days) = serial(&p.value, self.date1904).and_then(number)
            && let Some(s) = self.formats.for_date(
                style.as_deref(),
                crate::formats::excel_reader::implicit_date_format(&p.value),
            )
        {
            style = Some(s);
            date = Some(days);
        }
        let c = self.q("c");
        let mut start = BytesStart::new(c.clone());
        start.push_attribute(("r", cell_name(p.row, p.col).as_str()));
        if let Some(s) = &style {
            start.push_attribute(("s", s.as_str()));
        }
        let (kind, text) = match &p.value {
            CellValue::Null => {
                self.w.write_event(Event::Empty(start))?;
                return Ok(());
            }
            CellValue::Bool(b) => (Some("b"), Some(if *b { "1" } else { "0" }.to_string())),
            CellValue::Int(i) if crate::data::float_holds(*i) => (None, Some(i.to_string())),
            CellValue::Float(f) => (None, number(*f)),
            _ => (None, date),
        };
        let v = self.q("v");
        match text {
            Some(text) => {
                if let Some(kind) = kind {
                    start.push_attribute(("t", kind));
                }
                self.w.write_event(Event::Start(start))?;
                self.w
                    .write_event(Event::Start(BytesStart::new(v.clone())))?;
                self.w.write_event(Event::Text(BytesText::new(&text)))?;
                self.w.write_event(Event::End(BytesEnd::new(v)))?;
            }
            None => {
                start.push_attribute(("t", "inlineStr"));
                self.w.write_event(Event::Start(start))?;
                let is = self.q("is");
                let t = self.q("t");
                self.w
                    .write_event(Event::Start(BytesStart::new(is.clone())))?;
                let mut t_start = BytesStart::new(t.clone());
                t_start.push_attribute(("xml:space", "preserve"));
                self.w.write_event(Event::Start(t_start))?;
                self.w
                    .write_event(Event::Text(BytesText::new(&xml_safe(&p.value.to_string()))))?;
                self.w.write_event(Event::End(BytesEnd::new(t)))?;
                self.w.write_event(Event::End(BytesEnd::new(is)))?;
            }
        }
        self.w.write_event(Event::End(BytesEnd::new(c)))?;
        Ok(())
    }

    fn write_row(&mut self, row: u32, cells: RowCells<'_>) -> anyhow::Result<()> {
        let name = self.q("row");
        let mut start = BytesStart::new(name.clone());
        start.push_attribute(("r", (row + 1).to_string().as_str()));
        self.w.write_event(Event::Start(start))?;
        for p in cells.into_values() {
            self.write_cell(p, Own::default())?;
        }
        self.w.write_event(Event::End(BytesEnd::new(name)))?;
        Ok(())
    }
}

/// A row's start tag without `spans`, which may no longer cover its cells.
fn without_spans(e: &BytesStart<'_>) -> BytesStart<'static> {
    let mut out = BytesStart::new(e.name().as_ref().to_string());
    for a in e.attributes().flatten() {
        if a.key.as_ref() != "spans" {
            out.push_attribute(a);
        }
    }
    out
}

/// `<dimension ref=..>` grown to take in `min` and `max` (first and last
/// row, column), or None when it already does.
fn grown_dimension(
    e: &BytesStart<'_>,
    min: (u32, u32),
    max: (u32, u32),
) -> Option<BytesStart<'static>> {
    let old = attr(e, "ref").unwrap_or_default();
    let mut parts = old.split(':');
    let old_first = parts.next().and_then(parse_cell_name).unwrap_or((0, 0));
    let old_last = parts.next().and_then(parse_cell_name).unwrap_or(old_first);
    let end = (old_last.0.max(max.0), old_last.1.max(max.1));
    let first = (old_first.0.min(min.0), old_first.1.min(min.1));
    if (first, end) == (old_first, old_last) {
        return None;
    }
    let mut out = BytesStart::new(e.name().as_ref().to_string());
    out.push_attribute((
        "ref",
        format!(
            "{}:{}",
            cell_name(first.0, first.1),
            cell_name(end.0, end.1)
        )
        .as_str(),
    ));
    Some(out)
}

/// Rewrite one worksheet part: `patch`'s cells written, everything else as it was.
pub(crate) fn rewrite_sheet<R: BufRead, W: Write>(
    xml: R,
    patch: &SheetPatch,
    date1904: bool,
    formats: &mut CellFormats,
    out: W,
) -> anyhow::Result<()> {
    let mut rows: BTreeMap<u32, RowCells<'_>> = BTreeMap::new();
    for p in &patch.cells {
        rows.entry(p.row).or_default().insert(p.col, p);
    }
    let max = patch
        .cells
        .iter()
        .fold((0, 0), |(r, c), p| (r.max(p.row), c.max(p.col)));
    let min = patch.cells.iter().fold((u32::MAX, u32::MAX), |(r, c), p| {
        (r.min(p.row), c.min(p.col))
    });
    let style_rows: HashSet<u32> = patch
        .cells
        .iter()
        .filter_map(|p| p.style_from.map(|(r, _)| r))
        .collect();

    let mut reader = Reader::from_reader(xml);
    let mut o = Out {
        w: Writer::new(out),
        prefix: String::new(),
        date1904,
        formats,
        styles: HashMap::new(),
    };
    let mut buf = Vec::new();
    let mut in_data = false;
    let mut row: Option<u32> = None;
    let mut last_row: Option<u32> = None;
    let mut last_col: Option<u32> = None;
    let mut pending: RowCells<'_> = BTreeMap::new();
    // While > 0 the original children of a replaced `<c>` are skipped.
    let mut skip = 0usize;
    let mut skipped: Option<(String, bool)> = None;
    loop {
        let ev = reader.read_event_into(&mut buf)?;
        if skip > 0 {
            if let Event::Start(e) | Event::Empty(e) = &ev
                && let Some((name, must_be_empty)) = &skipped
            {
                let qn = e.name();
                let l = local(qn.as_ref());
                if l == "f" && attr(e, "ref").is_some() {
                    anyhow::bail!(Refusal::SharedFormula(name.clone()));
                }
                if *must_be_empty && matches!(l, "v" | "is" | "f") {
                    anyhow::bail!(Refusal::Occupied(name.clone()));
                }
            }
            match ev {
                Event::Start(_) => skip += 1,
                Event::End(_) => skip -= 1,
                Event::Eof => anyhow::bail!("the sheet ends inside a cell"),
                _ => {}
            }
            buf.clear();
            continue;
        }
        // Taken before `ev` moves into the match below.
        let empty = matches!(ev, Event::Empty(_));
        match ev {
            Event::Eof => {
                if !rows.is_empty() {
                    anyhow::bail!("the sheet has no sheetData to write the new rows into");
                }
                break;
            }
            Event::Start(e) | Event::Empty(e) if local(e.name().as_ref()) == "dimension" => {
                let grown = (!patch.cells.is_empty())
                    .then(|| grown_dimension(&e, min, max))
                    .flatten()
                    .unwrap_or_else(|| e.into_owned());
                o.w.write_event(if empty {
                    Event::Empty(grown)
                } else {
                    Event::Start(grown)
                })?;
            }
            Event::Empty(e) if local(e.name().as_ref()) == "sheetData" => {
                o.prefix = prefix_of(e.name().as_ref());
                let name = e.name().as_ref().to_string();
                if rows.is_empty() {
                    o.w.write_event(Event::Empty(e))?;
                } else {
                    o.w.write_event(Event::Start(e))?;
                    for (r, cells) in std::mem::take(&mut rows) {
                        o.write_row(r, cells)?;
                    }
                    o.w.write_event(Event::End(BytesEnd::new(name)))?;
                }
            }
            Event::Start(e) if local(e.name().as_ref()) == "sheetData" => {
                o.prefix = prefix_of(e.name().as_ref());
                in_data = true;
                o.w.write_event(Event::Start(e))?;
            }
            Event::End(e) if local(e.name().as_ref()) == "sheetData" => {
                for (r, cells) in std::mem::take(&mut rows) {
                    o.write_row(r, cells)?;
                }
                in_data = false;
                o.w.write_event(Event::End(e))?;
            }
            Event::Start(e) | Event::Empty(e) if in_data && local(e.name().as_ref()) == "row" => {
                let r = attr(&e, "r")
                    .and_then(|v| v.parse::<u32>().ok())
                    .and_then(|n| n.checked_sub(1))
                    .unwrap_or_else(|| last_row.map_or(0, |l| l + 1));
                last_row = Some(r);
                last_col = None;
                // Whole rows the sheet does not have yet, above this one.
                let later = rows.split_off(&r);
                for (rr, cells) in std::mem::replace(&mut rows, later) {
                    o.write_row(rr, cells)?;
                }
                pending = rows.remove(&r).unwrap_or_default();
                let start = if pending.is_empty() {
                    e.into_owned()
                } else {
                    without_spans(&e)
                };
                if empty && pending.is_empty() {
                    o.w.write_event(Event::Empty(start))?;
                } else {
                    let name = start.name().as_ref().to_string();
                    o.w.write_event(Event::Start(start))?;
                    if empty {
                        for p in std::mem::take(&mut pending).into_values() {
                            o.write_cell(p, Own::default())?;
                        }
                        o.w.write_event(Event::End(BytesEnd::new(name)))?;
                    } else {
                        row = Some(r);
                    }
                }
            }
            Event::End(e) if row.is_some() && local(e.name().as_ref()) == "row" => {
                for p in std::mem::take(&mut pending).into_values() {
                    o.write_cell(p, Own::default())?;
                }
                row = None;
                o.w.write_event(Event::End(e))?;
            }
            Event::Start(e) | Event::Empty(e)
                if row.is_some() && local(e.name().as_ref()) == "c" =>
            {
                let r = row.unwrap_or(0);
                let col = attr(&e, "r")
                    .and_then(|v| parse_cell_name(&v))
                    .map(|(_, c)| c)
                    .unwrap_or_else(|| last_col.map_or(0, |l| l + 1));
                last_col = Some(col);
                let own = Own::of(&e);
                if style_rows.contains(&r) {
                    o.styles.insert((r, col), own.clone());
                }
                let later = pending.split_off(&col);
                for p in std::mem::replace(&mut pending, later).into_values() {
                    o.write_cell(p, Own::default())?;
                }
                match pending.remove(&col) {
                    Some(p) => {
                        o.write_cell(p, own)?;
                        if !empty {
                            skip = 1;
                            skipped = Some((cell_name(r, col), p.must_be_empty));
                        }
                    }
                    None if empty => o.w.write_event(Event::Empty(e))?,
                    None => o.w.write_event(Event::Start(e))?,
                }
            }
            other => o.w.write_event(other)?,
        }
        buf.clear();
    }
    Ok(())
}

/// Elements that follow `calcPr` in a workbook, in schema order.
const AFTER_CALC_PR: [&str; 9] = [
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// `xl/workbook.xml` with `fullCalcOnLoad="1"`, so Excel recalculates the
/// formulas that read the cells written.
pub(crate) fn full_calc_on_load(xml: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut reader = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut done = false;
    let mut prefix = String::new();
    let calc = |prefix: &str, from: Option<&BytesStart<'_>>| {
        let mut e = BytesStart::new(format!("{prefix}calcPr"));
        if let Some(from) = from {
            for a in from.attributes().flatten() {
                if a.key.as_ref() != "fullCalcOnLoad" {
                    e.push_attribute(a);
                }
            }
        }
        e.push_attribute(("fullCalcOnLoad", "1"));
        e
    };
    loop {
        let ev = reader.read_event_into(&mut buf)?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => {
                let qn = e.name();
                let l = local(qn.as_ref());
                if depth == 0 {
                    prefix = prefix_of(qn.as_ref());
                }
                let start = matches!(ev, Event::Start(_));
                if depth == 1 && l == "calcPr" {
                    let new = calc(&prefix, Some(e));
                    w.write_event(if start {
                        Event::Start(new)
                    } else {
                        Event::Empty(new)
                    })?;
                    done = true;
                    depth += usize::from(start);
                    buf.clear();
                    continue;
                }
                if depth == 1 && !done && AFTER_CALC_PR.contains(&l) {
                    w.write_event(Event::Empty(calc(&prefix, None)))?;
                    done = true;
                }
                depth += usize::from(start);
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 0 && !done {
                    w.write_event(Event::Empty(calc(&prefix, None)))?;
                    done = true;
                }
            }
            _ => {}
        }
        w.write_event(ev)?;
        buf.clear();
    }
    Ok(w.into_inner())
}

/// `xml` without the `element`s whose `attr_name` `matches`: the calcChain's
/// relationship and content type. The chain lists formula cells, and one that
/// lists a cell now holding a value makes Excel repair the file.
pub(crate) fn without_calc_chain(
    xml: &[u8],
    element: &str,
    attr_name: &str,
    matches: impl Fn(&str) -> bool,
) -> anyhow::Result<Vec<u8>> {
    let mut reader = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let mut buf = Vec::new();
    let mut skip = 0usize;
    loop {
        let ev = reader.read_event_into(&mut buf)?;
        if skip > 0 {
            match ev {
                Event::Start(_) => skip += 1,
                Event::End(_) => skip -= 1,
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
            continue;
        }
        match &ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e)
                if local(e.name().as_ref()) == element
                    && attr(e, attr_name).is_some_and(|v| matches(&v)) =>
            {
                skip = usize::from(matches!(ev, Event::Start(_)));
                buf.clear();
                continue;
            }
            _ => {}
        }
        w.write_event(ev)?;
        buf.clear();
    }
    Ok(w.into_inner())
}

/// Where every writer we know puts the cell formats, as with the workbook part.
const STYLES_PART: &str = "xl/styles.xml";

const STRICT_NS: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";

/// Where a sheet's part is in the package, and the workbook's date system.
pub(crate) struct Located {
    pub(crate) sheet_part: String,
    pub(crate) date1904: bool,
}

pub(crate) fn read_entry<R: std::io::Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Vec<u8>, Refusal> {
    let mut f = zip.by_name(name).map_err(|_| Refusal::NotAWorkbook)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut f, &mut bytes).map_err(|_| Refusal::NotAWorkbook)?;
    Ok(bytes)
}

// ponytail: the workbook part is taken to be `xl/workbook.xml`, where every
// writer we know puts it; follow `_rels/.rels` if a file ever puts it elsewhere.
pub(crate) fn locate<R: std::io::Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    sheet: &str,
) -> Result<Located, Refusal> {
    let wb = read_entry(zip, "xl/workbook.xml")?;
    let mut reader = Reader::from_reader(&wb[..]);
    let mut buf = Vec::new();
    let mut date1904 = false;
    let mut rid = None;
    loop {
        match reader
            .read_event_into(&mut buf)
            .map_err(|_| Refusal::NotAWorkbook)?
        {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => {
                if e.attributes()
                    .flatten()
                    .any(|a| a.value.as_ref() == STRICT_NS)
                {
                    return Err(Refusal::Strict);
                }
                let qn = e.name();
                match local(qn.as_ref()) {
                    "workbookPr" => {
                        date1904 = attr(&e, "date1904").is_some_and(|v| v == "1" || v == "true");
                    }
                    "sheet" => {
                        let name = attr(&e, "name");
                        if name.as_deref() == Some(sheet) {
                            rid = e
                                .attributes()
                                .flatten()
                                .find(|a| a.key.as_ref().ends_with(":id") || a.key.as_ref() == "id")
                                .and_then(|a| unescaped(&a));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        buf.clear();
    }
    let rid = rid.ok_or_else(|| Refusal::NoSheet(sheet.to_string()))?;
    let rels = read_entry(zip, "xl/_rels/workbook.xml.rels")?;
    let mut reader = Reader::from_reader(&rels[..]);
    buf.clear();
    let mut target = None;
    loop {
        match reader
            .read_event_into(&mut buf)
            .map_err(|_| Refusal::NotAWorkbook)?
        {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e)
                if local(e.name().as_ref()) == "Relationship"
                    && attr(&e, "Id").as_deref() == Some(&rid[..]) =>
            {
                target = attr(&e, "Target");
            }
            _ => {}
        }
        buf.clear();
    }
    let target = target.ok_or_else(|| Refusal::NoSheet(sheet.to_string()))?;
    let sheet_part = resolve_target("xl", &target);
    if zip.by_name(&sheet_part).is_err() {
        return Err(Refusal::NoSheet(sheet.to_string()));
    }
    Ok(Located {
        sheet_part,
        date1904,
    })
}

/// The calcChain part, through the workbook's relationship to it; the usual
/// name when there is none.
fn calc_chain_part<R: std::io::Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>) -> String {
    let mut part = "xl/calcChain.xml".to_string();
    let Ok(rels) = read_entry(zip, "xl/_rels/workbook.xml.rels") else {
        return part;
    };
    let mut reader = Reader::from_reader(&rels[..]);
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e)
                if local(e.name().as_ref()) == "Relationship"
                    && attr(&e, "Type").is_some_and(|t| t.ends_with("/calcChain")) =>
            {
                if let Some(t) = attr(&e, "Target") {
                    part = resolve_target("xl", &t);
                }
            }
            _ => {}
        }
        buf.clear();
    }
    part
}

fn open_zip(
    path: &std::path::Path,
) -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>, Refusal> {
    if crate::formats::decrypt::xlsx_needs_passphrase(path).unwrap_or(false) {
        return Err(Refusal::Encrypted);
    }
    let file = std::fs::File::open(path).map_err(|_| Refusal::NotAWorkbook)?;
    zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|_| Refusal::NotAWorkbook)
}

/// Whether `patch` can go into the workbook at `path`, from its index alone.
pub fn check(path: &std::path::Path, patch: &SheetPatch) -> Result<(), Refusal> {
    locate(&mut open_zip(path)?, &patch.sheet).map(|_| ())
}

/// Write `patch` into the workbook at `path`, through a temp file renamed
/// over it, so a refusal or an error leaves the file as it was.
pub fn apply(path: &std::path::Path, patch: &SheetPatch) -> anyhow::Result<()> {
    use anyhow::Context;
    let mut index = open_zip(path)?;
    let located = locate(&mut index, &patch.sheet)?;
    let chain_part = calc_chain_part(&mut index);
    let mut formats = match read_entry(&mut index, STYLES_PART) {
        Ok(xml) => CellFormats::read(xml).context("reading the cell formats")?,
        Err(_) => CellFormats::default(),
    };
    let names = Renames::find(&mut index, &located.sheet_part, patch)?;
    let patch = &*names.headers_as_text(patch);
    let comment = index.comment().to_vec();
    drop(index);
    crate::formats::write_atomically(path, |tmp| {
        let file =
            std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mut zip =
            zip::ZipArchive::new(std::io::BufReader::new(file)).context("reading the workbook")?;
        let mut out = zip::ZipWriter::new(
            std::fs::File::create(tmp).with_context(|| format!("creating {}", tmp.display()))?,
        );
        let deflated: zip::write::FileOptions<'_, '_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        out.set_raw_comment(comment.into())?;
        for i in 0..zip.len() {
            let name = zip
                .by_index_raw(i)?
                .name()
                .context("reading an entry name")?
                .to_string();
            match name.as_str() {
                // Written last: the sheet says which formats it needs.
                n if n == chain_part || n == STYLES_PART => {}
                n if n == located.sheet_part => {
                    let entry = std::io::BufReader::new(zip.by_index(i)?);
                    // Formulas on a renamed table column first, on disk: the
                    // sheet can be larger than memory should hold.
                    let xml: Box<dyn BufRead> = if names.is_empty() {
                        Box::new(entry)
                    } else {
                        let mut renamed = tempfile::tempfile().context("making a temp file")?;
                        names.rewrite(n, entry, std::io::BufWriter::new(&mut renamed))?;
                        std::io::Seek::rewind(&mut renamed)?;
                        Box::new(std::io::BufReader::new(renamed))
                    };
                    out.start_file(n, deflated)?;
                    rewrite_sheet(xml, patch, located.date1904, &mut formats, &mut out)?;
                }
                "xl/workbook.xml" | "xl/_rels/workbook.xml.rels" | "[Content_Types].xml" => {
                    let mut bytes = Vec::new();
                    std::io::Read::read_to_end(&mut zip.by_index(i)?, &mut bytes)?;
                    let new = match name.as_str() {
                        "xl/workbook.xml" => {
                            let mut renamed = Vec::new();
                            names.rewrite(&name, &bytes[..], &mut renamed)?;
                            full_calc_on_load(&renamed)?
                        }
                        "xl/_rels/workbook.xml.rels" => {
                            without_calc_chain(&bytes, "Relationship", "Type", |v| {
                                v.ends_with("/calcChain")
                            })?
                        }
                        _ => without_calc_chain(&bytes, "Override", "PartName", |v| {
                            v.strip_prefix('/') == Some(chain_part.as_str())
                        })?,
                    };
                    out.start_file(name.as_str(), deflated)?;
                    out.write_all(&new)?;
                }
                // A part that uses a renamed table column: read once to see
                // whether it does, so any other is copied as it is.
                n if !names.is_empty()
                    && n.ends_with(".xml")
                    && names
                        .rewrite(
                            n,
                            std::io::BufReader::new(zip.by_index(i)?),
                            std::io::sink(),
                        )
                        .unwrap_or(false) =>
                {
                    out.start_file(n, deflated)?;
                    names.rewrite(n, std::io::BufReader::new(zip.by_index(i)?), &mut out)?;
                }
                _ => out
                    .raw_copy_file(zip.by_index_raw(i)?)
                    .context("copying an entry")?,
            }
        }
        match formats.into_xml()? {
            Some(xml) => {
                out.start_file(STYLES_PART, deflated)?;
                out.write_all(&xml)?;
            }
            None => {
                if let Some(i) = zip.index_for_name(STYLES_PART) {
                    out.raw_copy_file(zip.by_index_raw(i)?)
                        .context("copying the cell formats")?;
                }
            }
        }
        out.finish().context("finishing the workbook")?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "xlsx_patch_tests.rs"]
mod tests;
