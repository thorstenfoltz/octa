//! The question a save into a workbook asks when the table changed shape
//! (rows deleted or inserted inside, columns added or removed) or the file
//! cannot take cells (protected, Strict, sheet gone): save as a new file,
//! replace the whole workbook with this table, or cancel. Set up by
//! `do_save_tab_inner`; never raised by auto-save.

use eframe::egui;

use super::super::state::OctaApp;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum WorkbookChoice {
    SaveAsNew,
    Replace,
    Cancel,
}

/// Act on the answer. The prompt is gone afterwards whatever was chosen.
pub(crate) fn resolve_workbook_prompt(app: &mut OctaApp, choice: WorkbookChoice) {
    let Some(prompt) = app.pending_workbook_prompt.take() else {
        return;
    };
    // The tab can have been closed or refreshed while the question was up.
    let Some(tab_idx) = app.tabs.iter().position(|t| t.id == prompt.tab) else {
        return;
    };
    match choice {
        WorkbookChoice::SaveAsNew => app.save_tab_as(tab_idx),
        WorkbookChoice::Replace if prompt.can_replace => app.replace_whole_workbook(tab_idx),
        WorkbookChoice::Replace | WorkbookChoice::Cancel => {}
    }
}

pub(crate) fn render_workbook_save_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(prompt) = app.pending_workbook_prompt.clone() else {
        return;
    };
    let Some(tab) = app.tabs.iter().find(|t| t.id == prompt.tab) else {
        app.pending_workbook_prompt = None;
        return;
    };
    let name = tab.title_display();
    let mut choice = None;
    let dialog_id = egui::Id::new("octa_workbook_save_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let mut chrome_close = false;
    let center = center_on_first_show(ctx, egui::vec2(520.0, 260.0));
    let window = egui::Window::new("octa_workbook_save")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(520.0)
            .default_height(260.0)
            .min_width(340.0)
            .min_height(170.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "workbook_save_header",
            egui::RichText::new(octa::i18n::t("wbsave.title")),
            &mut size,
        ) {
            chrome_close = true;
        }
        if minimized {
            return;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(&name).strong());
                    for reason in &prompt.reasons {
                        ui.label(format!("- {reason}"));
                    }
                    ui.add_space(6.0);
                    ui.label(octa::i18n::t("wbsave.body"));
                    ui.add_space(10.0);
                    octa::ui::control_row::control_row(ui, |ui| {
                        if ui
                            .button(octa::i18n::t("wbsave.save_as_new"))
                            .on_hover_text(octa::i18n::t("wbsave.save_as_new_hint"))
                            .clicked()
                        {
                            choice = Some(WorkbookChoice::SaveAsNew);
                        }
                        if ui
                            .add_enabled(
                                prompt.can_replace,
                                egui::Button::new(octa::i18n::t("wbsave.replace")),
                            )
                            .on_hover_text(octa::i18n::t("wbsave.replace_hint"))
                            .on_disabled_hover_text(octa::i18n::t("wbsave.replace_xlsm_why"))
                            .clicked()
                        {
                            choice = Some(WorkbookChoice::Replace);
                        }
                        if ui
                            .button(octa::i18n::t("common.cancel"))
                            .on_hover_text(octa::i18n::t("wbsave.cancel_hint"))
                            .clicked()
                        {
                            choice = Some(WorkbookChoice::Cancel);
                        }
                    });
                });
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
        choice = Some(WorkbookChoice::Cancel);
    }
    if let Some(choice) = choice {
        resolve_workbook_prompt(app, choice);
    }
}
