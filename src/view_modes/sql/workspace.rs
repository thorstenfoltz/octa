//! The workspace pane: `data`, the other open tabs, the saved libraries and
//! their tables, and the inspector that describes the selected one.

use super::*;
use crate::app::sql_panel::InspectorTarget;

/// Read-only workspace data threaded from the panel into the workspace
/// section renderers (bundled to keep the functions under the arg limit).
pub(super) struct WorkspaceData<'a> {
    pub(super) tables: &'a [WorkspaceRow],
    pub(super) libraries: &'a [LibraryRow],
}

pub(super) fn render_workspace_section(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    data: &WorkspaceData<'_>,
) -> bool {
    let extras = data.tables.iter().filter(|t| !t.is_active).count();
    let libraries = data.libraries.iter().filter(|l| !l.hidden).count();
    let summary = if extras == 0 && libraries == 0 {
        octa::i18n::t("sql.ws_only_data")
    } else {
        format!(
            "{} ({} {}, {} {})",
            octa::i18n::t("sql.workspace"),
            extras,
            octa::i18n::t("sql.extra_tables"),
            libraries,
            octa::i18n::t("library.count_label"),
        )
    };
    // The header carries the toggle and nothing else. The tree and the
    // inspector are two panes of the panel's splitter, which the caller lays
    // out with the editor and the result pane: they share one height between
    // the four of them, so growing the tree takes the space from a neighbour
    // instead of pushing the editor off the bottom of the panel.
    let resp = egui::CollapsingHeader::new(egui::RichText::new(summary).strong())
        .id_salt("sql_workspace_section")
        .default_open(tab.sql_workspace_open)
        .show(ui, |_| {});
    tab.sql_workspace_open = resp.openness > 0.5;
    ui.add_space(2.0);
    ui.separator();
    tab.sql_workspace_open
}

/// The Inspector pane: the selected table's columns.
pub(super) fn render_inspector_pane(
    ui: &mut egui::Ui,
    inspector_selection: Option<&InspectorTarget>,
    inspector_entry: Option<&crate::app::state::InspectorCacheEntry>,
    action: &mut SqlAction,
) {
    render_workspace_inspector(ui, inspector_selection, inspector_entry, action);
}

pub(super) fn render_workspace_list(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    data: &WorkspaceData<'_>,
    inspector_selection: Option<&crate::app::sql_panel::InspectorTarget>,
    action: &mut SqlAction,
) {
    let WorkspaceData { tables, libraries } = *data;
    let weak = ui.visuals().weak_text_color();
    egui::ScrollArea::vertical()
        .id_salt("sql_workspace_list_scroll")
        .auto_shrink([false, false])
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            for row in tables {
                let target = crate::app::sql_panel::InspectorTarget::RegisteredTable {
                    sql_name: row.sql_name.clone(),
                };
                let selected = inspector_selection == Some(&target);
                octa::ui::control_row::control_line(ui, |ui| {
                    let label = egui::RichText::new(&row.sql_name).strong();
                    let mut resp = ui.selectable_label(selected, label);
                    if !row.is_active {
                        resp = resp.on_hover_text(octa::i18n::t("sql.table_row_hint"));
                    }
                    if resp.clicked() {
                        action.select_inspector = Some(Some(target.clone()));
                    }
                    ui.label(
                        egui::RichText::new(format!(
                            "({} {})",
                            row.row_count,
                            octa::i18n::t("sql.rows")
                        ))
                        .small()
                        .color(weak),
                    )
                    .on_hover_text(row.origin.clone());
                    if row.is_active {
                        if ui
                            .small_button(octa::i18n::t("sql.refresh"))
                            .on_hover_text(octa::i18n::t("sql.refresh_hint"))
                            .clicked()
                        {
                            action.refresh_active = true;
                        }
                    } else if ui
                        .small_button("\u{00d7}")
                        .on_hover_text(octa::i18n::t("sql.remove_table_hint"))
                        .clicked()
                    {
                        action.remove_table = Some(row.sql_name.clone());
                    }
                });
            }
            for lib in libraries.iter().filter(|l| !l.hidden) {
                render_library(ui, tab, lib, inspector_selection, action);
            }
            let hidden: Vec<(String, String)> = libraries
                .iter()
                .filter(|l| l.hidden)
                .map(|l| (library_key(&l.id), l.name.clone()))
                .collect();
            action.show_library =
                crate::app::sidebar_hidden::hidden_section(ui, "sql_workspace_libraries", &hidden);
            ui.add_space(2.0);
            octa::ui::control_row::control_line(ui, |ui| {
                if ui
                    .button(octa::i18n::t("library.new_button"))
                    .on_hover_text(octa::i18n::t("library.new_button_hint"))
                    .clicked()
                {
                    action.new_library = true;
                }
            });
        });
}

