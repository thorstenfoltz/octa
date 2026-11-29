use std::io::{BufRead, BufReader, Read, Write};

use serde_json::{Value, json};

use super::super::openai::{Stream, build_body, messages_to_wire};
use super::super::{config_for_profile, make_provider};
use super::super::{
    deepseek::VENDOR as DEEPSEEK, groq::VENDOR as GROQ, mistral::VENDOR as MISTRAL,
    moonshot::VENDOR as MOONSHOT, openrouter::VENDOR as OPENROUTER, xai::VENDOR as XAI,
    zai::VENDOR as ZAI,
};
use super::*;
use crate::app::chat::types::{ContentBlock, StopReason};
use octa::ui::settings::{AppSettings, ChatProviderKind, chat_profiles};

fn cfg() -> ProviderConfig {
    ProviderConfig {
        model: "m".into(),
        base_url: None,
        api_key: "k".into(),
        temperature: None,
        max_tokens: Some(100),
        reasoning: None,
        verbosity: None,
        pro_mode: false,
    }
}

const KINDS: [ChatProviderKind; 7] = [
    ChatProviderKind::XAi,
    ChatProviderKind::Mistral,
    ChatProviderKind::DeepSeek,
    ChatProviderKind::OpenRouter,
    ChatProviderKind::Groq,
    ChatProviderKind::Moonshot,
    ChatProviderKind::ZAi,
];

/// What each vendor's documentation asks for, field by field.
#[test]
fn every_vendor_gets_the_fields_it_documents() {
    for (vendor, cap, usage) in [
        (XAI, "max_completion_tokens", true),
        (MISTRAL, "max_tokens", false),
        (DEEPSEEK, "max_tokens", true),
        (OPENROUTER, "max_completion_tokens", true),
        (GROQ, "max_completion_tokens", true),
        (MOONSHOT, "max_completion_tokens", true),
        (ZAI, "max_tokens", false),
        (ANY, "max_tokens", true),
    ] {
        let body = build_body(&cfg(), "sys", &[Message::user_text("hi")], &[], &vendor);
        let name = vendor.name;
        assert_eq!(body[cap], 100, "{name}");
        for other in ["max_tokens", "max_completion_tokens"] {
            assert_eq!(body.get(other).is_some(), other == cap, "{name} {other}");
        }
        assert_eq!(body.get("stream_options").is_some(), usage, "{name}");
        // Kimi K3 refuses any temperature, and the reasoning models of the
        // others ignore it. An empty field in the profile sends none.
        assert!(body.get("temperature").is_none(), "{name}");
    }
}

#[test]
fn a_vendor_profile_goes_to_its_own_address_unless_it_names_another() {
    let mut settings = AppSettings::default();
    chat_profiles::ensure_profiles(&mut settings);
    let mut profile = chat_profiles::active_profile(&settings);
    let global = "https://global.test/v1";
    for kind in KINDS {
        profile.kind = kind;
        profile.base_url = String::new();
        profile.model = String::new();
        let cfg = config_for_profile(&profile, global, "k".into(), None);
        assert_eq!(cfg.base_url.as_deref(), kind.api_address(), "{kind:?}");
        assert!(!cfg.model.is_empty(), "{kind:?} has a default model");
        assert!(
            kind.preset_models().contains(&cfg.model.as_str()),
            "{kind:?} offers its default"
        );
        profile.base_url = " https://eu.example.test/v1 ".into();
        let cfg = config_for_profile(&profile, global, "k".into(), None);
        assert_eq!(cfg.base_url.as_deref(), Some("https://eu.example.test/v1"));
        assert!(kind.needs_api_key(), "{kind:?}");
    }
}

/// Feed events and collect what comes out.
fn streamed(vendor: &Vendor, events: &[Value]) -> Vec<ChatEvent> {
    let mut out = Vec::new();
    let mut stream = Stream::new(vendor);
    for e in events {
        if stream.event(&e.to_string(), &mut |ev| out.push(ev)) {
            break;
        }
    }
    stream.end(&mut |ev| out.push(ev));
    out
}

fn text_of(events: &[ChatEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

fn usage_of(events: &[ChatEvent]) -> Vec<(u32, u32)> {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Usage {
                input_tokens,
                output_tokens,
            } => Some((*input_tokens, *output_tokens)),
            _ => None,
        })
        .collect()
}

fn delta(delta: Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": null }] })
}

fn finish(reason: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] })
}

/// The meter stood at 0 for every OpenAI-compatible profile: reading stopped
/// at the reason, and the counts come after it.
#[test]
fn the_token_counts_after_the_end_are_read() {
    let events = streamed(
        &ANY,
        &[
            delta(json!({ "content": "hi" })),
            finish("stop"),
            json!({ "choices": [], "usage": { "prompt_tokens": 12, "completion_tokens": 3 } }),
        ],
    );
    assert_eq!(text_of(&events), "hi");
    assert_eq!(usage_of(&events), [(12, 3)]);
    assert!(matches!(
        events.last(),
        Some(ChatEvent::Done {
            stop_reason: StopReason::EndTurn
        })
    ));
}

