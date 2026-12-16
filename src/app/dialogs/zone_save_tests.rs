//! The question and the dialogs that carry it, through real clicks.

use super::*;
use crate::app::state::PartitionState;
use octa::data::{CellValue, ColumnInfo, date_infer};
use std::path::Path;

/// `pickup` in UTC and a city, opened from `path`, with one edit to save.
fn app_at(path: &Path) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let col = |name: &str, data_type: String| ColumnInfo {
        name: name.into(),
        data_type,
    };
    let mut table = DataTable {
        columns: vec![
            col("pickup", date_infer::datetime_type(Some("UTC"))),
            col("city", "Utf8".into()),
        ],
        rows: vec![vec![
            CellValue::DateTime("2020-07-01 07:35:48".into()),
            CellValue::String("Ghent".into()),
        ]],
        source_path: Some(path.to_string_lossy().into_owned()),
        ..DataTable::empty()
    };
    table.set(0, 1, CellValue::String("Bruges".into()));
    app.tabs[0].table = table;
    app.tabs[0].filtered_rows = vec![0];
    app
}

/// One frame of every dialog that can be open here; the texts that were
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
        render_zone_save_dialog(app, &ctx);
        super::super::partition::render_partition_dialog(app, &ctx);
        super::super::password_save::render_password_save_dialog(app, &ctx);
        super::super::workbook::render_workbook_dialog(app, &ctx);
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
fn save_waits_for_a_pick_and_a_usable_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.csv");
    let ctx = egui::Context::default();
    let mut app = app_at(&path);
    app.save_tab(0);

    let texts = settled(&ctx, &mut app);
    assert!(sees(&texts, "a.csv") && sees(&texts, "- pickup (UTC)"));
    for way in ZoneSave::WAYS {
        assert!(sees(&texts, &t(way.i18n_key())), "{way:?}");
    }
    // Nothing is picked, so Save does nothing yet.
    click(&ctx, &mut app, &t("password_save.save"));
    assert!(app.pending_zone_save.is_some() && !path.exists());

    click(&ctx, &mut app, &t("zonesave.column"));
    app.pending_zone_save.as_mut().unwrap().names[0] = "City".into();
    let texts = settled(&ctx, &mut app);
    assert!(sees(&texts, &t("zonesave.name_taken")), "{texts:?}");
    click(&ctx, &mut app, &t("password_save.save"));
    assert!(app.pending_zone_save.is_some() && !path.exists());

    app.pending_zone_save.as_mut().unwrap().names[0] = "tz".into();
    click(&ctx, &mut app, &t("password_save.save"));
    land(&mut app);
    assert!(app.pending_zone_save.is_none());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("pickup,city,tz\n"), "{text}");
}

#[test]
fn cancel_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.csv");
    let ctx = egui::Context::default();
    let mut app = app_at(&path);
    app.save_tab(0);
    click(&ctx, &mut app, &t("common.cancel"));
    assert!(app.pending_zone_save.is_none() && !path.exists());
    assert!(app.tabs[0].table.is_modified());
}

/// The split writes its files itself, so it asks in its own window and waits.
#[test]
fn a_split_waits_for_the_pick_and_then_writes_it() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = app_at(&dir.path().join("a.csv"));
    let state = || PartitionState {
        col: Some(1),
        out_dir: Some(dir.path().join("out")),
        format: "csv".into(),
        ..PartitionState::new()
    };
    app.partition_dialog = Some(state());
    let texts = settled(&ctx, &mut app);
    assert!(sees(&texts, &t("zonesave.body")), "{texts:?}");
    click(&ctx, &mut app, &t("partition.apply"));
    assert!(!dir.path().join("out").exists());

    click(&ctx, &mut app, &t("zonesave.choose"));
    click(&ctx, &mut app, &t("zonesave.text"));
    click(&ctx, &mut app, &t("partition.apply"));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.partition_dialog.is_some() {
        assert!(std::time::Instant::now() < until, "the split never landed");
        app.drain_partition();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let file = std::fs::read_dir(dir.path().join("out"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("2020-07-01 07:35:48 UTC"), "{text}");

    // A format that keeps zones has nothing to ask.
    app.partition_dialog = Some(PartitionState {
        format: "parquet".into(),
        ..state()
    });
    assert!(!sees(&settled(&ctx, &mut app), &t("zonesave.body")));
}

#[test]
fn the_workbook_and_the_password_dialog_ask_too() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = app_at(&dir.path().join("a.csv"));
    app.active_tab = 0;
    app.open_workbook_dialog();
    let texts = settled(&ctx, &mut app);
    assert!(sees(&texts, &t("zonesave.body")), "{texts:?}");
    let state = app.workbook_dialog.as_mut().unwrap();
    state.selected.fill(false);
    assert!(!sees(&settled(&ctx, &mut app), &t("zonesave.body")));
    app.workbook_dialog = None;

    app.password_save = Some(super::super::password_save::PasswordSaveState {
        tab_idx: 0,
        plain_path: dir.path().join("secret.csv"),
        passphrase: "pw".into(),
        repeat: "pw".into(),
        remember: false,
        zones: Default::default(),
        error: None,
        focused: true,
    });
    click(&ctx, &mut app, &t("password_save.save"));
    assert!(!dir.path().join("secret.csv.zip").exists());
    click(&ctx, &mut app, &t("zonesave.choose"));
    click(&ctx, &mut app, &t("zonesave.lose"));
    click(&ctx, &mut app, &t("password_save.save"));
    assert!(dir.path().join("secret.csv.zip").exists());
}
