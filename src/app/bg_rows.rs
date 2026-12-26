//! Drain background-loaded rows into the active table, update the status
//! message, evict front rows when memory grows too large, and request
//! repaint while loading is in-flight.

use eframe::egui;

use octa::data::num_parse::{self, NumberStyle};
use octa::data::{CellValue, ColumnInfo};
use octa::ui;

use super::file_io::passes::Promotion;
use super::state::OctaApp;

impl OctaApp {
    pub(crate) fn drain_background_rows(&mut self, ctx: &egui::Context) {
        let Some(buffer) = self.tabs[self.active_tab].bg_row_buffer.clone() else {
            return;
        };
        // A background job is still reading the rows (a save) or will put
        // an answer back by row number; they wait in the buffer until it is
        // done.
        if self.tabs[self.active_tab].holds_rows() {
            return;
        }
        // Read before draining: the worker hands over its last rows and only
        // then says it is done, so a "done" read after the drain could follow
        // rows that arrived in between, and the buffer below would be dropped
        // with them still in it.
        let loading_done = self.tabs[self.active_tab]
            .bg_loading_done
            .load(std::sync::atomic::Ordering::Relaxed);
        let file_exhausted = self.tabs[self.active_tab]
            .bg_file_exhausted
            .load(std::sync::atomic::Ordering::Relaxed);
        let mut drained = false;
        if let Ok(mut buf) = buffer.try_lock()
            && !buf.is_empty()
        {
            let tab = &mut self.tabs[self.active_tab];
            // A CSV row further down may hold more fields than the first part
            // did: columns are added for it, and a banner showing the count
            // (or none yet) says so.
            let note = |table: &octa::data::DataTable| {
                let longer = octa::formats::csv_reader::longer_rows_note(table);
                octa::formats::damage::note_before(table, longer)
            };
            let said = note(&tab.table);
            let widened =
                octa::formats::csv_reader::widen_for_longer_rows(&mut tab.table, &mut buf);
            if widened || (said.is_some() && tab.parse_error_banner == said) {
                tab.parse_error_banner = note(&tab.table);
            }
            cast_chunk(
                &mut buf,
                &mut tab.table.columns,
                &tab.chunk_casts,
                tab.chunk_trim,
            );
            let table = &mut tab.table;
            let before = table.rows.len();
            let added = buf.len();
            table.rows.append(&mut *buf);
            // A live-database tab streams with a write-back baseline attached.
            // Rows arriving after the first page need their own identity, or
            // `build_write_back_plan` would read every one of them as a row
            // the user inserted and INSERT the whole page back on Save. The
            // tag is `row_offset + index`, which stays unique across an
            // eviction and is exactly `0..n` on a freshly opened tab, the
            // numbering `db_browser` assigns there.
            if let Some(mut meta) = table.db_meta.take() {
                for i in before..table.rows.len() {
                    let tag = (table.row_offset + i) as i64;
                    meta.row_tags.push(Some(tag));
                    meta.original.insert(tag, table.rows[i].clone());
                }
                table.db_meta = Some(meta);
            }
            // Where the next file chunk starts: rows read, not rows held.
            self.tabs[self.active_tab].file_rows_read += added;
            drained = true;
        }
        if drained {
            self.tabs[self.active_tab].filter_dirty = true;
            if self.tabs[self.active_tab].table.total_rows.is_some() {
                let total_loaded = self.tabs[self.active_tab].table.row_offset
                    + self.tabs[self.active_tab].table.row_count();
                let total_fmt = ui::status_bar::format_number(total_loaded);
                if loading_done && file_exhausted {
                    self.status_message = Some((
                        octa::i18n::t("msg.loaded_all").replace("{n}", &total_fmt),
                        std::time::Instant::now(),
                    ));
                    self.tabs[self.active_tab].table.total_rows = None;
                    self.tabs[self.active_tab].bg_can_load_more = false;
                } else if loading_done {
                    self.status_message = Some((
                        octa::i18n::t("msg.loaded_scroll_more").replace("{n}", &total_fmt),
                        std::time::Instant::now(),
                    ));
                    self.tabs[self.active_tab].bg_can_load_more = true;
                } else {
                    self.status_message = Some((
                        octa::i18n::t("msg.loading_so_far").replace("{n}", &total_fmt),
                        std::time::Instant::now(),
                    ));
                }
            }
            // Evict front rows if we have too many in memory.
            // Not while Load whole table runs: dropping the start of the table
            // while its end arrives would defeat the point of asking for all of it.
            // Nor from a table with unsaved changes: they would go with the rows.
            let evict_count = rows_to_evict(
                self.tabs[self.active_tab].table.rows.len(),
                octa::formats::initial_load_rows(),
            );
            let tab = &mut self.tabs[self.active_tab];
            if evict_count > 0 && !tab.loading_all && !tab.table.is_modified() {
                tab.table.evict_front_rows(evict_count);
                tab.recipe_after_history_cleared();
                tab.filter_dirty = true;
            }
        }
        if loading_done {
            self.tabs[self.active_tab].bg_row_buffer = None;
            // A whole-table load that was cancelled or failed keeps what
            // arrived, and the tab must still be able to scroll for the rest.
            // The scroll path itself stays off after a failed page (see
            // `central_panel::interaction`); this is the explicit request.
            if self.tabs[self.active_tab].loading_all && !file_exhausted {
                self.tabs[self.active_tab].bg_can_load_more = true;
            }
            self.tabs[self.active_tab].loading_all = false;
            // A chunk that came back empty drains nothing, so this cannot live
            // in the `drained` branch above: without it the tab would keep
            // advertising "scroll for more" over a source that has no more.
            // A database table whose row count divides exactly by the page
            // size ends on precisely such an empty page.
            if file_exhausted {
                self.tabs[self.active_tab].table.total_rows = None;
                self.tabs[self.active_tab].bg_can_load_more = false;
            }
        }
        if !loading_done {
            ctx.request_repaint();
        }
    }
}

