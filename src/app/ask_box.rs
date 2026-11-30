//! What the SQL panel's and the search bar's Ask have in common: who answers,
//! when the answer is in, and the line under the box.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;

use octa::i18n::t;
use octa::ui::settings::ChatProviderKind;
use octa::ui::settings::chat_profiles::{ChatModelProfile, max_tokens_for};

use crate::app::chat::providers::{self, ProviderConfig};
use crate::app::state::{AskNote, AskRun, AskSlot, OctaApp};

impl AskRun {
    pub(crate) fn start(who: &str) -> Self {
        AskRun {
            who: who.to_string(),
            started: Instant::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            reading: Arc::new(AtomicBool::new(false)),
        }
    }

    /// How long it took, for the line under the box.
    pub(crate) fn seconds(&self) -> String {
        format!("{:.1} s", self.started.elapsed().as_secs_f32())
    }
}

/// The answer in `slot`, once there is one. A worker that ended without
/// writing any panicked, and waiting for it would block Ask for good.
pub(crate) fn take_answer<T>(slot: &AskSlot<T>) -> Option<Result<T, String>> {
    // Asked before the slot is read: a worker gone by now has written
    // whatever it was going to write.
    let gone = Arc::strong_count(slot) == 1;
    let answer = slot.lock().unwrap_or_else(|p| p.into_inner()).take();
    match answer {
        None if gone => Some(Err(t("errs.ask_stopped"))),
        other => other,
    }
}

/// Run `f` on a thread of its own and wait no longer than `limit` for it.
/// `None` when it was not done by then. What it was doing goes on unwatched.
pub(crate) fn within<T: Send + 'static>(
    limit: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit).ok()
}

impl OctaApp {
    /// The profile a box asks, and the request settings it stands for. The
    /// error is what the box shows.
    pub(crate) fn ask_profile(
        &self,
        id: &str,
    ) -> Result<(ChatModelProfile, ProviderConfig), String> {
        let profile = self
            .settings
            .chat_profiles
            .iter()
            .find(|p| p.id == id)
            .or_else(|| self.settings.chat_profiles.first())
            .cloned()
            .ok_or_else(|| t("sql.ask_needs_profile"))?;
        // Only a kind that needs a key has one to look up.
        let api_key = if profile.kind.needs_api_key() {
            crate::app::chat_panel::profile_api_key(&profile, &self.settings)
                .ok_or_else(|| t("chat.no_key_hint"))?
        } else {
            String::new()
        };
        let fallback_url = match profile.kind {
            ChatProviderKind::Ollama => self.settings.chat_ollama_url.clone(),
            _ => self.settings.chat_base_url.clone(),
        };
        let max_tokens = max_tokens_for(&profile, &self.settings);
        let cfg = providers::config_for_profile(&profile, &fallback_url, api_key, max_tokens);
        Ok((profile, cfg))
    }

    /// The Ask boxes spend tokens like the Assistant does, and the meter is
    /// the session's.
    pub(crate) fn ask_meter(&self) -> impl Fn((u32, u32)) + Send + 'static {
        let session = Arc::clone(&self.chat.session);
        move |usage| {
            if let Ok(mut s) = session.lock() {
                s.input_tokens = s.input_tokens.saturating_add(usage.0);
                s.output_tokens = s.output_tokens.saturating_add(usage.1);
            }
        }
    }
}

/// A question under way, as the line shows it.
#[derive(Clone)]
pub(crate) struct AskRunning {
    pub(crate) who: String,
    pub(crate) started: Instant,
    pub(crate) reading: bool,
}

impl From<&AskRun> for AskRunning {
    fn from(run: &AskRun) -> Self {
        AskRunning {
            who: run.who.clone(),
            started: run.started,
            reading: run.reading.load(Ordering::Relaxed),
        }
    }
}

/// What was clicked on the line.
#[derive(Default)]
pub(crate) struct AskLine {
    pub(crate) cancel: bool,
    pub(crate) undo: bool,
}

/// The line under an Ask box: what is going on while a question is out, with
/// Cancel, and what became of it afterwards. Draws nothing when there is
/// nothing to say. `can_undo` is whether the editor still holds the answer.
pub(crate) fn line(
    ui: &mut egui::Ui,
    running: Option<&AskRunning>,
    note: Option<&AskNote>,
    can_undo: bool,
) -> AskLine {
    let mut out = AskLine::default();
    if let Some(run) = running {
        octa::ui::control_row::control_row(ui, |ui| {
            ui.add(egui::Spinner::new().size(14.0));
            let what = if run.reading {
                t("sql.ask_reading")
            } else {
                t("sql.ask_working").replace("{who}", &run.who)
            };
            let secs = run.started.elapsed().as_secs();
            ui.label(format!("{what} {}:{:02}", secs / 60, secs % 60));
            out.cancel = ui
                .button(t("common.cancel"))
                .on_hover_text(t("sql.ask_cancel_hint"))
                .clicked();
        });
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    } else if let Some(note) = note {
        octa::ui::control_row::control_row(ui, |ui| {
            let colour = if note.failed {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().weak_text_color()
            };
            octa::ui::message::selectable_message_sized(ui, colour, &note.text, Some(12.0));
            if note.undo.is_some() {
                out.undo = ui
                    .add_enabled(can_undo, egui::Button::new(t("sql.ask_undo")))
                    .on_hover_text(t("sql.ask_undo_hint"))
                    .on_disabled_hover_text(t("sql.ask_undo_gone"))
                    .clicked();
            }
        });
    }
    out
}
