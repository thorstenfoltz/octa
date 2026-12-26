use octa::data::CellValue;
use octa::formats::json_reader::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn test_path() -> PathBuf {
    PathBuf::from("/tmp/test.json")
}

// --- json_value_to_cell ---

#[test]
fn test_json_null() {
    assert_eq!(json_value_to_cell(&json!(null)), CellValue::Null);
}

#[test]
fn test_json_bool() {
    assert_eq!(json_value_to_cell(&json!(true)), CellValue::Bool(true));
    assert_eq!(json_value_to_cell(&json!(false)), CellValue::Bool(false));
}

#[test]
fn test_json_int() {
    assert_eq!(json_value_to_cell(&json!(42)), CellValue::Int(42));
    assert_eq!(json_value_to_cell(&json!(-1)), CellValue::Int(-1));
}

#[test]
fn test_json_float() {
    assert_eq!(json_value_to_cell(&json!(2.5)), CellValue::Float(2.5));
}

#[test]
fn test_json_string() {
    assert_eq!(
        json_value_to_cell(&json!("hello")),
        CellValue::String("hello".into())
    );
}

#[test]
fn test_json_array_becomes_nested() {
    let val = json!([1, 2, 3]);
    match json_value_to_cell(&val) {
        CellValue::Nested(s) => assert_eq!(s, "[1,2,3]"),
        other => panic!("Expected Nested, got {:?}", other),
    }
}

#[test]
fn test_json_object_becomes_nested() {
    let val = json!({"a": 1});
    match json_value_to_cell(&val) {
        CellValue::Nested(s) => assert!(s.contains("\"a\":1") || s.contains("\"a\": 1")),
        other => panic!("Expected Nested, got {:?}", other),
    }
}

// --- flatten_value ---

#[test]
fn test_flatten_simple_object() {
    let val = json!({"name": "Alice", "age": 30});
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    assert_eq!(out.len(), 2);
    assert!(out.iter().any(|(k, _)| k == "name"));
    assert!(out.iter().any(|(k, _)| k == "age"));
}

#[test]
fn test_flatten_nested_object() {
    let val = json!({"user": {"name": "Alice", "address": {"city": "Berlin"}}});
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    assert!(out.iter().any(|(k, _)| k == "user.name"));
    assert!(out.iter().any(|(k, _)| k == "user.address.city"));
}

#[test]
fn test_flatten_objects_at_arbitrary_depth() {
    // Every leaf path must become its own column entry, regardless of how
    // many object levels separate it from the root.
    let val = json!({
        "a": {"b": {"c": {"d": {"e": 1}}}},
        "x": 2
    });
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    let keys: Vec<&str> = out.iter().map(|(k, _)| k.as_str()).collect();
    assert!(keys.contains(&"a.b.c.d.e"), "got keys: {:?}", keys);
    assert!(keys.contains(&"x"), "got keys: {:?}", keys);
}

#[test]
fn test_flatten_array_of_objects_at_depth() {
    // An object nested inside an array, nested inside an object, must
    // produce indexed leaf columns — not a single Nested cell.
    let val = json!({"data": {"items": [{"x": {"y": 1}}, {"x": {"y": 2}}]}});
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    let keys: Vec<&str> = out.iter().map(|(k, _)| k.as_str()).collect();
    assert!(keys.contains(&"data.items[0].x.y"), "got keys: {:?}", keys);
    assert!(keys.contains(&"data.items[1].x.y"), "got keys: {:?}", keys);
}

#[test]
fn test_flatten_array_of_primitives_stays_nested() {
    // ["a", "b"] inside an object stays as a single column whose value is
    // the JSON-encoded array — that's the rule the user picked.
    let val = json!({"tags": ["a", "b"]});
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "tags");
    match &out[0].1 {
        Value::Array(arr) => assert_eq!(arr.len(), 2),
        other => panic!("expected Array, got {:?}", other),
    }
}

#[test]
fn test_json_to_table_deep_nested_with_arrays() {
    // Confirms the user-approved layout: nested objects flatten arbitrarily
    // deep; arrays remain JSON-string cells.
    let raw = std::fs::read_to_string("tests/fixtures/nested.json").unwrap();
    let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.row_count(), 2);
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    for expected in [
        "user.name",
        "user.addr.city",
        "user.addr.zip",
        "user.addr.geo.lat",
        "user.addr.geo.lon",
        "tags",
    ] {
        assert!(
            names.contains(&expected),
            "missing column {}, got {:?}",
            expected,
            names
        );
    }
    let tags_idx = table.columns.iter().position(|c| c.name == "tags").unwrap();
    match table.get(0, tags_idx) {
        Some(CellValue::Nested(s)) => assert!(s.contains("\"a\"") && s.contains("\"b\"")),
        other => panic!("expected Nested array for tags, got {:?}", other),
    }
}

#[test]
fn test_flatten_scalar() {
    let val = json!(42);
    let mut out = Vec::new();
    flatten_value("", &val, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "value");
}

// --- json_to_table ---

#[test]
fn test_json_array_of_objects() {
    let val = json!([
        {"id": 1, "name": "Alice"},
        {"id": 2, "name": "Bob"}
    ]);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.row_count(), 2);
    assert_eq!(table.col_count(), 2);
    assert_eq!(table.get(0, 0), Some(&CellValue::Int(1)));
    assert_eq!(table.get(1, 1), Some(&CellValue::String("Bob".into())));
}

