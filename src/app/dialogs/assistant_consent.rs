//! "Allow the Assistant to use this connection?": the window a chat turn
//! waits on before it uses a saved connection (`mcp/tools/consent.rs`).
//! Closing it or pressing Escape refuses, as Don't allow does.

use eframe::egui;
use egui::RichText;

use super::super::state::OctaApp;
use crate::mcp::tools::consent::ConsentAnswer;
use octa::i18n::t;
use octa::ui::settings::{
    ConsentKind, DialogSize, center_on_first_show, dialog_header, remember_dialog_rect,
    size_dialog_window,
};

pub(crate) fn render_assistant_consent(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(q) = app.chat.consent.pending() else {
        return;
    };
    let key = match q.target.kind {
        ConsentKind::Database => "consent.database",
        ConsentKind::Cloud => "consent.cloud",
        ConsentKind::Api => "consent.api",
    };
    let text = t(key)
        .replace("{name}", &q.target.name)
        .replace("{detail}", &q.target.detail);
    let mut answer = None;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = Some(ConsentAnswer::Refuse);
    }
    let dialog_id = egui::Id::new("octa_assistant_consent_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let mut chrome_close = false;

    let center = center_on_first_show(ctx, egui::vec2(480.0, 280.0));
    let window = egui::Window::new("octa_assistant_consent")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(480.0)
            .default_height(280.0)
            .min_width(320.0)
            .min_height(160.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "assistant_consent_header",
            RichText::new(t("consent.title")),
            &mut size,
        ) {
            chrome_close = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom("assistant_consent_buttons")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| {
                octa::ui::control_row::control_row(ui, |ui| {
                    if ui
                        .button(t("consent.allow"))
                        .on_hover_text(t("consent.allow_hint"))
                        .clicked()
                    {
                        answer = Some(ConsentAnswer::Allow);
                    }
                    if ui
                        .button(t("consent.refuse"))
                        .on_hover_text(t("consent.refuse_hint"))
                        .clicked()
                    {
                        answer = Some(ConsentAnswer::Refuse);
                    }
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(&text);
            if !q.tool.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(t("consent.asked_by").replace("{tool}", &q.tool)).weak());
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(ui.available_height())
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&q.arguments).monospace())
                                .selectable(true),
                        );
                    });
            }
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if chrome_close {
                DialogSize::Normal
            } else {
                size
            },
        )
    });
    if chrome_close {
        answer = Some(ConsentAnswer::Refuse);
    }
    if let Some(a) = answer {
        app.chat.consent.answer(a);
    }
}

#[cfg(test)]
#[path = "assistant_consent_tests.rs"]
mod tests;
