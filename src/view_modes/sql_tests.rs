//! Unit tests for [`sql`](sql). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;
use crate::ui::settings::SqlPanelPosition;
use octa::data::num_format::SeparatorStyle;

#[test]
fn prefix_picks_up_word_before_cursor() {
    let s = "SELECT na";
    let (start, pfx) = current_prefix_at(s, s.len());
    assert_eq!(pfx, "na");
    assert_eq!(start, 7);
}

#[test]
fn prefix_is_empty_after_whitespace() {
    let s = "SELECT ";
    let (start, pfx) = current_prefix_at(s, s.len());
    assert_eq!(pfx, "");
    assert_eq!(start, s.len());
}

#[test]
fn prefix_takes_non_ascii_letters() {
    // `Gr\u{f6}` used to stop at the umlaut and offer nothing for `Gr\u{f6}\u{df}e`.
    let s = "SELECT Gr\u{f6}";
    let (start, pfx) = current_prefix_at(s, s.len());
    assert_eq!(pfx, "Gr\u{f6}");
    assert_eq!(start, 7);
    // A cursor inside a multi-byte char must not panic.
    let (_, pfx) = current_prefix_at(s, s.len() - 1);
    assert_eq!(pfx, "Gr");
}

#[test]
fn suggestions_match_columns_and_keywords() {
    let cols = vec!["name".to_string(), "age".to_string()];
    let out = collect_suggestions("n", &cols, SQL_KEYWORDS, 8);
    assert!(out.contains(&"name".to_string()));
    assert!(out.contains(&"NOT".to_string()));
}

/// The user's rule, 2026-11-29: `se` finds what contains it, not only what
/// starts with it. The names that start with it still come first.
#[test]
fn suggestions_match_inside_a_name_after_the_ones_that_start_with_it() {
    let cols = vec![
        "house".to_string(),
        "user_id".to_string(),
        "Session".to_string(),
        "age".to_string(),
    ];
    let out = collect_suggestions("se", &cols, SQL_KEYWORDS, 50);
    let at = |name: &str| out.iter().position(|s| s == name);
    assert_eq!(at("age"), None);
    let starts = [at("Session"), at("SELECT")].map(Option::unwrap);
    let inside = [at("house"), at("user_id"), at("CASE")].map(Option::unwrap);
    assert!(
        starts.iter().all(|s| inside.iter().all(|i| s < i)),
        "{out:?}"
    );
}

#[test]
fn suggestions_respect_limit() {
    let cols: Vec<String> = (0..20).map(|i| format!("col_{i}")).collect();
    let out = collect_suggestions("col", &cols, SQL_KEYWORDS, 5);
    assert_eq!(out.len(), 5);
}

#[test]
fn empty_prefix_yields_no_suggestions() {
    let cols = vec!["name".to_string()];
    let out = collect_suggestions("", &cols, SQL_KEYWORDS, 8);
    assert!(out.is_empty());
}

/// Milliseconds up to a second, then seconds. Both are SI symbols, so the
/// line stays readable in every locale without a key.
#[test]
fn durations_switch_unit_at_one_second() {
    assert_eq!(format_duration(0), "0 ms");
    assert_eq!(format_duration(999), "999 ms");
    assert_eq!(format_duration(1000), "1.0 s");
    assert_eq!(format_duration(90_500), "90.5 s");
}

/// The Ask box takes the width its own row leaves it. A narrow dock leaves
/// less than the controls beside it need, and an unclamped subtraction would
/// hand `TextEdit::desired_width` a negative number.
#[test]
fn the_ask_box_never_asks_for_a_negative_width() {
    assert_eq!(ask_box_width(800.0, true), 440.0);
    assert_eq!(ask_box_width(900.0, false), 640.0, "capped, not endless");
    assert_eq!(
        ask_box_width(180.0, true),
        160.0,
        "narrow dock, still positive"
    );
    assert_eq!(ask_box_width(0.0, false), 160.0);
}

/// The Ask row lands on one centre line: box, Ask button and the model
/// picker. Measured, because every earlier attempt at this row was judged by
/// eye and shipped staggered - egui centres each widget against the row
/// height known when *that* widget is added, and the three had three
/// different heights (box 9.5, button 13.5, combo 18.0 under Octa's
/// `button_padding`, against egui's default of 1px where they happen to
/// agree). The row is therefore a `control_line`, which pins
/// `interact_size.y` to the button height, and the box gets the button's
/// vertical padding as its margin; this test drives the same sequence headlessly and fails on any
/// drift, including an egui upgrade that changes the layout rules.
#[test]
fn the_ask_row_shares_one_centre_line() {
    for rows in [1usize, 3] {
        let ctx = egui::Context::default();
        let mut buf = String::new();
        let mut profile = "local".to_string();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, 400.0),
            )),
            ..Default::default()
        };
        let mut centres: Vec<(&str, f32)> = Vec::new();
        // The font atlas built by the first pass has to be taken, or dropping
        // the output panics ("Dropped TexturesDelta with 1 unapplied deltas").
        let mut out = ctx.run_ui(input, |ui| {
            // A theme's padding, not egui's default: the defect only shows
            // with a button taller than a one-line text box.
            ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
            octa::ui::control_row::control_line(ui, |ui| {
                let pad = ui.spacing().button_padding.y.round() as i8;
                let box_resp = ui.add(
                    egui::TextEdit::multiline(&mut buf)
                        .desired_rows(rows)
                        .margin(egui::Margin::symmetric(4, pad))
                        .desired_width(ask_box_width(ui.available_width(), true)),
                );
                let button = ui.button("Ask");
                let combo = egui::ComboBox::from_id_salt("sql_ask_profile")
                    .width(130.0)
                    .selected_text(profile.clone())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut profile, "remote".to_string(), "remote");
                    })
                    .response;
                centres.push(("box", box_resp.rect.center().y));
                centres.push(("button", button.rect.center().y));
                centres.push(("combo", combo.rect.center().y));
            });
        });
        out.textures_delta.clear();
        let base = centres[0].1;
        for (what, y) in &centres {
            assert!(
                (y - base).abs() < 0.51,
                "{what} sits at {y}, not on the row's centre line {base} ({rows} rows): {centres:?}"
            );
        }
    }
}

/// Drive a real press-drag-release on a nested bottom pane's resize handle and
/// report the height it settles at.
///
/// `fill` picks whether the body claims the whole pane, which is the single
/// line the SQL result area gained: `egui::Panel` persists the rect its
/// *content* produced, not the size the drag asked for, so a body shorter than
/// the pane rewrites the pane back down to itself on the very next frame. That
/// is the "I drag the results bigger and it jumps back" report.
#[cfg(test)]
fn settled_pane_height(fill: bool) -> f32 {
    use std::cell::Cell;

    const SCREEN: f32 = 900.0;
    const START_H: f32 = 120.0;
    const DRAG_TO_Y: f32 = 600.0;

    let ctx = egui::Context::default();
    let height = Cell::new(0.0_f32);
    let handle_y = SCREEN - START_H;

    let modifiers = egui::Modifiers::default();
    let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    let at_handle = egui::pos2(400.0, handle_y);
    let at_target = egui::pos2(400.0, DRAG_TO_Y);

    // One frame per step: the resize widget is registered at the end of a
    // frame and read back on the next, so press and move cannot share one.
    let frames = [
        vec![egui::Event::PointerMoved(at_handle)],
        vec![egui::Event::PointerMoved(at_handle), press(at_handle, true)],
        vec![egui::Event::PointerMoved(at_target)],
        vec![press(at_target, false)],
        vec![],
        vec![],
    ];

    for events in frames {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(900.0, SCREEN),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let resp = egui::Panel::bottom("pane_under_test")
                .resizable(true)
                .default_size(START_H)
                .min_size(80.0)
                .show(ui, |ui| {
                    if fill {
                        ui.set_min_height(ui.available_height());
                    }
                    ui.label("a short body");
                });
            height.set(resp.response.rect.height());
        });
        out.textures_delta.clear();
    }
    height.get()
}

