//! Find-near-duplicates dialog (Data -> Find near-duplicates...). Pick the
//! columns to compare, a method, a threshold, normalisation toggles, an
//! optional blocking column, and a row cap; **Find** runs the O(n^2) scan on a
//! background thread (mirroring the multi-search worker) with a **Cancel**
//! button. When the worker finishes, the chosen output is applied once: a
//! cluster column, orange row highlights on the active table, a clustered
//! report in a new tab, or a merge of each cluster into one row, which waits
//! for **Merge now** so the counts are seen first.
//!
//! The scan itself is the pure [`octa::data::fuzzy_duplicates::find_fuzzy_duplicates`].

use std::sync::atomic::Ordering;

use eframe::egui;
use egui::RichText;

use octa::data::fuzzy_duplicates::{
    FuzzyDupConfig, FuzzyResult, SimilarityMethod, find_fuzzy_duplicates,
};
use octa::data::{CellValue, ColumnInfo, DataTable, MarkColor, MarkKey};
use octa::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};

use crate::app::state::{FuzzyDuplicatesState, OctaApp, PendingMerge, TabState};

pub(crate) fn render_find_fuzzy_duplicates_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.fuzzy_duplicates_dialog.is_none() {
        return;
    }

    let col_names: Vec<String> = app.tabs[app.active_tab]
        .table
        .columns
        .iter()
        .map(|c| c.name.clone())
        .collect();

    let mut close = false;
    let mut run = false;
    let mut cancel = false;
    let mut merge_now = false;
    let mut cancel_merge = false;
    let readonly = app.is_readonly();
    let large = app.tabs[app.active_tab].large.is_some();
    let mut st = app.fuzzy_duplicates_dialog.take().unwrap();
    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;
    let is_running = st.running.load(Ordering::Relaxed);

    let dialog_id = egui::Id::new("octa_fuzzy_duplicates_dialog");
    let window = egui::Window::new("octa_fuzzy_duplicates")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(560.0)
            .default_height(520.0)
            .min_width(440.0)
            .min_height(300.0)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "fuzzy_header",
            RichText::new(octa::i18n::t("fuzzy_dup.title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        egui::Panel::bottom("fuzzy_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                if let Some(p) = &st.pending_merge {
                    ui.label(
                        octa::i18n::t("merge.confirm")
                            .replace("{rows}", &octa::ui::status_bar::format_number(p.rows))
                            .replace(
                                "{groups}",
                                &octa::ui::status_bar::format_number(p.groups.len()),
                            ),
                    );
                }
                octa::ui::control_row::control_line(ui, |ui| {
                    if st.pending_merge.is_some() {
                        if ui
                            .button(octa::i18n::t("merge.merge_now"))
                            .on_hover_text(octa::i18n::t("merge.merge_now_hint"))
                            .clicked()
                        {
                            merge_now = true;
                        }
                        if ui.button(octa::i18n::t("common.cancel")).clicked() {
                            cancel_merge = true;
                        }
                    } else if is_running {
                        ui.add(egui::Spinner::new());
                        ui.label(octa::i18n::t("fuzzy_dup.running"));
                        if ui.button(octa::i18n::t("fuzzy_dup.cancel")).clicked() {
                            cancel = true;
                        }
                    } else {
                        let can_run = !st.key_cols.is_empty()
                            && (st.out_cluster_col
                                || st.out_highlight
                                || st.out_new_tab
                                || st.out_merge);
                        if ui
                            .add_enabled(can_run, egui::Button::new(octa::i18n::t("fuzzy_dup.run")))
                            .clicked()
                        {
                            run = true;
                        }
                        if !can_run {
                            ui.label(
                                RichText::new(octa::i18n::t("fuzzy_dup.select_one"))
                                    .size(10.0)
                                    .color(ui.visuals().weak_text_color()),
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(octa::i18n::t("common.close")).clicked() {
                            close = true;
                        }
                    });
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(octa::i18n::t("fuzzy_dup.desc"))
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                    );
                    ui.add_space(6.0);
                    controls(
                        ui,
                        &mut st,
                        &col_names,
                        &app.tabs[app.active_tab].table,
                        readonly,
                        large,
                    );

                    if let Some(err) = &st.error {
                        ui.add_space(6.0);
                        octa::ui::message::selectable_message_sized(
                            ui,
                            ui.visuals().error_fg_color,
                            err,
                            Some(11.0),
                        );
                    }
                });
        });
    });

    if let Some(inner) = inner.as_ref() {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;

    if cancel {
        st.cancel.store(true, Ordering::Relaxed);
    }
    if merge_now {
        confirm_merge(app, &mut st);
    }
    if cancel_merge {
        st.pending_merge = None;
    }
    if run {
        start_scan(app, &mut st, &col_names);
    }

    // Keep repainting while the worker runs so the spinner animates and we
    // notice completion promptly.
    if st.running.load(Ordering::Relaxed) {
        ctx.request_repaint();
    } else if st.handle.is_some() {
        // Worker just finished: join it, then apply the output once.
        if let Some(h) = st.handle.take() {
            let _ = h.join();
        }
        if !st.applied {
            apply_output(app, &mut st, &col_names);
            st.applied = true;
        }
    }

    if close {
        st.cancel.store(true, Ordering::Relaxed);
        if let Some(h) = st.handle.take() {
            let _ = h.join();
        }
        app.fuzzy_duplicates_dialog = None;
        return;
    }
    app.fuzzy_duplicates_dialog = Some(st);
}

