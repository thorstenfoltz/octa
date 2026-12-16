use super::*;

#[test]
fn keys_name_the_kind_so_ids_never_collide() {
    assert_eq!(key(Kind::Db, "a1"), "db:a1");
    assert_eq!(key(Kind::Cloud, "a1"), "cloud:a1");
    assert_eq!(key(Kind::Library, "a1"), "lib:a1");
}

#[test]
fn split_keeps_saved_order_and_names_the_hidden() {
    let items = [("1", "a"), ("2", "b"), ("3", "c")];
    let hidden: BTreeSet<String> = [key(Kind::Db, "2"), key(Kind::Cloud, "3")].into();
    let (shown, gone) = split(&items, &hidden, Kind::Db, |i| i.0, |i| i.1);
    // "cloud:3" is another kind's key: a database id 3 stays shown.
    assert_eq!(shown, [("1", "a"), ("3", "c")]);
    assert_eq!(gone, [("db:2".to_string(), "b".to_string())]);
}

/// One frame of the section; returns what it asked to show and the drawn
/// texts with their places.
fn frame(
    ctx: &egui::Context,
    items: &[(String, String)],
    events: Vec<egui::Event>,
) -> (Option<String>, Vec<(String, egui::Rect)>) {
    let raw = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 300.0),
        )),
        ..Default::default()
    };
    let mut show = None;
    let mut full = ctx.run_ui(raw, |ui| {
        show = hidden_section(ui, "test", items);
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
    (show, texts)
}

fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), button(true), button(false)]
}

fn at(texts: &[(String, egui::Rect)], text: &str) -> egui::Pos2 {
    texts
        .iter()
        .find(|(t, _)| t == text)
        .map(|(_, r)| r.center())
        .unwrap_or_else(|| panic!("{text:?} not drawn in {texts:?}"))
}

#[test]
fn nothing_hidden_draws_nothing() {
    let ctx = egui::Context::default();
    let (show, texts) = frame(&ctx, &[], Vec::new());
    assert_eq!(show, None);
    assert!(texts.is_empty(), "{texts:?}");
}

/// Closed it only counts; a click opens it, and Show beside an item hands
/// that item's key back.
#[test]
fn the_hidden_line_opens_and_show_brings_an_item_back() {
    let ctx = egui::Context::default();
    let items = vec![
        ("db:1".to_string(), "Warehouse (PG)".to_string()),
        ("db:2".to_string(), "Public data (BQ)".to_string()),
    ];
    let (_, texts) = frame(&ctx, &items, Vec::new());
    let title = t("sidebar.hidden_count").replace("{n}", "2");
    assert!(
        !texts.iter().any(|(t, _)| t == "Warehouse (PG)"),
        "closed section lists names: {texts:?}"
    );
    let (show, _) = frame(&ctx, &items, click(at(&texts, &title)));
    assert_eq!(show, None);
    // The opening animates; let it finish before aiming at a row.
    let mut texts = Vec::new();
    for _ in 0..30 {
        texts = frame(&ctx, &items, Vec::new()).1;
    }
    let name = at(&texts, "Public data (BQ)");
    let show_btn = texts
        .iter()
        .filter(|(t, r)| *t == octa::i18n::t("sidebar.show") && (r.center().y - name.y).abs() < 4.0)
        .map(|(_, r)| r.center())
        .next()
        .unwrap_or_else(|| panic!("no Show beside the item in {texts:?}"));
    let (show, _) = frame(&ctx, &items, click(show_btn));
    assert_eq!(show.as_deref(), Some("db:2"));
}
