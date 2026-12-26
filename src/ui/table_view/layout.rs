//! Pure layout arithmetic for the grid: scrolling a cell into view, the
//! frozen band, drag targets, and the variable row-height prefix sums.

use egui::Ui;

use super::*;
use crate::data::{BinaryDisplayMode, DataTable};

/// Scroll vertically so the given display-row index stays visible.
pub(super) fn scroll_row_into_view(
    state: &mut TableViewState,
    display_idx: usize,
    row_height: f32,
    data_area_height: f32,
    max_scroll_y: f32,
) {
    let (row_top, row_bottom) = if state.row_y_offsets.len() > display_idx {
        let top = state.row_y_offsets[display_idx];
        let bottom = if display_idx + 1 < state.row_y_offsets.len() {
            state.row_y_offsets[display_idx + 1]
        } else {
            top + row_height
        };
        (top, bottom)
    } else {
        let top = display_idx as f32 * row_height;
        (top, top + row_height)
    };
    if row_top < state.scroll_y {
        state.scroll_y = row_top;
    } else if row_bottom > state.scroll_y + data_area_height {
        state.scroll_y = row_bottom - data_area_height;
    }
    state.scroll_y = state.scroll_y.clamp(0.0, max_scroll_y);
}

/// The columns on screen with their widths: a hidden one takes none. Every sum
/// of widths starts here, or the view scrolls past what it was asked to show.
pub(super) fn shown_widths<'a>(
    col_widths: &'a [f32],
    hidden_columns: &'a HashSet<usize>,
) -> impl Iterator<Item = (usize, f32)> + 'a {
    let widths = col_widths.iter().copied().enumerate();
    widths.filter(|(i, _)| !hidden_columns.contains(i))
}

/// Scroll horizontally so the given column index stays visible. Frozen
/// columns are always visible, so they never move the scroll; for the rest
/// the visible window starts after the frozen band.
pub(super) fn scroll_col_into_view(
    state: &mut TableViewState,
    col_idx: usize,
    hidden_columns: &HashSet<usize>,
    view_width: f32,
    max_scroll_x: f32,
    frozen_cols: usize,
    frozen_width: f32,
) {
    if col_idx < frozen_cols {
        state.scroll_x = state.scroll_x.clamp(0.0, max_scroll_x);
        return;
    }
    let col_left = shown_widths(&state.col_widths, hidden_columns)
        .skip_while(|(i, _)| *i < frozen_cols)
        .take_while(|(i, _)| *i < col_idx)
        .map(|(_, w)| f64::from(w))
        .sum::<f64>() as f32;
    let width = state.col_widths.get(col_idx).copied();
    let col_right = col_left + width.unwrap_or(DEFAULT_COL_WIDTH);
    let window = view_width - state.row_number_width - frozen_width;
    if col_left < state.scroll_x {
        state.scroll_x = col_left;
    } else if col_right > state.scroll_x + window {
        state.scroll_x = col_right - window;
    }
    state.scroll_x = state.scroll_x.clamp(0.0, max_scroll_x);
}

/// Width of the frozen band: what is shown of the first `frozen_cols` columns.
pub(super) fn frozen_band_width(
    col_widths: &[f32],
    hidden_columns: &HashSet<usize>,
    frozen_cols: usize,
) -> f32 {
    shown_widths(col_widths, hidden_columns)
        .take_while(|(i, _)| *i < frozen_cols)
        .map(|(_, w)| w)
        .sum()
}

