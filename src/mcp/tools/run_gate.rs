//! The Assistant asks before it starts a run over several places (the
//! Database overview, a search, the personal data map). The tool's
//! worker posts the run's summary and waits; `app/dialogs/run_confirm.rs`
//! shows it with Start and Cancel. Every run asks, every time. Chat only:
//! over MCP the caller confirms with `confirm: true`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How often a waiting run looks for the answer or Stop.
/// ponytail: polling as `consent.rs` does; a condvar if 50 ms ever shows.
const POLL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunQuestion {
    /// The run's summary, as the Before-running window shows it.
    pub lines: Vec<String>,
}

#[derive(Default)]
struct Book {
    pending: Option<RunQuestion>,
    answer: Option<bool>,
    closed: bool,
}

/// One chat's open question, shared by the window and the turn's worker. A
/// tool call runs one at a time in a turn, so there is never a second.
#[derive(Clone, Default)]
pub struct RunBook {
    book: Arc<Mutex<Book>>,
}

impl RunBook {
    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The question to show, if one is open.
    pub fn pending(&self) -> Option<RunQuestion> {
        self.lock().pending.clone()
    }

    /// Start (`true`) or Cancel. Closes the question at once.
    pub fn answer(&self, start: bool) {
        let mut b = self.lock();
        if b.pending.take().is_some() {
            b.answer = Some(start);
        }
    }

    /// The chat was left: a question open now ends as refused, and no later
    /// run of that turn starts.
    pub fn close(&self) {
        let mut b = self.lock();
        b.closed = true;
        b.pending = None;
        b.answer = None;
    }
}

#[derive(Clone)]
pub struct RunGate {
    book: RunBook,
    cancel: Arc<AtomicBool>,
    /// Wakes the window, so the question shows without a mouse move.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl RunGate {
    pub fn new(book: RunBook, cancel: Arc<AtomicBool>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { book, cancel, wake }
    }

    /// The turn's Stop, which the run itself checks between places.
    pub fn cancel(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    /// Show `lines` with Start and Cancel and wait. `Ok(true)` is Start;
    /// an error when the chat was left or the turn stopped.
    pub fn ask(&self, lines: Vec<String>) -> anyhow::Result<bool> {
        let stopped = || anyhow::anyhow!("The user stopped the turn, so nothing was run.");
        let left = || anyhow::anyhow!("The chat this was asked in was closed, so nothing was run.");
        {
            let mut b = self.book.lock();
            if b.closed {
                return Err(left());
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            b.answer = None;
            b.pending = Some(RunQuestion { lines });
        }
        (self.wake)();
        loop {
            {
                let mut b = self.book.lock();
                if b.closed {
                    return Err(left());
                }
                if self.cancel.load(Ordering::Relaxed) {
                    b.pending = None;
                    b.answer = None;
                    drop(b);
                    (self.wake)();
                    return Err(stopped());
                }
                if let Some(start) = b.answer.take() {
                    return Ok(start);
                }
            }
            std::thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
#[path = "run_gate_tests.rs"]
mod tests;
