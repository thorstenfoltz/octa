//! The docked chat assistant panel and its self-contained settings dialog.
//! One panel is shared across tabs (like the SQL panel). The UI thread drains
//! the `Arc<Mutex<ChatSessionState>>` each frame; the agent worker fills it.

use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::ui::settings::{AppSettings, ChatProviderKind, PanelPosition, chat_profiles};
use octa::i18n::t;

use super::chat::session::{ChatSessionState, TurnPhase};
use super::chat::{ollama, secrets};
use super::state::OctaApp;

mod context;
mod controls;
pub(crate) mod helpers;
mod plan_ui;
mod session;
mod trace;
mod windows;
mod writing_ui;

use helpers::{bubble, current_at_prefix, render_message};

/// Per-cell byte cap for chat tool results - tighter than the MCP default so
/// one wide cell can't swamp the model. The row cap is user-configurable
/// (`AppSettings.chat_result_row_limit`, default 200).
pub(crate) const CHAT_CELL_CAP: usize = 4096;

/// Shared (worker-updated) Ollama discovery state.
#[derive(Default)]
pub(crate) struct OllamaShared {
    /// Locally-installed models (from `/api/tags`).
    pub models: Vec<String>,
    /// Whether the server answered the last probe.
    pub running: bool,
    /// Whether a probe has completed at least once.
    pub checked: bool,
    /// Last probe / start error, if any.
    pub error: Option<String>,
}

/// How often the panel re-probes the Ollama server while it is the active
/// provider, so a server stopped outside Octa flips to "not running" on its own.
pub(crate) const OLLAMA_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// UI-side Ollama state: the shared probe result plus a busy flag.
pub(crate) struct OllamaUi {
    pub shared: Arc<Mutex<OllamaShared>>,
    pub busy: Arc<AtomicBool>,
    /// Set once we have auto-probed for the current provider selection.
    pub auto_probed: bool,
    /// The `ollama serve` process Octa itself started, if any. Held so Octa can
    /// stop the server it launched (on exit or via the Stop button) without
    /// touching a server the user started independently.
    pub server_child: Arc<Mutex<Option<Child>>>,
    /// When the panel last kicked off a liveness probe (UI thread only).
    pub last_probe: Option<Instant>,
}

impl Default for OllamaUi {
    fn default() -> Self {
        OllamaUi {
            shared: Arc::new(Mutex::new(OllamaShared::default())),
            busy: Arc::new(AtomicBool::new(false)),
            auto_probed: false,
            server_child: Arc::new(Mutex::new(None)),
            last_probe: None,
        }
    }
}

impl OllamaUi {
    /// Whether Octa owns a (still-live) `ollama serve` process it started.
    pub fn octa_owns_server(&self) -> bool {
        self.server_child.lock().unwrap().is_some()
    }

    /// Stop the server Octa started, if any. No-op when Octa did not start one.
    /// Kills the whole process group so the model runner dies too.
    pub fn stop_server(&self) {
        if let Some(mut child) = self.server_child.lock().unwrap().take() {
            ollama::stop_child_group(&mut child);
        }
    }
}

