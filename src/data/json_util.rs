use std::collections::HashSet;

use serde_json::Value;

/// Collect paths of all container nodes (Object/Array) in a JSON value.
///
/// Uses the same path convention as the JSON tree view renderer:
/// - Object keys: `"key"`, `"parent.child"` (see [`child_path`])
/// - Array indices: `"[0]"`, `"items[2]"` (see [`index_path`])
///
/// `max_depth`: `None` = all depths, `Some(0)` = root only, `Some(1)` = root + direct children, etc.
pub fn collect_json_paths(value: &Value, max_depth: Option<usize>) -> HashSet<String> {
    let mut paths = HashSet::new();
    collect_paths_recursive(value, "", 0, max_depth, &mut paths);
    paths
}

/// Every expandable path inside `value`, written under `prefix`. Used for the
/// JSON document a string leaf holds: its paths hang off the leaf's own.
pub fn collect_json_paths_under(value: &Value, prefix: &str) -> HashSet<String> {
    let mut paths = HashSet::new();
    collect_paths_recursive(value, prefix, 0, None, &mut paths);
    paths
}

fn collect_paths_recursive(
    value: &Value,
    path: &str,
    depth: usize,
    max_depth: Option<usize>,
    paths: &mut HashSet<String>,
) {
    match value {
        Value::Object(map) => {
            paths.insert(path.to_string());
            if max_depth.is_some_and(|max| depth >= max) {
                return;
            }
            for (k, v) in map {
                collect_paths_recursive(v, &child_path(path, k), depth + 1, max_depth, paths);
            }
        }
        Value::Array(arr) => {
            paths.insert(path.to_string());
            if max_depth.is_some_and(|max| depth >= max) {
                return;
            }
            for (i, v) in arr.iter().enumerate() {
                collect_paths_recursive(v, &index_path(path, i), depth + 1, max_depth, paths);
            }
        }
        _ => {}
    }
}

/// The path of `key` inside the object at `parent` (`""` is the root).
///
/// A key may hold the characters a path is made of, so `.`, `[` and `\` in it
/// are written with a `\` in front, and an empty key is `\e`. Without that
/// `{"a.b": 1}` and `{"a": {"b": 1}}` shared one path, and an edit of the one
/// changed the other. **Build every path with this and [`index_path`].**
pub fn child_path(parent: &str, key: &str) -> String {
    let mut path = String::with_capacity(parent.len() + key.len() + 1);
    path.push_str(parent);
    if !parent.is_empty() {
        path.push('.');
    }
    if key.is_empty() {
        path.push_str("\\e");
    }
    for ch in key.chars() {
        if matches!(ch, '.' | '[' | '\\') {
            path.push('\\');
        }
        path.push(ch);
    }
    path
}

/// The path of item `index` inside the array at `parent`.
pub fn index_path(parent: &str, index: usize) -> String {
    format!("{parent}[{index}]")
}

/// One step of a path.
#[derive(Debug, PartialEq)]
enum Segment {
    Key(String),
    /// The text between the brackets, checked where it is used.
    Index(String),
}

/// Cut a path into its steps, the reverse of [`child_path`] and [`index_path`].
/// e.g. `a.b[0].c` is key `a`, key `b`, index `0`, key `c`.
fn parse_path_segments(path: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    // `None` between two steps, `Some("")` for a key that is really empty.
    let mut key: Option<String> = None;
    let mut chars = path.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '.' => segments.extend(key.take().map(Segment::Key)),
            '[' => {
                segments.extend(key.take().map(Segment::Key));
                segments.push(Segment::Index(
                    chars.by_ref().take_while(|c| *c != ']').collect(),
                ));
            }
            '\\' => {
                let key = key.get_or_insert_default();
                match chars.next() {
                    Some('e') | None => {}
                    Some(c) => key.push(c),
                }
            }
            _ => key.get_or_insert_default().push(ch),
        }
    }
    segments.extend(key.map(Segment::Key));
    segments
}

