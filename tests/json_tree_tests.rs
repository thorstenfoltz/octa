use octa::data::json_util::*;
use serde_json::json;

// --- collect_json_paths ---

#[test]
fn collect_paths_flat_object_all() {
    let v = json!({"a": 1, "b": "hello"});
    let paths = collect_json_paths(&v, None);
    // Root object is the only container
    assert_eq!(paths.len(), 1);
    assert!(paths.contains(""));
}

#[test]
fn collect_paths_nested_object_all() {
    let v = json!({"a": {"b": {"c": 1}}, "d": 2});
    let paths = collect_json_paths(&v, None);
    assert!(paths.contains(""));
    assert!(paths.contains("a"));
    assert!(paths.contains("a.b"));
    assert!(!paths.contains("a.b.c")); // leaf, not a container
    assert_eq!(paths.len(), 3);
}

#[test]
fn collect_paths_array_all() {
    let v = json!([1, [2, 3], {"x": 4}]);
    let paths = collect_json_paths(&v, None);
    assert!(paths.contains("")); // root array
    assert!(paths.contains("[1]")); // nested array
    assert!(paths.contains("[2]")); // nested object
    assert_eq!(paths.len(), 3);
}

#[test]
fn collect_paths_depth_0() {
    let v = json!({"a": {"b": 1}, "c": [1, 2]});
    let paths = collect_json_paths(&v, Some(0));
    // depth 0 = root only
    assert_eq!(paths.len(), 1);
    assert!(paths.contains(""));
}

#[test]
fn collect_paths_depth_1() {
    let v = json!({"a": {"b": 1}, "c": [1, 2]});
    let paths = collect_json_paths(&v, Some(1));
    assert!(paths.contains(""));
    assert!(paths.contains("a"));
    assert!(paths.contains("c"));
    assert_eq!(paths.len(), 3);
}

#[test]
fn collect_paths_depth_2() {
    let v = json!({"a": {"b": {"d": 1}}, "c": [{"e": 2}]});
    let paths = collect_json_paths(&v, Some(2));
    assert!(paths.contains(""));
    assert!(paths.contains("a"));
    assert!(paths.contains("a.b"));
    assert!(paths.contains("c"));
    assert!(paths.contains("c[0]"));
    assert_eq!(paths.len(), 5);
}

#[test]
fn collect_paths_empty_object() {
    let v = json!({});
    let paths = collect_json_paths(&v, None);
    assert_eq!(paths.len(), 1);
    assert!(paths.contains(""));
}

#[test]
fn collect_paths_empty_array() {
    let v = json!([]);
    let paths = collect_json_paths(&v, None);
    assert_eq!(paths.len(), 1);
    assert!(paths.contains(""));
}

#[test]
fn collect_paths_scalar_root() {
    let v = json!(42);
    let paths = collect_json_paths(&v, None);
    assert!(paths.is_empty()); // scalars are not containers
}

#[test]
fn collect_paths_mixed_nesting() {
    let v = json!({"users": [{"name": "Alice", "tags": ["a", "b"]}, {"name": "Bob"}]});
    let paths = collect_json_paths(&v, None);
    assert!(paths.contains(""));
    assert!(paths.contains("users"));
    assert!(paths.contains("users[0]"));
    assert!(paths.contains("users[0].tags"));
    assert!(paths.contains("users[1]"));
    assert_eq!(paths.len(), 5);
}

// --- navigate_mut ---

#[test]
fn set_value_simple_key() {
    let mut v = json!({"a": 1});
    *navigate_mut(&mut v, "a").unwrap() = json!(42);
    assert_eq!(v["a"], json!(42));
}

#[test]
fn set_value_nested_dot_path() {
    let mut v = json!({"a": {"b": {"c": 1}}});
    *navigate_mut(&mut v, "a.b.c").unwrap() = json!("hello");
    assert_eq!(v["a"]["b"]["c"], json!("hello"));
}

#[test]
fn set_value_array_index() {
    let mut v = json!({"items": [10, 20, 30]});
    *navigate_mut(&mut v, "items[1]").unwrap() = json!(99);
    assert_eq!(v["items"][1], json!(99));
}

#[test]
fn set_value_mixed_path() {
    let mut v = json!({"data": [{"name": "Alice"}, {"name": "Bob"}]});
    *navigate_mut(&mut v, "data[1].name").unwrap() = json!("Charlie");
    assert_eq!(v["data"][1]["name"], json!("Charlie"));
}

#[test]
fn set_value_root_replace() {
    let mut v = json!(42);
    *navigate_mut(&mut v, "").unwrap() = json!("replaced");
    assert_eq!(v, json!("replaced"));
}

