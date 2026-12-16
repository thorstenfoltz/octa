//! Unit tests for the background job. Included via `#[path]`.

use std::time::{Duration, Instant};

use super::*;
use crate::formats::ocr::models::ModelFile;
use crate::reference::test_server::{ok, serve};

const A: ModelFile = ModelFile {
    name: "a.onnx",
    sha256: "f2b3cbe41413047352141e5b863d87e696ec4f52b503040dba3a5700acd529a0",
    bytes: 8,
};
const B: ModelFile = ModelFile {
    name: "b.onnx",
    sha256: "58ce079bfa5eae7086390db8a4a3069c469d25b48ae8d3f4dd6ecc37f04fff60",
    bytes: 10,
};

fn wait(work: &Work) -> Vec<Done> {
    let start = Instant::now();
    while work.busy() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the job never ended"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    work.take_done()
}

#[test]
fn a_download_alone_ends_as_downloaded() {
    let (base, _server) = serve(vec![ok(b"detector", ""), ok(b"recogniser", "")]);
    let dir = tempfile::tempdir().unwrap();
    let work = Work::default();
    let m = Models {
        dir: dir.path().to_path_buf(),
        bases: vec![base],
        files: vec![A, B],
    };
    assert!(work.start(m, true, None));
    assert_eq!(wait(&work), vec![Done::Downloaded]);
    assert!(dir.path().join("b.onnx").exists());
    assert_eq!(work.file(), None);
}

#[test]
fn a_failed_download_says_why() {
    let (base, _server) = serve(vec![ok(b"wrong!!!", "")]);
    let dir = tempfile::tempdir().unwrap();
    let work = Work::default();
    let m = Models {
        dir: dir.path().to_path_buf(),
        bases: vec![base],
        files: vec![A, B],
    };
    work.start(m, true, None);
    match wait(&work).as_slice() {
        [Done::DownloadFailed(None, msg)] => assert!(msg.contains("SHA-256"), "{msg}"),
        other => panic!("expected a failed download, got {other:?}"),
    }
}

#[test]
fn recognising_without_models_fails_naming_the_file_and_the_way_out() {
    let models_dir = tempfile::tempdir().unwrap();
    let picture = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    let blank = image::GrayImage::from_pixel(32, 16, image::Luma([255]));
    std::fs::write(picture.path(), crate::formats::ocr::testing::png(&blank)).unwrap();
    let work = Work::default();
    let m = Models {
        dir: models_dir.path().to_path_buf(),
        bases: Vec::new(),
        files: crate::formats::ocr::models::FILES.to_vec(),
    };
    work.start(m, false, Some(picture.path().to_path_buf()));
    match wait(&work).as_slice() {
        [Done::ReadFailed(path, msg)] => {
            assert_eq!(path, picture.path());
            assert!(msg.contains("--download-ocr-models"), "{msg}");
        }
        other => panic!("expected a failed read, got {other:?}"),
    }
}

#[test]
fn each_step_reads_as_words_and_a_share() {
    assert_eq!(
        describe(&Step::Recognising { page: 2, pages: 5 }),
        t("ocr.recognising")
            .replace("{page}", "2")
            .replace("{pages}", "5")
    );
    assert_eq!(
        fraction(&Step::Recognising { page: 1, pages: 4 }),
        Some(0.0)
    );
    assert_eq!(
        fraction(&Step::Downloading { got: 5, total: 10 }),
        Some(0.5)
    );
    assert_eq!(fraction(&Step::Preparing), None);
}
