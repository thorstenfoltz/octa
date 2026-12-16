//! Text recognition (OCR) for scanned PDF pages and pictures, through the
//! pure-Rust `ocrs` crate. The models are downloaded once ([`models`]).
//! Recognised words become the PDF reader's glyphs, so the same table
//! detection reads them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use anyhow::{Result, bail};
use image::GrayImage;

use crate::formats::pdf_reader::{Glyph, PdfScan, page_list};
use crate::i18n::t;

pub mod models;
pub mod pictures;
#[doc(hidden)]
pub mod testing;
pub mod words;
pub mod work;

/// The characters the recognition model knows, in the order of its outputs.
/// `ocrs`' own list has an `E` where its training put the euro sign (its
/// source says so), so a euro would come out as `E`.
pub const ALPHABET: &str = " 0123456789!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~€ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// The user stopped a download or a recognition.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t("ocr.stopped"))
    }
}

impl std::error::Error for Stopped {}

/// How a recognition reports pages and learns it should stop.
pub struct Progress<'a> {
    pub cancel: &'a AtomicBool,
    /// `(page, pages)`, called before each page, counted from 1.
    pub page: &'a dyn Fn(usize, usize),
}

impl Progress<'_> {
    /// For a read nobody watches: the command line, MCP, tests.
    pub fn none() -> Progress<'static> {
        static NEVER: AtomicBool = AtomicBool::new(false);
        fn nothing(_: usize, _: usize) {}
        Progress {
            cancel: &NEVER,
            page: &nothing,
        }
    }

    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// The text of one cell in picture pixels (y downwards).
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub text: String,
    pub area: words::Area,
}

/// Cells as the PDF reader's glyphs: y upwards from the foot of a picture
/// `page_height` pixels tall, the height as the size.
pub fn glyphs(cells: &[Cell], page_height: f32) -> Vec<Glyph> {
    cells
        .iter()
        .filter(|c| !c.text.trim().is_empty())
        .map(|c| Glyph {
            x: f64::from(c.area.left),
            y: f64::from(page_height - c.area.bottom),
            width: f64::from(c.area.width().max(1.0)),
            size: f64::from(c.area.height().max(1.0)),
            text: c.text.trim().to_string(),
        })
        .collect()
}

/// Recognise the text of one picture, as glyphs for `detect_tables`.
pub fn recognise(img: &GrayImage) -> Result<Vec<Glyph>> {
    let engine = models::engine()?;
    // The model runtime is third-party code; one odd picture must not take
    // the app down.
    let run = crate::diagnostics::crash::caught(|| read_cells(&engine, img));
    match run {
        Ok(read) => read,
        Err(panic) => bail!("text recognition failed on this picture: {panic}"),
    }
}

fn read_cells(engine: &ocrs::OcrEngine, img: &GrayImage) -> Result<Vec<Glyph>> {
    use rten_imageproc::{RectF, RotatedRect};
    let (img, found) = words::find(engine, img)?;
    let cells = words::cells(&found);
    let lines: Vec<Vec<RotatedRect>> = cells
        .iter()
        .map(|cell| {
            cell.iter()
                .map(|w| RotatedRect::from_rect(RectF::from_tlbr(w.top, w.left, w.bottom, w.right)))
                .collect()
        })
        .collect();
    let source = ocrs::ImageSource::from_bytes(img.as_raw(), img.dimensions())?;
    let input = engine.prepare_input(source)?;
    let texts = engine.recognize_text(&input, &lines)?;
    let read: Vec<Cell> = cells
        .iter()
        .zip(texts)
        .filter_map(|(cell, text)| {
            Some(Cell {
                text: text?.to_string(),
                area: words::around(cell),
            })
        })
        .collect();
    Ok(glyphs(&read, img.height() as f32))
}

/// What each file gave: the text read first, what recognition added once
/// it ran. Keyed by path and modification time, so a changed file reads
/// again. The table picker, the read, the note and the app's check before
/// opening all share one entry.
static SCANS: LazyLock<Mutex<HashMap<PathBuf, (SystemTime, PdfScan)>>> =
    LazyLock::new(Default::default);

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

pub(crate) fn cached(path: &Path) -> Option<PdfScan> {
    let m = mtime(path)?;
    let scans = SCANS.lock().ok()?;
    scans
        .get(path)
        .filter(|(at, _)| *at == m)
        .map(|(_, s)| s.clone())
}

pub(crate) fn remember(path: &Path, scan: &PdfScan) {
    let Some(m) = mtime(path) else { return };
    if let Ok(mut scans) = SCANS.lock() {
        // ponytail: cleared whole at 16 files. A least-recently-used order
        // if one session opens more scanned files than that and reopens them.
        if scans.len() >= 16 && !scans.contains_key(path) {
            scans.clear();
        }
        scans.insert(path.to_path_buf(), (m, scan.clone()));
    }
}

/// Scanned pages still waiting for recognition. An attached e-invoice is
/// the data, so its pictures never wait.
pub fn pending(scan: &PdfScan) -> Option<usize> {
    (!scan.recognised && scan.invoice.is_none() && !scan.image_pages.is_empty())
        .then_some(scan.image_pages.len())
}

pub(crate) fn unreadable_note(list: &[(u32, String)]) -> String {
    let pages: Vec<u32> = list.iter().map(|(p, _)| *p).collect();
    let mut kinds: Vec<&str> = list.iter().map(|(_, k)| k.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    t("ocr.unreadable_note")
        .replace("{pages}", &page_list(&pages))
        .replace("{kinds}", &kinds.join(", "))
}

/// The banner of a tab that opened tables: which pages were read from
/// pictures, which were not read, which could not be decoded.
pub fn note_for(scan: &PdfScan, picture: bool) -> Option<String> {
    if scan.tables.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if picture && scan.recognised {
        parts.push(t("ocr.picture_note"));
    } else if !scan.recognised_pages.is_empty() {
        parts.push(t("ocr.recognised_note").replace("{pages}", &page_list(&scan.recognised_pages)));
    } else if !scan.recognised && !scan.image_pages.is_empty() {
        parts.push(t("pdfread.note_scanned").replace("{pages}", &page_list(&scan.image_pages)));
    }
    if !scan.unreadable.is_empty() {
        parts.push(unreadable_note(&scan.unreadable));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The note for a file just opened, from the cache only, so it never reads
/// or recognises anything itself.
pub fn note(path: &Path) -> Option<String> {
    let picture = is_picture(path);
    if !picture && !is_pdf(path) {
        return None;
    }
    cached(path).and_then(|s| note_for(&s, picture))
}

pub fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        crate::formats::image_reader::EXTENSIONS
            .iter()
            .any(|x| x.eq_ignore_ascii_case(e))
    })
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Pages of a scanned PDF or picture still waiting for recognition; `None`
/// for any other file, or one whose text needs nothing. Reads the PDF's
/// text once (cached), never a model.
pub fn needs(path: &Path) -> Option<usize> {
    if is_pdf(path) {
        pending(&crate::formats::pdf_reader::text_scan_cached(path).ok()?)
    } else if is_picture(path) {
        pending(&crate::formats::image_reader::base_scan_cached(path).ok()?)
    } else {
        None
    }
}

/// Recognise `path` into the cache, so the next read finds it done.
pub fn warm(path: &Path, progress: &Progress) -> Result<()> {
    if is_pdf(path) {
        crate::formats::pdf_reader::recognise(path, progress).map(drop)
    } else if is_picture(path) {
        crate::formats::image_reader::recognise(path, progress).map(drop)
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
