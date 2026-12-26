//! Unit tests for [`mod`](mod). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;

/// The original (pre-freeze) drag-target arithmetic, kept verbatim as the
/// no-regression oracle for `drag_target_at_x` with `frozen_cols == 0`.
fn original_drag_target(rel_x: f32, col_widths: &[f32], scroll_x: f32) -> usize {
    let pointer_x = rel_x + scroll_x;
    let mut acc = 0.0f32;
    let mut target = col_widths.len().saturating_sub(1);
    for (i, &cw) in col_widths.iter().enumerate() {
        if pointer_x < acc + cw / 2.0 {
            target = i;
            break;
        }
        acc += cw;
        target = i;
    }
    target
}

#[test]
fn drag_target_matches_original_when_nothing_is_frozen() {
    let widths = [100.0, 80.0, 120.0, 60.0];
    for scroll_x in [0.0, 50.0, 173.0] {
        for rel_x in [-20.0, 0.0, 10.0, 99.0, 150.0, 250.0, 400.0, 1000.0] {
            assert_eq!(
                drag_target_at_x(rel_x, &widths, &HashSet::new(), 0, 0.0, scroll_x),
                original_drag_target(rel_x, &widths, scroll_x),
                "rel_x={rel_x} scroll_x={scroll_x}"
            );
        }
    }
}

#[test]
fn drag_target_resolves_frozen_band_positions_ignoring_scroll() {
    // Two frozen columns of 100 + 80 px; scrolled hard to the right.
    let widths = [100.0, 80.0, 120.0, 60.0];
    let none = HashSet::new();
    let frozen_width = 180.0;
    let scroll = 500.0;
    // Inside the frozen band the scroll offset is irrelevant.
    assert_eq!(
        drag_target_at_x(10.0, &widths, &none, 2, frozen_width, scroll),
        0
    );
    assert_eq!(
        drag_target_at_x(120.0, &widths, &none, 2, frozen_width, scroll),
        1
    );
    // Just right of the band: content coordinate = rel - band + scroll.
    // rel_x 190 -> content 510 -> past both scrolled columns' midpoints.
    assert_eq!(
        drag_target_at_x(190.0, &widths, &none, 2, frozen_width, scroll),
        3
    );
    // With no scroll, just right of the band is the first scrolled column.
    assert_eq!(
        drag_target_at_x(190.0, &widths, &none, 2, frozen_width, 0.0),
        2
    );
}

#[test]
fn frozen_band_width_skips_hidden_columns() {
    let widths = vec![100.0, 80.0, 120.0];
    let mut hidden = HashSet::new();
    assert_eq!(frozen_band_width(&widths, &hidden, 0), 0.0);
    assert_eq!(frozen_band_width(&widths, &hidden, 2), 180.0);
    assert_eq!(frozen_band_width(&widths, &hidden, 99), 300.0);
    hidden.insert(1);
    assert_eq!(frozen_band_width(&widths, &hidden, 2), 100.0);
}

#[test]
fn scroll_col_into_view_is_unchanged_with_no_frozen_band() {
    let mut state = TableViewState {
        col_widths: vec![100.0, 100.0, 100.0, 100.0],
        row_number_width: 60.0,
        ..Default::default()
    };
    // Viewport fits two columns beside the gutter; bring column 3 in.
    scroll_col_into_view(&mut state, 3, &HashSet::new(), 260.0, 1000.0, 0, 0.0);
    // col 3 right edge = 400; window = 260 - 60 = 200 -> scroll_x = 200.
    assert_eq!(state.scroll_x, 200.0);
    // Scrolling back to column 0 returns to the origin.
    scroll_col_into_view(&mut state, 0, &HashSet::new(), 260.0, 1000.0, 0, 0.0);
    assert_eq!(state.scroll_x, 0.0);
}

#[test]
fn scroll_col_into_view_accounts_for_the_frozen_band() {
    let mut state = TableViewState {
        col_widths: vec![100.0, 100.0, 100.0, 100.0],
        row_number_width: 60.0,
        ..Default::default()
    };
    // One frozen column: the scrollable window shrinks by its width and
    // offsets are measured from the first scrolled column.
    scroll_col_into_view(&mut state, 3, &HashSet::new(), 360.0, 1000.0, 1, 100.0);
    // cols 1..3 left = 200, right = 300; window = 360 - 60 - 100 = 200
    // -> scroll_x = 300 - 200 = 100.
    assert_eq!(state.scroll_x, 100.0);
    // A frozen column never changes the scroll.
    scroll_col_into_view(&mut state, 0, &HashSet::new(), 360.0, 1000.0, 1, 100.0);
    assert_eq!(state.scroll_x, 100.0);
}

/// The virtual scrollbar has to address the whole file, not the loaded page:
/// the thumb reaches both ends, and a drag across the full travel spans every
/// row. Without that, a 2,000-row window over 100M rows can only be walked.
#[test]
fn virtual_thumb_spans_the_whole_file() {
    let track = 600.0;
    let rows = 100_000_000usize;
    let visible = 40.0;

    let top = virtual_thumb(0.0, rows, visible, track);
    assert_eq!(top.offset, 0.0, "row 0 parks the thumb at the top");
    assert!(top.height >= 24.0, "thumb stays grabbable: {}", top.height);
    assert!(top.travel > 0.0);

    // The drag handler inverts this geometry with `max_row / travel` rows per
    // pixel. Dragging the thumb its full travel must therefore land on the last
    // reachable row - that is what "the bar addresses the file" means.
    let rows_per_pixel = top.max_row / top.travel;
    let landed = (0.0 + top.travel * rows_per_pixel).min(top.max_row);
    assert!(
        landed as usize >= rows - visible as usize - 1,
        "a full drag reached only row {landed} of {rows}"
    );

    // And the inversion round-trips: a thumb painted for row R, read back
    // through the same rows-per-pixel, is row R again.
    for row in [1_000.0f32, 25_000_000.0, 99_000_000.0] {
        let g = virtual_thumb(row, rows, visible, track);
        let back = g.offset * (g.max_row / g.travel);
        assert!(
            (back - row).abs() < row * 0.001 + 1.0,
            "row {row} painted at {} reads back as {back}",
            g.offset
        );
    }

    let bottom = virtual_thumb(top.max_row, rows, visible, track);
    assert!(
        (bottom.offset - bottom.travel).abs() < 0.5,
        "the last row parks the thumb at the bottom: {} vs {}",
        bottom.offset,
        bottom.travel
    );

    // Halfway down the file is halfway down the track.
    let mid = virtual_thumb(rows as f32 / 2.0, rows, visible, track);
    assert!((mid.offset - mid.travel / 2.0).abs() < 1.0);
}

/// A table shorter than the viewport must not produce a thumb taller than the
/// track or a negative travel, which would invert the drag.
#[test]
fn virtual_thumb_survives_a_tiny_file() {
    let t = virtual_thumb(0.0, 3, 40.0, 600.0);
    assert!(t.height <= 600.0);
    assert!(t.travel >= 0.0);
    assert!(t.max_row >= 1.0, "never divide by zero");
}

