//! The Assistant asks before it uses a saved connection. Every tool reaches a
//! database, cloud or API connection through a lookup on `ToolContext`, and
//! each lookup calls [`ConsentGate::check`]: through at once when the user
//! unticked the connection's box in Settings or allowed it in this chat,
//! otherwise the turn's worker waits for the answer in a window
//! (`app/dialogs/assistant_consent.rs`). Chat only; the MCP server and the
//! CLI have no gate.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use octa::ui::settings::ConsentKind;

/// How often a waiting call looks for the answer or Cancel.
/// ponytail: polling; a condvar if 50 ms ever shows.
const POLL: Duration = Duration::from_millis(50);

/// The connection a call wants, as the question names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentTarget {
    pub kind: ConsentKind,
    /// The connection's id, which Settings and the chat's answers key on.
    pub id: String,
    pub name: String,
    /// Where it points: engine and host or file, bucket, base address.
    pub detail: String,
}

impl ConsentTarget {
    pub fn database(c: &octa::db::DbConnection) -> Self {
        let place = if c.host.is_empty() {
            &c.database
        } else {
            &c.host
        };
        Self {
            kind: ConsentKind::Database,
            id: c.id.clone(),
            name: c.name.clone(),
            detail: format!("{}, {place}", c.engine.label()),
        }
    }

    pub fn cloud(c: &octa::cloud::CloudConnection) -> Self {
        let prefix = c.prefix.as_deref().unwrap_or_default();
        let place = format!("{}://{}/{prefix}", c.kind.scheme(), c.bucket);
        Self {
            kind: ConsentKind::Cloud,
            id: c.id.clone(),
            name: c.name.clone(),
            detail: place.trim_end_matches('/').to_string(),
        }
    }

    pub fn api(c: &octa::api::ApiConnection) -> Self {
        Self {
            kind: ConsentKind::Api,
            id: c.id.clone(),
            name: c.name.clone(),
            detail: c.base_url.clone(),
        }
    }

    pub fn key(&self) -> String {
        self.kind.key(&self.id)
    }
}

/// A question waiting for the user: the connection and the call that wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentRequest {
    pub target: ConsentTarget,
    pub tool: String,
    /// The call's arguments, pretty JSON.
    pub arguments: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentAnswer {
    Allow,
    Refuse,
}

#[derive(Default)]
struct Book {
    allowed: HashSet<String>,
    pending: Option<ConsentRequest>,
    answer: Option<ConsentAnswer>,
    /// The tool call being run, for the next question.
    call: (String, String),
    /// The chat was left: see [`ConsentBook::close`].
    closed: bool,
}

/// One chat's answers and its open question, shared by the window and the
/// turn's worker. A new chat gets a new one, so nothing carries over, and it
/// is never written to disk.
#[derive(Clone, Default)]
pub struct ConsentBook {
    book: Arc<Mutex<Book>>,
    /// Held while a question is open: one at a time.
    asking: Arc<Mutex<()>>,
}

impl ConsentBook {
    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The question to show, if one is open.
    pub fn pending(&self) -> Option<ConsentRequest> {
        self.lock().pending.clone()
    }

    /// The user's answer to the open question. Closes it at once, so the
    /// window does not show it for another frame.
    pub fn answer(&self, answer: ConsentAnswer) {
        let mut b = self.lock();
        if b.pending.take().is_some() {
            b.answer = Some(answer);
        }
    }

    /// The chat was left; its turn may finish but uses no connection from now
    /// on. A question open at this moment ends as refused.
    pub fn close(&self) {
        let mut b = self.lock();
        b.closed = true;
        b.pending = None;
        b.answer = None;
    }

    fn is_closed(&self) -> bool {
        self.lock().closed
    }

    pub fn is_allowed(&self, key: &str) -> bool {
        self.lock().allowed.contains(key)
    }
}

fn closed_text(name: &str) -> String {
    format!("The chat this was asked in was closed, so the connection '{name}' was not used.")
}

/// The turn's door: every lookup of a saved connection calls [`Self::check`].
#[derive(Clone)]
pub struct ConsentGate {
    book: ConsentBook,
    /// Keys whose box the user unticked in Settings.
    free: Arc<HashSet<String>>,
    cancel: Arc<AtomicBool>,
    /// Wakes the window, so the question shows without a mouse move.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl ConsentGate {
    pub fn new(
        book: ConsentBook,
        free: impl IntoIterator<Item = String>,
        cancel: Arc<AtomicBool>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            book,
            free: Arc::new(free.into_iter().collect()),
            cancel,
            wake,
        }
    }

    /// Error when the chat was left or the turn stopped; posts nothing.
    fn refuse_if_left(&self, name: &str) -> anyhow::Result<()> {
        if self.book.is_closed() {
            anyhow::bail!(closed_text(name));
        }
        if self.cancel.load(Ordering::Relaxed) {
            anyhow::bail!("The user stopped the turn.");
        }
        Ok(())
    }

    /// The tool call about to run, which the question shows.
    pub fn set_call(&self, tool: &str, arguments: &str) {
        self.book.lock().call = (tool.to_string(), arguments.to_string());
    }

    /// `Ok` when `target` may be used now; otherwise asks and waits for the
    /// answer or the turn's Cancel.
    pub fn check(&self, target: ConsentTarget) -> anyhow::Result<()> {
        let key = target.key();
        if self.free.contains(&key) || self.book.is_allowed(&key) {
            return Ok(());
        }
        let name = target.name.clone();
        self.refuse_if_left(&name)?;
        let _one = self.book.asking.lock().unwrap_or_else(|p| p.into_inner());
        // Whoever waited for the lock may find the connection allowed, or the
        // turn stopped or the chat left meanwhile.
        if self.book.is_allowed(&key) {
            return Ok(());
        }
        self.refuse_if_left(&name)?;
        {
            let mut b = self.book.lock();
            let (tool, arguments) = b.call.clone();
            b.answer = None;
            b.pending = Some(ConsentRequest {
                target,
                tool,
                arguments,
            });
        }
        (self.wake)();
        loop {
            {
                let mut b = self.book.lock();
                if b.closed {
                    anyhow::bail!(closed_text(&name));
                }
                if self.cancel.load(Ordering::Relaxed) {
                    b.pending = None;
                    b.answer = None;
                    drop(b);
                    (self.wake)();
                    anyhow::bail!("The user stopped the turn.");
                }
                match b.answer.take() {
                    Some(ConsentAnswer::Allow) => {
                        b.allowed.insert(key);
                        return Ok(());
                    }
                    Some(ConsentAnswer::Refuse) => anyhow::bail!(
                        "The user did not allow the Assistant to use the connection '{name}'. \
                         Do not try it again unless the user asks."
                    ),
                    None => {}
                }
            }
            std::thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
#[path = "consent_tests.rs"]
mod tests;
