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
        DbListState::Tables(
            vec!["orders".into(), "fact_sales".into()],
            Default::default(),
        ),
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
    tree_frame_in(ctx, shown, hidden, events, &HashMap::new(), &HashSet::new())
}

/// [`tree_frame`] with these listings, these nodes open.
fn tree_frame_in(
    ctx: &egui::Context,
    shown: &[DbConnection],
    hidden: &[(String, String)],
    events: Vec<egui::Event>,
    listings: &HashMap<ConnSchema, DbListState>,
    expanded: &HashSet<ConnSchema>,
) -> (DbTreeAction, Vec<(String, egui::Rect)>) {
    tree_frame_at(500.0, ctx, shown, hidden, events, listings, expanded)
}

/// [`tree_frame_in`] in a sidebar this wide.
fn tree_frame_at(
    width: f32,
    ctx: &egui::Context,
    shown: &[DbConnection],
    hidden: &[(String, String)],
    events: Vec<egui::Event>,
    listings: &HashMap<ConnSchema, DbListState>,
    expanded: &HashSet<ConnSchema>,
) -> (DbTreeAction, Vec<(String, egui::Rect)>) {
    let raw = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, 400.0),
        )),
        ..Default::default()
    };
    let sign_in = HashMap::new();
    let results = TreeSearch::default();
    let mut query = String::new();
    let mut action = DbTreeAction::default();
    let mut full = ctx.run_ui(raw, |ui| {
        action = render_db_tree(
            ui,
            shown,
            hidden,
            listings,
            expanded,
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

#[test]
fn a_view_is_marked_after_its_name_and_a_table_is_not() {
    let ctx = egui::Context::default();
    let conn = DbConnection::file(
        "v".into(),
        "shop",
        DbEngine::DuckDb,
        "/tmp/shop.duckdb",
        false,
    );
    let mut listings = HashMap::new();
    listings.insert(
        (conn.id.clone(), String::new()),
        DbListState::Schemas(vec!["main".into()]),
    );
    listings.insert(
        (conn.id.clone(), "main".into()),
        DbListState::Tables(
            vec!["cheap".into(), "items".into()],
            HashSet::from(["cheap".to_string()]),
        ),
    );
    let expanded = HashSet::from([
        (conn.id.clone(), String::new()),
        (conn.id.clone(), "main".to_string()),
    ]);
    let mark = octa::i18n::t("db.view_mark");
    let (_, texts) = tree_frame_in(
        &ctx,
        std::slice::from_ref(&conn),
        &[],
        Vec::new(),
        &listings,
        &expanded,
    );
    let at = |s: &str| drawn_at(&texts, |t| t == s).expect(s);
    let marks: Vec<_> = texts.iter().filter(|(t, _)| *t == mark).collect();
    assert_eq!(marks.len(), 1, "one mark, for the one view: {texts:?}");
    let (view, mark_pos) = (at("cheap"), marks[0].1.center());
    assert!(
        (mark_pos.y - view.y).abs() < 2.0,
        "the mark sits on the view's row"
    );
    assert!(mark_pos.x > view.x, "after the name");
    assert!(
        (at("items").y - mark_pos.y).abs() > 5.0,
        "the table's row has none"
    );
}

/// The name was cut to the whole row, which left no room for the mark: in a
/// narrow sidebar a view with a long name looked like a table.
#[test]
fn a_long_name_leaves_room_for_the_view_mark() {
    let name = "vw_customer_orders_monthly_summary_by_region_and_product_line";
    let conn = DbConnection::file(
        "v".into(),
        "shop",
        DbEngine::DuckDb,
        "/tmp/shop.duckdb",
        false,
    );
    let listings = HashMap::from([
        (
            (conn.id.clone(), String::new()),
            DbListState::Schemas(vec!["main".into()]),
        ),
        (
            (conn.id.clone(), "main".into()),
            DbListState::Tables(vec![name.into()], HashSet::from([name.to_string()])),
        ),
    ]);
    let expanded = HashSet::from([
        (conn.id.clone(), String::new()),
        (conn.id.clone(), "main".to_string()),
    ]);
    let mark = octa::i18n::t("db.view_mark");
    for width in [160.0, 250.0, 350.0, 500.0] {
        let (_, texts) = tree_frame_at(
            width,
            &egui::Context::default(),
            std::slice::from_ref(&conn),
            &[],
            Vec::new(),
            &listings,
            &expanded,
        );
        let rect = |s: &str| {
            let found = texts.iter().find(|(t, _)| t == s);
            found.unwrap_or_else(|| panic!("{s} at {width}")).1
        };
        let (name, mark) = (rect(name), rect(&mark));
        assert!(mark.right() <= width, "{mark} is on screen at {width}");
        assert!(name.right() < mark.left(), "{name} ends before {mark}");
        assert!(
            (name.center().y - mark.center().y).abs() < 2.0,
            "one row at {width}"
        );
        // Cut no more than the mark needs.
        assert!(width == 500.0 || mark.right() > width - 20.0, "{mark}");
    }
}
