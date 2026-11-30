//! The question window answers the turn waiting on it: Allow lets the call
//! through and is kept for the chat, Don't allow and Escape refuse.

use super::render_assistant_consent;
use crate::app::state::OctaApp;
use crate::mcp::tools::consent::{ConsentGate, ConsentTarget};
use octa::ui::settings::{AppSettings, ConsentKind, IconVariant};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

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
    let mut out = ctx.run_ui(input, |ui| render_assistant_consent(app, ui.ctx()));
    out.textures_delta.clear();
    out.shapes
}

fn painted(shapes: &[egui::epaint::ClippedShape], want: &str) -> Option<egui::Pos2> {
    fn walk(s: &egui::Shape, want: &str) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text().contains(want) => {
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
    let pos = painted(&shapes, label).unwrap_or_else(|| panic!("{label} not painted"));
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

/// An app with a turn waiting on the question about connection "Shop".
fn asking() -> (OctaApp, std::thread::JoinHandle<anyhow::Result<()>>) {
    let app = OctaApp::new(vec![], AppSettings::default(), IconVariant::Rose);
    let gate = ConsentGate::new(
        app.chat.consent.clone(),
        [],
        Arc::new(AtomicBool::new(false)),
        Arc::new(|| {}),
    );
    gate.set_call("query_db", "{\"sql\": \"select 1\"}");
    let target = ConsentTarget {
        kind: ConsentKind::Database,
        id: "db-1".into(),
        name: "Shop".into(),
        detail: "PostgreSQL, db.example.com".into(),
    };
    let worker = std::thread::spawn(move || gate.check(target));
    let start = std::time::Instant::now();
    while app.chat.consent.pending().is_none() {
        assert!(start.elapsed().as_secs() < 5, "no question was posted");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    (app, worker)
}

#[test]
fn the_window_names_the_connection_and_the_call() {
    let (mut app, _worker) = asking();
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, vec![]);
    let shapes = frame(&ctx, &mut app, vec![]);
    assert!(painted(&shapes, "Shop (PostgreSQL, db.example.com)").is_some());
    assert!(painted(&shapes, "query_db").is_some());
    assert!(painted(&shapes, "select 1").is_some());
    app.chat.consent.close();
}

#[test]
fn allow_lets_the_call_through_for_the_chat() {
    let (mut app, worker) = asking();
    let ctx = egui::Context::default();
    click(&ctx, &mut app, &octa::i18n::t("consent.allow"));
    worker.join().unwrap().unwrap();
    assert!(app.chat.consent.pending().is_none());
    assert!(
        app.chat
            .consent
            .is_allowed(&ConsentKind::Database.key("db-1"))
    );
}

#[test]
fn dont_allow_refuses() {
    let (mut app, worker) = asking();
    let ctx = egui::Context::default();
    click(&ctx, &mut app, &octa::i18n::t("consent.refuse"));
    let e = worker.join().unwrap().unwrap_err();
    assert!(format!("{e:#}").contains("did not allow"), "{e:#}");
    assert!(
        !app.chat
            .consent
            .is_allowed(&ConsentKind::Database.key("db-1"))
    );
}

#[test]
fn escape_refuses() {
    let (mut app, worker) = asking();
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, vec![]);
    let esc = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    };
    frame(&ctx, &mut app, vec![esc]);
    assert!(worker.join().unwrap().is_err());
}
