//! Find Duplicates dialog.
//!
//! Pick N key columns + an output mode, hit **Apply**, and the dialog
//! marks every duplicate row orange in place, opens a new tab containing
//! only the duplicates, filters the tab to (non-)repeats, drops the
//! repeats keeping the first or last occurrence, or merges each group into
//! one row by a rule per column. The engines live in
//! `octa::data::duplicates::find_duplicate_rows`,
//! `octa::data::dedupe::dedupe_dropped_indices` and
//! `octa::data::merge_duplicates`; this file is only the picker + dispatch.

use eframe::egui;
use egui::RichText;

use octa::data::dedupe::{KeepWhich, dedupe_dropped_indices};
use octa::data::duplicates::find_duplicate_rows;
use octa::data::{DataTable, MarkColor, MarkKey};
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::{DuplicateFilter, FindDuplicatesMode, OctaApp, TabState};
use super::merge_rules::{MergeRulesDraft, merge_rules_ui};

pub(crate) fn render_find_duplicates_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if !app.tabs[app.active_tab].show_find_duplicates {
        return;
    }

    // Pull a snapshot of the column list and the modal state up front so
    // the inner closure doesn't need to borrow `app` twice.
    let col_names: Vec<String> = app.tabs[app.active_tab]
        .table
        .columns
        .iter()
        .map(|c| c.name.clone())
        .collect();
    let mut key_cols = app.tabs[app.active_tab].find_duplicates_key_cols.clone();
    let mut mode = app.tabs[app.active_tab].find_duplicates_mode;
    let mut merge_draft = app.tabs[app.active_tab].find_duplicates_merge.clone();
    let is_large = app.tabs[app.active_tab].large.is_some();
    let readonly = app.is_readonly();
    // A mode picked on an ordinary tab must not stay selected when the dialog
    // is next opened on a large or read-only one, or Apply would silently do
    // nothing.
    if (is_large
        && matches!(
            mode,
            FindDuplicatesMode::FilterDuplicates | FindDuplicatesMode::FilterUnique
        ))
        || ((readonly || is_large)
            && matches!(
                mode,
                FindDuplicatesMode::Drop(_) | FindDuplicatesMode::Merge
            ))
    {
        mode = FindDuplicatesMode::Highlight;
    }
    let mut close_requested = false;
    let mut run_requested = false;

    let dialog_id = egui::Id::new("octa_find_duplicates_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(420.0, 460.0));
    let window = egui::Window::new("octa_find_duplicates")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(420.0)
            .default_height(460.0)
            .min_width(320.0)
            .min_height(220.0)
            .default_pos(center)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "find_duplicates_header",
            RichText::new(octa::i18n::t("dialog.fd_title")),
            &mut size,
        ) {
            close_requested = true;
        }

        if minimized {
            return;
        }

        egui::Panel::bottom("find_duplicates_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                octa::ui::control_row::control_line(ui, |ui| {
                    let can_run = !key_cols.is_empty();
                    let run_btn =
                        ui.add_enabled(can_run, egui::Button::new(octa::i18n::t("common.apply")));
                    if run_btn.clicked() {
                        run_requested = true;
                    }
                    if !can_run {
                        ui.label(
                            RichText::new(octa::i18n::t("dialog.fd_select_one"))
                                .size(10.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(octa::i18n::t("common.cancel")).clicked() {
                            close_requested = true;
                        }
                    });
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("fd_body")
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(octa::i18n::t("dialog.fd_key_columns"))
                            .strong()
                            .size(13.0),
                    );
                    ui.label(
                        RichText::new(octa::i18n::t("dialog.fd_key_desc"))
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                    );
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        if ui.small_button(octa::i18n::t("dialog.sel_all")).clicked() {
                            key_cols = (0..col_names.len()).collect();
                        }
                        if ui.small_button(octa::i18n::t("dialog.sel_none")).clicked() {
                            key_cols.clear();
                        }
                        ui.label(
                            RichText::new(format!(
                                "{} {}",
                                key_cols.len(),
                                octa::i18n::t("dialog.selected")
                            ))
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                        );
                    });
                    ui.separator();

                    egui::ScrollArea::vertical()
                        .max_height(220.0)
                        .show(ui, |ui| {
                            for (idx, name) in col_names.iter().enumerate() {
                                let mut on = key_cols.contains(&idx);
                                if ui.checkbox(&mut on, name).changed() {
                                    if on {
                                        key_cols.insert(idx);
                                    } else {
                                        key_cols.remove(&idx);
                                    }
                                }
                            }
                        });

                    ui.separator();
                    ui.label(
                        RichText::new(octa::i18n::t("dialog.fd_what_to_do"))
                            .strong()
                            .size(13.0),
                    );
                    ui.radio_value(
                        &mut mode,
                        FindDuplicatesMode::Highlight,
                        octa::i18n::t("dialog.fd_highlight"),
                    );
                    ui.radio_value(
                        &mut mode,
                        FindDuplicatesMode::NewTab,
                        octa::i18n::t("dialog.fd_new_tab"),
                    );
                    // A large-file tab filters against the file in SQL and never
                    // builds the row vector these two narrow, so they cannot work
                    // there. Greyed with the reason rather than hidden.
                    ui.add_enabled_ui(!is_large, |ui| {
                        ui.radio_value(
                            &mut mode,
                            FindDuplicatesMode::FilterDuplicates,
                            octa::i18n::t("dialog.fd_filter_dups"),
                        )
                        .on_hover_text(octa::i18n::t("dialog.fd_filter_dups_hint"))
                        .on_disabled_hover_text(octa::i18n::t("dialog.fd_filter_large"));
                        ui.radio_value(
                            &mut mode,
                            FindDuplicatesMode::FilterUnique,
                            octa::i18n::t("dialog.fd_filter_unique"),
                        )
                        .on_hover_text(octa::i18n::t("dialog.fd_filter_unique_hint"))
                        .on_disabled_hover_text(octa::i18n::t("dialog.fd_filter_large"));
                    });
                    // Drop and Merge edit the table, so they follow the read-only
                    // chokepoint like every other edit path; a large-file tab holds
                    // one page, never the rows they would rewrite.
                    let edit_why = if is_large {
                        "dialog.fd_filter_large"
                    } else {
                        "transform.readonly"
                    };
                    ui.add_enabled_ui(!readonly && !is_large, |ui| {
                        let dropping = matches!(mode, FindDuplicatesMode::Drop(_));
                        if ui
                            .radio(dropping, octa::i18n::t("dedupe.title"))
                            .on_hover_text(octa::i18n::t("dedupe.menu_hint"))
                            .on_disabled_hover_text(octa::i18n::t(edit_why))
                            .clicked()
                            && !dropping
                        {
                            mode = FindDuplicatesMode::Drop(KeepWhich::First);
                        }
                        if dropping {
                            ui.indent("fd_keep", |ui| {
                                ui.label(octa::i18n::t("dedupe.keep_label"));
                                ui.radio_value(
                                    &mut mode,
                                    FindDuplicatesMode::Drop(KeepWhich::First),
                                    octa::i18n::t("dedupe.keep_first"),
                                );
                                ui.radio_value(
                                    &mut mode,
                                    FindDuplicatesMode::Drop(KeepWhich::Last),
                                    octa::i18n::t("dedupe.keep_last"),
                                );
                            });
                        }
                        let merging = matches!(mode, FindDuplicatesMode::Merge);
                        if ui
                            .radio(merging, octa::i18n::t("merge.mode"))
                            .on_hover_text(octa::i18n::t("merge.mode_hint"))
                            .on_disabled_hover_text(octa::i18n::t(edit_why))
                            .clicked()
                        {
                            mode = FindDuplicatesMode::Merge;
                        }
                        if merging {
                            ui.indent("fd_merge", |ui| {
                                merge_rules_ui(
                                    ui,
                                    "fd_merge",
                                    &mut merge_draft,
                                    &app.tabs[app.active_tab].table,
                                );
                            });
                        }
                    });
                });
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if close_requested || run_requested {
                DialogSize::Normal
            } else {
                size
            },
        )
    });

    // Stash UI state changes back on the tab regardless of which button
    // closed the dialog.
    {
        let tab = &mut app.tabs[app.active_tab];
        tab.find_duplicates_key_cols = key_cols.clone();
        tab.find_duplicates_mode = mode;
        tab.find_duplicates_merge = merge_draft.clone();
    }

    if close_requested {
        app.tabs[app.active_tab].show_find_duplicates = false;
        return;
    }

    if !run_requested {
        return;
    }

    // --- Execute ---
    let key_cols_vec: Vec<usize> = {
        let mut v: Vec<usize> = key_cols.iter().copied().collect();
        v.sort_unstable();
        v
    };
    let dup_rows: Vec<usize> = {
        let tab = &app.tabs[app.active_tab];
        find_duplicate_rows(&tab.table, &key_cols_vec)
    };

    if dup_rows.is_empty() {
        app.status_message = Some((
            octa::i18n::t("dialog.fd_no_dups"),
            std::time::Instant::now(),
        ));
        app.tabs[app.active_tab].show_find_duplicates = false;
        return;
    }

    match mode {
        FindDuplicatesMode::Highlight => {
            let dup_count = dup_rows.len();
            let tab = &mut app.tabs[app.active_tab];
            // Marking is a replace, not an accumulate: without this, a second
            // run on different key columns leaves the first run's orange rows
            // behind and the colour stops meaning "duplicate". Goes through
            // `clear_mark` so the whole run is one undo step.
            let stale: Vec<MarkKey> = tab
                .table
                .marks
                .iter()
                .filter(|(k, c)| matches!(k, MarkKey::Row(_)) && **c == MarkColor::Orange)
                .map(|(k, _)| k.clone())
                .collect();
            for key in stale {
                tab.table.clear_mark(key);
            }
            for row_idx in dup_rows {
                tab.table.set_mark(MarkKey::Row(row_idx), MarkColor::Orange);
            }
            app.status_message = Some((
                format!(
                    "{} {} {} {}",
                    octa::i18n::t("dialog.fd_marked"),
                    dup_count,
                    octa::i18n::t("dialog.fd_dup_rows_orange"),
                    octa::i18n::t("dialog.fd_marked_suffix")
                ),
                std::time::Instant::now(),
            ));
        }
        FindDuplicatesMode::NewTab => {
            let dup_count = dup_rows.len();
            let key_summary: String = key_cols_vec
                .iter()
                .filter_map(|&c| col_names.get(c))
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let new_table =
                build_duplicates_table(&app.tabs[app.active_tab].table, &dup_rows, &key_summary);
            // Mirror `apply_loaded_table`'s tab-creation pattern: spawn a
            // fresh tab and activate it.
            let mut new_tab = TabState::new(app.settings.default_search_mode);
            new_tab.table = new_table;
            new_tab.filter_dirty = true;
            if new_tab.table.row_count() > 0 && new_tab.table.col_count() > 0 {
                new_tab.table_state.selected_cell = Some((0, 0));
            }
            app.tabs.push(new_tab);
            app.active_tab = app.tabs.len() - 1;
            app.status_message = Some((
                format!(
                    "{} {} {} ({}: {})",
                    octa::i18n::t("dialog.fd_opened"),
                    dup_count,
                    octa::i18n::t("dialog.fd_in_new_tab"),
                    octa::i18n::t("dialog.fd_key_label"),
                    key_summary
                ),
                std::time::Instant::now(),
            ));
        }
        FindDuplicatesMode::FilterDuplicates | FindDuplicatesMode::FilterUnique => {
            let keep_duplicates = mode == FindDuplicatesMode::FilterDuplicates;
            let dup_count = dup_rows.len();
            let tab = &mut app.tabs[app.active_tab];
            let kept = if keep_duplicates {
                dup_count
            } else {
                tab.table.row_count().saturating_sub(dup_count)
            };
            tab.duplicate_filter = Some(DuplicateFilter {
                key_cols: key_cols_vec.clone(),
                keep_duplicates,
            });
            tab.duplicate_filter_cache = None;
            tab.filter_dirty = true;
            app.status_message = Some((
                octa::i18n::t(if keep_duplicates {
                    "dialog.fd_filtered_dups"
                } else {
                    "dialog.fd_filtered_unique"
                })
                .replace("{n}", &kept.to_string()),
                std::time::Instant::now(),
            ));
        }
        FindDuplicatesMode::Drop(keep) => drop_duplicates(app, &key_cols_vec, keep),
        FindDuplicatesMode::Merge => merge_duplicates(app, &key_cols_vec, &merge_draft),
    }

    app.tabs[app.active_tab].show_find_duplicates = false;
}

