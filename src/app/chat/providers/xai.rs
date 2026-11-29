//! xAI (Grok).
//!
//! xAI calls chat completions its legacy endpoint and names no end date
//! (docs.x.ai, read on 2026-11-24).

use super::openai_compat::Vendor;

// ponytail: kept on chat completions, which shares this driver. If xAI ends
// it, its Responses endpoint speaks what `openai_responses.rs` speaks.
pub const VENDOR: Vendor = Vendor {
    name: "xai",
    token_field: "max_completion_tokens",
    stream_usage: true,
    reasoning_field: None,
    short_ids: false,
};