#[test]
fn split_sizes_keep_every_band_usable() {
    use super::split::split_sizes;

    // Half and half, minus the divider.
    assert_eq!(split_sizes(606.0, 2, &[]), vec![300.0, 300.0]);

    // A divider dragged to the very top still leaves a usable band there.
    assert_eq!(split_sizes(606.0, 2, &[0.0]), vec![80.0, 520.0]);
    // And to the very bottom.
    assert_eq!(split_sizes(606.0, 2, &[1.0]), vec![520.0, 80.0]);

    // A panel too short for two bands splits evenly rather than reporting a
    // negative height (400x300 window, deep zoom, both side panels open).
    assert_eq!(split_sizes(106.0, 2, &[0.9]), vec![50.0, 50.0]);

    // Six even bands, dividers included.
    let six = split_sizes(1000.0, 6, &[]);
    assert_eq!(six.len(), 6);
    assert!(
        six.iter().all(|s| (s - 970.0 / 6.0).abs() < 0.001),
        "{six:?}"
    );
    assert!((six.iter().sum::<f32>() - 970.0).abs() < 0.01, "{six:?}");

    // One divider shoved past its neighbours cannot squeeze the bands behind
    // it, nor the ones still ahead of it.
    let squeezed = split_sizes(1000.0, 4, &[0.0, 0.0, 0.0]);
    assert!(
        squeezed.iter().all(|s| *s >= 80.0),
        "no band collapses: {squeezed:?}"
    );
    assert!(
        (squeezed.iter().sum::<f32>() - 982.0).abs() < 0.01,
        "{squeezed:?}"
    );

    // Six bands in a short panel: even shares, never negative.
    let tight = split_sizes(300.0, 6, &[]);
    assert!(tight.iter().all(|s| *s > 0.0), "{tight:?}");
    assert_eq!(tight.len(), 6);
}

/// The count moves inside 2..=MAX and nowhere else, and turning the split off
/// and on again keeps the count the user chose.
#[test]
fn the_pane_count_stays_inside_its_range() {
    let mut state = TableViewState::default();
    assert!(!state.is_split());
    assert_eq!(state.split_panes(), 1);
    // Nothing to add to while the view is whole.
    assert!(!state.add_split_pane());

    state.set_split(true, false);
    assert!(state.is_split());
    assert_eq!(state.split_panes(), 2);
    // Two is the floor: below it the split is simply off, which is a
    // different action.
    assert!(!state.remove_split_pane());

    while state.add_split_pane() {}
    assert_eq!(state.split_panes(), super::MAX_SPLIT_PANES);
    assert!(!state.add_split_pane(), "the cap holds");

    // Flipping orientation keeps the bands: four stacked becomes four beside.
    state.set_split(true, true);
    assert_eq!(state.split_panes(), super::MAX_SPLIT_PANES);
    assert!(state.split_side_by_side);

    state.set_split(false, true);
    assert!(!state.is_split());
}

/// The regression this replaces: two bands that shared an axis showed the same
/// cells along it, so half the split was wasted. Every pane owns both offsets.
#[test]
fn every_pane_keeps_its_own_two_offsets() {
    let mut state = TableViewState::default();
    state.set_split(true, false);
    state.add_split_pane();
    assert_eq!(
        state.pane_scroll.len(),
        2,
        "one slot per pane after the first"
    );

    // Pane 0 reads the plain fields; the others are swapped in around their
    // own draw call, which is what `split::draw_table_split` does.
    state.scroll_x = 11.0;
    state.scroll_y = 22.0;
    state.pane_scroll[0] = (33.0, 44.0);
    state.pane_scroll[1] = (55.0, 66.0);

    for pane in 1..3 {
        super::split::swap_pane_scroll(&mut state, pane);
        let seen = (state.scroll_x, state.scroll_y);
        super::split::swap_pane_scroll(&mut state, pane);
        assert_eq!(
            seen,
            (11.0 + pane as f32 * 22.0, 22.0 + pane as f32 * 22.0),
            "pane {pane} draws with its own offsets, both axes"
        );
    }
    assert_eq!(
        (state.scroll_x, state.scroll_y),
        (11.0, 22.0),
        "and hands them back"
    );
    assert_eq!(state.pane_scroll, vec![(33.0, 44.0), (55.0, 66.0)]);
}

/// Dropping a pane must not leave a stale offset behind for a band that is no
/// longer drawn, nor a divider position the new count cannot use.
#[test]
fn changing_the_count_resizes_the_per_pane_state() {
    let mut state = TableViewState::default();
    state.set_split(true, false);
    state.add_split_pane();
    state.add_split_pane();
    assert_eq!(state.split_panes(), 4);
    assert_eq!(state.pane_scroll.len(), 3);

    state.remove_split_pane();
    assert_eq!(state.split_panes(), 3);
    assert_eq!(state.pane_scroll.len(), 2);
    assert!(
        state.split_fractions.is_empty(),
        "a changed count re-spaces the dividers evenly"
    );
}

/// A table tall and wide enough that every pane has somewhere to scroll.
fn scrollable_table() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = (0..12)
        .map(|c| crate::data::ColumnInfo {
            name: format!("col{c}"),
            data_type: "Utf8".into(),
        })
        .collect();
    t.rows = (0..400)
        .map(|r| {
            (0..12)
                .map(|c| crate::data::CellValue::String(format!("r{r}c{c}")))
                .collect()
        })
        .collect();
    t
}

/// A text field holds the keyboard, so a key press leaves the table alone. A
/// command picked in Find a command was asked for by name and still moves it.
#[test]
fn a_focused_text_field_holds_back_a_key_but_not_a_picked_command() {
    use crate::ui::shortcuts::{ShortcutAction, begin_frame, queue_command};
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let last = table.rows.len() - 1;
    let mut state = TableViewState::default();
    run_frame(&ctx, &mut table, &mut state, vec![])
        .textures_delta
        .clear();
    state.selected_cell = Some((0, 0));

    let field = egui::Id::new("a_text_field");
    egui::text_edit::TextEditState::default().store(&ctx, field);

    ctx.memory_mut(|m| m.request_focus(field));
    let key = egui::Event::Key {
        key: egui::Key::ArrowDown,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
    };
    run_frame(&ctx, &mut table, &mut state, vec![key])
        .textures_delta
        .clear();
    assert_eq!(state.selected_cell, Some((0, 0)), "the key is the field's");

    ctx.memory_mut(|m| m.request_focus(field));
    queue_command(ShortcutAction::JumpLastRow);
    begin_frame();
    run_frame(&ctx, &mut table, &mut state, vec![])
        .textures_delta
        .clear();
    begin_frame();
    assert_eq!(state.selected_cell, Some((last, 0)));
}

/// One headless frame of the split view with the given events. Returns the
/// per-pane vertical offsets afterwards, pane 0 first.
fn split_frame(
    ctx: &egui::Context,
    table: &mut DataTable,
    state: &mut TableViewState,
    events: Vec<egui::Event>,
) -> Vec<f32> {
    run_frame(ctx, table, state, events);
    std::iter::once(state.scroll_y)
        .chain(state.pane_scroll.iter().map(|(_, y)| *y))
        .collect()
}

/// One headless frame of the table with the given events, returning egui's
/// output so a test can read the cursor it asked the platform for.
fn run_frame(
    ctx: &egui::Context,
    table: &mut DataTable,
    state: &mut TableViewState,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    run_frame_searching(ctx, table, state, events, None)
}

/// The cells a highlight search found, the current one and what found them.
type Search<'a> = (
    &'a HashSet<(usize, usize)>,
    Option<(usize, usize)>,
    &'a crate::data::search::RowMatcher,
);

/// [`run_frame`] with a highlight search's matches.
fn run_frame_searching(
    ctx: &egui::Context,
    table: &mut DataTable,
    state: &mut TableViewState,
    events: Vec<egui::Event>,
    search: Option<Search<'_>>,
) -> egui::FullOutput {
    run_frame_at(ctx, table, state, events, search, 13.0)
}