/// The path of the object that holds the key `path` ends in, and that key.
/// `None` for an array item, which has a position and no name.
pub fn parent_and_key(path: &str) -> Option<(String, String)> {
    let mut segments = parse_path_segments(path);
    let Some(Segment::Key(key)) = segments.pop() else {
        return None;
    };
    let parent = segments.iter().fold(String::new(), |p, s| match s {
        Segment::Key(k) => child_path(&p, k),
        Segment::Index(i) => format!("{p}[{i}]"),
    });
    Some((parent, key))
}

/// The value at `path`, `None` when the document has no such place.
pub fn value_at<'r>(root: &'r Value, path: &str) -> Option<&'r Value> {
    parse_path_segments(path)
        .into_iter()
        .try_fold(root, |current, seg| match seg {
            Segment::Index(idx) => current.as_array()?.get(idx.parse::<usize>().ok()?),
            Segment::Key(key) => current.as_object()?.get(&key),
        })
}

/// The value at `path`, to be changed in place. An error when the document has
/// no such place.
pub fn navigate_mut<'r>(root: &'r mut Value, path: &str) -> Result<&'r mut Value, String> {
    let mut current = root;
    for seg in parse_path_segments(path) {
        current = match seg {
            Segment::Index(idx) => {
                let idx: usize = idx
                    .parse()
                    .map_err(|_| format!("Invalid array index: {idx}"))?;
                let arr = current
                    .as_array_mut()
                    .ok_or_else(|| format!("Expected array at segment '[{idx}]'"))?;
                let len = arr.len();
                arr.get_mut(idx)
                    .ok_or_else(|| format!("Array index {idx} out of bounds (len {len})"))?
            }
            Segment::Key(key) => current
                .as_object_mut()
                .ok_or_else(|| format!("Expected object at key '{key}'"))?
                .get_mut(&key)
                .ok_or_else(|| format!("Key '{key}' not found"))?,
        };
    }
    Ok(current)
}

/// Rename an object key while preserving the surrounding insertion order.
/// `parent_path` points at the containing object (`""` for root). Returns an
/// error if the parent isn't an object, the old key doesn't exist, or the new
/// name collides with an existing sibling.
pub fn rename_object_key_at_path(
    root: &mut Value,
    parent_path: &str,
    old_key: &str,
    new_key: &str,
) -> Result<(), String> {
    if new_key.is_empty() {
        return Err("Key cannot be empty".to_string());
    }
    if old_key == new_key {
        return Ok(());
    }
    let parent = navigate_mut(root, parent_path)?;
    let obj = parent
        .as_object_mut()
        .ok_or_else(|| "Parent is not an object".to_string())?;
    if !obj.contains_key(old_key) {
        return Err(format!("Key '{old_key}' not found"));
    }
    if obj.contains_key(new_key) {
        return Err(format!("Key '{new_key}' already exists"));
    }
    // serde_json::Map preserves insertion order; rebuild it so the renamed
    // entry appears in the same position rather than at the end.
    let mut rebuilt = serde_json::Map::with_capacity(obj.len());
    for (k, v) in std::mem::take(obj).into_iter() {
        if k == old_key {
            rebuilt.insert(new_key.to_string(), v);
        } else {
            rebuilt.insert(k, v);
        }
    }
    *obj = rebuilt;
    Ok(())
}

/// Append a new key/value pair to an object at `parent_path`. Errors if the
/// parent isn't an object, the key already exists, or the key is empty.
pub fn add_object_key_at_path(
    root: &mut Value,
    parent_path: &str,
    new_key: &str,
    new_value: Value,
) -> Result<(), String> {
    if new_key.is_empty() {
        return Err("Key cannot be empty".to_string());
    }
    let parent = navigate_mut(root, parent_path)?;
    let obj = parent
        .as_object_mut()
        .ok_or_else(|| "Parent is not an object".to_string())?;
    if obj.contains_key(new_key) {
        return Err(format!("Key '{new_key}' already exists"));
    }
    obj.insert(new_key.to_string(), new_value);
    Ok(())
}

