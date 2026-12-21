use super::*;
use crate::app::state::CloudOrigin;
use octa::data::{CellValue, date_infer};
use octa::formats::FormatReader;
use std::path::PathBuf;

const CLOCK: &str = "2020-07-01 07:35:48";

/// `pickup` in UTC and a fare, over two rows.
fn trips() -> DataTable {
    let col = |name: &str, data_type: String| ColumnInfo {
        name: name.into(),
        data_type,
    };
    DataTable {
        columns: vec![
            col("pickup", date_infer::datetime_type(Some("UTC"))),
            col("fare", "Float64".into()),
        ],
        rows: vec![
            vec![CellValue::DateTime(CLOCK.into()), CellValue::Float(5.5)],
            vec![CellValue::Null, CellValue::Float(1.25)],
        ],
        ..DataTable::empty()
    }
}

/// `trips` in tab 0, opened from `path`, with one edit to save.
fn app_at(path: &Path) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let mut table = trips();
    table.source_path = Some(path.to_string_lossy().into_owned());
    table.set(1, 1, CellValue::Float(2.5));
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

fn answer(app: &mut OctaApp, way: ZoneSave) {
    assert!(app.pending_zone_save.is_some(), "{:?}", app.status_message);
    app.answer_zone_question(Some(way));
    land(app);
}

fn file(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    dir.path().join(name)
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn names(table: &DataTable) -> Vec<&str> {
    table.columns.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn a_save_that_would_lose_a_zone_asks_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.csv", "a.xlsx", "a.json"] {
        let path = file(&dir, name);
        let mut app = app_at(&path);
        app.save_tab(0);
        land(&mut app);
        let prompt = app.pending_zone_save.as_ref().expect(name);
        assert_eq!(prompt.cols, [0], "{name}");
        assert_eq!(prompt.way, None, "the user decides, nothing is picked");
        assert_eq!(prompt.names, ["pickup_zone"]);
        assert!(!path.exists(), "{name}");
        // Cancel leaves the tab with its edit and writes nothing either.
        app.answer_zone_question(None);
        assert!(app.pending_zone_save.is_none());
        assert!(!path.exists() && app.tabs[0].table.is_modified(), "{name}");
    }
}

#[test]
fn a_format_that_keeps_zones_never_asks() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.parquet");
    let mut app = app_at(&path);
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_zone_save.is_none());
    let back = octa::formats::parquet_reader::ParquetReader
        .read_file(&path)
        .unwrap();
    assert_eq!(zoned_columns(&back.columns), [0]);
}

#[test]
fn losing_the_zone_changes_the_tab_in_one_step_to_undo() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.save_tab(0);
    answer(&mut app, ZoneSave::Lose);
    assert_eq!(
        text(&path),
        format!("pickup,fare\n{CLOCK},5.5\n,2.5\n"),
        "{:?}",
        app.status_message
    );
    let table = &mut app.tabs[0].table;
    assert!(!table.is_modified());
    assert!(zoned_columns(&table.columns).is_empty());
    table.undo();
    assert_eq!(zoned_columns(&table.columns), [0]);
}

#[test]
fn as_text_the_file_names_the_zone_and_the_next_save_does_not_ask() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.save_tab(0);
    answer(&mut app, ZoneSave::Text);
    assert_eq!(text(&path), format!("pickup,fare\n{CLOCK} UTC,5.5\n,2.5\n"));
    // The tab keeps its date and time.
    assert_eq!(zoned_columns(&app.tabs[0].table.columns), [0]);
    assert!(!app.tabs[0].table.is_modified());

    app.tabs[0].table.set(1, 1, CellValue::Float(9.5));
    assert!(!app.save_would_ask_about_zones(0, &path));
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_zone_save.is_none());
    assert_eq!(text(&path), format!("pickup,fare\n{CLOCK} UTC,5.5\n,9.5\n"));
    // Another file is another question.
    assert!(app.save_would_ask_about_zones(0, &file(&dir, "b.csv")));
}

