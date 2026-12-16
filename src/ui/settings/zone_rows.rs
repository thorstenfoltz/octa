//! The two grid rows that say what becomes of a time zone a file cannot hold.
//!
//! In the library because Settings edits the standing answer with them and the
//! dialogs that write files on their own (batch convert, split, workbook,
//! password) edit their run's copy.

use eframe::egui;

use crate::data::zone_save::{ZoneOptions, ZoneSave};
use crate::i18n::t;
use crate::ui::control_row::control_text_edit;

/// Draw the rows into a two-column grid. `in_settings` offers **Ask every
/// time**; elsewhere an open question reads "please choose". `off` says why
/// the rows do not apply (the target keeps time zones).
pub fn zone_rows(
    ui: &mut egui::Ui,
    id: &str,
    zones: &mut ZoneOptions,
    in_settings: bool,
    off: Option<&str>,
) {
    let hint = t("settings_hint.time_zones");
    ui.add_enabled_ui(off.is_none(), |ui| {
        ui.label(t("settings.time_zones"))
            .on_hover_text(&hint)
            .on_disabled_hover_text(off.unwrap_or_default());
    });
    ui.add_enabled_ui(off.is_none(), |ui| {
        let shown = match zones.save {
            ZoneSave::Ask if !in_settings => "zonesave.choose",
            way => way.i18n_key(),
        };
        egui::ComboBox::from_id_salt(egui::Id::new(id))
            .selected_text(t(shown))
            .show_ui(ui, |ui| {
                let ask = in_settings.then_some(ZoneSave::Ask);
                for way in ask.into_iter().chain(ZoneSave::WAYS) {
                    ui.selectable_value(&mut zones.save, way, t(way.i18n_key()))
                        .on_hover_text(t(way.hint_key()));
                }
            })
            .response
            .on_hover_text(&hint)
            .on_disabled_hover_text(off.unwrap_or_default());
    });
    ui.end_row();

    let hint = t("settings_hint.time_zone_ending");
    // Asked each time, the ending still fills in the suggested name.
    let used = matches!(zones.save, ZoneSave::Ask | ZoneSave::Column);
    let why = match off {
        Some(why) => why.to_string(),
        None => t("zonesave.ending_off"),
    };
    ui.add_enabled_ui(off.is_none() && used, |ui| {
        ui.label(t("settings.time_zone_ending"))
            .on_hover_text(&hint)
            .on_disabled_hover_text(&why);
    });
    ui.add_enabled_ui(off.is_none() && used, |ui| {
        control_text_edit(
            ui,
            120.0,
            egui::TextEdit::singleline(&mut zones.column_ending),
        )
        .on_hover_text(&hint)
        .on_disabled_hover_text(&why);
    });
    ui.end_row();
}
