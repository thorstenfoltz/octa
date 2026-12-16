//! The window a refused save raises: what did not fit, Cancel, or save again
//! with the fix. A standard dialog (`dialog_header`), lines selectable and
//! copyable, because people paste them into a message.

use eframe::egui;
use egui::RichText;

use super::super::state::OctaApp;
use octa::formats::charset::{Refusal, Unstorable};
use octa::i18n::t;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};
use octa::ui::status_bar::format_number;

/// One line per listed character, in the UI language.
pub(crate) fn unstorable_lines(u: &Unstorable) -> Vec<String> {
    u.shown
        .iter()
        .map(|m| {
            let ch = m.ch.to_string();
            match (&m.row, &m.column) {
                (Some(r), Some(c)) => t("refusal.char_in_cell")
                    .replace("{char}", &ch)
                    .replace("{row}", &r.to_string())
                    .replace("{column}", c),
                (None, Some(c)) => t("refusal.char_in_header")
                    .replace("{char}", &ch)
                    .replace("{column}", c),
                (Some(r), None) => t("refusal.char_on_line")
                    .replace("{char}", &ch)
                    .replace("{row}", &r.to_string()),
                (None, None) => ch,
            }
        })
        .collect()
}

/// One line per listed value too long for its fixed-width column.
pub(crate) fn too_long_lines(tl: &octa::formats::fwf_writer::TooLong) -> Vec<String> {
    tl.shown
        .iter()
        .map(|v| {
            let key = match v.row {
                Some(_) => "refusal.long_value",
                None => "refusal.long_name",
            };
            t(key)
                .replace("{row}", &v.row.unwrap_or(0).to_string())
                .replace("{column}", &v.column)
                .replace("{value}", &v.value)
                .replace("{len}", &v.value.chars().count().to_string())
                .replace("{width}", &v.width.to_string())
        })
        .collect()
}

pub(crate) fn render_write_refusal(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(r) = app.write_refusal.as_ref() else {
        return;
    };
    let (title, lines, more, fix_label, fix_hint) = match &r.refusal {
        Refusal::Unstorable(u) => (
            t("refusal.unstorable_title").replace("{charset}", &u.charset),
            unstorable_lines(u),
            u.total.saturating_sub(u.shown.len()),
            t("refusal.replace"),
            t("refusal.replace_hint"),
        ),
        Refusal::TooLong(tl) => (
            t("refusal.long_title"),
            too_long_lines(tl),
            tl.total.saturating_sub(tl.shown.len()),
            t("refusal.cut"),
            t("refusal.cut_hint"),
        ),
    };
    // Some(true) = save with the fix, Some(false) = cancel.
    let mut answer: Option<bool> = None;
    let dialog_id = egui::Id::new("octa_write_refusal");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(480.0, 320.0));
    let window = egui::Window::new("octa_write_refusal")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(480.0)
            .default_height(320.0)
            .min_width(340.0)
            .min_height(180.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(ui, "write_refusal_header", RichText::new(&title), &mut size) {
            answer = Some(false);
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("write_refusal_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                octa::ui::control_row::control_line(ui, |ui| {
                    if ui
                        .button(t("refusal.copy"))
                        .on_hover_text(t("refusal.copy_hint"))
                        .clicked()
                    {
                        ui.ctx().copy_text(lines.join("\n"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t("common.cancel")).clicked() {
                            answer = Some(false);
                        }
                        if ui.button(&fix_label).on_hover_text(&fix_hint).clicked() {
                            answer = Some(true);
                        }
                    });
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(t("refusal.nothing_written"));
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in &lines {
                        ui.add(egui::Label::new(line).selectable(true));
                    }
                    if more > 0 {
                        ui.label(t("refusal.and_more").replace("{count}", &format_number(more)));
                    }
                });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if answer.is_some() {
                DialogSize::Normal
            } else {
                size
            },
        )
    });
    match answer {
        Some(true) => {
            if let Some(r) = app.write_refusal.take() {
                app.retry_refused_save(r);
            }
        }
        Some(false) => {
            if let Some(r) = app.write_refusal.take() {
                app.forget_upload(&r.path);
            }
        }
        None => {}
    }
}

#[cfg(test)]
#[path = "write_refusal_tests.rs"]
mod tests;
