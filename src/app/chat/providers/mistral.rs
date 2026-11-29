//! Mistral.
//!
//! Read on docs.mistral.ai on 2026-11-24: `max_tokens`, no `stream_options`
//! (the last chunk carries the token counts anyway), and an answer whose
//! `content` is a list of parts while the model reasons.

use super::openai_compat::Vendor;

pub const VENDOR: Vendor = Vendor {
    name: "mistral",
    token_field: "max_tokens",
    stream_usage: false,
    reasoning_field: None,
    short_ids: true,
};
