//! The cell formats of a workbook (`xl/styles.xml`) and the date formats a
//! save into it adds, so a date going where text or a number stood is a real
//! date and not a bare count of days. Everything else a cell's format says
//! (font, colour, border) is copied into the added one.

use super::xlsx_patch::{attr, local, prefix_of};
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::{Reader, Writer};

/// One `<xf>` of `<cellXfs>`, the format a cell's `s` counts to.
struct CellFormat {
    /// The element and what is in it, as read.
    events: Vec<Event<'static>>,
    shows_date: bool,
}

#[derive(Default)]
pub(crate) struct CellFormats {
    xml: Vec<u8>,
    formats: Vec<CellFormat>,
    /// The file's own number formats, id and code.
    codes: Vec<(u32, String)>,
    /// Formats to add: the one copied, and the number format it gets.
    added: Vec<(usize, &'static str)>,
}

/// Whether a number format Excel has built in shows a date or a time.
fn built_in_date(id: u32) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

/// Whether a number format code shows a date or a time: it holds one of the
/// letters y m d h s outside quotes, escapes and `[Red]`-like brackets.
/// `[h]` is hours past 24.
fn shows_date(code: &str) -> bool {
    let is_part = |c: char| matches!(c.to_ascii_lowercase(), 'y' | 'm' | 'd' | 'h' | 's');
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => while chars.next().is_some_and(|c| c != '"') {},
            '\\' | '_' | '*' => {
                chars.next();
            }
            '[' => {
                let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
                if !inside.is_empty() && inside.chars().all(is_part) {
                    return true;
                }
            }
            c if is_part(c) => return true,
            _ => {}
        }
    }
    false
}

impl CellFormats {
    pub(crate) fn read(xml: Vec<u8>) -> anyhow::Result<Self> {
        let mut out = Self::default();
        let mut reader = Reader::from_reader(&xml[..]);
        let mut buf = Vec::new();
        // The names of the elements around the current one.
        let mut path: Vec<String> = Vec::new();
        let mut ids: Vec<u32> = Vec::new();
        loop {
            let ev = reader.read_event_into(&mut buf)?.into_owned();
            let in_formats = path.get(1).is_some_and(|n| n == "cellXfs");
            match &ev {
                Event::Eof => break,
                Event::Start(e) | Event::Empty(e) => {
                    let name = local(e.name().as_ref()).to_string();
                    let id = || attr(e, "numFmtId").and_then(|v| v.parse::<u32>().ok());
                    if path.len() == 2 && path[1] == "numFmts" && name == "numFmt" {
                        out.codes
                            .push((id().unwrap_or(0), attr(e, "formatCode").unwrap_or_default()));
                    }
                    if in_formats && path.len() == 2 {
                        ids.push(id().unwrap_or(0));
                        out.formats.push(CellFormat {
                            events: vec![ev.clone()],
                            shows_date: false,
                        });
                    } else if in_formats && let Some(f) = out.formats.last_mut() {
                        f.events.push(ev.clone());
                    }
                    if matches!(ev, Event::Start(_)) {
                        path.push(name);
                    }
                }
                Event::End(_) => {
                    path.pop();
                    if path.get(1).is_some_and(|n| n == "cellXfs")
                        && let Some(f) = out.formats.last_mut()
                    {
                        f.events.push(ev.clone());
                    }
                }
                _ => {}
            }
            buf.clear();
        }
        for (f, id) in out.formats.iter_mut().zip(ids) {
            f.shows_date = match out.codes.iter().find(|(i, _)| *i == id) {
                Some((_, code)) => shows_date(code),
                None => built_in_date(id),
            };
        }
        out.xml = xml;
        Ok(out)
    }

    /// The format of a cell that holds a date: `own` when it shows dates
    /// already, else `own` with the number format `code`. `None` when the
    /// workbook has no cell formats to add one to.
    pub(crate) fn for_date(&mut self, own: Option<&str>, code: &'static str) -> Option<String> {
        let from = own.and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
        if self.formats.get(from)?.shows_date {
            return Some(from.to_string());
        }
        let wanted = (from, code);
        let at = self
            .added
            .iter()
            .position(|a| *a == wanted)
            .unwrap_or_else(|| {
                self.added.push(wanted);
                self.added.len() - 1
            });
        Some((self.formats.len() + at).to_string())
    }

