//! A ComboBox of character sets by name, shared by Save As and the write
//! options in Settings.

use crate::formats::charset::CHARSETS;

/// Pick a character set; `id` is a `CHARSETS` id, or a read file's encoding
/// name, which is shown as it is until another is picked.
pub fn charset_combo(ui: &mut egui::Ui, salt: &str, id: &mut &'static str) -> egui::Response {
    let name = CHARSETS
        .iter()
        .find(|c| c.id == *id)
        .map_or_else(|| id.to_string(), |c| crate::i18n::t(c.key));
    egui::ComboBox::from_id_salt(salt)
        .selected_text(name)
        .show_ui(ui, |ui| {
            for c in CHARSETS {
                ui.selectable_value(id, c.id, crate::i18n::t(c.key));
            }
        })
        .response
        .on_hover_text(crate::i18n::t("charset.pick_hint"))
}
