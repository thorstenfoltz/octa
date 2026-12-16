//! Tables in Writer documents (`.odt`), read-only. Every table is a table,
//! as on a web page; captions name them. Tracked deletions are left out, so
//! changes read as if accepted. A password-protected file is refused.

use super::doc_tables::{self, DocTable, GridBuilder};
use crate::data::DataTable;
use crate::formats::{FormatReader, TableInfo};
use anyhow::Result;
use quick_xml::events::{BytesStart, Event};
use std::path::Path;

pub struct OdtReader;

const NAME: &str = "Writer";

fn tables_of(path: &Path) -> Result<Vec<DocTable>> {
    // An encrypted document keeps a readable manifest that says so; its
    // content.xml is ciphertext.
    if let Ok(manifest) = doc_tables::read_zip_text(path, "META-INF/manifest.xml")
        && manifest.contains("encryption-data")
    {
        anyhow::bail!(
            "{} is password-protected. Octa cannot open protected Writer files.",
            path.display()
        );
    }
    let xml = doc_tables::read_zip_text(path, "content.xml")?;
    let tables = doc_tables::keep_real(parse(&xml)?);
    anyhow::ensure!(!tables.is_empty(), "{} has no tables", path.display());
    Ok(tables)
}

impl FormatReader for OdtReader {
    fn name(&self) -> &str {
        NAME
    }

