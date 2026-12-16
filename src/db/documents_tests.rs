use super::*;
use serde_json::json;

fn docs(v: Value) -> Vec<Document> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_object().unwrap().clone())
        .collect()
}

#[test]
fn the_key_comes_first_then_fields_in_order_of_first_appearance() {
    let t = documents_table(
        &docs(json!([
            {"name": "a", "_id": "1"},
            {"_id": "2", "age": 3, "name": "b"}
        ])),
        &["_id"],
    );
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["_id", "name", "age"]);
    assert_eq!(t.rows[0][2], CellValue::Null);
    assert_eq!(t.rows[1][2], CellValue::Int(3));
}

#[test]
fn columns_are_typed_by_what_they_hold() {
    let t = documents_table(
        &docs(json!([
            {"i": 1, "f": 1, "b": true, "m": 1, "n": {"x": 1}, "z": null},
            {"i": 2, "f": 2.5, "b": false, "m": "two", "n": [1, 2], "z": null}
        ])),
        &[],
    );
    let types: Vec<&str> = t.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(
        types,
        ["Int64", "Float64", "Boolean", "Utf8", "Utf8", "Utf8"]
    );
    // A whole number in a fractional column is a float; a mixed column is text.
    assert_eq!(t.rows[0][1], CellValue::Float(1.0));
    assert_eq!(t.rows[0][3], CellValue::String("1".into()));
    assert_eq!(t.rows[0][4], CellValue::Nested(r#"{"x":1}"#.into()));
    assert_eq!(t.rows[1][4], CellValue::Nested("[1,2]".into()));
    assert_eq!(t.rows[0][5], CellValue::Null);
}

#[test]
fn a_number_past_i64_keeps_its_digits() {
    let t = documents_table(&docs(json!([{"n": 18446744073709551615u64}])), &[]);
    assert_eq!(
        t.rows[0][0],
        CellValue::String("18446744073709551615".into())
    );
}

#[test]
fn the_spool_gives_every_batch_the_columns_of_the_whole_read() {
    let mut spool = Spool::new().unwrap();
    for d in docs(json!([
        {"id": 1, "a": "x"},
        {"id": 2, "a": "line\nbreak"},
        {"id": 3, "b": 1.5}
    ])) {
        spool.push(&d).unwrap();
    }
    let mut batches = Vec::new();
    spool
        .replay(&["id"], 2, &mut |t| {
            batches.push(t);
            Ok(())
        })
        .unwrap();
    assert_eq!(batches.len(), 2);
    for b in &batches {
        let names: Vec<&str> = b.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "a", "b"]);
    }
    assert_eq!(
        batches[0].rows[1][1],
        CellValue::String("line\nbreak".into())
    );
    assert_eq!(batches[1].rows[0][2], CellValue::Float(1.5));
    assert_eq!(batches[1].rows[0][1], CellValue::Null);
}

#[test]
fn cells_go_back_as_the_json_they_were() {
    let col = |name: &str, t: &str| ColumnInfo {
        name: name.into(),
        data_type: t.into(),
    };
    let mut data = DataTable::empty();
    data.columns = vec![
        col("n", "Utf8"),
        col("price", "Decimal128(30, 2)"),
        col("long", "Decimal128(30, 2)"),
        col("at", "Timestamp(Microsecond, None)"),
        col("bytes", "Binary"),
        col("f", "Float64"),
    ];
    data.rows = vec![vec![
        CellValue::Nested(r#"{"x":[1,2]}"#.into()),
        CellValue::String("12.50".into()),
        CellValue::String("12345678901234567890.12".into()),
        CellValue::DateTime("2026-12-02 10:00:00.5".into()),
        CellValue::Binary(vec![1, 2, 255]),
        CellValue::Float(f64::NAN),
    ]];
    let d = Value::Object(row_document(&data, 0));
    assert_eq!(
        d,
        json!({
            "n": {"x": [1, 2]},
            "price": 12.5,
            "long": "12345678901234567890.12",
            "at": "2026-12-02T10:00:00.5",
            "bytes": "AQL/",
            "f": "NaN"
        })
    );
}