#[test]
fn test_json_object_with_array_field() {
    let val = json!({
        "data": [
            {"x": 1},
            {"x": 2}
        ]
    });
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.row_count(), 2);
    assert_eq!(table.get(0, 0), Some(&CellValue::Int(1)));
}

#[test]
fn test_json_empty_array() {
    let val = json!([]);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.row_count(), 0);
    assert_eq!(table.col_count(), 0);
}

#[test]
fn test_json_scalar_value() {
    let val = json!(42);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.row_count(), 1);
    assert_eq!(table.get(0, 0), Some(&CellValue::Int(42)));
}

#[test]
fn test_json_sparse_objects() {
    let val = json!([
        {"a": 1},
        {"b": 2},
        {"a": 3, "b": 4}
    ]);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.col_count(), 2);
    assert_eq!(table.row_count(), 3);
    assert_eq!(table.get(0, 0), Some(&CellValue::Int(1)));
    assert_eq!(table.get(0, 1), Some(&CellValue::Null));
    assert_eq!(table.get(1, 0), Some(&CellValue::Null));
    assert_eq!(table.get(1, 1), Some(&CellValue::Int(2)));
}

// --- column type refinement ---

#[test]
fn test_json_int_column_type() {
    let val = json!([{"v": 1}, {"v": 2}]);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.columns[0].data_type, "Int64");
}

#[test]
fn test_json_float_column_type() {
    let val = json!([{"v": 1.5}, {"v": 2.5}]);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.columns[0].data_type, "Float64");
}

#[test]
fn test_json_bool_column_type() {
    let val = json!([{"v": true}, {"v": false}]);
    let table = json_to_table(val, &test_path(), "JSON").unwrap();
    assert_eq!(table.columns[0].data_type, "Boolean");
}

/// A key a record leaves out keeps its column in place: the column order is
/// the records' own, merged, not "first seen, then appended".
#[test]
fn a_key_missing_from_the_first_record_keeps_its_column_in_place() {
    let names = |v: serde_json::Value| -> Vec<String> {
        octa::formats::json_reader::json_to_table(v, std::path::Path::new("t.json"), "JSON")
            .unwrap()
            .columns
            .into_iter()
            .map(|c| c.name)
            .collect()
    };
    let gap = serde_json::json!([{"a": 1, "c": 3}, {"a": 1, "b": 2, "c": 3}]);
    assert_eq!(names(gap), ["a", "b", "c"]);
    let first = serde_json::json!([{"b": 2}, {"a": 1, "b": 2}]);
    assert_eq!(names(first), ["a", "b"]);
    // Records with nothing in common still append, as before.
    let apart = serde_json::json!([{"a": 1, "b": 2}, {"c": 3, "d": 4}]);
    assert_eq!(names(apart), ["a", "b", "c", "d"]);
}

/// serde_json's default float parse is off by a bit for some values; Octa
/// asks for its exact one (`float_roundtrip`). Python, DuckDB and pandas all
/// read these as written.
#[test]
fn small_and_large_exponents_read_exactly() {
    let mut f = tempfile::NamedTempFile::with_suffix(".jsonl").unwrap();
    std::io::Write::write_all(
        &mut f,
        b"{\"v\": 1.5e-300}\n{\"v\": 1.23e250}\n{\"v\": 2.2250738585072014e-308}\n",
    )
    .unwrap();
    let table = octa::formats::FormatRegistry::new()
        .reader_for_path(f.path())
        .unwrap()
        .read_file(f.path())
        .unwrap();
    let got: Vec<f64> = table
        .rows
        .iter()
        .map(|r| match &r[0] {
            octa::data::CellValue::Float(x) => *x,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(got, [1.5e-300, 1.23e250, 2.2250738585072014e-308]);
}

/// One object per line under the name `.json`: read as lines, and a save into
/// the same file keeps the lines. Written under another name it is JSON.
#[test]
fn a_json_file_of_lines_is_read_and_saved_as_lines() {
    use octa::data::CellValue;
    use octa::formats::FormatRegistry;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lines.json");
    std::fs::write(
        &path,
        "{\"a\":1,\"n\":12345678901234567890}\r\n\n{\"a\":2}\n",
    )
    .unwrap();
    let registry = FormatRegistry::new();
    let json = registry.reader_for_path(&path).unwrap();
    let mut t = json.read_file(&path).unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.get(1, 0), Some(&CellValue::Int(2)));
    t.set(1, 0, CellValue::Int(3));
    t.apply_edits();
    json.write_file(&path, &t).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains("12345678901234567890"), "{text}");
    assert_eq!(
        json.read_file(&path).unwrap().get(1, 0),
        Some(&CellValue::Int(3))
    );

    let other = dir.path().join("other.json");
    json.write_file(&other, &t).unwrap();
    assert!(std::fs::read_to_string(&other).unwrap().starts_with('['));

    // A broken JSON file still says where it is broken.
    std::fs::write(&path, "{\"a\": 1,\n \"b\": }").unwrap();
    let err = format!("{:#}", json.read_file(&path).unwrap_err());
    assert!(err.contains("line 2"), "{err}");
}
