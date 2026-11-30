//! OpenAI adapter. OpenAI proper streams via the Responses API
//! (`openai_responses.rs`): gpt-5.x rejects `reasoning_effort` together with
//! function tools on Chat Completions. The Chat Completions wire helpers
//! below stay because every endpoint behind `openai_compat.rs` speaks them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Map, Value, json};

use crate::app::chat::types::{ChatEvent, ContentBlock, Message, Role, StopReason, ToolDef};

use super::openai_compat::Vendor;
use super::{ChatProvider, ProviderConfig, Reasoning, parse_reasoning, stream_sse};

pub struct OpenAi;

impl ChatProvider for OpenAi {
    fn name(&self) -> &'static str {
        "openai"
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
        super::openai_responses::run_responses(cfg, system, messages, tools, cancel, sink)
    }
}

/// One chat completion request: where it goes and what it carries.
///
/// `endpoint` and `system` are two `&str` among what used to be a nine-argument
/// positional list, which is the shape where a call site can put the right
/// value in the wrong slot and still compile.
pub(crate) struct OpenAiRequest<'a> {
    pub endpoint: &'a str,
    pub headers: &'a [(&'a str, String)],
    pub cfg: &'a ProviderConfig,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolDef],
    pub vendor: &'a Vendor,
}

/// Shared streaming driver for the endpoints that speak this dialect.
pub(crate) fn run_openai(
    req: OpenAiRequest<'_>,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(ChatEvent),
) -> Result<(), String> {
    let body = build_body(req.cfg, req.system, req.messages, req.tools, req.vendor);
    let mut stream = Stream::new(req.vendor);
    stream_sse(req.endpoint, req.headers, &body, cancel, |data| {
        Ok(stream.event(data, sink))
    })?;
    if !cancel.load(Ordering::Relaxed) {
        stream.end(sink);
    }
    Ok(())
}

/// The answer as it streams in.
pub(crate) struct Stream<'a> {
    vendor: &'a Vendor,
    /// index -> (id, name, accumulated-args). Ordered so the final emit is
    /// deterministic.
    calls: BTreeMap<i64, ToolAccum>,
    /// The reasoning, where the vendor wants it back.
    reasoning: Reasoned,
    stop: Option<StopReason>,
    /// The latest counts. Some servers repeat running totals in every chunk,
    /// so they are passed on once, at the end.
    usage: Option<(u32, u32)>,
    failed: bool,
    /// The server said it is done.
    complete: bool,
}

#[derive(Default)]
struct Reasoned {
    text: String,
    details: Vec<Value>,
}

impl<'a> Stream<'a> {
    pub(crate) fn new(vendor: &'a Vendor) -> Self {
        Stream {
            vendor,
            calls: BTreeMap::new(),
            reasoning: Reasoned::default(),
            stop: None,
            usage: None,
            failed: false,
            complete: false,
        }
    }

