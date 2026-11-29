//! Adapter for every endpoint that speaks OpenAI's chat completions dialect:
//! the vendors with an entry of their own, one file each with what differs,
//! and any other server by a user-supplied base URL (LM Studio, vLLM, a
//! company gateway). Reuses the streaming driver in `openai.rs`.

use std::sync::atomic::AtomicBool;

use crate::app::chat::types::{ChatEvent, Message, ToolDef};

use super::openai::run_openai;
use super::{ChatProvider, ProviderConfig};

/// Where one vendor's reading of the dialect differs from the next one's.
#[derive(Clone, Copy, Debug)]
pub struct Vendor {
    /// Names the vendor in errors, and tags what has to be sent back to it.
    pub name: &'static str,
    /// The request field that caps the answer.
    pub token_field: &'static str,
    /// Ask for token counts in the stream. Left out where the vendor does not
    /// document the field, since some refuse a request with a field they do
    /// not know.
    pub stream_usage: bool,
    /// The field of an answer holding the model's reasoning, where the vendor
    /// wants it sent back with the conversation. DeepSeek refuses the round
    /// after a tool call without it.
    pub reasoning_field: Option<&'static str>,
    /// Tool call ids are nine letters or digits. Ids another provider handed
    /// out earlier in the conversation are made to fit.
    pub short_ids: bool,
}

/// Any server behind a base URL the user typed.
pub const ANY: Vendor = Vendor {
    name: "openai_compat",
    token_field: "max_tokens",
    stream_usage: true,
    reasoning_field: None,
    short_ids: false,
};

pub struct OpenAiCompat(pub Vendor);

impl ChatProvider for OpenAiCompat {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn stream_turn(
        &self,
        cfg: &ProviderConfig,
        system: &str,
        messages: &[Message],
        tools: &[ToolDef],
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(ChatEvent),
    ) -> Result<(), String> {
        let base = cfg
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                "no base URL set for the OpenAI-compatible provider - set it in chat settings"
                    .to_string()
            })?;
        let endpoint = join_url(base, "chat/completions");
        // Many local servers (LM Studio, vLLM) ignore the key; send it anyway
        // so hosted gateways authenticate.
        let headers = [("authorization", format!("Bearer {}", cfg.api_key))];
        run_openai(
            super::openai::OpenAiRequest {
                endpoint: &endpoint,
                headers: &headers,
                cfg,
                system,
                messages,
                tools,
                vendor: &self.0,
            },
            cancel,
            sink,
        )
    }
}

/// Join a base URL and a path, tolerating a trailing slash and an already
/// `/v1`-suffixed base.
fn join_url(base: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    format!("{base}/{path}")
}

#[cfg(test)]
#[path = "openai_compat_tests.rs"]
mod tests;
