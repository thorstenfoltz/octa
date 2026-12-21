//! The graph, clicked the way a user clicks it.

use super::*;
use octa::data::{SearchMode, ViewMode};
use serde_json::{Value, json};

const VIEW: egui::Vec2 = egui::vec2(1000.0, 700.0);

/// `doc` in a tab that was just switched to the graph.
fn graph_tab(doc: Value) -> TabState {
    let mut tab = TabState::new(SearchMode::Plain);
    tab.show_documents(doc);
    tab.view_mode = ViewMode::Graph;
    tab.sync_views(&octa::formats::FormatRegistry::new(), &Default::default());
    tab
}

/// Everything painted, as text and its rectangle.
type Texts = Vec<(String, Rect)>;

fn run(ctx: &egui::Context, events: Vec<egui::Event>, draw: impl FnMut(&mut egui::Ui)) -> Texts {
    run_held(ctx, events, egui::Modifiers::NONE, draw)
}

/// A frame with `held` kept down, as a key held while the mouse moves.
fn run_held(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    held: egui::Modifiers,
    draw: impl FnMut(&mut egui::Ui),
) -> Texts {
    fn walk(shape: &egui::Shape, out: &mut Texts) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    // A frame without input is a pause: two clicks after one are no triple
    // click with those before it.
    let pause = if events.is_empty() { 1.0 } else { 1.0 / 60.0 };
    // egui keeps the keys held from one frame to the next by this event.
    let events = std::iter::once(egui::Event::ModifiersChanged(held)).chain(events);
    let input = egui::RawInput {
        time: Some(ctx.input(|i| i.time) + pause),
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, VIEW)),
        events: events.collect(),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, draw);
    output.textures_delta.clear();
    let mut out = Vec::new();
    output.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

fn frame(tab: &mut TabState, ctx: &egui::Context, events: Vec<egui::Event>) -> Texts {
    draw(tab, ctx, events, false, 50)
}

fn draw(
    tab: &mut TabState,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    readonly: bool,
    items: usize,
) -> Texts {
    run(ctx, events, |ui| {
        render_json_graph_view(ui, tab, ThemeMode::Light, readonly, items);
    })
}

/// Screen points per point of the picture: the graph's zoom times the size
/// of the window's own text against the graph's.
fn scale(tab: &TabState) -> f32 {
    tab.json_graph.zoom * tab.json_graph.base
}

fn graph(tab: &TabState) -> &Graph {
    &tab.json_graph.built.as_ref().expect("drawn once").graph
}

/// Where the picture was drawn in the last frame.
fn canvas(tab: &TabState, ctx: &egui::Context) -> Rect {
    ctx.read_response(canvas_id(tab)).expect("drawn").rect
}

fn has(texts: &Texts, text: &str) -> bool {
    texts.iter().any(|(t, _)| t == text)
}

fn rect_of(texts: &Texts, text: &str) -> Rect {
    texts
        .iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("no {text}: {texts:?}"))
        .1
}

