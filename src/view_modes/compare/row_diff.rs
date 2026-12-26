//! Row-hash-diff renderer for the Compare view. Uses BLAKE3 over the user-
//! picked columns to *match* rows; the UI shows the actual row content so
//! the user can see which records are unique to each side or shared.
//!
//! - **Left only** - rows whose hash is present in left but missing in right.
//! - **Right only** - rows whose hash is present in right but missing in left.
//! - **Shared (in both files)** - hash present in both. Each bucket can hold
//!   multiple physical rows (duplicates within one file collapse to the same
//!   hash); all of them are listed so the user spots the cardinality.
//!
//! Cross-format works because hashing sees only `octa::data::compare_text`
//! output - a CSV row and a Parquet row with the same logical content
//! produce identical digests.

use std::time::{Duration, Instant};

use eframe::egui;
use egui::{RichText, ScrollArea};

use octa::data::date_infer::on_one_clock;
use octa::data::{CellValue, DataTable};

use super::CompareCache;
use super::hash::{hash_row, short_hex};
use super::key_diff::{Generation, generation};
use crate::app::state::TabState;
use crate::ui;
use ui::theme::ThemeMode;

/// Maximum rows displayed per bucket before showing the "N more not shown"
/// summary. 200 keeps long bucket lists scannable; users can re-narrow the
/// column pick to surface relevant rows.
const BUCKET_DISPLAY_CAP: usize = 200;

/// Build a TSV string for one side of a bucket list (single-side: left-only or
/// right-only). Rows are capped at BUCKET_DISPLAY_CAP buckets x 50 per bucket,
/// matching what is shown in the UI.
fn bucket_to_tsv(table: &DataTable, buckets: &[Bucket], cols: &[usize]) -> String {
    let display_cols = effective_columns(table, cols);
    let mut lines: Vec<String> = Vec::new();
    // Header
    let row_word = octa::i18n::t("views.row");
    let header: Vec<&str> = std::iter::once(row_word.as_str())
        .chain(display_cols.iter().map(|&c| {
            table
                .columns
                .get(c)
                .map(|ci| ci.name.as_str())
                .unwrap_or("?")
        }))
        .collect();
    lines.push(header.join("\t"));
    for (_, rows) in buckets.iter().take(BUCKET_DISPLAY_CAP) {
        for &row_idx in rows.iter().take(50) {
            let mut cells = vec![format!("{}", row_idx + 1 + table.row_offset)];
            for &c in &display_cols {
                cells.push(match table.get(row_idx, c) {
                    Some(CellValue::Null) => "-".to_string(),
                    Some(v) => {
                        octa::data::copy_formats::tsv_field(&v.to_string(), false).into_owned()
                    }
                    None => String::new(),
                });
            }
            lines.push(cells.join("\t"));
        }
    }
    lines.join("\n")
}

