//! Jev section: who answers Classify with Jev (TypeSafe AI, or the user's own
//! server), the switch, key, model and parallelism (`crate::api::jev`).
//!
//! The warning is not decoration: switching this on is the user agreeing that
//! cell data goes to servers in the United States. It is drawn above the
//! switch, always, and everything below the switch stays greyed until it is on.
//!
//! An own server needs no switch, since typing its address is the decision. The
//! key and model rows then belong to that server, each with its own setting, so
//! taking the address out brings back what was set for TypeSafe.

use std::sync::{Arc, Mutex};

use egui;

use super::super::*;
use crate::api::jev::{
    self, Destination, JevConfig, KEY_ENV, KEY_ID, MAX_PARALLEL, SERVER_KEY_ENV, SERVER_KEY_ID,
};
use crate::i18n::t;
use crate::ui::control_row::{control_grid, control_line, control_text_edit};
use crate::ui::menu_entry::disabled_tip;

type ModelSlot = Arc<Mutex<Option<Result<Vec<String>, String>>>>;

/// The section's own form state; reset whenever Settings opens.
#[derive(Default)]
pub(super) struct JevForm {
    key_buf: String,
    /// "Parallel requests" as typed; parsed as you type.
    pub(super) parallel_buf: String,
    /// A single click on Clear arms this; the second one deletes the key.
    clear_confirm: bool,
    /// Outcome of the last key or model action: text, and whether it is bad news.
    status: Option<(String, bool)>,
    /// Models the last Refresh returned.
    models: Vec<String>,
    /// A Refresh under way, filled by its worker.
    fetching: Option<ModelSlot>,
}

const OK_GREEN: egui::Color32 = egui::Color32::from_rgb(0x30, 0x80, 0x30);
const WARN_RED: egui::Color32 = egui::Color32::from_rgb(0xd9, 0x53, 0x4f);

impl SettingsDialog {
    pub(super) fn jev_section_body(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(t("jev.intro")).weak().size(11.0));
        ui.add_space(6.0);

        let was_own = self.jev_own_server();
        control_grid(ui, "settings_jev_server", |ui| {
            ui.label(t("jev.server"))
                .on_hover_text(t("jev.server_hint"));
            let edit = egui::TextEdit::singleline(&mut self.draft.jev.server)
                .hint_text("http://localhost:8000");
            let changed = control_text_edit(ui, 260.0, edit)
                .on_hover_text(t("jev.server_hint"))
                .changed();
            ui.end_row();
            if changed {
                // What was asked of the old address says nothing about the new.
                self.jev.fetching = None;
                self.jev.models.clear();
                self.jev.status = None;
            }
        });
        let own = self.jev_own_server();
        if own != was_own {
            // A half-typed key and an armed Clear were meant for the other one.
            self.jev.key_buf.clear();
            self.jev.clear_confirm = false;
        }
        ui.add_space(6.0);

        let (warning, warns) = jev::warning(&self.draft);
        let mut warning = egui::RichText::new(warning);
        if warns {
            warning = warning.color(ui.visuals().warn_fg_color);
        }
        ui.label(warning);
        ui.add_space(6.0);
        ui.add_enabled(
            !own,
            egui::Checkbox::new(&mut self.draft.jev.enabled, t("jev.enable")),
        )
        .on_hover_text(t("jev.enable_hint"))
        .on_disabled_hover_text(disabled_tip(
            &t("jev.enable_hint"),
            &t("greyed.jev_own_server"),
        ));
        ui.add_space(6.0);

        let (on, off_why) = match jev::destination(&self.draft) {
            Destination::TypeSafe => (self.draft.jev.enabled, t("greyed.jev_off")),
            Destination::Own(_) => (true, String::new()),
            Destination::Unusable => (false, t("greyed.jev_address")),
        };
        let (key_id, key_env, key_hint) = if own {
            (SERVER_KEY_ID, SERVER_KEY_ENV, t("jev.server_key_hint"))
        } else {
            (KEY_ID, KEY_ENV, t("jev.key_hint"))
        };
        self.poll_jev_models(ui.ctx());

