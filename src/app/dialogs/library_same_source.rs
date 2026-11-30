//! "Libraries read from one source" (user, 2026-11-27): a query that joins
//! two libraries of one database, cloud connection or folder copies each
//! table into DuckDB, where running it on that source would be faster. Run
//! asks first; Settings > SQL > Libraries turns the question off.

use eframe::egui;
use egui::RichText;

use super::super::state::OctaApp;
use octa::sql::library::same_source::SameSource;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

/// A Run or Explain held back by the question.
pub(crate) struct PendingSameSource {
    pub(crate) tab_idx: usize,
    /// The editor that asked; the answer runs only while it is still active.
    pub(crate) pane_id: u64,
    pub(crate) query: Option<String>,
    pub(crate) explain: Option<String>,
    pub(crate) groups: Vec<SameSource>,
}

impl OctaApp {
    /// Run anyway: start what was held back, in the editor that asked.
    fn run_same_source_anyway(&mut self, p: PendingSameSource) {
        let still_there = self.active_tab == p.tab_idx
            && self.tabs.get(p.tab_idx).map(|t| t.sql.id) == Some(p.pane_id);
        if !still_there {
            return;
        }
        self.tabs[p.tab_idx].sql.start_run();
        self.start_sql_job_asked(p.tab_idx, p.query, p.explain, true);
    }
}

pub(crate) fn render_same_source_confirm(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(text) = app.pending_same_source.as_ref().map(|p| {
        p.groups
            .iter()
            .map(|g| {
                octa::i18n::t("library.same_text")
                    .replace("{libraries}", &g.libraries.join(", "))
                    .replace("{source}", &g.source)
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }) else {
        return;
    };
    let mut run = false;
    let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let tick_id = egui::Id::new("octa_same_source_dont_ask");
    let mut dont_ask = ctx.data(|d| d.get_temp::<bool>(tick_id).unwrap_or(false));
    let dialog_id = egui::Id::new("octa_same_source_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let mut chrome_close = false;

    let center = center_on_first_show(ctx, egui::vec2(460.0, 200.0));
    let window = egui::Window::new("octa_same_source")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(460.0)
            .default_height(200.0)
            .min_width(320.0)
            .min_height(140.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "same_source_header",
            RichText::new(octa::i18n::t("library.same_title")),
            &mut size,
        ) {
            chrome_close = true;
        }
        if minimized {
            return;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(&text);
            ui.add_space(8.0);
            octa::ui::control_row::control_row(ui, |ui| {
                if ui
                    .button(octa::i18n::t("library.same_run"))
                    .on_hover_text(octa::i18n::t("library.same_run_hint"))
                    .clicked()
                {
                    run = true;
                }
                if ui
                    .button(octa::i18n::t("common.cancel"))
                    .on_hover_text(octa::i18n::t("library.same_cancel_hint"))
                    .clicked()
                {
                    cancel = true;
                }
                ui.checkbox(&mut dont_ask, octa::i18n::t("library.same_dont_ask"))
                    .on_hover_text(octa::i18n::t("library.same_dont_ask_hint"));
            });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    let done = chrome_close || cancel || run;
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if chrome_close {
                DialogSize::Normal
            } else {
                size
            },
        );
        d.insert_temp(tick_id, dont_ask && !done);
    });
    if !done {
        return;
    }
    let pending = app.pending_same_source.take();
    if run {
        if dont_ask {
            app.settings.confirm_same_source_libraries = false;
            app.settings.save();
        }
        if let Some(p) = pending {
            app.run_same_source_anyway(p);
        }
    }
}

#[cfg(test)]
#[path = "library_same_source_tests.rs"]
mod tests;
