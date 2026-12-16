use super::*;
use crate::formats::{ThreadRowCap, read_table_auto};

fn long_csv(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, "id\n1\n2\n3\n4\n5\n").unwrap();
    path
}

#[test]
fn a_read_the_cap_stopped_is_remembered_once() {
    take();
    let dir = tempfile::tempdir().unwrap();
    let path = long_csv(dir.path(), "long.csv");
    let _cap = ThreadRowCap::new(2);
    read_table_auto(&path, None, u64::MAX).unwrap();
    read_table_auto(&path, None, u64::MAX).unwrap();
    let reads = take();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(reads[0].path, path);
    assert_eq!(reads[0].rows, 2);
    assert!(take().is_empty(), "taken once");
}

#[test]
fn a_whole_read_leaves_nothing() {
    take();
    let dir = tempfile::tempdir().unwrap();
    let path = long_csv(dir.path(), "long.csv");
    let _cap = ThreadRowCap::new(5);
    read_table_auto(&path, None, u64::MAX).unwrap();
    assert!(take().is_empty());
}

/// A GUI session reads for as long as it runs and nobody ever takes these.
#[test]
fn the_list_stays_small() {
    take();
    let dir = tempfile::tempdir().unwrap();
    let _cap = ThreadRowCap::new(2);
    for i in 0..MAX_REMEMBERED + 3 {
        let path = long_csv(dir.path(), &format!("f{i}.csv"));
        read_table_auto(&path, None, u64::MAX).unwrap();
    }
    assert_eq!(take().len(), MAX_REMEMBERED);
}

/// A folder of parts read as one table names the files of another format,
/// once per folder; a folder of one format names none.
#[test]
fn a_folder_read_remembers_the_files_it_left_out() {
    take_left_out();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "id\n1\n").unwrap();
    std::fs::write(dir.path().join("b.csv"), "id\n2\n").unwrap();
    read_table_auto(dir.path(), None, u64::MAX).unwrap();
    assert!(take_left_out().is_empty());
    std::fs::write(dir.path().join("stray.jsonl"), "{\"x\": 1}\n").unwrap();
    read_table_auto(dir.path(), None, u64::MAX).unwrap();
    read_table_auto(dir.path(), None, u64::MAX).unwrap();
    let left = take_left_out();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].files, ["stray.jsonl"]);
    assert!(take_left_out().is_empty(), "taken once");
}

/// A table recognised in a picture, or taken from a PDF some of whose pages
/// were not read, is answered with that note on every headless surface.
#[test]
fn a_read_remembers_what_there_is_to_say_about_scanned_pages() {
    use crate::formats::pdf_reader::{FoundTable, PdfScan};
    take_pages();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.png");
    std::fs::write(&path, b"x").unwrap();
    crate::formats::ocr::remember(
        &path,
        &PdfScan {
            tables: vec![FoundTable {
                page: 1,
                rows: vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]],
            }],
            page_count: 1,
            recognised: true,
            ..PdfScan::default()
        },
    );
    read_table_auto(&path, None, u64::MAX).unwrap();
    read_table_auto(&path, None, u64::MAX).unwrap();
    let notes = take_pages();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("scan.png"), "{notes:?}");
    assert!(take_pages().is_empty(), "taken once");
}
