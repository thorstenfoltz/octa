//! Column names of Excel's own tables (Insert > Table) when a save writes new
//! text into their header cells.
//!
//! Excel keeps each name twice, in the header cell and in the table's part,
//! and repairs a file where the two differ. Formulas use the name as well
//! (`SUM(Sales[price])`). So a new name goes into all three, as it does when
//! the header cell is edited in Excel.

use crate::data::CellValue;
use crate::data::sheet_origin::SheetPatch;
use crate::formats::xlsx_patch::{
    Refusal, attr, cell_name, local, parse_cell_name, read_entry, resolve_target, xml_safe,
};
use quick_xml::events::{BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::io::{BufRead, Write};

/// The longest column name Excel takes in a table.
pub(crate) const MAX_NAME: usize = 255;

/// The elements that hold a formula, in sheets, tables and the workbook.
const FORMULAS: [&str; 7] = [
    "f",
    "formula",
    "formula1",
    "formula2",
    "definedName",
    "calculatedColumnFormula",
    "totalsRowFormula",
];

#[derive(Debug, Default)]
pub(crate) struct Renames {
    tables: Vec<Table>,
    /// The header cells the patch writes, with their text.
    headers: Vec<((u32, u32), String)>,
}

#[derive(Debug, Default)]
struct Table {
    part: String,
    /// What formulas call it.
    name: String,
    /// Position of its first header cell.
    first: (u32, u32),
    columns: Vec<String>,
    /// Index into `columns` and the new name.
    renamed: Vec<(usize, String)>,
}

impl Renames {
    /// What `patch` changes in the tables of the sheet at `sheet_part`.
    pub(crate) fn find<R: std::io::Read + std::io::Seek>(
        zip: &mut zip::ZipArchive<R>,
        sheet_part: &str,
        patch: &SheetPatch,
    ) -> Result<Self, Refusal> {
        let mut found = Self::default();
        for part in table_parts(zip, sheet_part) {
            let Some(mut table) = Table::read(&read_entry(zip, &part)?, part) else {
                continue;
            };
            for cell in patch.cells.iter().filter(|c| c.row == table.first.0) {
                let Some(i) = cell.col.checked_sub(table.first.1).map(|i| i as usize) else {
                    continue;
                };
                let Some(old) = table.columns.get(i) else {
                    continue;
                };
                let new = cell.value.to_string();
                if *old != new {
                    table.renamed.push((i, new.clone()));
                }
                found.headers.push(((cell.row, cell.col), new));
            }
            table.check()?;
            if !table.renamed.is_empty() {
                found.tables.push(table);
            }
        }
        Ok(found)
    }

    /// Whether no column gets another name.
    pub(crate) fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// `patch` with the header cells as text, the only kind Excel takes there:
    /// a year read as data (First row is data) is a number otherwise.
    pub(crate) fn headers_as_text<'a>(
        &self,
        patch: &'a SheetPatch,
    ) -> std::borrow::Cow<'a, SheetPatch> {
        if self.headers.is_empty() {
            return std::borrow::Cow::Borrowed(patch);
        }
        let mut patch = patch.clone();
        for (at, text) in &self.headers {
            for cell in &mut patch.cells {
                if (cell.row, cell.col) == *at {
                    cell.value = CellValue::String(text.clone());
                }
            }
        }
        std::borrow::Cow::Owned(patch)
    }

    /// Copy the part `name` with the new names in it. Returns whether it held
    /// an old one.
    pub(crate) fn rewrite<R: BufRead, W: Write>(
        &self,
        name: &str,
        xml: R,
        out: W,
    ) -> anyhow::Result<bool> {
        let own = self.tables.iter().find(|t| t.part == name);
        let mut reader = Reader::from_reader(xml);
        let mut w = Writer::new(out);
        let mut buf = Vec::new();
        let mut changed = false;
        let mut column = 0;
        // The text of the formula being read, and the events it came in.
        let mut formula: Option<(String, Vec<Event<'static>>)> = None;
        loop {
            let ev = reader.read_event_into(&mut buf)?;
            if let Some((text, events)) = &mut formula {
                match &ev {
                    Event::Text(e) => text.push_str(e),
                    Event::CData(e) => text.push_str(e),
                    Event::GeneralRef(e) => match e.resolve_char_ref()? {
                        Some(c) => text.push(c),
                        None => {
                            text.push_str(quick_xml::escape::resolve_xml_entity(e).unwrap_or(""))
                        }
                    },
                    _ => {
                        match self.renamed(text) {
                            Some(new) => {
                                w.write_event(Event::Text(BytesText::new(&new)))?;
                                changed = true;
                            }
                            None => {
                                for e in events.drain(..) {
                                    w.write_event(e)?;
                                }
                            }
                        }
                        formula = None;
                    }
                }
            }
            if let Some((_, events)) = &mut formula {
                events.push(ev.into_owned());
                buf.clear();
                continue;
            }
            match ev {
                Event::Eof => {
                    // A buffer flushed on drop would swallow a full disk.
                    w.into_inner().flush()?;
                    return Ok(changed);
                }
                Event::Start(e) if FORMULAS.contains(&local(e.name().as_ref())) => {
                    formula = Some(Default::default());
                    w.write_event(Event::Start(e))?;
                }
                Event::Start(ref e) | Event::Empty(ref e)
                    if own.is_some() && local(e.name().as_ref()) == "tableColumn" =>
                {
                    let new = own
                        .and_then(|t| t.renamed.iter().find(|(i, _)| *i == column))
                        .map(|(_, name)| with_name(e, name));
                    column += 1;
                    changed |= new.is_some();
                    w.write_event(match (new, &ev) {
                        (Some(new), Event::Empty(_)) => Event::Empty(new),
                        (Some(new), _) => Event::Start(new),
                        (None, _) => ev,
                    })?;
                }
                ev => w.write_event(ev)?,
            }
            buf.clear();
        }
    }

    /// `formula` with the new names, `None` when it uses no old one.
    // ponytail: a reference without its table (`[price]`, short for the table
    // the formula stands in) stays; Excel writes the table's name into files.
    fn renamed(&self, formula: &str) -> Option<String> {
        let mut out = String::with_capacity(formula.len());
        let mut changed = false;
        let mut rest = formula;
        let mut before = ' ';
        while let Some(c) = rest.chars().next() {
            let end = match c {
                // Text, or a sheet's name. A doubled quote inside reads as two.
                '"' | '\'' => rest[1..].find(c).map_or(rest.len(), |i| i + 2),
                '[' => group_end(rest),
                c if in_name(c) => rest.find(|c| !in_name(c)).unwrap_or(rest.len()),
                c => c.len_utf8(),
            };
            let (token, after) = rest.split_at(end);
            out.push_str(token);
            rest = after;
            // After a `!` it is a table of another workbook.
            let table = (before != '!' && rest.starts_with('['))
                .then(|| token.to_lowercase())
                .and_then(|t| self.tables.iter().find(|x| x.name.to_lowercase() == t));
            before = token.chars().last().unwrap_or(' ');
            if let Some(table) = table {
                let (group, after) = rest.split_at(group_end(rest));
                let new = table.renamed_group(group);
                changed |= new != group;
                out.push_str(&new);
                rest = after;
                before = ']';
            }
        }
        changed.then_some(out)
    }
}

