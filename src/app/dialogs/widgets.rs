//! Small widgets shared by the column-picking dialogs (Pivot, Time series).
//!
//! Extracted from `pivot.rs` when the second dialog needed the same three
//! pieces. Every caller passes its own `id_salt`: two of these dialogs can be
//! open at once, and egui ids that collide make the second one's scroll state
//! fight the first's.

use eframe::egui;
use egui::RichText;

/// Cap on how many source rows a live preview runs against, so previewing an
/// operation on a huge table stays instant.
pub(crate) const PREVIEW_SOURCE_ROWS: usize = 1000;
/// Cap on how many result rows a preview shows.
pub(crate) const PREVIEW_RESULT_ROWS: usize = 10;
/// Cap on how many result columns a preview shows (a pivot can be very wide).
pub(crate) const PREVIEW_MAX_COLS: usize = 12;

/// A single-column dropdown writing into `sel`. Returns its response, so the
/// caller can put the tooltip on the control itself.
pub(crate) fn col_combo(
    ui: &mut egui::Ui,
    id: &str,
    sel: &mut Option<usize>,
    cols: &[String],
) -> egui::Response {
    col_combo_ordered(ui, id, sel, cols, None)
}

/// [`col_combo`] with an explicit listing order, for pickers that want the
/// likely candidates first (the Time series time column offers the date-typed
/// columns before the rest). `order` holds indices into `cols`; `None` lists
/// them in table order.
pub(crate) fn col_combo_ordered(
    ui: &mut egui::Ui,
    id: &str,
    sel: &mut Option<usize>,
    cols: &[String],
    order: Option<&[usize]>,
) -> egui::Response {
    let text = sel
        .and_then(|i| cols.get(i).cloned())
        .unwrap_or_else(|| octa::i18n::t("dialog.pv_pick"));
    egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(180.0)
        .show_ui(ui, |ui| {
            let indices: Vec<usize> = match order {
                Some(o) => o.to_vec(),
                None => (0..cols.len()).collect(),
            };
            for i in indices {
                let Some(name) = cols.get(i) else { continue };
                if ui.selectable_label(*sel == Some(i), name).clicked() {
                    *sel = Some(i);
                }
            }
        })
        .response
}

/// A checkbox picker writing into `sel` (preserving pick order). Checkboxes
/// wrap across the full available width (using the empty space beside a single
/// narrow column) and the area has a bounded height: it grows with the number
/// of columns up to a cap, then scrolls, so the dialog never stretches to the
/// bottom of the screen.
pub(crate) fn multi_col_picker(ui: &mut egui::Ui, id: &str, sel: &mut Vec<usize>, cols: &[String]) {
    multi_col_picker_sized(ui, id, sel, cols, None);
}

/// [`multi_col_picker`] with `fill_height`: `Some(h)` makes the list exactly
/// `h` tall (scrolling inside), for a picker whose height a splitter sets.
pub(crate) fn multi_col_picker_sized(
    ui: &mut egui::Ui,
    id: &str,
    sel: &mut Vec<usize>,
    cols: &[String],
    fill_height: Option<f32>,
) {
    // Frame the picker so the wrap region reads as one panel.
    egui::Frame::group(ui.style()).show(ui, |ui| {
        let area = egui::ScrollArea::vertical().id_salt(id);
        // Default: take the full width, but shrink to the content height up
        // to 220 px (then scroll). This is the bound that stops the list
        // running to the end of the screen.
        let area = match fill_height {
            Some(h) => area
                .auto_shrink([false, false])
                .min_scrolled_height(h)
                .max_height(h),
            None => area.auto_shrink([false, true]).max_height(220.0),
        };
        area.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, name) in cols.iter().enumerate() {
                    let mut on = sel.contains(&i);
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            if !sel.contains(&i) {
                                sel.push(i);
                            }
                        } else {
                            sel.retain(|c| *c != i);
                        }
                    }
                }
            });
        });
    });
}

