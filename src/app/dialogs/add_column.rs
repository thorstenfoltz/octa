//! "Insert Column" modal dialog: name + type + insert position + formula.
//! On confirm, the formula (if any) is evaluated for every existing row.

use eframe::egui;
use egui::RichText;

use octa::data;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::init::COLUMN_TYPES;
use super::super::state::OctaApp;

pub(crate) fn render_add_column_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if !app.tabs[app.active_tab].show_add_column_dialog {
        return;
    }
    let mut should_add = false;
    let mut close = false;

    // The dialog has no dedicated state struct (its fields live on TabState),
    // so persist the window-size mode in egui temp memory keyed by the dialog
    // id instead of adding another TabState field.
    let dialog_id = egui::Id::new("octa_add_column_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(360.0, 320.0));
    let window = egui::Window::new("octa_add_column")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true).default_width(360.0).default_pos(center)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "add_column_header",
            RichText::new(octa::i18n::t("dialog.add_column_title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        egui::Panel::bottom("add_column_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                octa::ui::control_row::control_line(ui, |ui| {
                    let problem = formula_problem(&app.tabs[app.active_tab].new_col_formula);
                    let add = egui::Button::new(octa::i18n::t("common.add"));
                    if ui
                        .add_enabled(problem.is_none(), add)
                        .on_disabled_hover_text(problem.unwrap_or_default())
                        .clicked()
                        && !app.tabs[app.active_tab].new_col_name.is_empty()
                    {
                        should_add = true;
                    }
                    if ui.button(octa::i18n::t("common.cancel")).clicked() {
                        close = true;
                    }
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(octa::i18n::t("dialog.field_name"));
                ui.text_edit_singleline(&mut app.tabs[app.active_tab].new_col_name);
            });
            // Autofill: show existing column names that match what the user
            // has typed so far. Clicking one fills the Name field.
            let typed = app.tabs[app.active_tab].new_col_name.clone();
            if !typed.is_empty() {
                let lower = typed.to_lowercase();
                let matches: Vec<String> = app.tabs[app.active_tab]
                    .table
                    .columns
                    .iter()
                    .filter(|c| {
                        let n = c.name.to_lowercase();
                        n != lower && n.contains(&lower)
                    })
                    .take(8)
                    .map(|c| c.name.clone())
                    .collect();
                if !matches.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(octa::i18n::t("dialog.autofill"))
                                .size(10.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                        for name in matches {
                            if ui.small_button(&name).clicked() {
                                app.tabs[app.active_tab].new_col_name = name;
                            }
                        }
                    });
                }
            }
            octa::ui::control_row::control_line(ui, |ui| {
                ui.label(octa::i18n::t("dialog.field_type"));
                egui::ComboBox::from_id_salt("col_type_combo")
                    .selected_text(app.tabs[app.active_tab].new_col_type.as_str())
                    .show_ui(ui, |ui| {
                        for t in COLUMN_TYPES {
                            ui.selectable_value(
                                &mut app.tabs[app.active_tab].new_col_type,
                                t.to_string(),
                                *t,
                            );
                        }
                    });
            });
            ui.add_space(4.0);
            octa::ui::control_row::control_line(ui, |ui| {
                ui.label(octa::i18n::t("dialog.insert_at_position"));
                let col_count = app.tabs[app.active_tab].table.col_count();
                // Plain text input instead of DragValue - DragValue draws
                // hover spinner arrows that look out of place in this dialog
                // and the value range is small enough that typing it is
                // easier than dragging. Empty buffer falls back to
                // `col_count + 1` (append at end).
                let target_pos = app.tabs[app.active_tab].insert_col_at.unwrap_or(col_count) + 1;
                if app.tabs[app.active_tab].insert_col_at_text.is_empty() {
                    app.tabs[app.active_tab].insert_col_at_text = target_pos.to_string();
                }
                let parsed = app.tabs[app.active_tab]
                    .insert_col_at_text
                    .trim()
                    .parse::<usize>()
                    .ok();
                let valid = parsed.is_some_and(|v| (1..=col_count + 1).contains(&v));
                let buf_is_empty = app.tabs[app.active_tab].insert_col_at_text.is_empty();
                let buf = &mut app.tabs[app.active_tab].insert_col_at_text;
                let mut text_edit = egui::TextEdit::singleline(buf).desired_width(48.0);
                if !valid && !buf_is_empty {
                    text_edit = text_edit.text_color(egui::Color32::from_rgb(220, 80, 80));
                }
                if ui.add(text_edit).changed()
                    && let Some(v) = app.tabs[app.active_tab]
                        .insert_col_at_text
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .filter(|v| (1..=col_count + 1).contains(v))
                {
                    app.tabs[app.active_tab].insert_col_at = Some(v - 1);
                }
                ui.label(format!("/ {}", col_count + 1));
            });
            octa::ui::control_row::control_line(ui, |ui| {
                ui.label(octa::i18n::t("dialog.field_formula"));
                ui.add(
                    egui::TextEdit::singleline(&mut app.tabs[app.active_tab].new_col_formula)
                        .hint_text(octa::i18n::t("dialog.formula_hint")),
                );
            });
            // The tip makes room for the problem, so nothing moves while typing.
            let (note, colour) = match formula_problem(&app.tabs[app.active_tab].new_col_formula) {
                Some(problem) => (problem, ui.visuals().error_fg_color),
                None => (
                    octa::i18n::t("dialog.add_column_tip"),
                    ui.visuals().weak_text_color(),
                ),
            };
            ui.label(RichText::new(note).size(10.0).color(colour));
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    // Persist size for the next frame; reset to Normal once the dialog closes
    // so a leftover Minimized/Maximized doesn't carry into the next open.
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if close || should_add {
                DialogSize::Normal
            } else {
                size
            },
        )
    });

    if should_add {
        add_formula_column(app);
    }
    if close {
        app.tabs[app.active_tab].show_add_column_dialog = false;
        app.tabs[app.active_tab].insert_col_at_text.clear();
    }
}