/// The `sidebar_hidden` key of a saved library.
fn library_key(id: &str) -> String {
    crate::app::sidebar_hidden::key(crate::app::sidebar_hidden::Kind::Library, id)
}

/// One library: its name, kind and how a query writes it, its state, and,
/// opened, its schemas and tables. Drawing connects nothing: an opened
/// node's listing is asked for by the panel.
fn render_library(
    ui: &mut egui::Ui,
    tab: &TabState,
    lib: &LibraryRow,
    inspector_selection: Option<&InspectorTarget>,
    action: &mut SqlAction,
) {
    let weak = ui.visuals().weak_text_color();
    let key = format!("lib:{}", lib.name);
    let open = tab.sql_workspace_tree_expanded.contains(&key);
    octa::ui::control_row::control_line(ui, |ui| {
        let tri = collapsing_triangle(ui, open).on_hover_text(octa::i18n::t("library.toggle_hint"));
        // Greyed, never hidden: with the Libraries button off it still
        // opens and lists, and says how to use it in a query.
        let on = tab.sql_libraries;
        let mut text = egui::RichText::new(&lib.name).strong();
        if !on {
            text = text.color(weak);
        }
        let hover = if on {
            lib.source.clone()
        } else {
            format!("{}\n\n{}", octa::i18n::t("library.off_hint"), lib.source)
        };
        let name = ui
            .add(egui::Label::new(text).sense(egui::Sense::click()))
            .on_hover_text(hover);
        if tri.clicked() || name.clicked() {
            action.toggle_tree_key = Some(key.clone());
        }
        name.context_menu(|ui| {
            if crate::app::sidebar_hidden::hide_entry(ui) {
                action.hide_library = Some(library_key(&lib.id));
            }
        });
        ui.label(
            egui::RichText::new(format!(
                "[{}]",
                octa::i18n::t(&format!("library.kind_{}", lib.kind))
            ))
            .small()
            .color(weak),
        )
        .on_hover_text(&lib.source);
        if let Some(write_as) = &lib.write_as {
            ui.label(
                egui::RichText::new(write_as)
                    .small()
                    .monospace()
                    .color(weak),
            )
            .on_hover_text(octa::i18n::t("library.write_as_hint"));
        }
        match &lib.state {
            LibraryRowState::NotUsed => {
                ui.label(
                    egui::RichText::new(octa::i18n::t("library.state_unused"))
                        .small()
                        .italics()
                        .color(weak),
                )
                .on_hover_text(octa::i18n::t("library.state_unused_hint"));
            }
            LibraryRowState::Ready => {
                ui.label(
                    egui::RichText::new(octa::i18n::t("library.state_ready"))
                        .small()
                        .color(weak),
                )
                .on_hover_text(octa::i18n::t("library.state_ready_hint"));
            }
            LibraryRowState::Error(_) => {
                ui.label(
                    egui::RichText::new(octa::i18n::t("library.state_error"))
                        .small()
                        .color(ui.visuals().error_fg_color),
                );
            }
            LibraryRowState::SignIn(conn) => {
                if ui
                    .small_button(octa::i18n::t("library.sign_in"))
                    .on_hover_text(octa::i18n::t("library.sign_in_hint"))
                    .clicked()
                {
                    action.library_sign_in = Some(conn.clone());
                }
            }
        }
    });
    // Selectable, so the reason can be copied.
    if let LibraryRowState::Error(e) = &lib.state {
        ui.indent(("lib_error", &lib.name), |ui| {
            octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, e);
        });
    }
    if !open {
        return;
    }
    render_tree(ui, &lib.name, &lib.tree, 18.0, inspector_selection, action);
}