/// The tick list of columns with its All and None buttons, label first.
pub(crate) fn column_ticks(
    ui: &mut egui::Ui,
    id: &str,
    sel: &mut Vec<usize>,
    cols: &[String],
    hint: &str,
) {
    use octa::i18n::t;
    octa::ui::control_row::control_row(ui, |ui| {
        ui.label(t("new_table.columns")).on_hover_text(hint);
        if ui
            .button(t("dialog.dbx_all"))
            .on_hover_text(t("relmap.select_all_hint"))
            .clicked()
        {
            *sel = (0..cols.len()).collect();
        }
        if ui
            .button(t("dialog.dbx_none"))
            .on_hover_text(t("relmap.select_none_hint"))
            .clicked()
        {
            sel.clear();
        }
    });
    multi_col_picker(ui, id, sel, cols);
}

/// Render a small, bounded preview table (header + a few rows, capped columns).
pub(crate) fn render_preview_grid(ui: &mut egui::Ui, id: &str, table: &octa::data::DataTable) {
    let ncols = table.col_count().min(PREVIEW_MAX_COLS);
    let more_cols = table.col_count() > PREVIEW_MAX_COLS;
    egui::ScrollArea::horizontal()
        .id_salt(format!("{id}_preview_scroll"))
        .max_height(160.0)
        .show(ui, |ui| {
            egui::Grid::new(format!("{id}_preview_grid"))
                .striped(true)
                .show(ui, |ui| {
                    for c in 0..ncols {
                        let name = table.columns.get(c).map(|c| c.name.as_str()).unwrap_or("");
                        ui.label(RichText::new(name).strong());
                    }
                    if more_cols {
                        ui.label(RichText::new("...").strong());
                    }
                    ui.end_row();
                    for r in 0..table.row_count() {
                        for c in 0..ncols {
                            let cell = table.get(r, c).map(|v| v.to_string()).unwrap_or_default();
                            let cell: String = cell.chars().take(30).collect();
                            ui.label(cell);
                        }
                        if more_cols {
                            ui.label("...");
                        }
                        ui.end_row();
                    }
                });
        });
}

/// Every IANA zone whose name holds `filter`, ignoring case. 597 zones are
/// far too many to scroll, so the zone lists narrow from one filter box.
pub(crate) fn zones_matching(filter: &str) -> Vec<chrono_tz::Tz> {
    let needle = filter.to_ascii_lowercase();
    chrono_tz::TZ_VARIANTS
        .iter()
        .copied()
        .filter(|z| needle.is_empty() || z.name().to_ascii_lowercase().contains(&needle))
        .collect()
}

/// The filter box above one or more [`zone_combo`]s.
pub(crate) fn tz_filter_row(ui: &mut egui::Ui, filter: &mut String) -> egui::Response {
    let hint = octa::i18n::t("dialog.tc_tz_filter_hint");
    octa::ui::control_row::control_line(ui, |ui| {
        ui.label(octa::i18n::t("dialog.tc_tz_filter"))
            .on_hover_text(&hint);
        octa::ui::control_row::control_text_edit(ui, 200.0, egui::TextEdit::singleline(filter))
            .on_hover_text(&hint)
    })
    .inner
}

/// A labelled list of `zones` that sets `target`.
pub(crate) fn zone_combo(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    hint: &str,
    zones: &[chrono_tz::Tz],
    target: &mut chrono_tz::Tz,
) -> egui::Response {
    octa::ui::control_row::control_line(ui, |ui| {
        ui.label(label).on_hover_text(hint);
        egui::ComboBox::from_id_salt(id)
            .selected_text(target.name())
            .height(420.0)
            .show_ui(ui, |ui| {
                for z in zones {
                    ui.selectable_value(target, *z, z.name());
                }
            })
            .response
            .on_hover_text(hint)
    })
    .inner
}