fn button(at: Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// Click the first text reading `text`, twice for a double-click.
fn click(tab: &mut TabState, ctx: &egui::Context, text: &str, times: usize, readonly: bool) {
    let at = rect_of(&draw(tab, ctx, vec![], readonly, 50), text).center();
    for _ in 0..times {
        for pressed in [true, false] {
            draw(tab, ctx, button(at, pressed), readonly, 50);
        }
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Type `text` over what the open field holds and press `last`.
fn retype(tab: &mut TabState, ctx: &egui::Context, text: &str, last: egui::Key, readonly: bool) {
    draw(tab, ctx, vec![], readonly, 50);
    let typed = vec![
        key(egui::Key::A, egui::Modifiers::COMMAND),
        egui::Event::Text(text.to_string()),
    ];
    draw(tab, ctx, typed, readonly, 50);
    draw(
        tab,
        ctx,
        vec![key(last, egui::Modifiers::NONE)],
        readonly,
        50,
    );
}

/// A single box is no graph, so a document nobody has opened anything in yet
/// shows the root and what it holds.
#[test]
fn the_graph_opens_with_two_levels() {
    let doc = json!({"home": {"city": "London", "geo": {"lat": 51}}});
    let ctx = egui::Context::default();
    let mut tab = graph_tab(doc.clone());
    let texts = frame(&mut tab, &ctx, vec![]);
    assert!(has(&texts, "\"London\""), "{texts:?}");
    assert!(!has(&texts, "51"), "the third level is folded: {texts:?}");

    // What the tree had open stays open, and nothing is added to it.
    let mut tab = TabState::new(SearchMode::Plain);
    tab.show_documents(doc);
    tab.json_tree_expanded = octa::data::json_util::collect_json_paths(
        tab.json_value.as_ref().expect("the document"),
        None,
    );
    tab.view_mode = ViewMode::Graph;
    tab.sync_views(&octa::formats::FormatRegistry::new(), &Default::default());
    assert!(has(&frame(&mut tab, &ctx, vec![]), "51"));
}

#[test]
fn a_click_on_a_nested_row_folds_and_opens_its_box_under_the_pointer() {
    // Far taller than the box it hangs on, so folding it moves that one.
    let mut home = json!({"city": "London"});
    for i in 0..12 {
        home[format!("k{i}")] = json!(i);
    }
    let mut tab = graph_tab(json!({"a": 1, "home": home}));
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    let row = "{} (13 keys)";
    let before = rect_of(&frame(&mut tab, &ctx, vec![]), row);
    let y = graph(&tab).boxes[0].y;
    click(&mut tab, &ctx, row, 1, false);
    let texts = frame(&mut tab, &ctx, vec![]);
    assert!(!has(&texts, "\"London\""), "folded: {texts:?}");
    assert!(
        (graph(&tab).boxes[0].y - y).abs() > 50.0,
        "the layout moved"
    );
    let after = rect_of(&texts, row);
    assert!((before.min - after.min).length() < 1.5, "{before} {after}");
    click(&mut tab, &ctx, row, 1, false);
    assert!(has(&frame(&mut tab, &ctx, vec![]), "\"London\""));
}

#[test]
fn a_double_click_on_a_value_changes_that_value_and_the_text() {
    let mut tab = graph_tab(json!({"a": {"b": 1}, "a.b": 2}));
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    click(&mut tab, &ctx, "2", 2, false);
    retype(&mut tab, &ctx, "20", egui::Key::Enter, false);
    assert_eq!(tab.json_value, Some(json!({"a": {"b": 1}, "a.b": 20})));
    assert!(tab.raw_content_modified);
    let text = tab.raw_content.as_deref().expect("the text follows");
    assert!(text.contains("\"a.b\": 20"), "{text}");
    assert!(has(&frame(&mut tab, &ctx, vec![]), "20"), "and the picture");
}

#[test]
fn a_double_click_on_a_key_renames_it_and_its_box_stays_open() {
    let mut tab = graph_tab(json!({"home": {"geo": {"lat": 51}}, "tags": ["x"]}));
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    click(&mut tab, &ctx, "{} (1 keys)", 1, false);
    click(&mut tab, &ctx, "{} (1 keys)", 1, false);
    click(&mut tab, &ctx, "home", 2, false);
    retype(&mut tab, &ctx, "house", egui::Key::Enter, false);
    assert_eq!(
        tab.json_value,
        Some(json!({"house": {"geo": {"lat": 51}}, "tags": ["x"]}))
    );
    let texts = frame(&mut tab, &ctx, vec![]);
    assert!(has(&texts, "geo"), "its box is still open: {texts:?}");

    // A position in a list is not a name.
    click(&mut tab, &ctx, "0", 2, false);
    assert!(tab.tree_key_edit_path.is_none());
}

#[test]
fn escape_leaves_the_value_as_it_was() {
    let doc = json!({"name": "Ada"});
    let mut tab = graph_tab(doc.clone());
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    click(&mut tab, &ctx, "\"Ada\"", 2, false);
    assert!(tab.json_edit_path.is_some(), "the field is open");
    retype(&mut tab, &ctx, "Grace", egui::Key::Escape, false);
    assert_eq!(tab.json_value, Some(doc));
    assert!(tab.json_edit_path.is_none());
    assert!(!tab.raw_content_modified);
}

/// Read-only mode keeps every value and key, and folding still works: it
/// changes what is shown and nothing in the file.
#[test]
fn read_only_mode_keeps_the_document_and_still_folds() {
    let doc = json!({"name": "Ada", "home": {"city": "London"}});
    let mut tab = graph_tab(doc.clone());
    let ctx = egui::Context::default();
    draw(&mut tab, &ctx, vec![], true, 50);
    for target in ["\"Ada\"", "name"] {
        click(&mut tab, &ctx, target, 2, true);
        retype(&mut tab, &ctx, "changed", egui::Key::Enter, true);
        assert_eq!(tab.json_value, Some(doc.clone()), "{target}");
    }
    click(&mut tab, &ctx, "{} (1 keys)", 1, true);
    assert!(!has(&draw(&mut tab, &ctx, vec![], true, 50), "\"London\""));
}

#[test]
fn the_rest_of_a_long_list_comes_in_batches() {
    let mut tab = graph_tab(json!((0..120).collect::<Vec<_>>()));
    tab.json_graph.zoom = 1.0;
    let ctx = egui::Context::default();
    let rows = |tab: &mut TabState, events| {
        draw(tab, &ctx, events, false, 50);
        graph(tab).boxes[0].rows.len()
    };
    assert_eq!(rows(&mut tab, vec![]), 51);
    for want in [101, 120] {
        // Bring the last row, `+70` and then `+20`, to a known place.
        let last = graph(&tab).boxes[0].rows.len() - 1;
        let b = &graph(&tab).boxes[0];
        let row = egui::vec2(b.x + 10.0, b.row_y(last) + 5.0);
        tab.json_graph.pan = egui::vec2(200.0, 300.0) - row * scale(&tab);
        rows(&mut tab, vec![]);
        let at = canvas(&tab, &ctx).min + egui::vec2(200.0, 300.0);
        for pressed in [true, false] {
            rows(&mut tab, button(at, pressed));
        }
        assert_eq!(rows(&mut tab, vec![]), want);
    }
}

fn wheel(delta: egui::Vec2, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        modifiers,
    }
}

/// Turn the wheel at `at` and wait until egui's smoothing has let it all
/// through.
fn turn(
    tab: &mut TabState,
    ctx: &egui::Context,
    at: Pos2,
    delta: egui::Vec2,
    held: egui::Modifiers,
) {
    frame(tab, ctx, vec![egui::Event::PointerMoved(at)]);
    let mut events = vec![wheel(delta, held)];
    for _ in 0..30 {
        run_held(ctx, std::mem::take(&mut events), held, |ui| {
            render_json_graph_view(ui, tab, ThemeMode::Light, false, 50);
        });
    }
}

/// Press at `from`, move by `by`, let go, with `held` down all along.
fn drag(
    tab: &mut TabState,
    ctx: &egui::Context,
    from: Pos2,
    by: egui::Vec2,
    held: egui::Modifiers,
) {
    let to = from + by;
    for events in [
        button(from, true),
        vec![egui::Event::PointerMoved(to)],
        button(to, false),
    ] {
        run_held(ctx, events, held, |ui| {
            render_json_graph_view(ui, tab, ThemeMode::Light, false, 50);
        });
    }
}

fn box_at(tab: &TabState, path: &str) -> egui::Vec2 {
    let b = graph(tab).boxes.iter().find(|b| b.path == path);
    let b = b.unwrap_or_else(|| panic!("no box {path}"));
    egui::vec2(b.x, b.y)
}

#[test]
fn a_drag_on_empty_space_moves_the_picture_and_the_wheel_zooms_at_the_pointer() {
    let mut tab = graph_tab(json!({"name": "Ada", "home": {"city": "London"}}));
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    let start = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"");

    let free = Pos2::new(900.0, 600.0);
    drag(
        &mut tab,
        &ctx,
        free,
        egui::vec2(-60.0, -40.0),
        egui::Modifiers::NONE,
    );
    let dragged = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"");
    let moved = dragged.min - start.min;
    assert!(
        (moved - egui::vec2(-60.0, -40.0)).length() < 1.5,
        "{moved:?}"
    );

    // The plain wheel zooms, and the point under the pointer stays there.
    let at = dragged.left_center();
    let zoom = tab.json_graph.zoom;
    turn(
        &mut tab,
        &ctx,
        at,
        egui::vec2(0.0, 100.0),
        egui::Modifiers::NONE,
    );
    assert!(tab.json_graph.zoom > zoom * 1.1, "{}", tab.json_graph.zoom);
    let zoomed = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"");
    assert!((zoomed.left_center() - at).length() < 3.0, "{zoomed} {at}");

    // Ctrl+wheel and the other way round zoom out again.
    let zoom = tab.json_graph.zoom;
    turn(
        &mut tab,
        &ctx,
        at,
        egui::vec2(0.0, -100.0),
        egui::Modifiers::COMMAND,
    );
    assert!(tab.json_graph.zoom < zoom / 1.1, "{}", tab.json_graph.zoom);
}

