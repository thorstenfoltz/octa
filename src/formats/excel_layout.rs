//! What Excel hides on a sheet (rows, columns, whole sheets) and its merged
//! ranges. calamine reports the sheet states and, for xls/xlsb, the merges;
//! hidden rows and columns it does not report, so xlsx/xlsm sheets are
//! parsed here straight from the zip entry (never held whole in memory),
//! without reading any cell value.

use std::io::{Read, Seek};
use std::path::Path;

use anyhow::Context;
use calamine::{Reader, SheetVisible, Sheets, open_workbook_auto};
use quick_xml::{Reader as XmlReader, events::Event};

use super::damage::Damage;
use super::xlsx_patch::{attr, local, locate};

/// Where a sheet's cells sit and what Excel hides on it. Positions are 0-based sheet (row, col).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SheetLayout {
    /// Sorted sheet rows.
    pub hidden_rows: Vec<u32>,
    /// Sorted sheet columns.
    pub hidden_cols: Vec<u32>,
    /// (top-left, bottom-right), inclusive.
    pub merges: Vec<((u32, u32), (u32, u32))>,
    /// The sheet's part does not match the checksum the file keeps of it.
    pub damaged: bool,
}

impl SheetLayout {
    pub(crate) fn damage(&self) -> Vec<Damage> {
        self.damaged
            .then_some(Damage::Checksum)
            .into_iter()
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetState {
    Visible,
    Hidden,
    VeryHidden,
}

/// Excel's last column; caps the expansion of a `<col min max>` range.
const MAX_COLS: u32 = 16_384;

/// Every sheet's state, in workbook order (xlsx, xlsm, xls, xlsb, ods).
pub fn sheet_states(path: &Path) -> anyhow::Result<Vec<(String, SheetState)>> {
    let wb = open_workbook_auto(path).with_context(|| format!("opening {}", path.display()))?;
    Ok(states_of(&wb))
}

/// [`sheet_states`] of a workbook already open.
pub fn states_of<RS: Read + Seek>(wb: &Sheets<RS>) -> Vec<(String, SheetState)> {
    wb.sheets_metadata()
        .iter()
        .map(|s| {
            let state = match s.visible {
                SheetVisible::Visible => SheetState::Visible,
                SheetVisible::Hidden => SheetState::Hidden,
                SheetVisible::VeryHidden => SheetState::VeryHidden,
            };
            (s.name.clone(), state)
        })
        .collect()
}

/// Hidden rows/cols and merges of one sheet. xlsx/xlsm: from the sheet XML.
/// xls/xlsb: merges only, through calamine. ods and anything else: the default.
pub fn sheet_layout(path: &Path, sheet: &str) -> anyhow::Result<SheetLayout> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "xlsx" | "xlsm" => xlsx_layout(path, sheet),
        "xls" | "xlsb" => {
            let mut wb =
                open_workbook_auto(path).with_context(|| format!("opening {}", path.display()))?;
            merges_of(&mut wb, sheet)
        }
        _ => Ok(SheetLayout::default()),
    }
}

/// [`sheet_layout`] of a workbook already open from `path`, so an xls or
/// xlsb is not opened again for its merges. Told apart by what opened, not
/// by the file's ending.
pub fn layout_of<RS: Read + Seek>(
    wb: &mut Sheets<RS>,
    path: &Path,
    sheet: &str,
) -> anyhow::Result<SheetLayout> {
    match wb {
        Sheets::Xlsx(_) => xlsx_layout(path, sheet),
        _ => merges_of(wb, sheet),
    }
}

/// The merges calamine reads for an xls or xlsb; nothing for anything else.
fn merges_of<RS: Read + Seek>(wb: &mut Sheets<RS>, sheet: &str) -> anyhow::Result<SheetLayout> {
    let dims = match wb {
        Sheets::Xls(x) => x
            .merge_cells_by_sheet_name(sheet)
            .map_err(anyhow::Error::from),
        Sheets::Xlsb(x) => x
            .merge_cells_by_sheet_name(sheet)
            .map_err(anyhow::Error::from),
        _ => return Ok(SheetLayout::default()),
    }
    .with_context(|| format!("reading the merged cells of sheet \"{sheet}\""))?;
    Ok(SheetLayout {
        merges: dims.into_iter().map(|d| (d.start, d.end)).collect(),
        ..SheetLayout::default()
    })
}

pub fn xlsx_layout(path: &Path, sheet: &str) -> anyhow::Result<SheetLayout> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).context("reading the workbook archive")?;
    let part = locate(&mut zip, sheet)
        .map_err(|e| anyhow::anyhow!("sheet \"{sheet}\": {e}"))?
        .sheet_part;
    let entry = zip
        .by_name(&part)
        .with_context(|| format!("reading {part}"))?;
    let mut reader = XmlReader::from_reader(std::io::BufReader::new(entry));
    let read = read_layout(&mut reader);
    // The checksum is compared once a part is read to its end, where neither
    // this reader nor calamine gets: both stop at the last tag.
    let mut rest = reader.into_inner().into_inner();
    match std::io::copy(&mut rest, &mut std::io::sink()) {
        Ok(_) => read,
        Err(_) => Ok(SheetLayout {
            damaged: true,
            ..read.unwrap_or_default()
        }),
    }
}

fn read_layout(reader: &mut XmlReader<impl std::io::BufRead>) -> anyhow::Result<SheetLayout> {
    let mut out = SheetLayout::default();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => {
                let qn = e.name();
                let hidden = |e| attr(e, "hidden").is_some_and(|v| v == "1" || v == "true");
                match local(qn.as_ref()) {
                    "row" if hidden(&e) => {
                        if let Some(r) = attr(&e, "r").and_then(|r| r.parse::<u32>().ok()) {
                            out.hidden_rows.push(r.saturating_sub(1));
                        }
                    }
                    "col" if hidden(&e) => {
                        let num = |k| attr(&e, k).and_then(|v| v.parse::<u32>().ok());
                        if let Some(min) = num("min") {
                            let max = num("max").unwrap_or(min).min(MAX_COLS);
                            out.hidden_cols.extend(min.max(1) - 1..max);
                        }
                    }
                    "mergeCell" => {
                        let r = attr(&e, "ref").unwrap_or_default();
                        let (a, b) = r.split_once(':').unwrap_or((&r, &r));
                        if let (Some(a), Some(b)) = (a1(a), a1(b)) {
                            out.merges.push((a, b));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        buf.clear();
    }
    out.hidden_rows.sort_unstable();
    out.hidden_rows.dedup();
    out.hidden_cols.sort_unstable();
    out.hidden_cols.dedup();
    Ok(out)
}

/// `B3` -> `(2, 1)` as 0-based (row, col); `$` signs allowed.
fn a1(s: &str) -> Option<(u32, u32)> {
    let s = s.replace('$', "");
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    if letters.is_empty() || !letters.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let col = letters.bytes().try_fold(0u32, |n, b| {
        n.checked_mul(26)?
            .checked_add(u32::from(b.to_ascii_uppercase() - b'A' + 1))
    })?;
    let row: u32 = digits.parse().ok()?;
    Some((row.checked_sub(1)?, col.checked_sub(1)?))
}

#[cfg(test)]
#[path = "excel_layout_tests.rs"]
mod tests;