/// [`run_frame_searching`] at a given font size, as zoom sets it.
fn run_frame_at(
    ctx: &egui::Context,
    table: &mut DataTable,
    state: &mut TableViewState,
    events: Vec<egui::Event>,
    search: Option<Search<'_>>,
    font_size: f32,
) -> egui::FullOutput {
    let look = Look {
        font_size,
        ..Look::default()
    };
    run_frame_as(ctx, table, state, events, search, &look)
}

/// What the app decides about how the table is shown.
struct Look {
    font_size: f32,
    hidden: HashSet<usize>,
    /// The rows a filter leaves, in display order; `None` = all.
    rows: Option<Vec<usize>>,
    line_breaks: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            font_size: 13.0,
            hidden: HashSet::new(),
            rows: None,
            line_breaks: false,
        }
    }
}

fn run_frame_as(
    ctx: &egui::Context,
    table: &mut DataTable,
    state: &mut TableViewState,
    events: Vec<egui::Event>,
    search: Option<Search<'_>>,
    look: &Look,
) -> egui::FullOutput {
    let all = || (0..table.rows.len()).collect();
    let filtered: Vec<usize> = look.rows.clone().unwrap_or_else(all);
    let shortcuts = crate::ui::shortcuts::Shortcuts::default();
    let empty_filters: std::collections::HashMap<usize, HashSet<String>> =
        std::collections::HashMap::new();
    let empty_cells: HashSet<(usize, usize)> = HashSet::new();
    let formats = std::collections::HashMap::new();
    let input = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(900.0, 900.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        let cx = TableCtx {
            theme_mode: ThemeMode::Dark,
            filtered_rows: &filtered,
            show_row_numbers: true,
            show_sequential_numbers: false,
            alternating_row_colors: false,
            negative_numbers_red: false,
            highlight_edits: false,
            font_size: look.font_size,
            cell_line_breaks: look.line_breaks,
            show_invisibles: false,
            shape_detail: Default::default(),
            clickable_links: false,
            binary_display_mode: crate::data::BinaryDisplayMode::default(),
            welcome_logo_texture: None,
            shortcuts: &shortcuts,
            readonly: false,
            cell_history_unavailable: None,
            folder_compare_labels: None,
            header_row_unavailable: None,
            hide_rows_unavailable: None,
            rows_behind_unavailable: &|_, _, _| None,
            column_filters: &empty_filters,
            hidden_columns: &look.hidden,
            thousands_separators: false,
            separator_style: crate::data::num_format::SeparatorStyle::default(),
            column_number_formats: &formats,
            search_matches: search.map_or(&empty_cells, |s| s.0),
            current_match: search.and_then(|s| s.1),
            search_matcher: search.map(|s| s.2),
            conditional_format_rules: &[],
            validation_violations: &empty_cells,
            outlier_cells: &empty_cells,
            handles_input: true,
            takes_wheel: true,
        };
        super::split::draw_table_split(ui, table, state, cx);
    });
    out.textures_delta.clear();
    out
}

/// One wheel notch downwards, optionally with Alt held.
///
/// Two events, because that is what a real backend sends: egui tracks the held
/// modifiers across frames from `ModifiersChanged` (a wheel event's own
/// `modifiers` field does not update them), and the split view reads the held
/// ones so the smoothed tail of a scroll stays in step with its start.
fn wheel(alt: bool) -> Vec<egui::Event> {
    let modifiers = egui::Modifiers {
        alt,
        ..Default::default()
    };
    vec![
        egui::Event::ModifiersChanged(modifiers),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -120.0),
            phase: egui::TouchPhase::Move,
            modifiers,
        },
    ]
}

/// The wheel belongs to the band the pointer is over, and to that band alone.
#[test]
fn the_wheel_scrolls_only_the_band_under_the_pointer() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    state.set_split(true, false);
    state.add_split_pane();

    // Lay the panes out once, then park the pointer in the middle band. With
    // 900 pixels and three bands, band 1 spans roughly y=300..600.
    split_frame(&ctx, &mut table, &mut state, vec![]);
    split_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(egui::pos2(400.0, 450.0))],
    );
    let before = split_frame(&ctx, &mut table, &mut state, vec![]);
    let after = split_frame(&ctx, &mut table, &mut state, wheel(false));

    assert!(
        after[1] > before[1],
        "the band under the pointer scrolls: {before:?} -> {after:?}"
    );
    assert_eq!(after[0], before[0], "the band above stays put: {after:?}");
    assert_eq!(after[2], before[2], "the band below stays put: {after:?}");
}

/// Alt is the "move them together" modifier: every band takes the same notch.
#[test]
fn alt_and_the_wheel_scroll_every_band() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    state.set_split(true, false);
    state.add_split_pane();

    split_frame(&ctx, &mut table, &mut state, vec![]);
    split_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(egui::pos2(400.0, 450.0))],
    );
    let before = split_frame(&ctx, &mut table, &mut state, vec![]);
    let after = split_frame(&ctx, &mut table, &mut state, wheel(true));

    for pane in 0..3 {
        assert!(
            after[pane] > before[pane],
            "band {pane} moves with Alt held: {before:?} -> {after:?}"
        );
    }
}

/// The reported bug: every pane's scrollbar was one widget, because egui gives
/// each `allocate_ui` child the same id. Grabbing any thumb dragged every band
/// at once and only the last one drawn could be aimed. Each pane is now salted
/// by index, so a thumb belongs to its own band.
#[test]
fn dragging_one_bands_scrollbar_leaves_the_others_alone() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    state.set_split(true, false);
    state.add_split_pane();

    // 900 pixels, three bands, two 6-pixel dividers: band 1 starts at 302.
    // Its scrollbar sits at the right edge, thumb at the top while unscrolled.
    let thumb = egui::pos2(894.0, 320.0);
    let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };

    split_frame(&ctx, &mut table, &mut state, vec![]);
    let before = split_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(thumb), press(thumb, true)],
    );
    let dragged = egui::pos2(894.0, 400.0);
    let after = split_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(dragged)],
    );
    split_frame(&ctx, &mut table, &mut state, vec![press(dragged, false)]);

    assert!(
        after[1] > before[1],
        "the grabbed band scrolls: {before:?} -> {after:?}"
    );
    assert_eq!(after[0], before[0], "the band above stays put: {after:?}");
    assert_eq!(after[2], before[2], "the band below stays put: {after:?}");
}

/// A cell legend explains one value in one column. Both halves of the lookup
/// matter: a column with no legend explains nothing, and a value that happens
/// to match a *different* column's legend must not pick it up. The quality
/// report has a `column_name` column, so a table whose column is literally
/// named `gaps` is not a contrived case.
#[test]
fn a_cell_legend_only_answers_for_its_own_column() {
    let state = TableViewState {
        cell_tooltips: vec![
            std::collections::HashMap::new(),
            [(
                "gaps".to_string(),
                "Time that should have rows.".to_string(),
            )]
            .into_iter()
            .collect(),
        ],
        ..Default::default()
    };

    let mut table = DataTable::empty();
    table.columns = vec![
        crate::data::ColumnInfo {
            name: "column_name".into(),
            data_type: "Utf8".into(),
        },
        crate::data::ColumnInfo {
            name: "calendar_verdict".into(),
            data_type: "Utf8".into(),
        },
    ];
    table.rows = vec![vec![
        crate::data::CellValue::String("gaps".into()),
        crate::data::CellValue::String("gaps".into()),
    ]];

    // Same text, two columns: only the one carrying the legend answers.
    assert_eq!(rows::cell_tooltip(&state, &table, 0, 0), None);
    assert_eq!(
        rows::cell_tooltip(&state, &table, 0, 1).as_deref(),
        Some("Time that should have rows.")
    );
}