/// The status bar's zoom and Ctrl+Plus make the window's text bigger, and
/// the graph's with it.
#[test]
fn the_windows_own_zoom_scales_the_graph_too() {
    let mut tab = graph_tab(json!({"name": "Ada"}));
    let ctx = egui::Context::default();
    // The middle of the view stays where it is, so bring the text there.
    let at = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"").center();
    tab.json_graph.pan += canvas(&tab, &ctx).center() - at;
    let before = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"");
    let size = ctx.global_style().text_styles[&egui::TextStyle::Monospace].size;
    ctx.global_style_mut(|s| {
        s.text_styles
            .insert(egui::TextStyle::Monospace, FontId::monospace(size * 2.0));
    });
    frame(&mut tab, &ctx, vec![]);
    let after = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"");
    let grown = after.height() / before.height();
    assert!((1.8..2.2).contains(&grown), "{before} {after}");
    assert!(
        (after.center() - before.center()).length() < 2.0,
        "{before} {after}"
    );
    // The graph's own zoom is still where it was.
    assert_eq!(tab.json_graph.zoom, 1.0);
}

#[test]
fn the_zoom_buttons_step_and_the_percentage_goes_back_to_100() {
    let mut tab = graph_tab(json!({"name": "Ada"}));
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    click(&mut tab, &ctx, "+", 1, false);
    assert!((tab.json_graph.zoom - ZOOM_STEP).abs() < 1e-4);
    click(&mut tab, &ctx, "125%", 1, false);
    assert!((tab.json_graph.zoom - 1.0).abs() < 1e-4);
    click(&mut tab, &ctx, "-", 1, false);
    assert!((tab.json_graph.zoom - 1.0 / ZOOM_STEP).abs() < 1e-4);
    assert!(has(&frame(&mut tab, &ctx, vec![]), "80%"));
}