pub fn render(ui: &mut egui::Ui, tab: &mut TabState, theme_mode: ThemeMode) {
    let colors = ui::theme::ThemeColors::for_mode(theme_mode);
    let Some(ref right_box) = tab.compare_right_table else {
        ui.label(RichText::new(octa::i18n::t("views.rowdiff_no_right")).color(colors.text_muted));
        return;
    };
    let left = &tab.table;
    let right: &DataTable = right_box.as_ref();

    // Column-pick panel.
    ui.collapsing(octa::i18n::t("views.rowdiff_columns"), |ui| {
        ui.horizontal_top(|ui| {
            draw_column_picker(
                ui,
                &octa::i18n::t("views.left"),
                left,
                &mut tab.compare_columns_left,
                &colors,
            );
            ui.add_space(16.0);
            draw_column_picker(
                ui,
                &octa::i18n::t("views.right"),
                right,
                &mut tab.compare_columns_right,
                &colors,
            );
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(octa::i18n::t("views.rowdiff_empty_note"))
                .color(colors.text_muted)
                .size(11.0),
        );
    });
    ui.separator();

    // Worked out once per pick and table, not per frame, and a slice of
    // rows per frame: on two 20 MB Parquet files hashing every row each
    // frame froze the window, and hashing them once still held it a second.
    let key = RowDiffKey {
        left_cols: tab.compare_columns_left.clone(),
        right_cols: tab.compare_columns_right.clone(),
        left: generation(left),
        right: generation(right),
    };
    let pass = ui.ctx().cumulative_pass_nr();
    // Only if used on the previous pass, as `key_diff::reusable` says why.
    let current = |k: &RowDiffKey, p: u64| *k == key && pass <= p.saturating_add(1);
    match &tab.compare_cache {
        Some(CompareCache::Rows(c)) if current(&c.key, c.pass) => {}
        Some(CompareCache::RowsHashing(j)) if current(&j.key, j.pass) => {}
        _ => {
            tab.compare_cache = Some(CompareCache::RowsHashing(Box::new(RowDiffJob::new(
                left, right, key,
            ))));
        }
    }
    if let Some(CompareCache::RowsHashing(job)) = &mut tab.compare_cache {
        job.pass = pass;
        if !job.step(left, right, FRAME_BUDGET) {
            ui.label(RichText::new(octa::i18n::t("datadrift.running")).color(colors.text_muted));
            ui.add(egui::ProgressBar::new(job.done()).desired_width(240.0));
            ui.ctx().request_repaint();
            return;
        }
        if let Some(CompareCache::RowsHashing(job)) = tab.compare_cache.take() {
            tab.compare_cache = Some(CompareCache::Rows(Box::new(job.finish(left, right))));
        }
    }
    let Some(CompareCache::Rows(cache)) = tab.compare_cache.as_mut() else {
        return;
    };
    cache.pass = pass;
    let RowDiffCache {
        left_only,
        right_only,
        both,
        copy_text,
        ..
    } = &**cache;

    // Summary line - totals upfront so the user knows the scale before
    // scrolling.
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(
                octa::i18n::t("views.rowdiff_summary")
                    .replace("{left}", &left.row_count().to_string())
                    .replace("{right}", &right.row_count().to_string())
                    .replace("{shared}", &both.len().to_string())
                    .replace("{left_only}", &left_only.len().to_string())
                    .replace("{right_only}", &right_only.len().to_string()),
            )
            .color(colors.text_secondary)
            .size(12.0),
        );
    });
    ui.add_space(6.0);

    let scroll = ScrollArea::vertical()
        .id_salt("compare_row_diff_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            draw_single_side_bucket(
                ui,
                &octa::i18n::t("views.left_only"),
                colors.warning,
                left,
                left_only,
                &tab.compare_columns_left,
                &colors,
            );
            ui.add_space(8.0);
            draw_single_side_bucket(
                ui,
                &octa::i18n::t("views.right_only"),
                colors.accent,
                right,
                right_only,
                &tab.compare_columns_right,
                &colors,
            );
            ui.add_space(8.0);
            draw_shared_bucket(
                ui,
                left,
                right,
                both,
                &tab.compare_columns_left,
                &tab.compare_columns_right,
                &colors,
            );
        });

    let area_resp = ui.interact(
        scroll.inner_rect,
        ui.make_persistent_id("compare_row_diff_menu"),
        egui::Sense::click(),
    );
    area_resp.context_menu(|ui| {
        if ui.button(octa::i18n::t("compare.copy_table")).clicked() {
            ui.ctx().copy_text(copy_text.clone());
            ui.close();
        }
    });
    if area_resp.hovered() && octa::ui::text_selection::copy_pressed(ui.ctx()) {
        ui.ctx().copy_text(copy_text.clone());
    }
}

/// One digest and the rows of one side that produced it.
type Bucket = ([u8; 32], Vec<usize>);
/// A digest found on both sides, with the rows of each.
type Shared = ([u8; 32], Vec<usize>, Vec<usize>);