        control_grid(ui, "settings_jev", |ui| {
            // --- API key ---
            ui.label(t("chat.api_key")).on_hover_text(&key_hint);
            control_line(ui, |ui| {
                let edit = egui::TextEdit::singleline(&mut self.jev.key_buf)
                    .password(true)
                    .hint_text(t("chat.api_key_hint"));
                ui.add_enabled_ui(on, |ui| control_text_edit(ui, 220.0, edit))
                    .inner
                    .on_hover_text(&key_hint)
                    .on_disabled_hover_text(disabled_tip(&key_hint, &off_why));
                if ui
                    .add_enabled(on, egui::Button::new(t("chat.save_key")))
                    .on_hover_text(t("jev.save_key_hint"))
                    .on_disabled_hover_text(disabled_tip(&t("jev.save_key_hint"), &off_why))
                    .clicked()
                    && !self.jev.key_buf.trim().is_empty()
                {
                    let key = self.jev.key_buf.trim().to_string();
                    self.jev.status =
                        Some(match secrets::set_key_for(key_id, &key, &mut self.draft) {
                            Ok(true) => (t("chat.key_stored_keyring"), false),
                            Ok(false) => (
                                format!(
                                    "{} {}",
                                    t("chat.key_stored_plaintext"),
                                    secrets::plaintext_path().display()
                                ),
                                true,
                            ),
                            Err(e) => (e, true),
                        });
                    self.jev.key_buf.clear();
                }
                // Removing a key is never greyed: switching the feature off
                // must not strand a stored secret.
                if ui
                    .button(t("chat.clear_key"))
                    .on_hover_text(t("jev.clear_key_hint"))
                    .clicked()
                {
                    self.jev.clear_confirm = true;
                }
            });
            ui.end_row();

            // --- Model ---
            let model_hint = if own {
                t("jev.server_model_hint")
            } else {
                t("jev.model_hint")
            };
            ui.label(t("jev.model")).on_hover_text(&model_hint);
            control_line(ui, |ui| {
                if own {
                    let edit = egui::TextEdit::singleline(&mut self.draft.jev.server_model);
                    ui.add_enabled_ui(on, |ui| control_text_edit(ui, 180.0, edit))
                        .inner
                        .on_hover_text(&model_hint)
                        .on_disabled_hover_text(disabled_tip(&model_hint, &off_why));
                }
                let mut names = self.jev.models.clone();
                let (model, list_hint) = if own {
                    (
                        &mut self.draft.jev.server_model,
                        t("jev.server_models_hint"),
                    )
                } else {
                    for known in [jev::DEFAULT_MODEL, self.draft.jev.model.as_str()] {
                        if !known.is_empty() && !names.iter().any(|n| n == known) {
                            names.insert(0, known.to_string());
                        }
                    }
                    (&mut self.draft.jev.model, model_hint)
                };
                ui.add_enabled_ui(on && !names.is_empty(), |ui| {
                    egui::ComboBox::from_id_salt("settings_jev_model")
                        .selected_text(model.as_str())
                        .show_ui(ui, |ui| {
                            for name in &names {
                                ui.selectable_value(model, name.clone(), name.as_str());
                            }
                        })
                        .response
                })
                .inner
                .on_hover_text(&list_hint)
                .on_disabled_hover_text(disabled_tip(&list_hint, &off_why));

                let (refresh_hint, refreshing) = if own {
                    (t("jev.server_refresh_hint"), t("jev.server_refreshing"))
                } else {
                    (t("jev.refresh_models_hint"), t("jev.refreshing"))
                };
                let busy = self.jev.fetching.is_some();
                let why = if !on {
                    Some(off_why.clone())
                } else if busy {
                    Some(refreshing)
                } else {
                    None
                };
                if crate::ui::menu_entry::menu_entry(
                    ui,
                    &t("jev.refresh_models"),
                    &refresh_hint,
                    why.as_deref(),
                ) {
                    self.start_jev_model_fetch();
                }
                if busy {
                    ui.spinner();
                }
            });
            ui.end_row();

            // --- Parallel requests ---
            ui.label(t("jev.parallel"))
                .on_hover_text(t("jev.parallel_hint"));
            let edit = egui::TextEdit::singleline(&mut self.jev.parallel_buf)
                .hint_text(jev::DEFAULT_PARALLEL.to_string());
            let resp = ui
                .add_enabled_ui(on, |ui| control_text_edit(ui, 60.0, edit))
                .inner
                .on_hover_text(t("jev.parallel_hint"))
                .on_disabled_hover_text(disabled_tip(&t("jev.parallel_hint"), &off_why));
            if resp.changed()
                && let Ok(n) = self.jev.parallel_buf.trim().parse::<usize>()
            {
                self.draft.jev.parallel = n.clamp(1, MAX_PARALLEL);
            }
            ui.end_row();
        });