/// The fix: a pane whose body fills it keeps the height it was dragged to.
#[test]
fn a_filled_pane_keeps_the_height_it_was_dragged_to() {
    let h = settled_pane_height(true);
    assert!(
        (h - 300.0).abs() < 8.0,
        "dragged to ~300px, settled at {h}px"
    );
}

/// The bug, pinned so the reason for that one line cannot be forgotten: the
/// same drag on a pane whose body does not fill it collapses back to the body.
#[test]
fn an_unfilled_pane_snaps_back_to_its_content() {
    let h = settled_pane_height(false);
    assert!(h < 200.0, "expected the snap-back, settled at {h}px");
}

/// What one headless run of the real panel tells us: the heights the splitter
/// settled on, and whether any two panes ended up partially covering each
/// other on screen.
#[cfg(test)]
struct PanelRun {
    pane_heights: Vec<f32>,
    overlaps: Vec<(egui::Rect, egui::Rect)>,
}

/// Drive the real [`render_sql_view`] headlessly in one dock position, with
/// an optional drag on the handle between pane `handle` and the one below it.
///
/// This goes through the actual view, not a stand-in for it: three earlier
/// attempts at this layout were judged against a simplified copy of the chain
/// and passed while the panel itself was still drawing panes over each other.
#[cfg(test)]
fn run_sql_panel(
    panel_h: f32,
    workspace_open: bool,
    editor_lines: usize,
    position: SqlPanelPosition,
    drag: Option<(usize, f32)>,
) -> PanelRun {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = (0..editor_lines)
        .map(|i| format!("SELECT {i} FROM data"))
        .collect::<Vec<_>>()
        .join("\n");
    tab.sql_workspace_open = workspace_open;
    let splitter_id = std::cell::Cell::new(egui::Id::NULL);
    let mut painted: Vec<egui::epaint::ClippedShape> = Vec::new();

    let mut frame = |events: Vec<egui::Event>, painted: &mut Vec<_>| {
        let input = egui::RawInput {
            events,
            // Wide enough to keep the SQL toolbar on one row: this fixture tests
            // the splitter handles, not toolbar wrapping.
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1400.0, 700.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let body = |ui: &mut egui::Ui| {
                splitter_id.set(ui.id().with("sql_panes"));
                render_sql_view(
                    ui,
                    &mut tab,
                    SqlViewContext {
                        autocomplete_enabled: false,
                        default_row_limit: 1000,
                        partial_rows: None,
                        editor_font: octa::ui::settings::SqlEditorFont::SystemMonospace,
                        workspace_tables: &[],
                        workspace_libraries: &[],
                        inspector_selection: None,
                        inspector_entry: None,
                        history: &[],
                        server_running: false,
                        db_connections: Vec::new(),
                        cloud_connections: Vec::new(),
                        auto_registered: &[],
                        show_auto_register_notice: false,
                        chat_profile_available: false,
                        ask_profiles: Vec::new(),
                        ask_running: None,
                        ask_history: &[],
                        ask_sends_values: false,
                        extra_identifiers: &[],
                        thousands_separators: true,
                        number_style: SeparatorStyle::English,
                        highlight_max_bytes: 1024 * 1024,
                        mark_problems: false,
                    },
                );
            };
            match position {
                SqlPanelPosition::Bottom => egui::Panel::bottom("sql_panel_bottom"),
                SqlPanelPosition::Top => egui::Panel::top("sql_panel_top"),
                SqlPanelPosition::Left => egui::Panel::left("sql_panel_left"),
                SqlPanelPosition::Right => egui::Panel::right("sql_panel_right"),
            }
            .resizable(true)
            .default_size(panel_h)
            .min_size(140.0)
            .show(ui, body);
        });
        out.textures_delta.clear();
        *painted = out.shapes;
    };

    for _ in 0..3 {
        frame(Vec::new(), &mut painted);
    }
    if let Some((handle, dy)) = drag {
        // The handle registers itself, so its rect comes back off the context.
        let rect = ctx
            .read_response(splitter_id.get().with(handle))
            .expect("the splitter registers a handle between every two panes")
            .rect;
        let from = rect.center();
        let to = egui::pos2(from.x, from.y + dy);
        let modifiers = egui::Modifiers::default();
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        frame(vec![egui::Event::PointerMoved(from)], &mut painted);
        frame(
            vec![egui::Event::PointerMoved(from), press(from, true)],
            &mut painted,
        );
        frame(vec![egui::Event::PointerMoved(to)], &mut painted);
        frame(vec![press(to, false)], &mut painted);
        frame(Vec::new(), &mut painted);
    }

    // Two panes overlap on screen when two clip rects partially cover each
    // other. One nested inside another is an ordinary child `Ui`, not an
    // overlap; partial cover is exactly the defect.
    let mut clips: Vec<egui::Rect> = Vec::new();
    for cs in &painted {
        let r = cs.shape.visual_bounding_rect().intersect(cs.clip_rect);
        if r.is_negative() || r.height() <= 0.5 || r.width() <= 0.5 {
            continue;
        }
        if !clips.contains(&cs.clip_rect) {
            clips.push(cs.clip_rect);
        }
    }
    let mut overlaps = Vec::new();
    for (i, a) in clips.iter().enumerate() {
        for b in clips.iter().skip(i + 1) {
            if a.contains_rect(*b) || b.contains_rect(*a) {
                continue;
            }
            let over = a.intersect(*b);
            if !over.is_negative() && over.height() > 1.0 && over.width() > 1.0 {
                overlaps.push((*a, *b));
            }
        }
    }
    PanelRun {
        pane_heights: ctx
            .data(|d| d.get_temp::<Vec<f32>>(splitter_id.get()))
            .unwrap_or_default(),
        overlaps,
    }
}

/// The requirement, in every dock, at every height, with the workspace open
/// and closed, and after dragging each handle both ways: nothing is ever
/// drawn over anything else.
#[test]
fn no_two_sql_panes_ever_cover_each_other() {
    for position in [
        SqlPanelPosition::Bottom,
        SqlPanelPosition::Top,
        SqlPanelPosition::Left,
        SqlPanelPosition::Right,
    ] {
        for (h, workspace, lines) in [
            (600.0_f32, false, 3usize),
            (600.0, true, 3),
            (280.0, true, 20),
            (160.0, true, 40),
        ] {
            for drag in [None, Some((0, -400.0)), Some((0, 400.0))] {
                let run = run_sql_panel(h, workspace, lines, position, drag);
                assert!(
                    run.overlaps.is_empty(),
                    "{position:?} {h}px workspace={workspace} drag={drag:?}: \
                     {} panes cover each other, first {:?}",
                    run.overlaps.len(),
                    run.overlaps.first(),
                );
            }
        }
    }
}

