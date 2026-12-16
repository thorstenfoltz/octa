//! Chat session lifecycle: load/new/persist/autosave/export and the agent-turn kickoff (send_chat_message). Split out of chat_panel/mod.rs.

use eframe::egui;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use octa::i18n::t;

use crate::app::chat::providers::{self, make_provider};
use crate::app::chat::session::ChatSessionState;
use crate::app::chat::{agent, build_system_prompt, persist, tools};
use crate::app::state::OctaApp;
use crate::ui::settings::{ChatProviderKind, chat_profiles};
use octa::ui::status_bar::format_number;

use super::profile_api_key;
use super::writing_ui;

impl OctaApp {
    /// The gate of a turn: the chat's book, the boxes unticked in Settings,
    /// the turn's Cancel, and a wake-up for the question window.
    pub(crate) fn consent_gate(
        &self,
        cancel: Arc<AtomicBool>,
        ctx: &egui::Context,
    ) -> crate::mcp::tools::consent::ConsentGate {
        let ctx = ctx.clone();
        crate::mcp::tools::consent::ConsentGate::new(
            self.chat.consent.clone(),
            self.settings.assistant_without_asking.iter().cloned(),
            cancel,
            Arc::new(move || ctx.request_repaint()),
        )
    }

    /// The turn's "Start this run?" door, with the same Stop and wake-up.
    pub(crate) fn run_gate(
        &self,
        cancel: Arc<AtomicBool>,
        ctx: &egui::Context,
    ) -> crate::mcp::tools::run_gate::RunGate {
        let ctx = ctx.clone();
        crate::mcp::tools::run_gate::RunGate::new(
            self.chat.run_book.clone(),
            cancel,
            Arc::new(move || ctx.request_repaint()),
        )
    }

    /// A new chat starts with no answers. A turn still running in the chat
    /// being left may finish but gets no connection: its book is closed.
    pub(crate) fn reset_consent(&mut self) {
        self.chat.consent.close();
        self.chat.consent = Default::default();
        self.chat.run_book.close();
        self.chat.run_book = Default::default();
    }

    /// Replace the live session with a saved one, persisting the current first.
    pub(crate) fn load_chat_session(&mut self, id: &str) {
        self.reset_consent();
        self.persist_current_session();
        match persist::load(id) {
            Ok(saved) => {
                let mut s = ChatSessionState::new(saved.provider, saved.model);
                s.id = saved.id;
                s.title = saved.title;
                s.title_pinned = true;
                s.messages = saved.messages;
                self.chat.last_saved_len = s.messages.len();
                self.chat.session = Arc::new(Mutex::new(s));
                self.drop_writing_offer();
            }
            Err(e) => eprintln!("octa: failed to load chat session: {e}"),
        }
    }

    /// Start a fresh session, persisting the previous one if it had content.
    pub(crate) fn new_chat_session(&mut self) {
        self.reset_consent();
        self.persist_current_session();
        let profile = chat_profiles::active_profile(&self.settings);
        self.chat.session = Arc::new(Mutex::new(ChatSessionState::new(
            profile.kind.id(),
            profile.model,
        )));
        self.chat.last_saved_len = 0;
        self.chat.focus_input = true;
        // A plan belongs to the conversation that proposed it, and it is not
        // persisted, so it cannot outlive the session (see `chat::plan`).
        self.chat.plan_offer = false;
        self.drop_writing_offer();
    }

    /// Save the current session to disk if it has any messages.
    pub(crate) fn persist_current_session(&self) {
        let guard = self.chat.session.lock().unwrap();
        if guard.messages.is_empty() {
            return;
        }
        let snap = persist::snapshot(&guard);
        if let Err(e) = persist::save(&snap) {
            eprintln!("octa: failed to save chat session: {e}");
        }
    }

    /// Persist the session once per completed turn (debounced on message
    /// count, and only while no turn is in flight).
    pub(crate) fn autosave_chat_session(&mut self) {
        let (len, running, snap) = {
            let guard = self.chat.session.lock().unwrap();
            let running = guard.is_running();
            let len = guard.messages.len();
            let snap = if !running && len > 0 && len != self.chat.last_saved_len {
                Some(persist::snapshot(&guard))
            } else {
                None
            };
            (len, running, snap)
        };
        if let Some(snap) = snap {
            if let Err(e) = persist::save(&snap) {
                eprintln!("octa: failed to save chat session: {e}");
            }
            self.chat.last_saved_len = len;
        }
        let _ = running;
    }