/// What the last row diff was worked out from: the picks and both tables.
#[derive(Debug, Clone, PartialEq)]
pub struct RowDiffKey {
    left_cols: Vec<usize>,
    right_cols: Vec<usize>,
    left: Generation,
    right: Generation,
}

/// A finished row diff, buckets sorted by digest.
pub struct RowDiffCache {
    key: RowDiffKey,
    /// egui pass that last used this cache (see `key_diff::reusable`).
    pass: u64,
    left_only: Vec<Bucket>,
    right_only: Vec<Bucket>,
    both: Vec<Shared>,
    /// The right-click / Ctrl+C payload, built with the buckets.
    copy_text: String,
}

/// How long hashing may hold one frame.
const FRAME_BUDGET: Duration = Duration::from_millis(12);

/// Cells one thread hashes per slice: a few milliseconds in a release build,
/// whatever the column count.
const CELLS_PER_THREAD: usize = 32_768;

/// A row diff being worked out, a slice of rows per frame. It reads the
/// tab's tables as they are each frame (the key changing starts it again),
/// so nothing is copied unless the two sides keep their clocks in different
/// zones.
pub struct RowDiffJob {
    key: RowDiffKey,
    pass: u64,
    /// In the order hashed, which columns are number columns on both sides.
    numbers: Vec<bool>,
    /// A side moved to UTC by `on_one_clock`, `None` where the tab's own
    /// table is hashed as it is.
    moved: [Option<DataTable>; 2],
    /// Each side's digests so far, one per row from the first.
    hashes: [Vec<[u8; 32]>; 2],
    /// Rows hashed per slice, all cores together.
    slice: usize,
    /// Rows of both sides together, for the progress bar.
    total: usize,
}

impl RowDiffJob {
    fn new(left: &DataTable, right: &DataTable, key: RowDiffKey) -> Self {
        // The columns are hashed in this order, so this is also how they pair up.
        let hashed = |table: &DataTable, picked: &[usize]| match picked {
            [] => (0..table.col_count()).collect(),
            picked => picked.to_vec(),
        };
        let (pairs, numbers): (Vec<_>, Vec<bool>) = hashed(left, &key.left_cols)
            .into_iter()
            .zip(hashed(right, &key.right_cols))
            .map(|(l, r)| {
                let sides = left.columns.get(l).zip(right.columns.get(r));
                let numbers = sides.is_some_and(|(l, r)| octa::data::all_numbers([l, r]));
                (vec![(0, l), (1, r)], numbers)
            })
            .unzip();
        let mut moved = on_one_clock(&[left, right], &pairs)
            .into_iter()
            .map(|side| match side {
                std::borrow::Cow::Owned(t) => Some(t),
                std::borrow::Cow::Borrowed(_) => None,
            });
        let moved = [moved.next().flatten(), moved.next().flatten()];
        let threads = std::thread::available_parallelism().map_or(1, |t| t.get());
        let cols = numbers.len().max(1);
        Self {
            key,
            pass: 0,
            numbers,
            moved,
            hashes: [Vec::new(), Vec::new()],
            slice: (CELLS_PER_THREAD / cols).max(1) * threads,
            total: left.row_count() + right.row_count(),
        }
    }

