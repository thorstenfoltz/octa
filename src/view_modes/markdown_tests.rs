use super::*;

fn run(text: &str, link: Option<&str>) -> (String, RunStyle) {
    (
        text.to_string(),
        RunStyle {
            link: link.map(|s| s.to_string()),
            ..Default::default()
        },
    )
}

#[test]
fn link_spans_finds_char_ranges() {
    // "foo " | "bar"(link) | " baz"  ->  link covers chars 4..7.
    let runs = vec![
        run("foo ", None),
        run("bar", Some("https://example.com")),
        run(" baz", None),
    ];
    let spans = link_spans(&runs);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].0, 4..7);
    assert_eq!(spans[0].1, "https://example.com");
}

#[test]
fn link_spans_empty_when_no_links() {
    let runs = vec![run("plain text", None)];
    assert!(link_spans(&runs).is_empty());
}

/// The preview follows a wide window: a table spreads across it instead of
/// stopping at a fixed reading width and wrapping its cells (it was capped at
/// 900 pt).
#[test]
fn the_preview_and_its_tables_grow_with_the_window() {
    let mut tab = crate::app::state::TabState::new(octa::data::SearchMode::Plain);
    tab.raw_content = Some("| a | b |\n|---|---|\n| one | two |\n".to_string());
    tab.markdown_layout = MarkdownLayout::Preview;
    let ctx = egui::Context::default();
    use octa::ui::theme::{BodyFont, FontSettings, ThemeMode, apply_theme};
    let font = FontSettings {
        size: 14.0,
        body: BodyFont::Proportional,
        custom_path: None,
    };
    apply_theme(&ctx, ThemeMode::Light, font);
    let mut right = 0.0_f32;
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(2000.0, 800.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| render_markdown_view(ui, &mut tab, false, 4));
        out.textures_delta.clear();
        right = out
            .shapes
            .iter()
            .map(|c| c.shape.visual_bounding_rect())
            .filter(|r| r.is_finite())
            .map(|r| r.max.x)
            .fold(0.0, f32::max);
    }
    assert!(right > 1500.0, "the table stops at x = {right}");
}

/// One frame of the bare renderer, returning what was painted.
fn painted(ctx: &egui::Context, source: &str) -> Vec<egui::epaint::ClippedShape> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(900.0, 800.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| render_pulldown(ui, source, None));
    out.textures_delta.clear();
    out.shapes
}

fn texts(shapes: &[egui::epaint::ClippedShape]) -> String {
    let mut all = String::new();
    for s in shapes {
        if let egui::Shape::Text(t) = &s.shape {
            all.push_str(t.galley.text());
            all.push('\n');
        }
    }
    all
}

/// A mermaid block is a picture, not its source; any other code block and a
/// block the renderer cannot draw stay text.
#[test]
fn a_mermaid_block_is_drawn_as_a_diagram() {
    let ctx = egui::Context::default();
    let diagram = "before\n\n```mermaid\nflowchart TD\n  Alpha --> Beta\n```\n\nafter\n";
    let mut shapes = Vec::new();
    for _ in 0..2 {
        shapes = painted(&ctx, diagram);
    }
    let shown = texts(&shapes);
    assert!(
        shown.contains("before") && shown.contains("after"),
        "{shown}"
    );
    assert!(!shown.contains("Alpha"), "the source is shown: {shown}");
    let pictures = shapes
        .iter()
        .filter(|s| !matches!(s.shape, egui::Shape::Text(_) | egui::Shape::Mesh(_)))
        .filter(|s| s.shape.texture_id() != egui::TextureId::default())
        .count();
    assert_eq!(pictures, 1, "one diagram is painted");

    let code = "```rust\nflowchart TD\n  Alpha --> Beta\n```\n";
    assert!(texts(&painted(&ctx, code)).contains("Alpha"));

    let broken = "```mermaid\nnothing to draw here\n```\n";
    let shown = texts(&painted(&ctx, broken));
    assert!(shown.contains("nothing to draw here"), "{shown}");
    assert!(
        shown.contains(&octa::i18n::t("view.mermaid_failed")),
        "{shown}"
    );
}

/// Press and release at `at`, a frame each, and what the frames put on the
/// clipboard.
fn click_and_collect(
    ctx: &egui::Context,
    at: egui::Pos2,
    draw: &mut dyn FnMut(&mut egui::Ui),
) -> Vec<String> {
    let mut copied = Vec::new();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
    ] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| draw(ui));
        out.textures_delta.clear();
        for c in out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = c {
                copied.push(text);
            }
        }
    }
    copied
}