/// Delete every repeat on `key_cols` (empty = whole row) except the `keep`
/// occurrence, as one undo step, and report the count in the status bar.
/// Shared with the clean-up panel's "duplicate rows" fix.
pub(crate) fn drop_duplicates(app: &mut OctaApp, key_cols: &[usize], keep: KeepWhich) {
    if app.is_readonly() {
        return;
    }
    let active = app.active_tab;
    let key_names = app.column_names(key_cols);

    // Merge pending cell edits so dedupe sees the visible values.
    app.tabs[active].table.apply_edits();

    // The engine tells us exactly which original rows to drop, in descending
    // order. Delete each (highest first, so indices don't shift) and coalesce
    // the per-row DeleteRow undo actions into one Batch, so a single Ctrl+Z
    // restores the full table.
    let dropped = dedupe_dropped_indices(&app.tabs[active].table, key_cols, keep);
    let removed = dropped.len();

    if removed > 0 {
        let undo_start = app.tabs[active].table.undo_stack.len();
        for row_idx in dropped {
            app.tabs[active].table.delete_row(row_idx);
        }
        app.tabs[active].table.coalesce_undo_since(undo_start);
        app.tabs[active].table.structural_changes = true;
        app.tabs[active].filter_dirty = true;
        app.tabs[active].table_state.widths_initialized = false;
        app.record_step(octa::data::recipe::RecipeStep::DropDuplicates(
            octa::data::recipe::DropDuplicates::new(key_names, keep),
        ));
    }

    app.status_message = Some((
        format!("{removed} {}", octa::i18n::t("dedupe.removed_status")),
        std::time::Instant::now(),
    ));
}

