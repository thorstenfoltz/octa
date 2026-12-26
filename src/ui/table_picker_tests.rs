use super::*;

fn picker(names: &[(&str, Option<&str>)]) -> TablePickerState {
    TablePickerState {
        path: PathBuf::from("shop.duckdb"),
        format_name: "DuckDB".into(),
        tables: names
            .iter()
            .map(|(name, schema)| TableInfo {
                name: name.to_string(),
                schema: schema.map(str::to_string),
                columns: Vec::new(),
                row_count: None,
            })
            .collect(),
        first_view: names.len(),
        selected: 0,
        ticked: Default::default(),
        visible_rows: 10,
    }
}

#[test]
fn with_nothing_ticked_open_takes_the_highlighted_table() {
    let mut st = picker(&[("orders", None), ("customers", None)]);
    st.selected = 1;
    assert_eq!(chosen_tables(&st), vec!["customers"]);
}

#[test]
fn ticked_tables_open_in_list_order_with_their_schema() {
    let mut st = picker(&[
        ("orders", None),
        ("customers", Some("main")),
        ("q4_sales", Some("analytics")),
    ]);
    st.selected = 1;
    st.ticked.extend([2, 0]);
    // The highlight does not join the ticked ones.
    assert_eq!(chosen_tables(&st), vec!["orders", "analytics.q4_sales"]);
}

#[test]
fn double_clicking_a_name_opens_that_table_alone() {
    let ctx = egui::Context::default();
    let mut st = picker(&[("orders", None), ("customers", None)]);
    st.ticked.insert(0);
    let run = |st: &mut TablePickerState, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            )),
            events,
            ..Default::default()
        };
        let mut action = TablePickerAction::None;
        let mut full = ctx.run_ui(input, |ui| {
            action = render_table_picker(ui.ctx(), st);
        });
        full.textures_delta.clear();
        let at = full.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == "customers" => {
                Some(t.pos + t.galley.size() / 2.0)
            }
            _ => None,
        });
        (action, at)
    };
    run(&mut st, vec![]);
    let at = run(&mut st, vec![]).1.expect("the name is drawn");
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let mut opened = Vec::new();
    for (i, events) in [
        vec![egui::Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ]
    .into_iter()
    .enumerate()
    {
        if let TablePickerAction::Open(_, names) = run(&mut st, events).0 {
            opened.push((i, names));
        }
    }
    // The first click only highlights it; the second opens it, the ticked
    // table left out.
    assert_eq!(st.selected, 1);
    assert_eq!(opened, vec![(4, vec!["customers".to_string()])]);
}

/// The view is marked, in a list too narrow for its name as well.
#[test]
fn a_view_is_marked_and_a_table_is_not() {
    let long = "vw_customer_orders_monthly_summary_by_region_and_product_line";
    let mut st = picker(&[("orders", None), (long, None)]);
    st.first_view = 1;
    let ctx = egui::Context::default();
    let mut texts = Vec::new();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            render_table_picker(ui.ctx(), &mut st);
        });
        full.textures_delta.clear();
        texts = full
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_string(),
                    t.visual_bounding_rect(),
                    c.clip_rect,
                )),
                _ => None,
            })
            .collect();
    }
    let word = crate::i18n::t("db.view_mark");
    let marks: Vec<_> = texts.iter().filter(|(t, ..)| *t == word).collect();
    assert_eq!(marks.len(), 1, "one mark, for the one view: {texts:?}");
    let (_, mark, clip) = marks[0];
    let (_, name, _) = texts.iter().find(|(t, ..)| t == long).unwrap();
    assert!(clip.contains_rect(*mark), "{mark} is on screen in {clip}");
    assert!(name.right() < mark.left(), "{name} ends before {mark}");
    assert!((name.center().y - mark.center().y).abs() < 3.0, "one row");
}
