//! Z.ai (GLM).
//!
//! Read on docs.z.ai on 2026-11-24: `max_tokens`, no `stream_options` in the
//! schema, and the reasoning goes back with the tool results.

use super::openai_compat::Vendor;

pub const VENDOR: Vendor = Vendor {
    name: "zai",
    token_field: "max_tokens",
    stream_usage: false,
    reasoning_field: Some("reasoning_content"),
    short_ids: false,
};
