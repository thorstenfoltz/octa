//! OpenRouter.
//!
//! Read on openrouter.ai/docs on 2026-11-24: the models behind it are many
//! vendors', so what has to be sent back comes as `reasoning_details`, which
//! the gateway translates.

use super::openai_compat::Vendor;

pub const VENDOR: Vendor = Vendor {
    name: "openrouter",
    token_field: "max_completion_tokens",
    stream_usage: true,
    reasoning_field: Some("reasoning_details"),
    short_ids: false,
};
