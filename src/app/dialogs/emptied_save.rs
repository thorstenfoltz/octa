//! The question a save asks before it leaves values empty that do not fit the
//! type of their column. Set up by `file_io::emptied_save`; never raised by
//! auto-save.

use eframe::egui;
use octa::i18n::t;
use octa::ui::control_row::control_row;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};
use octa::ui::status_bar::format_number;

use super::super::state::{EmptiedSavePrompt, OctaApp};

pub(crate) fn render_emptied_save_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(prompt) = &app.pending_emptied_save else {
        return;
    };
    if !app.tabs.iter().any(|t| t.id == prompt.tab) {
        app.answer_emptied_question(false);
        return;
    }
    let (mut save, mut cancel) = (false, false);
    let dialog_id = egui::Id::new("octa_emptied_save_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let center = center_on_first_show(ctx, egui::vec2(560.0, 320.0));
    let window = egui::Window::new("octa_emptied_save")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(560.0)
            .default_height(320.0)
            .min_width(360.0)
            .min_height(220.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "emptied_save_header",
            egui::RichText::new(t("emptied.title")),
            &mut size,
        ) {
            cancel = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("emptied_save_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                control_row(ui, |ui| {
                    save = ui
                        .button(t("dialog.partial_save_anyway"))
                        .on_hover_text(t("emptied.save_hint"))
                        .clicked();
                    cancel |= ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("zonesave.cancel_hint"))
                        .clicked();
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| question(ui, prompt));
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    let closing = save || cancel;
    ctx.data_mut(|d| d.insert_temp(size_key, if closing { DialogSize::Normal } else { size }));
    if closing {
        app.answer_emptied_question(save);
    }
}

fn question(ui: &mut egui::Ui, prompt: &EmptiedSavePrompt) {
    let file = prompt.path.file_name().unwrap_or_default();
    ui.label(egui::RichText::new(file.to_string_lossy()).strong());
    ui.label(egui::RichText::new(t("emptied.body")).color(ui.visuals().warn_fg_color));
    ui.label(t("emptied.keep").replace("{menu}", &t("retype.menu")));
    ui.add_space(8.0);
    egui::Grid::new("emptied_save_list")
        .striped(true)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for key in [
                "summary_stat.column_name",
                "summary_stat.type",
                "emptied.count",
                "emptied.first",
            ] {
                ui.strong(t(key));
            }
            ui.end_row();
            for lost in &prompt.lost {
                ui.label(&lost.column);
                ui.label(octa::data::type_label(&lost.data_type));
                ui.label(format_number(lost.count));
                ui.label(&lost.first);
                ui.end_row();
            }
        });
}

#[cfg(test)]
#[path = "emptied_save_tests.rs"]
mod tests;
