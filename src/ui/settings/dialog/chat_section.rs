//! Chat / Assistant profile manager for the Settings dialog: the list of named
//! model profiles plus the add/edit form. Split out of the main dialog module
//! for navigability.
//!
//! A profile bundles provider + model + temperature + thinking under a name the
//! user chose, so the assistant panel switches between whole configurations with
//! one dropdown. There can be many per provider (an Anthropic "Opus, deep" next
//! to an Anthropic "Sonnet, quick"), which is why this is a list with a form and
//! not a set of fixed fields.

use egui;

use crate::ui::settings::chat_profiles::ChatModelProfile;
use crate::ui::settings::{
    ChatProviderKind, ChatTestRequest, PanelPosition, SecretPurge, SettingsDialog, chat_models,
    chat_tools, chat_troubleshoot, secrets,
};
use crate::ui::status_bar::format_number;

/// Parse the temperature buffer. Comma-tolerant, like the other numeric
/// settings buffers. **Blank means `None`**: no `temperature` field is sent at
/// all, which is the only thing models that reject the parameter accept.
/// An unparseable value is treated the same way rather than silently
/// substituting a number the user did not type.
fn parse_optional_temperature(buf: &str) -> Option<f32> {
    let s = buf.trim();
    if s.is_empty() {
        return None;
    }
    s.replace(',', ".")
        .parse::<f32>()
        .ok()
        .map(|t| t.clamp(0.0, 2.0))
}

/// A profile's own limit: blank (or anything that is not a number of at least
/// one) means `None`, the value from Global options.
/// The line for a test that worked. The probe asks for the word OK, which
/// the line already says, so only a reply that adds something is shown.
fn test_ok_message(reply: &str) -> String {
    let reply = reply.trim();
    let just_ok = reply
        .trim_end_matches(['.', '!'])
        .eq_ignore_ascii_case("ok");
    let ok = crate::i18n::t("db.test_ok");
    if reply.is_empty() || just_ok {
        ok
    } else {
        format!("{ok} {reply}")
    }
}

fn parse_optional_limit(buf: &str) -> Option<usize> {
    crate::ui::settings::parse_comma_number(buf)
        .ok()
        .filter(|n| *n >= 1)
}

impl SettingsDialog {
    /// The profile list (edit / remove per row) above the add/edit form.
    pub(super) fn chat_profiles_section(&mut self, ui: &mut egui::Ui) {
        use crate::i18n::t;

        // The section title comes from the enclosing sub-header; only the
        // explanatory hint is repeated here.
        ui.label(
            egui::RichText::new(t("settings_hint.chat_profiles"))
                .weak()
                .size(11.0),
        );
        ui.add_space(4.0);

        if self.draft.chat_profiles.is_empty() {
            ui.label(egui::RichText::new(t("chat.no_profiles")).weak().size(11.0));
        }

        self.chat_profile_list(ui);

        ui.add_space(6.0);
        ui.separator();
        self.chat_profile_form(ui);
    }

    /// The saved profiles, one row each with reorder controls, Edit and Remove.
    fn chat_profile_list(&mut self, ui: &mut egui::Ui) {
        use crate::i18n::t;

        let mut remove: Option<usize> = None;
        let mut edit: Option<usize> = None;
        let mut moved: Option<(usize, usize)> = None;
        let len = self.draft.chat_profiles.len();
        let lead = crate::ui::reorder::controls_width(ui);
        let active = self.draft.chat_active_profile.clone();

        let (edit_text, remove_text) = (t("cloud.edit"), t("cloud.remove"));
        crate::ui::control_row::button_list_grid(
            ui,
            "settings_chat_profile_list",
            lead,
            &[&edit_text, &remove_text],
        )
        .show(ui, |ui| {
            for (i, p) in self.draft.chat_profiles.iter().enumerate() {
                let controls = crate::ui::reorder::RowControls::show(
                    ui,
                    crate::ui::reorder::ReorderList::ChatProfile,
                    i,
                    len,
                );
                let mut label = format!("{}  ({} / {})", p.name, p.kind.display_name(), p.model);
                if p.allow_writes {
                    label.push_str(&format!("  [{}]", t("db.writes_on")));
                }
                if p.id == active {
                    // Deleting the profile the panel is using is allowed
                    // (ensure_profiles re-points it), but the user should
                    // see which one that is.
                    label.push_str(&format!("  [{}]", t("chat.profile_in_use")));
                }
                ui.label(label).on_hover_text(if p.description.is_empty() {
                    p.id.clone()
                } else {
                    p.description.clone()
                });
                if ui.small_button(&edit_text).clicked() {
                    edit = Some(i);
                }
                let last = ui.small_button(&remove_text);
                if last.clicked() {
                    remove = Some(i);
                }
                moved = moved.or(controls.end(ui, &last));
                ui.end_row();
            }
        });

        if let Some((from, to)) = moved {
            crate::ui::reorder::move_item(&mut self.draft.chat_profiles, from, to);
        }
        if let Some(i) = remove
            && i < self.draft.chat_profiles.len()
        {
            let p = self.draft.chat_profiles.remove(i);
            // A profile's own key is meaningless once the profile is gone.
            secrets::delete_profile_key(&p.id, &mut self.draft);
            self.purge_secret(SecretPurge::Chat(secrets::profile_key_id(&p.id)));
            if self.chat_profile_form_id == p.id {
                self.clear_chat_profile_form();
            }
            // Keep the active id pointing at something that exists.
            if self.draft.chat_active_profile == p.id {
                self.draft.chat_active_profile = self
                    .draft
                    .chat_profiles
                    .first()
                    .map(|p| p.id.clone())
                    .unwrap_or_default();
            }
        }
        if let Some(i) = edit {
            self.load_chat_profile_form(i);
            self.scroll_to_form = true;
        }
    }