impl Table {
    /// `None` for a part that is no table or a table without a header row.
    fn read(xml: &[u8], part: String) -> Option<Self> {
        let mut reader = Reader::from_reader(xml);
        let mut buf = Vec::new();
        let mut table = None;
        loop {
            match reader.read_event_into(&mut buf).ok()? {
                Event::Eof => return table,
                Event::Start(e) | Event::Empty(e) => match local(e.name().as_ref()) {
                    "table" => {
                        if attr(&e, "headerRowCount").is_some_and(|n| n == "0") {
                            return None;
                        }
                        table = Some(Self {
                            part: part.clone(),
                            name: attr(&e, "displayName")?,
                            first: parse_cell_name(attr(&e, "ref")?.split(':').next()?)?,
                            ..Self::default()
                        });
                    }
                    "tableColumn" => {
                        let name = decoded(&attr(&e, "name")?);
                        table.as_mut()?.columns.push(name);
                    }
                    _ => {}
                },
                _ => {}
            }
            buf.clear();
        }
    }

    /// Refuse a new name Excel would not take.
    fn check(&self) -> Result<(), Refusal> {
        let mut names: Vec<String> = self.columns.iter().map(|n| n.to_lowercase()).collect();
        for (i, new) in &self.renamed {
            names[*i] = new.to_lowercase();
        }
        for (i, new) in &self.renamed {
            let used = names.iter().filter(|n| **n == names[*i]).count();
            if new.trim().is_empty() || new.chars().count() > MAX_NAME || used > 1 {
                let (row, col) = self.first;
                return Err(Refusal::TableName(cell_name(row, col + *i as u32)));
            }
        }
        Ok(())
    }

