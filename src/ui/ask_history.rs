//! The Questions menu of the two Ask boxes.

use egui::ScrollArea;

use crate::i18n::t;

/// The earlier questions as a menu button. `Some(question)` when one was
/// picked; `clear` is set by **Clear questions**.
pub fn history_menu(ui: &mut egui::Ui, questions: &[String], clear: &mut bool) -> Option<String> {
    let mut picked = None;
    ui.menu_button(t("sql.ask_history"), |ui| {
        ui.set_min_width(260.0);
        if questions.is_empty() {
            ui.add_enabled(false, egui::Button::new(t("greyed.none")));
        }
        ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for question in questions {
                let flat = question.split_whitespace().collect::<Vec<_>>().join(" ");
                let short: String = flat.chars().take(70).collect();
                let label = if short.len() < flat.len() {
                    format!("{short}...")
                } else {
                    short
                };
                if ui.button(label).on_hover_text(question).clicked() {
                    picked = Some(question.clone());
                    ui.close();
                }
            }
        });
        ui.separator();
        if ui
            .add_enabled(
                !questions.is_empty(),
                egui::Button::new(t("sql.ask_history_clear")),
            )
            .on_hover_text(t("sql.ask_history_clear_hint"))
            .on_disabled_hover_text(t("greyed.none"))
            .clicked()
        {
            *clear = true;
            ui.close();
        }
    })
    .response
    .on_hover_text(t("sql.ask_history_hint"));
    picked
}