/// UI-side state for the chat panel. The live conversation lives behind the
/// `Arc<Mutex<..>>` so the worker thread can mutate it.
pub(crate) struct ChatPanelState {
    /// This chat's answers to "may the Assistant use this connection".
    pub(crate) consent: crate::mcp::tools::consent::ConsentBook,
    /// The Assistant's open "Start this run?" question.
    pub(crate) run_book: crate::mcp::tools::run_gate::RunBook,
    pub visible: bool,
    pub input: String,
    pub focus_input: bool,
    /// `@`-mention autocomplete popup is open (a partial `@token` is at the
    /// caret). Reset when the token clears or the user dismisses it.
    pub ac_visible: bool,
    /// Highlighted suggestion index in the `@`-mention popup.
    pub ac_selected: usize,
    pub session: Arc<Mutex<ChatSessionState>>,
    pub session_list_open: bool,
    /// The debug box under the conversation. Session only, off at every start.
    pub show_trace: bool,
    /// Window-size mode (Normal/Maximized/Minimized) for the History window.
    pub session_list_size: octa::ui::settings::DialogSize,
    /// Whether the saved-prompts manager window is open.
    pub prompts_window_open: bool,
    /// Window-size mode for the saved-prompts manager window.
    pub prompts_window_size: octa::ui::settings::DialogSize,
    /// Message count at the last autosave, to debounce per-turn saves.
    pub last_saved_len: usize,
    /// Local-Ollama discovery state (model list, running flag).
    pub ollama: OllamaUi,
    /// What the panel is for this turn. Session-only (not persisted) - it is a
    /// mode for the question being asked, not a preference.
    pub mode: ChatTurnMode,
    /// The last reply was a plan, so it carries an Approve / Discard bar.
    /// Session-only, like the mode itself.
    pub plan_offer: bool,
    /// What the running writing turn was asked about: the tab and the text
    /// that went into the prompt. Becomes an offer when the reply is in.
    pub writing_sent: Option<writing_ui::WritingSent>,
    /// A proposed new text waiting for Accept / Discard.
    pub writing_offer: Option<writing_ui::WritingOffer>,
    /// The last accepted writing change, for the Undo change button.
    pub writing_undo: Option<writing_ui::WritingUndo>,
    /// The panel fills the central area instead of its dock. Session only.
    pub maximised: bool,
}

/// What a turn is for. Three named states rather than two bools, so
/// "plain and plan at once" cannot be represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatTurnMode {
    /// The normal assistant: tools, tab context, edits applied as they land.
    #[default]
    Data,
    /// "Just answer": no tools, no tab list, a plain assistant prompt.
    Plain,
    /// Propose edits as a reviewable plan; nothing is applied until accepted.
    Plan,
    /// Work on the text of the open file: no tools, the file's text in the
    /// prompt, and a proposed new version the user accepts or discards.
    Writing,
}

impl ChatTurnMode {
    pub fn is_plain(self) -> bool {
        matches!(self, ChatTurnMode::Plain)
    }

    pub fn is_plan(self) -> bool {
        matches!(self, ChatTurnMode::Plan)
    }

    pub fn is_writing(self) -> bool {
        matches!(self, ChatTurnMode::Writing)
    }

    /// Whether the assistant may call tools at all this turn.
    ///
    /// Both non-default modes say no, for different reasons: "Just answer"
    /// has no business touching the data, and Plan must not act before the
    /// user has approved what it intends to do. Plan mode that still ran
    /// tools would be indistinguishable from the normal mode, which is
    /// exactly what it looked like before this was a single question.
    pub fn runs_tools(self) -> bool {
        matches!(self, ChatTurnMode::Data)
    }
}

impl ChatPanelState {
    pub fn new(settings: &AppSettings) -> Self {
        let profile = chat_profiles::active_profile(settings);
        ChatPanelState {
            consent: Default::default(),
            run_book: Default::default(),
            visible: false,
            input: String::new(),
            focus_input: false,
            ac_visible: false,
            ac_selected: 0,
            session: Arc::new(Mutex::new(ChatSessionState::new(
                profile.kind.id(),
                profile.model,
            ))),
            session_list_open: false,
            show_trace: false,
            session_list_size: octa::ui::settings::DialogSize::default(),
            prompts_window_open: false,
            prompts_window_size: octa::ui::settings::DialogSize::default(),
            last_saved_len: 0,
            ollama: OllamaUi::default(),
            mode: ChatTurnMode::default(),
            plan_offer: false,
            writing_sent: None,
            writing_offer: None,
            writing_undo: None,
            maximised: false,
        }
    }
}

/// The key a profile will actually use: its own when it opted into one, else
/// the key shared by every profile of that provider.
pub(crate) fn profile_api_key(
    profile: &octa::ui::settings::chat_profiles::ChatModelProfile,
    settings: &AppSettings,
) -> Option<String> {
    if profile.use_own_key {
        secrets::get_profile_key(&profile.id, settings)
    } else {
        secrets::get_api_key(profile.kind, settings)
    }
}

impl OctaApp {
    /// Toggle the panel open/closed (toolbar button + shortcut).
    pub(crate) fn toggle_chat_panel(&mut self) {
        self.chat.visible = !self.chat.visible;
        if self.chat.visible {
            self.chat.focus_input = true;
        }
    }