/// Dragging a handle has to actually move the boundary. The layout this
/// replaced capped each split against what the one before it left, and with
/// the workspace section open that cap pinned the result pane: its handle
/// looked draggable and did nothing at all.
#[test]
fn every_sql_handle_moves_its_boundary() {
    for workspace in [false, true] {
        let panes = if workspace { 4 } else { 2 };
        for handle in 0..panes - 1 {
            let before = run_sql_panel(600.0, workspace, 3, SqlPanelPosition::Bottom, None);
            let after = run_sql_panel(
                600.0,
                workspace,
                3,
                SqlPanelPosition::Bottom,
                Some((handle, 70.0)),
            );
            assert_eq!(before.pane_heights.len(), panes);
            let grew = after.pane_heights[handle] - before.pane_heights[handle];
            let shrank = before.pane_heights[handle + 1] - after.pane_heights[handle + 1];
            assert!(
                grew > 50.0 && shrank > 50.0,
                "workspace={workspace} handle {handle}: {:?} -> {:?}",
                before.pane_heights,
                after.pane_heights
            );
            // Space moved between the two neighbours and nowhere else.
            assert!(
                (grew - shrank).abs() < 1.0,
                "workspace={workspace} handle {handle} leaked space: {:?} -> {:?}",
                before.pane_heights,
                after.pane_heights
            );
        }
    }
}

#[test]
fn line_comments_run_to_end_of_line_and_skip_strings() {
    let s = "SELECT 1 -- one\nSELECT '--x' -- two";
    let got: Vec<&str> = line_comment_ranges(s).into_iter().map(|r| &s[r]).collect();
    assert_eq!(got, vec!["-- one", "-- two"]);
    assert!(line_comment_ranges("SELECT 'it''s -- no'").is_empty());
}

/// One frame of the SQL view in a headless context, fed `events`.
fn editor_frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    tab: &mut crate::app::state::TabState,
) -> egui::FullOutput {
    editor_frame_wide(ctx, events, tab, 1000.0)
}

/// [`editor_frame`] in a window `width` points wide.
fn editor_frame_wide(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    tab: &mut crate::app::state::TabState,
    width: f32,
) -> egui::FullOutput {
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(width, 700.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::Panel::bottom("sql_panel_bottom")
            .default_size(500.0)
            .show(ui, |ui| {
                render_sql_view(
                    ui,
                    tab,
                    SqlViewContext {
                        autocomplete_enabled: true,
                        default_row_limit: 1000,
                        partial_rows: None,
                        editor_font: octa::ui::settings::SqlEditorFont::SystemMonospace,
                        workspace_tables: &[],
                        workspace_libraries: &[],
                        inspector_selection: None,
                        inspector_entry: None,
                        history: &[],
                        server_running: false,
                        db_connections: Vec::new(),
                        cloud_connections: Vec::new(),
                        auto_registered: &[],
                        show_auto_register_notice: false,
                        chat_profile_available: false,
                        ask_profiles: Vec::new(),
                        ask_running: None,
                        ask_history: &[],
                        ask_sends_values: false,
                        extra_identifiers: &[],
                        thousands_separators: true,
                        number_style: SeparatorStyle::English,
                        highlight_max_bytes: 1024 * 1024,
                        mark_problems: false,
                    },
                );
            });
    });
    out.textures_delta.clear();
    out
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Escape with the suggestion list open closes the list and nothing else:
/// the caret stays in the editor, and the next Enter is a line break.
#[test]
fn escape_closes_suggestions_and_keeps_the_editor() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table = octa::data::DataTable::empty();
    tab.table.columns.push(octa::data::ColumnInfo {
        name: "amount".into(),
        data_type: "Utf8".into(),
    });
    tab.sql.focus_pending = true;
    for _ in 0..3 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    editor_frame(&ctx, vec![egui::Event::Text("SELECT am".into())], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert!(tab.sql.ac_visible, "typing opens the list");

    editor_frame(&ctx, vec![key(egui::Key::Escape)], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert!(!tab.sql.ac_visible, "Escape closes the list");
    let id = editor_id(tab.sql.id);
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(id),
        "the editor keeps focus"
    );

    editor_frame(&ctx, vec![key(egui::Key::Enter)], &mut tab);
    assert_eq!(
        tab.sql.query, "SELECT am\n",
        "Enter is a line break, not a pick"
    );

    // With the list closed, Escape leaves the editor as before.
    editor_frame(&ctx, vec![key(egui::Key::Escape)], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert_ne!(ctx.memory(|m| m.focused()), Some(id));
}

/// Suggestions belong to typing. Marking a column name left the caret right
/// after it, so the list opened and took the next Enter as a pick.
#[test]
fn suggestions_show_while_typing_and_never_for_marked_text() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table = octa::data::DataTable::empty();
    tab.table.columns.push(octa::data::ColumnInfo {
        name: "amount".into(),
        data_type: "Utf8".into(),
    });
    tab.sql.focus_pending = true;
    for _ in 0..3 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    editor_frame(&ctx, vec![egui::Event::Text("SELECT amo".into())], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert!(tab.sql.ac_visible, "typing opens the list");

    // Moving the caret without typing closes it.
    editor_frame(&ctx, vec![key(egui::Key::ArrowLeft)], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert!(!tab.sql.ac_visible, "a caret move closes the list");
    editor_frame(&ctx, vec![key(egui::Key::End)], &mut tab);
    editor_frame(&ctx, vec![egui::Event::Text("unt".into())], &mut tab);
    assert_eq!(tab.sql.query, "SELECT amount");

    // Mark "amount" left to right: the caret ends right after the name.
    editor_frame(&ctx, vec![key(egui::Key::Home)], &mut tab);
    for _ in 0..7 {
        editor_frame(&ctx, vec![key(egui::Key::ArrowRight)], &mut tab);
    }
    let shift_right = egui::Event::Key {
        key: egui::Key::ArrowRight,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    };
    for _ in 0..6 {
        editor_frame(&ctx, vec![shift_right.clone()], &mut tab);
    }
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert!(!tab.sql.ac_visible, "marking text opens no list");

    editor_frame(&ctx, vec![key(egui::Key::Enter)], &mut tab);
    assert_eq!(
        tab.sql.query, "SELECT \n",
        "Enter replaces the marked text, it picks nothing"
    );
}

/// A long column name is offered whole: on one line, inside the list and
/// inside the window.
#[test]
fn a_long_column_name_is_suggested_in_full() {
    use crate::app::state::TabState;

    let long = "customer_lifetime_value_after_refunds_and_chargebacks_in_reporting_currency";
    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table = octa::data::DataTable::empty();
    tab.table.columns.push(octa::data::ColumnInfo {
        name: long.into(),
        data_type: "Utf8".into(),
    });
    tab.sql.focus_pending = true;
    for _ in 0..3 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    editor_frame(
        &ctx,
        vec![egui::Event::Text("SELECT cust".into())],
        &mut tab,
    );
    editor_frame(&ctx, Vec::new(), &mut tab);
    let out = editor_frame(&ctx, Vec::new(), &mut tab);
    assert!(tab.sql.ac_visible, "typing opens the list");

    let found = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == long => Some((
            t.galley.rows.len(),
            t.galley.elided,
            t.visual_bounding_rect(),
            s.clip_rect,
        )),
        _ => None,
    });
    let (rows, elided, text, clip) = found.expect("the long name is painted as one text");
    assert_eq!(rows, 1, "the name wraps");
    assert!(!elided, "the name is cut short");
    assert!(
        clip.left() <= text.left() && text.right() <= clip.right(),
        "the name is clipped: text {text:?}, clip {clip:?}"
    );
    assert!(
        text.right() <= 1000.0,
        "the name leaves the window: {text:?}"
    );
    // A narrow window has no room for it on one line: it wraps, and every
    // line stays inside the window.
    editor_frame_wide(&ctx, Vec::new(), &mut tab, 420.0);
    let out = editor_frame_wide(&ctx, Vec::new(), &mut tab, 420.0);
    let narrow = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == long => {
            Some((t.galley.elided, t.visual_bounding_rect()))
        }
        _ => None,
    });
    let (elided, text) = narrow.expect("the long name is painted in the narrow window");
    assert!(!elided, "the name is cut short");
    assert!(
        text.right() <= 420.0,
        "the name leaves the window: {text:?}"
    );
}