    fn side<'a>(&'a self, side: usize, tab: [&'a DataTable; 2]) -> &'a DataTable {
        self.moved[side].as_ref().unwrap_or(tab[side])
    }

    /// Hash slices of rows until `budget` is spent (one slice at least);
    /// true once every row of both sides is hashed.
    fn step(&mut self, left: &DataTable, right: &DataTable, budget: Duration) -> bool {
        let start = Instant::now();
        loop {
            let Some(side) =
                (0..2).find(|&s| self.hashes[s].len() < self.side(s, [left, right]).row_count())
            else {
                return true;
            };
            let table = self.side(side, [left, right]);
            let cols = if side == 0 {
                &self.key.left_cols
            } else {
                &self.key.right_cols
            };
            let from = self.hashes[side].len();
            let to = (from + self.slice).min(table.row_count());
            let digests = hash_rows(table, from..to, cols, &self.numbers);
            self.hashes[side].extend(digests);
            if start.elapsed() >= budget {
                return false;
            }
        }
    }

    /// How far it got, 0 to 1.
    fn done(&self) -> f32 {
        let hashed = self.hashes[0].len() + self.hashes[1].len();
        hashed as f32 / self.total.max(1) as f32
    }

    /// Sort the digests into the three buckets.
    fn finish(self, left: &DataTable, right: &DataTable) -> RowDiffCache {
        let [l, r] = self.hashes;
        let (lb, rb) = std::thread::scope(|s| {
            let right = s.spawn(move || buckets(r));
            (buckets(l), right.join().expect("a sorting thread panicked"))
        });
        let key = self.key;
        // Both lists are in digest order, so one walk splits them.
        let (mut left_only, mut right_only, mut both) = (Vec::new(), Vec::new(), Vec::new());
        let mut rb = rb.into_iter().peekable();
        for (h, lrows) in lb {
            while let Some(bucket) = rb.next_if(|(rh, _)| *rh < h) {
                right_only.push(bucket);
            }
            match rb.next_if(|(rh, _)| *rh == h) {
                Some((_, rrows)) => both.push((h, lrows, rrows)),
                None => left_only.push((h, lrows)),
            }
        }
        right_only.extend(rb);

        let mut sections: Vec<String> = Vec::new();
        if !left_only.is_empty() {
            sections.push(format!(
                "# {}\n{}",
                octa::i18n::t("views.left_only"),
                bucket_to_tsv(left, &left_only, &key.left_cols)
            ));
        }
        if !right_only.is_empty() {
            sections.push(format!(
                "# {}\n{}",
                octa::i18n::t("views.right_only"),
                bucket_to_tsv(right, &right_only, &key.right_cols)
            ));
        }
        RowDiffCache {
            key,
            pass: self.pass,
            left_only,
            right_only,
            both,
            copy_text: sections.join("\n\n"),
        }
    }
}

/// Each digest once, in digest order, with the rows that produced it in row
/// order: duplicates in one file collapse into one bucket. Sorted, not
/// hashed: a map of 350,000 entries a side took 200 ms.
fn buckets(hashes: Vec<[u8; 32]>) -> Vec<Bucket> {
    let mut rows: Vec<([u8; 32], usize)> = hashes.into_iter().zip(0..).collect();
    rows.sort_unstable();
    let mut out: Vec<Bucket> = Vec::with_capacity(rows.len());
    for (h, row) in rows {
        match out.last_mut() {
            Some((last, rows)) if *last == h => rows.push(row),
            _ => out.push((h, vec![row])),
        }
    }
    out
}

/// The digests of `rows`, in order, the rows shared out over every core.
fn hash_rows(
    table: &DataTable,
    rows: std::ops::Range<usize>,
    cols: &[usize],
    numbers: &[bool],
) -> Vec<[u8; 32]> {
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get());
    let chunk = rows.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let parts: Vec<_> = rows
            .clone()
            .step_by(chunk)
            .map(|from| {
                let to = (from + chunk).min(rows.end);
                s.spawn(move || {
                    (from..to)
                        .map(|row| hash_row(table, row, cols, numbers))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().expect("a hashing thread panicked"))
            .collect()
    })
}

fn draw_column_picker(
    ui: &mut egui::Ui,
    label: &str,
    table: &DataTable,
    selected: &mut Vec<usize>,
    colors: &ui::theme::ThemeColors,
) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).strong());
        let total = table.col_count();
        for (col_idx, column) in table.columns.iter().enumerate() {
            let name = &column.name;
            let mut picked = selected.contains(&col_idx);
            if ui.checkbox(&mut picked, name).changed() {
                if picked {
                    if !selected.contains(&col_idx) {
                        selected.push(col_idx);
                    }
                } else {
                    selected.retain(|c| *c != col_idx);
                }
            }
        }
        if total == 0 {
            ui.label(
                RichText::new(octa::i18n::t("views.no_columns"))
                    .color(colors.text_muted)
                    .size(11.0),
            );
        }
    });
}

