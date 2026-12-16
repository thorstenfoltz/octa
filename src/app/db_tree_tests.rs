use super::*;

#[test]
fn a_table_match_is_found_through_catalog_and_schema() {
    let mut listings = HashMap::new();
    let conn = "c".to_string();
    listings.insert(
        (conn.clone(), String::new()),
        DbListState::Catalogs(vec!["main".into()]),
    );
    listings.insert(
        (conn.clone(), "main".into()),
        DbListState::Schemas(vec!["public".into(), "stage".into()]),
    );
    listings.insert(
        (conn.clone(), join_path(&["main", "public"])),
        DbListState::Tables(vec!["orders".into(), "fact_sales".into()]),
    );
    // "stage" was never opened: nothing is known below it.
    assert!(subtree_matches(&listings, &conn, "", "sales"));
    assert!(subtree_matches(&listings, &conn, "main", "sales"));
    assert!(!subtree_matches(
        &listings,
        &conn,
        &join_path(&["main", "stage"]),
        "sales"
    ));
    assert!(!subtree_matches(&listings, &conn, "", "invoices"));
}

/// One frame of the Databases tree with `shown` listed and `hidden` in its
/// Hidden section; returns the action and the texts drawn.
fn tree_frame(
    ctx: &egui::Context,
    shown: &[DbConnection],
    hidden: &[(String, String)],
    events: Vec<egui::Event>,
) -> (DbTreeAction, Vec<(String, egui::Rect)>) {
    let raw = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(500.0, 400.0),
        )),
        ..Default::default()
    };
    let (listings, expanded, sign_in) = (HashMap::new(), HashSet::new(), HashMap::new());
    let results = TreeSearch::default();
    let mut query = String::new();
    let mut action = DbTreeAction::default();
    let mut full = ctx.run_ui(raw, |ui| {
        action = render_db_tree(
            ui,
            shown,
            hidden,
            &listings,
            &expanded,
            &sign_in,
            DbTreeSearch {
                query: &mut query,
                results: &results,
            },
        );
    });
    full.textures_delta.clear();
    let texts = full
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect();
    (action, texts)
}

fn press(pos: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
    let event = |pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), event(true), event(false)]
}

fn drawn_at(texts: &[(String, egui::Rect)], wanted: impl Fn(&str) -> bool) -> Option<egui::Pos2> {
    texts
        .iter()
        .find(|(t, _)| wanted(t))
        .map(|(_, r)| r.center())
}

/// A hidden connection is not listed, the Hidden line counts it, and a
/// right-click on a listed one offers Hide, which names that connection.
#[test]
fn a_hidden_connection_leaves_the_list_and_hide_is_a_right_click() {
    let ctx = egui::Context::default();
    let shown = [DbConnection::file(
        "c1".into(),
        "Warehouse",
        DbEngine::Sqlite,
        "/tmp/w.sqlite",
        false,
    )];
    let hidden = [("db:c2".to_string(), "Old reports".to_string())];
    let (_, texts) = tree_frame(&ctx, &shown, &hidden, Vec::new());
    assert!(
        drawn_at(&texts, |t| t.contains("Old reports")).is_none(),
        "hidden connection listed: {texts:?}"
    );
    let count = octa::i18n::t("sidebar.hidden_count").replace("{n}", "1");
    assert!(drawn_at(&texts, |t| t == count).is_some(), "{texts:?}");

    let row = drawn_at(&texts, |t| t.contains("Warehouse")).expect("listed connection");
    tree_frame(
        &ctx,
        &shown,
        &hidden,
        press(row, egui::PointerButton::Secondary),
    );
    let (_, texts) = tree_frame(&ctx, &shown, &hidden, Vec::new());
    let hide_label = octa::i18n::t("sidebar.hide");
    let hide = drawn_at(&texts, |t| t == hide_label).expect("Hide in the right-click menu");
    let (action, _) = tree_frame(
        &ctx,
        &shown,
        &hidden,
        press(hide, egui::PointerButton::Primary),
    );
    assert_eq!(action.hide.as_deref(), Some("db:c1"));
}