#[test]
fn the_zone_column_gets_the_name_the_user_typed() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.save_tab(0);
    app.pending_zone_save.as_mut().unwrap().names = vec![" where ".into()];
    answer(&mut app, ZoneSave::Column);
    assert_eq!(
        text(&path),
        format!("pickup,fare,where\n{CLOCK},5.5,UTC\n,2.5,\n")
    );
    let table = &mut app.tabs[0].table;
    assert_eq!(names(table), ["pickup", "fare", "where"]);
    table.undo();
    assert_eq!(names(table), ["pickup", "fare"]);
}

#[test]
fn a_copy_leaves_the_tab_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    for (way, want) in [
        (ZoneSave::Lose, format!("pickup,fare\n{CLOCK},5.5\n")),
        (ZoneSave::Text, format!("pickup,fare\n{CLOCK} UTC,5.5\n")),
        (
            ZoneSave::Column,
            format!("pickup,fare,pickup_zone\n{CLOCK},5.5,UTC\n"),
        ),
    ] {
        let mut app = app_at(&file(&dir, "a.parquet"));
        app.tabs[0].filtered_rows = vec![0];
        let copy = file(&dir, &format!("{way:?}.csv"));
        app.finish_save_as(0, copy.clone(), true, false, None);
        answer(&mut app, way);
        assert_eq!(text(&copy), want, "{way:?}");
        assert_eq!(names(&app.tabs[0].table), ["pickup", "fare"]);
        assert_eq!(zoned_columns(&app.tabs[0].table.columns), [0]);
        assert!(app.tabs[0].table.is_modified(), "a copy is no Save");
    }
}

#[test]
fn a_standing_answer_is_taken_without_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.settings.write_options.zones = octa::data::zone_save::ZoneOptions {
        save: ZoneSave::Column,
        column_ending: " (zone)".into(),
    };
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_zone_save.is_none());
    assert!(text(&path).starts_with("pickup,fare,pickup (zone)\n"));
}

#[test]
fn do_not_ask_again_makes_the_answer_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.save_tab(0);
    app.pending_zone_save.as_mut().unwrap().remember = true;
    answer(&mut app, ZoneSave::Text);
    assert_eq!(app.settings.write_options.zones.save, ZoneSave::Text);
}

#[test]
fn auto_save_waits_for_the_answer() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    assert!(!app.tab_is_auto_saveable(0));
    app.settings.write_options.zones.save = ZoneSave::Text;
    assert!(app.tab_is_auto_saveable(0));
    assert!(app_at(&file(&dir, "a.parquet")).tab_is_auto_saveable(0));
}

/// A rounded save and a zone answer meet in one written copy.
#[test]
fn rounding_and_the_zone_text_are_both_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.settings.write_options.zones.save = ZoneSave::Text;
    app.tabs[0].column_number_formats.insert(
        1,
        octa::data::num_format::NumberFormat {
            decimals: Some(0),
            rounding: octa::data::num_format::RoundingMode::Down,
        },
    );
    app.save_tab(0);
    let prompt = app.pending_round_save.take().expect("asks about rounding");
    app.do_save_tab_inner(0, prompt.path, prompt.mode, Some(true), None, None);
    land(&mut app);
    assert!(text(&path).starts_with(&format!("pickup,fare\n{CLOCK} UTC,5")));
    assert_eq!(app.tabs[0].table.get(0, 1), Some(&CellValue::Float(5.5)));
}

/// The cloud copy stays what it is once the tab moved to a local file, also
/// when the write waited for an answer: the next Save went over the object.
#[test]
fn a_tab_saved_to_a_local_file_leaves_its_cloud_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_at(&file(&dir, "download.csv"));
    let origin = CloudOrigin {
        conn_id: "c".into(),
        key: "trips.csv".into(),
    };
    app.tabs[0].cloud_origin = Some(origin.clone());
    app.finish_save_as(0, file(&dir, "mine.csv"), false, true, None);
    assert!(app.tabs[0].cloud_origin.is_some(), "nothing written yet");
    answer(&mut app, ZoneSave::Text);
    assert!(file(&dir, "mine.csv").exists());
    assert!(app.tabs[0].cloud_origin.is_none());

    // Saved over its own file it stays the cloud object's.
    app.tabs[0].cloud_origin = Some(origin);
    let own = file(&dir, "mine.csv");
    app.do_save_tab(0, own, SaveMode::Rebase);
    land(&mut app);
    assert!(app.tabs[0].cloud_origin.is_some());
}