/// Why the formula cannot be used, `None` when it can. An empty one is fine:
/// the column is then added empty.
fn formula_problem(text: &str) -> Option<String> {
    (!text.trim().is_empty() && data::Formula::parse(text).is_none())
        .then(|| octa::i18n::t("dialog.formula_unreadable"))
}

/// Add the formula column the dialog describes, as ONE undo step.
fn add_formula_column(app: &mut OctaApp) {
    let tab = &mut app.tabs[app.active_tab];
    if formula_problem(&tab.new_col_formula).is_some() {
        return;
    }
    let start = tab.table.undo_stack.len();
    let idx = tab.insert_col_at.unwrap_or(tab.table.col_count());
    // Worked out before the column goes in: that moves the letters of every
    // column behind it, and the formula means the ones on screen.
    let row_count = tab.table.row_count();
    let results: Vec<data::FormulaOutcome> = match data::Formula::parse(&tab.new_col_formula) {
        Some(f) => (0..row_count).map(|r| f.evaluate(&tab.table, r)).collect(),
        None => Vec::new(),
    };
    if let Some(problem) = left_empty(&results, &tab.table) {
        tab.parse_error_banner = Some(problem);
    }

    let col_name = tab.new_col_name.clone();
    let col_type = tab.new_col_type.clone();
    tab.table.insert_column(idx, col_name, col_type);
    for (row, outcome) in results.into_iter().enumerate() {
        if let Some(value) = outcome.value {
            tab.table.set(row, idx, value);
        }
    }
    // The column and every formula value come out with one Ctrl+Z.
    tab.table.coalesce_undo_since(start);
    if let Some((row, _)) = tab.table_state.selected_cell {
        tab.table_state.selected_cell = Some((row, idx));
    }
    tab.table_state.widths_initialized = false;
    tab.filter_dirty = true;
    tab.show_add_column_dialog = false;
    tab.insert_col_at_text.clear();
}

/// What to say about the rows a formula left empty, by the reason: a cell that
/// is no number, and a division by zero.
fn left_empty(results: &[data::FormulaOutcome], table: &data::DataTable) -> Option<String> {
    let empty = results.iter().filter(|r| r.value.is_none());
    let (bad, div_zero): (Vec<_>, Vec<_>) = empty.partition(|r| r.bad_cell.is_some());
    let mut said = Vec::new();
    if let Some(first) = bad.first().and_then(|r| r.bad_cell.as_ref()) {
        said.push(format!(
            "{} {}/{} {}; {} \"{}\" {} {} = {:?}",
            octa::i18n::t("dialog.formula_skipped"),
            bad.len(),
            results.len(),
            octa::i18n::t("dialog.formula_rows"),
            octa::i18n::t("dialog.formula_first_ref"),
            table
                .columns
                .get(first.col)
                .map_or("?", |c| c.name.as_str()),
            octa::i18n::t("dialog.formula_row"),
            first.row + 1,
            first.content
        ));
    }
    if !div_zero.is_empty() {
        said.push(
            octa::i18n::t("dialog.formula_div_zero").replace("{n}", &div_zero.len().to_string()),
        );
    }
    (!said.is_empty()).then(|| said.join("\n"))
}

#[cfg(test)]
#[path = "add_column_tests.rs"]
mod tests;
