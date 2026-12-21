//! "Export workbook": write several open tabs into one `.xlsx`, one sheet per
//! tab.
//!
//! Excel write has always been single-sheet, so exporting five related tables
//! meant five files. The writing itself is
//! `octa::formats::excel_reader::write_workbook`; this dialog only decides
//! which tabs go in and under what sheet names.
//!
//! Sheet names are seeded from the tab labels and stay editable: a tab label
//! can be long, duplicated, or carry characters Excel refuses. Whatever the
//! user leaves is still corrected by `sanitize_sheet_name` before writing, so
//! the dialog cannot produce an invalid workbook.

use eframe::egui;
use egui::RichText;

use octa::i18n::t;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::{OctaApp, TabState, WorkbookState};
use super::zone_save::{zone_block, zone_warning, zoned_names};

impl OctaApp {
    /// Open the dialog, seeded with every tab that has columns. Chart tabs and
    /// blank tabs have nothing to write, so they are excluded rather than
    /// offered and then rejected.
    pub(crate) fn open_workbook_dialog(&mut self) {
        let mut selected = Vec::with_capacity(self.tabs.len());
        let mut names = Vec::with_capacity(self.tabs.len());
        for (idx, tab) in self.tabs.iter().enumerate() {
            let exportable = tab.table.col_count() > 0 && !tab.is_chart_tab;
            selected.push(exportable && idx == self.active_tab);
            names.push(sheet_name(tab));
        }
        self.workbook_dialog = Some(WorkbookState {
            zones: self.settings.write_options.zones.clone(),
            selected,
            names,
            error: None,
        });
    }
}

/// A tab's starting sheet name: the label, not the file name, so a renamed
/// tab keeps its name.
fn sheet_name(tab: &TabState) -> String {
    tab.title_display().trim_end_matches(" *").to_string()
}

impl WorkbookState {
    /// Keep one entry per tab, in tab order, as tabs move or close: each tick
    /// and name follows its tab, a tab not listed yet comes in unticked.
    pub(crate) fn remap_tabs(&mut self, map: &dyn Fn(usize) -> Option<usize>, tabs: &[TabState]) {
        let n = tabs.len();
        crate::app::refresh::follow_tabs(&mut self.selected, map, n, |_| false);
        crate::app::refresh::follow_tabs(&mut self.names, map, n, |j| sheet_name(&tabs[j]));
    }
}

pub(crate) fn render_workbook_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.workbook_dialog.is_none() {
        return;
    }

    let mut close = false;
    let mut export = false;

    let dialog_id = egui::Id::new("octa_workbook_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(460.0, 320.0));
    let window = egui::Window::new("octa_workbook")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(460.0)
            .min_width(380.0)
            .default_pos(center)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "workbook_header",
            RichText::new(t("workbook.title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        let Some(state) = app.workbook_dialog.as_mut() else {
            return;
        };
        let count = state.selected.iter().filter(|&&v| v).count();
        let zoned: Vec<String> = app
            .tabs
            .iter()
            .zip(state.selected.iter().zip(&state.names))
            .filter(|(_, (ticked, _))| **ticked)
            .flat_map(|(tab, (_, sheet))| {
                zoned_names(&tab.table, true)
                    .into_iter()
                    .map(move |column| format!("{column} ({sheet})"))
            })
            .collect();
        let zone_why = zone_block(&state.zones, &zoned);

        egui::Panel::bottom("workbook_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                octa::ui::control_row::control_line(ui, |ui| {
                    let btn = ui.add_enabled(
                        count > 0 && zone_why.is_none(),
                        egui::Button::new(format!("{} ({count})", t("workbook.export"))),
                    );
                    let btn = btn
                        .on_hover_text(t("workbook.export_hint"))
                        .on_disabled_hover_text(zone_why.unwrap_or_else(|| t("workbook.need_one")));
                    if btn.clicked() {
                        export = true;
                    }
                    if ui.button(t("common.cancel")).clicked() {
                        close = true;
                    }
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(t("workbook.hint"));
            ui.add_space(6.0);

            if ui
                .small_button(t("workbook.select_all"))
                .on_hover_text(t("workbook.select_all_hint"))
                .clicked()
            {
                state.selected.fill(true);
            }
            zone_warning(ui, "workbook_zones", &mut state.zones, &zoned);
            ui.add_space(4.0);

            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("workbook_rows")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new(t("workbook.tab_column")).strong());
                        ui.label(RichText::new(t("workbook.sheet_name")).strong())
                            .on_hover_text(t("workbook.sheet_name_hint"));
                        ui.end_row();

                        for idx in 0..state.selected.len() {
                            let mut checked = state.selected[idx];
                            let label = state.names[idx].clone();
                            if ui.checkbox(&mut checked, label).changed() {
                                state.selected[idx] = checked;
                            }
                            ui.add(
                                egui::TextEdit::singleline(&mut state.names[idx])
                                    .desired_width(180.0),
                            )
                            .on_hover_text(t("workbook.sheet_name_hint"));
                            ui.end_row();
                        }
                    });
            });

            if let Some(err) = state.error.clone() {
                ui.add_space(6.0);
                octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, &err);
            }
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if close || export {
                DialogSize::Normal
            } else {
                size
            },
        )
    });

    if export {
        app.export_workbook();
    }
    if close {
        app.workbook_dialog = None;
    }
}

impl OctaApp {
    /// Snapshot the ticked tabs and write them as one workbook.
    fn export_workbook(&mut self) {
        let Some(state) = self.workbook_dialog.as_ref() else {
            return;
        };
        let picks: Vec<(usize, String)> = state
            .selected
            .iter()
            .enumerate()
            .filter(|(_, v)| **v)
            .map(|(idx, _)| (idx, state.names[idx].clone()))
            .collect();
        if picks.is_empty() {
            return;
        }

        let Some(path) = rfd::FileDialog::new()
            .add_filter("Excel", &["xlsx"])
            .set_file_name("workbook.xlsx")
            .save_file()
        else {
            return; // cancelled: leave the dialog standing
        };

        // Snapshot first: `apply_edits` must not run on the live tables, and
        // the writer needs owned tables to borrow from.
        let excel = self.registry.reader_by_name("Excel");
        let tables: Vec<octa::data::DataTable> = picks
            .iter()
            .map(|(idx, _)| {
                let mut snap = self.tabs[*idx].table.clone();
                snap.apply_edits();
                octa::data::zone_save::settle(&mut snap, excel, &state.zones);
                snap
            })
            .collect();
        let sheets: Vec<(
            String,
            &octa::data::DataTable,
            Option<&octa::formats::write_options::TableStyle>,
        )> = picks
            .iter()
            .zip(tables.iter())
            .map(|((_, name), table)| (name.clone(), table, None))
            .collect();

        match octa::formats::excel_reader::write_workbook(&path, &sheets) {
            Ok(()) => {
                self.status_message = Some((
                    t("workbook.done")
                        .replace("{n}", &sheets.len().to_string())
                        .replace("{path}", &path.display().to_string()),
                    std::time::Instant::now(),
                ));
                for ((idx, _), table) in picks.iter().zip(tables.iter()) {
                    self.warn_partial_export(*idx, table.row_count());
                }
                self.workbook_dialog = None;
            }
            Err(e) => {
                if let Some(state) = self.workbook_dialog.as_mut() {
                    state.error = Some(format!("{e:#}"));
                }
            }
        }
    }
}