    /// Plain-text transcript of the current session (speaker-labelled), for the
    /// header's Copy-conversation button.
    pub(crate) fn conversation_text(&self) -> String {
        use crate::app::chat::types::{ContentBlock, Role};
        let guard = self.chat.session.lock().unwrap();
        let mut out = String::new();
        for msg in &guard.messages {
            for block in &msg.blocks {
                if let ContentBlock::Text { text } = block
                    && !text.trim().is_empty()
                {
                    let who = match msg.role {
                        Role::Assistant => t("chat.assistant"),
                        _ => t("chat.you"),
                    };
                    out.push_str(&who);
                    out.push_str(":\n");
                    out.push_str(text);
                    out.push_str("\n\n");
                }
            }
        }
        out
    }

    /// Save the active session as Markdown (.md) or JSON (.json). The picked
    /// file extension selects the format.
    pub(crate) fn export_chat_session(&mut self) {
        use crate::app::chat::{export, persist};
        let (saved, trace) = {
            let guard = self.chat.session.lock().unwrap();
            if guard.messages.is_empty() {
                self.status_message = Some((t("chat.export_empty"), std::time::Instant::now()));
                return;
            }
            let trace = if self.settings.chat_export_trace {
                guard.trace.clone()
            } else {
                Vec::new()
            };
            (persist::snapshot(&guard), trace)
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Markdown", &["md"])
            .add_filter("JSON", &["json"])
            .set_file_name("chat-export.md")
            .save_file()
        else {
            return;
        };
        let is_json = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("json"))
            .unwrap_or(false);
        let content = if is_json {
            export::to_json(&saved, &trace)
        } else {
            export::to_markdown(&saved, export::EXPORT_RESULT_CAP_BYTES)
                + &export::trace_to_markdown(&trace)
        };
        match std::fs::write(&path, content) {
            Ok(()) => {
                self.status_message = Some((
                    format!("{}: {}", t("chat.export_done"), path.display()),
                    std::time::Instant::now(),
                ));
            }
            Err(e) => {
                self.status_message = Some((
                    octa::i18n::t("msg.export_failed").replace("{error}", &e.to_string()),
                    std::time::Instant::now(),
                ));
            }
        }
    }

    /// Whether a turn may write: its profile allows it, the turn runs tools at
    /// all, and Read-only mode (F8) is off, which overrides every profile.
    pub(crate) fn assistant_may_write(
        &self,
        profile: &octa::ui::settings::chat_profiles::ChatModelProfile,
        mode: super::ChatTurnMode,
    ) -> bool {
        profile.allow_writes && mode.runs_tools() && !self.readonly_mode
    }

    /// The active tab's file name and text, when it holds text writing mode
    /// can work on.
    pub(crate) fn writing_target(&self) -> Option<(String, String)> {
        let tab = self.tabs.get(self.active_tab)?;
        let text = tab.raw_content.clone()?;
        let name = tab
            .table
            .source_path
            .as_ref()
            .and_then(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| tab.title_display());
        Some((name, text))
    }

