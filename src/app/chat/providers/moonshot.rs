//! Moonshot AI (Kimi).
//!
//! Read on platform.kimi.ai/docs on 2026-11-24: the assistant message goes
//! back whole, `reasoning_content` included, and the K3 models refuse any
//! `temperature`, so a Kimi profile leaves that field empty.

use super::openai_compat::Vendor;

pub const VENDOR: Vendor = Vendor {
    name: "moonshot",
    token_field: "max_completion_tokens",
    stream_usage: true,
    reasoning_field: Some("reasoning_content"),
    short_ids: false,
};
