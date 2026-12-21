//! The chart view's buttons, clicked the way a user clicks them.

use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};

/// Two years of monthly sales, as a line chart tab.
fn app() -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let mut table = DataTable::empty();
    table.columns = vec![
        ColumnInfo {
            name: "month".into(),
            data_type: "Date32".into(),
        },
        ColumnInfo {
            name: "sales".into(),
            data_type: "Float64".into(),
        },
    ];
    table.rows = (0..24)
        .map(|i| {
            let summer = if i % 12 == 5 || i % 12 == 6 {
                10.0
            } else {
                0.0
            };
            vec![
                CellValue::Date(format!("{}-{:02}-01", 2024 + i / 12, i % 12 + 1)),
                CellValue::Float(100.0 + i as f64 + summer),
            ]
        })
        .collect();
    let tab = &mut app.tabs[0];
    tab.filtered_rows = (0..table.row_count()).collect();
    tab.table = table;
    tab.is_chart_tab = true;
    tab.view_mode = ViewMode::Chart;
    tab.chart_config = octa::data::chart::ChartConfig {
        kind: octa::data::chart::ChartKind::Line,
        x_col: Some(0),
        y_cols: vec![1],
        ..Default::default()
    };
    app
}

/// One frame of the active tab's view; every text painted, with its rect.
fn frame(
    app: &mut OctaApp,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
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
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let ctx = ui.ctx().clone();
        app.render_non_table_view(&ctx, ui);
    });
    output.textures_delta.clear();
    let mut out = Vec::new();
    output.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

#[test]
fn seasonality_opens_the_numbers_and_a_chart_of_them() {
    let mut app = app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let texts = frame(&mut app, &ctx, vec![]);
    let label = octa::i18n::t("chart.seasonality_to_table");
    let (_, rect) = texts
        .iter()
        .find(|(t, _)| *t == label)
        .unwrap_or_else(|| panic!("no {label} button: {texts:?}"));
    let at = rect.center();
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        frame(&mut app, &ctx, events);
    }

    assert_eq!(app.tabs.len(), 3, "the chart, the numbers, their chart");
    let numbers = &app.tabs[1];
    assert!(!numbers.is_chart_tab, "a table that can be read and saved");
    assert_eq!(numbers.table.row_count(), 24);
    let names: Vec<&str> = numbers
        .table
        .columns
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["x", "value", "trend", "seasonal", "rest"]);
    let chart = &app.tabs[2];
    assert!(chart.is_chart_tab, "a real chart tab, which keeps its view");
    assert_eq!(chart.available_view_modes(), [ViewMode::Chart]);
    assert_eq!(chart.chart_config.y_cols, [1, 2, 3, 4]);
    assert_eq!(app.active_tab, 2);
}

/// A JSON document in the tree view, every level open.
fn tree_app(doc: serde_json::Value) -> OctaApp {
    let mut app = app();
    let tab = &mut app.tabs[0];
    tab.is_chart_tab = false;
    let open = octa::data::json_util::collect_json_paths(&doc, None);
    tab.show_documents(doc);
    tab.json_tree_expanded = open;
    app
}

fn at(texts: &[(String, egui::Rect)], text: &str) -> egui::Pos2 {
    texts
        .iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("no {text}: {texts:?}"))
        .1
        .center()
}

fn click(app: &mut OctaApp, ctx: &egui::Context, at: egui::Pos2, times: usize) {
    for _ in 0..times {
        for pressed in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            frame(app, ctx, events);
        }
    }
}

/// Type `text` over what the open field holds and press Enter.
fn retype(app: &mut OctaApp, ctx: &egui::Context, text: &str) {
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    // One frame for the field to take the focus it asks for.
    frame(app, ctx, vec![]);
    frame(
        app,
        ctx,
        vec![
            key(egui::Key::A, egui::Modifiers::COMMAND),
            egui::Event::Text(text.to_string()),
        ],
    );
    frame(app, ctx, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
}

/// The tree names a value by its path, and a key may hold the very characters
/// a path is made of. The edit has to land on the value that was clicked.
#[test]
fn an_edit_in_the_tree_lands_on_the_value_that_was_clicked() {
    for (shown, typed, want) in [
        (
            "2,",
            "20",
            serde_json::json!({"a": {"b": 1}, "a.b": 20, "c": {"x[0].y": 3}}),
        ),
        (
            "3",
            "30",
            serde_json::json!({"a": {"b": 1}, "a.b": 2, "c": {"x[0].y": 30}}),
        ),
    ] {
        let mut app = tree_app(serde_json::json!({"a": {"b": 1}, "a.b": 2, "c": {"x[0].y": 3}}));
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        let texts = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, at(&texts, shown), 2);
        retype(&mut app, &ctx, typed);
        assert_eq!(app.tabs[0].json_value, Some(want));
    }
}

