//! Unit tests for [`gemini`](gemini). Split out of the source file; included
//! back via `#[path]` so it stays an inner `schema_tests` module with access to the
//! parent module's private items.

use super::*;

/// Recursively assert no key Gemini rejects survives as a *schema keyword*.
/// Property names are arbitrary (a tool may have a param called `title` or
/// `type`), so the values under `properties` are checked but their keys are
/// not treated as keywords.
fn assert_clean(v: &Value) {
    const BAD: &[&str] = &[
        "$schema",
        "$ref",
        "$defs",
        "definitions",
        "additionalProperties",
        "default",
        "title",
        "anyOf",
        "oneOf",
        "allOf",
    ];
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                if k == "properties" {
                    if let Value::Object(props) = val {
                        for pv in props.values() {
                            assert_clean(pv);
                        }
                    }
                    continue;
                }
                assert!(
                    !BAD.contains(&k.as_str()),
                    "leaked `{k}` into Gemini schema"
                );
                assert_clean(val);
            }
        }
        Value::Array(a) => {
            for val in a {
                assert_clean(val);
            }
        }
        _ => {}
    }
}

#[test]
fn nullable_option_collapses() {
    let s = json!({
        "type": "object",
        "properties": {
            "open_tab": { "anyOf": [ { "type": "string" }, { "type": "null" } ] }
        }
    });
    let out = to_gemini_schema(s);
    let ot = &out["properties"]["open_tab"];
    assert_eq!(ot["type"], "string");
    assert_eq!(ot["nullable"], true);
    assert_clean(&out);
}

#[test]
fn ref_is_inlined_and_defs_dropped() {
    let s = json!({
        "type": "object",
        "properties": { "spec": { "$ref": "#/$defs/Spec" } },
        "$defs": { "Spec": { "type": "object", "properties": { "n": { "type": "integer" } } } }
    });
    let out = to_gemini_schema(s);
    assert_eq!(out["properties"]["spec"]["type"], "object");
    assert_eq!(
        out["properties"]["spec"]["properties"]["n"]["type"],
        "integer"
    );
    assert_clean(&out);
}

#[test]
fn every_tool_schema_is_gemini_clean() {
    for def in crate::app::chat::tools::tool_defs() {
        let cleaned = to_gemini_schema(def.input_schema.clone());
        assert_eq!(cleaned["type"], "object", "tool {}", def.name);
        assert_clean(&cleaned);
    }
}

fn cfg(reasoning: Option<&str>) -> ProviderConfig {
    ProviderConfig {
        model: "gemini-3.6-flash".into(),
        base_url: None,
        api_key: "k".into(),
        temperature: None,
        max_tokens: Some(2048),
        reasoning: reasoning.map(str::to_string),
        verbosity: None,
        pro_mode: false,
    }
}

#[test]
fn thinking_picks_the_field_the_model_generation_understands() {
    // Gemini 3+ takes a `thinkingLevel` word, 2.5 a numeric `thinkingBudget`,
    // and sending both in one request is a 400. So exactly one must appear.
    let tc = |r| build_body(&cfg(r), "sys", &[], &[])["generationConfig"]["thinkingConfig"].clone();

    assert_eq!(tc(Some("high"))["thinkingLevel"], json!("high"));
    assert!(tc(Some("high")).get("thinkingBudget").is_none());

    // Case-folded: the API takes lowercase.
    assert_eq!(tc(Some("High"))["thinkingLevel"], json!("high"));

    assert_eq!(tc(Some("8000"))["thinkingBudget"], json!(8000));
    assert!(tc(Some("8000")).get("thinkingLevel").is_none());

    // 0 (off) and -1 (dynamic) are meaningful budgets, not errors.
    assert_eq!(tc(Some("0"))["thinkingBudget"], json!(0));
    assert_eq!(tc(Some("-1"))["thinkingBudget"], json!(-1));

    // Blank means no thinking config at all.
    for blank in [None, Some(""), Some("  ")] {
        assert!(
            build_body(&cfg(blank), "sys", &[], &[])["generationConfig"]
                .get("thinkingConfig")
                .is_none()
        );
    }
}

/// Feed the chunks of one answer and collect what comes out.
fn streamed(chunks: &[Value]) -> Vec<ChatEvent> {
    let mut out = Vec::new();
    let mut stream = Stream::default();
    for c in chunks {
        if stream.event(&c.to_string(), &mut |e| out.push(e)) {
            break;
        }
    }
    stream.end(&mut |e| out.push(e));
    out
}