    pub(crate) fn close_chat_panel(&mut self) {
        self.chat.visible = false;
        self.chat.maximised = false;
    }

    /// Whether the Assistant fills the central area instead of its dock.
    pub(crate) fn chat_maximised(&self) -> bool {
        self.chat.visible && self.chat.maximised
    }

    /// Maximise / Restore (header button + shortcut). Opens the panel when
    /// it is closed: a shortcut that did nothing visible would read as broken.
    pub(crate) fn toggle_chat_maximise(&mut self) {
        if !self.chat.visible {
            self.chat.visible = true;
            self.chat.focus_input = true;
            self.chat.maximised = true;
        } else {
            self.chat.maximised = !self.chat.maximised;
        }
    }

    /// Render the docked panel. Called from the frame loop before the central
    /// panel, mirroring the SQL panel.
    pub(crate) fn render_chat_panel(&mut self, parent_ui: &mut egui::Ui) {
        if !self.chat.visible {
            return;
        }
        self.autosave_chat_session();
        // Maximised it is not a docked panel: `render_central_panel` draws
        // the body in the table's place, as it does for the SQL panel.
        if self.chat.maximised {
            return;
        }
        let position = self.settings.chat_panel_position;
        // Docked left or right the panel divides the width, top or bottom the
        // height, and either way it must leave the table something to live in
        // once the window is small. `panel_fit::clamp` hands back the same
        // numbers on a normal window.
        let side = matches!(position, PanelPosition::Left | PanelPosition::Right);
        let (available, want_default, want_min) = if side {
            (parent_ui.available_width(), 720.0, 380.0)
        } else {
            (parent_ui.available_height(), 320.0, 160.0)
        };
        octa::ui::panel_fit::docked(
            "octa_chat_panel",
            position,
            available,
            want_default,
            want_min,
        )
        .show(parent_ui, |ui| self.render_chat_body(ui));
    }

