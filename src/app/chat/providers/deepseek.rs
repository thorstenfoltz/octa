//! DeepSeek.
//!
//! Read on api-docs.deepseek.com on 2026-11-24: thinking is on by default, and
//! a conversation with tools has to carry `reasoning_content` back or the API
//! answers 400.

use super::openai_compat::Vendor;

// ponytail: turns another provider answered have no reasoning to send back.
// Whether DeepSeek takes such a conversation was never tried.
pub const VENDOR: Vendor = Vendor {
    name: "deepseek",
    token_field: "max_tokens",
    stream_usage: true,
    reasoning_field: Some("reasoning_content"),
    short_ids: false,
};