/// Paste and copy reach the SQL editor through the real view, on a tab that
/// holds a table and has a selected result cell (the Ctrl+C hijack beside it).
#[test]
fn editor_takes_paste_and_copy_with_a_table_open() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table = octa::data::DataTable::empty();
    tab.table.columns.push(octa::data::ColumnInfo {
        name: "a".into(),
        data_type: "Utf8".into(),
    });
    tab.sql.query = "SELECT 1".into();
    tab.sql.focus_pending = true;
    let frame = |events: Vec<egui::Event>, tab: &mut TabState| editor_frame(&ctx, events, tab);
    for _ in 0..3 {
        frame(Vec::new(), &mut tab);
    }
    frame(vec![egui::Event::Paste(" -- x".into())], &mut tab);
    assert_eq!(tab.sql.query, "SELECT 1 -- x");

    // Mark "SELECT" and copy it.
    let id = editor_id(tab.sql.id);
    let mut state = egui::TextEdit::load_state(&ctx, id).expect("editor state");
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(6),
        )));
    state.store(&ctx, id);
    assert_eq!(query_to_run(&ctx, &tab.sql), "SELECT");
    let out = frame(vec![egui::Event::Copy], &mut tab);
    let copied = out
        .platform_output
        .commands
        .iter()
        .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "SELECT"));
    assert!(copied, "{:?}", out.platform_output.commands);
}

fn grid() -> octa::data::DataTable {
    let mut t = octa::data::DataTable::empty();
    t.columns = ["a", "b", "c"]
        .iter()
        .map(|n| octa::data::ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    t.rows = (0..3)
        .map(|r| {
            (0..3)
                .map(|c| CellValue::String(format!("{r}{c}")))
                .collect()
        })
        .collect();
    t
}

#[test]
fn result_selection_copies_cells_rows_and_columns() {
    let t = grid();
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers::COMMAND;
    let mut sel = SqlResultSelection::default();
    // Ctrl+click scattered cells: one line per row, left to right.
    sel.click_cell(2, 2, none);
    sel.click_cell(0, 1, ctrl);
    sel.click_cell(2, 0, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "01\n20\t22\n");
    // Ctrl+click again takes a cell back out.
    sel.click_cell(2, 0, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "01\n22\n");
    // A row header replaces the selection with the whole row.
    sel.click_line(1, true, none);
    assert_eq!(selection_to_tsv(&t, &sel), "10\t11\t12\n");
    // A column added with Ctrl: every row, only the selected columns.
    sel.click_line(0, false, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "00\n10\t11\t12\n20\n");
}

/// A result cell holding a line break or a tab is copied in quotes, as the
/// table copies it, so it pastes back as one cell.
#[test]
fn result_selection_quotes_a_cell_holding_a_line_break() {
    let mut t = grid();
    t.rows[0][1] = CellValue::String("two\nlines".into());
    let mut sel = SqlResultSelection::default();
    sel.click_cell(0, 1, egui::Modifiers::NONE);
    assert_eq!(selection_to_tsv(&t, &sel), "\"two\nlines\"\n");
    sel.click_cell(1, 1, egui::Modifiers::COMMAND);
    assert_eq!(selection_to_tsv(&t, &sel), "\"two\nlines\"\n11\n");
    let rows = octa::data::copy_formats::parse_tsv(&selection_to_tsv(&t, &sel));
    assert_eq!(rows, [["two\nlines"], ["11"]]);
}

#[test]
fn result_selection_shift_click_takes_the_rectangle() {
    let t = grid();
    let mut sel = SqlResultSelection::default();
    sel.click_cell(0, 1, egui::Modifiers::NONE);
    sel.click_cell(1, 2, egui::Modifiers::SHIFT);
    assert_eq!(selection_to_tsv(&t, &sel), "01\t02\n11\t12\n");
}

#[test]
fn a_double_click_marks_the_row_and_another_takes_it_back() {
    let t = grid();
    let none = egui::Modifiers::NONE;
    let mut sel = SqlResultSelection::default();
    sel.click_cell(1, 1, none);
    assert_eq!(selection_to_tsv(&t, &sel), "11\n", "one click is the cell");
    sel.double_click_cell(1, 1, none);
    assert_eq!(selection_to_tsv(&t, &sel), "10\t11\t12\n");
    // From any cell of the row. The first click of the pair clears the row, and
    // the second still has to know it was marked.
    sel.click_cell(1, 2, none);
    assert_eq!(selection_to_tsv(&t, &sel), "12\n");
    sel.double_click_cell(1, 2, none);
    assert!(sel.is_empty(), "{sel:?}");
}

#[test]
fn a_double_click_on_another_row_moves_the_mark() {
    let t = grid();
    let none = egui::Modifiers::NONE;
    let mut sel = SqlResultSelection::default();
    sel.click_cell(0, 0, none);
    sel.double_click_cell(0, 0, none);
    sel.click_cell(2, 1, none);
    sel.double_click_cell(2, 1, none);
    assert_eq!(selection_to_tsv(&t, &sel), "20\t21\t22\n");
}

#[test]
fn ctrl_double_click_adds_and_removes_one_row_of_several() {
    let t = grid();
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers::COMMAND;
    let mut sel = SqlResultSelection::default();
    sel.click_cell(0, 0, none);
    sel.double_click_cell(0, 0, none);
    sel.click_cell(2, 1, ctrl);
    sel.double_click_cell(2, 1, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "00\t01\t02\n20\t21\t22\n");
    assert!(sel.cells.is_empty(), "the cell goes back as it was");

    // A plain double click on one of them takes only that one off.
    sel.click_cell(2, 2, none);
    sel.double_click_cell(2, 2, none);
    assert_eq!(selection_to_tsv(&t, &sel), "00\t01\t02\n");
}

/// The header's Copy column name(s): the one right-clicked, or every selected
/// one when it is among them, as the table header copies them.
#[test]
fn the_header_copies_the_column_name_or_the_selected_names() {
    let t = grid();
    let mut sel = SqlResultSelection::default();
    assert_eq!(result::column_names(&t, &sel, 1), "b");
    sel.click_line(2, false, egui::Modifiers::NONE);
    sel.click_line(0, false, egui::Modifiers::COMMAND);
    assert_eq!(result::column_names(&t, &sel, 2), "a\nc");
    assert_eq!(
        result::column_names(&t, &sel, 1),
        "b",
        "not among the selected"
    );
}

/// Numbers in the result follow Settings > Table > Thousand separators and
/// Number style, as every table does; text is never grouped.
#[test]
fn result_numbers_follow_the_thousand_separator_setting() {
    let mut t = grid();
    t.rows[0][0] = CellValue::Int(1234567);
    t.rows[0][1] = CellValue::Float(1234.5);
    t.rows[0][2] = CellValue::String("98765".into());
    let ctx = egui::Context::default();
    let shown = |numbers: (bool, SeparatorStyle), text: &str| {
        let mut sel = SqlResultSelection::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(800.0, 400.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            render_result_table(ui, &t, &mut sel, None, numbers.0, numbers.1, false);
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .any(|c| matches!(&c.shape, egui::Shape::Text(s) if s.galley.text() == text))
    };
    let english = (true, SeparatorStyle::English);
    assert!(shown(english, "1,234,567"));
    assert!(shown(english, "1,234.5"));
    assert!(shown(english, "98765"), "text stays as typed");
    assert!(shown((true, SeparatorStyle::European), "1.234.567"));
    assert!(shown((false, SeparatorStyle::English), "1234567"));
    assert!(shown((false, SeparatorStyle::European), "1234,5"));
}

/// One frame of the real grid at `time`; where `text` was painted.
fn result_frame(
    ctx: &egui::Context,
    table: &octa::data::DataTable,
    sel: &mut SqlResultSelection,
    time: f64,
    events: Vec<egui::Event>,
    text: &str,
) -> Option<egui::Pos2> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(800.0, 400.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        render_result_table(ui, table, sel, None, true, SeparatorStyle::English, false);
    });
    out.textures_delta.clear();
    out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
        _ => None,
    })
}