    /// `xl/styles.xml` with the added formats, `None` when there are none.
    pub(crate) fn into_xml(self) -> anyhow::Result<Option<Vec<u8>>> {
        if self.added.is_empty() {
            return Ok(None);
        }
        // Ids up to 163 are Excel's own.
        let mut next = self
            .codes
            .iter()
            .map(|(i, _)| i + 1)
            .max()
            .unwrap_or(0)
            .max(164);
        let mut new_codes: Vec<(u32, &str)> = Vec::new();
        let mut id_of = |code: &'static str| {
            let known = self.codes.iter().find(|(_, c)| c == code).map(|(i, _)| *i);
            let added = new_codes.iter().find(|(_, c)| *c == code).map(|(i, _)| *i);
            known.or(added).unwrap_or_else(|| {
                new_codes.push((next, code));
                next += 1;
                next - 1
            })
        };
        let added: Vec<(usize, u32)> = self
            .added
            .iter()
            .map(|&(from, code)| (from, id_of(code)))
            .collect();

        let mut reader = Reader::from_reader(&self.xml[..]);
        let mut w = Writer::new(Vec::new());
        let mut buf = Vec::new();
        let mut depth = 0usize;
        let mut prefix = String::new();
        let has_codes = !self.codes.is_empty();
        loop {
            let ev = reader.read_event_into(&mut buf)?;
            match &ev {
                Event::Eof => break,
                Event::Start(e) => {
                    let l = local(e.name().as_ref()).to_string();
                    if depth == 0 {
                        prefix = prefix_of(e.name().as_ref());
                        w.write_event(ev.borrow())?;
                        if !has_codes && !new_codes.is_empty() {
                            let name = format!("{prefix}numFmts");
                            let mut start = BytesStart::new(name.clone());
                            start.push_attribute(("count", new_codes.len().to_string().as_str()));
                            w.write_event(Event::Start(start))?;
                            write_codes(&mut w, &prefix, &new_codes)?;
                            w.write_event(Event::End(BytesEnd::new(name)))?;
                        }
                    } else if depth == 1 && l == "numFmts" && has_codes {
                        w.write_event(Event::Start(counted(
                            e,
                            self.codes.len() + new_codes.len(),
                        )))?;
                    } else if depth == 1 && l == "cellXfs" {
                        w.write_event(Event::Start(counted(e, self.formats.len() + added.len())))?;
                    } else {
                        w.write_event(ev.borrow())?;
                    }
                    depth += 1;
                }
                // An empty list of number formats, where the new ones stand
                // in front of it already.
                Event::Empty(e)
                    if depth == 1
                        && local(e.name().as_ref()) == "numFmts"
                        && !new_codes.is_empty() => {}
                Event::End(e) => {
                    depth -= 1;
                    let l = local(e.name().as_ref()).to_string();
                    if depth == 1 && l == "numFmts" && has_codes {
                        write_codes(&mut w, &prefix, &new_codes)?;
                    }
                    if depth == 1 && l == "cellXfs" {
                        for &(from, id) in &added {
                            for (i, ev) in self.formats[from].events.iter().enumerate() {
                                match ev {
                                    Event::Start(e) if i == 0 => {
                                        w.write_event(Event::Start(with_number_format(e, id)))?;
                                    }
                                    Event::Empty(e) if i == 0 => {
                                        w.write_event(Event::Empty(with_number_format(e, id)))?;
                                    }
                                    ev => w.write_event(ev.borrow())?,
                                }
                            }
                        }
                    }
                    w.write_event(ev.borrow())?;
                }
                _ => w.write_event(ev.borrow())?,
            }
            buf.clear();
        }
        Ok(Some(w.into_inner()))
    }
}

fn write_codes(w: &mut Writer<Vec<u8>>, prefix: &str, codes: &[(u32, &str)]) -> anyhow::Result<()> {
    for (id, code) in codes {
        let mut e = BytesStart::new(format!("{prefix}numFmt"));
        e.push_attribute(("numFmtId", id.to_string().as_str()));
        e.push_attribute(("formatCode", *code));
        w.write_event(Event::Empty(e))?;
    }
    Ok(())
}

/// `e` without the attributes in `drop`.
fn without(e: &BytesStart<'_>, drop: &[&str]) -> BytesStart<'static> {
    let mut out = BytesStart::new(e.name().as_ref().to_string());
    for a in e.attributes().flatten() {
        if !drop.contains(&a.key.as_ref()) {
            out.push_attribute(a);
        }
    }
    out
}

fn counted(e: &BytesStart<'_>, count: usize) -> BytesStart<'static> {
    let mut out = without(e, &["count"]);
    out.push_attribute(("count", count.to_string().as_str()));
    out
}

fn with_number_format(e: &BytesStart<'_>, id: u32) -> BytesStart<'static> {
    let mut out = without(e, &["numFmtId", "applyNumberFormat"]);
    out.push_attribute(("numFmtId", id.to_string().as_str()));
    out.push_attribute(("applyNumberFormat", "1"));
    out
}

#[cfg(test)]
#[path = "xlsx_cell_formats_tests.rs"]
mod tests;