/// Compute the maximum nesting depth of a JSON value.
///
/// Leaf values (string, number, bool, null) have depth 0.
/// An object or array adds 1 level for each nesting step.
pub fn max_json_depth(value: &Value) -> usize {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                0
            } else {
                1 + map.values().map(max_json_depth).max().unwrap_or(0)
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                0
            } else {
                1 + arr.iter().map(max_json_depth).max().unwrap_or(0)
            }
        }
        _ => 0,
    }
}

/// A simple value as the JSON / YAML views show it: text in quotes, a number
/// too long for a float by its own digits. Empty for an object or a list.
pub fn leaf_text(value: &Value) -> String {
    match value {
        Value::String(s) => match crate::formats::json_reader::long_number(s) {
            Some(digits) => digits.to_string(),
            None => format!("\"{s}\""),
        },
        Value::Object(_) | Value::Array(_) => String::new(),
        simple => simple.to_string(),
    }
}

/// What a leaf holds after `typed` was entered over `old`. A text stays a
/// text, so a postcode corrected to `01235` keeps its zero. Any other value
/// takes the type of what was typed, and so does an empty text, which is what
/// a new key starts with.
pub fn edited_leaf(old: &Value, typed: &str) -> Value {
    match old {
        Value::String(s)
            if !s.is_empty() && crate::formats::json_reader::long_number(s).is_none() =>
        {
            Value::String(typed.to_string())
        }
        _ => parse_json_edit(typed),
    }
}

/// Parse a user-edited string back into a `serde_json::Value`.
///
/// Tries in order: null, bool, integer, float, then falls back to string.
/// Digits with a leading zero are no JSON number and stay a string.
pub fn parse_json_edit(input: &str) -> Value {
    let trimmed = input.trim();
    let digits = trimmed.strip_prefix('-').unwrap_or(trimmed).as_bytes();
    if matches!(digits, [b'0', b'0'..=b'9', ..]) {
        return Value::String(input.to_string());
    }
    if trimmed == "null" {
        return Value::Null;
    }
    if trimmed == "true" {
        return Value::Bool(true);
    }
    if trimmed == "false" {
        return Value::Bool(false);
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        return Value::Number(n.into());
    }
    // Digits a float would round stay exact (the tree writes them back bare).
    if let Some(exact) = crate::formats::json_reader::mark_long_number(trimmed) {
        return exact;
    }
    if let Ok(n) = trimmed.parse::<f64>()
        && let Some(num) = serde_json::Number::from_f64(n)
    {
        return Value::Number(num);
    }
    Value::String(input.to_string())
}

/// Newline plus one indent step per nesting level.
fn break_line(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// Re-indent JSON text **without parsing it into a value**.
///
/// Only the whitespace *between* tokens changes: every literal is copied
/// through byte for byte, so numbers keep their exact digits (`1.50` stays
/// `1.50`), strings keep their exact escapes, and key order is whatever the
/// file had. Round-tripping through `serde_json::Value` would not manage any
/// of that - it normalises numbers, cannot hold integers wider than `u64`,
/// and this buffer is one the user can save back over their own file.
///
/// A minified file is one endless line in the raw editor, which is the whole
/// reason this exists. Empty containers stay on one line (`{}`, `[]`).
/// Anything that is not valid JSON is still re-indented by its brackets
/// rather than rejected - the raw view is where you go to look at a file the
/// parser already choked on.
pub fn pretty_print(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    // Set right after `{` or `[`: the container is still empty, so the newline
    // its first member needs has not been written yet.
    let mut pending_open = false;

    for ch in text.chars() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        // Outside a string every run of whitespace is ours to redraw.
        if ch.is_whitespace() {
            continue;
        }

        match ch {
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if pending_open {
                    pending_open = false; // empty container: `{}` on one line
                } else {
                    break_line(&mut out, depth);
                }
                out.push(ch);
            }
            ',' => {
                pending_open = false;
                out.push(ch);
                break_line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            _ => {
                if pending_open {
                    break_line(&mut out, depth);
                    pending_open = false;
                }
                match ch {
                    '{' | '[' => {
                        out.push(ch);
                        depth += 1;
                        pending_open = true;
                    }
                    '"' => {
                        in_string = true;
                        out.push(ch);
                    }
                    _ => out.push(ch),
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "json_util_tests.rs"]
mod tests;
