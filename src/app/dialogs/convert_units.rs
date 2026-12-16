//! "Convert units" dialog (Columns menu): a column of measurements in another
//! unit, as a new column right after it. The work is
//! `octa::data::unit_convert`, shared with `--convert-units` and the MCP
//! tool `convert_units`. One undo step, recorded in the recipe. A database
//! tab converts the loaded rows.

use std::time::Instant;

use eframe::egui;
use egui::RichText;

use octa::data::unit_convert::{
    self, ConvertSpec, FromUnit, Quantity, UNITS, Unit, add_converted_column, label,
};
use octa::i18n::t;
use octa::ui::control_row::{control_grid, control_row};
use octa::ui::menu_entry::disabled_tip;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;
use super::widgets::col_combo;

/// Where the unit of each value comes from, as the radios list it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Fixed,
    Column,
    InCells,
}

pub(crate) struct ConvertUnitsState {
    pub(crate) col: Option<usize>,
    pub(crate) source: Source,
    pub(crate) from: Option<&'static Unit>,
    pub(crate) unit_col: Option<usize>,
    pub(crate) to: Option<&'static Unit>,
    pub(crate) error: Option<String>,
    size: DialogSize,
}

impl ConvertUnitsState {
    /// Starts on `col`; a column of text such as `12 kg` starts on
    /// "written in the cells", with the target list on that quantity.
    pub(crate) fn new(table: &octa::data::DataTable, col: Option<usize>) -> Self {
        let in_cells = col.and_then(|c| written_unit(table, c));
        Self {
            col,
            source: if in_cells.is_some() {
                Source::InCells
            } else {
                Source::Fixed
            },
            from: None,
            unit_col: None,
            to: in_cells
                .and_then(|u| unit_convert::units_of(u.quantity).find(|other| other.id != u.id)),
            error: None,
            size: DialogSize::default(),
        }
    }

    /// What the form asks for, or why it cannot be run yet.
    fn spec(&self) -> Result<ConvertSpec, String> {
        let column = self.col.ok_or_else(|| t("bands.apply_why"))?;
        let from = match self.source {
            Source::Fixed => FromUnit::Fixed(self.from.ok_or_else(|| t("unitconv.why_from"))?),
            Source::Column => {
                let c = self.unit_col.ok_or_else(|| t("unitconv.why_unit_column"))?;
                if c == column {
                    return Err(t("unitconv.err_same_column"));
                }
                FromUnit::Column(c)
            }
            Source::InCells => FromUnit::InCells,
        };
        let to = self.to.ok_or_else(|| t("unitconv.why_to"))?;
        if let FromUnit::Fixed(u) = from
            && u.quantity != to.quantity
        {
            return Err(t("unitconv.err_other_quantity"));
        }
        Ok(ConvertSpec { column, from, to })
    }
}

/// The unit most text cells of `col` are written in, among the first rows.
fn written_unit(table: &octa::data::DataTable, col: usize) -> Option<&'static Unit> {
    let values: Vec<Option<String>> = (0..table.row_count().min(1000))
        .map(|r| match table.get(r, col) {
            Some(octa::data::CellValue::String(s)) => Some(s.clone()),
            _ => None,
        })
        .collect();
    let refs: Vec<Option<&str>> = values.iter().map(|v| v.as_deref()).collect();
    let found = octa::data::units::detect_column(&refs)?;
    (found.flavour == octa::data::units::Flavour::Unit)
        .then(|| unit_convert::read_unit(&found.unit))
        .flatten()
}

/// A unit picker grouped by quantity; `only` keeps one quantity.
fn unit_combo(
    ui: &mut egui::Ui,
    id: &str,
    sel: &mut Option<&'static Unit>,
    only: Option<Quantity>,
    hint: &str,
) {
    let shown = sel.map_or_else(|| t("unitconv.choose"), label);
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(240.0)
        .height(400.0)
        .show_ui(ui, |ui| {
            for q in Quantity::ALL {
                if only.is_some_and(|o| o != q) {
                    continue;
                }
                ui.label(RichText::new(t(q.label_key())).strong());
                for u in UNITS.iter().filter(|u| u.quantity == q) {
                    if ui
                        .selectable_label(sel.is_some_and(|s| s.id == u.id), label(u))
                        .clicked()
                    {
                        *sel = Some(u);
                    }
                }
            }
        })
        .response
        .on_hover_text(t(hint));
}

impl OctaApp {
    /// Columns > Convert units... and the shortcut. Starts on the selected
    /// column.
    pub(crate) fn open_convert_units(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.table.col_count() == 0 || self.is_readonly() {
            return;
        }
        let col = tab.table_state.selected_cell.map(|(_, c)| c);
        self.convert_units_dialog = Some(ConvertUnitsState::new(&tab.table, col));
    }
}