        if self.jev.clear_confirm {
            control_line(ui, |ui| {
                ui.label(egui::RichText::new(t("chat.clear_key_confirm")).color(WARN_RED));
                if ui.button(t("chat.clear_key_yes")).clicked() {
                    secrets::delete_key_for(key_id, &mut self.draft);
                    self.purge_secret(SecretPurge::Chat(key_id.to_string()));
                    self.jev.status = Some((t("chat.key_cleared"), false));
                    self.jev.clear_confirm = false;
                }
                if ui.button(t("chat.clear_key_cancel")).clicked() {
                    self.jev.clear_confirm = false;
                }
            });
        }

        let source = match secrets::key_storage_for(key_id, Some(key_env), &self.draft) {
            secrets::KeyStorage::Env(var) => format!("{} {var}", t("chat.key_source_env")),
            secrets::KeyStorage::Keyring => t("chat.key_source_keyring"),
            secrets::KeyStorage::Plaintext(path) => {
                format!("{} {}", t("chat.key_source_plaintext"), path.display())
            }
            secrets::KeyStorage::None => t("chat.key_source_none"),
        };
        ui.label(format!("{} {source}", t("chat.key_source")));
        if let Some((msg, bad)) = &self.jev.status {
            // Selectable, so a server's refusal can be copied.
            ui.add(
                egui::Label::new(egui::RichText::new(msg).color(if *bad {
                    WARN_RED
                } else {
                    OK_GREEN
                }))
                .selectable(true)
                .wrap(),
            );
        }
        let headless = if own {
            t("jev.server_headless_note")
        } else {
            t("jev.headless_note")
        };
        ui.label(egui::RichText::new(headless).weak().size(11.0));
    }

    /// An address is set, usable or not, so nothing in this section is about
    /// TypeSafe.
    fn jev_own_server(&self) -> bool {
        jev::destination(&self.draft) != Destination::TypeSafe
    }

    /// Seed the section's buffers when Settings opens.
    pub(super) fn seed_jev_form(&mut self) {
        self.jev = JevForm {
            parallel_buf: self.draft.jev.parallel.to_string(),
            ..JevForm::default()
        };
    }

    /// Ask whoever answers which models there are, on a worker: the request can
    /// take as long as its timeout.
    fn start_jev_model_fetch(&mut self) {
        // Read the draft, so a key saved a moment ago is the one tested, and
        // treat the switch as on: the button is greyed otherwise.
        let mut probe = self.draft.clone();
        probe.jev.enabled = true;
        if probe.jev.server_model.trim().is_empty() {
            // The name is what this is about to find out; none is sent.
            probe.jev.server_model = "-".to_string();
        }
        let config = match JevConfig::check(&probe) {
            Ok(c) => c,
            Err(missing) => {
                self.jev.status = Some((t(missing.i18n_key()), true));
                return;
            }
        };
        let slot: ModelSlot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        std::thread::spawn(move || {
            let result = config.list_models().map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = out.lock() {
                *g = Some(result);
            }
        });
        self.jev.fetching = Some(slot);
        self.jev.status = None;
    }

    fn poll_jev_models(&mut self, ctx: &egui::Context) {
        let Some(slot) = &self.jev.fetching else {
            return;
        };
        let done = slot.lock().ok().and_then(|mut g| g.take());
        match done {
            None => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
            Some(Ok(models)) => {
                let own = self.jev_own_server();
                let found = if own {
                    t("jev.server_models_found")
                } else {
                    t("jev.models_found")
                };
                self.jev.status = Some((found.replace("{n}", &models.len().to_string()), false));
                if own && let [only] = models.as_slice() {
                    self.draft.jev.server_model = only.clone();
                }
                self.jev.models = models;
                self.jev.fetching = None;
            }
            Some(Err(e)) => {
                self.jev.status = Some((e, true));
                self.jev.fetching = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "jev_section_tests.rs"]
mod tests;