/// The picker controls (column checklist, method, threshold, normalisation,
/// blocking, row cap, output mode).
fn controls(
    ui: &mut egui::Ui,
    st: &mut FuzzyDuplicatesState,
    cols: &[String],
    table: &DataTable,
    readonly: bool,
    large: bool,
) {
    ui.label(RichText::new(octa::i18n::t("fuzzy_dup.key_columns")).strong())
        .on_hover_text(octa::i18n::t("fuzzy_dup.key_columns_help"));
    ui.label(
        RichText::new(octa::i18n::t("fuzzy_dup.key_columns_help"))
            .size(10.0)
            .color(ui.visuals().weak_text_color()),
    );
    egui::ScrollArea::vertical()
        .id_salt("fuzzy_cols")
        .auto_shrink([false, true])
        .max_height(140.0)
        .show(ui, |ui| {
            for (idx, name) in cols.iter().enumerate() {
                let mut on = st.key_cols.contains(&idx);
                if ui.checkbox(&mut on, name).changed() {
                    if on {
                        st.key_cols.insert(idx);
                    } else {
                        st.key_cols.remove(&idx);
                    }
                }
            }
        });
    ui.separator();

    octa::ui::control_row::control_line(ui, |ui| {
        ui.label(octa::i18n::t("fuzzy_dup.method"));
        egui::ComboBox::from_id_salt("fuzzy_method")
            .selected_text(method_label(st.method))
            .show_ui(ui, |ui| {
                for m in [
                    SimilarityMethod::EditRatio,
                    SimilarityMethod::JaroWinkler,
                    SimilarityMethod::TokenSet,
                ] {
                    if ui
                        .selectable_label(st.method == m, method_label(m))
                        .on_hover_text(method_hint(m))
                        .clicked()
                    {
                        st.method = m;
                    }
                }
            })
            .response
            .on_hover_text(method_hint(st.method));
    });

    ui.horizontal(|ui| {
        ui.label(octa::i18n::t("fuzzy_dup.threshold"))
            .on_hover_text(octa::i18n::t("fuzzy_dup.threshold_help"));
        // No DragValue value box (it shows a horizontal-resize cursor); render
        // a plain slider plus a percent label instead.
        ui.add(egui::Slider::new(&mut st.threshold_pct, 50.0..=100.0).show_value(false))
            .on_hover_text(octa::i18n::t("fuzzy_dup.threshold_help"));
        ui.label(format!("{:.0}%", st.threshold_pct));
    });
    ui.label(
        RichText::new(octa::i18n::t("fuzzy_dup.threshold_help"))
            .size(10.0)
            .color(ui.visuals().weak_text_color()),
    );

    ui.label(octa::i18n::t("fuzzy_dup.normalize"));
    ui.horizontal(|ui| {
        ui.checkbox(
            &mut st.normalize.lower,
            octa::i18n::t("fuzzy_dup.norm_lower"),
        );
        ui.checkbox(
            &mut st.normalize.collapse_ws,
            octa::i18n::t("fuzzy_dup.norm_ws"),
        );
        ui.checkbox(
            &mut st.normalize.strip_punct,
            octa::i18n::t("fuzzy_dup.norm_punct"),
        );
    });

    octa::ui::control_row::control_line(ui, |ui| {
        ui.label(octa::i18n::t("fuzzy_dup.block_on"))
            .on_hover_text(octa::i18n::t("fuzzy_dup.block_help"));
        let label = st
            .block_col
            .and_then(|c| cols.get(c).cloned())
            .unwrap_or_else(|| octa::i18n::t("fuzzy_dup.block_none"));
        egui::ComboBox::from_id_salt("fuzzy_block")
            .selected_text(label)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(
                        st.block_col.is_none(),
                        octa::i18n::t("fuzzy_dup.block_none"),
                    )
                    .clicked()
                {
                    st.block_col = None;
                }
                for (c, name) in cols.iter().enumerate() {
                    if ui.selectable_label(st.block_col == Some(c), name).clicked() {
                        st.block_col = Some(c);
                    }
                }
            })
            .response
            .on_hover_text(octa::i18n::t("fuzzy_dup.block_help"));
    });
    ui.label(
        RichText::new(octa::i18n::t("fuzzy_dup.block_help"))
            .size(10.0)
            .color(ui.visuals().weak_text_color()),
    );

    octa::ui::control_row::control_line(ui, |ui| {
        ui.label(octa::i18n::t("fuzzy_dup.max_rows"));
        ui.add(egui::TextEdit::singleline(&mut st.max_rows_text).desired_width(80.0));
    });

    ui.separator();
    ui.label(RichText::new(octa::i18n::t("fuzzy_dup.output")).strong());
    // A merge removes rows, so the two outputs that point at rows by their
    // place in the table make no sense beside it.
    ui.add_enabled(
        !st.out_merge,
        egui::Checkbox::new(
            &mut st.out_cluster_col,
            octa::i18n::t("fuzzy_dup.out_cluster_col"),
        ),
    )
    .on_disabled_hover_text(octa::i18n::t("merge.greyed_by_merge"));
    ui.add_enabled(
        !st.out_merge,
        egui::Checkbox::new(&mut st.out_highlight, octa::i18n::t("fuzzy_dup.highlight")),
    )
    .on_disabled_hover_text(octa::i18n::t("merge.greyed_by_merge"));
    ui.checkbox(&mut st.out_new_tab, octa::i18n::t("fuzzy_dup.new_tab"));
    ui.add_enabled(
        !readonly && !large,
        egui::Checkbox::new(&mut st.out_merge, octa::i18n::t("merge.out_merge")),
    )
    .on_hover_text(octa::i18n::t("merge.out_merge_hint"))
    .on_disabled_hover_text(octa::i18n::t(if large {
        "dialog.fd_filter_large"
    } else {
        "transform.readonly"
    }));
    if st.out_merge {
        st.out_cluster_col = false;
        st.out_highlight = false;
        ui.indent("fuzzy_merge", |ui| {
            crate::app::dialogs::merge_rules::merge_rules_ui(
                ui,
                "fuzzy_merge",
                &mut st.merge,
                table,
            );
        });
    }
}