    /// Take one event of the stream. True when there is nothing left to read.
    ///
    /// The reason it stopped is not the end: the token counts come in a chunk
    /// of their own after it. Stopping there left the meter at 0 for every
    /// OpenAI-compatible profile.
    pub(crate) fn event(&mut self, data: &str, sink: &mut dyn FnMut(ChatEvent)) -> bool {
        if data == "[DONE]" {
            self.complete = true;
            return true;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return false;
        };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let msg = err["message"]
                .as_str()
                .or_else(|| err.as_str())
                .unwrap_or("unknown error")
                .to_string();
            self.failed = true;
            sink(ChatEvent::Error(msg));
            return true;
        }
        if let Some(usage) = v.get("usage").filter(|u| !u.is_null()) {
            self.usage = Some((
                usage["prompt_tokens"].as_u64().unwrap_or(0) as u32,
                usage["completion_tokens"].as_u64().unwrap_or(0) as u32,
            ));
        }
        if let Some(choice) = v["choices"].get(0) {
            self.choice(choice, sink);
        }
        self.stop.is_some() && self.usage.is_some()
    }

    fn choice(&mut self, choice: &Value, sink: &mut dyn FnMut(ChatEvent)) {
        let delta = &choice["delta"];
        match &delta["content"] {
            Value::String(text) if !text.is_empty() => sink(ChatEvent::TextDelta(text.clone())),
            // Mistral's reasoning models stream a list of parts. What they
            // think stays out of the answer.
            Value::Array(parts) => {
                for part in parts {
                    if part["type"] == "text"
                        && let Some(text) = part["text"].as_str()
                        && !text.is_empty()
                    {
                        sink(ChatEvent::TextDelta(text.to_string()));
                    }
                }
            }
            _ => {}
        }
        if let Some(field) = self.vendor.reasoning_field {
            match &delta[field] {
                Value::String(text) => self.reasoning.text.push_str(text),
                Value::Array(details) => {
                    for d in details {
                        merge_detail(&mut self.reasoning.details, d);
                    }
                }
                _ => {}
            }
        }
        if let Some(tcs) = delta["tool_calls"].as_array() {
            for tc in tcs {
                let idx = tc["index"].as_i64().unwrap_or(0);
                let acc = self.calls.entry(idx).or_default();
                if let Some(id) = tc["id"].as_str()
                    && !id.is_empty()
                {
                    acc.id = id.to_string();
                }
                if let Some(name) = tc["function"]["name"].as_str()
                    && !name.is_empty()
                {
                    acc.name = name.to_string();
                }
                if let Some(args) = tc["function"]["arguments"].as_str() {
                    acc.args.push_str(args);
                }
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.stop = Some(match reason {
                "stop" => StopReason::EndTurn,
                "length" => StopReason::MaxTokens,
                "tool_calls" | "function_call" => StopReason::ToolUse,
                other => StopReason::Other(other.to_string()),
            });
        }
    }

    /// Everything that is only complete now, in the order the provider has to
    /// see it again: its reasoning before the calls it led to.
    pub(crate) fn end(mut self, sink: &mut dyn FnMut(ChatEvent)) {
        if self.failed {
            return;
        }
        if let Some((input_tokens, output_tokens)) = self.usage {
            sink(ChatEvent::Usage {
                input_tokens,
                output_tokens,
            });
        }
        if let Some(field) = self.vendor.reasoning_field {
            let value = if !self.reasoning.details.is_empty() {
                Some(json!(self.reasoning.details))
            } else if !self.reasoning.text.is_empty() {
                Some(json!(self.reasoning.text))
            } else {
                None
            };
            if let Some(value) = value {
                sink(ChatEvent::ProviderData(json!({ field: value })));
            }
        }
        // A connection that broke off leaves half the arguments of a call.
        if self.complete || self.stop.is_some() {
            flush(&mut self.calls, sink);
        }
        sink(ChatEvent::Done {
            stop_reason: self.stop.unwrap_or(StopReason::EndTurn),
        });
    }
}

/// Add one streamed piece of `reasoning_details`. A block arrives in pieces
/// with the same type and index; its text grows, the rest is set.
fn merge_detail(list: &mut Vec<Value>, piece: &Value) {
    let same = list
        .last()
        .is_some_and(|last| last["type"] == piece["type"] && last["index"] == piece["index"]);
    let (Some(last), Some(new)) = (
        list.last_mut()
            .filter(|_| same)
            .and_then(Value::as_object_mut),
        piece.as_object(),
    ) else {
        list.push(piece.clone());
        return;
    };
    for (key, value) in new {
        if value.is_null() {
            continue;
        }
        let grows = matches!(key.as_str(), "text" | "summary" | "data");
        match (last.get_mut(key), value) {
            (Some(Value::String(have)), Value::String(more)) if grows => have.push_str(more),
            _ => {
                last.insert(key.clone(), value.clone());
            }
        }
    }
}

#[derive(Default)]
struct ToolAccum {
    id: String,
    name: String,
    args: String,
}

/// Emit every accumulated tool call, parsing its argument JSON.
fn flush(calls: &mut BTreeMap<i64, ToolAccum>, sink: &mut dyn FnMut(ChatEvent)) {
    for (_, acc) in std::mem::take(calls) {
        if acc.name.is_empty() {
            continue;
        }
        let input = if acc.args.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&acc.args).unwrap_or(json!({}))
        };
        sink(ChatEvent::ToolCall {
            id: if acc.id.is_empty() {
                acc.name.clone()
            } else {
                acc.id
            },
            name: acc.name,
            input,
        });
    }
}