/// Real pointer events through the grid: egui reports a double click as a click
/// followed by a click that is also a double click.
#[test]
fn double_clicking_a_cell_of_the_grid_marks_and_unmarks_its_row() {
    let ctx = egui::Context::default();
    let t = grid();
    let mut sel = SqlResultSelection::default();
    let mut time = 0.0;
    let mut frame = |sel: &mut SqlResultSelection, events: Vec<egui::Event>| {
        time += 0.02;
        result_frame(&ctx, &t, sel, time, events, "11")
    };
    frame(&mut sel, vec![]);
    let at = frame(&mut sel, vec![]).expect("the cell is painted");
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut sel, vec![egui::Event::PointerMoved(at)]);

    frame(&mut sel, vec![press(true)]);
    frame(&mut sel, vec![press(false)]);
    assert_eq!(sel.cells.len(), 1, "one click is only the cell");
    assert!(sel.rows.is_empty());

    frame(&mut sel, vec![press(true)]);
    frame(&mut sel, vec![press(false)]);
    assert!(sel.rows.contains(&1), "{sel:?}");
    assert!(sel.cells.is_empty(), "{sel:?}");

    // Past the double-click delay, so the next pair is not read as a triple.
    for _ in 0..30 {
        frame(&mut sel, vec![]);
    }
    frame(&mut sel, vec![press(true)]);
    frame(&mut sel, vec![press(false)]);
    frame(&mut sel, vec![press(true)]);
    frame(&mut sel, vec![press(false)]);
    assert!(sel.is_empty(), "{sel:?}");
}

/// A header click marks only the name, which Ctrl+C copies; a double click
/// takes the whole column (user, 2026-11-18).
#[test]
fn a_header_click_marks_the_name_and_a_double_click_the_column() {
    let t = grid();
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers::COMMAND;
    let mut sel = SqlResultSelection::default();
    sel.click_cell(0, 0, none);
    sel.click_header(1, none);
    assert_eq!(selection_to_tsv(&t, &sel), "b\n", "the name, the cell goes");
    sel.click_header(0, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "a\tb\n", "names left to right");
    assert_eq!(result::column_names(&t, &sel, 1), "a\nb");
    sel.click_header(0, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "b\n", "Ctrl takes one back");

    // The pair egui reports for a double click: a click, then a click that
    // is also a double click.
    sel.click_header(2, none);
    sel.double_click_header(2, none);
    assert_eq!(selection_to_tsv(&t, &sel), "02\n12\n22\n");
    assert!(sel.headers.is_empty(), "{sel:?}");

    // Ctrl adds a column and leaves the names as they were.
    sel.click_header(0, ctrl);
    sel.double_click_header(0, ctrl);
    assert_eq!(selection_to_tsv(&t, &sel), "00\t02\n10\t12\n20\t22\n");
    assert!(sel.headers.is_empty(), "{sel:?}");
}

/// The same through real pointer events on the painted header.
#[test]
fn clicking_a_header_of_the_grid_marks_its_name_then_its_column() {
    let ctx = egui::Context::default();
    let t = grid();
    let mut sel = SqlResultSelection::default();
    let mut time = 0.0;
    let mut frame = |sel: &mut SqlResultSelection, events: Vec<egui::Event>| {
        time += 0.02;
        result_frame(&ctx, &t, sel, time, events, "b")
    };
    frame(&mut sel, vec![]);
    let at = frame(&mut sel, vec![]).expect("the header is painted");
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut sel, vec![egui::Event::PointerMoved(at)]);
    frame(&mut sel, vec![press(true)]);
    frame(&mut sel, vec![press(false)]);
    assert_eq!(sel.headers.iter().copied().collect::<Vec<_>>(), [1]);
    assert!(sel.cols.is_empty(), "one click is only the name: {sel:?}");
    frame(&mut sel, vec![press(true)]);
    frame(&mut sel, vec![press(false)]);
    assert_eq!(sel.cols.iter().copied().collect::<Vec<_>>(), [1]);
    assert!(sel.headers.is_empty(), "{sel:?}");
}