/// Render a Left-only / Right-only bucket. Shows actual row content so the
/// user sees which records are unique. Each bucket entry expands into a
/// per-hash collapsible carrying all rows that produced that hash.
fn draw_single_side_bucket(
    ui: &mut egui::Ui,
    title: &str,
    title_color: egui::Color32,
    table: &DataTable,
    buckets: &[Bucket],
    selected_cols: &[usize],
    colors: &ui::theme::ThemeColors,
) {
    let total_rows: usize = buckets.iter().map(|(_, rows)| rows.len()).sum();
    ui.label(
        RichText::new(
            octa::i18n::t("views.rowdiff_bucket")
                .replace("{title}", title)
                .replace("{hashes}", &buckets.len().to_string())
                .replace("{rows}", &total_rows.to_string()),
        )
        .strong()
        .color(title_color),
    );
    let display_cols = effective_columns(table, selected_cols);
    if buckets.is_empty() {
        ui.label(
            RichText::new(octa::i18n::t("views.none"))
                .color(colors.text_muted)
                .size(11.0),
        );
        return;
    }
    let mut shown = 0usize;
    for (digest, rows) in buckets {
        // Header collapsible: hash digest + duplicate-count badge.
        let header = format!("{}     × {}", short_hex(digest), rows.len(),);
        egui::CollapsingHeader::new(
            RichText::new(header)
                .font(egui::FontId::new(12.0, egui::FontFamily::Monospace))
                .color(colors.text_primary),
        )
        .id_salt(format!("bucket_single_{title}_{}", short_hex(digest)))
        .default_open(false)
        .show(ui, |ui| {
            draw_rows_inline(ui, title, table, &display_cols, rows, colors);
        });
        shown += 1;
        if shown >= BUCKET_DISPLAY_CAP {
            break;
        }
    }
    if buckets.len() > BUCKET_DISPLAY_CAP {
        ui.label(
            RichText::new(
                octa::i18n::t("views.rowdiff_more_buckets")
                    .replace("{n}", &(buckets.len() - BUCKET_DISPLAY_CAP).to_string()),
            )
            .color(colors.text_muted),
        );
    }
}

/// Render the Shared bucket. Each entry shows the left rows AND the right
/// rows that hashed to the same digest, side by side so the user can spot
/// content divergence in unhashed columns.
fn draw_shared_bucket(
    ui: &mut egui::Ui,
    left: &DataTable,
    right: &DataTable,
    buckets: &[Shared],
    left_cols: &[usize],
    right_cols: &[usize],
    colors: &ui::theme::ThemeColors,
) {
    let total_left: usize = buckets.iter().map(|(_, l, _)| l.len()).sum();
    let total_right: usize = buckets.iter().map(|(_, _, r)| r.len()).sum();
    ui.label(
        RichText::new(
            octa::i18n::t("views.rowdiff_shared")
                .replace("{hashes}", &buckets.len().to_string())
                .replace("{left}", &total_left.to_string())
                .replace("{right}", &total_right.to_string()),
        )
        .strong()
        .color(colors.success),
    );
    if buckets.is_empty() {
        ui.label(
            RichText::new(octa::i18n::t("views.none"))
                .color(colors.text_muted)
                .size(11.0),
        );
        return;
    }
    let left_display_cols = effective_columns(left, left_cols);
    let right_display_cols = effective_columns(right, right_cols);
    let mut shown = 0usize;
    for (digest, lrows, rrows) in buckets {
        let header = format!(
            "{}     L × {}   R × {}",
            short_hex(digest),
            lrows.len(),
            rrows.len(),
        );
        egui::CollapsingHeader::new(
            RichText::new(header)
                .font(egui::FontId::new(12.0, egui::FontFamily::Monospace))
                .color(colors.text_primary),
        )
        .id_salt(format!("bucket_shared_{}", short_hex(digest)))
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(octa::i18n::t("views.left"))
                            .color(colors.text_muted)
                            .size(11.0),
                    );
                    draw_rows_inline(ui, "left", left, &left_display_cols, lrows, colors);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(octa::i18n::t("views.right"))
                            .color(colors.text_muted)
                            .size(11.0),
                    );
                    draw_rows_inline(ui, "right", right, &right_display_cols, rrows, colors);
                });
            });
        });
        shown += 1;
        if shown >= BUCKET_DISPLAY_CAP {
            break;
        }
    }
    if buckets.len() > BUCKET_DISPLAY_CAP {
        ui.label(
            RichText::new(
                octa::i18n::t("views.rowdiff_more_buckets")
                    .replace("{n}", &(buckets.len() - BUCKET_DISPLAY_CAP).to_string()),
            )
            .color(colors.text_muted),
        );
    }
}

