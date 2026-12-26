//! The window shows what it was told, without asking anybody: the answers
//! are put in by hand.

use super::*;

fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

fn answer(a: Option<Result<&str, &str>>) -> Answer {
    Arc::new(Mutex::new(
        a.map(|r| r.map(str::to_string).map_err(str::to_string)),
    ))
}

/// Every text painted, with where it sits, and the copied text if any.
fn frame(
    app: &mut OctaApp,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> (Vec<(String, egui::Rect)>, Option<String>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| render_my_address_dialog(app, ui.ctx()));
    output.textures_delta.clear();
    let copied = output
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(s) => Some(s.clone()),
            _ => None,
        });
    let mut texts = Vec::new();
    for s in &output.shapes {
        if let egui::Shape::Text(t) = &s.shape {
            texts.push((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            ));
        }
    }
    (texts, copied)
}

#[test]
fn every_address_shows_and_a_missing_one_says_so() {
    let mut app = app();
    app.my_address = Some(MyAddressState {
        internet: [answer(Some(Ok("203.0.113.7"))), answer(None)],
        local: [Some("192.168.1.20".into()), None],
    });
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let (texts, _) = frame(&mut app, &ctx, vec![]);
    let has = |s: &str| texts.iter().any(|(t, _)| t == s);
    assert!(has("203.0.113.7"), "{texts:?}");
    assert!(has("192.168.1.20"), "{texts:?}");
    assert!(has(&t("my_address.asking")), "IPv6 is still being asked");
    assert!(has(&t("my_address.none")), "no local IPv6");
}

#[test]
fn copy_puts_the_address_on_the_clipboard_and_close_closes() {
    let mut app = app();
    app.my_address = Some(MyAddressState {
        internet: [
            answer(Some(Ok("203.0.113.7"))),
            answer(Some(Err("no route"))),
        ],
        local: [None, None],
    });
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let (texts, _) = frame(&mut app, &ctx, vec![]);
    let at = |s: &str| {
        texts
            .iter()
            .find(|(t, _)| t == s)
            .map(|(_, r)| r.center())
            .unwrap_or_else(|| panic!("{s} not drawn: {texts:?}"))
    };
    // The first Copy button is on the IPv4 row.
    let ip = at("203.0.113.7");
    let copy = texts
        .iter()
        .filter(|(t, _)| *t == t_copy())
        .map(|(_, r)| r.center())
        .find(|p| (p.y - ip.y).abs() < 6.0)
        .expect("a Copy button on the address's row");
    let click = |p: egui::Pos2| {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    let (_, copied) = frame(&mut app, &ctx, click(copy));
    assert_eq!(copied.as_deref(), Some("203.0.113.7"));
    let (texts, _) = frame(&mut app, &ctx, vec![]);
    let close = texts
        .iter()
        .find(|(s, _)| *s == t("common.close"))
        .map(|(_, r)| r.center())
        .expect("Close drawn");
    frame(&mut app, &ctx, click(close));
    assert!(app.my_address.is_none(), "Close closes the window");
}

fn t_copy() -> String {
    t("my_address.copy")
}

/// "None" only without such a connection; a lookup that failed says so and
/// shows its reason.
#[test]
fn a_failed_lookup_is_not_a_missing_address() {
    let mut app = app();
    app.my_address = Some(MyAddressState {
        internet: [answer(Some(Err("timeout"))), answer(Some(Err("no route")))],
        local: [Some("192.168.1.20".into()), None],
    });
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let (texts, _) = frame(&mut app, &ctx, vec![]);
    let count = |s: &str| texts.iter().filter(|(t, _)| t == s).count();
    assert_eq!(count(&t("my_address.failed")), 1, "{texts:?}");
    assert_eq!(count("IPv4\ntimeout"), 1, "{texts:?}");
    assert_eq!(count(&t("my_address.none")), 2, "IPv6, internet and local");
    assert!(!texts.iter().any(|(t, _)| t.contains("no route")));
}
