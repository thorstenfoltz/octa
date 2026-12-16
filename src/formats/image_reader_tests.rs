//! Unit tests for the Picture reader. Included via `#[path]`. No models.

use super::*;
use crate::formats::ocr::testing::{png, tiff_pages};
use image::{GrayImage, Luma};

fn without_models<T>(f: impl FnOnce() -> T) -> T {
    let empty = tempfile::tempdir().unwrap();
    crate::formats::ocr::models::with_dir(empty.path(), f)
}

fn blank() -> GrayImage {
    GrayImage::from_pixel(32, 16, Luma([255]))
}

fn file(suffix: &str, bytes: &[u8]) -> tempfile::NamedTempFile {
    let f = tempfile::Builder::new().suffix(suffix).tempfile().unwrap();
    std::fs::write(f.path(), bytes).unwrap();
    f
}

#[test]
fn a_picture_without_the_models_says_how_to_get_them() {
    let f = file(".png", &png(&blank()));
    let msg = without_models(|| format!("{:#}", ImageReader.read_file(f.path()).unwrap_err()));
    assert!(msg.contains("--download-ocr-models"), "{msg}");
    let msg = without_models(|| format!("{:#}", ImageReader.list_tables(f.path()).unwrap_err()));
    assert!(msg.contains("--download-ocr-models"), "{msg}");
}

#[test]
fn a_picture_waits_for_recognition_of_every_page() {
    let png_file = file(".png", &png(&blank()));
    let tiff_file = file(".tif", &tiff_pages(&[blank(), blank(), blank()]));
    assert_eq!(crate::formats::ocr::needs(png_file.path()), Some(1));
    assert_eq!(crate::formats::ocr::needs(tiff_file.path()), Some(3));
}

#[test]
fn other_files_never_wait_for_recognition() {
    let csv = file(".csv", b"a,b\n1,2\n");
    assert_eq!(crate::formats::ocr::needs(csv.path()), None);
}

#[test]
fn a_recognised_picture_without_a_table_says_so() {
    let scan = PdfScan {
        image_pages: vec![1],
        page_count: 1,
        recognised: true,
        recognised_pages: vec![1],
        ..PdfScan::default()
    };
    assert_eq!(format!("{}", no_table(&scan)), t("ocr.picture_no_table"));
}

#[test]
fn a_stopped_recognition_says_stopped() {
    let f = file(".png", &png(&blank()));
    let stop = std::sync::atomic::AtomicBool::new(true);
    let progress = crate::formats::ocr::Progress {
        cancel: &stop,
        page: &|_, _| {},
    };
    let err = without_models(|| recognise(f.path(), &progress).unwrap_err());
    assert!(err.is::<crate::formats::ocr::Stopped>(), "{err:#}");
}

/// Writes `samples/pictures/`. Run by hand:
/// `cargo test --lib write_picture_samples -- --ignored`
#[test]
#[ignore]
fn write_picture_samples() {
    use crate::formats::ocr::testing::{scanned_pdf, table_picture};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/pictures");
    std::fs::create_dir_all(&dir).unwrap();
    let first = table_picture(&[
        &["City", "Visitors", "Share"],
        &["Tokyo", "1200", "0.25"],
        &["Helsinki", "870", "0.18"],
        &["Cologne", "455", "0.09"],
    ]);
    let second = table_picture(&[
        &["Product", "Price", "Stock"],
        &["Paper", "4.25", "120"],
        &["Ink", "19.95", "8"],
    ]);
    std::fs::write(dir.join("table.png"), png(&first)).unwrap();
    std::fs::write(
        dir.join("table-two-pages.tiff"),
        tiff_pages(&[first.clone(), second]),
    )
    .unwrap();
    std::fs::write(dir.join("scanned-table.pdf"), scanned_pdf(&[first])).unwrap();
}