/// The user's choice: a dragged box takes the boxes it opens along, Shift
/// moves it alone. Where they were put survives the boxes being built anew,
/// and **Reset layout** puts them back.
#[test]
fn a_dragged_box_takes_what_it_opens_along_and_shift_moves_it_alone() {
    let doc = json!({"home": {"city": "London", "geo": {"lat": 51}}, "name": "Ada"});
    let mut tab = graph_tab(doc.clone());
    tab.json_tree_expanded = octa::data::json_util::collect_json_paths(&doc, None);
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    let start = |p: &str, tab: &TabState| box_at(tab, p);
    let (root, home, geo) = (
        start("", &tab),
        start("home", &tab),
        start("home.geo", &tab),
    );

    let on_home = rect_of(&frame(&mut tab, &ctx, vec![]), "\"London\"").center();
    drag(
        &mut tab,
        &ctx,
        on_home,
        egui::vec2(30.0, 80.0),
        egui::Modifiers::NONE,
    );
    // The mouse moves in screen points, the boxes in the picture's.
    let by = egui::vec2(30.0, 80.0) / scale(&tab);
    assert_eq!(box_at(&tab, ""), root);
    assert!((box_at(&tab, "home") - (home + by)).length() < 0.5);
    assert!((box_at(&tab, "home.geo") - (geo + by)).length() < 0.5);

    let on_home = rect_of(&frame(&mut tab, &ctx, vec![]), "\"London\"").center();
    drag(
        &mut tab,
        &ctx,
        on_home,
        egui::vec2(100.0, 0.0),
        egui::Modifiers::SHIFT,
    );
    let alone = by + egui::vec2(100.0, 0.0) / scale(&tab);
    assert!((box_at(&tab, "home") - (home + alone)).length() < 0.5);
    assert!((box_at(&tab, "home.geo") - (geo + by)).length() < 0.5);

    // Built anew, as after an edit: every box where it was put.
    tab.tree_changed();
    frame(&mut tab, &ctx, vec![]);
    assert!((box_at(&tab, "home") - (home + alone)).length() < 0.5);
    assert!((box_at(&tab, "home.geo") - (geo + by)).length() < 0.5);
    // Nothing of the document moved.
    assert_eq!(tab.json_value.as_ref(), Some(&doc));

    click(&mut tab, &ctx, &t("graph.reset"), 1, false);
    frame(&mut tab, &ctx, vec![]);
    assert_eq!(
        [
            box_at(&tab, ""),
            box_at(&tab, "home"),
            box_at(&tab, "home.geo")
        ],
        [root, home, geo]
    );
}

