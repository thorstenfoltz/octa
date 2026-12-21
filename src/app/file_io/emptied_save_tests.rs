use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};
use octa::formats::FormatReader;
use octa::formats::parquet_reader::ParquetReader;

/// `city` and `price` (whole numbers) over two rows in tab 0, opened from
/// `path`, with `n/a` typed into a price.
fn app_at(path: &Path) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let col = |name: &str, data_type: &str| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    };
    let row = |city: &str, price| vec![CellValue::String(city.into()), CellValue::Int(price)];
    let mut table = DataTable {
        columns: vec![col("city", "Utf8"), col("price", "Int64")],
        rows: vec![row("Ghent", 5), row("Bruges", 7)],
        source_path: Some(path.to_string_lossy().into_owned()),
        ..DataTable::empty()
    };
    table.set(1, 1, CellValue::String("n/a".into()));
    app.tabs[0].table = table;
    app.tabs[0].filtered_rows = vec![0, 1];
    app
}

/// Run the save jobs, as the frame loop does, until tab 0's save landed.
fn land(app: &mut OctaApp) {
    let ctx = eframe::egui::Context::default();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.tabs[0].saving.is_some() {
        assert!(std::time::Instant::now() < until, "the save never landed");
        app.drive_save_jobs(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn prices(path: &Path) -> Vec<CellValue> {
    let table = ParquetReader.read_file(path).unwrap();
    (0..table.row_count())
        .map(|r| table.get(r, 1).unwrap().clone())
        .collect()
}

#[test]
fn a_save_that_would_empty_a_value_asks_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.parquet", "a.arrow", "a.orc"] {
        let path = dir.path().join(name);
        let mut app = app_at(&path);
        app.save_tab(0);
        land(&mut app);
        let prompt = app.pending_emptied_save.as_ref().expect(name);
        let lost = &prompt.lost[0];
        assert_eq!(
            (lost.column.as_str(), lost.count, lost.first.as_str()),
            ("price", 1, "n/a"),
            "{name}"
        );
        assert!(!path.exists(), "{name}");
        // Cancel leaves the tab with its edit, and the next save asks again.
        app.answer_emptied_question(false);
        assert!(app.pending_emptied_save.is_none());
        assert!(!path.exists() && app.tabs[0].table.is_modified(), "{name}");
        app.save_tab(0);
        assert!(app.pending_emptied_save.is_some(), "{name}");
    }
}

#[test]
fn an_agreed_save_goes_through_and_only_a_new_misfit_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.parquet");
    let mut app = app_at(&path);
    app.save_tab(0);
    app.answer_emptied_question(true);
    land(&mut app);
    assert_eq!(prices(&path), [CellValue::Int(5), CellValue::Null]);
    assert!(!app.tabs[0].table.is_modified());

    // Another edit, the same misfit: no second question.
    app.tabs[0].table.set(0, 1, CellValue::Int(6));
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_emptied_save.is_none());
    assert_eq!(prices(&path)[0], CellValue::Int(6));

    app.tabs[0].table.set(0, 1, CellValue::Float(2.5));
    app.save_tab(0);
    assert!(
        app.pending_emptied_save.is_some(),
        "2.5 has no place either"
    );
    assert_eq!(prices(&path)[0], CellValue::Int(6), "nothing written yet");
}

/// A column turned into text keeps every value, and a text file has a place
/// for all of them: no question.
#[test]
fn nothing_is_asked_where_nothing_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.csv", "a.xlsx", "a.json"] {
        let path = dir.path().join(name);
        let mut app = app_at(&path);
        app.save_tab(0);
        land(&mut app);
        assert!(
            app.pending_emptied_save.is_none() && path.exists(),
            "{name}"
        );
    }
    let path = dir.path().join("a.parquet");
    let mut app = app_at(&path);
    app.tabs[0].table.columns[1].data_type = "Utf8".into();
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_emptied_save.is_none());
    assert_eq!(prices(&path)[1], CellValue::String("n/a".into()));
}

/// Save As asks for the rows it writes, and afresh each time.
#[test]
fn a_copy_of_the_shown_rows_asks_about_those_only() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("copy.parquet");
    let mut app = app_at(&dir.path().join("a.csv"));
    let shown = |app: &mut OctaApp, rows: Vec<usize>| {
        app.tabs[0].filtered_rows = rows;
        let mode = SaveMode::Copy {
            filtered: true,
            open: false,
        };
        app.do_save_tab(0, copy.clone(), mode);
        land(app);
    };
    shown(&mut app, vec![0]);
    assert!(app.pending_emptied_save.is_none());
    assert_eq!(prices(&copy), [CellValue::Int(5)]);
    shown(&mut app, vec![1]);
    assert!(app.pending_emptied_save.is_some());
    app.answer_emptied_question(true);
    land(&mut app);
    assert_eq!(prices(&copy), [CellValue::Null]);
}

#[test]
fn auto_save_leaves_the_question_to_the_next_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.parquet");
    let mut app = app_at(&path);
    assert!(!app.tab_is_auto_saveable(0));
    app.save_tab(0);
    app.answer_emptied_question(true);
    land(&mut app);
    app.tabs[0].table.set(0, 1, CellValue::Int(6));
    assert!(app.tab_is_auto_saveable(0), "agreed to, nothing to ask");
}

/// Closing the tab while the question is up writes nothing.
#[test]
fn an_answer_for_a_closed_tab_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.parquet");
    let mut app = app_at(&path);
    app.save_tab(0);
    app.pending_emptied_save.as_mut().unwrap().tab = crate::app::tabs::TabId(u64::MAX);
    app.answer_emptied_question(true);
    assert!(app.pending_emptied_save.is_none() && !path.exists());
}

/// What writes without asking puts a banner on the tab it wrote from.
#[test]
fn a_written_sql_result_says_it_in_a_banner() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_at(&dir.path().join("a.csv"));
    let result = app.tabs[0].table.clone();
    app.write_sql_result(dir.path().join("r.parquet"), result.clone(), None);
    let banner = app.tabs[0].parse_error_banner.clone().unwrap_or_default();
    assert!(banner.contains("price"), "{banner:?}");
    // Once is enough.
    app.write_sql_result(dir.path().join("r.parquet"), result.clone(), None);
    assert_eq!(app.tabs[0].parse_error_banner.as_ref(), Some(&banner));
    app.tabs[0].parse_error_banner = None;
    app.write_sql_result(dir.path().join("r.csv"), result, None);
    assert_eq!(app.tabs[0].parse_error_banner, None);
}
