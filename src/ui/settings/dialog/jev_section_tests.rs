//! The Classify with Jev section follows whoever answers: TypeSafe, or the
//! user's own server once an address is typed.

use super::*;
use crate::ui::settings::AppSettings;

fn opened(server: &str) -> SettingsDialog {
    let mut settings = AppSettings::default();
    settings.jev.server = server.into();
    let mut dialog = SettingsDialog::default();
    dialog.open(&settings);
    dialog
}

/// Texts painted by the section, with where they sit.
fn frame(
    dialog: &mut SettingsDialog,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| dialog.jev_section_body(ui));
    output.textures_delta.clear();
    let mut out = Vec::new();
    output.shapes.iter().for_each(|s| walk(&s.shape, &mut out));
    out
}

fn click(dialog: &mut SettingsDialog, ctx: &egui::Context, text: &str) {
    let texts = frame(dialog, ctx, vec![]);
    let pos = texts
        .iter()
        .find(|(t, _)| t.contains(text))
        .unwrap_or_else(|| panic!("no {text}: {texts:?}"))
        .1
        .center();
    for pressed in [true, false] {
        frame(
            dialog,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

fn has(texts: &[(String, egui::Rect)], needle: &str) -> bool {
    texts.iter().any(|(t, _)| t.contains(needle))
}

/// The switch is TypeSafe's. With an own server it can neither be needed nor
/// be ticked by the way.
#[test]
fn the_typesafe_switch_is_out_of_reach_with_an_own_server() {
    let ctx = egui::Context::default();
    let mut dialog = opened("");
    frame(&mut dialog, &ctx, vec![]);
    click(&mut dialog, &ctx, "Allow sending data to TypeSafe AI");
    assert!(dialog.draft.jev.enabled, "the click lands");

    let ctx = egui::Context::default();
    let mut dialog = opened("http://localhost:8000");
    frame(&mut dialog, &ctx, vec![]);
    click(&mut dialog, &ctx, "Allow sending data to TypeSafe AI");
    assert!(!dialog.draft.jev.enabled);
}

/// A key typed for one server must not be stored for the other.
#[test]
fn typing_an_address_drops_the_half_typed_key() {
    let ctx = egui::Context::default();
    let mut dialog = opened("");
    frame(&mut dialog, &ctx, vec![]);
    dialog.jev.key_buf = "sk-typesafe".into();
    dialog.jev.clear_confirm = true;
    // The field's hint is what an empty field shows.
    click(&mut dialog, &ctx, "http://localhost:8000");
    frame(
        &mut dialog,
        &ctx,
        vec![egui::Event::Text("http://127.0.0.1:9".into())],
    );
    assert_eq!(dialog.draft.jev.server, "http://127.0.0.1:9");
    assert_eq!(dialog.jev.key_buf, "");
    assert!(!dialog.jev.clear_confirm);
    let texts = frame(&mut dialog, &ctx, vec![]);
    assert!(has(&texts, "127.0.0.1:9"), "{texts:?}");
    assert!(!has(&texts, "United States"), "{texts:?}");
}

fn refreshed(dialog: &mut SettingsDialog, models: &[&str]) {
    let models = models.iter().map(|m| m.to_string()).collect();
    dialog.jev.fetching = Some(Arc::new(Mutex::new(Some(Ok(models)))));
    frame(dialog, &egui::Context::default(), vec![]);
}

#[test]
fn refresh_fills_in_the_only_model_and_never_picks_among_several() {
    let mut dialog = opened("http://localhost:8000");
    refreshed(&mut dialog, &["kev-4b"]);
    assert_eq!(dialog.draft.jev.server_model, "kev-4b");
    assert_eq!(dialog.draft.jev.model, jev::DEFAULT_MODEL, "left alone");

    let mut dialog = opened("http://localhost:8000");
    refreshed(&mut dialog, &["kev-4b", "kev-0.8b"]);
    assert_eq!(dialog.draft.jev.server_model, "");
    assert_eq!(dialog.jev.models.len(), 2);

    let mut dialog = opened("");
    refreshed(&mut dialog, &["jev-preview"]);
    assert_eq!(dialog.draft.jev.model, jev::DEFAULT_MODEL);
    assert_eq!(dialog.draft.jev.server_model, "");
}