    /// The `[...]` after this table's name, with the new names:
    /// `[price]`, `[[#This Row],[price]]`, `[[price]:[total]]`.
    fn renamed_group(&self, group: &str) -> String {
        let Some(inner) = group.strip_prefix('[').and_then(|g| g.strip_suffix(']')) else {
            return group.to_string();
        };
        if !inner.trim_start().starts_with('[') {
            return match self.new_name(inner) {
                // A name of more than letters and digits needs brackets of its own.
                Some(new) if new.chars().all(|c| c.is_alphanumeric() || c == ' ') => {
                    format!("[{new}]")
                }
                Some(new) => format!("[[{new}]]"),
                None => group.to_string(),
            };
        }
        let mut out = String::from("[");
        let mut rest = inner;
        while let Some(at) = rest.find('[') {
            let (gap, from) = rest.split_at(at);
            let (one, after) = from.split_at(group_end(from));
            out.push_str(gap);
            let name = one.strip_prefix('[').and_then(|g| g.strip_suffix(']'));
            match name.and_then(|n| self.new_name(n)) {
                Some(new) => out.push_str(&format!("[{new}]")),
                None => out.push_str(one),
            }
            rest = after;
        }
        out.push_str(rest);
        out.push(']');
        out
    }

    /// The new name for a column as a formula spells it, spelled for one.
    fn new_name(&self, spelled: &str) -> Option<String> {
        let mut name = String::new();
        let mut chars = spelled.chars();
        while let Some(c) = chars.next() {
            name.extend(if c == '\'' { chars.next() } else { Some(c) });
        }
        let name = name.to_lowercase();
        let (_, new) = self
            .renamed
            .iter()
            .find(|(i, _)| self.columns[*i].to_lowercase() == name)?;
        let mut out = String::new();
        for c in new.chars() {
            if matches!(c, '[' | ']' | '#' | '\'') {
                out.push('\'');
            }
            out.push(c);
        }
        Some(out)
    }
}

/// The tables of the sheet at `sheet_part`, through its relationships.
fn table_parts<R: std::io::Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    sheet_part: &str,
) -> Vec<String> {
    let (folder, file) = sheet_part.rsplit_once('/').unwrap_or(("", sheet_part));
    let Ok(rels) = read_entry(zip, &resolve_target(folder, &format!("_rels/{file}.rels"))) else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    let mut reader = Reader::from_reader(&rels[..]);
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e)
                if attr(&e, "Type").is_some_and(|t| t.ends_with("/table")) =>
            {
                parts.extend(attr(&e, "Target").map(|t| resolve_target(folder, &t)));
            }
            _ => {}
        }
        buf.clear();
    }
    parts
}

/// The `<tableColumn>` with another name. A line break stands as `_x000a_`.
fn with_name(e: &BytesStart<'_>, name: &str) -> BytesStart<'static> {
    let name = xml_safe(name)
        .replace('\n', "_x000a_")
        .replace('\t', "_x0009_");
    let mut out = BytesStart::new(e.name().as_ref().to_string());
    for a in e.attributes().flatten() {
        if a.key.as_ref() == "name" {
            out.push_attribute(("name", name.as_str()));
        } else {
            out.push_attribute(a);
        }
    }
    out
}

/// Undoes [`xml_safe`]: `_x000a_` is a line break.
fn decoded(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("_x") {
        let code = rest
            .get(at + 2..at + 6)
            .filter(|_| rest.as_bytes().get(at + 6) == Some(&b'_'))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        out.push_str(&rest[..at]);
        match code {
            Some(c) => {
                out.push(c);
                rest = &rest[at + 7..];
            }
            None => {
                out.push_str("_x");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?')
}

/// Where the bracket `s` starts with is closed. A `'` makes the next
/// character part of a name.
fn group_end(s: &str) -> usize {
    let mut depth = 0;
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' => {
                chars.next();
            }
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

#[cfg(test)]
#[path = "xlsx_table_columns_tests.rs"]
mod tests;
