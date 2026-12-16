//! "Put real values back" dialog (Data menu): codes written by Pseudonymise
//! become the original values again, with the key file and its passphrase.
//! Opening the key ticks the columns that hold its codes.

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;
use egui::RichText;

use octa::data::transform::{
    PseudoKey, apply_pseudonyms, columns_holding_codes, read_pseudo_key, restore_pseudonyms,
};
use octa::i18n::t;
use octa::ui::control_row::{control_grid, control_row, control_text_edit};
use octa::ui::menu_entry::disabled_tip;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;
use super::pseudonymise::key_file_row;
use super::widgets::column_ticks;

/// Holds a passphrase and the key, so there is no `Debug`.
#[derive(Default)]
pub(crate) struct RestoreValuesState {
    pub(crate) key_path: Option<PathBuf>,
    pub(crate) passphrase: String,
    /// The key as read, `None` until it opened with this passphrase.
    pub(crate) key: Option<PseudoKey>,
    pub(crate) cols: Vec<usize>,
    pub(crate) error: Option<String>,
    size: DialogSize,
}

impl RestoreValuesState {
    /// Why the key cannot be opened yet.
    fn why_not_open(&self) -> Option<String> {
        if self.key_path.is_none() {
            return Some(t("pseudo.why_key_path"));
        }
        self.passphrase
            .is_empty()
            .then(|| t("passphrase.need_entry"))
    }

    /// Why nothing can be put back yet.
    pub(crate) fn why_not(&self) -> Option<String> {
        if self.key.is_none() {
            return Some(t("pseudo.why_open_key"));
        }
        self.cols.is_empty().then(|| t("bands.apply_why"))
    }
}

impl OctaApp {
    /// Data > Put real values back... and the shortcut.
    pub(crate) fn open_restore_values(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.table.col_count() == 0 || self.is_readonly() {
            return;
        }
        self.restore_values_dialog = Some(RestoreValuesState::default());
    }

    /// Read the key and tick the columns holding its codes.
    pub(crate) fn open_pseudo_key(&self, st: &mut RestoreValuesState) {
        let Some(path) = &st.key_path else { return };
        st.error = None;
        match read_pseudo_key(path, &st.passphrase) {
            Ok(key) => {
                st.cols = columns_holding_codes(&self.tabs[self.active_tab].table, &key);
                if st.cols.is_empty() {
                    st.error = Some(t("pseudo.no_codes"));
                }
                st.key = Some(key);
            }
            Err(e) => st.error = Some(format!("{e:#}")),
        }
    }

    /// Put the values back. `Ok` is the status line.
    pub(crate) fn run_restore_values(&mut self, st: &RestoreValuesState) -> Result<String, String> {
        if self.is_readonly() {
            return Err(t("transform.readonly"));
        }
        let Some(key) = st.key.as_ref().filter(|_| !st.cols.is_empty()) else {
            return Err(st.why_not().unwrap_or_default());
        };
        let tab = &mut self.tabs[self.active_tab];
        let back = restore_pseudonyms(&tab.table, &st.cols, key);
        let n = apply_pseudonyms(&mut tab.table, back.columns);
        tab.filter_dirty = true;
        tab.table_state.widths_initialized = false;
        let mut msg = t("pseudo.restored").replace("{n}", &n.to_string());
        if back.unknown > 0 {
            let unknown = t("pseudo.unknown").replace("{n}", &back.unknown.to_string());
            msg = format!("{msg} {unknown}");
        }
        if tab.source_has_more() {
            msg = format!("{msg} {}", t("cohort.loaded_note"));
        }
        Ok(msg)
    }
}

pub(crate) fn render_restore_values_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(mut st) = app.restore_values_dialog.take() else {
        return;
    };
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let col_names: Vec<String> = tab.table.columns.iter().map(|c| c.name.clone()).collect();
    st.cols.retain(|&c| c < col_names.len());
    let why_not = st.why_not();
    let why_not_open = st.why_not_open();

    let (mut close, mut apply, mut choose, mut open) = (false, false, false, false);
    let dialog_id = egui::Id::new("octa_restore_values_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or(st.size));
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(480.0, 400.0));
    let window = egui::Window::new("octa_restore_values")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(480.0)
            .default_height(400.0)
            .min_width(360.0)
            .default_pos(center)
    });
    let title = t("pseudo.restore_menu");
    let title = title.trim_end_matches("...");

    let inner = window.show(ctx, |ui| {
        if dialog_header(ui, "restore_values_header", RichText::new(title), &mut size) {
            close = true;
        }
        if minimized {
            return;
        }

        egui::Panel::bottom("restore_values_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                control_row(ui, |ui| {
                    let b = ui.add_enabled(why_not.is_none(), egui::Button::new(title));
                    apply = b.clicked();
                    let hint = t("pseudo.restore_apply_hint");
                    match &why_not {
                        None => b.on_hover_text(hint),
                        Some(w) => b.on_disabled_hover_text(disabled_tip(&hint, w)),
                    };
                    if ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("hashcols.cancel_hint"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(
                    RichText::new(t("pseudo.restore_intro"))
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                );
                ui.add_space(6.0);
                control_grid(ui, "restore_values_grid", |ui| {
                    choose = key_file_row(ui, st.key_path.as_deref());

                    ui.label(t("password_save.passphrase"))
                        .on_hover_text(t("password_save.passphrase_hint"));
                    control_row(ui, |ui| {
                        let field = control_text_edit(
                            ui,
                            200.0,
                            egui::TextEdit::singleline(&mut st.passphrase).password(true),
                        )
                        .on_hover_text(t("password_save.passphrase_hint"));
                        if field.changed() {
                            st.key = None;
                        }
                        let enter = field.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && why_not_open.is_none();
                        let b = ui.add_enabled(
                            why_not_open.is_none(),
                            egui::Button::new(t("pseudo.open_key")),
                        );
                        open = b.clicked() || enter;
                        match &why_not_open {
                            None => b.on_hover_text(t("pseudo.restore_intro")),
                            Some(w) => b.on_disabled_hover_text(disabled_tip(
                                &t("pseudo.restore_intro"),
                                w,
                            )),
                        };
                    });
                    ui.end_row();
                });
                if let Some(key) = &st.key {
                    ui.label(t("pseudo.key_opened").replace("{n}", &key.pairs.len().to_string()));
                    ui.add_space(6.0);
                    column_ticks(
                        ui,
                        "restore_values_cols",
                        &mut st.cols,
                        &col_names,
                        &t("pseudo.restore_apply_hint"),
                    );
                }
                if let Some(e) = &st.error {
                    octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, e);
                }
            });
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;
    ctx.data_mut(|d| d.insert_temp(size_key, size));

    if choose
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("ZIP", &["zip"])
            .pick_file()
    {
        st.key = None;
        st.error = None;
        if let Some(p) = app.remembered_passphrase(&path) {
            st.passphrase = p;
            open = true;
        }
        st.key_path = Some(path);
    }
    if open {
        app.open_pseudo_key(&mut st);
    }
    if apply {
        match app.run_restore_values(&st) {
            Ok(msg) => {
                app.status_message = Some((msg, Instant::now()));
                return;
            }
            Err(e) => st.error = Some(e),
        }
    }
    if !close {
        app.restore_values_dialog = Some(st);
    }
}