/// An ordinary table carries no legend at all, and the lookup has to stay out
/// of the way rather than panic on the missing column entry.
#[test]
fn a_table_without_a_legend_has_no_cell_tooltips() {
    let state = TableViewState::default();
    let mut table = DataTable::empty();
    table.columns = vec![crate::data::ColumnInfo {
        name: "city".into(),
        data_type: "Utf8".into(),
    }];
    table.rows = vec![vec![crate::data::CellValue::String("gaps".into())]];

    assert_eq!(rows::cell_tooltip(&state, &table, 0, 0), None);
    // Out of range on both axes, which is what a stale index looks like.
    assert_eq!(rows::cell_tooltip(&state, &table, 9, 9), None);
}

/// Build the prefix sums headlessly with wrapping off, which is the mode the
/// row-resize feature has to work in: nothing is measured, so every row is
/// exactly the base height unless the user dragged one.
fn offsets_with(overrides: &[(usize, f32)], rows: usize, base: f32) -> Vec<f32> {
    let ctx = egui::Context::default();
    let mut table = DataTable::empty();
    table.columns = vec![crate::data::ColumnInfo {
        name: "c".into(),
        data_type: "Utf8".into(),
    }];
    table.rows = (0..rows)
        .map(|r| vec![crate::data::CellValue::String(format!("r{r}"))])
        .collect();
    let mut state = TableViewState {
        col_widths: vec![100.0],
        ..Default::default()
    };
    for &(row, h) in overrides {
        state.row_heights.insert(row, h);
    }
    state.invalidate_row_heights();
    let filtered: Vec<usize> = (0..rows).collect();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(400.0, 400.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        ensure_row_y_offsets(
            ui,
            &mut state,
            &table,
            &filtered,
            RowHeightOpts {
                font_size: 13.0,
                base_row_height: base,
                binary_display_mode: BinaryDisplayMode::Hex,
                hidden_columns: &HashSet::new(),
                wrap: false,
            },
            400.0,
        );
    });
    out.textures_delta.clear();
    state.row_y_offsets
}

/// A height the user dragged wins; every other row keeps the base height, and
/// the last entry is the height of the whole table.
#[test]
fn dragged_row_heights_feed_the_offsets_table() {
    let offsets = offsets_with(&[(1, 60.0), (3, 10.0)], 5, 20.0);

    assert_eq!(offsets.len(), 6, "one entry per row plus the closing total");
    // 20, 60, 20, 10, 20
    assert_eq!(offsets, vec![0.0, 20.0, 80.0, 100.0, 110.0, 130.0]);
}

/// With no overrides and wrapping off the table is uniform, so the prefix sums
/// have to agree with the plain `rows * height` the fast path uses.
#[test]
fn unresized_rows_all_get_the_base_height() {
    let offsets = offsets_with(&[], 4, 22.0);

    assert_eq!(offsets, vec![0.0, 22.0, 44.0, 66.0, 88.0]);
}

/// The scroll position is turned back into a row by binary search, and it has
/// to land on the row that actually covers the offset even when the rows in
/// front of it are all different heights.
#[test]
fn row_at_offset_handles_mixed_heights() {
    // Rows of 20, 60, 20, 10, 20 -> boundaries at 0, 20, 80, 100, 110, 130.
    let offsets = offsets_with(&[(1, 60.0), (3, 10.0)], 5, 20.0);

    assert_eq!(row_at_offset(&offsets, 0.0), 0);
    assert_eq!(row_at_offset(&offsets, 19.9), 0);
    assert_eq!(
        row_at_offset(&offsets, 20.0),
        1,
        "exactly on a seam is the row below"
    );
    assert_eq!(
        row_at_offset(&offsets, 79.0),
        1,
        "the tall row spans 20..80"
    );
    assert_eq!(row_at_offset(&offsets, 80.0), 2);
    assert_eq!(
        row_at_offset(&offsets, 105.0),
        3,
        "the short row spans 100..110"
    );
    assert_eq!(row_at_offset(&offsets, 129.0), 4);
}

/// Press on a row's bottom seam in the gutter, drag down, release. The seam
/// is a thin strip that the row-number cell (registered after it) overlaps on
/// both halves, so the test drives real pointer events through egui's hit
/// test rather than calling the height code directly.
fn drag_row_seam(
    rows_below_header: usize,
    dy: f32,
    batched: bool,
) -> (TableViewState, egui::CursorIcon) {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    let base = base_row_height(13.0);
    let seam_y = HEADER_HEIGHT + 1.0 + base * (rows_below_header as f32 + 1.0);
    let seam = egui::pos2(10.0, seam_y);
    let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    run_frame(&ctx, &mut table, &mut state, vec![]);
    let hover = run_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(seam)],
    );
    let cursor = hover.platform_output.cursor_icon;
    let target = egui::pos2(seam.x, seam.y + dy);
    // A fast mouse delivers the press and the first move inside one frame,
    // with the pointer already past the seam band when egui looks.
    let mut press_frame = vec![press(seam, true)];
    if batched {
        press_frame.push(egui::Event::PointerMoved(egui::pos2(seam.x, seam.y + 8.0)));
    }
    run_frame(&ctx, &mut table, &mut state, press_frame);
    run_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(target)],
    );
    run_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(target)],
    );
    run_frame(&ctx, &mut table, &mut state, vec![press(target, false)]);
    (state, cursor)
}

#[test]
fn dragging_a_row_seam_resizes_that_row_only() {
    let base = base_row_height(13.0);
    for row in [0usize, 1, 2, 5] {
        let (state, cursor) = drag_row_seam(row, 30.0, false);
        let got = state.row_heights.get(&row).copied();
        assert!(
            got.is_some_and(|h| (h - (base + 30.0)).abs() < 1.0),
            "row {row}: height {got:?}, expected ~{}; all heights {:?}",
            base + 30.0,
            state.row_heights
        );
        assert_eq!(
            state.row_heights.len(),
            1,
            "row {row}: only that row changed"
        );
        assert_eq!(
            cursor,
            egui::CursorIcon::ResizeVertical,
            "row {row}: hovering the seam shows the resize cursor"
        );
    }
}

#[test]
fn a_press_and_move_batched_into_one_frame_still_starts_the_drag() {
    let base = base_row_height(13.0);
    let (state, _) = drag_row_seam(2, 30.0, true);
    let got = state.row_heights.get(&2).copied();
    assert!(
        got.is_some_and(|h| (h - (base + 30.0)).abs() < 1.0),
        "height {got:?}, expected ~{}",
        base + 30.0
    );
}

/// The seam adopts a drag on the press frame, which must not eat the click
/// side of its own double-click, nor the row-number click beside it.
#[test]
fn seam_double_click_and_row_number_click_survive_the_drag_adoption() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    let base = base_row_height(13.0);
    state.row_heights.insert(2, base + 40.0);
    let seam = egui::pos2(10.0, HEADER_HEIGHT + 1.0 + base * 3.0 + 40.0);
    let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    run_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(seam)],
    );
    for _ in 0..2 {
        run_frame(&ctx, &mut table, &mut state, vec![press(seam, true)]);
        run_frame(&ctx, &mut table, &mut state, vec![press(seam, false)]);
    }
    assert!(
        !state.row_heights.contains_key(&2),
        "double-click drops the hand-set height: {:?}",
        state.row_heights
    );

    let row_number = egui::pos2(10.0, HEADER_HEIGHT + 1.0 + base * 1.5);
    run_frame(
        &ctx,
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(row_number)],
    );
    run_frame(&ctx, &mut table, &mut state, vec![press(row_number, true)]);
    run_frame(&ctx, &mut table, &mut state, vec![press(row_number, false)]);
    assert!(
        state.selected_rows.contains(&1),
        "row 1 selected: {:?}",
        state.selected_rows
    );
}