/// The columns that can be seen in this frame, with the left edge of each: the
/// frozen band, then the scrolled columns that reach into `data` (the panel
/// right of the row numbers). Hidden ones are left out.
///
/// Header and rows walk this list, never all columns: laying out the headers
/// nobody sees took a table of a million columns 1.6 seconds a frame and 7 GB.
/// Added up in `f64`, since an `f32` past 16 million pixels loses part of every
/// width and the columns drift away from the scrollbar.
pub(super) fn columns_in_view(
    col_widths: &[f32],
    hidden_columns: &HashSet<usize>,
    frozen_cols: usize,
    data: egui::Rangef,
    scroll_x: f32,
) -> Vec<(usize, f32)> {
    let mut cols = Vec::new();
    let mut x = f64::from(data.min);
    let mut left = x;
    for (i, &w) in col_widths.iter().enumerate() {
        if i == frozen_cols {
            left = x;
            x -= f64::from(scroll_x);
        }
        let frozen = i < frozen_cols;
        // The resize handle reaches over the column's own edge.
        if !frozen && x > f64::from(data.max + RESIZE_HANDLE_WIDTH) {
            break;
        }
        if hidden_columns.contains(&i) {
            continue;
        }
        let right = x + f64::from(w);
        if frozen || right + f64::from(RESIZE_HANDLE_WIDTH) >= left {
            cols.push((i, x as f32));
        }
        x = right;
    }
    cols
}

/// Map a pointer x (relative to the data-area origin, i.e. just right of the
/// row-number gutter) to the drag-drop target column, honouring the frozen
/// band: frozen columns sit at fixed positions, scrolled ones shift by
/// `scroll_x`. Uses the same midpoint rule the drag-reorder code always used;
/// with `frozen_cols == 0` it reproduces the original arithmetic exactly.
/// A hidden column is never a target: nobody can point at it.
pub(super) fn drag_target_at_x(
    rel_x: f32,
    col_widths: &[f32],
    hidden_columns: &HashSet<usize>,
    frozen_cols: usize,
    frozen_width: f32,
    scroll_x: f32,
) -> usize {
    let n = col_widths.len();
    if n == 0 {
        return 0;
    }
    let frozen_cols = frozen_cols.min(n);
    let shown = shown_widths(col_widths, hidden_columns);
    if frozen_cols > 0 && rel_x < frozen_width {
        let mut acc = 0.0f32;
        let mut target = frozen_cols - 1;
        for (i, cw) in shown.take_while(|(i, _)| *i < frozen_cols) {
            if rel_x < acc + cw / 2.0 {
                target = i;
                break;
            }
            acc += cw;
            target = i;
        }
        return target;
    }
    // Content-space x measured from the first scrolled column's left edge.
    let content_x = rel_x - frozen_width + scroll_x;
    let mut acc = 0.0f32;
    let mut target = n - 1;
    for (i, cw) in shown.skip_while(|(i, _)| *i < frozen_cols) {
        if content_x < acc + cw / 2.0 {
            target = i;
            break;
        }
        acc += cw;
        target = i;
    }
    target
}

