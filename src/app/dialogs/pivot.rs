//! Pivot / Unpivot dialog. Reshapes the active table between long and wide
//! form via DuckDB's `PIVOT` / `UNPIVOT`, dropping the result into a fresh
//! detached tab (same pattern as the Summary tab in `tabs.rs`).
//!
//! - **Pivot** (long -> wide): spread one column's distinct values into new
//!   columns, aggregating a value column, grouped by the chosen identity
//!   columns. `PIVOT data ON on USING agg(value) GROUP BY g...`.
//! - **Unpivot** (wide -> long): melt several columns into a name/value pair.
//!   `UNPIVOT data ON c... INTO NAME name VALUE value`.

use eframe::egui;
use egui::RichText;

use octa::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};

use super::widgets::{
    PREVIEW_RESULT_ROWS, PREVIEW_SOURCE_ROWS, col_combo, multi_col_picker, render_preview_grid,
};
use crate::app::rows_behind::DrillSpec;
use crate::app::state::{OctaApp, PivotAgg, PivotKind, PivotState};

pub(crate) fn render_pivot_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.pivot_dialog.is_none() {
        return;
    }

    let schema = app.tabs[app.active_tab].table.columns.clone();
    let col_names: Vec<String> = schema.iter().map(|c| c.name.clone()).collect();

    let mut close = false;
    let mut run = false;
    let mut save_excel = false;
    // An Excel pivot is built from the rows in the file, so a tab that holds
    // only some of them would give a pivot over a slice.
    let partial = app.tabs[app.active_tab].source_has_more();
    // Work on a clone so the closure doesn't borrow `app` twice; written back
    // after the window closes.
    let mut st = app.pivot_dialog.take().unwrap();

    // Refresh the bounded preview only when the inputs changed (never per
    // frame, never against the full table).
    let key = preview_key(&st);
    if st.preview_key != key {
        st.preview = compute_preview(app, &st);
        st.excel_problem = excel_pivot(&st, &col_names)
            .and_then(|p| p.problem(&app.tabs[app.active_tab].table, octa::i18n::t));
        // A failed save was about the inputs it had.
        st.excel_error = None;
        st.preview_key = key;
    }
    let can_run = match st.kind {
        PivotKind::Pivot => st.on_col.is_some() && st.value_col.is_some(),
        PivotKind::Unpivot => st.unpivot_cols.len() >= 2,
    };
    let excel_why = match (st.kind, can_run) {
        (PivotKind::Unpivot, _) => Some(octa::i18n::t("dialog.pv_excel_pivot_only")),
        (_, false) => Some(octa::i18n::t("dialog.pv_need")),
        _ if partial => Some(octa::i18n::t("dialog.pv_excel_partial")),
        _ => st.excel_problem.clone(),
    };

    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;
    // A Pivot on a database tab runs on the server; its preview does not.
    let on_server = app.active_server_source().is_some();
    // The preview reads at most PREVIEW_SOURCE_ROWS of them.
    let loaded_rows = app.tabs[app.active_tab]
        .table
        .rows
        .len()
        .min(PREVIEW_SOURCE_ROWS);

    let dialog_id = egui::Id::new("octa_pivot_dialog");
    let window = egui::Window::new("octa_pivot")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(560.0)
            .default_height(560.0)
            .min_width(360.0)
            .min_height(200.0)
    });

    let inner = window.show(ctx, |ui| {
        // Header: title + window controls (minimize / maximize / close).
        if dialog_header(
            ui,
            "pivot_header",
            RichText::new(octa::i18n::t("dialog.pv_title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        // Footer: Run / Cancel, pinned to the bottom so resizing grows the body.
        egui::Panel::bottom("pivot_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                // Beside the button, at full size: why Excel cannot take these
                // inputs, or why the last save failed. It used to be a 10 pt
                // line between the pickers, seen only after a file was picked.
                if let Some(e) = &st.excel_error {
                    let red = ui.visuals().error_fg_color;
                    ui.label(
                        RichText::new(octa::i18n::t("dialog.pv_excel_failed"))
                            .strong()
                            .color(red),
                    );
                    octa::ui::message::selectable_message(ui, red, e);
                    ui.add_space(4.0);
                } else if let Some(p) = st
                    .excel_problem
                    .as_ref()
                    .filter(|p| excel_why.as_ref() == Some(*p))
                {
                    octa::ui::message::selectable_message(ui, ui.visuals().warn_fg_color, p);
                    ui.add_space(4.0);
                }
                octa::ui::control_row::control_line(ui, |ui| {
                    let b = ui
                        .add_enabled(can_run, egui::Button::new(octa::i18n::t("dialog.pv_run")))
                        .on_hover_text(octa::i18n::t("dialog.pv_run_hint"))
                        .on_disabled_hover_text(octa::ui::menu_entry::disabled_tip(
                            &octa::i18n::t("dialog.pv_run_hint"),
                            &octa::i18n::t("dialog.pv_need"),
                        ));
                    if b.clicked() {
                        run = true;
                    }
                    let excel = ui
                        .add_enabled(
                            excel_why.is_none(),
                            egui::Button::new(octa::i18n::t("dialog.pv_excel")),
                        )
                        .on_hover_text(octa::i18n::t("dialog.pv_excel_hint"))
                        .on_disabled_hover_text(octa::ui::menu_entry::disabled_tip(
                            &octa::i18n::t("dialog.pv_excel_hint"),
                            excel_why.as_deref().unwrap_or_default(),
                        ));
                    if excel.clicked() {
                        save_excel = true;
                    }
                    if !can_run {
                        ui.label(
                            RichText::new(octa::i18n::t("dialog.pv_need"))
                                .size(10.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(octa::i18n::t("common.cancel"))
                            .on_hover_text(octa::i18n::t("dialog.pv_cancel_hint"))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });

        // Body in the central area. No outer scroll area: the only growable
        // part is the column picker, which has its own bounded scroll, so the
        // dialog never stretches to fill the screen.
        egui::CentralPanel::default().show(ui, |ui| {
            octa::ui::control_row::control_line(ui, |ui| {
                ui.selectable_value(
                    &mut st.kind,
                    PivotKind::Pivot,
                    octa::i18n::t("dialog.pv_pivot"),
                )
                .on_hover_text(octa::i18n::t("dialog.pv_pivot_hint"));
                ui.selectable_value(
                    &mut st.kind,
                    PivotKind::Unpivot,
                    octa::i18n::t("dialog.pv_unpivot"),
                )
                .on_hover_text(octa::i18n::t("dialog.pv_unpivot_hint"));
            });
            ui.separator();
            match st.kind {
                PivotKind::Pivot => {
                    let allowed = st
                        .value_col
                        .and_then(|i| schema.get(i))
                        .map_or(PivotAgg::ALL, |c| PivotAgg::for_type(&c.data_type));
                    pivot_body(ui, &mut st, &col_names, allowed)
                }
                PivotKind::Unpivot => unpivot_body(ui, &mut st, &col_names),
            }
            // Plain-language explanation + bounded live preview, so the user
            // can see what the reshape does without already knowing the concept.
            ui.add_space(6.0);
            ui.separator();
            ui.label(RichText::new(explain_text(&st, &col_names)).italics());
            ui.add_space(4.0);
            match &st.preview {
                Some(Ok(table)) => {
                    ui.label(
                        RichText::new(octa::i18n::t("dialog.pv_preview"))
                            .strong()
                            .size(11.0),
                    );
                    if on_server && st.kind == PivotKind::Pivot {
                        ui.weak(octa::i18n::t("pushdown.preview_loaded").replace(
                            "{loaded}",
                            &octa::ui::status_bar::format_number(loaded_rows),
                        ));
                    }
                    render_preview_grid(ui, "pv", table);
                }
                Some(Err(e)) => {
                    octa::ui::message::selectable_message_sized(
                        ui,
                        ui.visuals().error_fg_color,
                        e,
                        Some(10.0),
                    );
                }
                None => {
                    ui.label(
                        RichText::new(octa::i18n::t("dialog.pv_preview_select"))
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                    );
                }
            }
        });
    });

    if let Some(inner) = inner.as_ref() {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;

    if run {
        execute_pivot(app, ctx, &st, &col_names);
        return; // dialog dropped (st not written back)
    }
    if save_excel {
        save_excel_pivot(app, &mut st, &col_names);
    }
    if !close {
        // Keep the dialog open with the edited state.
        app.pivot_dialog = Some(st);
    }
}

fn pivot_body(ui: &mut egui::Ui, st: &mut PivotState, cols: &[String], allowed: &[PivotAgg]) {
    // A clock time has no sum or average.
    if !allowed.contains(&st.agg) {
        st.agg = allowed[0];
    }
    ui.label(
        RichText::new(octa::i18n::t("dialog.pv_pivot_desc"))
            .size(10.0)
            .color(ui.visuals().weak_text_color()),
    );
    ui.add_space(4.0);
    egui::Grid::new("pivot_grid").num_columns(2).show(ui, |ui| {
        octa::ui::control_row::pin_control_height(ui);
        ui.label(octa::i18n::t("dialog.pv_on"))
            .on_hover_text(octa::i18n::t("dialog.pv_on_hint"));
        col_combo(ui, "pv_on", &mut st.on_col, cols)
            .on_hover_text(octa::i18n::t("dialog.pv_on_hint"));
        ui.end_row();

        ui.label(octa::i18n::t("dialog.pv_aggregate"))
            .on_hover_text(octa::i18n::t("dialog.pv_aggregate_hint"));
        octa::ui::control_row::control_line(ui, |ui| {
            egui::ComboBox::from_id_salt("pv_agg")
                .selected_text(st.agg.sql_fn())
                .show_ui(ui, |ui| {
                    for &a in allowed {
                        ui.selectable_value(&mut st.agg, a, a.sql_fn());
                    }
                })
                .response
                .on_hover_text(octa::i18n::t("dialog.pv_aggregate_hint"));
            ui.label(octa::i18n::t("dialog.pv_of"))
                .on_hover_text(octa::i18n::t("dialog.pv_of_hint"));
            col_combo(ui, "pv_value", &mut st.value_col, cols)
                .on_hover_text(octa::i18n::t("dialog.pv_of_hint"));
        });
        ui.end_row();
    });

    ui.add_space(6.0);
    ui.label(RichText::new(octa::i18n::t("dialog.pv_group_by")).strong())
        .on_hover_text(octa::i18n::t("dialog.pv_group_hint"));
    ui.label(
        RichText::new(octa::i18n::t("dialog.pv_group_desc"))
            .size(10.0)
            .color(ui.visuals().weak_text_color()),
    );
    ui.scope(|ui| multi_col_picker(ui, "pv_group", &mut st.group_cols, cols))
        .response
        .on_hover_text(octa::i18n::t("dialog.pv_group_hint"));
}

fn unpivot_body(ui: &mut egui::Ui, st: &mut PivotState, cols: &[String]) {
    ui.label(
        RichText::new(octa::i18n::t("dialog.pv_unpivot_desc"))
            .size(10.0)
            .color(ui.visuals().weak_text_color()),
    );
    ui.add_space(4.0);
    ui.label(RichText::new(octa::i18n::t("dialog.pv_unpivot_cols")).strong())
        .on_hover_text(octa::i18n::t("dialog.pv_unpivot_cols_hint"));
    ui.scope(|ui| multi_col_picker(ui, "pv_unpivot", &mut st.unpivot_cols, cols))
        .response
        .on_hover_text(octa::i18n::t("dialog.pv_unpivot_cols_hint"));

    ui.add_space(6.0);
    egui::Grid::new("unpivot_grid")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(octa::i18n::t("dialog.pv_name_col"))
                .on_hover_text(octa::i18n::t("dialog.pv_name_col_hint"));
            ui.text_edit_singleline(&mut st.name_col)
                .on_hover_text(octa::i18n::t("dialog.pv_name_col_hint"));
            ui.end_row();
            ui.label(octa::i18n::t("dialog.pv_value_col"))
                .on_hover_text(octa::i18n::t("dialog.pv_value_col_hint"));
            ui.text_edit_singleline(&mut st.value_name)
                .on_hover_text(octa::i18n::t("dialog.pv_value_col_hint"));
            ui.end_row();
        });
}

/// Build the PIVOT / UNPIVOT SQL from the dialog state. Resolves column
/// indices to names, then defers to the shared `octa::data::pivot` builders
/// (also used by the MCP `pivot` tool).
fn build_sql(st: &PivotState, schema: &[octa::data::ColumnInfo]) -> Option<String> {
    let name = |i: usize| schema.get(i).map(|c| c.name.clone());
    match st.kind {
        PivotKind::Pivot => {
            let on = name(st.on_col?)?;
            let value = name(st.value_col?)?;
            let group: Vec<String> = st.group_cols.iter().filter_map(|&i| name(i)).collect();
            Some(octa::data::pivot::pivot_sql(
                &on, st.agg, &value, &group, schema,
            ))
        }
        PivotKind::Unpivot => {
            let melt: Vec<String> = st.unpivot_cols.iter().filter_map(|&i| name(i)).collect();
            octa::data::pivot::unpivot_sql(&melt, &st.name_col, &st.value_name)
        }
    }
}

/// Plain-language sentence describing the configured reshape, resolving the
/// chosen column indices to names and deferring to the pure `octa::data::pivot`
/// explain helpers.
fn explain_text(st: &PivotState, cols: &[String]) -> String {
    match st.kind {
        PivotKind::Pivot => {
            let on = st
                .on_col
                .and_then(|i| cols.get(i))
                .cloned()
                .unwrap_or_default();
            let value = st
                .value_col
                .and_then(|i| cols.get(i))
                .cloned()
                .unwrap_or_default();
            let group: Vec<String> = st
                .group_cols
                .iter()
                .filter_map(|&i| cols.get(i).cloned())
                .collect();
            octa::data::pivot::explain_pivot(&on, st.agg, &value, &group)
        }
        PivotKind::Unpivot => {
            let melt: Vec<String> = st
                .unpivot_cols
                .iter()
                .filter_map(|&i| cols.get(i).cloned())
                .collect();
            octa::data::pivot::explain_unpivot(&melt, &st.name_col, &st.value_name)
        }
    }
}

/// Hash of the inputs the preview depends on, so it is recomputed only when one
/// of them changes.
fn preview_key(st: &PivotState) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    matches!(st.kind, PivotKind::Pivot).hash(&mut h);
    st.on_col.hash(&mut h);
    st.value_col.hash(&mut h);
    st.agg.sql_fn().hash(&mut h);
    st.group_cols.hash(&mut h);
    st.unpivot_cols.hash(&mut h);
    st.name_col.hash(&mut h);
    st.value_name.hash(&mut h);
    h.finish()
}

/// Run the reshape on a capped sample of the active table and return the first
/// rows, for the dialog preview. `None` when the inputs aren't sufficient yet
/// (so no SQL runs); `Err` carries the failure text.
fn compute_preview(
    app: &OctaApp,
    st: &PivotState,
) -> Option<Result<octa::data::DataTable, String>> {
    let sql = build_sql(st, &app.tabs[app.active_tab].table.columns)?;
    let mut snap = app.tabs[app.active_tab].table.clone();
    snap.apply_edits();
    snap.rows.truncate(PREVIEW_SOURCE_ROWS);
    snap.source_path = None;
    snap.total_rows = None;
    match octa::sql::run_query(&snap, &sql) {
        Ok(outcome) => {
            let mut table = outcome.table;
            table.rows.truncate(PREVIEW_RESULT_ROWS);
            Some(Ok(table))
        }
        Err(e) => Some(Err(format!("{e:#}"))),
    }
}

/// The Excel pivot the dialog's Pivot inputs describe, `None` until the
/// spread and value columns are picked.
fn excel_pivot(st: &PivotState, cols: &[String]) -> Option<octa::formats::xlsx_pivot::ExcelPivot> {
    let name = |i: Option<usize>| i.and_then(|i| cols.get(i)).cloned();
    Some(octa::formats::xlsx_pivot::ExcelPivot {
        on: name(st.on_col)?,
        value: name(st.value_col)?,
        agg: st.agg,
        group: st
            .group_cols
            .iter()
            .filter_map(|&i| cols.get(i).cloned())
            .collect(),
    })
}

/// **Save as Excel pivot...**: the tab's rows (edits applied) on a data sheet
/// and a native Excel pivot over them, laid out as the dialog shows. Stays
/// open either way; a failure is shown beside the button, a success in the
/// status bar. Inputs Excel would refuse are refused before the file picker
/// opens (the table may have changed since the button was last greyed).
///
/// ponytail: writes on the window thread like File > Export workbook does;
/// move it to a worker if a pivot over a million rows is reported as a freeze.
fn save_excel_pivot(app: &mut OctaApp, st: &mut PivotState, cols: &[String]) {
    let Some(pivot) = excel_pivot(st, cols) else {
        return;
    };
    let tab = &app.tabs[app.active_tab];
    if let Some(why) = pivot.problem(&tab.table, octa::i18n::t) {
        st.excel_error = Some(why);
        return;
    }
    let stem = tab
        .table
        .source_path
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_stem())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "pivot".to_string());
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Excel", &["xlsx"])
        .set_file_name(format!("{stem}_pivot.xlsx"))
        .save_file()
    else {
        return; // cancelled
    };
    let mut snap = tab.table.clone();
    snap.apply_edits();
    let opts = app.settings.write_options.xlsx;
    match octa::formats::excel_reader::write_workbook_with_pivot(
        &path,
        &[("Data".to_string(), &snap, None)],
        &opts,
        &pivot,
    ) {
        Ok(()) => {
            st.excel_error = None;
            app.status_message = Some((
                octa::i18n::t("dialog.pv_excel_done")
                    .replace("{path}", &path.display().to_string()),
                std::time::Instant::now(),
            ));
        }
        Err(e) => st.excel_error = Some(format!("{e:#}")),
    }
}

/// What a Pivot's result remembers of its settings.
fn drill_spec(st: &PivotState, cols: &[String]) -> Option<DrillSpec> {
    let group: Vec<String> = st
        .group_cols
        .iter()
        .filter_map(|&i| cols.get(i).cloned())
        .collect();
    let (on, value) = (cols.get(st.on_col?)?, cols.get(st.value_col?)?);
    Some(DrillSpec::pivot(cols, on, value, st.agg, &group))
}

/// Run the reshape. On a database tab that does not hold every row a Pivot
/// goes to the server; Unpivot turns columns into rows, so it stays on the
/// loaded rows and says why. A file tab runs as before.
fn execute_pivot(app: &mut OctaApp, ctx: &egui::Context, st: &PivotState, cols: &[String]) {
    let Some(sql) = build_sql(st, &app.tabs[app.active_tab].table.columns) else {
        return;
    };
    let verb = match st.kind {
        PivotKind::Pivot => octa::i18n::t("dialog.pv_pivot"),
        PivotKind::Unpivot => octa::i18n::t("dialog.pv_unpivot"),
    };
    let server = app.active_server_source();
    let pivot = (st.kind == PivotKind::Pivot)
        .then(|| drill_spec(st, cols))
        .flatten();
    let value_type = st
        .value_col
        .and_then(|i| app.tabs[app.active_tab].table.columns.get(i))
        .map(|c| c.data_type.clone())
        .unwrap_or_default();
    let sums = matches!(st.agg, PivotAgg::Sum | PivotAgg::Avg);
    match (st.kind, server) {
        (PivotKind::Pivot, Some(_))
            if octa::db::pushdown::sums_time_locally(sums, &[value_type.as_str()]) =>
        {
            let loaded =
                octa::ui::status_bar::format_number(app.tabs[app.active_tab].table.rows.len());
            let column = st
                .value_col
                .and_then(|i| cols.get(i))
                .cloned()
                .unwrap_or_default();
            let reason = octa::i18n::t("pushdown.time_sum_loaded")
                .replace("{loaded}", &loaded)
                .replace("{column}", &column);
            app.open_reshape_tab_local(&sql, &verb, "dialog.pv_failed", Some(reason), pivot);
        }
        (PivotKind::Pivot, Some(src)) => {
            let name = |i: Option<usize>| i.and_then(|i| cols.get(i)).cloned().unwrap_or_default();
            let spec = octa::db::pushdown::pivot::PivotSpec {
                columns: cols.to_vec(),
                on: name(st.on_col),
                agg: st.agg,
                value: name(st.value_col),
                value_type,
                group: st
                    .group_cols
                    .iter()
                    .filter_map(|&i| cols.get(i).cloned())
                    .collect(),
            };
            let job = crate::app::pushdown::ReshapeJob {
                spec: crate::app::pushdown::ReshapeSpec::Pivot(spec),
                local_sql: sql,
                label: verb,
                failed_key: "dialog.pv_failed",
            };
            app.start_pushdown(
                ctx,
                crate::app::pushdown::PushdownKind::Reshape(Box::new(job)),
                src,
            );
        }
        (PivotKind::Unpivot, Some(_)) => {
            let loaded =
                octa::ui::status_bar::format_number(app.tabs[app.active_tab].table.rows.len());
            let reason = octa::i18n::t("pushdown.unpivot_loaded").replace("{loaded}", &loaded);
            app.open_reshape_tab_local(&sql, &verb, "dialog.pv_failed", Some(reason), None);
        }
        (_, None) => app.open_reshape_tab_local(&sql, &verb, "dialog.pv_failed", None, pivot),
    }
}

#[cfg(test)]
#[path = "pivot_tests.rs"]
mod tests;
