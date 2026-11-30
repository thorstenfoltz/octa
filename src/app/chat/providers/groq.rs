//! Groq.
//!
//! Read on console.groq.com/docs on 2026-11-24. `max_tokens` is deprecated
//! there.

use super::openai_compat::Vendor;

pub const VENDOR: Vendor = Vendor {
    name: "groq",
    token_field: "max_completion_tokens",
    stream_usage: true,
    reasoning_field: None,
    short_ids: false,
};