fn method_label(m: SimilarityMethod) -> String {
    match m {
        SimilarityMethod::EditRatio => octa::i18n::t("similarity_method.edit_ratio"),
        SimilarityMethod::JaroWinkler => octa::i18n::t("similarity_method.jaro_winkler"),
        SimilarityMethod::TokenSet => octa::i18n::t("similarity_method.token_set"),
    }
}

fn method_hint(m: SimilarityMethod) -> String {
    match m {
        SimilarityMethod::EditRatio => octa::i18n::t("fuzzy_dup.method_edit_hint"),
        SimilarityMethod::JaroWinkler => octa::i18n::t("fuzzy_dup.method_jw_hint"),
        SimilarityMethod::TokenSet => octa::i18n::t("fuzzy_dup.method_token_hint"),
    }
}

/// Spawn the worker thread on a clone of the active table.
fn start_scan(app: &mut OctaApp, st: &mut FuzzyDuplicatesState, _cols: &[String]) {
    st.error = None;
    st.applied = false;
    if let Ok(mut slot) = st.result.lock() {
        *slot = None;
    }
    st.cancel.store(false, Ordering::Relaxed);
    st.running.store(true, Ordering::Relaxed);

    let max_rows = st
        .max_rows_text
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<usize>()
        .unwrap_or(20_000)
        .max(2);

    let cfg = FuzzyDupConfig {
        key_cols: st.key_cols.iter().copied().collect(),
        method: st.method,
        threshold: st.threshold_pct / 100.0,
        normalize: st.normalize,
        block_col: st.block_col,
        max_rows,
    };
    let table = app.tabs[app.active_tab].table.clone();
    let result = st.result.clone();
    let running = st.running.clone();
    let cancel = st.cancel.clone();

    let task = app.long_tasks.start(octa::i18n::t("fuzzy_dup.title"));
    let handle = std::thread::spawn(move || {
        let _task = task;
        // Clears `running` however the worker ends: a panic here used to
        // wedge the flag true for the rest of the session.
        let _running = crate::app::flag_guard::FlagOnDrop::new(running, false);
        let res = find_fuzzy_duplicates(&table, &cfg, &cancel);
        if let Ok(mut slot) = result.lock() {
            *slot = Some(res);
        }
    });
    st.handle = Some(handle);
}