#[test]
fn ctrl_and_drag_or_zoom_to_area_zooms_to_the_rectangle() {
    let doc = json!((0..30).map(|i| json!({"id": i})).collect::<Vec<_>>());
    for with_button in [false, true] {
        let mut tab = graph_tab(doc.clone());
        let ctx = egui::Context::default();
        frame(&mut tab, &ctx, vec![]);
        if with_button {
            click(&mut tab, &ctx, &t("graph.area"), 1, false);
            assert!(tab.json_graph.area_mode);
        }
        let view = canvas(&tab, &ctx);
        let (pan, zoom, s) = (tab.json_graph.pan, tab.json_graph.zoom, scale(&tab));
        let area = Rect::from_min_size(view.min + egui::vec2(40.0, 60.0), egui::vec2(200.0, 100.0));
        let held = if with_button {
            egui::Modifiers::NONE
        } else {
            egui::Modifiers::COMMAND
        };
        let boxes_before: Vec<_> = graph(&tab).boxes.iter().map(|b| (b.x, b.y)).collect();
        drag(&mut tab, &ctx, area.min, area.size(), held);
        frame(&mut tab, &ctx, vec![]);
        // The rectangle fills the view: its middle is the view's middle.
        let st = &tab.json_graph;
        assert!(st.zoom > zoom * 2.0, "{with_button}: {}", st.zoom);
        let point = (area.center() - view.min - pan) / s;
        let now = view.min + st.pan + point * scale(&tab);
        assert!(
            (now - view.center()).length() < 2.0,
            "{now} {}",
            view.center()
        );
        assert!(!st.area_mode, "one rectangle, then back to dragging");
        // Drawing it moved no box.
        let boxes_after: Vec<_> = graph(&tab).boxes.iter().map(|b| (b.x, b.y)).collect();
        assert_eq!(boxes_before, boxes_after);
    }
}

/// Right-click a box: show only its branch, or hide it. **Show everything**
/// undoes both, and so does a click on a hidden box's row, for that one.
#[test]
fn a_branch_can_be_shown_alone_hidden_and_brought_back() {
    let mut tab = graph_tab(json!({"a": {"x": "one"}, "b": {"y": "two"}}));
    let ctx = egui::Context::default();
    let right_click = |tab: &mut TabState, text: &str| {
        let at = rect_of(&frame(tab, &ctx, vec![]), text).center();
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(tab, &ctx, vec![egui::Event::PointerMoved(at), event]);
        }
    };
    let paths = |tab: &TabState| -> Vec<String> {
        graph(tab).boxes.iter().map(|b| b.path.clone()).collect()
    };
    frame(&mut tab, &ctx, vec![]);
    assert_eq!(paths(&tab), ["", "a", "b"]);

    right_click(&mut tab, "\"one\"");
    click(&mut tab, &ctx, &t("graph.only_branch"), 1, false);
    let texts = frame(&mut tab, &ctx, vec![]);
    assert_eq!(paths(&tab), ["a"]);
    assert!(
        has(&texts, "\"one\"") && !has(&texts, "\"two\""),
        "{texts:?}"
    );

    click(&mut tab, &ctx, &t("graph.show_all"), 1, false);
    frame(&mut tab, &ctx, vec![]);
    assert_eq!(paths(&tab), ["", "a", "b"]);

    right_click(&mut tab, "\"two\"");
    click(&mut tab, &ctx, &t("graph.hide_branch"), 1, false);
    frame(&mut tab, &ctx, vec![]);
    assert_eq!(paths(&tab), ["", "a"]);
    // The tree still has it open: hiding is the graph's own.
    assert!(tab.json_tree_expanded.contains("b"));

    // Its row brings it back as it was.
    let row = format!("{{}} {}", t("views.tree_keys").replace("{n}", "1"));
    let rows: Vec<Rect> = frame(&mut tab, &ctx, vec![])
        .into_iter()
        .filter(|(text, _)| *text == row)
        .map(|(_, r)| r)
        .collect();
    let lowest = rows
        .iter()
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("the b row");
    for pressed in [true, false] {
        frame(&mut tab, &ctx, button(lowest.center(), pressed));
    }
    frame(&mut tab, &ctx, vec![]);
    assert_eq!(paths(&tab), ["", "a", "b"]);
}