/// Merge each group of `key_cols` duplicates (empty = whole row) into one
/// row by `draft`'s rules, as one undo step.
pub(crate) fn merge_duplicates(app: &mut OctaApp, key_cols: &[usize], draft: &MergeRulesDraft) {
    if app.is_readonly() {
        return;
    }
    let active = app.active_tab;
    app.tabs[active].table.apply_edits();
    let groups = octa::data::merge_duplicates::exact_groups(&app.tabs[active].table, key_cols);
    if merge_groups(app, groups, draft).is_some() {
        // By name, so the recipe replays on next month's file; a column left
        // on First is the step's default and stays out of the file.
        let names = app.column_names(&(0..draft.rules.len()).collect::<Vec<_>>());
        let named = names
            .iter()
            .zip(&draft.rules)
            .filter(|(_, r)| **r != octa::data::merge_duplicates::MergeRule::First)
            .map(|(n, r)| (n.clone(), *r))
            .collect();
        let newest = draft.newest_by.and_then(|c| names.get(c).cloned());
        app.record_step(octa::data::recipe::RecipeStep::MergeDuplicates(
            octa::data::recipe::MergeDuplicates::new(app.column_names(key_cols), named, newest),
        ));
    }
}

/// Merge `groups` on the active tab by `draft`. One undo step; the status
/// line says how many rows became how many. `None` = nothing merged (no
/// groups, or a rule refused, which the status line names).
pub(crate) fn merge_groups(
    app: &mut OctaApp,
    groups: Vec<Vec<usize>>,
    draft: &MergeRulesDraft,
) -> Option<octa::data::merge_duplicates::MergePlan> {
    let active = app.active_tab;
    let now = std::time::Instant::now();
    let plan = match octa::data::merge_duplicates::plan(
        &app.tabs[active].table,
        &groups,
        &draft.rules,
        draft.newest_by,
    ) {
        Ok(p) if p.groups > 0 => p,
        Ok(_) => {
            app.status_message = Some((octa::i18n::t("dialog.fd_no_dups"), now));
            return None;
        }
        Err(e) => {
            app.status_message = Some((format!("{e:#}"), now));
            return None;
        }
    };
    let tab = &mut app.tabs[active];
    let start = tab.table.undo_stack.len();
    octa::data::merge_duplicates::apply(&mut tab.table, &plan);
    tab.table.coalesce_undo_since(start);
    tab.filter_dirty = true;
    tab.table_state.widths_initialized = false;
    app.status_message = Some((
        octa::i18n::t("merge.merged_status")
            .replace("{rows}", &octa::ui::status_bar::format_number(plan.rows))
            .replace(
                "{groups}",
                &octa::ui::status_bar::format_number(plan.groups),
            ),
        now,
    ));
    Some(plan)
}

/// Clone the columns + the chosen rows out of `src` into a fresh
/// `DataTable`, with the values on screen: `find_duplicate_rows` matched on
/// them, pending edits included, so the stored rows alone would list values
/// that are not duplicates at all. The new table has no source path so Save
/// prompts for one - same convention as the Parse-in-new-tab flow. The
/// format-name string carries a hint about how the tab was produced so the
/// title is informative.
fn build_duplicates_table(src: &DataTable, rows: &[usize], key_summary: &str) -> DataTable {
    DataTable {
        format_name: Some(format!(
            "{} {}",
            octa::i18n::t("dialog.fd_dup_by"),
            key_summary
        )),
        source_path: None,
        structural_changes: false,
        ..src.clone_with_rows(rows)
    }
}

#[cfg(test)]
#[path = "find_duplicates_tests.rs"]
mod tests;