/// Where the labels reading `label` were painted, top to bottom.
fn centres_of(shapes: &[egui::epaint::ClippedShape], label: &str) -> Vec<egui::Pos2> {
    shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .collect()
}

/// Each block's button copies that block's code and nothing around it.
#[test]
fn the_copy_button_of_a_code_block_copies_its_code_alone() {
    let ctx = egui::Context::default();
    let source = "Run this:\n\n```sql\nSELECT 1\nUNION ALL\nSELECT 2\n```\n\nor this\n\n\
                  ```\nls -l\n```\n\nagain\n\n```\nls -l\n```\n";
    painted(&ctx, source);
    let shapes = painted(&ctx, source);
    assert!(texts(&shapes).contains("sql"), "the language is named");
    let buttons = centres_of(&shapes, &octa::i18n::t("chat.copy"));
    assert_eq!(buttons.len(), 3, "one per block");
    let mut draw = |ui: &mut egui::Ui| render_pulldown(ui, source, None);
    assert_eq!(
        click_and_collect(&ctx, buttons[0], &mut draw),
        ["SELECT 1\nUNION ALL\nSELECT 2"]
    );
    assert_eq!(click_and_collect(&ctx, buttons[1], &mut draw), ["ls -l"]);
    // Only the block that was copied says so, although the next one holds
    // the same code.
    let copied = centres_of(&painted(&ctx, source), &octa::i18n::t("view.code_copied"));
    assert!(
        copied.iter().any(|c| (c.y - buttons[1].y).abs() < 4.0)
            && !copied.iter().any(|c| (c.y - buttons[2].y).abs() < 4.0),
        "{copied:?} {buttons:?}"
    );
}

/// In the Assistant, characters the fonts lack are swapped on screen. The
/// button still hands out what the model wrote.
#[test]
fn the_copy_button_in_the_assistant_copies_what_the_model_wrote() {
    let ctx = egui::Context::default();
    let code = "SELECT * FROM t WHERE name = 'A \u{2013} \u{201c}B\u{201d}'";
    let reply =
        format!("Here \u{2192} it is\n\n\u{2022} one\n\u{2022} two\n\n```sql\n{code}\n```\n");
    let mut draw = |ui: &mut egui::Ui| {
        crate::app::chat_panel::helpers::bubble(ui, "Assistant".into(), &reply, false, true)
    };
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 800.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| draw(ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let shown = texts(&shapes);
    assert!(shown.contains("Here -> it is"), "prose is swapped: {shown}");
    assert!(shown.contains("'A - \"B\"'"), "so is drawn code: {shown}");
    assert!(
        shown.lines().any(|l| l == "one") && shown.lines().any(|l| l == "two"),
        "typographic bullets are still a list: {shown}"
    );
    let buttons = centres_of(&shapes, &octa::i18n::t("chat.copy"));
    assert_eq!(buttons.len(), 1);
    assert_eq!(click_and_collect(&ctx, buttons[0], &mut draw), [code]);
}

/// A long first line wraps before the button instead of running under it.
#[test]
fn the_code_never_runs_under_its_copy_button() {
    let ctx = egui::Context::default();
    let source = format!("```\n{}\n```\n", "word ".repeat(200));
    painted(&ctx, &source);
    let shapes = painted(&ctx, &source);
    let button = centres_of(&shapes, &octa::i18n::t("chat.copy"))[0];
    let code_right = shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with("word") => {
                Some(t.visual_bounding_rect().right())
            }
            _ => None,
        })
        .fold(0.0, f32::max);
    assert!(
        code_right > 400.0 && code_right < button.x - 8.0,
        "{code_right} {button:?}"
    );
}

/// The button floats: what follows a tall block still comes below all of it.
#[test]
fn text_after_a_code_block_is_drawn_below_it() {
    let ctx = egui::Context::default();
    let source = "```\nfirst\nsecond\nthird\nfourth\nlast\n```\n\nafter\n";
    painted(&ctx, source);
    let shapes = painted(&ctx, source);
    let rect_of = |start: &str| {
        shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with(start) => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap()
    };
    let (code, after) = (rect_of("first"), rect_of("after"));
    assert!(after.top() > code.bottom(), "{after:?} over {code:?}");
}