#[test]
fn a_sql_result_asks_the_same_question() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_at(&file(&dir, "a.parquet"));
    let path = file(&dir, "result.csv");
    app.write_sql_result(path.clone(), trips(), None);
    assert!(!path.exists());
    answer(&mut app, ZoneSave::Text);
    assert!(text(&path).starts_with(&format!("pickup,fare\n{CLOCK} UTC,5.5\n")));

    let kept = file(&dir, "result.parquet");
    app.write_sql_result(kept.clone(), trips(), None);
    assert!(app.pending_zone_save.is_none() && kept.exists());
}

/// A tab closed while the question was up has nothing left to save.
#[test]
fn an_answer_for_a_closed_tab_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "a.csv");
    let mut app = app_at(&path);
    app.save_tab(0);
    app.tabs[0] = crate::app::state::TabState::new(octa::data::SearchMode::Plain);
    app.answer_zone_question(Some(ZoneSave::Text));
    assert!(!path.exists());
}

/// The report this came from: a workbook whose dates carry "UTC" and whose
/// fares are text. Both re-typed and saved, the fares are numbers Excel can
/// sum, and the dates are what the user picked, for good.
#[test]
fn a_retyped_workbook_column_stays_retyped_after_reopening() {
    use octa::data::retype::TargetType;
    use octa::formats::excel_reader::ExcelReader;

    let dir = tempfile::tempdir().unwrap();
    for way in ZoneSave::WAYS {
        let path = file(&dir, &format!("{way:?}.xlsx"));
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet().set_name("Trips").unwrap();
        for (c, cells) in [
            ["pickup", "2020-07-01 07:35:48 UTC"],
            ["fare", "5.6"],
            ["zone", "Queens"],
        ]
        .iter()
        .enumerate()
        {
            for (r, cell) in cells.iter().enumerate() {
                ws.write_string(r as u32, c as u16, *cell).unwrap();
            }
        }
        wb.add_worksheet().set_name("Other").unwrap();
        wb.save(&path).unwrap();

        let mut app = app_at(&path);
        let mut table = ExcelReader.read_table(&path, "Trips").unwrap();
        table.source_path = Some(path.to_string_lossy().into_owned());
        table.snapshot_sheet_origin();
        app.tabs[0].table = table;
        app.tabs[0].file_stamp = super::super::file_stamp(&path);
        app.retype_or_prompt(vec![0], TargetType::DateTime);
        app.retype_or_prompt(vec![1], TargetType::Float);
        let typed = &app.tabs[0].table;
        assert_eq!(zoned_columns(&typed.columns), [0], "{:?}", typed.columns);
        assert_eq!(typed.columns[1].data_type, "Float64");

        app.save_tab(0);
        answer(&mut app, way);
        assert!(app.pending_workbook_prompt.is_none(), "{way:?}");
        assert!(
            !app.tabs[0].table.is_modified(),
            "{way:?} {:?}",
            app.status_message
        );

        let sheets = ExcelReader.table_names(&path).unwrap().unwrap();
        assert_eq!(sheets, ["Trips", "Other"]);
        let back = ExcelReader.read_table(&path, "Trips").unwrap();
        assert_eq!(back.rows[0][1], CellValue::Float(5.6), "{way:?}");
        assert_eq!(back.columns[1].data_type, "Float64", "{way:?}");
        assert_eq!(back.rows[0][2], CellValue::String("Queens".into()));
        let pickup = back.rows[0][0].to_string();
        match way {
            ZoneSave::Text => assert_eq!(pickup, format!("{CLOCK} UTC")),
            _ => assert_eq!(back.rows[0][0], CellValue::DateTime(CLOCK.into())),
        }
        let want: &[&str] = match way {
            ZoneSave::Column => &["pickup", "fare", "zone", "pickup_zone"],
            _ => &["pickup", "fare", "zone"],
        };
        assert_eq!(names(&back), want);
        if way == ZoneSave::Column {
            assert_eq!(back.rows[0][3], CellValue::String("UTC".into()));
        }

        // Nothing left to write, nothing left to ask.
        app.tabs[0].table.set(0, 1, CellValue::Float(7.0));
        app.save_tab(0);
        land(&mut app);
        assert!(app.pending_zone_save.is_none(), "{way:?}");
        assert!(!app.tabs[0].table.is_modified(), "{way:?}");
    }
}