/// Resolve which columns to render in the result rows. When the user
/// hasn't picked any columns we'd otherwise show *all* of them, which can
/// be unwieldy - fall back to the first 8 so the table stays readable.
fn effective_columns(table: &DataTable, picked: &[usize]) -> Vec<usize> {
    if !picked.is_empty() {
        return picked
            .iter()
            .copied()
            .filter(|i| *i < table.col_count())
            .collect();
    }
    (0..table.col_count().min(8)).collect()
}

/// Render a small inline grid of row content for the given indices and
/// columns. Used inside the per-hash CollapsingHeader bodies so the user
/// sees actual cell values, not just hex digests.
fn draw_rows_inline(
    ui: &mut egui::Ui,
    side: &str,
    table: &DataTable,
    cols: &[usize],
    rows: &[usize],
    colors: &ui::theme::ThemeColors,
) {
    let mono = egui::FontId::new(12.0, egui::FontFamily::Monospace);
    egui::Grid::new(format!(
        "compare_rows_inline_{side}_{}_{}",
        rows.first().copied().unwrap_or(usize::MAX),
        rows.len(),
    ))
    .num_columns(cols.len() + 1)
    .spacing([12.0, 2.0])
    .striped(true)
    .show(ui, |ui| {
        // Header row.
        ui.label(
            RichText::new(octa::i18n::t("views.row"))
                .font(mono.clone())
                .color(colors.text_muted),
        );
        for &c in cols {
            let name = table
                .columns
                .get(c)
                .map(|col| col.name.as_str())
                .unwrap_or("?");
            ui.label(
                RichText::new(name)
                    .font(mono.clone())
                    .color(colors.text_muted),
            );
        }
        ui.end_row();
        // Data rows, capped per-bucket so a million-row duplicate set
        // doesn't drown the UI thread.
        for row_idx in rows.iter().take(50) {
            ui.label(
                RichText::new(format!("{}", row_idx + 1 + table.row_offset))
                    .font(mono.clone())
                    .color(colors.text_muted),
            );
            for &c in cols {
                let text = match table.get(*row_idx, c) {
                    Some(CellValue::Null) => "-".to_string(),
                    Some(v) => v.to_string(),
                    None => String::new(),
                };
                ui.label(RichText::new(text).font(mono.clone()));
            }
            ui.end_row();
        }
        if rows.len() > 50 {
            ui.label(
                RichText::new(
                    octa::i18n::t("views.rowdiff_more_rows")
                        .replace("{n}", &(rows.len() - 50).to_string()),
                )
                .color(colors.text_muted),
            );
            ui.end_row();
        }
    });
}

#[cfg(test)]
#[path = "row_diff_tests.rs"]
mod tests;