/// The document's own box holds everything: neither choice applies to it.
#[test]
fn the_first_box_cannot_be_shown_alone_or_hidden() {
    let mut tab = graph_tab(json!({"name": "Ada", "a": {"x": 1}}));
    let ctx = egui::Context::default();
    for entry in ["graph.only_branch", "graph.hide_branch"] {
        let at = rect_of(&frame(&mut tab, &ctx, vec![]), "\"Ada\"").center();
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&mut tab, &ctx, vec![egui::Event::PointerMoved(at), event]);
        }
        click(&mut tab, &ctx, &t(entry), 1, false);
        frame(&mut tab, &ctx, vec![]);
        assert!(tab.json_graph.branch.is_none() && tab.json_graph.hidden.is_empty());
    }
}

#[test]
fn the_search_counts_its_matches_and_brings_the_next_one_into_view() {
    let doc = json!(
        (0..40)
            .map(|i| json!({"id": i, "name": format!("n{i}")}))
            .collect::<Vec<_>>()
    );
    let mut tab = graph_tab(doc);
    tab.search_text = "n3".to_string();
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    // n3 and n30 to n39.
    assert_eq!(tab.search_nav.match_count, 11);
    for want in ["\"n30\"", "\"n31\"", "\"n32\""] {
        tab.search_nav.pending_jump = Some(crate::app::state::NavDir::Next);
        frame(&mut tab, &ctx, vec![]);
        let at = rect_of(&frame(&mut tab, &ctx, vec![]), want);
        assert!(canvas(&tab, &ctx).contains_rect(at), "{want} at {at}");
    }
}

#[test]
fn fit_shows_everything_that_is_open() {
    let doc = json!(
        (0..40)
            .map(|i| json!({"id": i, "name": "x"}))
            .collect::<Vec<_>>()
    );
    let mut tab = graph_tab(doc);
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    let label = octa::i18n::t("graph.fit");
    click(&mut tab, &ctx, &label, 1, false);
    frame(&mut tab, &ctx, vec![]);
    let view = canvas(&tab, &ctx);
    let (g, s) = (graph(&tab), scale(&tab));
    let corner = view.min + tab.json_graph.pan + egui::vec2(g.left, g.top) * s;
    let shown = Rect::from_min_size(corner, egui::vec2(g.width, g.height) * s);
    assert!(view.expand(1.0).contains_rect(shown), "{shown}");
}

/// Two tabs tiled side by side draw in one frame. What is done in the one
/// must not reach the other.
#[test]
fn two_graphs_side_by_side_are_moved_each_on_its_own() {
    let doc = json!({"name": "Ada"});
    let mut tabs = [graph_tab(doc.clone()), graph_tab(doc)];
    let ctx = egui::Context::default();
    let both = |tabs: &mut [TabState; 2], events| {
        run(&ctx, events, |ui| {
            for (i, tab) in tabs.iter_mut().enumerate() {
                let half = egui::vec2(VIEW.x / 2.0, VIEW.y);
                let rect = Rect::from_min_size(Pos2::new(i as f32 * half.x, 0.0), half);
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    render_json_graph_view(ui, tab, ThemeMode::Light, false, 50);
                });
            }
        })
    };
    both(&mut tabs, vec![]);
    let pans = [tabs[0].json_graph.pan, tabs[1].json_graph.pan];
    let from = Pos2::new(700.0, 600.0);
    both(&mut tabs, button(from, true));
    let to = from + egui::vec2(50.0, 0.0);
    both(&mut tabs, vec![egui::Event::PointerMoved(to)]);
    let texts = both(&mut tabs, button(to, false));
    assert_eq!(tabs[0].json_graph.pan, pans[0]);
    assert_eq!(tabs[1].json_graph.pan, pans[1] + egui::vec2(50.0, 0.0));
    assert!(
        !texts.iter().any(|(t, _)| t.contains("ID")),
        "egui paints a warning over two widgets of one id: {texts:?}"
    );
}

/// What was changed in the tree is what the graph shows.
#[test]
fn the_graph_is_built_again_after_the_tree_changed_the_document() {
    let mut tab = graph_tab(json!({"name": "Ada"}));
    let registry = octa::formats::FormatRegistry::new();
    let ctx = egui::Context::default();
    frame(&mut tab, &ctx, vec![]);
    tab.view_mode = ViewMode::JsonTree;
    tab.sync_views(&registry, &Default::default());
    tab.json_value = Some(json!({"name": "Grace"}));
    tab.view_mode = ViewMode::Graph;
    tab.sync_views(&registry, &Default::default());
    assert!(has(&frame(&mut tab, &ctx, vec![]), "\"Grace\""));
}