/// Front rows to drop once streamed chunks have grown the table past half a
/// chunk over the Settings row limit (`cap`): back down to `cap`. Unlimited
/// (`usize::MAX`) never evicts. With the 2M default this is the old fixed
/// 3M -> 2M rule, which ignored a raised limit.
fn rows_to_evict(len: usize, cap: usize) -> usize {
    if len > cap.saturating_add(cap / 2) {
        len - cap
    } else {
        0
    }
}

/// A load-time conversion repeated on rows that stream in later. The load
/// passes promote the first rows' text to dates or numbers; without this, the
/// rows behind them stayed text in a typed column.
#[derive(Clone, Copy)]
pub(crate) enum ChunkCast {
    Date(Promotion),
    Number(NumberStyle),
    Times(octa::data::times::TimeKind),
}

/// Convert `rows` the way the load converted the rows already held: trim
/// text first (when the load trimmed), then each cast whose column still has
/// the type the cast gave it. A Dismiss, undo or type change turns the column
/// back, and then its cast is left out without anyone having to forget it.
/// A value the cast cannot read stays text, never an empty cell.
// ponytail: casts are keyed by column index, as the chunk readers already
// map file column i to table column i; moving columns breaks both.
pub(crate) fn cast_chunk(
    rows: &mut [Vec<CellValue>],
    columns: &mut [ColumnInfo],
    casts: &[(usize, ChunkCast)],
    trim: bool,
) {
    if trim {
        for cell in rows.iter_mut().flatten() {
            if let CellValue::String(s) = cell
                && s.trim().len() != s.len()
            {
                *s = s.trim().to_string();
            }
        }
    }
    for &(col, cast) in casts {
        let Some(column) = columns.get_mut(col) else {
            continue;
        };
        match cast {
            ChunkCast::Date(promotion) => {
                if column.data_type != promotion.data_type() {
                    continue;
                }
                for cell in rows.iter_mut().filter_map(|r| r.get_mut(col)) {
                    match promotion.cell(cell) {
                        Some(CellValue::Null) if !is_blank(cell) => {}
                        Some(v) => *cell = v,
                        None => {}
                    }
                }
            }
            ChunkCast::Times(kind) => {
                if octa::data::times::TimeKind::of_type(&column.data_type) != Some(kind) {
                    continue;
                }
                for cell in rows.iter_mut().filter_map(|r| r.get_mut(col)) {
                    if let CellValue::String(s) = cell
                        && let Some(v) = octa::data::times::text_to_cell(kind, s)
                    {
                        *cell = v;
                    }
                }
            }
            ChunkCast::Number(style) => {
                let typed = matches!(column.data_type.as_str(), "Int64" | "Float64")
                    || octa::data::decimal::decimal_parts(&column.data_type).is_some();
                if !typed {
                    continue;
                }
                for cell in rows.iter_mut().filter_map(|r| r.get_mut(col)) {
                    let CellValue::String(s) = cell else {
                        continue;
                    };
                    if s.trim().is_empty() {
                        *cell = CellValue::Null;
                        continue;
                    }
                    if let Some(v) = num_parse::number_cell(s, style) {
                        *cell = v;
                    }
                }
                // The same rule as the load: a fraction in an Int64 column, or
                // more digits than the decimal holds, widens the type.
                if column.data_type == "Int64"
                    && rows.iter().any(|r| {
                        matches!(r.get(col), Some(CellValue::Float(_) | CellValue::String(_)))
                    })
                {
                    column.data_type = "Decimal128(19, 0)".to_string();
                }
            }
        }
    }
    // Rows past the first chunk can hold more digits than the load saw, in any
    // decimal column, whatever made it one.
    for (col, column) in columns.iter_mut().enumerate() {
        if octa::data::decimal::decimal_parts(&column.data_type).is_some() {
            octa::data::decimal::widen_type(
                &mut column.data_type,
                rows.iter().filter_map(|r| r.get(col)),
            );
        }
    }
}

fn is_blank(cell: &CellValue) -> bool {
    matches!(cell, CellValue::String(s) if s.trim().is_empty())
}

#[cfg(test)]
#[path = "bg_rows_tests.rs"]
mod tests;