const OFFSETS: &str = "same,mixed\n\
    2020-07-01T09:35:48+02:00,2020-07-01T09:35:48+02:00\n\
    2020-07-02T10:00:00+02:00,2020-07-01T02:35:48-05:00\n";

/// Tab 0 on a CSV whose times carry their offsets, opened as the app opens it.
fn app_on_offsets(dir: &tempfile::TempDir) -> (OctaApp, PathBuf) {
    let path = file(dir, "offsets.csv");
    std::fs::write(&path, OFFSETS).unwrap();
    let mut app = app_at(&path);
    app.tabs[0].table = octa::formats::csv_reader::CsvReader
        .read_file(&path)
        .unwrap();
    (app, path)
}

/// The file's own text is what a CSV holds of a zone, so saving it back asks
/// nothing and changes nothing.
#[test]
fn a_csv_with_offsets_saves_back_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = app_on_offsets(&dir);
    app.tabs[0].table.set(
        1,
        0,
        CellValue::DateTime("2020-07-03T10:00:00+02:00".into()),
    );
    assert!(app.tab_is_auto_saveable(0));
    app.save_tab(0);
    land(&mut app);
    assert!(app.pending_zone_save.is_none());
    assert_eq!(text(&path), OFFSETS.replace("07-02", "07-03"));
}

/// Saved as Parquet the tab stands for the new file: one zone is the column's
/// zone, two keep the column text, and one Ctrl+Z takes it back.
#[test]
fn offsets_saved_as_parquet_become_the_zone_of_the_column() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_on_offsets(&dir);
    let path = file(&dir, "o.parquet");
    app.do_save_tab(0, path.clone(), SaveMode::Rebase);
    land(&mut app);
    assert!(app.pending_zone_save.is_none());
    let back = octa::formats::parquet_reader::ParquetReader
        .read_file(&path)
        .unwrap();
    assert_eq!(
        octa::data::timestamp_timezone(&back.columns[0].data_type),
        Some("+02:00")
    );
    let mixed = CellValue::String("2020-07-01T02:35:48-05:00".into());
    assert_eq!(back.get(1, 1), Some(&mixed));

    let table = &mut app.tabs[0].table;
    let clock = |s: &str| Some(CellValue::DateTime(s.into()));
    assert_eq!(table.get(0, 0).cloned(), clock("2020-07-01 09:35:48"));
    assert_eq!(table.get(1, 1), Some(&mixed));
    assert_eq!(table.columns[1].data_type, "Utf8");
    table.undo();
    assert_eq!(table.get(0, 0).cloned(), clock("2020-07-01T09:35:48+02:00"));
    assert_eq!(table.get(1, 1).cloned(), clock("2020-07-01T02:35:48-05:00"));
}

/// Excel has no zone, so the column with one is asked about; a copy leaves
/// the tab with the text of its file.
#[test]
fn offsets_saved_as_a_workbook_are_asked_about() {
    use octa::formats::excel_reader::ExcelReader;

    let dir = tempfile::tempdir().unwrap();
    for (way, first) in [
        (
            ZoneSave::Lose,
            CellValue::DateTime("2020-07-01 09:35:48".into()),
        ),
        (
            ZoneSave::Text,
            CellValue::String("2020-07-01 09:35:48+02:00".into()),
        ),
    ] {
        let (mut app, _) = app_on_offsets(&dir);
        let path = file(&dir, &format!("{way:?}.xlsx"));
        app.finish_save_as(0, path.clone(), false, false, None);
        assert_eq!(app.pending_zone_save.as_ref().expect("asks").cols, [0]);
        answer(&mut app, way);
        let back = ExcelReader.read_file(&path).unwrap();
        assert_eq!(back.get(0, 0), Some(&first), "{way:?}");
        assert_eq!(
            back.get(1, 1),
            Some(&CellValue::String("2020-07-01T02:35:48-05:00".into()))
        );
        assert_eq!(
            app.tabs[0].table.get(0, 0),
            Some(&CellValue::DateTime("2020-07-01T09:35:48+02:00".into()))
        );
    }
}