// --- facet popup -----------------------------------------------------

/// The popup lists the most common values and says how many it left out.
/// It computes nothing itself: the rows come from `value_frequency`, the
/// same engine behind the Value frequency tab, so the two can never report
/// different counts for the same column.
#[test]
fn facet_rows_come_from_value_frequency_capped_at_the_top_n() {
    use crate::data::value_frequency::{BinningMode, compute_value_frequency};
    use crate::data::{CellValue, ColumnInfo, DataTable};

    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "city".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = (0..120)
        .map(|i| vec![CellValue::String(format!("city{}", i % 60))])
        .collect();

    let vf = compute_value_frequency(&t, 0, Some(FACET_POPUP_TOP_N), BinningMode::None)
        .expect("column exists");
    assert_eq!(vf.rows.len(), FACET_POPUP_TOP_N, "popup shows the top N");
    assert_eq!(vf.unique_count, 60, "but reports the true distinct count");
    assert_eq!(
        facet_hidden_count(&vf),
        10,
        "and says how many are not shown"
    );
}

/// A column with fewer distinct values than the cap hides nothing, so the
/// popup must not offer a search box for values that are all on screen.
#[test]
fn a_short_column_hides_nothing() {
    use crate::data::value_frequency::{BinningMode, compute_value_frequency};
    use crate::data::{CellValue, ColumnInfo, DataTable};

    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "flag".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = (0..40)
        .map(|i| {
            vec![CellValue::String(
                if i % 2 == 0 { "yes" } else { "no" }.into(),
            )]
        })
        .collect();

    let vf = compute_value_frequency(&t, 0, Some(FACET_POPUP_TOP_N), BinningMode::None)
        .expect("column exists");
    assert_eq!(vf.rows.len(), 2);
    assert_eq!(facet_hidden_count(&vf), 0, "nothing was left out");
}

/// Empty cells have their own line and count. Without it, unticking any value
/// also hid the rows with an empty cell, and nothing said so.
#[test]
fn the_popup_lists_empty_cells() {
    use crate::data::{CellValue, ColumnInfo, DataTable};

    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "amount".into(),
        data_type: "Int64".into(),
    }];
    t.rows = [Some(50), None, Some(150), None, Some(99)]
        .map(|v| vec![v.map_or(CellValue::Null, CellValue::Int)])
        .into();
    let mut state = TableViewState {
        facet_col: Some(0),
        facet_needs_seed: true,
        ..Default::default()
    };
    let ctx = egui::Context::default();
    run_frame(&ctx, &mut t, &mut state, vec![]);
    let out = run_frame(&ctx, &mut t, &mut state, vec![]);

    assert_eq!(state.facet_rows[0], (String::new(), 2), "by count");
    assert_eq!(state.facet_unique, 4, "50, 99, 150 and empty");
    let painted = format!("{:?}", out.shapes);
    assert!(painted.contains("(empty)  (2)"), "named, not a blank line");

    state.facet_ticked.remove("50");
    let result = facet_result(0, state.facet_ticked.clone(), state.facet_unique);
    assert!(!result.cleared);
    assert!(result.allowed.contains(""), "{:?}", result.allowed);

    // A search lists what contains its text, which an empty cell does not.
    state.facet_search = "9".into();
    let out = run_frame(&ctx, &mut t, &mut state, vec![]);
    assert!(!format!("{:?}", out.shapes).contains("(empty)"));
}

/// Applying every value is the same as no filter at all. Writing an
/// all-inclusive allow-set instead would leave the column looking filtered
/// (chip, header dot) while hiding nothing, so the popup reports it as a
/// clear.
#[test]
fn selecting_every_value_is_a_clear_not_a_filter() {
    let all: std::collections::HashSet<String> =
        ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
    let result = facet_result(1, all, 3);
    assert!(result.cleared, "every value ticked means no filter");

    let some: std::collections::HashSet<String> =
        ["a", "b"].iter().map(|s| s.to_string()).collect();
    let result = facet_result(1, some.clone(), 3);
    assert!(!result.cleared);
    assert_eq!(result.allowed, some);
}

/// The popup lists only the top N, so on a high-cardinality column ticking
/// every row on screen is a real filter, not a clear. Measuring against the
/// listed rows instead of the column's distinct count silently threw the
/// filter away in exactly the case the popup exists for.
#[test]
fn ticking_every_listed_value_still_filters_a_wider_column() {
    let ticked: std::collections::HashSet<String> =
        (0..FACET_POPUP_TOP_N).map(|i| format!("v{i}")).collect();
    let result = facet_result(1, ticked.clone(), 900);
    assert!(!result.cleared, "50 of 900 values is a filter");
    assert_eq!(result.allowed, ticked);
}

/// Ticking nothing is also a clear rather than a filter that hides every
/// row: an empty allow-set would leave the user staring at an empty table
/// with no obvious way back.
#[test]
fn selecting_nothing_is_a_clear_too() {
    let result = facet_result(1, std::collections::HashSet::new(), 3);
    assert!(
        result.cleared,
        "an empty selection clears instead of hiding everything"
    );
}

#[test]
fn an_external_popup_asks_until_the_app_answers() {
    let mut state = TableViewState {
        facet_search: " ap".into(),
        ..Default::default()
    };
    assert_eq!(
        facet_values_needed(&state, 2),
        None,
        "the popup counts by itself"
    );
    state.facet_external = true;
    // Trimmed: "ap" and " ap" are one query.
    assert_eq!(facet_values_needed(&state, 2), Some((2, "ap".to_string())));
    state.facet_cache_key = Some((2, "ap".to_string()));
    assert_eq!(facet_values_needed(&state, 2), None, "answered");
    assert_eq!(
        facet_values_needed(&state, 3),
        Some((3, "ap".to_string())),
        "another column"
    );
    // Shapes come from the loaded rows: only the unsearched list is wanted.
    state.facet_shapes_mode = true;
    assert_eq!(facet_values_needed(&state, 2), Some((2, String::new())));
}

#[test]
fn a_read_only_tab_keeps_every_way_of_reading_and_no_edit() {
    let edits = TableInteraction {
        col_drag_move: Some((0, 1)),
        ctx_insert_row: true,
        ctx_delete_row: true,
        ctx_insert_column: true,
        ctx_delete_columns: vec![0, 2],
        ctx_move_row_up: true,
        ctx_move_row_down: true,
        ctx_move_col_left: true,
        ctx_move_col_right: true,
        ctx_cut: true,
        ctx_paste: true,
        paste_text: Some("x".into()),
        rename_column: Some((0, "x".into())),
        change_col_type: Some((vec![0], crate::data::retype::TargetType::ALL[0])),
        ctx_use_header_rows: Some((0, 0)),
        sort_rows_asc_by: Some(1),
        ctx_copy: true,
        ctx_hide_column: Some(2),
        set_mark: Some((vec![MarkKey::Column(0)], MarkColor::Red)),
        ..Default::default()
    }
    .without_edits();
    assert!(edits.col_drag_move.is_none());
    assert!(!edits.ctx_insert_row && !edits.ctx_delete_row && !edits.ctx_insert_column);
    assert!(edits.ctx_delete_columns.is_empty());
    assert!(!edits.ctx_move_row_up && !edits.ctx_move_row_down);
    assert!(!edits.ctx_move_col_left && !edits.ctx_move_col_right);
    assert!(!edits.ctx_cut && !edits.ctx_paste && edits.paste_text.is_none());
    assert!(edits.rename_column.is_none() && edits.change_col_type.is_none());
    assert!(edits.ctx_use_header_rows.is_none());
    // Reading stays: sorting, copying, hiding, marking.
    assert_eq!(edits.sort_rows_asc_by, Some(1));
    assert!(edits.ctx_copy);
    assert_eq!(edits.ctx_hide_column, Some(2));
    assert!(edits.set_mark.is_some());
}

