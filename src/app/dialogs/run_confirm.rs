//! "Before running": what a run will touch and what it may cost, with Start.
//! Every run passes through it, every time; there is no "don't ask again".
//! Also the progress window with Stop, and the same question when the
//! Assistant asks to run.

use eframe::egui;
use egui::RichText;

use octa::i18n::t;
use octa::ui::control_row::control_line;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Start,
    Back,
    Cancel,
}

/// A standard dialog around `body`, whose footer `buttons` draws; the size
/// and place are remembered under `id`. The footer's answer, or Cancel when
/// the close button was pressed.
fn dialog(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    buttons: impl FnOnce(&mut egui::Ui) -> Option<Answer>,
    body: impl FnOnce(&mut egui::Ui),
) -> Option<Answer> {
    let dialog_id = egui::Id::new(id);
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let mut chrome_close = false;
    let mut answer = None;
    let center = center_on_first_show(ctx, egui::vec2(520.0, 360.0));
    let window = egui::Window::new(id)
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(520.0)
            .default_height(360.0)
            .min_width(340.0)
            .min_height(180.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            dialog_id.with("header"),
            RichText::new(title),
            &mut size,
        ) {
            chrome_close = true;
        }
        if minimized {
            return;
        }
        egui::Panel::bottom(dialog_id.with("buttons"))
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| answer = control_line(ui, buttons).inner);
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, body);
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
        return Some(Answer::Cancel);
    }
    answer
}

/// The summary `lines`, Start, Back (when `back`) and Cancel. Escape and
/// the close button cancel.
pub(crate) fn confirm_window(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    intro: Option<&str>,
    lines: &[String],
    back: bool,
) -> Option<Answer> {
    let answer = dialog(
        ctx,
        id,
        title,
        |ui| {
            let mut answer = None;
            if ui
                .button(t("live.start"))
                .on_hover_text(t("run.start_hint"))
                .clicked()
            {
                answer = Some(Answer::Start);
            }
            if back
                && ui
                    .button(t("mergev.back"))
                    .on_hover_text(t("run.back_hint"))
                    .clicked()
            {
                answer = Some(Answer::Back);
            }
            if ui
                .button(t("common.cancel"))
                .on_hover_text(t("run.cancel_hint"))
                .clicked()
            {
                answer = Some(Answer::Cancel);
            }
            answer
        },
        |ui| {
            if let Some(intro) = intro {
                ui.label(intro);
                ui.add_space(6.0);
            }
            for line in lines {
                ui.add(egui::Label::new(line.as_str()).selectable(true).wrap());
            }
        },
    );
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return Some(Answer::Cancel);
    }
    answer
}

/// The run's progress and Stop, greyed once pressed (`stopping`): the
/// statement in flight still has to end. True when Stop or the close button
/// was pressed.
pub(crate) fn running_window(
    ctx: &egui::Context,
    (done, total, at): &(usize, usize, String),
    stopping: bool,
) -> bool {
    dialog(
        ctx,
        "octa_run_running",
        &t("run.title"),
        |ui| {
            ui.add_enabled(!stopping, egui::Button::new(t("live.stop")))
                .on_hover_text(t("run.stop_hint"))
                .on_disabled_hover_text(t("run.stop_hint"))
                .clicked()
                .then_some(Answer::Cancel)
        },
        |ui| {
            ui.label(
                t("run.running")
                    .replace("{done}", &done.to_string())
                    .replace("{total}", &total.to_string()),
            );
            ui.add(egui::ProgressBar::new(
                *done as f32 / (*total).max(1) as f32,
            ));
            if !at.is_empty() {
                ui.label(RichText::new(at).weak());
            }
        },
    )
    .is_some()
}

/// The Assistant asks to start a run: its summary, Start and Cancel.
pub(crate) fn render_assistant_run_question(
    app: &mut crate::app::state::OctaApp,
    ctx: &egui::Context,
) {
    let Some(q) = app.chat.run_book.pending() else {
        return;
    };
    if let Some(a) = confirm_window(
        ctx,
        "octa_assistant_run",
        &t("run.assistant_title"),
        Some(&t("run.assistant_body")),
        &q.lines,
        false,
    ) {
        app.chat.run_book.answer(a == Answer::Start);
    }
}