/// Each cluster's rows, ascending, clusters by their first row.
pub(crate) fn fuzzy_groups(res: &FuzzyResult) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = res
        .clusters
        .iter()
        .map(|c| {
            let mut rows = c.rows.clone();
            rows.sort_unstable();
            rows
        })
        .filter(|rows| rows.len() > 1)
        .collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

/// Merge now: the pending groups on the tab they were found in, unless that
/// tab is gone or its table changed since the scan.
pub(crate) fn confirm_merge(app: &mut OctaApp, st: &mut FuzzyDuplicatesState) {
    if app.is_readonly() {
        return;
    }
    let Some(p) = st.pending_merge.take() else {
        return;
    };
    let Some(idx) = app.tabs.iter().position(|t| t.id == p.tab) else {
        st.error = Some(octa::i18n::t("merge.table_changed"));
        return;
    };
    let table = &app.tabs[idx].table;
    if table.row_count() != p.row_count || table.undo_stack.len() != p.undo_len {
        st.error = Some(octa::i18n::t("merge.table_changed"));
        return;
    }
    app.active_tab = idx;
    let draft = st.merge.clone();
    let _ = crate::app::dialogs::find_duplicates::merge_groups(app, p.groups, &draft);
}

/// Apply the finished scan's outputs (cluster column / highlight / new tab /
/// a pending merge) and report. Any combination of the output checkboxes may
/// be set, except that a merge greys the cluster column and highlight.
fn apply_output(app: &mut OctaApp, st: &mut FuzzyDuplicatesState, col_names: &[String]) {
    let res: Option<FuzzyResult> = st.result.lock().ok().and_then(|mut s| s.take());
    let Some(res) = res else {
        return;
    };

    let mut summary = if res.clusters.is_empty() {
        octa::i18n::t("fuzzy_dup.no_results")
    } else {
        octa::i18n::t("fuzzy_dup.found").replace("{n}", &res.clusters.len().to_string())
    };
    if res.capped {
        summary.push(' ');
        summary.push_str(
            &octa::i18n::t("fuzzy_dup.capped_note").replace("{n}", &res.compared_rows.to_string()),
        );
    }

    let active = app.active_tab;

    // Highlight: clear the previous run's rows first (not the user's marks).
    // Through `clear_mark`, not `marks.remove`: the direct removal skipped the
    // undo stack, so Ctrl+Z after a second run put marks back that the second
    // run had already taken away.
    if st.out_highlight && !st.out_merge {
        let prev = std::mem::take(&mut st.last_highlight_rows);
        for r in prev {
            app.tabs[active].table.clear_mark(MarkKey::Row(r));
        }
        let mut marked = Vec::new();
        for cluster in &res.clusters {
            for &row in &cluster.rows {
                app.tabs[active]
                    .table
                    .set_mark(MarkKey::Row(row), MarkColor::Orange);
                marked.push(row);
            }
        }
        st.last_highlight_rows = marked;
    }

    // cluster_id (+ score) columns on the active table, one undo step.
    if st.out_cluster_col && !st.out_merge && !res.clusters.is_empty() {
        add_cluster_columns(&mut app.tabs[active].table, &res);
        app.tabs[active].table_state.widths_initialized = false;
    }

    st.pending_merge = None;
    if st.out_merge && !res.clusters.is_empty() {
        let groups = fuzzy_groups(&res);
        let table = &app.tabs[active].table;
        st.pending_merge = Some(PendingMerge {
            tab: app.tabs[active].id,
            rows: groups.iter().map(Vec::len).sum(),
            groups,
            row_count: table.row_count(),
            undo_len: table.undo_stack.len(),
        });
    }

    if st.out_new_tab && !res.clusters.is_empty() {
        let report = build_cluster_report(&app.tabs[active].table, &res, col_names);
        let mut new_tab = TabState::new(app.settings.default_search_mode);
        new_tab.table = report;
        new_tab.filter_dirty = true;
        app.tabs.push(new_tab);
        // A pending merge works on the scanned tab: stay there.
        if st.pending_merge.is_none() {
            app.active_tab = app.tabs.len() - 1;
        }
    }

    app.tabs[app.active_tab].filter_dirty = true;
    app.status_message = Some((summary, std::time::Instant::now()));
}