/// With line breaks on, only the rows in view are laid out: measuring every
/// row at once is what ran a five-million-row table out of memory. Rows
/// further down count as the base height until they come into view.
#[test]
fn line_breaks_measure_only_the_rows_in_view() {
    let ctx = egui::Context::default();
    let rows = 100_000;
    let mut table = DataTable::empty();
    table.columns = vec![crate::data::ColumnInfo {
        name: "c".into(),
        data_type: "Utf8".into(),
    }];
    table.rows = (0..rows)
        .map(|r| {
            vec![crate::data::CellValue::String(format!(
                "{r}\nsecond\nthird"
            ))]
        })
        .collect();
    let mut state = TableViewState {
        col_widths: vec![100.0],
        ..Default::default()
    };
    state.invalidate_row_heights();
    let filtered: Vec<usize> = (0..rows).collect();
    let base = 20.0;
    let frame = |state: &mut TableViewState| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ensure_row_y_offsets(
                ui,
                state,
                &table,
                &filtered,
                RowHeightOpts {
                    font_size: 13.0,
                    base_row_height: base,
                    binary_display_mode: BinaryDisplayMode::Hex,
                    hidden_columns: &HashSet::new(),
                    wrap: true,
                },
                400.0,
            );
        });
        out.textures_delta.clear();
    };
    frame(&mut state);

    let measured = state.measured_heights.iter().filter(|h| **h > 0.0).count();
    assert!(
        (1..=25).contains(&measured),
        "a 400 px view holds about 20 base rows, not {measured}"
    );
    let tall = state.row_y_offsets[1];
    assert!(tall > base, "the first row is three lines tall");
    let total = state.row_y_offsets[rows];
    let unseen = (rows - measured) as f32 * base;
    assert!(
        (total - unseen - measured as f32 * tall).abs() < 1.0,
        "unseen rows count as the base height"
    );

    // Scrolling down measures the rows that come into view, and only those.
    state.scroll_y = state.row_y_offsets[50_000];
    frame(&mut state);
    assert!(state.measured_heights[50_000] > 0.0);
    assert_eq!(state.measured_heights[30_000], 0.0);
    // Scrolling up into rows not seen yet: they grow as they are measured,
    // and the row being looked at must move by the scroll alone, not jump
    // down by what the rows above it grew.
    let before = state.row_y_offsets[50_000] - state.scroll_y;
    state.scroll_y -= 3.0 * base;
    frame(&mut state);
    let after = state.row_y_offsets[50_000] - state.scroll_y;
    assert!(
        state.measured_heights[49_998] > 0.0,
        "the rows above were measured"
    );
    assert!(
        (after - before - 3.0 * base).abs() < 0.5,
        "moved {} for a {} scroll",
        after - before,
        3.0 * base
    );
    // Shifting the offsets below each grown row must agree with adding the
    // heights up from scratch.
    let mut sum = 0.0;
    for (i, h) in state.measured_heights.iter().enumerate() {
        assert!((state.row_y_offsets[i] - sum).abs() < 0.5, "offset {i}");
        sum += if *h > 0.0 { *h } else { base };
    }
}

/// A search marks the text it matched inside a cell, not the whole cell:
/// "aach" in "Aachen city" paints behind "Aach" and nowhere else.
#[test]
fn a_search_marks_the_matched_text_not_the_whole_cell() {
    let ctx = egui::Context::default();
    let mut table = DataTable::empty();
    table.columns = vec![crate::data::ColumnInfo {
        name: "city".into(),
        data_type: "Utf8".into(),
    }];
    table.rows = vec![vec![crate::data::CellValue::String("Aachen city".into())]];
    let mut state = TableViewState::default();
    let matches: HashSet<(usize, usize)> = [(0, 0)].into_iter().collect();
    let matcher = crate::data::search::RowMatcher::with_options(
        "aach",
        crate::data::SearchMode::Plain,
        false,
        false,
    );
    let (tint, _) = crate::ui::search_highlight::highlight_colors(
        &crate::ui::theme::ThemeColors::for_mode(ThemeMode::Dark),
    );
    let mut out = None;
    for _ in 0..2 {
        out = Some(run_frame_searching(
            &ctx,
            &mut table,
            &mut state,
            Vec::new(),
            Some((&matches, None, &matcher)),
        ));
    }
    let shapes = out.unwrap().shapes;
    let galley = shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == "Aachen city" => Some(t.galley.clone()),
            _ => None,
        })
        .expect("the cell is drawn");
    let marked: Vec<&str> = galley
        .job
        .sections
        .iter()
        .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
        .map(|s| &galley.job.text[s.byte_range.start.0..s.byte_range.end.0])
        .collect();
    assert_eq!(marked, vec!["Aach"]);
    let whole_cell = shapes
        .iter()
        .any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == tint));
    assert!(!whole_cell, "the whole cell is still tinted");
}

/// Fit all columns shows every title and type whole, and fits a value far
/// below the rows on screen. The title was measured in the cell font and
/// without the funnel beside it, the type without funnel or arrows, and only
/// the first 5,000 rows were looked at.
#[test]
fn fit_all_columns_shows_titles_types_and_far_values_whole() {
    use crate::data::{CellValue, ColumnInfo};
    let title = "WWW MMM Quarterly Gross Margin WWW";
    let long_type = "Timestamp(Microsecond, Some(\"Europe/Berlin\"))";
    // The header shows only the zone.
    let shown_type = "Timestamp(Europe/Berlin)";
    let far = "a value that only turns up six thousand rows down the table";
    let ctx = egui::Context::default();
    let mut table = DataTable::empty();
    table.columns = vec![
        ColumnInfo {
            name: title.into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "at".into(),
            data_type: long_type.into(),
        },
        ColumnInfo {
            name: "note".into(),
            data_type: "Utf8".into(),
        },
    ];
    table.rows = (0..6_500)
        .map(|r| {
            let note = if r == 6_000 { far } else { "x" };
            vec![
                CellValue::String("a".into()),
                CellValue::String("b".into()),
                CellValue::String(note.into()),
            ]
        })
        .collect();
    let mut state = TableViewState {
        fit_all_columns_requested: true,
        ..Default::default()
    };
    let mut out = None;
    for _ in 0..2 {
        out = Some(run_frame(&ctx, &mut table, &mut state, Vec::new()));
    }
    let shapes = out.unwrap().shapes;
    for text in [title, shown_type] {
        let (painted, clip) = shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some((t.visual_bounding_rect(), c.clip_rect))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{text} is not drawn"));
        assert!(
            painted.right() <= clip.right() + 0.5,
            "{text} is cut: text ends at {}, its clip at {}",
            painted.right(),
            clip.right()
        );
    }
    let far_width = ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            far.to_string(),
            egui::FontId::new(13.0, egui::FontFamily::Monospace),
            egui::Color32::WHITE,
        )
        .size()
        .x
    });
    assert!(
        state.col_widths[2] >= far_width + 12.0,
        "the far value needs {far_width}, the column got {}",
        state.col_widths[2]
    );
}

