//! Refusing an argument a tool does not have. Serde drops an unknown name
//! without a word, so a call with `add_columns` instead of `add_column`
//! reported success and did nothing. Checked against the tool's own schema, in
//! one place for the MCP server and the Assistant, so no tool can forget it.

use serde_json::Value;

/// The first argument in `args` that `schema` does not know, as a sentence
/// naming it and the ones there are. `None` when every name is known.
pub fn unknown_argument(args: &Value, schema: &Value) -> Option<String> {
    let (name, known) = unknown(args, &[schema], schema)?;
    Some(format!(
        "unknown argument `{name}`. Nothing was run. The arguments here are: {}",
        known.join(", ")
    ))
}

/// `value` against every shape it may have (`shapes`, with `root` holding the
/// shared definitions). An unknown name, and the known ones beside it.
fn unknown(value: &Value, shapes: &[&Value], root: &Value) -> Option<(String, Vec<String>)> {
    let mut all = Vec::new();
    for shape in shapes {
        alternatives(shape, root, &mut all);
    }
    match value {
        Value::Object(map) => {
            let known: Vec<_> = all
                .iter()
                .filter_map(|s| s["properties"].as_object())
                .collect();
            // A free value, a map with names of its own, or a tool that takes
            // nothing, which some clients still send a dummy argument.
            let free = known.iter().all(|p| p.is_empty())
                || all.iter().any(|s| {
                    s.get("additionalProperties")
                        .is_some_and(|a| *a != Value::Bool(false))
                });
            map.iter().find_map(|(name, inner)| {
                let shapes: Vec<&Value> = known.iter().filter_map(|p| p.get(name)).collect();
                match shapes.is_empty() {
                    true if free => None,
                    true => {
                        let mut names: Vec<String> =
                            known.iter().flat_map(|p| p.keys().cloned()).collect();
                        names.sort_unstable();
                        names.dedup();
                        Some((name.clone(), names))
                    }
                    false => unknown(inner, &shapes, root),
                }
            })
        }
        Value::Array(items) => {
            let shapes: Vec<&Value> = all.iter().filter_map(|s| s.get("items")).collect();
            items.iter().find_map(|item| unknown(item, &shapes, root))
        }
        _ => None,
    }
}

/// `shape` and everything it refers to or offers as an alternative.
fn alternatives<'a>(shape: &'a Value, root: &'a Value, out: &mut Vec<&'a Value>) {
    // A definition can refer to itself; once is enough.
    if out.iter().any(|seen| std::ptr::eq(*seen, shape)) {
        return;
    }
    out.push(shape);
    let referred = shape["$ref"]
        .as_str()
        .and_then(|r| root.pointer(r.strip_prefix('#')?));
    let offered = ["anyOf", "oneOf", "allOf"]
        .into_iter()
        .filter_map(|k| shape[k].as_array())
        .flatten();
    for next in referred.into_iter().chain(offered) {
        alternatives(next, root, out);
    }
}

#[cfg(test)]
#[path = "arguments_tests.rs"]
mod tests;