/// Fit columns measures every loaded row, not the first ones the starting
/// width looks at, has no cap, and the grid keeps the fitted width.
#[test]
fn fit_columns_shows_a_long_value_far_down_whole_and_keeps_it() {
    let mut t = grid();
    t.rows = (0..600)
        .map(|r| {
            vec![
                CellValue::String(r.to_string()),
                CellValue::String("x".into()),
                CellValue::Null,
            ]
        })
        .collect();
    let long = "y".repeat(80);
    t.rows[500][1] = CellValue::String(long.clone());

    let ctx = egui::Context::default();
    let mut measured = (0.0, 0.0);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let text = ui.fonts_mut(|f| {
            f.layout_no_wrap(long.clone(), font, egui::Color32::WHITE)
                .size()
                .x
        });
        measured = (result::fitted_col_width(ui, &t, 1, |v| v.to_string()), text);
    });
    out.textures_delta.clear();
    let (fitted, text) = measured;
    assert!(fitted > text && fitted > 360.0, "{measured:?}");

    // Column b, from its title to the next one, grows by what the fit added
    // and stays that wide on later frames.
    let width_of_b = |fit: bool, time: f64| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(2000.0, 400.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let mut sel = SqlResultSelection::default();
        let mut out = ctx.run_ui(input, |ui| {
            render_result_table(ui, &t, &mut sel, None, true, SeparatorStyle::English, fit);
        });
        out.textures_delta.clear();
        let x = |title: &str| {
            out.shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(s) if s.galley.text() == title => Some(s.pos.x),
                    _ => None,
                })
                .expect("the header is painted")
        };
        x("c") - x("b")
    };
    let before = width_of_b(false, 1.0);
    width_of_b(false, 1.1);
    let after = width_of_b(true, 1.2);
    let kept = width_of_b(false, 1.3);
    assert!(after - before > 300.0, "before {before}, after {after}");
    assert!(after >= fitted, "after {after}, fitted {fitted}");
    assert_eq!(after, kept, "a later frame keeps the fitted width");
}

#[test]
fn history_sources_resolve_to_names() {
    let dbs = vec![DbAttachEntry {
        id: "c1".into(),
        name: "prod".into(),
        engine: octa::db::DbEngine::Postgres,
        database: String::new(),
    }];
    let clouds = vec![("s3".to_string(), "bucket".to_string())];
    assert_eq!(history_source_label("db:c1", &dbs, &clouds).0, "prod");
    assert_eq!(
        history_source_label("cloud:s3:dir/x.csv", &dbs, &clouds),
        ("bucket: x.csv".to_string(), "bucket: dir/x.csv".to_string())
    );
    assert_eq!(
        history_source_label("file:/tmp/sales.csv", &dbs, &clouds).0,
        "sales.csv"
    );
}

/// `[` and `]` mark the selection in these cases; `toggle` returns the text
/// after one press with the new selection marked the same way.
fn toggle(marked: &str) -> String {
    let start = marked.find('[').unwrap();
    let end = marked.find(']').unwrap() - 1;
    let text = marked.replace(['[', ']'], "");
    let (out, sel) = toggle_line_comments(&text, start..end, "--");
    let mut shown = out.clone();
    shown.insert(sel.end, ']');
    shown.insert(sel.start, '[');
    shown
}

#[test]
fn comment_toggle_adds_after_leading_blanks_and_skips_blank_lines() {
    assert_eq!(
        toggle("[SELECT a\n\n  FROM t]"),
        "[--SELECT a\n\n  --FROM t]"
    );
    // The caret alone counts as its line.
    assert_eq!(toggle("SELECT a\nFR[]OM t"), "SELECT a\n--FR[]OM t");
}

#[test]
fn comment_toggle_removes_only_the_first_marker() {
    assert_eq!(toggle("[  --SELECT a\n-- -- b]"), "[  SELECT a\n -- b]");
}

#[test]
fn comment_toggle_comments_all_when_lines_are_mixed() {
    // Pressing twice gets back where you started.
    let once = toggle("[--a\nb]");
    assert_eq!(once, "[----a\n--b]");
    assert_eq!(toggle(&once), "[--a\nb]");
}

#[test]
fn comment_toggle_treats_a_trailing_comment_as_code_unless_it_is_marked() {
    // Selection over the code: the line gets commented at its start.
    assert_eq!(toggle("[SELECT] a -- note"), "[--SELECT] a -- note");
    // Selection only inside the trailing comment: that `--` goes.
    assert_eq!(toggle("SELECT a -- [note]"), "SELECT a  [note]");
    // A `--` inside a string is text, not a comment.
    assert_eq!(toggle("[SELECT '--x']"), "[--SELECT '--x']");
}

#[test]
fn comment_toggle_leaves_the_line_after_a_full_line_selection_alone() {
    assert_eq!(toggle("[a\n]b"), "[--a\n]b");
}

/// Several editors through the real view: each draws its own editor, side
/// by side left to right without overlap, and typing into one lands in that
/// one and makes it the active pane (the one Run and Format act on).
#[test]
fn side_by_side_editors_each_take_their_own_input() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = "a".into();
    tab.add_sql_pane();
    tab.sql.query = "b".into();
    tab.add_sql_pane();
    tab.sql.query = "c".into();
    tab.activate_sql_pane(0);
    let frame = |events: Vec<egui::Event>, tab: &mut TabState| {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1200.0, 700.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                render_sql_view(
                    ui,
                    tab,
                    SqlViewContext {
                        autocomplete_enabled: false,
                        default_row_limit: 1000,
                        partial_rows: None,
                        editor_font: octa::ui::settings::SqlEditorFont::SystemMonospace,
                        workspace_tables: &[],
                        workspace_libraries: &[],
                        inspector_selection: None,
                        inspector_entry: None,
                        history: &[],
                        server_running: false,
                        db_connections: Vec::new(),
                        cloud_connections: Vec::new(),
                        auto_registered: &[],
                        show_auto_register_notice: false,
                        chat_profile_available: false,
                        ask_profiles: Vec::new(),
                        ask_running: None,
                        ask_history: &[],
                        ask_sends_values: false,
                        extra_identifiers: &[],
                        thousands_separators: true,
                        number_style: SeparatorStyle::English,
                        highlight_max_bytes: 1024 * 1024,
                        mark_problems: false,
                    },
                );
            });
        });
        out.textures_delta.clear();
    };
    for _ in 0..3 {
        frame(Vec::new(), &mut tab);
    }
    let ids: Vec<u64> = (0..3).map(|i| tab.sql_pane_id(i)).collect();
    let rects: Vec<egui::Rect> = ids
        .iter()
        .map(|&id| ctx.read_response(editor_id(id)).expect("editor drawn").rect)
        .collect();
    for w in rects.windows(2) {
        assert!(w[0].right() <= w[1].left(), "editors overlap: {rects:?}");
    }

    ctx.memory_mut(|m| m.request_focus(editor_id(ids[1])));
    frame(Vec::new(), &mut tab);
    frame(vec![egui::Event::Text("X".into())], &mut tab);
    frame(Vec::new(), &mut tab);
    let queries = tab.sql_queries();
    assert_eq!(queries[0], "a");
    assert!(queries[1].contains('X'), "typed into pane 2: {queries:?}");
    assert_eq!(queries[2], "c");
    assert_eq!(
        tab.sql_active_pane, 1,
        "the focused editor is the active one"
    );
}

#[test]
fn accepting_a_suggestion_closes_the_list() {
    // The word just inserted still matches itself, so a list left open
    // stayed up until Escape.
    let ctx = egui::Context::default();
    let mut tab = crate::app::state::TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = "SELECT cust".to_string();
    tab.sql.ac_visible = true;
    apply_suggestion_later(&mut tab, 7, 4, "customer_id", &ctx);
    assert_eq!(tab.sql.query, "SELECT customer_id");
    assert!(!tab.sql.ac_visible, "the list closes once a word is taken");
}

