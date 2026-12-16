//! The file the user opened last is the one on screen, whatever arrives when.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::app::cloud_browser::CloudOpenResult;

fn app(files: Vec<PathBuf>, pinned: &[&Path]) -> OctaApp {
    let settings = octa::ui::settings::AppSettings {
        pinned_tabs: pinned
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        restore_session: false,
        ..Default::default()
    };
    OctaApp::new(files, settings, octa::ui::settings::IconVariant::Rose)
}

/// A CSV whose only column is `column`. `big` puts it over the size that is
/// read on a worker.
fn csv(dir: &Path, column: &str, big: bool) -> PathBuf {
    let path = dir.join(format!("{column}.csv"));
    let rows = if big { 900_000 } else { 2 };
    std::fs::write(&path, format!("{column}\n{}", "123456789\n".repeat(rows))).unwrap();
    path
}

fn shown(app: &OctaApp) -> String {
    let table = &app.tabs[app.active_tab].table;
    table.columns.first().map_or("", |c| c.name.as_str()).into()
}

/// Every tab's column, in tab order; an empty tab is "".
fn all(app: &OctaApp) -> Vec<String> {
    let name = |t: &crate::app::state::TabState| {
        let first = t.table.columns.first();
        first.map_or(String::new(), |c| c.name.clone())
    };
    app.tabs.iter().map(name).collect()
}

fn finish_reads(app: &mut OctaApp) {
    let until = Instant::now() + Duration::from_secs(60);
    while !app.pending_loads.is_empty() {
        assert!(Instant::now() < until, "the read never ended");
        app.drive_pending_load(&egui::Context::default());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The download `open` was asked for is there.
fn download_lands(app: &mut OctaApp, open: Open, path: &Path, key: &str) {
    let mut queue = app.cloud_browser.pending_open.lock().unwrap();
    queue.push(CloudOpenResult::Ready {
        path: path.to_path_buf(),
        label: key.into(),
        conn_id: "c".into(),
        key: key.into(),
        open,
    });
    drop(queue);
    app.drain_cloud_pending_open(&egui::Context::default());
}

#[test]
fn a_file_octa_is_started_with_is_shown_over_the_pinned_ones() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (csv(dir.path(), "old", false), csv(dir.path(), "new", false));
    let mut app = app(vec![new], &[&old]);
    let files = app.files_to_open_at_start(&egui::Context::default());
    app.enqueue_open_files(files);
    for _ in 0..3 {
        app.drain_pending_open_queue();
    }
    assert_eq!(shown(&app), "new");
    assert_eq!(all(&app), ["old", "new"]);
}

#[test]
fn a_big_file_that_arrives_late_stays_behind_the_one_opened_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(vec![], &[]);
    app.load_file(csv(dir.path(), "big", true));
    assert!(!app.pending_loads.is_empty(), "the read is on a worker");
    app.load_file(csv(dir.path(), "small", false));
    finish_reads(&mut app);
    assert_eq!(shown(&app), "small");
    assert_eq!(all(&app), ["small", "big"]);
}

#[test]
fn a_big_cloud_file_lands_in_its_own_tab_and_stays_behind() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(vec![], &[]);
    let open = app.begin_open("cloud:c:big.csv");
    let big = csv(dir.path(), "big", true);
    download_lands(&mut app, open, &big, "big.csv");
    assert!(!app.pending_loads.is_empty(), "the read is on a worker");
    app.load_file(csv(dir.path(), "small", false));
    finish_reads(&mut app);
    assert_eq!(shown(&app), "small");
    assert_eq!(all(&app), ["big", "small"]);
    assert_eq!(app.tabs[0].cloud_origin.as_ref().unwrap().key, "big.csv");
    assert!(app.tabs[1].cloud_origin.is_none());
}

#[test]
fn two_big_files_opened_in_a_row_both_arrive() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(vec![], &[]);
    app.load_file(csv(dir.path(), "first", true));
    app.load_file(csv(dir.path(), "second", true));
    finish_reads(&mut app);
    assert_eq!(shown(&app), "second");
    let mut tabs = all(&app);
    tabs.sort();
    assert_eq!(tabs, ["first", "second"]);
}

/// The unpacked copy must stay tied to its `.gz`, or Save writes to a temp
/// file nobody sees.
#[test]
fn a_big_packed_file_still_saves_to_its_gz_after_another_open() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let plain = std::fs::read(csv(dir.path(), "big", true)).unwrap();
    let gz = dir.path().join("packed.csv.gz");
    let file = std::fs::File::create(&gz).unwrap();
    let mut pack = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    pack.write_all(&plain).unwrap();
    pack.finish().unwrap();

    let mut app = app(vec![], &[]);
    app.load_file(gz.clone());
    app.load_file(csv(dir.path(), "small", false));
    finish_reads(&mut app);
    let packed = app.tabs.iter().find(|t| t.table.columns[0].name == "big");
    let origin = packed.unwrap().compressed_origin.as_ref();
    assert_eq!(origin.expect("the .gz it came from").original, gz);
}

#[test]
fn a_slow_download_stays_behind_the_one_clicked_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(vec![], &[]);
    let slow = app.begin_open("cloud:c:slow.csv");
    let fast = app.begin_open("cloud:c:fast.csv");
    let files = ["slow", "fast"].map(|name| csv(dir.path(), name, false));
    download_lands(&mut app, fast, &files[1], "fast.csv");
    download_lands(&mut app, slow, &files[0], "slow.csv");
    assert_eq!(shown(&app), "fast");
    assert_eq!(all(&app), ["fast", "slow"]);
    let keys = app
        .tabs
        .iter()
        .map(|t| &t.cloud_origin.as_ref().unwrap().key);
    assert_eq!(keys.collect::<Vec<_>>(), ["fast.csv", "slow.csv"]);
}

/// Auto-refresh may run while a download is on its way. Reading a tab again is
/// not opening something else.
#[test]
fn a_refresh_meanwhile_does_not_hold_a_new_file_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(vec![], &[]);
    app.load_file(csv(dir.path(), "old", false));
    let clicked = app.begin_open("cloud:c:new.csv");
    app.refresh_tab(0, true, &egui::Context::default());
    let new = csv(dir.path(), "new", false);
    download_lands(&mut app, clicked, &new, "new.csv");
    assert_eq!(shown(&app), "new");
    assert_eq!(all(&app), ["old", "new"]);
}

#[test]
fn the_next_file_waits_while_the_very_large_one_is_asked_about() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(vec![], &[]);
    app.settings.large_file_min_bytes = 1024 * 1024;
    let files = ["first", "second"].map(|name| csv(dir.path(), name, true));
    app.enqueue_open_files(files.to_vec());
    app.drain_pending_open_queue();
    app.drain_pending_open_queue();
    let asked = app.pending_large_file_notice.as_ref().unwrap();
    assert_eq!(asked.path, files[0], "the second question took its place");
}