pub(crate) fn build_body(
    cfg: &ProviderConfig,
    system: &str,
    messages: &[Message],
    tools: &[ToolDef],
    vendor: &Vendor,
) -> Value {
    let wire_messages = messages_to_wire(system, messages, vendor);
    let wire_tools: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.input_schema,
                }
            })
        })
        .collect();

    let mut body = Map::new();
    body.insert("model".into(), json!(cfg.model));
    body.insert("messages".into(), json!(wire_messages));
    if let Some(t) = cfg.temperature {
        body.insert("temperature".into(), json!(t));
    }
    // The profile's thinking value maps to `reasoning_effort` (low/medium/high
    // on current models). Passed through verbatim: an unsupported value is the
    // API's to reject, and hard-coding the accepted set here would go stale.
    // Blank means "no thinking", so the field is omitted rather than sent empty.
    // A token budget has no home on this endpoint, so it goes out as-is and the
    // gateway decides - unlike OpenAI proper, a compatible gateway may well
    // accept a number here.
    match parse_reasoning(cfg.reasoning.as_deref()) {
        None => {}
        Some(Reasoning::Effort(effort)) => {
            body.insert("reasoning_effort".into(), json!(effort));
        }
        Some(Reasoning::Budget(budget)) => {
            body.insert("reasoning_effort".into(), json!(budget));
        }
    }
    // `None` => unlimited: omit the cap entirely so the model uses its default.
    if let Some(max) = cfg.max_tokens {
        body.insert(vendor.token_field.into(), json!(max));
    }
    body.insert("stream".into(), json!(true));
    // Ask for usage in the final streamed chunk where supported.
    if vendor.stream_usage {
        body.insert("stream_options".into(), json!({ "include_usage": true }));
    }
    if !wire_tools.is_empty() {
        body.insert("tools".into(), json!(wire_tools));
        body.insert("tool_choice".into(), json!("auto"));
    }
    Value::Object(body)
}

/// Flatten the neutral transcript into OpenAI's message list. Assistant
/// tool-use blocks become `tool_calls`; tool results become separate
/// `{role:"tool"}` messages.
pub(crate) fn messages_to_wire(system: &str, messages: &[Message], vendor: &Vendor) -> Vec<Value> {
    let call_id = |id: &str| {
        if vendor.short_ids {
            short_id(id)
        } else {
            id.to_string()
        }
    };
    let mut out = Vec::new();
    if !system.is_empty() {
        out.push(json!({ "role": "system", "content": system }));
    }
    for m in messages {
        match m.role {
            Role::System => {
                out.push(json!({ "role": "system", "content": join_text(m) }));
            }
            Role::Assistant => {
                let text = join_text(m);
                let tool_calls: Vec<Value> = m
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::ToolUse { id, name, input } => Some(json!({
                            "id": call_id(id),
                            "type": "function",
                            "function": {
                                "name": name,
                                "arguments": input.to_string(),
                            }
                        })),
                        _ => None,
                    })
                    .collect();
                let mut msg = Map::new();
                msg.insert("role".into(), json!("assistant"));
                // content must be present; null is allowed when tool_calls set.
                if text.is_empty() && !tool_calls.is_empty() {
                    msg.insert("content".into(), Value::Null);
                } else {
                    msg.insert("content".into(), json!(text));
                }
                if !tool_calls.is_empty() {
                    msg.insert("tool_calls".into(), json!(tool_calls));
                }
                // What this vendor wants back, and only what it said itself.
                if let Some(field) = vendor.reasoning_field {
                    for b in &m.blocks {
                        if let ContentBlock::ProviderData { provider, data } = b
                            && provider == vendor.name
                            && let Some(value) = data.get(field)
                        {
                            msg.insert(field.into(), value.clone());
                        }
                    }
                }
                out.push(Value::Object(msg));
            }
            Role::User | Role::Tool => {
                // Tool results become their own `tool` messages; remaining text
                // becomes a `user` message.
                let mut had_tool_result = false;
                for b in &m.blocks {
                    if let ContentBlock::ToolResult { id, content, .. } = b {
                        had_tool_result = true;
                        out.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id(id),
                            "content": content,
                        }));
                    }
                }
                let text = join_text(m);
                if !text.is_empty() || !had_tool_result {
                    out.push(json!({ "role": "user", "content": text }));
                }
            }
        }
    }
    out
}

/// `id` as Mistral takes it, nine letters or digits. The same id always comes
/// out the same, so a call and its result still belong together.
fn short_id(id: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if id.len() == 9 && id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return id.to_string();
    }
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    let mut n = hasher.finish();
    (0..9)
        .map(|_| {
            let digit = (n % 36) as u32;
            n /= 36;
            char::from_digit(digit, 36).unwrap_or('0')
        })
        .collect()
}

fn join_text(m: &Message) -> String {
    let mut out = String::new();
    for b in &m.blocks {
        if let ContentBlock::Text { text } = b {
            out.push_str(text);
        }
    }
    out
}

#[cfg(test)]
#[path = "openai_tests.rs"]
mod tests;