/// What an opened library, or an opened schema of it, shows: its schemas,
/// its tables, or why there are none yet.
fn render_tree(
    ui: &mut egui::Ui,
    lib: &str,
    tree: &LibraryTree,
    indent: f32,
    inspector_selection: Option<&InspectorTarget>,
    action: &mut SqlAction,
) {
    let weak = ui.visuals().weak_text_color();
    let note = |ui: &mut egui::Ui, text: String| {
        octa::ui::control_row::control_line(ui, |ui| {
            ui.add_space(indent);
            ui.label(egui::RichText::new(text).small().italics().color(weak));
        });
    };
    match tree {
        LibraryTree::AfterQuery => note(ui, octa::i18n::t("library.tables_after_query")),
        LibraryTree::Loading => {
            octa::ui::control_row::control_line(ui, |ui| {
                ui.add_space(indent);
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(
                    egui::RichText::new(octa::i18n::t("sql.loading"))
                        .small()
                        .color(weak),
                );
            });
        }
        LibraryTree::Error(e) => {
            ui.indent(("lib_tree_error", lib, indent as i32), |ui| {
                // Selectable, so the reason can be copied.
                octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, e);
            });
        }
        LibraryTree::SignIn(conn) => {
            octa::ui::control_row::control_line(ui, |ui| {
                ui.add_space(indent);
                if ui
                    .small_button(octa::i18n::t("library.sign_in"))
                    .on_hover_text(octa::i18n::t("library.sign_in_hint"))
                    .clicked()
                {
                    action.library_sign_in = Some(conn.clone());
                }
            });
        }
        LibraryTree::Tables(ts) if ts.is_empty() => {
            note(ui, octa::i18n::t("views.ws_no_tables"));
        }
        LibraryTree::Schemas(ss) if ss.is_empty() => {
            note(ui, octa::i18n::t("views.ws_no_tables"));
        }
        LibraryTree::Tables(ts) => {
            for t in ts {
                library_table_row(ui, lib, t, indent, inspector_selection, action);
            }
        }
        LibraryTree::Schemas(ss) => {
            for s in ss {
                octa::ui::control_row::control_line(ui, |ui| {
                    ui.add_space(indent);
                    let tri = collapsing_triangle(ui, s.open)
                        .on_hover_text(octa::i18n::t("library.toggle_hint"));
                    let name = ui.add(
                        egui::Label::new(egui::RichText::new(&s.name)).sense(egui::Sense::click()),
                    );
                    if tri.clicked() || name.clicked() {
                        action.toggle_tree_key = Some(s.key.clone());
                    }
                });
                if s.open {
                    render_tree(
                        ui,
                        lib,
                        &s.tables,
                        indent + 14.0,
                        inspector_selection,
                        action,
                    );
                }
            }
        }
    }
}

/// One table of a library: its name (the Inspector's selection) and, for a
/// fetched copy, its age and Refresh.
fn library_table_row(
    ui: &mut egui::Ui,
    lib: &str,
    t: &LibraryTableRow,
    indent: f32,
    inspector_selection: Option<&InspectorTarget>,
    action: &mut SqlAction,
) {
    let weak = ui.visuals().weak_text_color();
    let target = InspectorTarget::LibraryTable {
        parts: t.parts.clone(),
    };
    let selected = inspector_selection == Some(&target);
    octa::ui::control_row::control_line(ui, |ui| {
        ui.add_space(indent);
        let shown = t.parts.last().cloned().unwrap_or_default();
        if ui
            .selectable_label(selected, shown)
            .on_hover_text(octa::i18n::t("library.table_hint").replace("{table}", &t.written()))
            .clicked()
        {
            action.select_inspector = Some(Some(target.clone()));
        }
        if let Some(secs) = t.fetched_secs_ago {
            ui.label(
                egui::RichText::new(
                    octa::i18n::t("library.fetched_ago").replace("{age}", &age_text(secs)),
                )
                .small()
                .color(weak),
            );
            if ui
                .small_button(octa::i18n::t("sql.refresh"))
                .on_hover_text(octa::i18n::t("library.refresh_table_hint"))
                .clicked()
            {
                action.refresh_library_table = Some((lib.to_string(), t.written()));
            }
        }
    });
}

/// `42 s`, `5 min`, `3 h`: SI-style symbols, so no locale key per unit.
fn age_text(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h", secs / 3600),
    }
}