#[test]
fn set_value_invalid_key() {
    let mut v = json!({"a": 1});
    assert!(navigate_mut(&mut v, "nonexistent.deep").is_err());
}

#[test]
fn set_value_array_out_of_bounds() {
    let mut v = json!({"arr": [1, 2]});
    assert!(navigate_mut(&mut v, "arr[5]").is_err());
}

#[test]
fn set_value_type_mismatch_not_object() {
    let mut v = json!({"a": 42});
    assert!(navigate_mut(&mut v, "a.b").is_err());
}

#[test]
fn set_value_type_mismatch_not_array() {
    let mut v = json!({"a": "text"});
    assert!(navigate_mut(&mut v, "a[0]").is_err());
}

// --- max_json_depth ---

#[test]
fn max_depth_scalar() {
    assert_eq!(max_json_depth(&json!(42)), 0);
    assert_eq!(max_json_depth(&json!("hello")), 0);
    assert_eq!(max_json_depth(&json!(null)), 0);
}

#[test]
fn max_depth_flat_object() {
    assert_eq!(max_json_depth(&json!({"a": 1, "b": 2})), 1);
}

#[test]
fn max_depth_flat_array() {
    assert_eq!(max_json_depth(&json!([1, 2, 3])), 1);
}

#[test]
fn max_depth_nested() {
    assert_eq!(max_json_depth(&json!({"a": {"b": {"c": 1}}})), 3);
}

#[test]
fn max_depth_mixed() {
    let v = json!({"users": [{"name": "Alice", "tags": ["a", "b"]}, {"name": "Bob"}]});
    assert_eq!(max_json_depth(&v), 4); // root -> users -> [0] -> tags -> items
}

#[test]
fn max_depth_empty_containers() {
    assert_eq!(max_json_depth(&json!({})), 0);
    assert_eq!(max_json_depth(&json!([])), 0);
}

// --- edited_leaf ---

/// A postcode typed over a postcode: the leading zero and the type both stay.
#[test]
fn a_text_stays_a_text_whatever_is_typed() {
    for typed in ["01235", "1235", "true", "null", " 5 ", ""] {
        assert_eq!(edited_leaf(&json!("01234"), typed), json!(typed));
    }
}

#[test]
fn any_other_value_takes_the_type_of_what_is_typed() {
    for old in [json!(1), json!(true), json!(null), json!("")] {
        assert_eq!(edited_leaf(&old, "42"), json!(42), "{old}");
        assert_eq!(edited_leaf(&old, "false"), json!(false), "{old}");
        assert_eq!(edited_leaf(&old, "abc"), json!("abc"), "{old}");
        // A new key starts empty, and JSON has no number with a leading zero.
        assert_eq!(edited_leaf(&old, "01234"), json!("01234"), "{old}");
        assert_eq!(edited_leaf(&old, "-007"), json!("-007"), "{old}");
        assert_eq!(edited_leaf(&old, "0.5"), json!(0.5), "{old}");
        assert_eq!(edited_leaf(&old, "0"), json!(0), "{old}");
    }
}

/// Kept as a marked text inside Octa, but a number in the file.
#[test]
fn a_number_too_long_for_a_float_is_still_a_number() {
    let long = octa::formats::json_reader::mark_long_number("123456789012345678901234567890");
    assert_eq!(edited_leaf(&long.expect("too long"), "5"), json!(5));
}

// --- parse_json_edit ---

#[test]
fn parse_null() {
    assert_eq!(parse_json_edit("null"), json!(null));
}

#[test]
fn parse_bool_true() {
    assert_eq!(parse_json_edit("true"), json!(true));
}

#[test]
fn parse_bool_false() {
    assert_eq!(parse_json_edit("false"), json!(false));
}

#[test]
fn parse_integer() {
    assert_eq!(parse_json_edit("42"), json!(42));
}

#[test]
fn parse_negative_integer() {
    assert_eq!(parse_json_edit("-7"), json!(-7));
}

#[test]
fn parse_float() {
    assert_eq!(parse_json_edit("2.5"), json!(2.5));
}

#[test]
fn parse_string_fallback() {
    assert_eq!(parse_json_edit("hello world"), json!("hello world"));
}

#[test]
fn parse_empty_string() {
    assert_eq!(parse_json_edit(""), json!(""));
}

#[test]
fn parse_whitespace_trimmed() {
    assert_eq!(parse_json_edit("  true  "), json!(true));
    assert_eq!(parse_json_edit("  42  "), json!(42));
}