    fn extensions(&self) -> &[&str] {
        &["odt"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        Ok(doc_tables::to_data_table(&tables_of(path)?[0], NAME))
    }

    fn list_tables(&self, path: &Path) -> Result<Option<Vec<TableInfo>>> {
        Ok(Some(doc_tables::infos(&tables_of(path)?)))
    }

    fn table_names(&self, path: &Path) -> Result<Option<Vec<String>>> {
        Ok(Some(doc_tables::table_names(&tables_of(path)?)))
    }

    fn read_table(&self, path: &Path, table: &str) -> Result<DataTable> {
        doc_tables::pick(&tables_of(path)?, table, path, NAME)
    }

    /// One parse for all of them.
    fn read_tables(&self, path: &Path, names: &[String]) -> Vec<Result<DataTable>> {
        match tables_of(path) {
            Ok(tables) => names
                .iter()
                .map(|n| doc_tables::pick(&tables, n, path, NAME))
                .collect(),
            Err(e) => {
                let msg = format!("{e:#}");
                names
                    .iter()
                    .map(|_| Err(anyhow::anyhow!(msg.clone())))
                    .collect()
            }
        }
    }

    fn opens_all_tables(&self) -> bool {
        true
    }
}

/// A table being read, with the cell it is in.
struct Open {
    slot: usize,
    grid: GridBuilder,
    header_rows: usize,
    in_header: bool,
    caption: Option<String>,
    has_own_text: bool,
    cell: Option<Cell>,
}

impl Open {
    fn new(slot: usize, caption: Option<String>) -> Self {
        Self {
            slot,
            grid: GridBuilder::new(),
            header_rows: 0,
            in_header: false,
            caption,
            has_own_text: false,
            cell: None,
        }
    }
}

struct Cell {
    col_span: usize,
    row_span: usize,
    paragraphs: Vec<String>,
}

/// What came last in a container (the body or a cell), for captions.
#[derive(Default)]
struct Level {
    caption_above: Option<String>,
    table_before: Option<usize>,
}

fn local(e: &BytesStart) -> String {
    e.local_name().as_ref().to_string()
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes()
        .filter_map(|a| a.ok())
        .find_map(|a| (a.key.local_name().as_ref() == name).then(|| a.value.to_string()))
}

// ponytail: `table:number-rows-repeated` / `number-columns-repeated` are not
// expanded; Writer writes them for Calc-like tables only. Expand them when a
// real file shows them.

/// Every table of a `content.xml`, in the order they start.
pub(crate) fn parse(xml: &str) -> Result<Vec<DocTable>> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out: Vec<Option<DocTable>> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut levels: Vec<Level> = vec![Level::default()];
    let mut para: Option<(String, bool)> = None;
    let mut para_depth = 0usize; // text:p inside text:p (a frame's caption) counts once
    let mut skip = 0usize; // inside text:tracked-changes, office:annotation, text:note
    let mut buf = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buf)?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let name = local(e);
                let empty = matches!(event, Event::Empty(_));
                if skip > 0 {
                    if !empty {
                        skip += 1;
                    }
                    buf.clear();
                    continue;
                }
                match name.as_str() {
                    "tracked-changes" | "annotation" | "note" if !empty => skip = 1,
                    "table" if !empty => {
                        let level = levels.last_mut().expect("body level");
                        let caption = level.caption_above.take();
                        level.table_before = None;
                        out.push(None);
                        open.push(Open::new(out.len() - 1, caption));
                    }
                    "table-header-rows" if !empty => {
                        if let Some(t) = open.last_mut() {
                            t.in_header = true;
                        }
                    }
                    "table-row" if !empty => {
                        if let Some(t) = open.last_mut() {
                            t.grid.new_row();
                            if t.in_header {
                                t.header_rows += 1;
                            }
                        }
                    }
                    "table-cell" => {
                        if let Some(t) = open.last_mut() {
                            t.cell = Some(Cell {
                                col_span: num(e, "number-columns-spanned"),
                                row_span: num(e, "number-rows-spanned"),
                                paragraphs: Vec::new(),
                            });
                        }
                        if empty {
                            end_cell(&mut open);
                        } else {
                            levels.push(Level::default());
                        }
                    }
                    // Covered positions are filled by the spanning cell.
                    "covered-table-cell" => {}
                    "p" | "h" => {
                        para_depth += 1;
                        if para_depth == 1 {
                            let style = attr(e, "style-name").unwrap_or_default();
                            para = Some((String::new(), style.eq_ignore_ascii_case("caption")));
                        }
                        if empty {
                            para_depth -= 1;
                            if para_depth == 0 {
                                end_paragraph(&mut para, &mut open, &mut levels, &mut out);
                            }
                        }
                    }
                    "sequence" => {
                        if let Some((_, cap)) = para.as_mut() {
                            *cap = true;
                        }
                    }
                    "s" => {
                        let n = attr(e, "c")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .min(1024);
                        push(&mut para, &" ".repeat(n));
                    }
                    "tab" => push(&mut para, "\t"),
                    "line-break" => push(&mut para, "\n"),
                    _ => {}
                }
            }
            Event::End(e) => {
                let name = e.local_name().as_ref().to_string();
                if skip > 0 {
                    skip -= 1;
                    buf.clear();
                    continue;
                }
                match name.as_str() {
                    "p" | "h" => {
                        para_depth = para_depth.saturating_sub(1);
                        if para_depth == 0 {
                            end_paragraph(&mut para, &mut open, &mut levels, &mut out);
                        }
                    }
                    "table-header-rows" => {
                        if let Some(t) = open.last_mut() {
                            t.in_header = false;
                        }
                    }
                    "table-cell" => {
                        levels.pop();
                        end_cell(&mut open);
                    }
                    "table" => {
                        if let Some(t) = open.pop() {
                            let slot = t.slot;
                            let has_caption = t.caption.is_some();
                            out[slot] = Some(DocTable {
                                caption: t.caption,
                                header_rows: t.header_rows,
                                rows: t.grid.finish(),
                                has_own_text: t.has_own_text,
                            });
                            let level = levels.last_mut().expect("body level");
                            level.caption_above = None;
                            level.table_before = (!has_caption).then_some(slot);
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(e) if skip == 0 => {
                let text: &str = e;
                push(&mut para, text);
            }
            Event::GeneralRef(e) if skip == 0 => match e.resolve_char_ref() {
                Ok(Some(c)) => push(&mut para, &c.to_string()),
                _ => {
                    let name: &str = e;
                    let resolved = quick_xml::escape::resolve_xml_entity(name)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("&{name};"));
                    push(&mut para, &resolved);
                }
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out.into_iter().flatten().collect())
}

fn num(e: &BytesStart, name: &str) -> usize {
    attr(e, name)
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
        .clamp(1, 1024)
}

fn end_cell(open: &mut [Open]) {
    if let Some(t) = open.last_mut()
        && let Some(c) = t.cell.take()
    {
        let text = c.paragraphs.join("\n").trim().to_string();
        t.has_own_text |= !text.is_empty();
        t.grid.place(text, c.col_span, c.row_span);
    }
}

fn push(para: &mut Option<(String, bool)>, text: &str) {
    if let Some((p, _)) = para.as_mut() {
        p.push_str(text);
    }
}

/// A paragraph ended: into its cell, and in any case a caption candidate
/// for the table before it or the one after it in the same container.
fn end_paragraph(
    para: &mut Option<(String, bool)>,
    open: &mut [Open],
    levels: &mut [Level],
    out: &mut [Option<DocTable>],
) {
    let Some((text, is_caption)) = para.take() else {
        return;
    };
    if let Some(c) = open.last_mut().and_then(|t| t.cell.as_mut()) {
        c.paragraphs.push(text.clone());
    }
    let level = levels.last_mut().expect("body level");
    let text = text.trim().to_string();
    if is_caption && !text.is_empty() {
        if let Some(slot) = level.table_before.take()
            && let Some(t) = out[slot].as_mut()
        {
            t.caption = Some(text);
            level.caption_above = None;
            return;
        }
        level.caption_above = Some(text);
    } else {
        level.caption_above = None;
        level.table_before = None;
    }
}

#[cfg(test)]
#[path = "odt_reader_tests.rs"]
mod tests;