/// Paint a small collapsing triangle as a clickable widget. Replaces the
/// unicode `\u{25b8}` / `\u{25be}` glyphs the workspace tree used to draw -
/// the bundled font doesn't ship the geometric-shapes block, so users saw
/// tofu squares instead of arrows. Drawing the triangle directly via
/// `egui::Painter` is font-independent.
fn collapsing_triangle(ui: &mut egui::Ui, open: bool) -> egui::Response {
    let size = egui::vec2(12.0, ui.spacing().interact_size.y.min(16.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let stroke = ui.style().interact(&resp).fg_stroke;
        let center = rect.center();
        let r = 4.0;
        let points = if open {
            // Down-pointing triangle (▾)
            vec![
                center + egui::vec2(-r, -r * 0.5),
                center + egui::vec2(r, -r * 0.5),
                center + egui::vec2(0.0, r * 0.8),
            ]
        } else {
            // Right-pointing triangle (▸)
            vec![
                center + egui::vec2(-r * 0.5, -r),
                center + egui::vec2(-r * 0.5, r),
                center + egui::vec2(r * 0.8, 0.0),
            ]
        };
        ui.painter()
            .add(egui::Shape::convex_polygon(points, stroke.color, stroke));
    }
    resp
}

fn render_workspace_inspector(
    ui: &mut egui::Ui,
    inspector_selection: Option<&crate::app::sql_panel::InspectorTarget>,
    inspector_entry: Option<&crate::app::state::InspectorCacheEntry>,
    action: &mut SqlAction,
) {
    let weak = ui.visuals().weak_text_color();
    let strong = ui.visuals().strong_text_color();
    let target = match inspector_selection {
        Some(t) => t,
        None => {
            ui.label(
                egui::RichText::new(octa::i18n::t("sql.inspector"))
                    .strong()
                    .color(strong),
            );
            ui.add_space(4.0);
            ui.label(egui::RichText::new(octa::i18n::t("sql.inspector_empty")).weak());
            return;
        }
    };
    let qualified = target.qualified_sql();
    // Top header bar - qualified name + clear-selection button. Docked so it
    // stays visible no matter how short the inspector pane is.
    egui::Panel::top("sql_inspector_header")
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(&qualified)
                        .strong()
                        .monospace()
                        .color(strong),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("\u{00d7}")
                        .on_hover_text(octa::i18n::t("sql.clear_inspector_hint"))
                        .clicked()
                    {
                        action.select_inspector = Some(None);
                    }
                });
            });
            ui.separator();
        });
    // Bottom action bar - Copy / Insert / Run. Docked so it never scrolls
    // out of view even when the column list is long.
    egui::Panel::bottom("sql_inspector_actions")
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if ui
                    .small_button(octa::i18n::t("sql.copy_name"))
                    .on_hover_text(octa::i18n::t("sql.copy_name_hint"))
                    .clicked()
                {
                    action.copy_qualified = Some(qualified.clone());
                }
                if ui
                    .small_button(octa::i18n::t("sql.insert"))
                    .on_hover_text(format!(
                        "{} `SELECT * FROM {qualified} LIMIT 100;`",
                        octa::i18n::t("sql.insert_hint")
                    ))
                    .clicked()
                {
                    action.insert_qualified = Some(qualified.clone());
                }
                if ui
                    .small_button(octa::i18n::t("sql.run_table"))
                    .on_hover_text(format!(
                        "{} `SELECT * FROM {qualified} LIMIT 100`",
                        octa::i18n::t("sql.run_table_hint")
                    ))
                    .clicked()
                {
                    action.run_qualified = Some(qualified.clone());
                }
            });
            ui.add_space(2.0);
        });
    // Central body - columns grid + sample table inside a scroll area that
    // fills whatever vertical room is between the header and the action bar.
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let entry = match inspector_entry {
                Some(e) => e,
                None => {
                    ui.label(egui::RichText::new(octa::i18n::t("sql.loading")).weak());
                    return;
                }
            };
            let inspection = match &entry.result {
                Ok(i) => i,
                Err(msg) => {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 80, 80),
                        octa::i18n::t("views.error_prefix").replace("{error}", &msg.to_string()),
                    );
                    return;
                }
            };
            let row_count_str = inspection
                .row_count
                .map(format_number)
                .unwrap_or_else(|| "?".to_string());
            ui.label(
                egui::RichText::new(
                    octa::i18n::t("views.ws_cols_rows")
                        .replace("{cols}", &inspection.columns.len().to_string())
                        .replace("{rows}", &row_count_str),
                )
                .small()
                .color(weak),
            );
            ui.add_space(4.0);

            egui::ScrollArea::vertical()
                .id_salt("sql_inspector_scroll")
                .auto_shrink([false, false])
                .min_scrolled_height(0.0)
                .show(ui, |ui| {
                    egui::Grid::new("sql_inspector_columns")
                        .num_columns(2)
                        .spacing(egui::vec2(10.0, 2.0))
                        .show(ui, |ui| {
                            for col in &inspection.columns {
                                ui.label(egui::RichText::new(&col.name).monospace());
                                ui.label(
                                    egui::RichText::new(octa::data::type_label(&col.data_type))
                                        .monospace()
                                        .small()
                                        .color(weak),
                                );
                                ui.end_row();
                            }
                        });
                    if !inspection.sample_rows.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(
                                octa::i18n::t("views.ws_sample")
                                    .replace("{n}", &inspection.sample_rows.len().to_string()),
                            )
                            .small()
                            .color(weak),
                        );
                        ui.add_space(2.0);
                        use egui_extras::{Column, TableBuilder};
                        let mut builder = TableBuilder::new(ui)
                            .striped(true)
                            .resizable(true)
                            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                        for _ in &inspection.columns {
                            builder = builder.column(Column::auto().at_least(60.0).resizable(true));
                        }
                        builder
                            .header(18.0, |mut header| {
                                for col in &inspection.columns {
                                    header.col(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&col.name).small().monospace(),
                                            )
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                        );
                                    });
                                }
                            })
                            .body(|mut body| {
                                for row in &inspection.sample_rows {
                                    body.row(16.0, |mut r| {
                                        for cell in row {
                                            r.col(|ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(cell)
                                                            .small()
                                                            .monospace(),
                                                    )
                                                    .wrap_mode(egui::TextWrapMode::Truncate),
                                                );
                                            });
                                        }
                                    });
                                }
                            });
                    }
                });
        });
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