    pub(crate) fn render_chat_body(&mut self, ui: &mut egui::Ui) {
        self.render_chat_header(ui);
        ui.separator();
        // Input docked at the bottom; messages fill the rest.
        egui::Panel::bottom("octa_chat_input")
            .resizable(false)
            .show(ui, |ui| {
                ui.checkbox(&mut self.chat.show_trace, t("chat.trace"))
                    .on_hover_text(t("chat.trace_hint"));
                self.render_chat_input(ui);
            });
        if self.chat.show_trace {
            egui::Panel::bottom("octa_chat_trace")
                .resizable(true)
                .default_size(240.0)
                .show(ui, |ui| self.render_chat_trace(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.render_chat_messages(ui);
        });
    }

    /// For a subscription profile: its plan and how much of each limit is
    /// used, as the program reports it (`chat::plan_usage`). Always a line,
    /// so it is clear whether the numbers are still coming or never will.
    fn render_plan_usage(&self, ui: &mut egui::Ui) {
        use crate::app::chat::plan_usage;
        let profile = chat_profiles::active_profile(&self.settings);
        let Some(default) = profile.kind.cli_program() else {
            return;
        };
        let path = profile.base_url.trim();
        plan_usage::ensure(profile.kind, if path.is_empty() { default } else { path });
        let usage = plan_usage::get(profile.kind);
        if usage.pending {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        let text = if !plan_usage::reported_by(profile.kind) {
            t("chat.plan_unknown")
        } else {
            let mut text = plan_usage::line(&usage, chrono::Local::now()).unwrap_or_default();
            if usage.windows.is_empty() && !usage.pending {
                if !text.is_empty() {
                    text.push_str("   ");
                }
                text.push_str(&t("chat.plan_pending"));
            }
            text
        };
        ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap())
            .on_hover_text(t("chat.plan_hint"));
    }

    fn render_chat_header(&mut self, ui: &mut egui::Ui) {
        let meter = self.usage_meter();
        // Buttons first, from the right edge; the title and meter get what is
        // left and truncate. The other way round (title first, buttons in the
        // remainder) painted the buttons over the meter on a narrow panel.
        //
        // The buttons wrap. On one line they are wider than a narrow panel,
        // and a panel dragged below its contents' width grows back to it while
        // egui clips the overhang: the table lost the room and nothing was
        // drawn there (the user's "black field", 2026-11-10).
        octa::ui::control_row::control_row(ui, |ui| {
            let wrapping = egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true);
            ui.with_layout(wrapping, |ui| {
                if ui.button("x").on_hover_text(t("chat.close")).clicked() {
                    self.close_chat_panel();
                }
                let (label, hint) = if self.chat.maximised {
                    ("sql.restore", "chat.restore_hint")
                } else {
                    ("sql.maximise", "chat.maximise_hint")
                };
                if ui.button(t(label)).on_hover_text(t(hint)).clicked() {
                    self.toggle_chat_maximise();
                }
                if ui
                    .button(t("ai_report.button"))
                    .on_hover_text(t("ai_report.button_hint"))
                    .clicked()
                {
                    self.show_ai_report_dialog = true;
                }
                if ui
                    .button(t("chat.settings"))
                    .on_hover_text(t("chat.settings_hint"))
                    .clicked()
                {
                    // Chat settings now live in the main Settings dialog; open
                    // it with the Chat section expanded. The one way in: the
                    // profile row used to carry a second button that opened the
                    // very same section under a narrower name.
                    self.settings_dialog.open(&self.settings);
                    self.settings_dialog.focus_chat_section = true;
                }
                if ui.button(t("chat.new_session")).clicked() {
                    self.new_chat_session();
                }
                if ui.button(t("chat.history")).clicked() {
                    self.chat.session_list_open = !self.chat.session_list_open;
                }
                if ui
                    .button(t("chat.copy_all"))
                    .on_hover_text(t("chat.copy_all_hint"))
                    .clicked()
                {
                    let text = self.conversation_text();
                    if !text.is_empty() {
                        ui.ctx().copy_text(text);
                    }
                }
                if ui
                    .button(t("chat.export"))
                    .on_hover_text(t("chat.export_hint"))
                    .clicked()
                {
                    self.export_chat_session();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(t("chat.title")).heading()).truncate(),
                    );
                    // Tokens are counted by the provider, not estimated;
                    // the speed is the provider's own timing too.
                    if let Some((meter, hint)) = &meter {
                        ui.add(egui::Label::new(egui::RichText::new(meter).weak()).truncate())
                            .on_hover_text(hint);
                    }
                });
            });
        });
        self.render_chat_history_window(ui.ctx());
        self.render_prompts_window(ui.ctx());

        // Profile quick-switch row. One dropdown replaces the old provider +
        // model pair: everything about "who am I talking to" now lives in the
        // named profile, which is configured in Settings.
        let mut profile_changed = false;
        octa::ui::control_row::control_row(ui, |ui| {
            ui.label(t("chat.profile"));
            let active_id = self.settings.chat_active_profile.clone();
            let active_name = self
                .settings
                .chat_profiles
                .iter()
                .find(|p| p.id == active_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| t("chat.no_profiles"));

            let mut chosen: Option<String> = None;
            egui::ComboBox::from_id_salt("octa_chat_profile")
                .selected_text(active_name)
                .show_ui(ui, |ui| {
                    for p in &self.settings.chat_profiles {
                        let label = if p.description.trim().is_empty() {
                            format!("{}  ({})", p.name, p.model)
                        } else {
                            format!("{}  ({}) - {}", p.name, p.model, p.description)
                        };
                        if ui.selectable_label(p.id == active_id, label).clicked() {
                            chosen = Some(p.id.clone());
                        }
                    }
                });
            if let Some(id) = chosen
                && id != self.settings.chat_active_profile
            {
                self.settings.chat_active_profile = id;
                self.settings.save();
                profile_changed = true;
            }
            let (writes, writes_hint) = self.writes_status_keys();
            ui.label(t(writes)).on_hover_text(t(writes_hint));

            // What the panel is for right now. Mutually exclusive labels rather
            // than a checkbox, so every state is named: the same shape the SQL
            // panel uses for its "run on server | local" pair. Session only -
            // it is a mode for the question being asked.
            ui.separator();
            let mode = self.chat.mode;
            for (entry, label, hint) in [
                (ChatTurnMode::Data, "chat.mode_data", "chat.mode_data_hint"),
                (
                    ChatTurnMode::Plain,
                    "chat.mode_plain",
                    "chat.mode_plain_hint",
                ),
                // Always available: planning is talking, not editing, so it
                // needs no write permission.
                (ChatTurnMode::Plan, "chat.mode_plan", "chat.mode_plan_hint"),
            ] {
                if ui
                    .selectable_label(mode == entry, t(label))
                    .on_hover_text(t(hint))
                    .clicked()
                {
                    self.chat.mode = entry;
                }
            }
            // Greyed, never hidden: without a text tab the entry says what it
            // needs. A mode already chosen stays chosen when the user moves to
            // a table tab, and the send then explains itself.
            let no_text = self.writing_target().is_none();
            let resp = ui.add_enabled(
                !no_text || mode == ChatTurnMode::Writing,
                egui::Button::selectable(mode == ChatTurnMode::Writing, t("chat.mode_writing")),
            );
            if no_text {
                resp.on_disabled_hover_text(octa::ui::menu_entry::disabled_tip(
                    &t("chat.mode_writing_hint"),
                    &t("greyed.writing_needs_text"),
                ));
            } else if resp.on_hover_text(t("chat.mode_writing_hint")).clicked() {
                self.chat.mode = ChatTurnMode::Writing;
            }
        });

        self.render_plan_usage(ui);

        if profile_changed {
            // A different profile may point at a different Ollama server, so
            // the cached probe result no longer applies.
            self.chat.ollama.auto_probed = false;
            self.chat.ollama.last_probe = None;
        }

        let profile = chat_profiles::active_profile(&self.settings);

        // Ollama: keep the local-server controls (and the list of installed
        // models) in the panel, since they are about the running server rather
        // than the profile. Picking a model here writes it into the profile.
        if profile.kind == ChatProviderKind::Ollama {
            ui.horizontal_wrapped(|ui| {
                ui.label(t("chat.model"));
                self.render_ollama_model_row(ui, &profile.model);
            });

            // Probe once per selection and then on a timer, so a server stopped
            // outside Octa (or one that just came up) is reflected without the
            // user clicking Refresh.
            let busy = self.chat.ollama.busy.load(Ordering::Relaxed);
            let first = !self.chat.ollama.auto_probed;
            let due = self
                .chat
                .ollama
                .last_probe
                .is_none_or(|t| t.elapsed() >= OLLAMA_POLL_INTERVAL);
            if !busy && (first || due) {
                self.chat.ollama.auto_probed = true;
                self.chat.ollama.last_probe = Some(Instant::now());
                self.refresh_ollama(ui.ctx());
            }
            ui.ctx().request_repaint_after(OLLAMA_POLL_INTERVAL);
        }

        // Profile readiness hint.
        if profile.kind.needs_api_key() && profile_api_key(&profile, &self.settings).is_none() {
            ui.colored_label(
                egui::Color32::from_rgb(0xc0, 0x60, 0x10),
                t("chat.no_key_hint"),
            );
        }

        self.render_tab_context_chips(ui);
    }

    /// Write a model name back into the active profile (used by the Ollama
    /// model dropdown, which discovers models the profile form cannot).
    fn render_chat_messages(&mut self, ui: &mut egui::Ui) {
        // A finished writing turn becomes an offer here, before the transcript
        // takes the session lock that collecting needs too.
        if !self.chat.session.lock().unwrap().is_running() {
            self.collect_writing_offer();
        }
        let markdown = self.settings.chat_render_markdown;
        // Read before the session lock, so the two locks never nest.
        let waiting =
            self.chat.consent.pending().is_some() || self.chat.run_book.pending().is_some();
        let session = self.chat.session.clone();
        let guard = session.lock().unwrap();

        if let Some(err) = &guard.error {
            ui.colored_label(
                egui::Color32::from_rgb(0xc0, 0x30, 0x30),
                format!("{} {err}", t("chat.error")),
            );
            ui.separator();
        }

        let mut plan_action = None;
        let mut writing_action = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for msg in &guard.messages {
                    render_message(ui, msg, markdown);
                }
                // Live partial assistant turn.
                if let Some(stream) = &guard.streaming {
                    if !stream.text.is_empty() {
                        bubble(ui, t("chat.assistant"), &stream.text, false, markdown);
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        let label = if waiting {
                            t("consent.waiting")
                        } else {
                            match stream.phase {
                                TurnPhase::Streaming => t("chat.working"),
                                TurnPhase::ExecutingTools => {
                                    format!(
                                        "{} ({})",
                                        t("chat.running_tools"),
                                        stream.pending_tool_count
                                    )
                                }
                            }
                        };
                        // How long this phase has run. A local model may read
                        // the prompt for minutes before it sends a byte, and
                        // a spinner alone cannot tell that from a hang.
                        let secs = stream.started.elapsed().as_secs();
                        ui.label(format!("{label} {}:{:02}", secs / 60, secs % 60));
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_secs(1));
                    });
                }
                // The parked plan sits at the end of the transcript, where the
                // assistant proposed it.
                // Only once the turn is over: a half-written plan is not
                // something to approve.
                if !guard.is_running() {
                    plan_action = self.render_pending_plan(ui);
                    writing_action = self.render_writing_bar(ui);
                }
            });

        // Only now: `guard` holds the session lock, and approving sends a
        // message, which takes that lock again.
        drop(guard);
        if let Some(action) = plan_action {
            let ctx = ui.ctx().clone();
            self.apply_plan_action(action, &ctx);
        }
        if let Some(action) = writing_action {
            self.apply_writing_action(action);
        }
    }

    fn render_chat_input(&mut self, ui: &mut egui::Ui) {
        let running = self.chat.session.lock().unwrap().is_running();
        let ready = self.provider_ready();

        let input_id = egui::Id::new("octa_chat_input");
        // `@`-mention suggestions: open-tab handles/names + column names.
        let mention_suggestions = self.build_mention_suggestions();

        // --- Compute @-mention popup state BEFORE rendering the editor. ----
        // The multiline TextEdit consumes arrow / Enter / Tab keys for caret
        // movement and newlines during its own render, so the popup's key
        // handling must run first or it never sees them (mirrors the SQL editor
        // autocomplete in src/view_modes/sql.rs). Uses last frame's text +
        // cursor from memory, which is one frame behind - same as SQL.
        let focused = ui.ctx().memory(|m| m.focused() == Some(input_id));
        let mut filtered: Vec<(String, String)> = Vec::new();
        let mut at_start = 0usize;
        let mut at_token_len = 0usize; // bytes of "@partial"
        if focused && !running {
            let cursor_byte = egui::TextEdit::load_state(ui.ctx(), input_id)
                .and_then(|s| s.cursor.char_range())
                .map(|r| {
                    self.chat
                        .input
                        .char_indices()
                        .nth(r.primary.index.0)
                        .map(|(i, _)| i)
                        .unwrap_or(self.chat.input.len())
                })
                .unwrap_or(self.chat.input.len());
            if let Some((start, partial)) = current_at_prefix(&self.chat.input, cursor_byte) {
                at_start = start;
                at_token_len = partial.len() + 1; // include the '@'
                let q = partial.to_lowercase();
                filtered = mention_suggestions
                    .into_iter()
                    .filter(|(disp, ins)| {
                        q.is_empty()
                            || disp.to_lowercase().contains(&q)
                            || ins.to_lowercase().contains(&q)
                    })
                    .take(8)
                    .collect();
                if !filtered.is_empty() {
                    self.chat.ac_visible = true;
                }
            } else {
                self.chat.ac_visible = false;
            }
        } else {
            self.chat.ac_visible = false;
        }

        let popup_active = self.chat.ac_visible && !filtered.is_empty();
        if self.chat.ac_selected >= filtered.len() {
            self.chat.ac_selected = 0;
        }

        // Consume the popup keys while it is open, before the editor renders:
        // Up/Down move the selection, Enter or Tab accepts, Escape dismisses.
        // Gated on `popup_active`, so plain typing keeps arrows/Enter/Tab.
        let mut apply: Option<String> = None;
        if popup_active {
            let mut sel = self.chat.ac_selected;
            let len = filtered.len();
            let mut dismiss = false;
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    sel = (sel + 1) % len;
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    sel = if sel == 0 { len - 1 } else { sel - 1 };
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                {
                    apply = filtered.get(sel).map(|(_, ins)| ins.clone());
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                    dismiss = true;
                }
            });
            self.chat.ac_selected = sel;
            if dismiss {
                self.chat.ac_visible = false;
            }
        }

        ui.add_space(4.0);
        let mut send_now = false;
        let mut explain_now = false;
        let mut input_resp: Option<egui::Response> = None;
        octa::ui::control_row::control_line(ui, |ui| {
            if running {
                if ui.button(t("chat.cancel")).clicked() {
                    self.cancel_chat();
                }
            } else if ui
                .add_enabled(ready, egui::Button::new(t("chat.send")))
                .clicked()
            {
                send_now = true;
            }

            // "Explain this file": sends a fixed prompt about the active tab.
            // Beside Send rather than in the header because it composes and
            // sends a message, which is what this row is for.
            let can_explain = ready && !running && self.tabs[self.active_tab].table.col_count() > 0;
            if ui
                .add_enabled(can_explain, egui::Button::new(t("chat.explain")))
                .on_hover_text(t("chat.explain_hint"))
                .on_disabled_hover_text(t("chat.explain_hint"))
                .clicked()
            {
                explain_now = true;
            }

            // Prompts library: opens a manager window (save / insert / delete).
            if ui
                .button(t("chat.prompts"))
                .on_hover_text(t("chat.prompts_hint"))
                .clicked()
            {
                self.chat.prompts_window_open = !self.chat.prompts_window_open;
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let resp = ui.add_enabled(
                    !running,
                    egui::TextEdit::multiline(&mut self.chat.input)
                        .id(input_id)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text(t("chat.input_hint")),
                );
                if self.chat.focus_input {
                    resp.request_focus();
                    self.chat.focus_input = false;
                }
                // Enter sends; Shift+Enter inserts a newline. While the mention
                // popup is open Enter was consumed above to accept a suggestion,
                // so it never sends here.
                if !popup_active
                    && resp.has_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
                    && ready
                    && !running
                {
                    send_now = true;
                }
                input_resp = Some(resp);
            });
        });
        ui.add_space(4.0);

        // --- @-mention autocomplete popup (visual + click) --------------
        let resp = input_resp.expect("chat input always renders");
        if popup_active {
            let popup_id = ui.make_persistent_id("octa_chat_mention_popup");
            egui::Popup::from_response(&resp)
                .id(popup_id)
                .open(self.chat.ac_visible)
                .align(egui::RectAlign::TOP_START)
                .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
                .show(|ui| {
                    ui.set_min_width(200.0);
                    let strong = if ui.visuals().dark_mode {
                        egui::Color32::WHITE
                    } else {
                        ui.visuals().strong_text_color()
                    };
                    for (idx, (disp, ins)) in filtered.iter().enumerate() {
                        let selected = idx == self.chat.ac_selected;
                        let label = if selected {
                            egui::RichText::new(disp).color(strong).strong()
                        } else {
                            egui::RichText::new(disp)
                        };
                        let r = ui.selectable_label(selected, label);
                        if r.clicked() {
                            apply = Some(ins.clone());
                        }
                        if r.hovered() {
                            self.chat.ac_selected = idx;
                        }
                    }
                });
        }

        // Apply the chosen mention: replace the "@partial" token with the
        // insert text (tab handle keeps its '@', a column name drops it) plus a
        // trailing space, then move the caret past it.
        if let Some(ins) = apply {
            let end = at_start + at_token_len;
            if end <= self.chat.input.len() {
                let mut piece = ins;
                piece.push(' ');
                self.chat.input.replace_range(at_start..end, &piece);
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), input_id) {
                    let new_char_idx = self.chat.input[..at_start + piece.len()].chars().count();
                    let cc = egui::text::CCursor::new(new_char_idx);
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(cc)));
                    state.store(ui.ctx(), input_id);
                }
                resp.request_focus();
            }
            self.chat.ac_visible = false;
        }

        if send_now && !self.chat.input.trim().is_empty() {
            let ctx = ui.ctx().clone();
            self.send_chat_message(&ctx);
        }
        if explain_now {
            let ctx = ui.ctx().clone();
            self.explain_active_file(&ctx);
        }
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
