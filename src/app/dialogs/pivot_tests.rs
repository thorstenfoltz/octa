//! The dialog drawn headless: every column picker explains itself on hover.

use super::*;
use octa::data::{CellValue, ColumnInfo};

/// Paint frames with the pointer resting at `at` (if any), advancing time so
/// a tooltip can appear; returns every painted text.
fn hover_texts(
    ctx: &egui::Context,
    at: Option<egui::Pos2>,
    mut draw: impl FnMut(&egui::Context),
) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    // egui's clock must only move forward, across calls too.
    let start = ctx.input(|i| i.time) + 1.0;
    for step in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            time: Some(start + step as f64),
            // Moved once, then resting: a move every frame restarts egui's
            // tooltip delay.
            events: at
                .filter(|_| step == 0)
                .map(|p| vec![egui::Event::PointerMoved(p)])
                .unwrap_or_default(),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| draw(ui.ctx()));
        output.textures_delta.clear();
        out.clear();
        output.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    }
    out
}

fn app() -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let table = &mut app.tabs[0].table;
    table.columns = ["region", "month", "sales"]
        .map(|n| ColumnInfo {
            name: n.into(),
            data_type: "Utf8".into(),
        })
        .to_vec();
    table.rows = vec![vec![
        CellValue::String("north".into()),
        CellValue::String("jan".into()),
        CellValue::String("5".into()),
    ]];
    app.pivot_dialog = Some(crate::app::state::PivotState::default());
    app
}

#[test]
fn the_spread_column_picker_has_a_tooltip() {
    let mut app = app();
    let ctx = egui::Context::default();
    let texts = hover_texts(&ctx, None, |ctx| render_pivot_dialog(&mut app, ctx));
    let pick = octa::i18n::t("dialog.pv_pick");
    // The first "(pick)" is the Spread column combo.
    let (_, rect) = texts
        .iter()
        .find(|(t, _)| *t == pick)
        .unwrap_or_else(|| panic!("no picker: {texts:?}"))
        .clone();
    let texts = hover_texts(&ctx, Some(rect.center()), |ctx| {
        render_pivot_dialog(&mut app, ctx)
    });
    let hint = octa::i18n::t("dialog.pv_on_hint");
    assert!(texts.iter().any(|(t, _)| *t == hint), "{texts:?}");
}

#[test]
fn the_unpivot_side_draws_too() {
    let mut app = app();
    app.pivot_dialog.as_mut().unwrap().kind = crate::app::state::PivotKind::Unpivot;
    let ctx = egui::Context::default();
    let texts = hover_texts(&ctx, None, |ctx| render_pivot_dialog(&mut app, ctx));
    let label = octa::i18n::t("dialog.pv_name_col");
    assert!(texts.iter().any(|(t, _)| *t == label), "{texts:?}");
}

/// The Excel button is drawn in both modes and, when it cannot run, says why
/// on hover: Unpivot has no Excel pivot, and a partial tab would summarise only
/// the loaded rows.
#[test]
fn the_excel_pivot_button_says_why_it_is_greyed() {
    let ctx = egui::Context::default();
    let label = octa::i18n::t("dialog.pv_excel");
    let hover_reason = |app: &mut OctaApp, why: &str| {
        let texts = hover_texts(&ctx, None, |ctx| render_pivot_dialog(app, ctx));
        let (_, rect) = texts
            .iter()
            .find(|(t, _)| *t == label)
            .unwrap_or_else(|| panic!("no Excel button: {texts:?}"))
            .clone();
        let texts = hover_texts(&ctx, Some(rect.center()), |ctx| {
            render_pivot_dialog(app, ctx)
        });
        assert!(
            texts.iter().any(|(t, _)| t.contains(why)),
            "{why}: {texts:?}"
        );
    };

    let mut unpivot = app();
    unpivot.pivot_dialog.as_mut().unwrap().kind = crate::app::state::PivotKind::Unpivot;
    hover_reason(&mut unpivot, &octa::i18n::t("dialog.pv_excel_pivot_only"));

    let mut partial = app();
    {
        let st = partial.pivot_dialog.as_mut().unwrap();
        st.on_col = Some(1);
        st.value_col = Some(2);
    }
    partial.tabs[0].table.total_rows = Some(500);
    hover_reason(&mut partial, &octa::i18n::t("dialog.pv_excel_partial"));
}

/// A pivot Excel would refuse (here a grouping column that is also the value
/// column) greys the button before any file is picked, and the reason is
/// painted beside it, not only in a tooltip.
#[test]
fn an_excel_refusal_is_shown_before_the_file_picker() {
    let mut app = app();
    {
        let st = app.pivot_dialog.as_mut().unwrap();
        st.on_col = Some(1);
        st.value_col = Some(2);
        st.group_cols = vec![2];
    }
    let ctx = egui::Context::default();
    let texts = hover_texts(&ctx, None, |ctx| render_pivot_dialog(&mut app, ctx));
    let why = octa::i18n::t("dialog.pv_excel_group_reused");
    assert!(texts.iter().any(|(t, _)| *t == why), "{texts:?}");
    let label = octa::i18n::t("dialog.pv_excel");
    let (_, rect) = texts
        .iter()
        .find(|(t, _)| *t == label)
        .unwrap_or_else(|| panic!("no Excel button: {texts:?}"))
        .clone();
    let hovered = hover_texts(&ctx, Some(rect.center()), |ctx| {
        render_pivot_dialog(&mut app, ctx)
    });
    assert!(
        hovered.iter().any(|(t, _)| t.contains(&why) && *t != why),
        "no disabled tip: {hovered:?}"
    );
}

/// A save that failed says so under a heading, in body-size text, until the
/// inputs change.
#[test]
fn a_failed_excel_save_is_shown_at_full_size_until_the_inputs_change() {
    let mut app = app();
    {
        let st = app.pivot_dialog.as_mut().unwrap();
        st.on_col = Some(1);
        st.value_col = Some(2);
        st.preview_key = preview_key(st);
        st.excel_error = Some("the file is open in another program".into());
    }
    let ctx = egui::Context::default();
    let texts = hover_texts(&ctx, None, |ctx| render_pivot_dialog(&mut app, ctx));
    let heading = octa::i18n::t("dialog.pv_excel_failed");
    assert!(texts.iter().any(|(t, _)| *t == heading), "{texts:?}");
    let (_, rect) = texts
        .iter()
        .find(|(t, _)| t == "the file is open in another program")
        .unwrap_or_else(|| panic!("no error: {texts:?}"));
    let body = ctx.global_style().text_styles[&egui::TextStyle::Body].size;
    assert!(rect.height() >= body, "error drawn {} high", rect.height());

    app.pivot_dialog.as_mut().unwrap().group_cols = vec![0];
    let texts = hover_texts(&ctx, None, |ctx| render_pivot_dialog(&mut app, ctx));
    assert!(!texts.iter().any(|(t, _)| *t == heading), "{texts:?}");
}
