//! The dimmed "view" after a view's name, in the database tree and the table
//! picker. Only views are marked: most entries are tables, and a word after
//! each would be noise.

use eframe::egui;

use crate::i18n::t;

/// What `add` draws, a view's with the mark after it. The mark gets its room
/// first and the name is cut to what is left, or a long name leaves none.
pub fn marked(
    ui: &mut egui::Ui,
    is_view: bool,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    if !is_view {
        return add(ui);
    }
    let mark = egui::WidgetText::from(t("db.view_mark"))
        .weak()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        );
    let room = mark.size().x + ui.spacing().item_spacing.x;
    let name = ui
        .scope(|ui| {
            ui.set_max_width((ui.available_width() - room).max(0.0));
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            add(ui)
        })
        .inner;
    ui.label(mark).on_hover_text(t("db.view_mark_hint"));
    name
}