/// Running totals in every chunk must not be added up.
#[test]
fn repeated_counts_are_counted_once() {
    let with = |n: u32| {
        json!({
            "choices": [{ "delta": { "content": "x" } }],
            "usage": { "prompt_tokens": 10, "completion_tokens": n }
        })
    };
    assert_eq!(
        usage_of(&streamed(
            &ANY,
            &[with(1), with(2), with(3), finish("stop")]
        )),
        [(10, 3)]
    );
}

/// The shapes of `content` in the stream of a Mistral model that reasons.
#[test]
fn mistrals_list_of_parts_is_read_without_the_thinking() {
    let events = streamed(
        &MISTRAL,
        &[
            delta(json!({ "content": [
                { "type": "thinking", "thinking": [{ "type": "text", "text": "hmm" }] }
            ] })),
            delta(json!({ "content": [
                { "type": "thinking", "thinking": [], "closed": true },
                { "type": "text", "text": "SELECT " }
            ] })),
            delta(json!({ "content": "1" })),
            json!({
                "choices": [{ "delta": { "content": "" }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 4, "completion_tokens": 9 }
            }),
        ],
    );
    assert_eq!(text_of(&events), "SELECT 1");
    assert_eq!(usage_of(&events), [(4, 9)]);
}

/// The reasoning in front of a tool call goes back to the vendor it came from,
/// and to no other.
#[test]
fn reasoning_goes_back_to_the_vendor_it_came_from() {
    for vendor in [DEEPSEEK, MOONSHOT, ZAI] {
        let events = streamed(
            &vendor,
            &[
                delta(json!({ "reasoning_content": "The user " })),
                delta(json!({ "reasoning_content": "wants rows." })),
                delta(json!({ "tool_calls": [{
                    "index": 0, "id": "call_9",
                    "function": { "name": "count_rows", "arguments": "{\"a\":" }
                }] })),
                delta(json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "1}" } }] })),
                finish("tool_calls"),
            ],
        );
        assert_eq!(text_of(&events), "", "reasoning is not the answer");
        let order: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::ProviderData(_) => Some("reasoning"),
                ChatEvent::ToolCall { .. } => Some("call"),
                _ => None,
            })
            .collect();
        assert_eq!(order, ["reasoning", "call"], "{}", vendor.name);
        let data = events
            .iter()
            .find_map(|e| match e {
                ChatEvent::ProviderData(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap();
        let turn = Message::assistant(vec![
            ContentBlock::ProviderData {
                provider: vendor.name.into(),
                data,
            },
            ContentBlock::ToolUse {
                id: "call_9".into(),
                name: "count_rows".into(),
                input: json!({ "a": 1 }),
            },
        ]);
        let wire = messages_to_wire("", std::slice::from_ref(&turn), &vendor);
        assert_eq!(wire[0]["reasoning_content"], "The user wants rows.");
        assert_eq!(wire[0]["tool_calls"][0]["id"], "call_9");
        for other in [XAI, MISTRAL, OPENROUTER, GROQ, ANY] {
            let wire = messages_to_wire("", std::slice::from_ref(&turn), &other);
            assert!(wire[0].get("reasoning_content").is_none(), "{}", other.name);
        }
    }
}

#[test]
fn openrouters_reasoning_blocks_are_put_together_in_order() {
    let piece = |d: Value| delta(json!({ "reasoning_details": [d] }));
    let events = streamed(
        &OPENROUTER,
        &[
            piece(json!({ "type": "reasoning.text", "index": 0, "text": "One ", "format": "f" })),
            piece(
                json!({ "type": "reasoning.text", "index": 0, "text": "two", "signature": null }),
            ),
            piece(json!({ "type": "reasoning.text", "index": 0, "signature": "sig" })),
            piece(json!({ "type": "reasoning.encrypted", "index": 1, "data": "ab" })),
            piece(json!({ "type": "reasoning.encrypted", "index": 1, "data": "cd" })),
            delta(json!({ "content": "done" })),
            finish("stop"),
            json!({ "choices": [], "usage": { "prompt_tokens": 1, "completion_tokens": 1 } }),
        ],
    );
    let data = events
        .iter()
        .find_map(|e| match e {
            ChatEvent::ProviderData(d) => Some(d.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        data["reasoning_details"],
        json!([
            { "type": "reasoning.text", "index": 0, "text": "One two", "format": "f", "signature": "sig" },
            { "type": "reasoning.encrypted", "index": 1, "data": "abcd" }
        ])
    );
}

/// A conversation may change its model, and the ids of the one before do not
/// fit Mistral.
#[test]
fn mistral_gets_ids_of_nine_characters_that_still_pair() {
    let turn = |id: &str| {
        vec![
            Message::assistant(vec![ContentBlock::ToolUse {
                id: id.into(),
                name: "t".into(),
                input: json!({}),
            }]),
            Message::tool_results(vec![ContentBlock::ToolResult {
                id: id.into(),
                content: "r".into(),
                is_error: false,
            }]),
        ]
    };
    let ids = |id: &str, vendor: &Vendor| {
        let wire = messages_to_wire("", &turn(id), vendor);
        (
            wire[0]["tool_calls"][0]["id"].as_str().unwrap().to_string(),
            wire[1]["tool_call_id"].as_str().unwrap().to_string(),
        )
    };
    let (call, result) = ids("toolu_01ABCDEFGHIJKLMNOP", &MISTRAL);
    assert_eq!(call, result);
    assert!(
        call.len() == 9 && call.bytes().all(|b| b.is_ascii_alphanumeric()),
        "{call}"
    );
    assert_ne!(call, ids("toolu_02", &MISTRAL).0);
    assert_eq!(ids("D681PevKs", &MISTRAL).0, "D681PevKs", "its own stays");
    assert_eq!(ids("toolu_01", &GROQ).0, "toolu_01", "others keep theirs");
}

#[test]
fn an_error_in_the_stream_ends_the_turn_with_it() {
    for error in [
        json!({ "error": { "message": "no credit" } }),
        json!({ "error": "no credit" }),
    ] {
        let events = streamed(&GROQ, &[error, delta(json!({ "content": "x" }))]);
        assert!(
            matches!(&events[..], [ChatEvent::Error(e)] if e == "no credit"),
            "{events:?}"
        );
    }
}

/// Half the arguments of a call are not a call.
#[test]
fn a_stream_that_breaks_off_runs_no_tool() {
    let events = streamed(
        &ANY,
        &[delta(json!({ "tool_calls": [{
            "index": 0, "id": "c", "function": { "name": "write_table", "arguments": "{\"path\":" }
        }] }))],
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ChatEvent::ToolCall { .. })),
        "{events:?}"
    );
}

/// A server for one request: answers with `events` as a stream and hands back
/// the request line, the authorization header and the body.
fn serve(events: Vec<String>) -> (String, std::thread::JoinHandle<(String, String, Value)>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/base", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let (mut first, mut auth, mut length) = (String::new(), String::new(), 0usize);
        reader.read_line(&mut first).unwrap();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let lower = line.to_lowercase();
            if let Some(v) = lower.strip_prefix("content-length:") {
                length = v.trim().parse().unwrap();
            }
            if lower.starts_with("authorization:") {
                auth = line.trim().to_string();
            }
            if line.trim().is_empty() {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut answer = String::from(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        );
        for e in events {
            answer.push_str(&format!("data: {e}\n\n"));
        }
        stream.write_all(answer.as_bytes()).unwrap();
        (first, auth, serde_json::from_slice(&body).unwrap())
    });
    (address, server)
}

