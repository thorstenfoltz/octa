//! Two libraries over one folder: Run asks first; Run anyway runs, Cancel
//! runs nothing. The Don't ask again tick is not clicked here: it saves the
//! settings, which would overwrite the developer's real `settings.toml`.

use super::render_same_source_confirm;
use crate::app::state::OctaApp;
use octa::sql::library::{Library, LibrarySource};
use octa::ui::settings::{AppSettings, IconVariant};

fn frame(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(1200.0, 900.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| render_same_source_confirm(app, ui.ctx()));
    out.textures_delta.clear();
    out.shapes
}

fn painted_at(shapes: &[egui::epaint::ClippedShape], want: &str) -> Option<egui::Pos2> {
    fn walk(s: &egui::Shape, want: &str) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == want => {
                Some(t.visual_bounding_rect().center())
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, want)),
            _ => None,
        }
    }
    shapes.iter().find_map(|c| walk(&c.shape, want))
}

fn click(ctx: &egui::Context, app: &mut OctaApp, label: &str) {
    frame(ctx, app, vec![]);
    let shapes = frame(ctx, app, vec![]);
    let pos = painted_at(&shapes, label).unwrap_or_else(|| panic!("{label} not painted"));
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

/// An app with libraries `one` and `two` over the same folder, the button on.
fn app_with_two_libraries(dir: &std::path::Path) -> OctaApp {
    std::fs::write(dir.join("t.csv"), "x\n1\n").unwrap();
    let lib = |name: &str| {
        Library::new(
            name,
            LibrarySource::Local {
                path: dir.to_path_buf(),
                table: None,
            },
        )
    };
    let settings = AppSettings {
        libraries: vec![lib("one"), lib("two")],
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, IconVariant::Rose);
    app.tabs[0].sql_workspace = octa::sql::SqlWorkspace::new().ok();
    app.tabs[0].set_sql_libraries(true);
    app
}

#[test]
fn a_query_on_two_libraries_of_one_source_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_two_libraries(dir.path());
    app.start_sql_job(0, Some("SELECT * FROM one.t, two.t".into()));
    assert!(
        app.tabs[0].sql_job.is_none(),
        "nothing runs before the answer"
    );
    let p = app.pending_same_source.as_ref().expect("the question");
    assert_eq!(p.groups[0].libraries, ["one", "two"]);
}

#[test]
fn run_anyway_runs_the_query() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_two_libraries(dir.path());
    app.start_sql_job(0, Some("SELECT * FROM one.t, two.t".into()));
    let ctx = egui::Context::default();
    click(&ctx, &mut app, &octa::i18n::t("library.same_run"));
    assert!(app.pending_same_source.is_none());
    assert!(app.tabs[0].sql_job.is_some(), "Run anyway starts the job");
}

#[test]
fn cancel_runs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_two_libraries(dir.path());
    app.start_sql_job(0, Some("SELECT * FROM one.t, two.t".into()));
    let ctx = egui::Context::default();
    click(&ctx, &mut app, &octa::i18n::t("common.cancel"));
    assert!(app.pending_same_source.is_none());
    assert!(app.tabs[0].sql_job.is_none());
}

#[test]
fn with_the_setting_off_it_runs_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_two_libraries(dir.path());
    app.settings.confirm_same_source_libraries = false;
    app.start_sql_job(0, Some("SELECT * FROM one.t, two.t".into()));
    assert!(app.pending_same_source.is_none());
    assert!(app.tabs[0].sql_job.is_some());
}