/// The header's right-hand buttons (`x`, Maximise / Restore) are laid out
/// from the right edge leftwards. Drawn last in a full row, they landed on
/// top of whatever the row already held there, hiding it.
#[test]
fn nothing_in_the_header_hides_behind_restore() {
    use crate::app::state::TabState;

    for width in [520.0_f32, 700.0, 900.0, 1100.0, 1400.0] {
        let ctx = egui::Context::default();
        let mut tab = TabState::new(octa::data::SearchMode::Plain);
        tab.sql_maximised = true;
        let mut result = octa::data::DataTable::empty();
        result.columns = vec![octa::data::ColumnInfo {
            name: "a".into(),
            data_type: "Int64".into(),
        }];
        result.rows = (0..3)
            .map(|i| vec![octa::data::CellValue::Int(i)])
            .collect();
        tab.sql.result = Some(result);
        tab.sql.result_total = Some(1_234_567);
        tab.sql.last_duration_ms = Some(1234);
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 700.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                render_sql_view(
                    ui,
                    &mut tab,
                    SqlViewContext {
                        autocomplete_enabled: false,
                        default_row_limit: 1000,
                        partial_rows: None,
                        editor_font: octa::ui::settings::SqlEditorFont::SystemMonospace,
                        workspace_tables: &[],
                        workspace_libraries: &[],
                        inspector_selection: None,
                        inspector_entry: None,
                        history: &[],
                        server_running: false,
                        db_connections: Vec::new(),
                        cloud_connections: Vec::new(),
                        auto_registered: &[],
                        show_auto_register_notice: false,
                        chat_profile_available: false,
                        ask_profiles: Vec::new(),
                        ask_running: None,
                        ask_history: &[],
                        ask_sends_values: false,
                        extra_identifiers: &[],
                        thousands_separators: true,
                        number_style: SeparatorStyle::English,
                        highlight_max_bytes: 1024 * 1024,
                        mark_problems: false,
                    },
                );
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let texts: Vec<(String, egui::Rect)> = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_string(),
                    t.visual_bounding_rect().intersect(cs.clip_rect),
                )),
                _ => None,
            })
            .filter(|(_, r)| r.is_positive())
            .collect();
        for corner in [octa::i18n::t("sql.restore"), "\u{00d7}".to_string()] {
            let (_, own) = texts
                .iter()
                .find(|(s, _)| *s == corner)
                .unwrap_or_else(|| panic!("{width}px: no {corner:?} drawn"));
            for (s, r) in &texts {
                if *s != corner && r.intersects(*own) && r.intersect(*own).area() > 1.0 {
                    panic!("{width}px: {s:?} at {r:?} is drawn under {corner:?} at {own:?}");
                }
            }
        }
    }
}

#[test]
fn a_query_added_to_the_editor_goes_below_and_is_marked() {
    use crate::app::state::TabState;
    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = "SELECT 1\n".to_string();
    append_to_editor(&mut tab, "SELECT 2", &ctx);
    // What was there stays; a blank line keeps the two apart.
    assert_eq!(tab.sql.query, "SELECT 1\n\nSELECT 2");
    // Marked, so Run runs the added query and not both.
    let state = egui::TextEdit::load_state(&ctx, editor_id(tab.sql.id)).unwrap();
    let marked = state.cursor.char_range().unwrap().as_sorted_char_range();
    assert_eq!((marked.start.0, marked.end.0), (10, 18));
    assert_eq!(query_to_run(&ctx, &tab.sql), "SELECT 2".to_string());
    assert!(tab.sql.focus_pending);

    let mut empty = TabState::new(octa::data::SearchMode::Plain);
    empty.sql.query = "  \n".to_string();
    append_to_editor(&mut empty, "SELECT 3", &ctx);
    assert_eq!(empty.sql.query, "SELECT 3");
}

/// The editor header: a number only with several editors, the file name
/// when there is one, ` *` while unsaved. No assertion on the translated
/// "Editor" word: the i18n tests switch the language under parallel runs.
#[test]
fn the_editor_header_names_its_file_and_marks_unsaved_changes() {
    let p = std::path::Path::new("/tmp/q.sql");
    assert_eq!(pane_label(0, 1, None, false), None);
    assert_eq!(pane_label(0, 1, Some(p), false).as_deref(), Some("q.sql"));
    assert_eq!(pane_label(0, 1, Some(p), true).as_deref(), Some("q.sql *"));
    let several = pane_label(1, 2, Some(p), true).unwrap();
    assert!(
        several.contains('2') && several.ends_with(": q.sql *"),
        "{several}"
    );
    let plain = pane_label(1, 2, None, false).unwrap();
    assert!(plain.contains('2') && !plain.contains(':'), "{plain}");
}

/// A narrow panel wraps the header's controls onto more lines, whole. The
/// result buttons (Export, Write result to DB, Open result as tab) sat in a
/// scope that got only the rest of the line, and their labels broke letter
/// by letter down a sliver of a column.
#[test]
fn a_narrow_panel_never_breaks_a_button_label() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    let mut result = octa::data::DataTable::empty();
    result.columns.push(octa::data::ColumnInfo {
        name: "n".into(),
        data_type: "Int64".into(),
    });
    result.rows.push(vec![octa::data::CellValue::Int(1)]);
    tab.sql.result = Some(result);
    let labels: Vec<String> = ["sql.export", "sql.write_to_db", "sql.result_to_tab"]
        .iter()
        .map(|k| octa::i18n::t(k))
        .collect();
    for width in [520.0, 700.0, 1000.0] {
        let mut out = editor_frame_wide(&ctx, Vec::new(), &mut tab, width);
        out = if out.shapes.is_empty() {
            editor_frame_wide(&ctx, Vec::new(), &mut tab, width)
        } else {
            out
        };
        for label in &labels {
            let rows = out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == label.as_str() => {
                    Some(t.galley.rows.len())
                }
                _ => None,
            });
            assert_eq!(
                rows,
                Some(1),
                "at {width} px, '{label}' must be drawn on one line"
            );
        }
    }
}

/// Ctrl+F's strip: typing finds, Enter steps to the next match and moves the
/// editor's caret there while the keyboard stays in the strip, Escape closes it and
/// hands the keyboard back to the editor.
#[test]
fn the_find_strip_steps_through_matches_and_hands_back_the_editor() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = "select amount, AMOUNT from data".to_string();
    for _ in 0..2 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    find::open(&mut tab, &ctx, false);
    for _ in 0..2 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    let field = find::find_field_id(tab.sql.id);
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(field),
        "the find field takes the keyboard"
    );

    editor_frame(&ctx, vec![egui::Event::Text("amount".into())], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert_eq!(tab.sql.find.as_ref().unwrap().input.query, "amount");

    editor_frame(&ctx, vec![key(egui::Key::Enter)], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert_eq!(tab.sql.find.as_ref().unwrap().current, 1, "Enter moves on");
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(field),
        "and keeps the keyboard"
    );
    let caret = egui::TextEdit::load_state(&ctx, editor_id(tab.sql.id))
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0);
    assert_eq!(
        caret,
        Some(21),
        "the editor's caret follows to the second match"
    );

    editor_frame(&ctx, vec![key(egui::Key::Escape)], &mut tab);
    for _ in 0..2 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    assert!(tab.sql.find.is_none(), "Escape closes the box");
    assert_eq!(ctx.memory(|m| m.focused()), Some(editor_id(tab.sql.id)));
}

