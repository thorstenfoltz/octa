//! The question before a scanned file opens, answered the way a user
//! answers it. Never the developer's own models.

use std::time::{Duration, Instant};

use super::*;
use octa::formats::ocr::models::{FILES, with_dir};

fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

fn picture() -> tempfile::NamedTempFile {
    let f = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    let blank = image::GrayImage::from_pixel(32, 16, image::Luma([255]));
    std::fs::write(f.path(), octa::formats::ocr::testing::png(&blank)).unwrap();
    f
}

#[test]
fn a_picture_without_models_asks_before_anything_opens() {
    let models = tempfile::tempdir().unwrap();
    let f = picture();
    let mut app = app();
    with_dir(models.path(), || app.load_file(f.path().to_path_buf()));
    let prompt = app.pending_ocr_prompt.as_ref().expect("a question");
    assert!(prompt.picture && !prompt.damaged);
    assert_eq!(prompt.pages, 1);
    assert_eq!(app.tabs[app.active_tab].table.col_count(), 0);
    assert!(app.tabs[app.active_tab].parse_error_banner.is_none());
}

#[test]
fn not_now_opens_the_file_with_the_reason_and_does_not_ask_again() {
    let models = tempfile::tempdir().unwrap();
    let f = picture();
    let mut app = app();
    with_dir(models.path(), || {
        app.load_file(f.path().to_path_buf());
        app.answer_ocr_prompt(OcrAnswer::NotNow);
    });
    assert!(app.pending_ocr_prompt.is_none());
    let banner = app.tabs[app.active_tab]
        .parse_error_banner
        .clone()
        .unwrap_or_default();
    assert!(banner.contains("--download-ocr-models"), "{banner}");
    with_dir(models.path(), || app.load_file(f.path().to_path_buf()));
    assert!(app.pending_ocr_prompt.is_none(), "asked twice");
}

#[test]
fn closing_the_question_opens_nothing() {
    let models = tempfile::tempdir().unwrap();
    let f = picture();
    let mut app = app();
    with_dir(models.path(), || {
        app.load_file(f.path().to_path_buf());
        app.answer_ocr_prompt(OcrAnswer::Close);
    });
    assert!(app.pending_ocr_prompt.is_none());
    assert_eq!(app.tabs.len(), 1);
    assert!(app.tabs[0].parse_error_banner.is_none());
    assert!(app.ocr_declined.is_empty());
}

#[test]
fn models_cut_short_ask_to_download_again() {
    let models = tempfile::tempdir().unwrap();
    std::fs::write(models.path().join(FILES[0].name), b"cut").unwrap();
    let f = picture();
    let mut app = app();
    with_dir(models.path(), || app.load_file(f.path().to_path_buf()));
    assert!(app.pending_ocr_prompt.as_ref().expect("a question").damaged);
}

#[test]
fn models_that_do_not_load_end_in_the_same_question() {
    let models = tempfile::tempdir().unwrap();
    for m in FILES {
        std::fs::write(models.path().join(m.name), vec![0u8; m.bytes as usize]).unwrap();
    }
    let f = picture();
    let mut app = app();
    with_dir(models.path(), || app.load_file(f.path().to_path_buf()));
    assert!(
        app.pending_ocr_prompt.is_none(),
        "ready models start the job"
    );
    let start = Instant::now();
    while app.ocr_work.busy() {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(10));
    }
    with_dir(models.path(), || app.drive_ocr());
    assert!(app.pending_ocr_prompt.as_ref().expect("a question").damaged);
}

#[test]
fn a_csv_is_never_asked_about() {
    let f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(f.path(), "a,b\n1,2\n").unwrap();
    let mut app = app();
    assert!(!app.intercept_scanned(f.path()));
}

/// A scan from the cloud waits in an empty tab that already stands for the
/// cloud object. Whatever else opens meanwhile must not land there, or its
/// Save would overwrite the scan.
#[test]
fn another_file_never_opens_in_the_tab_of_a_cloud_scan() {
    use crate::app::cloud_browser::CloudOpenResult;
    let models = tempfile::tempdir().unwrap();
    let scan = picture();
    let csv = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    std::fs::write(csv.path(), "a,b\n1,2\n").unwrap();
    let mut app = app();
    with_dir(models.path(), || {
        app.cloud_browser
            .pending_open
            .lock()
            .unwrap()
            .push(CloudOpenResult::Ready {
                path: scan.path().to_path_buf(),
                label: "scan.png".into(),
                conn_id: "c".into(),
                key: "scan.png".into(),
                open: Default::default(),
            });
        app.drain_cloud_pending_open(&egui::Context::default());
        assert!(app.pending_ocr_prompt.is_some());
        app.load_file(csv.path().to_path_buf());
        assert!(app.tabs[app.active_tab].cloud_origin.is_none());
        assert_eq!(app.tabs[app.active_tab].table.col_count(), 2);
        app.answer_ocr_prompt(OcrAnswer::NotNow);
    });
    let tab = &app.tabs[app.active_tab];
    assert_eq!(
        tab.cloud_origin.as_ref().expect("the cloud object").key,
        "scan.png"
    );
    assert!(tab.parse_error_banner.is_some());
    assert_eq!(app.tabs.len(), 2);
}

#[test]
fn calling_a_cloud_scan_off_leaves_an_ordinary_empty_tab() {
    let models = tempfile::tempdir().unwrap();
    let scan = picture();
    let mut app = app();
    with_dir(models.path(), || {
        app.load_file(scan.path().to_path_buf());
        app.tabs[0].cloud_file = Some(scan.path().to_path_buf());
        app.tabs[0].custom_tab_label = Some("scan.png".into());
        app.answer_ocr_prompt(OcrAnswer::Close);
    });
    assert!(app.tabs[0].cloud_file.is_none() && app.tabs[0].custom_tab_label.is_none());
}
