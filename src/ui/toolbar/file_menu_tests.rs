//! File -> Recent files, driven by real clicks: the cross and Clear list. A
//! right-click menu shipped here dead for months (egui keeps one popup open
//! per window, so it closed the menu it opened in); these two replace it.

use super::*;

const FILES: [&str; 2] = ["/data/a.csv", "/data/b.csv"];

/// One frame of a menu holding Recent files: what it asked for and what it
/// painted.
fn frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> (ToolbarAction, Vec<egui::epaint::ClippedShape>) {
    let files: Vec<String> = FILES.iter().map(|s| s.to_string()).collect();
    let mut action = ToolbarAction::default();
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(900.0, 500.0),
        )),
        ..Default::default()
    };
    let mut full = ctx.run_ui(input, |ui| {
        ui.menu_button("File", |ui| recent_files_menu(ui, &files, &mut action));
    });
    full.textures_delta.clear();
    (action, full.shapes)
}

/// The centre of the painted text `label`, if it is on screen.
fn text_at(shapes: &[egui::epaint::ClippedShape], label: &str) -> Option<egui::Pos2> {
    shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() / 2.0),
        _ => None,
    })
}

/// The centre of the painted cross on the row at `y`.
fn cross_at(shapes: &[egui::epaint::ClippedShape], y: f32) -> Option<egui::Pos2> {
    shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::LineSegment { points: [a, b], .. } => {
            let mid = egui::pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            ((mid.y - y).abs() < 6.0).then_some(mid)
        }
        _ => None,
    })
}

fn click(
    ctx: &egui::Context,
    at: egui::Pos2,
    button: egui::PointerButton,
) -> (ToolbarAction, Vec<egui::epaint::ClippedShape>) {
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, vec![egui::Event::PointerMoved(at)]);
    frame(ctx, vec![press(true)]);
    frame(ctx, vec![press(false)])
}

/// Open File, then hover Recent files until its list shows.
fn open_recent(ctx: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    frame(ctx, vec![]);
    let (_, shapes) = frame(ctx, vec![]);
    let file = text_at(&shapes, "File").expect("the File button");
    click(ctx, file, egui::PointerButton::Primary);
    // A popup's first frame only measures it.
    let (_, shapes) = frame(ctx, vec![]);
    let recent =
        text_at(&shapes, &crate::i18n::t("menu.recent_files")).expect("the Recent files entry");
    let mut shapes = shapes;
    for _ in 0..6 {
        shapes = frame(ctx, vec![egui::Event::PointerMoved(recent)]).1;
    }
    assert!(text_at(&shapes, "a.csv").is_some(), "the list did not open");
    shapes
}

#[test]
fn the_cross_takes_a_file_off_and_the_menu_stays_open() {
    let ctx = egui::Context::default();
    let shapes = open_recent(&ctx);
    let row = text_at(&shapes, "a.csv").unwrap();
    let cross = cross_at(&shapes, row.y).expect("a cross on the row");
    assert!(cross.x > row.x, "the cross sits right of the name");
    let (action, _) = click(&ctx, cross, egui::PointerButton::Primary);
    assert_eq!(action.remove_recent.as_deref(), Some(FILES[0]));
    assert!(
        action.open_recent.is_none(),
        "the cross must not open the file"
    );
    let (_, shapes) = frame(&ctx, vec![]);
    assert!(
        text_at(&shapes, "b.csv").is_some(),
        "a removal must leave the list open for the next one"
    );
}

#[test]
fn clear_list_empties_it() {
    let ctx = egui::Context::default();
    let shapes = open_recent(&ctx);
    let at = text_at(&shapes, &crate::i18n::t("file_menu.clear_recent")).expect("Clear list");
    let (action, _) = click(&ctx, at, egui::PointerButton::Primary);
    assert!(action.clear_recent);
}

#[test]
fn picking_a_file_opens_it() {
    let ctx = egui::Context::default();
    let shapes = open_recent(&ctx);
    let at = text_at(&shapes, "a.csv").unwrap();
    let (action, _) = click(&ctx, at, egui::PointerButton::Primary);
    assert_eq!(action.open_recent.as_deref(), Some(FILES[0]));
    assert!(action.remove_recent.is_none());
}
