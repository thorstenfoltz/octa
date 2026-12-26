use super::*;

/// One frame of both copy windows, on a screen wide enough for their buttons.
pub(crate) fn frame(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 1000.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        app.poll_cancelled_copies(ui.ctx());
        super::super::db_copy::render_db_copy_dialog(app, ui.ctx());
        super::super::cloud_transfer::render_cloud_transfer_dialog(app, ui.ctx());
    });
    out.textures_delta.clear();
    out.shapes
}

/// Where `want` is written: the text itself, else one starting with it.
pub(crate) fn seen(shapes: &[egui::epaint::ClippedShape], want: &str) -> Option<egui::Pos2> {
    fn walk(s: &egui::Shape, fits: &dyn Fn(&str) -> bool) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if fits(t.galley.text()) => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, fits)),
            _ => None,
        }
    }
    let find = |fits: &dyn Fn(&str) -> bool| shapes.iter().find_map(|s| walk(&s.shape, fits));
    find(&|t| t == want).or_else(|| find(&|t| t.starts_with(want)))
}

/// Click what is labelled `want`, as a person does.
pub(crate) fn click(ctx: &egui::Context, app: &mut OctaApp, want: &str) {
    frame(ctx, app, vec![]);
    let shapes = frame(ctx, app, vec![]);
    let pos = seen(&shapes, want).unwrap_or_else(|| panic!("no {want:?} on the screen"));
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

fn settings(gb: usize, rows: usize) -> AppSettings {
    AppSettings {
        ask_copy_gb: gb,
        ask_copy_rows: rows,
        ..Default::default()
    }
}

#[test]
fn only_a_large_or_overwriting_cloud_copy_asks() {
    let small = TransferPlan {
        objects: 3,
        bytes: GB,
        ..Default::default()
    };
    let s = settings(1, 0);
    assert!(!asks_files(&small, &s));
    let with = |f: fn(&mut TransferPlan)| {
        let mut p = small.clone();
        f(&mut p);
        asks_files(&p, &s)
    };
    assert!(with(|p| p.bytes += 1));
    assert!(with(|p| p.replaced = 1));
    assert!(with(|p| p.unchecked = true));
    assert!(!with(|p| p.skipped = 9));
    assert!(asks_files(&small, &settings(0, 0)), "0 asks every time");
}

#[test]
fn only_a_large_unknown_or_replacing_table_copy_asks() {
    let rows = |rows| {
        SourceSize::Rows(Some(RowCount {
            rows,
            estimate: true,
        }))
    };
    let plan = |size, replaces: Option<&str>| TablePlan {
        size,
        replaces: replaces.map(str::to_string),
        billed: false,
    };
    let s = settings(1, 100);
    assert!(!asks_table(&plan(rows(100), None), &s));
    assert!(asks_table(&plan(rows(101), None), &s));
    assert!(asks_table(&plan(rows(1), Some("s.t")), &s));
    assert!(asks_table(&plan(SourceSize::Rows(None), None), &s));
    assert!(!asks_table(&plan(SourceSize::File(Some(GB)), None), &s));
    assert!(asks_table(&plan(SourceSize::File(Some(GB + 1)), None), &s));
    assert!(asks_table(&plan(rows(0), None), &settings(1, 0)));
}
