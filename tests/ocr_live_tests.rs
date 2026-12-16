//! Text recognition against the real models. Downloads them (12 MB) into
//! the settings folder unless they are there. Gated: `OCTA_TEST_OCR=1`.
//! Without it every test prints "skipped" and PASSES, so CI's `ocr-live`
//! job fails a log that says so.
//!
//! Run by hand: `OCTA_TEST_OCR=1 OCTA_CONFIG_DIR=$(mktemp -d) cargo test
//! --test ocr_live_tests -- --nocapture --test-threads=1`

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use octa::data::DataTable;
use octa::formats::FormatReader;
use octa::formats::image_reader::ImageReader;
use octa::formats::ocr::models;
use octa::formats::ocr::testing::{png, scanned_page, scanned_pdf, table_picture, tiff_pages};
use octa::formats::pdf_reader::{PdfReader, detect_tables};

fn enabled() -> bool {
    if std::env::var_os("OCTA_TEST_OCR").is_none() {
        eprintln!("skipped: OCTA_TEST_OCR is not set");
        return false;
    }
    if !models::ready() {
        let m = models::Models::real().expect("a settings folder (set OCTA_CONFIG_DIR)");
        models::download_into(&m, &AtomicBool::new(false), &|_, _| {})
            .expect("downloading the models");
    }
    true
}

const CITIES: &[&[&str]] = &[
    &["City", "Visitors", "Share"],
    &["Tokyo", "1200", "0.25"],
    &["Helsinki", "870", "0.18"],
    &["Cologne", "455", "0.09"],
];

const PRODUCTS: &[&[&str]] = &[
    &["Product", "Price", "Stock"],
    &["Paper", "4.25", "120"],
    &["Ink", "19.95", "8"],
];

fn texts(t: &DataTable) -> Vec<Vec<String>> {
    let mut out = vec![t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>()];
    out.extend(
        t.rows
            .iter()
            .map(|r| r.iter().map(|c| c.to_string()).collect()),
    );
    out
}

fn want(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|r| r.iter().map(|s| s.to_string()).collect())
        .collect()
}

fn file(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

#[test]
fn a_png_of_a_table_reads_as_that_table() {
    if !enabled() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = file(&dir, "cities.png", &png(&table_picture(CITIES)));
    let started = Instant::now();
    let t = ImageReader.read_file(&p).unwrap();
    eprintln!("one page recognised in {:?}", started.elapsed());
    assert_eq!(texts(&t), want(CITIES));
}

#[test]
fn every_page_of_a_tiff_is_read() {
    if !enabled() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pages = [table_picture(CITIES), table_picture(PRODUCTS)];
    let p = file(&dir, "two.tiff", &tiff_pages(&pages));
    let names: Vec<String> = ImageReader
        .list_tables(&p)
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, ["Page 1, table 1", "Page 2, table 1"]);
    let second = ImageReader.read_table(&p, "Page 2, table 1").unwrap();
    assert_eq!(texts(&second), want(PRODUCTS));
}

#[test]
fn a_scanned_pdf_reads_as_its_table_and_says_where_it_came_from() {
    if !enabled() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = file(&dir, "scan.pdf", &scanned_pdf(&[table_picture(CITIES)]));
    assert_eq!(texts(&PdfReader.read_file(&p).unwrap()), want(CITIES));
    let note = octa::formats::ocr::note(&p).expect("a note");
    assert!(note.contains('1'), "{note}");
}

/// What people scan: a full page of a ruled table, askew, grainy. One
/// letter in a few hundred may be misread, the table itself may not.
#[test]
fn a_whole_scanned_page_keeps_its_rows_and_columns() {
    if !enabled() {
        return;
    }
    let names = ["Tokyo", "New York", "Cologne", "Helsinki", "Buenos Aires"];
    let mut want = vec![
        ["Number", "City", "Visitors", "Share", "Date"]
            .map(String::from)
            .to_vec(),
    ];
    for i in 0..30usize {
        want.push(vec![
            (1001 + i).to_string(),
            names[i % names.len()].to_string(),
            (1234 * (i + 1) % 9871).to_string(),
            format!("{:.2}", (i as f32 * 0.37 + 0.13) % 1.0),
            format!("2026-{:02}-{:02}", i % 12 + 1, i % 28 + 1),
        ]);
    }
    for degrees in [0.0, 1.0, -2.5] {
        let started = Instant::now();
        let read = octa::formats::ocr::recognise(&scanned_page(&want, degrees)).unwrap();
        let took = started.elapsed();
        let tables = detect_tables(&read);
        assert_eq!(tables.len(), 1, "{degrees} degrees: {tables:?}");
        let (rows, cols) = (tables[0].len(), tables[0][0].len());
        assert_eq!((rows, cols), (31, 5), "{degrees} degrees: {tables:?}");
        let cells = want.iter().flatten().zip(tables[0].iter().flatten());
        let wrong: Vec<_> = cells.filter(|(a, b)| a != b).collect();
        eprintln!("{degrees} degrees in {took:?}, misread: {wrong:?}");
        assert!(wrong.len() <= 5, "{degrees} degrees: {wrong:?}");
    }
}

#[test]
fn the_samples_read() {
    if !enabled() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/pictures");
    for name in ["table.png", "table-two-pages.tiff", "scanned-table.pdf"] {
        let reader: &dyn FormatReader = if name.ends_with(".pdf") {
            &PdfReader
        } else {
            &ImageReader
        };
        let tables = reader.list_tables(&root.join(name)).unwrap().unwrap();
        assert!(!tables.is_empty(), "{name}");
    }
}
