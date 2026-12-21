//! The question a save asks when its format cannot hold a time zone: write
//! the clock alone, write text that names the zone, or add a column for it.
//! Set up by `file_io::zone_save`; never raised by auto-save. Nothing comes
//! picked, since each way gives something up.

use eframe::egui;
use octa::data::zone_save::{ZoneOptions, ZoneSave, names_problem, offset_columns, zoned_columns};
use octa::data::{DataTable, timestamp_timezone};
use octa::i18n::t;
use octa::ui::control_row::{control_grid, control_row, control_text_edit};
use octa::ui::message::{BANNER_LIST_MAX, elide_list};
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
    zone_rows,
};

use super::super::state::{OctaApp, ZoneSaveOf, ZoneSavePrompt};

/// Why Save is greyed, as an i18n key.
fn blocked(prompt: &ZoneSavePrompt) -> Option<&'static str> {
    match prompt.way {
        None => Some("zonesave.pick_first"),
        Some(ZoneSave::Column) => names_problem(&prompt.names, &prompt.columns),
        Some(_) => None,
    }
}

/// The question inside a dialog that writes files itself: names the columns
/// whose zone is at stake and lets the user pick. Draws nothing without any.
/// The dialog's own button waits while [`zone_block`] gives a reason.
pub(crate) fn zone_warning(
    ui: &mut egui::Ui,
    id: &str,
    zones: &mut ZoneOptions,
    columns: &[String],
) {
    if columns.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.label(egui::RichText::new(t("zonesave.body")).color(ui.visuals().warn_fg_color));
    ui.label(elide_list(columns, BANNER_LIST_MAX))
        .on_hover_text(columns.join("\n"));
    control_grid(ui, id, |ui| zone_rows(ui, id, zones, false, None));
}

/// Why a dialog with a [`zone_warning`] cannot write yet.
pub(crate) fn zone_block(zones: &ZoneOptions, columns: &[String]) -> Option<String> {
    (!columns.is_empty() && zones.save == ZoneSave::Ask).then(|| t("zonesave.pick_first"))
}

/// The columns of `table` that name a time zone, by name. For a file that
/// `types_dates` also those whose text does; any other keeps that text.
pub(crate) fn zoned_names(table: &DataTable, types_dates: bool) -> Vec<String> {
    let mut cols = zoned_columns(&table.columns);
    if types_dates {
        cols.extend(offset_columns(table));
        cols.sort_unstable();
    }
    cols.into_iter()
        .map(|c| table.columns[c].name.clone())
        .collect()
}

pub(crate) fn render_zone_save_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(prompt) = app.pending_zone_save.as_mut() else {
        return;
    };
    if let ZoneSaveOf::Tab { tab, .. } = &prompt.what
        && !app.tabs.iter().any(|t| t.id == *tab)
    {
        app.answer_zone_question(None);
        return;
    }
    let file = prompt
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (mut save, mut cancel) = (false, false);
    let dialog_id = egui::Id::new("octa_zone_save_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let center = center_on_first_show(ctx, egui::vec2(540.0, 380.0));
    let window = egui::Window::new("octa_zone_save")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(540.0)
            .default_height(380.0)
            .min_width(360.0)
            .min_height(240.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "zone_save_header",
            egui::RichText::new(t("zonesave.title")),
            &mut size,
        ) {
            cancel = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("zone_save_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                ui.checkbox(&mut prompt.remember, t("dialog.xstyle_remember"))
                    .on_hover_text(t("zonesave.remember_hint"));
                ui.add_space(4.0);
                control_row(ui, |ui| {
                    let why = blocked(prompt);
                    save = ui
                        .add_enabled(why.is_none(), egui::Button::new(t("password_save.save")))
                        .on_hover_text(t("zonesave.save_hint"))
                        .on_disabled_hover_text(why.map(t).unwrap_or_default())
                        .clicked();
                    cancel |= ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("zonesave.cancel_hint"))
                        .clicked();
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| question(ui, prompt, &file));
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    let closing = save || cancel;
    ctx.data_mut(|d| d.insert_temp(size_key, if closing { DialogSize::Normal } else { size }));
    if save {
        let way = prompt.way;
        app.answer_zone_question(way);
    } else if cancel {
        app.answer_zone_question(None);
    }
}

fn question(ui: &mut egui::Ui, prompt: &mut ZoneSavePrompt, file: &str) {
    ui.label(egui::RichText::new(file).strong());
    ui.label(t("zonesave.body"));
    for &c in &prompt.cols {
        let column = &prompt.columns[c];
        let zone = timestamp_timezone(&column.data_type).unwrap_or_default();
        ui.label(format!("- {} ({zone})", column.name));
    }
    ui.add_space(8.0);
    for way in ZoneSave::WAYS {
        if ui
            .radio(prompt.way == Some(way), t(way.i18n_key()))
            .on_hover_text(t(way.hint_key()))
            .clicked()
        {
            prompt.way = Some(way);
        }
    }
    if prompt.way != Some(ZoneSave::Column) {
        return;
    }
    ui.add_space(6.0);
    control_grid(ui, "zone_save_names", |ui| {
        for (&c, name) in prompt.cols.iter().zip(&mut prompt.names) {
            let hint = t("zonesave.name_hint");
            ui.label(t("zonesave.name").replace("{column}", &prompt.columns[c].name))
                .on_hover_text(&hint);
            control_text_edit(ui, 220.0, egui::TextEdit::singleline(name)).on_hover_text(&hint);
            ui.end_row();
        }
    });
    if let Some(why) = blocked(prompt) {
        ui.label(egui::RichText::new(t(why)).color(ui.visuals().warn_fg_color));
    }
}

#[cfg(test)]
#[path = "zone_save_tests.rs"]
mod tests;
