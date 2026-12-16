//! Picture reader: the tables in a PNG, JPEG, WebP or TIFF (every page of
//! a TIFF), read by text recognition. Read-only. Tables are named like the
//! PDF reader's, `Page N, table M`, and found by the same detector.
//!
//! Nothing is read without the models: a picture has no text of its own.

use std::path::Path;

use anyhow::{Result, anyhow, bail};

use super::pdf_reader::{FoundTable, PdfScan, detect_tables, infos, named, to_table};
use super::{FormatReader, TableInfo};
use crate::data::DataTable;
use crate::formats::ocr::{self, Progress, Stopped, pictures};
use crate::i18n::t;

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "tif", "tiff"];

pub struct ImageReader;

impl FormatReader for ImageReader {
    fn name(&self) -> &str {
        "Picture"
    }

    fn extensions(&self) -> &[&str] {
        EXTENSIONS
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let scan = scan_cached(path)?;
        scan.tables
            .first()
            .map(to_table)
            .ok_or_else(|| no_table(&scan))
    }

    fn list_tables(&self, path: &Path) -> Result<Option<Vec<TableInfo>>> {
        let scan = scan_cached(path)?;
        if scan.tables.is_empty() {
            return Err(no_table(&scan));
        }
        Ok(Some(infos(&scan.tables)))
    }

    fn read_table(&self, path: &Path, name: &str) -> Result<DataTable> {
        named(&scan_cached(path)?.tables, name)
    }
}

/// The pages of the picture, none of them read yet (or the recognised scan,
/// once it exists).
pub(crate) fn base_scan_cached(path: &Path) -> Result<PdfScan> {
    if let Some(scan) = ocr::cached(path) {
        return Ok(scan);
    }
    let pages = pictures::picture_page_count(path)?;
    let scan = PdfScan {
        image_pages: (1..=pages as u32).collect(),
        page_count: pages,
        ..PdfScan::default()
    };
    ocr::remember(path, &scan);
    Ok(scan)
}

fn scan_cached(path: &Path) -> Result<PdfScan> {
    let scan = base_scan_cached(path)?;
    if scan.recognised {
        return Ok(scan);
    }
    if !ocr::models::ready() {
        bail!(t("ocr.needs_models"));
    }
    recognise(path, &Progress::none())
}

/// Recognise every page and keep its tables.
pub fn recognise(path: &Path, progress: &Progress) -> Result<PdfScan> {
    let mut out = base_scan_cached(path)?;
    if out.recognised {
        return Ok(out);
    }
    if progress.stopped() {
        return Err(Stopped.into());
    }
    // Missing or damaged models are the file's error, not a page's.
    ocr::models::engine()?;
    for i in 0..out.page_count {
        if progress.stopped() {
            return Err(Stopped.into());
        }
        (progress.page)(i + 1, out.page_count);
        let page = i as u32 + 1;
        match pictures::picture_page(path, i).and_then(|img| ocr::recognise(&img)) {
            Ok(glyphs) => {
                out.tables.extend(
                    detect_tables(&glyphs)
                        .into_iter()
                        .map(|rows| FoundTable { page, rows }),
                );
                out.recognised_pages.push(page);
            }
            // One bad page of a TIFF is named; a picture of one page that
            // does not read is the error itself.
            Err(e) if out.page_count > 1 => out.unreadable.push((page, format!("{e:#}"))),
            Err(e) => return Err(e),
        }
    }
    out.recognised = true;
    ocr::remember(path, &out);
    Ok(out)
}

fn no_table(scan: &PdfScan) -> anyhow::Error {
    if !scan.recognised {
        return anyhow!(t("ocr.needs_models"));
    }
    let mut msg = t("ocr.picture_no_table");
    if !scan.unreadable.is_empty() {
        msg.push(' ');
        msg.push_str(&ocr::unreadable_note(&scan.unreadable));
    }
    anyhow!(msg)
}

#[cfg(test)]
#[path = "image_reader_tests.rs"]
mod tests;
