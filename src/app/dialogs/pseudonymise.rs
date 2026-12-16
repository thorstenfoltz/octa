//! "Pseudonymise" dialog (Data menu): the values of the ticked columns become
//! codes such as `TDZAFJ-04817`, and the key that turns them back is saved as
//! a password-protected zip. The work is `octa::data::transform::pseudonymise`;
//! `restore_values.rs` is the way back. The key file is written before the
//! table is touched, so there are never codes without a key.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui::RichText;

use octa::data::transform::{PSEUDO_DEFAULT_PREFIX, code_columns};
use octa::i18n::t;
use octa::ui::control_row::{control_grid, control_row, control_text_edit};
use octa::ui::menu_entry::disabled_tip;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;
use super::widgets::column_ticks;

/// Holds a passphrase, so there is no `Debug`.
#[derive(Default)]
pub(crate) struct PseudonymiseState {
    pub(crate) cols: Vec<usize>,
    /// Empty means [`PSEUDO_DEFAULT_PREFIX`].
    pub(crate) prefix: String,
    /// Add to a key that exists instead of writing a new one.
    pub(crate) extend: bool,
    pub(crate) key_path: Option<PathBuf>,
    pub(crate) passphrase: String,
    pub(crate) repeat: String,
    pub(crate) remember: bool,
    pub(crate) error: Option<String>,
    size: DialogSize,
}

impl PseudonymiseState {
    /// Why the form cannot run yet.
    pub(crate) fn why_not(&self) -> Option<String> {
        if self.cols.is_empty() {
            return Some(t("bands.apply_why"));
        }
        let Some(path) = &self.key_path else {
            return Some(t("pseudo.why_key_path"));
        };
        // Writing a new key over an old one would strand everything the old
        // one coded, so it is refused whatever the file picker was told.
        if !self.extend && path.exists() {
            return Some(t("pseudo.why_key_exists"));
        }
        if self.passphrase.is_empty() {
            return Some(t("passphrase.need_entry"));
        }
        (!self.extend && self.passphrase != self.repeat)
            .then(|| t("password_save.save_disabled_hint"))
    }
}

/// `people.csv` -> `people-key.csv.zip`; a tab without a file gives `octa-key.csv.zip`.
pub(crate) fn default_key_name(source: Option<&str>) -> String {
    let stem = source
        .and_then(|s| Path::new(s).file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "octa".into());
    format!("{stem}-key.csv.zip")
}

/// The picked name, always ending in `.zip`.
fn as_zip(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        path
    } else {
        octa::formats::encrypt::zip_path_for(&path)
    }
}

/// One row: the chosen key file and the button that picks it.
pub(crate) fn key_file_row(ui: &mut egui::Ui, path: Option<&Path>) -> bool {
    ui.label(t("pseudo.key_file"))
        .on_hover_text(t("pseudo.key_file_hint"));
    let clicked = control_row(ui, |ui| {
        let clicked = ui
            .button(t("pseudo.choose"))
            .on_hover_text(t("pseudo.key_file_hint"))
            .clicked();
        match path {
            Some(p) => {
                let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
                ui.label(name).on_hover_text(p.display().to_string());
            }
            None => {
                ui.weak(t("pseudo.no_file"));
            }
        }
        clicked
    });
    ui.end_row();
    clicked
}

impl OctaApp {
    /// Data > Pseudonymise... and the shortcut. Starts on the selected column.
    pub(crate) fn open_pseudonymise(&mut self) {
        let col = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.table_state.selected_cell)
            .map(|(_, c)| c);
        self.open_pseudonymise_on(col.into_iter().collect());
    }

    /// [`Self::open_pseudonymise`] with `cols` ticked (Detect PII).
    pub(crate) fn open_pseudonymise_on(&mut self, cols: Vec<usize>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.table.col_count() == 0 || self.is_readonly() {
            return;
        }
        self.pseudonymise_dialog = Some(PseudonymiseState {
            cols,
            ..PseudonymiseState::default()
        });
    }

    /// Write the key, then the codes. `Ok` is the status line.
    pub(crate) fn run_pseudonymise(&mut self, st: &PseudonymiseState) -> Result<String, String> {
        if self.is_readonly() {
            return Err(t("transform.readonly"));
        }
        if let Some(why) = st.why_not() {
            return Err(why);
        }
        let path = st
            .key_path
            .as_deref()
            .ok_or_else(|| t("pseudo.why_key_path"))?;
        let prefix = match st.prefix.trim() {
            "" => PSEUDO_DEFAULT_PREFIX,
            p => p,
        };
        let tab = &mut self.tabs[self.active_tab];
        let coded = code_columns(
            &mut tab.table,
            &st.cols,
            prefix,
            path,
            &st.passphrase,
            st.extend,
        )
        .map_err(|e| format!("{e:#}"))?;
        // With a key to extend, everything may hold its code already.
        if coded.cells == 0 && !st.extend {
            return Err(t("pseudo.nothing"));
        }
        tab.filter_dirty = true;
        tab.table_state.widths_initialized = false;
        let mut msg = t("pseudo.done")
            .replace("{n}", &coded.cells.to_string())
            .replace("{path}", &path.display().to_string());
        if st.extend && coded.new_codes > 0 {
            let added = t("pseudo.added").replace("{n}", &coded.new_codes.to_string());
            msg = format!("{msg} {added}");
        }
        if tab.source_has_more() {
            msg = format!("{msg} {}", t("cohort.loaded_note"));
        }
        Ok(msg)
    }
}