    /// The add/edit form. Editing is the same form pre-filled, so there is one
    /// place where a profile's fields are defined.
    fn chat_profile_form(&mut self, ui: &mut egui::Ui) {
        use crate::i18n::t;

        let editing = !self.chat_profile_form_id.is_empty();
        let heading = ui.label(
            egui::RichText::new(if editing {
                t("chat.edit_profile")
            } else {
                t("chat.add_profile")
            })
            .strong(),
        );
        self.bring_form_into_view(&heading);

        crate::ui::control_row::wrapping_grid(ui, "settings_chat_profile_form")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                crate::ui::control_row::pin_control_height(ui);
                ui.label(t("chat.profile_name"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.chat_profile_form_name)
                        .desired_width(320.0)
                        .hint_text(t("chat.profile_name_ph")),
                );
                ui.end_row();

                ui.label(t("chat.profile_desc"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.chat_profile_form_desc)
                        .desired_width(320.0)
                        .hint_text(t("chat.profile_desc_ph")),
                );
                ui.end_row();

                ui.label(t("chat.provider"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_provider"));
                egui::ComboBox::from_id_salt("settings_chat_profile_kind")
                    .selected_text(self.chat_profile_form_kind.display_name())
                    .show_ui(ui, |ui| {
                        for kind in ChatProviderKind::ALL {
                            ui.selectable_value(
                                &mut self.chat_profile_form_kind,
                                *kind,
                                kind.display_name(),
                            );
                        }
                    })
                    .response
                    .on_hover_text(crate::i18n::t("settings_hint.chat_provider"));
                ui.end_row();

                ui.label(t("chat.model"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_model"));
                self.chat_profile_model_picker(ui);
                ui.end_row();

                // A subscription profile runs the vendor's own program, which
                // takes no temperature, so the field is greyed there.
                let temp_on = self.chat_profile_form_kind.cli_program().is_none();
                let temp_off = t("greyed.subscription_no_temperature");
                ui.label(t("chat.temperature"))
                    .on_hover_text(t("chat.temperature_off_hint"));
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.add_enabled(
                        temp_on,
                        egui::TextEdit::singleline(&mut self.chat_profile_form_temp)
                            .desired_width(100.0),
                    )
                    .on_hover_text(t("chat.temperature_off_hint"))
                    .on_disabled_hover_text(&temp_off);
                    ui.label(
                        egui::RichText::new(t("chat.temperature_off"))
                            .weak()
                            .size(11.0),
                    )
                    .on_hover_text(t("chat.temperature_off_hint"));
                });
                ui.end_row();

                // The thinking control is per provider and each spells it
                // differently, so the tooltip names what THIS provider takes
                // rather than listing all of them and leaving the user to guess
                // whether, say, 8000 is a lot.
                let reasoning_help = format!(
                    "{}\n\n{}",
                    t("chat.reasoning_hint"),
                    t(match self.chat_profile_form_kind {
                        ChatProviderKind::Anthropic => "chat.reasoning_help_anthropic",
                        ChatProviderKind::Gemini => "chat.reasoning_help_gemini",
                        _ => "chat.reasoning_help_openai",
                    })
                );
                ui.label(t("chat.reasoning"))
                    .on_hover_text(reasoning_help.clone());
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.chat_profile_form_reasoning)
                            .desired_width(200.0)
                            .hint_text(t("chat.reasoning_ph")),
                    )
                    .on_hover_text(reasoning_help.clone());
                    ui.label(
                        egui::RichText::new(t("chat.reasoning_off"))
                            .weak()
                            .size(11.0),
                    )
                    .on_hover_text(reasoning_help);
                });
                ui.end_row();

                // Both of these are OpenAI's alone, so they appear only for
                // an OpenAI profile rather than sitting greyed out under every
                // other provider forever.
                if self.chat_profile_form_kind == ChatProviderKind::OpenAi {
                    ui.label(t("chat.verbosity"))
                        .on_hover_text(t("chat.verbosity_hint"));
                    crate::ui::control_row::control_line(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.chat_profile_form_verbosity)
                                .desired_width(200.0)
                                .hint_text(t("chat.verbosity_ph")),
                        )
                        .on_hover_text(t("chat.verbosity_hint"));
                        ui.label(
                            egui::RichText::new(t("chat.verbosity_off"))
                                .weak()
                                .size(11.0),
                        )
                        .on_hover_text(t("chat.verbosity_hint"));
                    });
                    ui.end_row();

                    ui.label(t("chat.pro_mode"))
                        .on_hover_text(t("chat.pro_mode_hint"));
                    ui.checkbox(&mut self.chat_profile_form_pro_mode, "")
                        .on_hover_text(t("chat.pro_mode_hint"));
                    ui.end_row();
                }

                // Only the endpoint-based providers have a base URL to set.
                if matches!(
                    self.chat_profile_form_kind,
                    ChatProviderKind::OpenAiCompatible | ChatProviderKind::Ollama
                ) || self.chat_profile_form_kind.api_address().is_some()
                {
                    ui.label(t("chat.base_url"))
                        .on_hover_text(t("settings_hint.chat_profile_base_url"));
                    let hint = if self.chat_profile_form_kind == ChatProviderKind::Ollama {
                        self.draft.chat_ollama_url.clone()
                    } else {
                        self.chat_profile_form_kind
                            .api_address()
                            .unwrap_or("https://openrouter.ai/api/v1")
                            .to_string()
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.chat_profile_form_base_url)
                            .desired_width(280.0)
                            .hint_text(hint),
                    )
                    .on_hover_text(t("settings_hint.chat_profile_base_url"));
                    ui.end_row();
                }

                // The kinds that start a vendor's own program: where it is,
                // and what running on a plan instead of a key means.
                if let Some(program) = self.chat_profile_form_kind.cli_program() {
                    ui.label(t("chat.cli_program"))
                        .on_hover_text(t("settings_hint.chat_cli_program"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.chat_profile_form_base_url)
                            .desired_width(280.0)
                            .hint_text(program),
                    )
                    .on_hover_text(t("settings_hint.chat_cli_program"));
                    ui.end_row();

                    ui.label("");
                    ui.label(egui::RichText::new(t("chat.cli_note")).weak().size(11.0));
                    ui.end_row();
                }

                // The profile's own limits and folder. Empty takes the value
                // from Global options, which the field shows as its hint.
                let own = t("chat.profile_own_value_hint");
                let general = |unlimited: bool, n: usize| {
                    if unlimited {
                        t("settings.unlimited")
                    } else {
                        format_number(n)
                    }
                };

                let hint = format!("{}\n\n{own}", t("settings_hint.chat_max_iterations"));
                ui.label(t("chat.max_iterations")).on_hover_text(&hint);
                ui.add(
                    egui::TextEdit::singleline(&mut self.chat_profile_form_max_iterations)
                        .desired_width(100.0)
                        .hint_text(general(false, self.draft.chat_max_tool_iterations)),
                )
                .on_hover_text(&hint);
                ui.end_row();

                let hint = format!("{}\n\n{own}", t("settings_hint.chat_max_tokens"));
                ui.label(t("chat.max_tokens")).on_hover_text(&hint);
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.add_enabled(
                        !self.chat_profile_form_unlimited_tokens,
                        egui::TextEdit::singleline(&mut self.chat_profile_form_max_tokens)
                            .desired_width(100.0)
                            .hint_text(general(
                                self.draft.chat_max_tokens_unlimited,
                                self.draft.chat_max_tokens,
                            )),
                    )
                    .on_hover_text(&hint)
                    .on_disabled_hover_text(t("chat.unlimited_tokens_hint"));
                    ui.checkbox(
                        &mut self.chat_profile_form_unlimited_tokens,
                        t("settings.unlimited"),
                    )
                    .on_hover_text(t("chat.unlimited_tokens_hint"));
                });
                ui.end_row();

                let hint = format!("{}\n\n{own}", t("settings_hint.chat_result_row_limit"));
                ui.label(t("chat.result_row_limit")).on_hover_text(&hint);
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.add_enabled(
                        !self.chat_profile_form_unlimited_rows,
                        egui::TextEdit::singleline(&mut self.chat_profile_form_row_limit)
                            .desired_width(100.0)
                            .hint_text(general(
                                self.draft.chat_result_row_limit_unlimited,
                                self.draft.chat_result_row_limit,
                            )),
                    )
                    .on_hover_text(&hint)
                    .on_disabled_hover_text(&hint);
                    ui.checkbox(
                        &mut self.chat_profile_form_unlimited_rows,
                        t("settings.unlimited"),
                    )
                    .on_hover_text(&hint);
                });
                ui.end_row();

                let hint = format!("{}\n\n{own}", t("settings_hint.chat_export_dir"));
                ui.label(t("chat.export_dir")).on_hover_text(&hint);
                crate::ui::control_row::control_row(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.chat_profile_form_export_dir)
                            .desired_width(280.0)
                            .hint_text(self.draft.chat_export_dir.as_str()),
                    )
                    .on_hover_text(&hint);
                    if ui.button(t("chat.browse")).on_hover_text(&hint).clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        self.chat_profile_form_export_dir = dir.to_string_lossy().into_owned();
                    }
                });
                ui.end_row();

                ui.label("");
                ui.checkbox(
                    &mut self.chat_profile_form_use_own_key,
                    t("chat.use_own_key"),
                )
                .on_hover_text(t("chat.use_own_key_hint"));
                ui.end_row();

                ui.label("");
                ui.checkbox(
                    &mut self.chat_profile_form_allow_writes,
                    t("chat.allow_writes"),
                )
                .on_hover_text(t("chat.allow_writes_hint"));
                ui.end_row();

                // The own-key field: shown only when the profile opted in. The
                // shared per-provider keys are managed further down the section.
                let own_key_on = self.chat_profile_form_use_own_key;
                let own_key_off = t("greyed.need_switch");
                ui.add_enabled_ui(own_key_on, |ui| {
                    ui.label(t("chat.own_key"))
                        .on_disabled_hover_text(&own_key_off);
                });
                ui.add_enabled_ui(own_key_on, |ui| {
                    ui.vertical(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.chat_profile_form_key)
                                .password(true)
                                .desired_width(280.0)
                                .hint_text(t("chat.own_key_ph")),
                        )
                        .on_disabled_hover_text(&own_key_off);
                        if editing {
                            let stored = secrets::profile_key_storage(
                                &self.chat_profile_form_id,
                                &self.draft,
                            );
                            if stored != secrets::KeyStorage::None {
                                ui.label(
                                    egui::RichText::new(t("chat.own_key_set")).weak().size(11.0),
                                );
                            }
                        }
                    });
                });
                ui.end_row();
            });

        // Drain a finished connection test into the status line.
        if let Some(slot) = &self.chat_test_result
            && let Some(res) = slot.lock().ok().and_then(|mut g| g.take())
        {
            self.chat_test_msg = Some(match res {
                Ok(reply) => {
                    self.chat_test_hint = None;
                    (true, test_ok_message(&reply))
                }
                Err(e) => {
                    // Name the field to fix; the provider's own words stay too.
                    self.chat_test_hint =
                        chat_troubleshoot::hint_for(self.chat_profile_form_kind, &e);
                    (false, format!("{} {e}", t("db.test_failed")))
                }
            });
            self.chat_test_result = None;
        }

        crate::ui::control_row::control_line(ui, |ui| {
            if ui.button(t("chat.save_profile")).clicked() {
                self.save_chat_profile_form();
            }
            let testing = self.chat_test_result.is_some();
            if ui
                .add_enabled(!testing, egui::Button::new(t("db.test_connection")))
                .on_hover_text(t("chat.test_hint"))
                .clicked()
            {
                self.start_chat_test(ui.ctx().clone());
            }
            if testing {
                ui.spinner();
                ui.label(t("db.test_running"));
            }
            if ui
                .add_enabled(editing, egui::Button::new(t("cloud.cancel_edit")))
                .on_disabled_hover_text(t("greyed.need_saved_entry"))
                .clicked()
            {
                self.clear_chat_profile_form();
            }
        });
        if let Some((ok, msg)) = &self.chat_test_msg {
            // Own row + wrapped: a provider's error is long, and the useful
            // half is at the end.
            crate::ui::settings::draw_result_message(ui, *ok, msg);
            if let Some(key) = self.chat_test_hint {
                ui.add(egui::Label::new(egui::RichText::new(t(key)).size(11.0)).wrap());
            }
        }

        if let Some(msg) = self.chat_profile_status.clone() {
            ui.label(egui::RichText::new(msg).size(11.0));
        }
    }

    /// Hand the profile the form describes to the app, which owns the provider
    /// adapters, and wait for the outcome in `chat_test_result`. The dialog
    /// lives in the library and the providers in the binary, so the request
    /// travels as data rather than as a call.
    fn start_chat_test(&mut self, ctx: egui::Context) {
        let profile = self.profile_from_form();
        // Resolve the key exactly as the panel would: the profile's own key
        // when it opted in (a key just typed into the form wins, since it has
        // not been saved yet), otherwise the provider's shared key.
        let api_key = if !profile.kind.needs_api_key() {
            String::new()
        } else if profile.use_own_key {
            let typed = self.chat_profile_form_key.trim();
            if typed.is_empty() {
                secrets::get_profile_key(&profile.id, &self.draft).unwrap_or_default()
            } else {
                typed.to_string()
            }
        } else {
            secrets::get_api_key(profile.kind, &self.draft).unwrap_or_default()
        };

        let slot: crate::ui::settings::ChatTestSlot =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        self.chat_test_result = Some(slot.clone());
        self.chat_test_msg = None;
        self.chat_test_hint = None;
        self.chat_test_request = Some(ChatTestRequest {
            profile,
            api_key,
            fallback_base_url: match self.chat_profile_form_kind {
                ChatProviderKind::Ollama => self.draft.chat_ollama_url.clone(),
                ChatProviderKind::OpenAiCompatible => self.draft.chat_base_url.clone(),
                _ => String::new(),
            },
            slot,
            ctx,
        });
    }

    /// Model field for the profile form: a preset dropdown (when the provider
    /// has presets) above a free-text field, so the newest model can always be
    /// typed even if it is not in the list.
    fn chat_profile_model_picker(&mut self, ui: &mut egui::Ui) {
        let kind = self.chat_profile_form_kind;
        // A subscription provider's list comes from its own program.
        let presets = if kind.cli_program().is_some() {
            crate::ui::settings::cli_models::models(
                ui.ctx(),
                kind,
                &self.chat_profile_form_base_url,
            )
        } else {
            chat_models::preset_models(kind)
        };
        const W: f32 = 320.0;

        ui.vertical(|ui| {
            if !presets.is_empty() {
                egui::ComboBox::from_id_salt(("settings_chat_profile_model", kind.id()))
                    .selected_text(if self.chat_profile_form_model.is_empty() {
                        crate::i18n::t("gui.model_placeholder")
                    } else {
                        self.chat_profile_form_model.clone()
                    })
                    .width(W)
                    .show_ui(ui, |ui| {
                        for m in &presets {
                            if ui
                                .selectable_label(&self.chat_profile_form_model == m, m.as_str())
                                .clicked()
                            {
                                self.chat_profile_form_model = m.clone();
                            }
                        }
                    })
                    .response
                    .on_hover_text(crate::i18n::t("settings_hint.chat_model"));
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.chat_profile_form_model)
                    .desired_width(W)
                    .hint_text(chat_models::default_model(kind)),
            )
            .on_hover_text(crate::i18n::t("settings_hint.chat_model"));
        });
    }

    /// Pre-fill the form from an existing profile (the Edit button).
    fn load_chat_profile_form(&mut self, index: usize) {
        let Some(p) = self.draft.chat_profiles.get(index) else {
            return;
        };
        self.chat_profile_form_id = p.id.clone();
        self.chat_profile_form_name = p.name.clone();
        self.chat_profile_form_desc = p.description.clone();
        self.chat_profile_form_kind = p.kind;
        self.chat_profile_form_model = p.model.clone();
        // An absent temperature stays an empty field: that is how the form
        // spells "do not send the parameter".
        self.chat_profile_form_temp = p.temperature.map(|t| format!("{t:.2}")).unwrap_or_default();
        self.chat_profile_form_reasoning = p.reasoning.clone();
        self.chat_profile_form_verbosity = p.verbosity.clone();
        self.chat_profile_form_pro_mode = p.pro_mode;
        self.chat_profile_form_base_url = p.base_url.clone();
        self.chat_profile_form_use_own_key = p.use_own_key;
        self.chat_profile_form_allow_writes = p.allow_writes;
        self.chat_profile_form_unlimited_tokens = p.unlimited_tokens;
        let own = |n: Option<usize>| n.map(format_number).unwrap_or_default();
        self.chat_profile_form_max_tokens = own(p.max_tokens);
        self.chat_profile_form_max_iterations = own(p.max_tool_iterations);
        self.chat_profile_form_row_limit = own(p.result_row_limit);
        self.chat_profile_form_unlimited_rows = p.unlimited_rows;
        self.chat_profile_form_export_dir = p.export_dir.clone();
        // Never read a stored secret back into a text field.
        self.chat_profile_form_key.clear();
        self.chat_profile_status = None;
        // A test result belongs to the profile it was run for.
        self.chat_test_msg = None;
        self.chat_test_hint = None;
    }

    /// Reset the form back to "adding a new profile".
    /// Whether the form holds anything: a profile being edited, or a new one
    /// with something typed in.
    fn chat_profile_form_started(&self) -> bool {
        !self.chat_profile_form_id.is_empty()
            || [
                &self.chat_profile_form_name,
                &self.chat_profile_form_model,
                &self.chat_profile_form_key,
            ]
            .iter()
            .any(|s| !s.trim().is_empty())
    }

    /// Apply's turn, as for the cloud form: a profile still in the form is
    /// saved as **Save profile** would save it. `false` when it cannot be
    /// saved yet; the form's message says why.
    pub(super) fn save_pending_chat_profile_form(&mut self) -> bool {
        if !self.chat_profile_form_started() {
            return true;
        }
        self.save_chat_profile_form();
        let saved = !self.chat_profile_form_started();
        if !saved {
            self.focus_chat_section = true;
            self.focus_chat_profiles = true;
        }
        saved
    }

    pub(crate) fn clear_chat_profile_form(&mut self) {
        self.chat_profile_form_id.clear();
        self.chat_profile_form_name.clear();
        self.chat_profile_form_desc.clear();
        self.chat_profile_form_kind = ChatProviderKind::default();
        self.chat_profile_form_model.clear();
        self.chat_profile_form_temp.clear();
        self.chat_profile_form_reasoning.clear();
        self.chat_profile_form_verbosity.clear();
        self.chat_profile_form_pro_mode = false;
        self.chat_profile_form_base_url.clear();
        self.chat_profile_form_use_own_key = false;
        self.chat_profile_form_allow_writes = false;
        self.chat_profile_form_unlimited_tokens = false;
        self.chat_profile_form_max_tokens.clear();
        self.chat_profile_form_max_iterations.clear();
        self.chat_profile_form_row_limit.clear();
        self.chat_profile_form_unlimited_rows = false;
        self.chat_profile_form_export_dir.clear();
        self.chat_profile_form_key.clear();
        self.chat_profile_status = None;
    }

    /// The profile the form currently describes. Shared by Save and by the
    /// connection test, so a test always exercises what is on screen (including
    /// edits not saved yet). `id` is minted once and then frozen: it addresses
    /// the profile's key in the keyring, so renaming must not orphan it.
    fn profile_from_form(&self) -> ChatModelProfile {
        let name = self.chat_profile_form_name.trim().to_string();
        let model = self.chat_profile_form_model.trim().to_string();
        let model = if model.is_empty() {
            chat_models::default_model(self.chat_profile_form_kind)
        } else {
            model
        };
        let id = if self.chat_profile_form_id.is_empty() {
            ChatModelProfile::fresh_id(&name, &self.draft.chat_profiles)
        } else {
            self.chat_profile_form_id.clone()
        };
        ChatModelProfile {
            id,
            name,
            description: self.chat_profile_form_desc.trim().to_string(),
            kind: self.chat_profile_form_kind,
            model,
            temperature: parse_optional_temperature(&self.chat_profile_form_temp),
            reasoning: self.chat_profile_form_reasoning.trim().to_string(),
            verbosity: self.chat_profile_form_verbosity.trim().to_string(),
            pro_mode: self.chat_profile_form_pro_mode,
            base_url: self.chat_profile_form_base_url.trim().to_string(),
            use_own_key: self.chat_profile_form_use_own_key,
            allow_writes: self.chat_profile_form_allow_writes,
            unlimited_tokens: self.chat_profile_form_unlimited_tokens,
            max_tokens: parse_optional_limit(&self.chat_profile_form_max_tokens),
            max_tool_iterations: parse_optional_limit(&self.chat_profile_form_max_iterations)
                .map(|n| n.min(crate::ui::settings::chat_profiles::MAX_TOOL_ITERATIONS)),
            result_row_limit: parse_optional_limit(&self.chat_profile_form_row_limit),
            unlimited_rows: self.chat_profile_form_unlimited_rows,
            export_dir: self.chat_profile_form_export_dir.trim().to_string(),
        }
    }

    /// Validate the form and add or update the profile in the draft settings.
    fn save_chat_profile_form(&mut self) {
        use crate::i18n::t;

        if self.chat_profile_form_name.trim().is_empty() {
            self.chat_profile_status = Some(t("chat.profile_need_name"));
            return;
        }

        let profile = self.profile_from_form();
        let id = profile.id.clone();

        match self.draft.chat_profiles.iter().position(|p| p.id == id) {
            Some(i) => self.draft.chat_profiles[i] = profile,
            None => self.draft.chat_profiles.push(profile),
        }

        let mut status = t("chat.profile_saved");
        if self.chat_profile_form_use_own_key {
            let key = self.chat_profile_form_key.trim().to_string();
            if !key.is_empty() {
                match secrets::set_profile_key(&id, &key, &mut self.draft) {
                    Ok(true) => {}
                    Ok(false) => status = t("chat.key_saved_plain"),
                    Err(e) => status = e,
                }
            }
        } else {
            // Turning the override off drops the key rather than leaving an
            // unused secret behind.
            secrets::delete_profile_key(&id, &mut self.draft);
            self.purge_secret(SecretPurge::Chat(secrets::profile_key_id(&id)));
        }

        // The panel always needs a selected profile; the first one saved wins.
        if self.draft.chat_active_profile.is_empty() {
            self.draft.chat_active_profile = id;
        }

        // Back to "add a new profile", but keep the confirmation visible.
        self.clear_chat_profile_form();
        self.chat_profile_status = Some(status);
    }

    /// Global (not per-profile) assistant options: models.toml, Ollama server
    /// URL, the default caps and export folder, panel position, audit log.
    pub(super) fn chat_global_options_grid(&mut self, ui: &mut egui::Ui) {
        // These five are defaults: a model profile can set its own.
        let default_hint = |key: &str| {
            format!(
                "{}\n\n{}",
                crate::i18n::t(key),
                crate::i18n::t("settings_hint.chat_profile_may_override")
            )
        };
        crate::ui::control_row::wrapping_grid(ui, "settings_chat")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                crate::ui::control_row::pin_control_height(ui);
                // The preset model lists come from a hand-editable
                // models.toml beside settings.toml; let the user reload it
                // after editing without restarting.
                let models_hint = crate::i18n::t("settings_hint.chat_models_file");
                ui.label(crate::i18n::t("chat.models_file"))
                    .on_hover_text(&models_hint);
                ui.vertical(|ui| {
                    if ui
                        .button(crate::i18n::t("chat.reload_models"))
                        .on_hover_text(&models_hint)
                        .clicked()
                    {
                        crate::ui::settings::chat_models::reload();
                    }
                    ui.label(
                        egui::RichText::new(
                            crate::ui::settings::chat_models::path()
                                .display()
                                .to_string(),
                        )
                        .weak()
                        .size(11.0),
                    )
                    .on_hover_text(&models_hint);
                });
                ui.end_row();

                // The Ollama server address stays global: it is the local
                // server the panel probes and can start/stop, not a property
                // of any one profile. A profile may still override it.
                ui.label(crate::i18n::t("chat.ollama_url"))
                    .on_hover_text(default_hint("settings_hint.chat_ollama_url"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft.chat_ollama_url)
                        .desired_width(280.0)
                        .hint_text("http://localhost:11434"),
                )
                .on_hover_text(default_hint("settings_hint.chat_ollama_url"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.max_iterations"))
                    .on_hover_text(default_hint("settings_hint.chat_max_iterations"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.chat_max_iterations_buf)
                        .desired_width(100.0)
                        .hint_text("3"),
                )
                .on_hover_text(default_hint("settings_hint.chat_max_iterations"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.max_tokens"))
                    .on_hover_text(default_hint("settings_hint.chat_max_tokens"));
                crate::ui::control_row::control_line(ui, |ui| {
                    let edit = egui::TextEdit::singleline(&mut self.chat_max_tokens_buf)
                        .desired_width(100.0)
                        .hint_text("16,384");
                    ui.add_enabled(!self.chat_unlimited_tokens, edit)
                        .on_hover_text(default_hint("settings_hint.chat_max_tokens"))
                        .on_disabled_hover_text(default_hint("settings_hint.chat_max_tokens"));
                    ui.checkbox(
                        &mut self.chat_unlimited_tokens,
                        crate::i18n::t("settings.unlimited"),
                    );
                });
                ui.end_row();

                ui.label(crate::i18n::t("chat.result_row_limit"))
                    .on_hover_text(default_hint("settings_hint.chat_result_row_limit"));
                crate::ui::control_row::control_line(ui, |ui| {
                    let edit = egui::TextEdit::singleline(&mut self.chat_result_row_limit_buf)
                        .desired_width(100.0)
                        .hint_text("200");
                    ui.add_enabled(!self.chat_unlimited_rows, edit)
                        .on_hover_text(default_hint("settings_hint.chat_result_row_limit"))
                        .on_disabled_hover_text(default_hint(
                            "settings_hint.chat_result_row_limit",
                        ));
                    ui.checkbox(
                        &mut self.chat_unlimited_rows,
                        crate::i18n::t("settings.unlimited"),
                    );
                });
                ui.end_row();

                ui.label(crate::i18n::t("chat.position"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_position"));
                egui::ComboBox::from_id_salt("settings_chat_position")
                    .selected_text(self.draft.chat_panel_position.label_t())
                    .show_ui(ui, |ui| {
                        for option in PanelPosition::ALL {
                            ui.selectable_value(
                                &mut self.draft.chat_panel_position,
                                *option,
                                option.label_t(),
                            );
                        }
                    })
                    .response
                    .on_hover_text(crate::i18n::t("settings_hint.chat_position"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.export_dir"))
                    .on_hover_text(default_hint("settings_hint.chat_export_dir"));
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft.chat_export_dir)
                            .desired_width(280.0),
                    )
                    .on_hover_text(default_hint("settings_hint.chat_export_dir"));
                    if ui.button(crate::i18n::t("chat.browse")).clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        self.draft.chat_export_dir = dir.to_string_lossy().into_owned();
                    }
                });
                ui.end_row();

                ui.label(crate::i18n::t("settings.backup_before_modify"))
                    .on_hover_text(crate::i18n::t("settings_hint.backup_before_modify"));
                ui.checkbox(&mut self.draft.backup_before_modify, "")
                    .on_hover_text(crate::i18n::t("settings_hint.backup_before_modify"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.render_markdown"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_render_markdown"));
                ui.checkbox(&mut self.draft.chat_render_markdown, "")
                    .on_hover_text(crate::i18n::t("settings_hint.chat_render_markdown"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.export_trace"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_export_trace"));
                ui.checkbox(&mut self.draft.chat_export_trace, "")
                    .on_hover_text(crate::i18n::t("settings_hint.chat_export_trace"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.writing_apply_directly"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_writing_apply_directly"));
                ui.checkbox(&mut self.draft.chat_writing_apply_directly, "")
                    .on_hover_text(crate::i18n::t("settings_hint.chat_writing_apply_directly"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.ask_sample_values"))
                    .on_hover_text(crate::i18n::t("settings_hint.ask_sample_values"));
                ui.checkbox(&mut self.draft.ask_sample_values, "")
                    .on_hover_text(crate::i18n::t("settings_hint.ask_sample_values"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.ask_history_limit"))
                    .on_hover_text(crate::i18n::t("settings_hint.ask_history_limit"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.ask_history_limit_buf)
                        .desired_width(100.0)
                        .hint_text("50"),
                )
                .on_hover_text(crate::i18n::t("settings_hint.ask_history_limit"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.audit_log"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_audit_log"));
                ui.checkbox(&mut self.draft.chat_audit_log_enabled, "")
                    .on_hover_text(crate::i18n::t("settings_hint.chat_audit_log"));
                ui.end_row();

                ui.label(crate::i18n::t("chat.audit_warn"))
                    .on_hover_text(crate::i18n::t("settings_hint.chat_audit_warn"));
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.checkbox(&mut self.draft.chat_audit_log_warn_enabled, "")
                        .on_hover_text(crate::i18n::t("settings_hint.chat_audit_warn"));
                    ui.add_enabled_ui(self.draft.chat_audit_log_warn_enabled, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.chat_audit_warn_mb_buf)
                                .desired_width(56.0),
                        );
                        ui.label(crate::i18n::t("chat.audit_warn_mb"));
                    });
                });
                ui.end_row();
            });

        self.chat_tools_body(ui);
    }

    /// The per-tool switches, grouped exactly as the model sees them.
    ///
    /// Every tool carries what it costs per request, because that is the whole
    /// reason this list exists: the core group is sent with every message, and
    /// the rest is only sent once the model asks for its group. Switching a
    /// tool off removes it from all three - the payload, the menu the model
    /// reads, and dispatch.
    ///
    /// Tool names, group names and the one-line descriptions stay in English:
    /// they are the exact words the model is given, and a list that said
    /// something else would be misleading rather than helpful.
    fn chat_tools_body(&mut self, ui: &mut egui::Ui) {
        let tools = chat_tools::all();
        if tools.is_empty() {
            return;
        }
        ui.add_space(8.0);
        ui.separator();
        crate::ui::control_row::control_line(ui, |ui| {
            ui.strong(crate::i18n::t("chat.tools"))
                .on_hover_text(crate::i18n::t("settings_hint.chat_tools"));
            if ui
                .button(crate::i18n::t("chat.tools_enable_all"))
                .on_hover_text(crate::i18n::t("settings_hint.chat_tools_enable_all"))
                .clicked()
            {
                self.draft.chat_disabled_tools.clear();
            }
        });

        let (always, on_demand) = chat_tools::token_split(&self.draft.chat_disabled_tools);
        ui.label(
            crate::i18n::t("chat.tools_budget")
                .replace("{always}", &format_number(always))
                .replace("{ondemand}", &format_number(on_demand))
                .replace("{total}", &format_number(always + on_demand)),
        )
        .on_hover_text(crate::i18n::t("settings_hint.chat_tools_budget"));

        let mut index = 0usize;
        while index < tools.len() {
            let start = index;
            let this_group = tools[start].group;
            while index < tools.len() && tools[index].group == this_group {
                index += 1;
            }
            let members = &tools[start..index];
            let on = members
                .iter()
                .filter(|t| !self.draft.chat_disabled_tools.iter().any(|d| d == t.name))
                .count();
            let cost: usize = members
                .iter()
                .filter(|t| !self.draft.chat_disabled_tools.iter().any(|d| d == t.name))
                .map(|t| t.tokens)
                .sum();
            let sent = if members[0].always_sent {
                crate::i18n::t("chat.tools_always_sent")
            } else {
                crate::i18n::t("chat.tools_on_request")
            };
            let header = format!(
                "{this_group} - {sent} - {on}/{} - ~{}",
                members.len(),
                format_number(cost)
            );
            egui::CollapsingHeader::new(header)
                .id_salt(("settings_chat_tool_group", this_group))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(members[0].group_summary)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                    for tool in members {
                        let mut enabled = !self
                            .draft
                            .chat_disabled_tools
                            .iter()
                            .any(|d| d == tool.name);
                        let hover = format!(
                            "{}\n\n{} {}",
                            tool.description,
                            crate::i18n::t("chat.tools_when"),
                            tool.when
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .checkbox(&mut enabled, tool.name)
                                .on_hover_text(&hover)
                                .changed()
                            {
                                if enabled {
                                    self.draft.chat_disabled_tools.retain(|d| d != tool.name);
                                } else if !self
                                    .draft
                                    .chat_disabled_tools
                                    .iter()
                                    .any(|d| d == tool.name)
                                {
                                    self.draft.chat_disabled_tools.push(tool.name.to_string());
                                }
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.weak(format!("~{}", format_number(tool.tokens)))
                                        .on_hover_text(&hover);
                                },
                            );
                        });
                    }
                });
        }
    }

    /// API-key management: the active provider's key controls plus the
    /// per-provider overview grid.
    pub(super) fn chat_api_keys_body(&mut self, ui: &mut egui::Ui) {
        // Which provider's shared key is being edited. Picked here, not taken
        // from the profile in use: these keys are per provider and shared by
        // every profile of it, so all of them must be reachable.
        ui.separator();
        let before = self.chat_key_provider;
        crate::ui::control_row::control_line(ui, |ui| {
            ui.label(crate::i18n::t("chat.provider"));
            egui::ComboBox::from_id_salt("settings_chat_key_provider")
                .selected_text(self.chat_key_provider.display_name())
                .show_ui(ui, |ui| {
                    for kind in ChatProviderKind::ALL {
                        ui.selectable_value(
                            &mut self.chat_key_provider,
                            *kind,
                            kind.display_name(),
                        );
                    }
                });
        });
        if self.chat_key_provider != before {
            // A half-typed key or a "stored in the keyring" line belongs to the
            // provider it was typed under, never to the newly picked one.
            self.chat_key_input_buf.clear();
            self.chat_key_status_msg = None;
            self.chat_key_clear_confirm = None;
        }

        // API-key management for the picked provider; keyless providers
        // (Ollama) just show a note. Keyring writes are immediate; the
        // plaintext fallback commits with the rest of the draft on Apply.
        let provider = self.chat_key_provider;
        if provider.needs_api_key() {
            ui.label(crate::i18n::t("chat.api_key"))
                .on_hover_text(crate::i18n::t("settings_hint.chat_api_key"));
            crate::ui::control_row::control_line(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.chat_key_input_buf)
                        .password(true)
                        .hint_text(crate::i18n::t("chat.api_key_hint"))
                        .desired_width(220.0),
                );
                if ui.button(crate::i18n::t("chat.save_key")).clicked()
                    && !self.chat_key_input_buf.trim().is_empty()
                {
                    let key = self.chat_key_input_buf.trim().to_string();
                    match secrets::set_api_key(provider, &key, &mut self.draft) {
                        Ok(true) => {
                            self.chat_key_status_msg =
                                Some(crate::i18n::t("chat.key_stored_keyring"));
                        }
                        Ok(false) => {
                            self.chat_key_status_msg = Some(format!(
                                "{} {}",
                                crate::i18n::t("chat.key_stored_plaintext"),
                                secrets::plaintext_path().display()
                            ));
                        }
                        Err(e) => self.chat_key_status_msg = Some(e),
                    }
                    self.chat_key_input_buf.clear();
                }
                if ui.button(crate::i18n::t("chat.clear_key")).clicked() {
                    // Don't wipe the key on a single click - arm a
                    // confirmation row instead (rendered just below).
                    self.chat_key_clear_confirm = Some(provider);
                    self.chat_key_status_msg = None;
                }
            });
            // Confirmation row: only an explicit second click deletes the
            // saved key. Cancel disarms it.
            if self.chat_key_clear_confirm == Some(provider) {
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.label(
                        egui::RichText::new(crate::i18n::t("chat.clear_key_confirm"))
                            .color(egui::Color32::from_rgb(0xd9, 0x53, 0x4f)),
                    );
                    if ui.button(crate::i18n::t("chat.clear_key_yes")).clicked() {
                        secrets::delete_api_key(provider, &mut self.draft);
                        self.purge_secret(SecretPurge::Chat(provider.id().to_string()));
                        self.chat_key_status_msg = Some(crate::i18n::t("chat.key_cleared"));
                        self.chat_key_clear_confirm = None;
                    }
                    if ui.button(crate::i18n::t("chat.clear_key_cancel")).clicked() {
                        self.chat_key_clear_confirm = None;
                    }
                });
            }
            let where_msg = match secrets::storage_location(provider, &self.draft) {
                secrets::KeyStorage::Env(var) => {
                    format!("{} {var}", crate::i18n::t("chat.key_source_env"))
                }
                secrets::KeyStorage::Keyring => crate::i18n::t("chat.key_source_keyring"),
                secrets::KeyStorage::Plaintext(path) => format!(
                    "{} {}",
                    crate::i18n::t("chat.key_source_plaintext"),
                    path.display()
                ),
                secrets::KeyStorage::None => crate::i18n::t("chat.key_source_none"),
            };
            ui.label(format!("{} {where_msg}", crate::i18n::t("chat.key_source")));
            if let Some(msg) = &self.chat_key_status_msg {
                ui.colored_label(egui::Color32::from_rgb(0x30, 0x80, 0x30), msg);
            }
            // Keys stored in the keyring take effect at once, but the
            // plaintext fallback only commits with the rest of the dialog -
            // tell the user to Apply.
            ui.label(
                egui::RichText::new(crate::i18n::t("chat.key_apply_hint"))
                    .weak()
                    .size(11.0),
            );
        } else {
            ui.label(crate::i18n::t("chat.ollama_no_key"));
        }

        // Per-provider key overview, so the user can see at a glance which
        // providers are configured (not just the selected one).
        ui.separator();
        ui.label(egui::RichText::new(crate::i18n::t("chat.key_status_title")).strong());
        crate::ui::control_row::wrapping_grid(ui, "settings_chat_keystatus")
            .num_columns(2)
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                for kind in ChatProviderKind::ALL {
                    ui.label(kind.display_name());
                    if !kind.needs_api_key() {
                        ui.weak(crate::i18n::t("chat.ollama_no_key_short"));
                        ui.end_row();
                        continue;
                    }
                    let (text, set) = match secrets::storage_location(*kind, &self.draft) {
                        secrets::KeyStorage::Env(var) => (
                            format!("{} ({var})", crate::i18n::t("chat.key_source_env")),
                            true,
                        ),
                        secrets::KeyStorage::Keyring => {
                            (crate::i18n::t("chat.key_source_keyring"), true)
                        }
                        secrets::KeyStorage::Plaintext(_) => {
                            (crate::i18n::t("chat.key_source_plaintext_short"), true)
                        }
                        secrets::KeyStorage::None => {
                            (crate::i18n::t("chat.key_source_none"), false)
                        }
                    };
                    if set {
                        ui.colored_label(egui::Color32::from_rgb(0x30, 0x80, 0x30), text);
                    } else {
                        ui.weak(text);
                    }
                    ui.end_row();
                }
            });
    }
}

#[cfg(test)]
#[path = "chat_section_tests.rs"]
mod tests;
