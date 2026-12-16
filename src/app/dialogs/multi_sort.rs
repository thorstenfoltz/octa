//! Multi-column sort dialog. Sorts the active tab by an ordered list of
//! `(column, direction)` keys: the first key is the primary sort, later keys
//! break ties (see `DataTable::sort_rows_by`). A key can have its own order
//! of values (`data::custom_order`), arranged in a list under the keys.
//! App-level state, sorts in place (no new tab).

use eframe::egui;
use egui::RichText;

use octa::data::{DataTable, SortSpec, TextOrder, custom_order};
use octa::i18n::t;
use octa::ui::reorder::{ReorderList, RowControls, move_item};
use octa::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};

use crate::app::state::{MultiSortState, OctaApp, OrderEditor};

pub(crate) fn render_multi_sort_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.multi_sort_dialog.is_none() {
        return;
    }

    let col_names: Vec<String> = app.tabs[app.active_tab]
        .table
        .columns
        .iter()
        .map(|c| c.name.clone())
        .collect();
    // With no columns there is nothing to sort; close silently.
    if col_names.is_empty() {
        app.multi_sort_dialog = None;
        return;
    }

    let mut close = false;
    let mut run = false;
    let mut st = app.multi_sort_dialog.take().unwrap();
    // Clamp any stale column indices to the current table.
    for key in &mut st.keys {
        if key.col >= col_names.len() {
            key.col = 0;
            key.order.clear();
        }
    }
    let tab = &app.tabs[app.active_tab];
    // A database or a page-by-page file sorts where the rows are stored,
    // and knows only the usual order.
    let stored = tab.large.is_some()
        || crate::app::db_view::server_conn(
            tab,
            app.settings.db_pushdown,
            &app.settings.db_connections,
        )
        .is_some();
    if stored {
        st.editor = None;
        for key in &mut st.keys {
            key.order.clear();
        }
    }
    let ctx_own = OwnOrder {
        table: &tab.table,
        text_order: TextOrder::from_natural(app.settings.natural_sort),
        why_not: stored.then(|| t("greyed.own_order_stored")),
    };
    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;

    let dialog_id = egui::Id::new("octa_multi_sort_dialog");
    let window = egui::Window::new("octa_multi_sort")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(520.0)
            .default_height(360.0)
            .min_width(360.0)
            .min_height(180.0)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "multi_sort_header",
            RichText::new(octa::i18n::t("dialog.msort_title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        egui::Panel::bottom("multi_sort_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                octa::ui::control_row::control_line(ui, |ui| {
                    let can_run = !st.keys.is_empty();
                    if ui
                        .add_enabled(can_run, egui::Button::new(octa::i18n::t("common.apply")))
                        .clicked()
                    {
                        run = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(octa::i18n::t("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(
                RichText::new(octa::i18n::t("dialog.msort_intro"))
                    .size(10.0)
                    .color(ui.visuals().weak_text_color()),
            );
            ui.add_space(6.0);
            sort_keys_body(ui, &mut st, &col_names, &ctx_own);
            order_editor(ui, &mut st, &col_names, &ctx_own);
        });
    });

    if let Some(inner) = inner.as_ref() {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;

    if run {
        app.sort_tab_by(app.active_tab, &st.keys);
        app.record_sort_by(&st.keys);
        return; // dialog dropped
    }
    if !close {
        app.multi_sort_dialog = Some(st);
    }
}

/// What the own-order controls need from the tab, read once per frame.
struct OwnOrder<'a> {
    table: &'a DataTable,
    text_order: TextOrder,
    /// Why no key can have its own order here, if it cannot.
    why_not: Option<String>,
}

/// The ordered list of sort keys, each a column dropdown + direction toggle,
/// with up/down reorder, remove, and an "add key" button.
fn sort_keys_body(ui: &mut egui::Ui, st: &mut MultiSortState, cols: &[String], own: &OwnOrder) {
    let mut move_up: Option<usize> = None;
    let mut move_down: Option<usize> = None;
    let mut remove: Option<usize> = None;
    let mut toggle: Option<usize> = None;
    let key_count = st.keys.len();
    let open_key = st.editor.as_ref().map(|e| e.key);

    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .max_height(220.0)
        .show(ui, |ui| {
            for (i, key) in st.keys.iter_mut().enumerate() {
                octa::ui::control_row::control_line(ui, |ui| {
                    ui.label(
                        RichText::new(if i == 0 {
                            octa::i18n::t("dialog.msort_by")
                        } else {
                            octa::i18n::t("dialog.msort_then_by")
                        })
                        .size(11.0),
                    );
                    let before = key.col;
                    egui::ComboBox::from_id_salt(("msort_col", i))
                        .selected_text(cols.get(key.col).cloned().unwrap_or_default())
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for (c, name) in cols.iter().enumerate() {
                                ui.selectable_value(&mut key.col, c, name);
                            }
                        });
                    // The order was this column's values; another column's differ.
                    if key.col != before {
                        key.order.clear();
                    }
                    // Direction toggle.
                    let dir_label = if key.ascending {
                        octa::i18n::t("dialog.msort_asc")
                    } else {
                        octa::i18n::t("dialog.msort_desc")
                    };
                    if ui.button(dir_label).clicked() {
                        key.ascending = !key.ascending;
                    }
                    let shown = !key.order.is_empty() || open_key == Some(i);
                    let own_btn = ui.add_enabled(
                        own.why_not.is_none(),
                        egui::Button::selectable(shown, t("dialog.msort_own_order")),
                    );
                    let own_btn = match &own.why_not {
                        Some(why) => {
                            own_btn.on_disabled_hover_text(octa::ui::menu_entry::disabled_tip(
                                &t("dialog.msort_own_order_hint"),
                                why,
                            ))
                        }
                        None => own_btn.on_hover_text(t("dialog.msort_own_order_hint")),
                    };
                    if own_btn.clicked() {
                        toggle = Some(i);
                    }
                    // Reorder + remove controls.
                    // ASCII caret glyphs (egui's bundled font has no arrows).
                    if ui
                        .add_enabled(i > 0, egui::Button::new("^"))
                        .on_hover_text(octa::i18n::t("dialog.msort_move_up"))
                        .clicked()
                    {
                        move_up = Some(i);
                    }
                    if ui
                        .add_enabled(i + 1 < key_count, egui::Button::new("v"))
                        .on_hover_text(octa::i18n::t("dialog.msort_move_down"))
                        .clicked()
                    {
                        move_down = Some(i);
                    }
                    if ui
                        .add_enabled(key_count > 1, egui::Button::new("x"))
                        .on_hover_text(octa::i18n::t("dialog.msort_remove"))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
        });

    // The open list follows its key when keys move, and closes with it.
    let moved = |e: &mut Option<OrderEditor>, a: usize, b: usize| {
        if let Some(ed) = e {
            if ed.key == a {
                ed.key = b;
            } else if ed.key == b {
                ed.key = a;
            }
        }
    };
    if let Some(i) = move_up {
        st.keys.swap(i, i - 1);
        moved(&mut st.editor, i, i - 1);
    }
    if let Some(i) = move_down {
        st.keys.swap(i, i + 1);
        moved(&mut st.editor, i, i + 1);
    }
    if let Some(i) = remove {
        st.keys.remove(i);
        st.editor = match st.editor.take() {
            Some(ed) if ed.key == i => None,
            Some(ed) if ed.key > i => Some(OrderEditor {
                key: ed.key - 1,
                ..ed
            }),
            other => other,
        };
    }
    if let Some(i) = toggle {
        st.editor = match st.editor.take() {
            Some(ed) if ed.key == i => None,
            _ => Some(open_editor(&st.keys[i], i, own)),
        };
    }

    ui.add_space(6.0);
    if ui.button(octa::i18n::t("dialog.msort_add")).clicked() {
        // Default the new key to the first column not already used, else col 0.
        let used: Vec<usize> = st.keys.iter().map(|k| k.col).collect();
        let next = (0..cols.len()).find(|c| !used.contains(c)).unwrap_or(0);
        st.keys.push(SortSpec::new(next, true));
    }
}

/// The key's values for the list: its own order first, then any value of
/// the column the order does not name yet (new in this file), else the
/// column's values in the usual order. ponytail: read on the window thread
/// when the list opens, one pass over the rows; a worker if a huge table
/// makes the click stall.
fn open_editor(key: &SortSpec, index: usize, own: &OwnOrder) -> OrderEditor {
    let (all, more) = custom_order::values_of(own.table, key.col, own.text_order);
    let mut values = key.order.clone();
    let listed: std::collections::HashSet<String> =
        values.iter().map(|v| custom_order::fold(v)).collect();
    values.extend(
        all.into_iter()
            .filter(|v| !listed.contains(&custom_order::fold(v))),
    );
    OrderEditor {
        key: index,
        col: key.col,
        values,
        more,
    }
}

/// The open key's values, moved by handle or arrows, with the two ready
/// orders and a way back to the usual one. Every change is the key's order
/// at once; Apply sorts by it.
fn order_editor(ui: &mut egui::Ui, st: &mut MultiSortState, cols: &[String], own: &OwnOrder) {
    let Some(ed) = st.editor.as_mut() else { return };
    let Some(key) = st.keys.get_mut(ed.key) else {
        st.editor = None;
        return;
    };
    if key.col != ed.col {
        st.editor = None;
        return;
    }
    ui.add_space(8.0);
    ui.separator();
    let name = cols.get(ed.col).cloned().unwrap_or_default();
    ui.label(RichText::new(t("dialog.msort_order_of").replace("{column}", &name)).strong());
    let mut changed = false;
    octa::ui::control_row::control_row(ui, |ui| {
        for (label, hint, names) in [
            (
                "dialog.msort_weekdays",
                "dialog.msort_weekdays_hint",
                "chart.weekdays",
            ),
            (
                "dialog.msort_months",
                "dialog.msort_months_hint",
                "chart.months",
            ),
        ] {
            if ui.button(t(label)).on_hover_text(t(hint)).clicked() {
                let lists: Vec<Vec<String>> = [t(names), octa::i18n::t_english(names)]
                    .iter()
                    .map(|l| l.split(',').map(String::from).collect())
                    .collect();
                custom_order::arrange(&mut ed.values, &lists);
                changed = true;
            }
        }
        if ui
            .add_enabled(
                !key.order.is_empty(),
                egui::Button::new(t("dialog.msort_usual")),
            )
            .on_hover_text(t("dialog.msort_usual_hint"))
            .on_disabled_hover_text(t("dialog.msort_usual_already"))
            .clicked()
        {
            key.order.clear();
            *ed = open_editor(key, ed.key, own);
        }
    });
    let len = ed.values.len();
    let mut step: Option<(usize, usize)> = None;
    egui::ScrollArea::vertical()
        .id_salt("msort_order_values")
        .auto_shrink([false, true])
        .max_height(240.0)
        .show(ui, |ui| {
            for (i, v) in ed.values.iter().enumerate() {
                octa::ui::control_row::control_line(ui, |ui| {
                    let controls = RowControls::show(ui, ReorderList::SortOrder, i, len);
                    let last = ui.label(v);
                    step = step.or(controls.end(ui, &last));
                });
            }
        });
    if let Some((from, to)) = step {
        move_item(&mut ed.values, from, to);
        changed = true;
    }
    if changed {
        key.order = ed.values.clone();
    }
    let weak = ui.visuals().weak_text_color();
    ui.label(
        RichText::new(t("dialog.msort_rest_note"))
            .size(10.0)
            .color(weak),
    );
    if ed.more {
        ui.label(
            RichText::new(
                t("dialog.msort_more_note").replace("{n}", &custom_order::MAX_VALUES.to_string()),
            )
            .size(10.0)
            .color(weak),
        );
    }
}