pub(crate) fn render_pseudonymise_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(mut st) = app.pseudonymise_dialog.take() else {
        return;
    };
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let col_names: Vec<String> = tab.table.columns.iter().map(|c| c.name.clone()).collect();
    let default_name = default_key_name(tab.table.source_path.as_deref());
    st.cols.retain(|&c| c < col_names.len());
    let why_not = st.why_not();

    let (mut close, mut apply, mut choose) = (false, false, false);
    let dialog_id = egui::Id::new("octa_pseudonymise_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or(st.size));
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(520.0, 520.0));
    let window = egui::Window::new("octa_pseudonymise")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(520.0)
            .default_height(520.0)
            .min_width(380.0)
            .default_pos(center)
    });
    let title = t("pseudo.menu");
    let title = title.trim_end_matches("...");

    let inner = window.show(ctx, |ui| {
        if dialog_header(ui, "pseudonymise_header", RichText::new(title), &mut size) {
            close = true;
        }
        if minimized {
            return;
        }

        egui::Panel::bottom("pseudonymise_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                control_row(ui, |ui| {
                    let b = ui.add_enabled(why_not.is_none(), egui::Button::new(title));
                    apply = b.clicked();
                    match &why_not {
                        None => b.on_hover_text(t("pseudo.apply_hint")),
                        Some(w) => {
                            b.on_disabled_hover_text(disabled_tip(&t("pseudo.apply_hint"), w))
                        }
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
                    RichText::new(t("pseudo.intro"))
                        .size(11.0)
                        .color(ui.visuals().weak_text_color()),
                );
                ui.add_space(6.0);
                column_ticks(
                    ui,
                    "pseudonymise_cols",
                    &mut st.cols,
                    &col_names,
                    &t("pseudo.columns_hint"),
                );
                ui.add_space(6.0);
                if ui
                    .checkbox(&mut st.extend, t("pseudo.extend"))
                    .on_hover_text(t("pseudo.extend_hint"))
                    .changed()
                {
                    // The two modes ask for different files.
                    st.key_path = None;
                    st.error = None;
                }
                ui.add_space(4.0);
                control_grid(ui, "pseudonymise_grid", |ui| {
                    choose = key_file_row(ui, st.key_path.as_deref());

                    ui.label(t("password_save.passphrase"))
                        .on_hover_text(t("password_save.passphrase_hint"));
                    control_text_edit(
                        ui,
                        240.0,
                        egui::TextEdit::singleline(&mut st.passphrase).password(true),
                    )
                    .on_hover_text(t("password_save.passphrase_hint"));
                    ui.end_row();

                    if !st.extend {
                        ui.label(t("password_save.repeat"))
                            .on_hover_text(t("password_save.repeat_hint"));
                        control_text_edit(
                            ui,
                            240.0,
                            egui::TextEdit::singleline(&mut st.repeat).password(true),
                        )
                        .on_hover_text(t("password_save.repeat_hint"));
                        ui.end_row();
                    }

                    ui.label(t("pseudo.prefix"))
                        .on_hover_text(t("pseudo.prefix_hint"));
                    ui.add_enabled_ui(!st.extend, |ui| {
                        control_text_edit(
                            ui,
                            120.0,
                            egui::TextEdit::singleline(&mut st.prefix)
                                .hint_text(PSEUDO_DEFAULT_PREFIX),
                        )
                        .on_hover_text(t("pseudo.prefix_hint"))
                        .on_disabled_hover_text(disabled_tip(
                            &t("pseudo.prefix_hint"),
                            &t("pseudo.why_prefix_fixed"),
                        ));
                    });
                    ui.end_row();
                });
                ui.checkbox(&mut st.remember, t("password_save.remember"))
                    .on_hover_text(t("password_save.remember_hint"));
                // The two reasons a filled-in form can still be refused for.
                if let Some(why) = &why_not
                    && st.key_path.is_some()
                    && !st.cols.is_empty()
                    && (!st.passphrase.is_empty() || *why == t("pseudo.why_key_exists"))
                {
                    octa::ui::message::selectable_message(ui, ui.visuals().warn_fg_color, why);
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

    if choose {
        // The picker blocks, so it runs after the frame is laid out.
        let dialog = rfd::FileDialog::new().add_filter("ZIP", &["zip"]);
        let picked = if st.extend {
            dialog.pick_file()
        } else {
            dialog.set_file_name(default_name).save_file().map(as_zip)
        };
        if let Some(path) = picked {
            if st.extend
                && st.passphrase.is_empty()
                && let Some(p) = app.remembered_passphrase(&path)
            {
                st.passphrase = p;
            }
            st.key_path = Some(path);
            st.error = None;
        }
    }
    if apply {
        match app.run_pseudonymise(&st) {
            Ok(msg) => {
                app.status_message = Some((msg, Instant::now()));
                // After the status line, so a keyring failure is what shows.
                if st.remember
                    && let Some(path) = &st.key_path
                {
                    app.remember_passphrase(path, &st.passphrase);
                }
                return;
            }
            Err(e) => st.error = Some(e),
        }
    }
    if !close {
        app.pseudonymise_dialog = Some(st);
    }
}

#[cfg(test)]
#[path = "pseudonymise_tests.rs"]
mod tests;