/// A press or a release of the left button at `pos`.
fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// A column of values is typed without the mouse: one click picks the cell,
/// a typed character starts the edit and stays in it, Enter stores the value
/// and goes on to the row below. Before, every cell wanted its own double
/// click.
#[test]
fn typing_edits_the_selected_cell_and_enter_goes_one_row_down() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    let frame = |table: &mut DataTable, state: &mut TableViewState, events| {
        run_frame(&ctx, table, state, events);
    };
    let text = |t: &str| vec![egui::Event::Text(t.to_string())];
    let enter = || {
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    frame(&mut table, &mut state, vec![]);

    // Not clicked into yet: the key is somebody else's.
    state.selected_cell = Some((0, 0));
    frame(&mut table, &mut state, text("9"));
    assert!(state.editing_cell.is_none(), "typed without a click first");
    state.selected_cell = None;

    let cell = egui::pos2(300.0, 100.0);
    frame(
        &mut table,
        &mut state,
        vec![egui::Event::PointerMoved(cell)],
    );
    frame(&mut table, &mut state, vec![button(cell, true)]);
    frame(&mut table, &mut state, vec![button(cell, false)]);
    let (row, col) = state.selected_cell.expect("the click selects a cell");

    frame(&mut table, &mut state, text("4"));
    assert_eq!(state.editing_cell, Some((row, col, "4".to_string())));
    // The second key lands behind the first instead of replacing it.
    frame(&mut table, &mut state, text("2"));
    assert_eq!(state.editing_cell, Some((row, col, "42".to_string())));

    frame(&mut table, &mut state, enter());
    assert!(state.editing_cell.is_none(), "Enter ends the edit");
    assert_eq!(
        table.get(row, col).map(|v| v.to_string()),
        Some("42".into())
    );
    frame(&mut table, &mut state, vec![]);
    assert_eq!(state.selected_cell, Some((row + 1, col)));

    // And the next value goes straight into the row below.
    frame(&mut table, &mut state, text("7"));
    assert_eq!(state.editing_cell, Some((row + 1, col, "7".to_string())));
}

/// Zoom grows the font, so the header's three lines (index, title, type) grow
/// with it. A header of fixed height laid the title over the type line from
/// about 150% on (user, 2026-11-18).
#[test]
fn a_zoomed_header_keeps_its_three_lines_apart() {
    for font_size in [13.0_f32, 19.5, 26.0, 39.0, 65.0] {
        let ctx = egui::Context::default();
        let mut table = scrollable_table();
        let mut state = TableViewState::default();
        run_frame_at(&ctx, &mut table, &mut state, vec![], None, font_size);
        let out = run_frame_at(&ctx, &mut table, &mut state, vec![], None, font_size);
        let line = |text: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{text:?} is painted at {font_size}"))
        };
        let (index, title, kind) = (line("A (1)"), line("col0"), line("Utf8"));
        assert!(
            index.bottom() <= title.top() + 0.5,
            "index over title at {font_size}: {index:?} {title:?}"
        );
        assert!(
            title.bottom() <= kind.top() + 0.5,
            "title over type at {font_size}: {title:?} {kind:?}"
        );
        assert!(
            index.top() >= 0.0,
            "the header starts at the panel's top at {font_size}: {index:?}"
        );
    }
}

/// The columns in view are the ones a walk over all of them would paint, at
/// the same place, and only those.
#[test]
fn columns_in_view_are_the_ones_a_full_walk_paints() {
    let widths: Vec<f32> = (0..400).map(|i| 60.0 + (i * 37 % 90) as f32).collect();
    let hidden = HashSet::from([0, 5, 6, 200]);
    let data = egui::Rangef::new(50.0, 900.0);
    for frozen in [0, 2, 7] {
        let band = frozen_band_width(&widths, &hidden, frozen);
        for scroll_x in [0.0, 33.5, 4_000.0, 20_000.0, 1e9] {
            let mut want = Vec::new();
            let (mut fixed, mut moving) = (data.min, data.min + band - scroll_x);
            for (i, w) in widths.iter().enumerate() {
                if hidden.contains(&i) {
                    continue;
                }
                let x = if i < frozen { &mut fixed } else { &mut moving };
                let seen = *x + w > data.min + band && *x < data.max;
                if i < frozen || seen {
                    want.push((i, *x));
                }
                *x += w;
            }
            let got = columns_in_view(&widths, &hidden, frozen, data, scroll_x);
            for (i, x) in &want {
                let place = got.iter().find(|c| c.0 == *i).map(|c| c.1);
                assert!(
                    place.is_some_and(|p| (p - x).abs() < 0.1),
                    "column {i} at {x}, not {place:?} (frozen {frozen}, scrolled {scroll_x})"
                );
            }
            // At most one more on each side, for the handle on its edge.
            assert!(
                got.len() <= want.len() + 2,
                "{} of {}",
                got.len(),
                want.len()
            );
        }
    }
}

/// A million columns: a handful is drawn, and the last one sits at the right
/// edge once scrolled there.
#[test]
fn a_million_columns_scroll_to_the_last_one() {
    let widths = vec![101.0; 1_000_000];
    let data = egui::Rangef::new(0.0, 1000.0);
    let end = (widths.len() as f64 * 101.0 - 1000.0) as f32;
    let got = columns_in_view(&widths, &HashSet::new(), 0, data, end);
    assert!(got.len() < 13, "{}", got.len());
    let (last, x) = *got.last().unwrap();
    assert_eq!(last, 999_999);
    assert!((x + 101.0 - 1000.0).abs() < 8.0, "{x}");
}

/// A jump to a cell brings that cell onto the screen, whatever is hidden,
/// frozen, filtered or wrapped. The callers used to add up the widths on their
/// own: hidden columns took the view too far, frozen ones covered the cell.
#[test]
fn a_cell_jumped_to_is_on_the_screen() {
    let mut table = scrollable_table();
    let backwards = || Some((0..400).rev().filter(|r| r % 3 != 1).collect());
    for frozen in [0, 2] {
        for hidden in [HashSet::new(), (3..8).collect(), HashSet::from([0, 1, 10])] {
            for rows in [None, backwards()] {
                for line_breaks in [false, true] {
                    let ctx = egui::Context::default();
                    let mut state = TableViewState {
                        frozen_cols: frozen,
                        ..Default::default()
                    };
                    let look = Look {
                        hidden: hidden.clone(),
                        rows: rows.clone(),
                        line_breaks,
                        ..Look::default()
                    };
                    let mut frame = |state: &mut TableViewState| {
                        run_frame_as(&ctx, &mut table, state, vec![], None, &look)
                    };
                    frame(&mut state);
                    for (row, col) in [(200, 11), (200, 2), (399, 9), (0, 8), (302, 11)] {
                        if hidden.contains(&col) {
                            continue;
                        }
                        state.show_cell(row, col);
                        frame(&mut state);
                        let out = frame(&mut state);
                        let cell = format!("r{row}c{col}");
                        let whole = out.shapes.iter().any(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == cell => {
                                let text = t.galley.rect.translate(t.pos.to_vec2());
                                s.clip_rect.contains_rect(text)
                            }
                            _ => false,
                        });
                        assert!(
                            whole,
                            "{cell} is not in view: {frozen} frozen, hidden {hidden:?}, \
                             filtered {}, line breaks {line_breaks}",
                            rows.is_some()
                        );
                    }
                }
            }
        }
    }
}