pub(crate) fn render_convert_units_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(mut st) = app.convert_units_dialog.take() else {
        return;
    };
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let col_names: Vec<String> = tab.table.columns.iter().map(|c| c.name.clone()).collect();
    st.col = st.col.filter(|&c| c < col_names.len());
    st.unit_col = st.unit_col.filter(|&c| c < col_names.len());
    let spec = st.spec();
    let why_not = spec.as_ref().err().cloned();

    let mut close = false;
    let mut apply = false;
    let dialog_id = egui::Id::new("octa_convert_units_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or(st.size));
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(480.0, 320.0));
    let window = egui::Window::new("octa_convert_units")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(480.0)
            .default_height(320.0)
            .min_width(360.0)
            .default_pos(center)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "convert_units_header",
            RichText::new(t("unitconv.title")),
            &mut size,
        ) {
            close = true;
        }
        if minimized {
            return;
        }

        egui::Panel::bottom("convert_units_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                control_row(ui, |ui| {
                    let b = ui.add_enabled(why_not.is_none(), egui::Button::new(t("bands.apply")));
                    if b.clicked() {
                        apply = true;
                    }
                    match &why_not {
                        None => {
                            b.on_hover_text(t("bands.apply_hint"));
                        }
                        Some(w) => {
                            b.on_disabled_hover_text(disabled_tip(&t("bands.apply_hint"), w));
                        }
                    }
                    if ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("bands.cancel_hint"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            control_grid(ui, "convert_units_grid", |ui| {
                ui.label(t("bands.column"))
                    .on_hover_text(t("bands.column_hint"));
                col_combo(ui, "convert_units_col", &mut st.col, &col_names)
                    .on_hover_text(t("bands.column_hint"));
                ui.end_row();

                ui.label(t("unitconv.source"))
                    .on_hover_text(t("unitconv.source_hint"));
                control_row(ui, |ui| {
                    ui.radio_value(&mut st.source, Source::Fixed, t("unitconv.source_fixed"))
                        .on_hover_text(t("unitconv.source_fixed_hint"));
                    ui.radio_value(&mut st.source, Source::Column, t("unitconv.source_column"))
                        .on_hover_text(t("unitconv.source_column_hint"));
                    ui.radio_value(&mut st.source, Source::InCells, t("unitconv.source_cells"))
                        .on_hover_text(t("unitconv.source_cells_hint"));
                });
                ui.end_row();

                match st.source {
                    Source::Fixed => {
                        ui.label(t("unitconv.from"))
                            .on_hover_text(t("unitconv.from_hint"));
                        let before = st.from.map(|u| u.id);
                        unit_combo(
                            ui,
                            "convert_units_from",
                            &mut st.from,
                            None,
                            "unitconv.from_hint",
                        );
                        // A new quantity empties a target that no longer fits.
                        if st.from.map(|u| u.id) != before
                            && let (Some(f), Some(to)) = (st.from, st.to)
                            && f.quantity != to.quantity
                        {
                            st.to = None;
                        }
                        ui.end_row();
                    }
                    Source::Column => {
                        ui.label(t("unitconv.unit_column"))
                            .on_hover_text(t("unitconv.unit_column_hint"));
                        col_combo(ui, "convert_units_unit_col", &mut st.unit_col, &col_names)
                            .on_hover_text(t("unitconv.unit_column_hint"));
                        ui.end_row();
                    }
                    Source::InCells => {}
                }

                ui.label(t("unitconv.to"))
                    .on_hover_text(t("unitconv.to_hint"));
                let only = match st.source {
                    Source::Fixed => st.from.map(|u| u.quantity),
                    _ => None,
                };
                unit_combo(ui, "convert_units_to", &mut st.to, only, "unitconv.to_hint");
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t("unitconv.own_unit_note")).weak());
            if st.col.is_some()
                && let Some(why) = &why_not
            {
                octa::ui::message::selectable_message(ui, ui.visuals().warn_fg_color, why);
            }
            if let Some(e) = &st.error {
                octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, e);
            }
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;
    ctx.data_mut(|d| d.insert_temp(size_key, size));

    if apply
        && !app.is_readonly()
        && let Ok(spec) = spec
    {
        let tab = &mut app.tabs[app.active_tab];
        let start = tab.table.undo_stack.len();
        match add_converted_column(&mut tab.table, &spec) {
            Ok(out) => {
                tab.table.coalesce_undo_since(start);
                tab.filter_dirty = true;
                tab.table_state.widths_initialized = false;
                let name = |c: usize| tab.table.columns[c].name.clone();
                let step = octa::data::recipe::ConvertUnits {
                    column: name(spec.column),
                    to: spec.to.id.to_string(),
                    from: match spec.from {
                        FromUnit::Fixed(u) => Some(u.id.to_string()),
                        _ => None,
                    },
                    // The new column sits after the source, so a unit column
                    // to its right moved one place.
                    unit_column: match spec.from {
                        FromUnit::Column(c) if c > spec.column => Some(name(c + 1)),
                        FromUnit::Column(c) => Some(name(c)),
                        _ => None,
                    },
                };
                let mut msg = unit_convert::summary(&out);
                if tab.source_has_more() {
                    msg = format!("{msg} {}", t("cohort.loaded_note"));
                }
                app.status_message = Some((msg, Instant::now()));
                app.record_step(octa::data::recipe::RecipeStep::ConvertUnits(step));
                return;
            }
            Err(e) => st.error = Some(t(e.key())),
        }
    }
    if !close {
        app.convert_units_dialog = Some(st);
    }
}

#[cfg(test)]
#[path = "convert_units_tests.rs"]
mod tests;