/// Binary search in prefix-sum array to find the row containing a given scroll offset.
pub(super) fn row_at_offset(offsets: &[f32], scroll_y: f32) -> usize {
    let mut lo = 0usize;
    let mut hi = offsets.len().saturating_sub(2);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if offsets[mid] <= scroll_y {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// What measuring a row costs beyond the table itself. Bundled so
/// [`ensure_row_y_offsets`] stays under clippy's argument limit; they always
/// travel together.
#[derive(Clone, Copy)]
pub(super) struct RowHeightOpts<'a> {
    pub(super) font_size: f32,
    pub(super) base_row_height: f32,
    pub(super) binary_display_mode: BinaryDisplayMode,
    /// Nobody sees their text, so it makes no row tall.
    pub(super) hidden_columns: &'a HashSet<usize>,
    /// Cell line breaks. With them off every unadjusted row is exactly
    /// `base_row_height`, so no measuring pass is needed at all.
    pub(super) wrap: bool,
}

/// Keep the prefix sums of row heights current, measuring only the rows on
/// screen.
///
/// With line breaks on, a row's height is known only once its cells are laid
/// out. Measuring every row at once (the old way) laid out every cell of the
/// table in one frame, and egui's text cache held all of it: more than 55 GB
/// at five million rows. Now a row counts as `base_row_height` until it is
/// first in view (`view_height` below `scroll_y`), is measured then, and keeps
/// that height (`measured_heights`, by actual row) until the next
/// invalidation. The cost is a scrollbar that settles as rows are seen.
///
/// Measuring again puts every row back to one line, so the view goes by the
/// row at its top, not by pixels: an edit at row 68 used to show row 169.
pub(super) fn ensure_row_y_offsets(
    ui: &Ui,
    state: &mut TableViewState,
    table: &DataTable,
    filtered_rows: &[usize],
    opts: RowHeightOpts<'_>,
    view_height: f32,
) {
    let mut stale = state.row_heights_cached_generation != state.row_heights_generation;
    if opts.wrap && state.measured_without != *opts.hidden_columns {
        state.measured_without.clone_from(opts.hidden_columns);
        stale = true;
    }
    if stale {
        state.measured_heights.clear();
    }
    // The row at the top of this view and of the split's others, how much of it
    // is scrolled away, and its height. Empty before the first pass.
    let tops: Vec<(usize, f32, f32)> = std::iter::once(state.scroll_y)
        .chain(state.pane_scroll.iter().map(|(_, y)| *y))
        .filter(|_| state.row_y_offsets.len() > 1)
        .map(|y| {
            let row = row_at_offset(&state.row_y_offsets, y);
            let top = state.row_y_offsets[row];
            let height = state.row_y_offsets[row + 1] - top;
            // Far down a huge table an `f32` offset can round a height to 0.
            (row, (y - top).min(height), height.max(1.0))
        })
        .collect();
    // 0.0 = not measured yet; a measured row is never below the base height.
    state.measured_heights.resize(table.row_count(), 0.0);
    state.row_heights_cached_generation = state.row_heights_generation;
    let rebuilt = stale || state.row_y_offsets.len() != filtered_rows.len() + 1;
    let mut below = view_height;
    if rebuilt {
        state.row_y_offsets.clear();
        state.row_y_offsets.push(0.0);
        state.row_y_offsets.resize(filtered_rows.len() + 1, 0.0);
        refresh_offsets(state, filtered_rows, opts.base_row_height);
        if let Some(&(row, gone, _)) = tops.first() {
            state.scroll_y = state.row_y_offsets[row.min(filtered_rows.len())];
            below += gone;
        }
    }
    let grew = opts.wrap && measure_rows_in_view(ui, state, table, filtered_rows, opts, below);
    if !rebuilt && !grew {
        return;
    }
    let offsets = &state.row_y_offsets;
    // The same share of the row, which may have another height now.
    let y_of = |(row, gone, height): (usize, f32, f32)| match offsets.get(row..row + 2) {
        Some(edges) => edges[0] + gone / height * (edges[1] - edges[0]),
        // A filter left fewer rows than that.
        None => offsets[filtered_rows.len()],
    };
    let mut tops = tops.into_iter();
    // Rows that only came into view moved this view already.
    if let Some(top) = tops.next()
        && rebuilt
    {
        state.scroll_y = y_of(top);
    }
    for ((_, y), top) in state.pane_scroll.iter_mut().zip(tops) {
        *y = y_of(top);
    }
}

/// Measure the rows between `scroll_y` and `view_height` below it that are not
/// measured yet. Answers whether any is taller than one line.
fn measure_rows_in_view(
    ui: &Ui,
    state: &mut TableViewState,
    table: &DataTable,
    filtered_rows: &[usize],
    opts: RowHeightOpts<'_>,
    view_height: f32,
) -> bool {
    let first = row_at_offset(&state.row_y_offsets, state.scroll_y);
    let end_y = state.scroll_y + view_height;
    // (display index, height above the base) of each row that grew.
    let mut grown: Vec<(usize, f32)> = Vec::new();
    // The first row in view whose height was already known: what the user
    // is looking at, kept still below.
    let mut anchor = None;
    let mut idx = first;
    while idx < filtered_rows.len() && state.row_y_offsets[idx] <= end_y {
        let actual = filtered_rows[idx];
        // A height the user dragged wins outright, so there is nothing to
        // measure for it.
        if state.row_heights.contains_key(&actual)
            || state.measured_heights.get(actual) != Some(&0.0)
        {
            anchor.get_or_insert(idx);
        } else {
            let h = compute_row_height(ui, table, actual, &state.col_widths, opts);
            state.measured_heights[actual] = h;
            if h != opts.base_row_height {
                grown.push((idx, h - opts.base_row_height));
            }
        }
        idx += 1;
    }
    if let Some(&(from, _)) = grown.first() {
        // Rows that grew above the anchor would push it down: scrolling up
        // into rows not seen yet made the table jump. Scroll by as much, as
        // a browser does, so the anchor stays where it was on screen.
        let above: f32 = grown
            .iter()
            .filter(|(i, _)| anchor.is_some_and(|a| *i < a))
            .map(|(_, d)| d)
            .sum();
        state.scroll_y += above;
        // Every offset below a grown row moves down by what it grew: one add
        // per row, where recomputing each row's height again cost a lookup
        // per row (~100 ms a frame at five million rows while scrolling).
        let mut grown = grown.iter().copied().peekable();
        let mut shift = 0.0;
        for (k, offset) in state.row_y_offsets.iter_mut().enumerate().skip(from + 1) {
            while let Some(&(i, d)) = grown.peek()
                && i < k
            {
                shift += d;
                grown.next();
            }
            *offset += shift;
        }
        // Rows grew, so rows further down may now be the ones in view.
        ui.ctx().request_repaint();
    }
    !grown.is_empty()
}

/// Every row is one line again (line breaks off, no dragged height): the
/// offsets go, and each view keeps the row at its top.
pub(super) fn drop_row_y_offsets(state: &mut TableViewState, row_height: f32) {
    state.measured_heights = Vec::new();
    let offsets = std::mem::take(&mut state.row_y_offsets);
    if offsets.len() < 2 {
        return;
    }
    let panes = state.pane_scroll.iter_mut().map(|(_, y)| y);
    for y in std::iter::once(&mut state.scroll_y).chain(panes) {
        *y = row_at_offset(&offsets, *y) as f32 * row_height;
    }
}

/// Recompute every offset from the heights known now.
fn refresh_offsets(state: &mut TableViewState, filtered_rows: &[usize], base_row_height: f32) {
    for (idx, &actual) in filtered_rows.iter().enumerate() {
        let h = match state.row_heights.get(&actual) {
            Some(&h) => h,
            None => match state.measured_heights.get(actual) {
                Some(&h) if h > 0.0 => h,
                _ => base_row_height,
            },
        };
        state.row_y_offsets[idx + 1] = state.row_y_offsets[idx] + h;
    }
}

/// Compute the height of a row by measuring wrapped text in each cell shown.
fn compute_row_height(
    ui: &Ui,
    table: &DataTable,
    actual_row: usize,
    col_widths: &[f32],
    opts: RowHeightOpts<'_>,
) -> f32 {
    let mut max_height = opts.base_row_height;
    let font_id = egui::FontId::new(opts.font_size, egui::FontFamily::Monospace);
    for (col_idx, col_width) in shown_widths(col_widths, opts.hidden_columns) {
        if let Some(value) = table.get(actual_row, col_idx) {
            let text = value.display_with_binary_mode(opts.binary_display_mode);
            let wrap_width = (col_width - 12.0).max(20.0); // account for cell padding
            let galley =
                ui.fonts_mut(|f| f.layout(text, font_id.clone(), egui::Color32::WHITE, wrap_width));
            let text_height = galley.size().y + 4.0; // small vertical padding
            max_height = max_height.max(text_height);
        }
    }
    max_height
}