/// The same for a key: renaming one that holds a dot renames that key.
#[test]
fn a_key_holding_a_dot_is_renamed_in_the_tree() {
    let mut app = tree_app(serde_json::json!({"a": {"b": 1}, "a.b": 2}));
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let texts = frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, at(&texts, "\"a.b\":"), 2);
    retype(&mut app, &ctx, "total");
    assert_eq!(
        app.tabs[0].json_value,
        Some(serde_json::json!({"a": {"b": 1}, "total": 2}))
    );
}

/// Read-only mode reaches the tree: no value, no key and no new key.
#[test]
fn read_only_mode_keeps_the_tree_as_it_is() {
    let doc = serde_json::json!({"name": "Ada"});
    let mut app = tree_app(doc.clone());
    app.readonly_mode = true;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    for (target, times) in [("\"Ada\"", 2), ("\"name\":", 2), ("+", 1)] {
        let texts = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, at(&texts, target), times);
        retype(&mut app, &ctx, "changed");
        assert_eq!(app.tabs[0].json_value, Some(doc.clone()), "{target}");
    }
    assert!(!app.tabs[0].raw_content_modified);
}

/// Switching read-only mode on while a field is open closes the field, so
/// Enter cannot still write what was typed.
#[test]
fn read_only_mode_closes_an_open_field_in_the_tree() {
    let doc = serde_json::json!({"name": "Ada"});
    let mut app = tree_app(doc.clone());
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let texts = frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, at(&texts, "\"Ada\""), 2);
    frame(&mut app, &ctx, vec![]);
    assert!(app.tabs[0].json_edit_path.is_some(), "the field is open");
    app.readonly_mode = true;
    retype(&mut app, &ctx, "changed");
    assert_eq!(app.tabs[0].json_value, Some(doc));
    assert!(app.tabs[0].json_edit_path.is_none());
}

/// A double-click to read or copy a value, then Enter: nothing was typed, so
/// nothing is written. The text `"5"` came back as the number 5.
#[test]
fn enter_without_a_change_leaves_the_tree_as_it_is() {
    let doc = serde_json::json!({"code": "5"});
    for target in ["\"5\"", "\"code\":"] {
        let mut app = tree_app(doc.clone());
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        let texts = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, at(&texts, target), 2);
        frame(&mut app, &ctx, vec![]);
        let tab = &app.tabs[0];
        assert!(tab.json_edit_path.is_some() || tab.tree_key_edit_path.is_some());
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![enter]);
        let tab = &app.tabs[0];
        assert!(tab.json_edit_path.is_none() && tab.tree_key_edit_path.is_none());
        assert_eq!(tab.json_value, Some(doc.clone()), "{target}");
        assert!(!tab.raw_content_modified, "{target}");
    }
}

/// Correcting a postcode keeps it a text, leading zero and all. It used to be
/// saved as the number 1235.
#[test]
fn a_text_made_of_digits_stays_a_text_in_the_tree_and_the_graph() {
    for view in [ViewMode::JsonTree, ViewMode::Graph] {
        let mut app = tree_app(serde_json::json!({"zip": "01234"}));
        app.tabs[0].view_mode = view;
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        let texts = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, at(&texts, "\"01234\""), 2);
        retype(&mut app, &ctx, "01235");
        let tab = &app.tabs[0];
        assert_eq!(
            tab.json_value,
            Some(serde_json::json!({"zip": "01235"})),
            "{view:?}"
        );
        let text = tab.raw_content.as_deref().expect("the text follows");
        assert!(text.contains("\"zip\": \"01235\""), "{text}");
    }
}

/// The app draws the graph, with the limit from Settings.
#[test]
fn the_graph_view_shows_as_many_entries_as_the_settings_say() {
    let mut app = tree_app(serde_json::json!([1, 2, 3, 4, 5]));
    app.settings.json_graph_items = 2;
    app.tabs[0].view_mode = ViewMode::Graph;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let texts = frame(&mut app, &ctx, vec![]);
    at(&texts, "+3");
}