/// Append `cluster_id` (Int) and `cluster_score` (text %) columns mapping each
/// clustered row to its 1-based cluster id; non-clustered rows get Null. One
/// undo step.
fn add_cluster_columns(tbl: &mut DataTable, res: &FuzzyResult) {
    let n = tbl.row_count();
    let mut id_for = vec![None::<i64>; n];
    let mut score_for = vec![None::<String>; n];
    for (i, c) in res.clusters.iter().enumerate() {
        for &r in &c.rows {
            if r < n {
                id_for[r] = Some(i as i64 + 1);
                score_for[r] = Some(format!("{:.0}%", c.score * 100.0));
            }
        }
    }
    let start = tbl.undo_stack.len();
    let id_idx = tbl.col_count();
    tbl.insert_column(id_idx, tbl.unique_column_name("cluster_id"), "Int64".into());
    for (r, v) in id_for.into_iter().enumerate() {
        tbl.set(r, id_idx, v.map(CellValue::Int).unwrap_or(CellValue::Null));
    }
    let score_idx = tbl.col_count();
    tbl.insert_column(
        score_idx,
        tbl.unique_column_name("cluster_score"),
        "Utf8".into(),
    );
    for (r, v) in score_for.into_iter().enumerate() {
        tbl.set(
            r,
            score_idx,
            v.map(CellValue::String).unwrap_or(CellValue::Null),
        );
    }
    tbl.coalesce_undo_since(start);
}

/// Build the clustered-report table: leading `cluster` + `score` columns, then
/// the original columns, rows ordered by cluster id.
fn build_cluster_report(src: &DataTable, res: &FuzzyResult, col_names: &[String]) -> DataTable {
    let mut columns = Vec::with_capacity(col_names.len() + 2);
    columns.push(ColumnInfo {
        name: octa::i18n::t("fuzzy_dup.col_cluster"),
        data_type: "Int64".to_string(),
    });
    columns.push(ColumnInfo {
        name: octa::i18n::t("fuzzy_dup.col_score"),
        data_type: "Utf8".to_string(),
    });
    for c in &src.columns {
        columns.push(c.clone());
    }

    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    for (cid, cluster) in res.clusters.iter().enumerate() {
        let score_pct = format!("{:.0}%", cluster.score * 100.0);
        for &r in &cluster.rows {
            let mut row = Vec::with_capacity(columns.len());
            row.push(CellValue::Int(cid as i64 + 1));
            row.push(CellValue::String(score_pct.clone()));
            for c in 0..src.col_count() {
                row.push(src.get(r, c).cloned().unwrap_or(CellValue::Null));
            }
            rows.push(row);
        }
    }

    DataTable {
        columns,
        rows,
        format_name: Some(octa::i18n::t("fuzzy_dup.title")),
        ..DataTable::empty()
    }
}

#[cfg(test)]
#[path = "find_fuzzy_duplicates_tests.rs"]
mod tests;