/// Each vendor end to end against a stand-in: the right path and key, the
/// answer read to its last chunk.
#[test]
fn every_vendor_answers_through_its_adapter() {
    let mut settings = AppSettings::default();
    chat_profiles::ensure_profiles(&mut settings);
    let mut profile = chat_profiles::active_profile(&settings);
    for kind in KINDS {
        let (address, server) = serve(vec![
            delta(json!({ "role": "assistant", "content": "po" })).to_string(),
            delta(json!({ "content": "ng" })).to_string(),
            finish("stop").to_string(),
            json!({ "choices": [], "usage": { "prompt_tokens": 5, "completion_tokens": 2 } })
                .to_string(),
            "[DONE]".into(),
        ]);
        profile.kind = kind;
        profile.model = "some-model".into();
        profile.base_url = address;
        let cfg = config_for_profile(&profile, "", "secret-key".into(), Some(10));
        let mut events = Vec::new();
        make_provider(kind)
            .stream_turn(
                &cfg,
                "sys",
                &[Message::user_text("ping")],
                &[],
                &AtomicBool::new(false),
                &mut |e| events.push(e),
            )
            .unwrap();
        let (request, auth, body) = server.join().unwrap();
        assert!(
            request.starts_with("POST /base/chat/completions "),
            "{request}"
        );
        assert!(auth.ends_with("Bearer secret-key"), "{auth}");
        assert_eq!(body["model"], "some-model");
        assert_eq!(text_of(&events), "pong", "{kind:?}");
        assert_eq!(usage_of(&events), [(5, 2)], "{kind:?}");
    }
}
