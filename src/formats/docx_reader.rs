//! Tables in Word documents (`.docx`, `.docm`), read-only. Every table is a
//! table, as on a web page; captions name them. Tracked changes read as if
//! accepted. Old binary `.doc` files are not read.

use super::doc_tables::{self, DocTable, GridBuilder};
use crate::data::DataTable;
use crate::formats::{FormatReader, TableInfo};
use anyhow::Result;
use quick_xml::events::{BytesStart, Event};
use std::path::Path;

pub struct DocxReader;

const NAME: &str = "Word";

fn tables_of(path: &Path) -> Result<Vec<DocTable>> {
    // A protected .docx is not a zip but an OLE file holding the encrypted
    // package, which the zip reader would call "not a Word file".
    if crate::formats::decrypt::xlsx_needs_passphrase(path).unwrap_or(false) {
        anyhow::bail!(
            "{} is password-protected. Octa cannot open protected Word files.",
            path.display()
        );
    }
    let xml = doc_tables::read_zip_text(path, "word/document.xml")?;
    let tables = doc_tables::keep_real(parse(&xml)?);
    anyhow::ensure!(!tables.is_empty(), "{} has no tables", path.display());
    Ok(tables)
}

impl FormatReader for DocxReader {
    fn name(&self) -> &str {
        NAME
    }

    fn extensions(&self) -> &[&str] {
        &["docx", "docm"]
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

/// A table being read, with the cell and row it is in.
struct Open {
    slot: usize,
    grid: GridBuilder,
    header_rows: usize,
    rows_seen: usize,
    row_header: bool,
    row_deleted: bool,
    in_tr_pr: bool,
    caption: Option<String>,
    has_own_text: bool,
    cell: Option<Cell>,
}

#[derive(Default)]
struct Cell {
    paragraphs: Vec<String>,
    span: usize,
    continues: bool,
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

/// Every table of a `word/document.xml`, in the order they start.
pub(crate) fn parse(xml: &str) -> Result<Vec<DocTable>> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out: Vec<Option<DocTable>> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut levels: Vec<Level> = vec![Level::default()];
    let mut para: Option<(String, bool)> = None; // text, is a caption
    let mut in_text = false; // inside w:t
    let mut in_instr = false; // inside w:instrText
    let mut in_tabs = false; // inside w:tabs (tab stops)
    let mut skip = 0usize; // depth inside w:del, w:moveFrom, mc:Fallback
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
                } else {
                    match name.as_str() {
                        "del" | "moveFrom" | "Fallback" => {
                            if let Some(t) = open.last_mut().filter(|t| t.in_tr_pr) {
                                t.row_deleted = true;
                            } else if !empty {
                                skip = 1;
                            }
                        }
                        "tbl" if !empty => {
                            let level = levels.last_mut().expect("body level");
                            let caption = level.caption_above.take();
                            level.table_before = None;
                            out.push(None);
                            open.push(Open {
                                slot: out.len() - 1,
                                grid: GridBuilder::new(),
                                header_rows: 0,
                                rows_seen: 0,
                                row_header: false,
                                row_deleted: false,
                                in_tr_pr: false,
                                caption,
                                has_own_text: false,
                                cell: None,
                            });
                        }
                        "tr" if !empty => {
                            if let Some(t) = open.last_mut() {
                                t.grid.new_row();
                                t.row_header = false;
                                t.row_deleted = false;
                            }
                        }
                        "trPr" if !empty => {
                            if let Some(t) = open.last_mut() {
                                t.in_tr_pr = true;
                            }
                        }
                        "tblHeader" => {
                            if let Some(t) = open.last_mut() {
                                t.row_header = !matches!(
                                    attr(e, "val").as_deref(),
                                    Some("0" | "false" | "off")
                                );
                            }
                        }
                        "tc" if !empty => {
                            if let Some(t) = open.last_mut() {
                                t.cell = Some(Cell {
                                    span: 1,
                                    ..Cell::default()
                                });
                            }
                            levels.push(Level::default());
                        }
                        "gridSpan" => {
                            if let Some(c) = open.last_mut().and_then(|t| t.cell.as_mut()) {
                                c.span = attr(e, "val")
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(1)
                                    .max(1);
                            }
                        }
                        "vMerge" => {
                            if let Some(c) = open.last_mut().and_then(|t| t.cell.as_mut()) {
                                c.continues = attr(e, "val").is_none_or(|v| v == "continue");
                            }
                        }
                        "p" => {
                            para = Some((String::new(), false));
                            if empty {
                                end_paragraph(&mut para, &mut open, &mut levels, &mut out);
                            }
                        }
                        "pStyle" => {
                            if let (Some((_, cap)), Some(v)) = (para.as_mut(), attr(e, "val")) {
                                *cap |= v.eq_ignore_ascii_case("caption");
                            }
                        }
                        "fldSimple" => {
                            if let (Some((_, cap)), Some(v)) = (para.as_mut(), attr(e, "instr")) {
                                *cap |= v.trim_start().starts_with("SEQ");
                            }
                        }
                        "t" if !empty => in_text = true,
                        "instrText" if !empty => in_instr = true,
                        "tabs" if !empty => in_tabs = true,
                        // A `w:tab` inside `w:tabs` is a tab stop, not a tab.
                        "tab" if !in_tabs => push(&mut para, "\t"),
                        "br" | "cr" => push(&mut para, "\n"),
                        _ => {}
                    }
                }
            }
            Event::End(e) => {
                let name = e.local_name().as_ref().to_string();
                if skip > 0 {
                    skip -= 1;
                } else {
                    match name.as_str() {
                        "t" => in_text = false,
                        "tabs" => in_tabs = false,
                        "instrText" => in_instr = false,
                        "p" => end_paragraph(&mut para, &mut open, &mut levels, &mut out),
                        "trPr" => {
                            if let Some(t) = open.last_mut() {
                                t.in_tr_pr = false;
                            }
                        }
                        "tc" => {
                            levels.pop();
                            if let Some(t) = open.last_mut()
                                && let Some(c) = t.cell.take()
                            {
                                let text = c.paragraphs.join("\n").trim().to_string();
                                t.has_own_text |= !text.is_empty();
                                if c.continues {
                                    t.grid.continue_above(c.span);
                                } else {
                                    t.grid.place(text, c.span, 1);
                                }
                            }
                        }
                        "tr" => {
                            if let Some(t) = open.last_mut() {
                                if t.row_deleted {
                                    t.grid.drop_row();
                                } else {
                                    if t.row_header && t.header_rows == t.rows_seen {
                                        t.header_rows += 1;
                                    }
                                    t.rows_seen += 1;
                                }
                            }
                        }
                        "tbl" => {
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
            }
            Event::Text(e) if skip == 0 && (in_text || in_instr) => {
                let text: &str = e;
                if in_instr {
                    if let Some((_, cap)) = para.as_mut() {
                        *cap |= text.trim_start().starts_with("SEQ");
                    }
                } else {
                    push(&mut para, text);
                }
            }
            Event::GeneralRef(e) if skip == 0 && in_text => {
                // quick-xml hands every `&...;` over on its own; put it back
                // (the same three cases as `xml_reader::parse_tree`).
                match e.resolve_char_ref() {
                    Ok(Some(c)) => push(&mut para, &c.to_string()),
                    _ => {
                        let name: &str = e;
                        let resolved = quick_xml::escape::resolve_xml_entity(name)
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("&{name};"));
                        push(&mut para, &resolved);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out.into_iter().flatten().collect())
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
#[path = "docx_reader_tests.rs"]
mod tests;