/// A big document with everything open is laid out once, not every frame.
#[test]
fn the_boxes_are_kept_between_frames() {
    let doc = json!((0..5_000).map(|i| json!({"id": i})).collect::<Vec<_>>());
    let mut tab = graph_tab(doc);
    let ctx = egui::Context::default();
    draw(&mut tab, &ctx, vec![], false, usize::MAX);
    let first = graph(&tab).boxes.as_ptr();
    assert_eq!(graph(&tab).boxes.len(), 5_001);
    draw(&mut tab, &ctx, vec![], false, usize::MAX);
    assert_eq!(graph(&tab).boxes.as_ptr(), first);
    // Another limit is another picture.
    draw(&mut tab, &ctx, vec![], false, 10);
    assert_eq!(graph(&tab).boxes.len(), 11);
}

/// An app with `doc` in the graph of its only tab, drawn once.
fn graph_app(doc: Value) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.tabs[0] = graph_tab(doc);
    frame(&mut app.tabs[0], &egui::Context::default(), vec![]);
    // A machine with no file dialog (CI) starts with a warning about that.
    app.status_message = None;
    app
}

/// Export the first tab's graph to `path` and wait for it to land.
fn export_to(app: &mut OctaApp, path: std::path::PathBuf, ext: &str) {
    let (id, light) = (app.tabs[0].id, ThemeMode::Light);
    let job = start_export(id, graph(&app.tabs[0]), light, ext, path).expect("a small graph");
    app.graph_exports.push(job);
    // Running, so the status bar says so and the notification sees it end.
    assert!(app.status_busy_hint().is_some());
    let start = std::time::Instant::now();
    while !app.graph_exports.is_empty() {
        assert!(start.elapsed().as_secs() < 60, "never finished");
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.poll_graph_exports(&egui::Context::default());
    }
}

/// Every export is the drawing on screen with nothing left out.
#[test]
fn every_export_format_writes_its_own_kind_of_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = graph_app(json!({"name": "Ada"}));
    for (ext, magic) in [("svg", &b"<svg"[..]), ("png", b"\x89PNG"), ("pdf", b"%PDF")] {
        let path = dir.path().join(format!("people.{ext}"));
        export_to(&mut app, path.clone(), ext);
        assert!(std::fs::read(&path).unwrap().starts_with(magic), "{ext}");
        let note = app.status_message.take().expect("a note").0;
        assert!(note.contains(&path.display().to_string()), "{note}");
        assert_eq!(app.tabs[0].parse_error_banner, None);
    }
}

/// Shown alone, a branch is all an export writes.
#[test]
fn an_export_of_a_branch_holds_only_that_branch() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = graph_app(json!({"a": {"x": "one"}, "b": {"y": "two"}}));
    app.tabs[0].json_graph.branch = Some(("a".to_string(), "a".to_string()));
    app.tabs[0].tree_changed();
    frame(&mut app.tabs[0], &egui::Context::default(), vec![]);
    let path = dir.path().join("a.svg");
    export_to(&mut app, path.clone(), "svg");
    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.contains("&quot;one&quot;"), "{svg}");
    assert!(!svg.contains("&quot;two&quot;"), "{svg}");
}

/// The reason goes where it stays and can be copied.
#[test]
fn an_export_that_fails_says_why_on_its_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gone").join("people.svg");
    let mut app = graph_app(json!({"name": "Ada"}));
    export_to(&mut app, path.clone(), "svg");
    let banner = app.tabs[0].parse_error_banner.take().expect("a reason");
    assert!(banner.contains(&path.display().to_string()), "{banner}");
    assert!(app.status_message.is_none());
}

#[test]
fn a_picture_too_large_for_a_png_is_refused_before_any_work() {
    let doc = json!((0..5_000).map(|i| json!({"id": i})).collect::<Vec<_>>());
    let mut tab = graph_tab(doc);
    draw(
        &mut tab,
        &egui::Context::default(),
        vec![],
        false,
        usize::MAX,
    );
    let refused = |ext| {
        let path = std::path::PathBuf::from("never-written");
        start_export(tab.id, graph(&tab), ThemeMode::Light, ext, path).err()
    };
    assert_eq!(refused("png"), Some(t("graph.png_too_large")));
}
