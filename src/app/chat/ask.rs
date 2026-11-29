//! What both Ask boxes share: the one request, and what the prompt says about
//! the columns.
//!
//! One request and one reply (plus one correction, where the box asks for
//! it), no tools, no agent loop: a text box must never become an autonomous
//! session.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

use octa::data::{CellValue, ColumnInfo, DataTable};

use super::providers::{ChatProvider, ProviderConfig};
use super::types::{ChatEvent, Message, StopReason};

/// How many example values of a column go into the prompt, out of how many
/// rows, and how long one may be.
const SAMPLE_VALUES: usize = 5;
const SAMPLE_ROWS: usize = 1000;
const SAMPLE_CHARS: usize = 40;

/// Who is asked.
pub struct Asker<'a> {
    pub provider: &'a dyn ChatProvider,
    pub cfg: &'a ProviderConfig,
    pub cancel: &'a AtomicBool,
}

impl Asker<'_> {
    /// Send `messages` and wait for the whole reply. Blocking: callers run it
    /// on a worker thread, like every other network call in the app.
    ///
    /// `usage` accumulates what the provider says this request cost. It is an
    /// out-parameter rather than part of the return value because the tokens
    /// are spent whether or not the reply can be used, and the session meter
    /// must not under-report a question that failed.
    pub fn send(
        &self,
        system: &str,
        messages: &[Message],
        usage: &mut (u32, u32),
    ) -> Result<String, String> {
        let mut reply = String::new();
        let mut failed = None;
        let mut stop = StopReason::EndTurn;
        self.provider.stream_turn(
            self.cfg,
            system,
            messages,
            &[],
            self.cancel,
            &mut |ev| match ev {
                ChatEvent::TextDelta(chunk) => reply.push_str(&chunk),
                ChatEvent::Usage {
                    input_tokens,
                    output_tokens,
                } => {
                    usage.0 = usage.0.saturating_add(input_tokens);
                    usage.1 = usage.1.saturating_add(output_tokens);
                }
                ChatEvent::Done { stop_reason } => stop = stop_reason,
                ChatEvent::Error(e) => failed = Some(e),
                _ => {}
            },
        )?;
        if let Some(e) = failed {
            return Err(e);
        }
        // Half a query reads like a whole one.
        if stop == StopReason::MaxTokens {
            return Err(octa::i18n::t("errs.ask_cut_off"));
        }
        if reply.trim().is_empty() {
            return Err(octa::i18n::t("errs.ask_nothing"));
        }
        Ok(reply)
    }
}

/// The columns as prompt lines, each with its example values when there are
/// any (`samples` is empty while Settings sends none).
pub fn column_lines(columns: &[ColumnInfo], samples: &[Vec<String>]) -> String {
    columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let examples = samples.get(i).map(Vec::as_slice).unwrap_or(&[]);
            if examples.is_empty() {
                return format!("- {} ({})", c.name, c.data_type);
            }
            let list = examples
                .iter()
                .map(|v| serde_json::Value::from(v.as_str()).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            format!("- {} ({}), for example {list}", c.name, c.data_type)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A few different values of every column of `table`, from the rows already
/// loaded, so a question about Germany can become `country = 'DE'`. Only
/// called while Settings allows values to be sent. Binary and nested cells
/// are left out.
pub fn sample_values(table: &DataTable) -> Vec<Vec<String>> {
    (0..table.col_count())
        .map(|col| {
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for row in 0..table.row_count().min(SAMPLE_ROWS) {
                let text = match table.get(row, col) {
                    None | Some(CellValue::Null | CellValue::Binary(_) | CellValue::Nested(_)) => {
                        continue;
                    }
                    Some(value) => value.to_string(),
                };
                let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let short: String = flat.chars().take(SAMPLE_CHARS).collect();
                if !short.is_empty() && seen.insert(short.clone()) {
                    out.push(short);
                    if out.len() == SAMPLE_VALUES {
                        break;
                    }
                }
            }
            out
        })
        .collect()
}

/// Today, for "last month" and the like.
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
#[path = "ask_tests.rs"]
mod tests;
