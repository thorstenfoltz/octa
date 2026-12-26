use super::*;
use serde_json::json;

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string" },
            "rows": { "type": "array", "items": { "$ref": "#/$defs/Row" } },
            "value": true,
            "rules": { "type": "object", "additionalProperties": { "type": "string" } },
            "how": { "oneOf": [
                { "type": "object", "properties": { "kind": {}, "keep": {} } },
                { "type": "object", "properties": { "kind": {}, "salt": {} } },
            ] },
            "tree": { "anyOf": [{ "$ref": "#/$defs/Node" }, { "type": "null" }] },
        },
        "$defs": {
            "Row": { "type": "object", "properties": { "at": {}, "values": {} } },
            "Node": { "type": "object", "properties": {
                "name": {}, "children": { "type": "array", "items": { "$ref": "#/$defs/Node" } },
            } },
        },
    })
}

#[test]
fn known_names_pass_at_every_depth() {
    for args in [
        json!({}),
        json!({ "path": "a", "rows": [{ "at": 1, "values": [{ "x": 1 }] }] }),
        json!({ "value": { "anything": [{ "goes": 1 }] } }),
        json!({ "rules": { "a column": "sum" } }),
        json!({ "how": { "kind": "hash", "salt": "s" } }),
        json!({ "tree": { "name": "a", "children": [{ "name": "b", "children": [] }] } }),
        json!({ "tree": null, "rows": null }),
    ] {
        assert_eq!(unknown_argument(&args, &schema()), None, "{args}");
    }
}

#[test]
fn an_unknown_name_is_named_at_every_depth() {
    for (args, wrong) in [
        (json!({ "pth": "a" }), "pth"),
        (
            json!({ "path": "a", "rows": [{ "at": 1 }, { "att": 1 }] }),
            "att",
        ),
        (json!({ "how": { "kind": "hash", "slat": "s" } }), "slat"),
        (json!({ "tree": { "children": [{ "nam": "b" }] } }), "nam"),
    ] {
        let said = unknown_argument(&args, &schema()).expect("refused");
        assert!(said.contains(&format!("`{wrong}`")), "{said}");
    }
    let said = unknown_argument(&json!({ "rows": [{ "att": 1 }] }), &schema()).unwrap();
    assert!(said.ends_with("at, values"), "{said}");
}

/// Some clients send a dummy argument to a tool that takes none.
#[test]
fn a_tool_without_arguments_takes_any() {
    let none = json!({ "type": "object", "properties": {} });
    assert_eq!(unknown_argument(&json!({ "dummy": 1 }), &none), None);
    assert_eq!(unknown_argument(&json!({ "dummy": 1 }), &json!({})), None);
}
