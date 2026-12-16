//! Unit tests for text recognition. Included via `#[path]`.

use super::*;
use crate::formats::pdf_reader::{FoundTable, Glyph, PdfScan, detect_tables};

/// ocrs 0.14's `DEFAULT_ALPHABET`, private there, copied by hand.
const OCRS_DEFAULT: &str = " 0123456789!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~EABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

#[test]
fn the_alphabet_is_ocrs_own_with_the_euro_sign_back() {
    assert_eq!(ALPHABET.chars().count(), OCRS_DEFAULT.chars().count());
    assert_eq!(ALPHABET.matches('€').count(), 1);
    assert_eq!(ALPHABET.replace('€', "E"), OCRS_DEFAULT);
}

fn cell(text: &str, left: f32, right: f32, bottom: f32) -> Cell {
    Cell {
        text: text.to_string(),
        area: words::Area {
            left,
            top: bottom - 40.0,
            right,
            bottom,
        },
    }
}

#[test]
fn a_cell_becomes_one_glyph_measured_up_from_the_foot_of_the_picture() {
    let g = glyphs(
        &[
            cell("New York ", 40.0, 120.0, 90.0),
            cell(" ", 130.0, 140.0, 90.0),
        ],
        400.0,
    );
    assert_eq!(
        g,
        vec![Glyph {
            x: 40.0,
            y: 310.0,
            width: 80.0,
            size: 40.0,
            text: "New York".to_string(),
        }]
    );
}

/// Cells where a 40 px print of a table puts them: the detector that reads
/// text PDFs reads them as the same table.
#[test]
fn recognised_cells_of_a_table_are_detected_as_that_table() {
    let rows = [
        ["City", "Visitors", "Share"],
        ["New York", "1200", "0.25"],
        ["Cologne", "455", "0.09"],
    ];
    let mut read = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let left = 40.0 + 360.0 * c as f32;
            let right = left + 24.0 * text.len() as f32;
            read.push(cell(text, left, right, 100.0 + 70.0 * r as f32));
        }
    }
    let want: Vec<Vec<String>> = rows
        .iter()
        .map(|r| r.iter().map(|s| s.to_string()).collect())
        .collect();
    assert_eq!(detect_tables(&glyphs(&read, 400.0)), vec![want]);
}

#[test]
fn nothing_stops_progress_none() {
    assert!(!Progress::none().stopped());
}

fn with_table(page: u32) -> PdfScan {
    PdfScan {
        tables: vec![FoundTable {
            page,
            rows: vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]],
        }],
        page_count: 3,
        ..PdfScan::default()
    }
}

#[test]
fn only_unrecognised_scanned_pages_without_an_invoice_are_pending() {
    let mut s = with_table(1);
    assert_eq!(pending(&s), None);
    s.image_pages = vec![2, 3];
    assert_eq!(pending(&s), Some(2));
    s.recognised = true;
    assert_eq!(pending(&s), None);
    s.recognised = false;
    s.invoice = Some("<Invoice/>".into());
    assert_eq!(pending(&s), None);
}

#[test]
fn the_note_names_scanned_pages_until_they_are_recognised() {
    let mut s = with_table(1);
    assert_eq!(note_for(&s, false), None);
    s.image_pages = vec![2];
    assert_eq!(
        note_for(&s, false),
        Some(t("pdfread.note_scanned").replace("{pages}", "2"))
    );
    s.recognised = true;
    s.recognised_pages = vec![2];
    assert_eq!(
        note_for(&s, false),
        Some(t("ocr.recognised_note").replace("{pages}", "2"))
    );
    s.unreadable = vec![(3, "JBIG2".into())];
    let note = note_for(&s, false).unwrap();
    assert!(note.contains("JBIG2"), "{note}");
    assert_eq!(note_for(&PdfScan::default(), false), None);
}

#[test]
fn a_picture_note_says_its_table_came_from_recognition() {
    let mut s = with_table(1);
    s.image_pages = vec![1];
    s.recognised = true;
    s.recognised_pages = vec![1];
    assert_eq!(note_for(&s, true), Some(t("ocr.picture_note")));
}

#[test]
fn the_scan_cache_forgets_a_file_once_it_changes() {
    let f = tempfile::NamedTempFile::new().unwrap();
    remember(f.path(), &with_table(7));
    assert_eq!(cached(f.path()).unwrap().tables[0].page, 7);
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    f.as_file().set_modified(later).unwrap();
    assert!(cached(f.path()).is_none());
}
