//! The question and what its buttons do, through real clicks.

use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};
use octa::formats::FormatReader;
use octa::formats::parquet_reader::ParquetReader;
use std::path::Path;

/// A whole-number column opened from `path`, with `n/a` typed into it.
fn app_at(path: &Path) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let mut table = DataTable {
        columns: vec![ColumnInfo {
            name: "price".into(),
            data_type: "Int64".into(),
        }],
        rows: vec![vec![CellValue::Int(5)], vec![CellValue::Int(7)]],
        source_path: Some(path.to_string_lossy().into_owned()),
        ..DataTable::empty()
    };
    table.set(1, 0, CellValue::String("n/a".into()));
    app.tabs[0].table = table;
    app.tabs[0].filtered_rows = vec![0, 1];
    app
}

/// One frame of the question; the texts that were
/// painted and can be seen.
fn frame(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                let rect = t.visual_bounding_rect();
                if clip.contains_rect(rect.shrink(1.0)) {
                    out.push((t.galley.text().to_string(), rect));
                }
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            _ => {}
        }
    }
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 1000.0),
        )),
        ..Default::default()
    };
    let mut shown = ctx.run_ui(input, |ui| {
        let ctx = ui.ctx().clone();
        render_emptied_save_dialog(app, &ctx);
    });
    shown.textures_delta.clear();
    let mut out = Vec::new();
    for s in &shown.shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

fn settled(ctx: &egui::Context, app: &mut OctaApp) -> Vec<(String, egui::Rect)> {
    for _ in 0..3 {
        frame(ctx, app, vec![]);
    }
    frame(ctx, app, vec![])
}

fn sees(texts: &[(String, egui::Rect)], want: &str) -> bool {
    texts.iter().any(|(s, _)| s == want)
}

fn click(ctx: &egui::Context, app: &mut OctaApp, label: &str) {
    let texts = settled(ctx, app);
    let pos = texts
        .iter()
        .find(|(s, _)| s == label)
        .unwrap_or_else(|| panic!("{label} not seen in {texts:?}"))
        .1
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, app, vec![egui::Event::PointerMoved(pos)]);
    frame(ctx, app, vec![button(true)]);
    frame(ctx, app, vec![button(false)]);
}

fn land(app: &mut OctaApp) {
    let ctx = egui::Context::default();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.tabs[0].saving.is_some() {
        assert!(std::time::Instant::now() < until, "the save never landed");
        app.drive_save_jobs(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn the_window_names_the_values_and_both_buttons_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.parquet");
    let ctx = egui::Context::default();
    let mut app = app_at(&path);
    app.save_tab(0);
    let texts = settled(&ctx, &mut app);
    for want in ["a.parquet", "price", "Int64", "1", "n/a"] {
        assert!(sees(&texts, want), "{want} not in {texts:?}");
    }
    assert!(
        texts.iter().any(|(s, _)| s.contains(&t("retype.menu"))),
        "the way to keep them is named"
    );
    click(&ctx, &mut app, &t("common.cancel"));
    assert!(app.pending_emptied_save.is_none() && !path.exists());
    assert!(app.tabs[0].table.is_modified());

    app.save_tab(0);
    click(&ctx, &mut app, &t("dialog.partial_save_anyway"));
    land(&mut app);
    assert!(app.pending_emptied_save.is_none());
    let back = ParquetReader.read_file(&path).unwrap();
    assert_eq!(back.rows[1][0], CellValue::Null);
}

#[test]
fn a_closed_tab_takes_its_question_along() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = app_at(&dir.path().join("a.parquet"));
    app.save_tab(0);
    app.tabs[0] = crate::app::state::TabState::new(Default::default());
    frame(&ctx, &mut app, vec![]);
    assert!(app.pending_emptied_save.is_none());
}
