//! Unit tests for the model files. Included via `#[path]`. A stand-in
//! server, never the internet.

use super::*;
use crate::reference::test_server::{ok, serve, status};

/// Two tiny stand-ins: "detector" and "recogniser", hashed by `sha256sum`.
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

fn models(dir: &Path, bases: &[&str]) -> Models {
    Models {
        dir: dir.to_path_buf(),
        bases: bases.iter().map(|b| b.to_string()).collect(),
        files: vec![A, B],
    }
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn the_pinned_models_add_up_to_twelve_megabytes() {
    assert_eq!(total_bytes(), 12_212_656);
}

#[test]
fn nothing_is_missing_both_right_is_ready_anything_else_is_damaged() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(state_in(dir.path(), &[A, B]), State::Missing);
    std::fs::write(dir.path().join("a.onnx"), "detector").unwrap();
    assert_eq!(state_in(dir.path(), &[A, B]), State::Damaged);
    std::fs::write(dir.path().join("b.onnx"), "recogniser").unwrap();
    assert_eq!(state_in(dir.path(), &[A, B]), State::Ready);
    std::fs::write(dir.path().join("b.onnx"), "short").unwrap();
    assert_eq!(state_in(dir.path(), &[A, B]), State::Damaged);
    assert_eq!(stored_bytes_in(dir.path(), &[A, B]), 13);
}

#[test]
fn a_download_checks_each_file_and_keeps_both() {
    let (base, server) = serve(vec![ok(b"detector", ""), ok(b"recogniser", "")]);
    let dir = tempfile::tempdir().unwrap();
    let last = std::cell::Cell::new((0, 0));
    download_into(&models(dir.path(), &[&base]), &never(), &|got, total| {
        last.set((got, total))
    })
    .unwrap();
    assert_eq!(state_in(dir.path(), &[A, B]), State::Ready);
    assert_eq!(last.get(), (18, 18));
    let heads = server.join().unwrap();
    assert!(heads[0].starts_with("GET /a.onnx "), "{heads:?}");
    assert!(heads[1].starts_with("GET /b.onnx "), "{heads:?}");
}

#[test]
fn a_file_missing_at_the_first_address_comes_from_the_next() {
    let (first, _a) = serve(vec![status(404), status(404)]);
    let (second, _b) = serve(vec![ok(b"detector", ""), ok(b"recogniser", "")]);
    let dir = tempfile::tempdir().unwrap();
    download_into(
        &models(dir.path(), &[&first, &second]),
        &never(),
        &|_, _| {},
    )
    .unwrap();
    assert_eq!(state_in(dir.path(), &[A, B]), State::Ready);
}

#[test]
fn a_file_that_is_not_the_pinned_one_is_refused_and_not_kept() {
    let (base, _server) = serve(vec![ok(b"detectoR", "")]);
    let dir = tempfile::tempdir().unwrap();
    let err = download_into(&models(dir.path(), &[&base]), &never(), &|_, _| {}).unwrap_err();
    assert!(format!("{err:#}").contains("SHA-256"), "{err:#}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_stopped_download_leaves_nothing_behind() {
    let (base, _server) = serve(vec![ok(b"detector", "")]);
    let dir = tempfile::tempdir().unwrap();
    let err = download_into(
        &models(dir.path(), &[&base]),
        &AtomicBool::new(true),
        &|_, _| {},
    )
    .unwrap_err();
    assert!(err.is::<super::super::Stopped>(), "{err:#}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn delete_removes_the_models_and_their_empty_folder() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("ocr");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("a.onnx"), "detector").unwrap();
    delete_in(&dir, &[A, B]).unwrap();
    assert!(!dir.exists());
}

#[test]
fn with_dir_points_this_thread_at_a_folder_and_puts_it_back() {
    let outer = tempfile::tempdir().unwrap();
    let inner = tempfile::tempdir().unwrap();
    with_dir(outer.path(), || {
        assert_eq!(dir().as_deref(), Some(outer.path()));
        with_dir(inner.path(), || {
            assert_eq!(dir().as_deref(), Some(inner.path()))
        });
        assert_eq!(dir().as_deref(), Some(outer.path()));
        let other = std::thread::spawn(dir).join().unwrap();
        assert_ne!(other.as_deref(), Some(outer.path()));
    });
}

#[test]
fn without_models_the_engine_says_how_to_get_them() {
    let empty = tempfile::tempdir().unwrap();
    let err = with_dir(empty.path(), || engine().err().unwrap());
    assert!(
        format!("{err:#}").contains("--download-ocr-models"),
        "{err:#}"
    );
}

#[test]
fn models_of_the_right_size_that_do_not_load_are_damaged() {
    let dir = tempfile::tempdir().unwrap();
    for f in FILES {
        std::fs::write(dir.path().join(f.name), vec![0u8; f.bytes as usize]).unwrap();
    }
    let err = with_dir(dir.path(), || engine().err().unwrap());
    assert!(err.is::<Damaged>(), "{err:#}");
}