/// The blocks the agent keeps of an answer, in the order it keeps them.
fn kept(events: &[ChatEvent]) -> Vec<ContentBlock> {
    events
        .iter()
        .filter_map(|e| match e.clone() {
            ChatEvent::ToolCall { id, name, input } => {
                Some(ContentBlock::ToolUse { id, name, input })
            }
            ChatEvent::ProviderData(data) => Some(ContentBlock::ProviderData {
                provider: "gemini".into(),
                data,
            }),
            _ => None,
        })
        .collect()
}

fn result(id: &str, content: &str) -> ContentBlock {
    ContentBlock::ToolResult {
        id: id.into(),
        content: content.into(),
        is_error: false,
    }
}

/// Gemini 3 and 4 answer 400 to a tool result when the call before it comes
/// back without its signature, so every question that needed a tool failed.
#[test]
fn a_call_goes_back_with_its_signature_and_id() {
    let calls = json!([
        { "functionCall": { "name": "count_rows", "args": { "path": "a.csv" }, "id": "c1" },
          "thoughtSignature": "SIG" },
        { "functionCall": { "name": "count_rows", "args": { "path": "b.csv" }, "id": "c2" } },
    ]);
    let events = streamed(&[json!({
        "candidates": [{ "content": { "role": "model", "parts": calls }, "finishReason": "STOP" }]
    })]);
    let messages = [
        Message::user_text("how many rows?"),
        Message::assistant(kept(&events)),
        Message::tool_results(vec![result("c1", r#"{"rows":1}"#), result("c2", "2")]),
    ];
    let body = build_body(&cfg(None), "sys", &messages, &[]);

    // Exactly as received, the signature on the call that carried it.
    assert_eq!(body["contents"][1]["parts"], calls);
    assert_eq!(
        body["contents"][2]["parts"],
        json!([
            { "functionResponse": { "name": "count_rows", "id": "c1", "response": { "rows": 1 } } },
            { "functionResponse": { "name": "count_rows", "id": "c2", "response": { "result": "2" } } },
        ])
    );
}

/// Gemini 2.5 names no id, and neither do conversations saved before the id
/// was kept: the name stands in and is not sent as one.
#[test]
fn a_call_without_an_id_is_answered_by_name() {
    let part = json!({ "functionCall": { "name": "sample", "args": {} } });
    let events = streamed(&[json!({
        "candidates": [{ "content": { "parts": [part] }, "finishReason": "STOP" }]
    })]);
    let messages = [
        Message::assistant(kept(&events)),
        Message::tool_results(vec![result("sample", "{}")]),
    ];
    let body = build_body(&cfg(None), "", &messages, &[]);
    assert_eq!(body["contents"][0]["parts"], json!([part]));
    assert_eq!(
        body["contents"][1]["parts"],
        json!([{ "functionResponse": { "name": "sample", "response": {} } }])
    );
}

/// A conversation another model started: its ids are not function names, and
/// its reasoning is not Gemini's to read.
#[test]
fn a_call_of_another_model_keeps_its_function_name() {
    let messages = [
        Message::assistant(vec![
            ContentBlock::ProviderData {
                provider: "openai".into(),
                data: json!({ "thoughtSignature": "not ours" }),
            },
            ContentBlock::ToolUse {
                id: "toolu_1".into(),
                name: "sample".into(),
                input: json!({}),
            },
        ]),
        Message::tool_results(vec![result("toolu_1", "{}")]),
    ];
    let body = build_body(&cfg(None), "", &messages, &[]);
    assert_eq!(
        body["contents"][0]["parts"],
        json!([{ "functionCall": { "name": "sample", "args": {}, "id": "toolu_1" } }])
    );
    assert_eq!(
        body["contents"][1]["parts"][0]["functionResponse"]["name"],
        "sample"
    );
}

/// Every chunk repeats the counts so far, and adding them up counted the
/// question once per chunk. Thinking is billed as output and has its own count.
#[test]
fn the_tokens_of_an_answer_are_counted_once() {
    let chunk = |text: &str, out: u32, finish: Value| {
        json!({
            "candidates": [{ "content": { "parts": [{ "text": text }] }, "finishReason": finish }],
            "usageMetadata": {
                "promptTokenCount": 100, "candidatesTokenCount": out, "thoughtsTokenCount": 40
            }
        })
    };
    let events = streamed(&[
        chunk("po", 1, Value::Null),
        chunk("ng", 2, Value::Null),
        chunk("", 3, json!("STOP")),
    ]);
    let usage: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Usage {
                input_tokens,
                output_tokens,
            } => Some((*input_tokens, *output_tokens)),
            _ => None,
        })
        .collect();
    assert_eq!(usage, [(100, 43)]);
    assert!(matches!(
        events.last(),
        Some(ChatEvent::Done {
            stop_reason: StopReason::EndTurn
        })
    ));
}