/// The find box lies over the editor's top right, find field whole and the
/// replace field under it. The strip it replaced squeezed the find field to
/// a sliver under its own buttons.
#[test]
fn the_find_box_floats_over_the_top_right_of_the_editor() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = "SELECT * FROM data LIMIT 100".to_string();
    for _ in 0..2 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    find::open(&mut tab, &ctx, true);
    for _ in 0..3 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    let rect = |id| ctx.read_response(id).expect("drawn").rect;
    let find = rect(find::find_field_id(tab.sql.id));
    let replace = rect(find::replace_field_id(tab.sql.id));
    let editor = rect(editor_id(tab.sql.id));
    assert!(find.width() >= 199.0, "find field squeezed: {find:?}");
    assert!(replace.top() >= find.bottom(), "replace not under find");
    assert!(
        find.left() > editor.center().x,
        "not on the right: {find:?}"
    );
    assert!(find.right() < editor.right(), "past the editor: {find:?}");
    assert!(
        (find.top() - editor.top()).abs() < 20.0,
        "not at the top: {find:?} {editor:?}"
    );
}

/// Enter in the replace field replaces the current match and keeps the
/// keyboard there, so pressing it again replaces the next one (as in VS Code).
#[test]
fn enter_in_the_replace_field_replaces_match_after_match() {
    use crate::app::state::TabState;

    let ctx = egui::Context::default();
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.sql.query = "select amount, amount from data".to_string();
    for _ in 0..2 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    find::open(&mut tab, &ctx, true);
    tab.sql.find.as_mut().unwrap().input.query = "amount".into();
    tab.sql.find.as_mut().unwrap().input.replace = "qty".into();
    editor_frame(&ctx, Vec::new(), &mut tab);
    let field = find::replace_field_id(tab.sql.id);
    ctx.memory_mut(|m| m.request_focus(field));
    for _ in 0..2 {
        editor_frame(&ctx, Vec::new(), &mut tab);
    }
    editor_frame(&ctx, vec![key(egui::Key::Enter)], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert_eq!(tab.sql.query, "select qty, amount from data");
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(field),
        "the keyboard stays"
    );
    editor_frame(&ctx, vec![key(egui::Key::Enter)], &mut tab);
    editor_frame(&ctx, Vec::new(), &mut tab);
    assert_eq!(tab.sql.query, "select qty, qty from data");
}

/// Run on a MongoDB connection: the empty editor shows a mongosh query on
/// the tab's collection, and Format, which writes SQL, is greyed there,
/// while the same click formats on a Postgres connection.
#[test]
fn a_mongodb_editor_offers_its_own_language_and_formats_it() {
    use crate::app::state::{DbOrigin, TabState};
    use octa::db::DbEngine;

    let run = |engine: DbEngine| -> (Vec<String>, bool) {
        let ctx = egui::Context::default();
        let mut tab = TabState::new(octa::data::SearchMode::Plain);
        tab.sql_target = Some("c1".into());
        tab.db_origin = Some(DbOrigin {
            conn_id: "c1".into(),
            catalog: None,
            schema: "shop".into(),
            table: "orders".into(),
            identity: None,
        });
        let frame = |events: Vec<egui::Event>, tab: &mut TabState| {
            let input = egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(1400.0, 700.0),
                )),
                ..Default::default()
            };
            let mut action = SqlAction::default();
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    action = render_sql_view(
                        ui,
                        tab,
                        SqlViewContext {
                            autocomplete_enabled: false,
                            default_row_limit: 1000,
                            partial_rows: None,
                            editor_font: octa::ui::settings::SqlEditorFont::SystemMonospace,
                            workspace_tables: &[],
                            workspace_libraries: &[],
                            inspector_selection: None,
                            inspector_entry: None,
                            history: &[],
                            server_running: false,
                            db_connections: vec![DbAttachEntry {
                                id: "c1".into(),
                                name: "store".into(),
                                engine,
                                database: "shop".into(),
                            }],
                            cloud_connections: Vec::new(),
                            auto_registered: &[],
                            show_auto_register_notice: false,
                            chat_profile_available: false,
                            ask_profiles: Vec::new(),
                            ask_running: None,
                            ask_history: &[],
                            ask_sends_values: false,
                            extra_identifiers: &[],
                            thousands_separators: true,
                            number_style: SeparatorStyle::English,
                            highlight_max_bytes: 1024 * 1024,
                            mark_problems: false,
                        },
                    );
                });
            });
            out.textures_delta.clear();
            (out.shapes, action)
        };
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(Vec::new(), &mut tab).0;
        }
        let texts: Vec<(String, egui::Pos2)> = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_string(),
                    t.galley.rect.center() + t.pos.to_vec2(),
                )),
                _ => None,
            })
            .collect();
        let format = octa::i18n::t("sql.format");
        let at = texts
            .iter()
            .find(|(t, _)| *t == format)
            .map(|(_, p)| *p)
            .expect("the Format button is drawn");
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        frame(vec![egui::Event::PointerMoved(at)], &mut tab);
        frame(vec![click(true)], &mut tab);
        let formats = frame(vec![click(false)], &mut tab).1.format;
        (texts.into_iter().map(|(t, _)| t).collect(), formats)
    };

    let (texts, formats) = run(DbEngine::MongoDb);
    assert!(
        texts.iter().any(|t| t == "db.orders.find({}).limit(1000)"),
        "the template is a mongosh query: {texts:?}"
    );
    assert!(formats, "Format lays out MongoDB's language too");
    let (texts, formats) = run(DbEngine::Postgres);
    assert!(
        texts
            .iter()
            .any(|t| t == "SELECT * FROM shop.orders LIMIT 1000")
    );
    assert!(formats, "the same click formats SQL");
}

/// The database is named only when the connection names another or none,
/// and a collection name a dot cannot carry goes in quotes.
#[test]
fn the_mongodb_template_reads_like_mongosh() {
    use super::editor::mongo_template;
    assert_eq!(
        mongo_template("shop", "orders", "shop", 50),
        "db.orders.find({}).limit(50)"
    );
    assert_eq!(
        mongo_template("shop", "2026 orders", "", 50),
        r#"db.getSiblingDB("shop").getCollection("2026 orders").find({}).limit(50)"#
    );
    assert_eq!(
        mongo_template("a\"b", "c", "other", 1),
        r#"db.getSiblingDB("a\"b").c.find({}).limit(1)"#
    );
}

#[test]
fn a_mongodb_comment_is_two_slashes_and_toggles_back() {
    let text = "db.a.find()\n  .limit(1)";
    let (out, sel) = toggle_line_comments(text, 0..text.len(), "//");
    assert_eq!(out, "//db.a.find()\n  //.limit(1)");
    let (back, _) = toggle_line_comments(&out, sel, "//");
    assert_eq!(back, text);
}

#[test]
fn a_mongodb_editor_suggests_its_methods_and_dollar_operators() {
    let s = "db.orders.aggregate([{ $ma";
    let (start, typed) = current_prefix_at(s, s.len());
    assert_eq!((typed, start), ("$ma", s.len() - 3));
    let out = collect_suggestions(typed, &[], MONGO_WORDS, 8);
    assert_eq!(out.first().map(String::as_str), Some("$match"));
    let out = collect_suggestions("countD", &["country".into()], MONGO_WORDS, 8);
    assert_eq!(out, ["countDocuments"]);
}
