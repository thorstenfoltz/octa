//! Save As > Columns: the layout of a fixed-width file. Widths are typed
//! (a text field and a buffer each, never a drag value).

use eframe::egui;
use octa::data::DataTable;
use octa::formats::fwf_writer::{FwfColumn, FwfOptions, auto_columns, line_width, preview, ruler};
use octa::i18n::t;

/// What the section edits.
#[derive(Debug, Clone)]
pub(crate) struct FwfDraft {
    pub(crate) columns: Vec<FwfColumn>,
    pub(crate) width_bufs: Vec<String>,
    pub(crate) header: bool,
    pub(crate) gap: bool,
}

impl FwfDraft {
    pub(crate) fn new(table: &DataTable, decimal_comma: bool) -> Self {
        let columns = auto_columns(table, true, decimal_comma);
        let width_bufs = columns.iter().map(|c| c.width.to_string()).collect();
        Self {
            columns,
            width_bufs,
            header: true,
            gap: true,
        }
    }

    /// Take every buffer that holds a whole number of at least 1; drop zeros
    /// from left-aligned columns.
    pub(crate) fn sync_widths(&mut self) {
        for (col, buf) in self.columns.iter_mut().zip(&self.width_bufs) {
            if let Ok(w) = buf.trim().parse::<usize>()
                && w > 0
            {
                col.width = w;
            }
            col.zeros &= col.right;
        }
    }

    pub(crate) fn options(&self) -> FwfOptions {
        FwfOptions {
            columns: self.columns.clone(),
            header: self.header,
            gap: self.gap,
            ..FwfOptions::default()
        }
    }
}

const PREVIEW_LINES: usize = 6;

pub(crate) fn fwf_section(
    ui: &mut egui::Ui,
    draft: &mut FwfDraft,
    table: &DataTable,
    decimal_comma: bool,
) {
    ui.label(egui::RichText::new(t("fwf.columns")).strong());
    ui.label(egui::RichText::new(t("fwf.columns_intro")).small().weak());
    octa::ui::control_row::control_grid(ui, "save_as_fwf_columns", |ui| {
        for (i, c) in table.columns.iter().enumerate() {
            let (Some(buf), Some(col)) = (draft.width_bufs.get_mut(i), draft.columns.get_mut(i))
            else {
                break;
            };
            ui.label(&c.name);
            octa::ui::control_row::control_text_edit(ui, 48.0, egui::TextEdit::singleline(buf))
                .on_hover_text(t("fwf.width_hint"));
            ui.radio_value(&mut col.right, false, t("fwf.left"))
                .on_hover_text(t("fwf.left_hint"));
            ui.radio_value(&mut col.right, true, t("fwf.right"))
                .on_hover_text(t("fwf.right_hint"));
            ui.add_enabled(
                col.right,
                egui::Checkbox::new(&mut col.zeros, t("fwf.zeros")),
            )
            .on_hover_text(t("fwf.zeros_hint"))
            .on_disabled_hover_text(t("fwf.zeros_needs_right"));
            ui.end_row();
        }
    });
    octa::ui::control_row::control_line(ui, |ui| {
        ui.checkbox(&mut draft.header, t("fwf.header"))
            .on_hover_text(t("fwf.header_hint"));
        ui.checkbox(&mut draft.gap, t("fwf.gap"))
            .on_hover_text(t("fwf.gap_hint"));
    });
    draft.sync_widths();
    let opts = draft.options();
    ui.add_space(4.0);
    ui.label(egui::RichText::new(t("fwf.preview")).strong())
        .on_hover_text(t("fwf.preview_hint"));
    egui::ScrollArea::horizontal()
        .id_salt("save_as_fwf_preview")
        .show(ui, |ui| {
            let mono = egui::TextStyle::Monospace;
            ui.label(
                egui::RichText::new(ruler(line_width(&opts.columns, opts.gap)))
                    .text_style(mono.clone())
                    .weak(),
            );
            for line in preview(table, &opts, decimal_comma, PREVIEW_LINES) {
                ui.label(egui::RichText::new(line).text_style(mono.clone()));
            }
        });
}

#[cfg(test)]
#[path = "save_as_fwf_tests.rs"]
mod tests;