    /// Why a proposed text may not go into the editor right now, as a
    /// `greyed.*` key, or `None` when it may. Read-only mode overrides every
    /// profile, as it does for the tools.
    pub(crate) fn writing_blocked(&self) -> Option<&'static str> {
        let profile = octa::ui::settings::chat_profiles::active_profile(&self.settings);
        (self.readonly_mode || !profile.allow_writes).then_some("greyed.writing_no_writes")
    }

    /// The label and tooltip beside the profile picker: what the next message
    /// may do, by the check that message will run under.
    pub(crate) fn writes_status_keys(&self) -> (&'static str, &'static str) {
        let profile = octa::ui::settings::chat_profiles::active_profile(&self.settings);
        // Writing mode runs no tools, yet it may change the open text: its
        // answer is whether a proposal may go into the editor.
        let may = if self.chat.mode.is_writing() {
            self.writing_blocked().is_none()
        } else {
            self.assistant_may_write(&profile, self.chat.mode)
        };
        if may {
            ("chat.writes_on", "chat.writes_on_hint")
        } else {
            ("chat.writes_off", "chat.writes_off_hint")
        }
    }

    /// Read-only mode was just switched on. A reply already running keeps the
    /// permission it started with, so one that may write is stopped here, before
    /// its next tool call. A tool already running finishes.
    pub(crate) fn stop_reply_that_may_write(&mut self) {
        let may_write =
            octa::ui::settings::chat_profiles::active_profile(&self.settings).allow_writes;
        let running = self
            .chat
            .session
            .lock()
            .unwrap()
            .running
            .load(std::sync::atomic::Ordering::Relaxed);
        if may_write && running {
            self.cancel_chat();
        }
    }

    pub(crate) fn cancel_chat(&mut self) {
        let mut guard = self.chat.session.lock().unwrap();
        // Signal the worker to stop, and make the UI responsive immediately:
        // re-enable input and drop the live spinner. The worker exits at its
        // next cancel check (between SSE lines / tool calls) without committing
        // a partial turn - run_turn checks `cancel` before committing.
        guard
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        guard
            .running
            .store(false, std::sync::atomic::Ordering::Relaxed);
        guard.streaming = None;
    }

    /// Build the tool context, system prompt, provider config, push the user
    /// message, and spawn the worker turn.
    /// The header's usage meter and its hover text: tokens this session,
    /// input and output, plus the generation speed when the provider reports
    /// one. The hover explains the numbers and, once known, how fast the last
    /// prompt was read. `None` before the first turn reports anything, so an
    /// empty chat carries no chrome.
    pub(crate) fn usage_meter(&mut self) -> Option<(String, String)> {
        let (input_tokens, output_tokens, speed, prompt_read) = {
            let s = self.chat.session.lock().unwrap();
            (
                s.input_tokens,
                s.output_tokens,
                s.tokens_per_second,
                s.prompt_read,
            )
        };
        let mut hint = t("chat.usage_hint");
        if let Some((tokens, rate)) = prompt_read {
            hint.push_str("\n\n");
            hint.push_str(
                &t("chat.usage_read")
                    .replace("{n}", &format_number(tokens as usize))
                    .replace("{rate}", &format!("{rate:.0}")),
            );
        }
        let speed = speed.map(|s| t("chat.usage_speed").replace("{n}", &format!("{s:.1}")));
        if input_tokens == 0 && output_tokens == 0 {
            // Usage lands only when a turn ends; the live rate is all there
            // is during the first one.
            return speed.map(|s| (s, hint));
        }
        let mut meter = t("chat.usage")
            .replace("{in}", &format_number(input_tokens as usize))
            .replace("{out}", &format_number(output_tokens as usize));
        if let Some(speed) = speed {
            meter.push_str(", ");
            meter.push_str(&speed);
        }
        Some((meter, hint))
    }

    /// Ask the assistant to explain the active tab, as an ordinary chat turn.
    ///
    /// A fixed prompt in front of the context the panel already assembles: the
    /// system prompt lists the open tabs and the tools read them, so this adds
    /// no new plumbing, and the answer is a normal message the user can export
    /// or follow up on. Deliberately NOT the one-shot, tool-less path that
    /// "Ask" and "Ask SQL" use - explaining a file means looking at it.
    ///
    /// The input box is restored afterwards, so a half-written question is not
    /// eaten by pressing the button beside it.
    pub(crate) fn explain_active_file(&mut self, ctx: &egui::Context) {
        let tab = &self.tabs[self.active_tab];
        if tab.table.col_count() == 0 {
            return;
        }
        let label = tab
            .table
            .source_path
            .as_ref()
            .and_then(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| tab.title_display());
        let prompt = t("chat.explain_prompt").replace("{file}", &label);

        self.chat.visible = true;
        let draft = std::mem::replace(&mut self.chat.input, prompt);
        self.send_chat_message(ctx);
        // `send_chat_message` takes the input on success and leaves it alone
        // when it bails (no key), so either way the user's draft belongs back.
        self.chat.input = draft;
    }

    pub(crate) fn send_chat_message(&mut self, ctx: &egui::Context) {
        // Everything about the request comes from the active profile: provider,
        // model, temperature, thinking and its own limits where it sets them.
        let profile = chat_profiles::active_profile(&self.settings);
        let provider_kind = profile.kind;
        // Cloud providers need a key; Ollama runs locally and does not.
        let api_key = if provider_kind.needs_api_key() {
            match profile_api_key(&profile, &self.settings) {
                Some(k) => k,
                None => return,
            }
        } else {
            String::new()
        };
        let mode = self.chat.mode;
        // Writing mode works on the active tab's text. Without one there is
        // nothing to send, and the draft stays in the box.
        let writing = if mode.is_writing() {
            let Some((name, text)) = self.writing_target() else {
                self.status_message =
                    Some((t("greyed.writing_needs_text"), std::time::Instant::now()));
                return;
            };
            let tab = &self.tabs[self.active_tab];
            let selection = crate::view_modes::text_ops::selected_text(
                ctx,
                crate::view_modes::raw_text::raw_editor_id(tab.id),
                &text,
            );
            Some((tab.id, name, text, selection))
        } else {
            None
        };
        let prompt = std::mem::take(&mut self.chat.input);
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }

        // This one answer governs the whole chat surface: it gates the tool
        // list, the tool context, and the live-tab edit drain (the global Write
        // protection switch does not apply here, Read-only mode does).
        // Plan mode gates the whole turn, so nothing is allowed to run: no
        // tools go out, exactly as in "Just answer". The difference is the
        // prompt, and the Approve button the reply gets underneath it.
        let allow_writes = self.assistant_may_write(&profile, mode);
        // The context is still built in plain mode, because `TurnRequest` owns
        // one either way - but with no tools advertised nothing can reach it,
        // and `allow_writes` is forced off above so the edit drain stays shut.
        let mut tool_ctx = self.build_tool_context(allow_writes);
        // Only the core group plus the `enable_tools` menu go out now; the
        // model pulls in a group when it needs one (see `chat::tool_groups`).
        let disabled: std::collections::BTreeSet<String> =
            self.settings.chat_disabled_tools.iter().cloned().collect();
        // "Just answer": no tools at all, and a prompt that does not describe
        // capabilities this turn has not got. Also the cheapest request the
        // panel can make - the tool payload is most of a normal one.
        let tool_defs = if mode.runs_tools() {
            tools::initial_tool_defs(allow_writes, &disabled)
        } else {
            Vec::new()
        };
        let has_tool_menu = tool_defs.iter().any(|d| d.name == tools::ENABLE_TOOLS);
        let system = if let Some((_, name, text, selection)) = &writing {
            crate::app::chat::writing::build_system_prompt(name, text, selection.as_deref())
        } else if mode.is_plain() {
            crate::app::chat::build_plain_system_prompt()
        } else {
            build_system_prompt(
                &tool_ctx.open_tab_summaries(),
                allow_writes,
                has_tool_menu,
                mode.is_plan(),
                self.readonly_mode,
            )
        };

        // What this turn is actually shaped like. Plan mode is invisible from
        // the outside when it fails - a turn that quietly ran as Data mode
        // looks exactly like one that was never put in Plan mode - so the
        // facts that decide it go in the log.
        tracing::info!(
            mode = ?mode,
            profile_allow_writes = profile.allow_writes,
            allow_writes,
            tools = tool_defs.len(),
            "chat turn"
        );

        let fallback_base_url = match provider_kind {
            ChatProviderKind::Ollama => self.settings.chat_ollama_url.clone(),
            _ => self.settings.chat_base_url.clone(),
        };
        let cfg = providers::config_for_profile(
            &profile,
            &fallback_base_url,
            api_key,
            octa::ui::settings::chat_profiles::max_tokens_for(&profile, &self.settings),
        );
        let model = cfg.model.clone();
        let provider = make_provider(provider_kind);
        let max_iterations =
            octa::ui::settings::chat_profiles::max_tool_iterations_for(&profile, &self.settings);

        // Push the user message + install fresh per-turn flags under one lock.
        // New `Arc`s (not just `store(false)`) so a previous cancelled turn that
        // is still blocked on a network read can't resume into this session.
        let session = self.chat.session.clone();
        // Capture the session id for the (opt-in) tool-call audit log.
        let audit_session = if self.settings.chat_audit_log_enabled {
            Some(session.lock().unwrap().id.clone())
        } else {
            None
        };
        let cancel = Arc::new(AtomicBool::new(false));
        tool_ctx.consent = Some(self.consent_gate(cancel.clone(), ctx));
        tool_ctx.run_gate = Some(self.run_gate(cancel.clone(), ctx));
        let running = Arc::new(AtomicBool::new(true));
        {
            let mut guard = session.lock().unwrap();
            guard.error = None;
            guard.provider_id = provider_kind.id().to_string();
            guard.model = model;
            guard
                .messages
                .push(crate::app::chat::types::Message::user_text(prompt));
            guard.refresh_auto_title();
            guard.cancel = cancel.clone();
            guard.running = running.clone();
        }

        // A plan turn's reply is an offer, not work: the transcript puts
        // Approve / Discard under it.
        self.chat.plan_offer = mode.is_plan();
        // A writing turn's reply may hold a new version of the file. Remember
        // which tab and which text it was asked about, so the proposal is
        // never put over text that changed in the meantime.
        self.chat.writing_sent =
            writing.map(|(tab, _, base, _)| writing_ui::WritingSent { tab, base });

        agent::spawn_turn(
            session,
            agent::TurnRequest {
                provider,
                cfg,
                system,
                tools: tool_defs,
                allow_writes,
                disabled_tools: disabled,
                tool_ctx,
                max_iterations,
                cancel,
                running,
                audit_session,
            },
            ctx.clone(),
        );
        self.chat.focus_input = true;
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