/// With seven of twelve columns hidden the rest fits the window, so there is
/// nothing to scroll sideways: not by the wheel, not by a jump.
#[test]
fn hidden_columns_leave_nothing_to_scroll_to() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    let look = Look {
        hidden: (2..9).collect(),
        ..Look::default()
    };
    let right = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(-900.0, 0.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    };
    let over = egui::Event::PointerMoved(egui::pos2(300.0, 300.0));
    run_frame_as(&ctx, &mut table, &mut state, vec![over], None, &look);
    state.show_cell(0, 11);
    for events in [vec![], vec![right], vec![], vec![]] {
        run_frame_as(&ctx, &mut table, &mut state, events, None, &look);
        assert_eq!(state.scroll_x, 0.0);
    }
}

/// Left and right step over hidden columns. The selection used to land on one
/// and vanish, and typing then changed a cell nobody saw.
#[test]
fn the_arrow_keys_step_over_hidden_columns() {
    let ctx = egui::Context::default();
    let mut table = scrollable_table();
    let mut state = TableViewState::default();
    let look = Look {
        hidden: HashSet::from([0, 3, 4, 11]),
        ..Look::default()
    };
    let press = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers::COMMAND;
    let far = ctrl | egui::Modifiers::SHIFT;
    let (left, right) = (egui::Key::ArrowLeft, egui::Key::ArrowRight);
    state.selected_cell = Some((5, 2));
    for (key, modifiers, col) in [
        (right, none, 5),
        (left, none, 2),
        (left, none, 1),
        (left, none, 1),
        (right, far, 10),
        (right, none, 10),
        (left, far, 1),
    ] {
        let events = vec![press(key, modifiers)];
        run_frame_as(&ctx, &mut table, &mut state, events, None, &look);
        assert_eq!(state.selected_cell, Some((5, col)), "{key:?} {modifiers:?}");
    }
    // Growing a selection cell by cell, and column by column.
    state.selected_cell = Some((5, 2));
    let grow = || vec![press(right, ctrl)];
    run_frame_as(&ctx, &mut table, &mut state, grow(), None, &look);
    assert_eq!(state.selected_cells, HashSet::from([(5, 2), (5, 5)]));
    state.selected_cells.clear();
    state.selected_cols = HashSet::from([2]);
    run_frame_as(&ctx, &mut table, &mut state, grow(), None, &look);
    assert_eq!(state.selected_cols, HashSet::from([2, 5]));
}

/// A dragged column is dropped where the pointer is, not further left by the
/// width of what is hidden in between.
#[test]
fn a_dragged_column_never_lands_on_a_hidden_one() {
    let widths = [100.0; 8];
    let hidden = HashSet::from([1, 2, 5]);
    // On screen: 0 | 3 | 4 | 6 | 7, a hundred pixels each.
    for (rel_x, want) in [(10.0, 0), (110.0, 3), (210.0, 4), (310.0, 6), (900.0, 7)] {
        assert_eq!(drag_target_at_x(rel_x, &widths, &hidden, 0, 0.0, 0.0), want);
    }
    // Two frozen, one of them hidden: the band is one column wide.
    assert_eq!(drag_target_at_x(10.0, &widths, &hidden, 2, 100.0, 300.0), 0);
    assert_eq!(drag_target_at_x(110.0, &widths, &hidden, 2, 100.0, 0.0), 3);
}

/// Two hundred rows, the second column four lines high in every one.
fn tall_table() -> DataTable {
    let mut t = scrollable_table();
    for (r, row) in t.rows.iter_mut().enumerate() {
        row[1] = crate::data::CellValue::String(format!("{r}\nb\nc\nd"));
    }
    t
}

/// The row at the top of the view and how much of it is scrolled away.
fn top_of_view(state: &TableViewState) -> (usize, f32) {
    let row = row_at_offset(&state.row_y_offsets, state.scroll_y);
    (row, state.scroll_y - state.row_y_offsets[row])
}

/// Text in a hidden column made its row tall for no reason anyone could see.
#[test]
fn a_hidden_column_does_not_make_rows_tall() {
    let ctx = egui::Context::default();
    let mut table = tall_table();
    let mut state = TableViewState::default();
    let mut look = Look {
        line_breaks: true,
        ..Look::default()
    };
    let mut height = |look: &Look| {
        run_frame_as(&ctx, &mut table, &mut state, vec![], None, look);
        state.row_y_offsets[1]
    };
    let tall = height(&look);
    look.hidden = HashSet::from([1]);
    assert_eq!(height(&look), 26.0, "one line");
    look.hidden = HashSet::from([2]);
    assert_eq!(height(&look), tall, "shown again, another one hidden");
    look.hidden.clear();
    assert_eq!(height(&look), tall);
}

/// Measuring the heights again, after an edit, a column resize or a hidden
/// column, leaves the rows the user is looking at where they are. Rows above
/// went back to one line each, and the view landed far further down.
#[test]
fn measuring_again_does_not_move_the_view() {
    let ctx = egui::Context::default();
    let mut table = tall_table();
    let mut state = TableViewState::default();
    let mut look = Look {
        line_breaks: true,
        ..Look::default()
    };
    // Down to about row 60, every row on the way measured.
    for y in 0..12 {
        state.scroll_y = y as f32 * 400.0;
        run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
    }
    let before = top_of_view(&state);
    assert!(before.0 > 40 && before.1 > 1.0, "{before:?}");
    for _ in 0..3 {
        state.invalidate_row_heights();
        run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
        let after = top_of_view(&state);
        assert_eq!(after.0, before.0);
        assert!((after.1 - before.1).abs() < 0.5, "{before:?} {after:?}");
    }
    look.hidden = HashSet::from([1]);
    run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
    assert_eq!(top_of_view(&state).0, before.0, "hiding a column");
    look.hidden.clear();
    run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
    assert_eq!(top_of_view(&state).0, before.0, "showing it again");
    look.line_breaks = false;
    run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
    assert_eq!(state.scroll_y, before.0 as f32 * 26.0, "line breaks off");
    look.line_breaks = true;
    run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
    assert_eq!(top_of_view(&state), (before.0, 0.0), "and on");
    // A filter that leaves fewer rows shows the end of what is left.
    look.rows = Some((0..30).collect());
    for _ in 0..3 {
        run_frame_as(&ctx, &mut table, &mut state, vec![], None, &look);
    }
    assert!((5..30).contains(&top_of_view(&state).0));
}

/// In a split view every part keeps its own row, also when rows above it are
/// measured for the first time in another part.
#[test]
fn measuring_again_moves_no_part_of_a_split_view() {
    let ctx = egui::Context::default();
    let mut table = tall_table();
    let mut state = TableViewState::default();
    state.set_split(true, false);
    state.add_split_pane();
    let look = Look {
        line_breaks: true,
        ..Look::default()
    };
    let mut frame = |state: &mut TableViewState| {
        run_frame_as(&ctx, &mut table, state, vec![], None, &look);
        let ys = std::iter::once(state.scroll_y).chain(state.pane_scroll.iter().map(|p| p.1));
        ys.map(|y| row_at_offset(&state.row_y_offsets, y))
            .collect::<Vec<_>>()
    };
    frame(&mut state);
    state.scroll_y = state.row_y_offsets[20];
    state.pane_scroll[0].1 = state.row_y_offsets[90];
    state.pane_scroll[1].1 = state.row_y_offsets[50];
    for _ in 0..3 {
        assert_eq!(frame(&mut state), [20, 90, 50]);
        state.invalidate_row_heights();
    }
}
