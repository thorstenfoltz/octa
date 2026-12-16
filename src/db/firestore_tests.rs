use super::*;

#[test]
fn every_firestore_value_reads_as_plain_json() {
    let doc = json!({
        "name": "projects/p/databases/(default)/documents/people/a1",
        "fields": {
            "n": {"integerValue": "12"},
            "big": {"integerValue": "99999999999999999999"},
            "f": {"doubleValue": 1.5},
            "inf": {"doubleValue": "Infinity"},
            "ok": {"booleanValue": true},
            "none": {"nullValue": null},
            "at": {"timestampValue": "2024-01-02T03:04:05.500Z"},
            "s": {"stringValue": "x"},
            "b": {"bytesValue": "AQL/"},
            "ref": {"referenceValue": "projects/p/databases/(default)/documents/x/y"},
            "geo": {"geoPointValue": {"latitude": 50.9, "longitude": 6.9}},
            "arr": {"arrayValue": {"values": [{"integerValue": "1"}, {"nullValue": null}]}},
            "empty": {"arrayValue": {}},
            "m": {"mapValue": {"fields": {"k": {"stringValue": "v"}}}},
            "odd": {"vectorValue": [1]}
        }
    });
    assert_eq!(
        Value::Object(document_json(&doc)),
        json!({
            "_id": "a1",
            "n": 12,
            "big": "99999999999999999999",
            "f": 1.5,
            "inf": "Infinity",
            "ok": true,
            "none": null,
            "at": "2024-01-02T03:04:05.500Z",
            "s": "x",
            "b": "AQL/",
            "ref": "projects/p/databases/(default)/documents/x/y",
            "geo": {"latitude": 50.9, "longitude": 6.9},
            "arr": [1, null],
            "empty": [],
            "m": {"k": "v"},
            "odd": {"vectorValue": [1]}
        })
    );
}

#[test]
fn cells_go_back_as_firestore_values() {
    let col = |t: &str| ColumnInfo {
        name: "c".into(),
        data_type: t.into(),
    };
    assert_eq!(
        cell_value(&CellValue::Int(7), &col("Int64")),
        json!({"integerValue": "7"})
    );
    assert_eq!(
        cell_value(&CellValue::Float(f64::NEG_INFINITY), &col("Float64")),
        json!({"doubleValue": "-Infinity"})
    );
    assert_eq!(
        cell_value(
            &CellValue::DateTime("2024-01-02 03:04:05.5".into()),
            &col("Timestamp(Microsecond, None)")
        ),
        json!({"timestampValue": "2024-01-02T03:04:05.5Z"})
    );
    assert_eq!(
        cell_value(
            &CellValue::DateTime("2024-01-02 03:04:05-05:00".into()),
            &col("Utf8")
        ),
        json!({"timestampValue": "2024-01-02T03:04:05-05:00"})
    );
    assert_eq!(
        cell_value(&CellValue::Binary(vec![1, 2, 255]), &col("Binary")),
        json!({"bytesValue": "AQL/"})
    );
    assert_eq!(
        cell_value(
            &CellValue::Nested(r#"{"a":[1,2.5,null]}"#.into()),
            &col("Utf8")
        ),
        json!({"mapValue": {"fields": {"a": {"arrayValue": {"values": [
            {"integerValue": "1"}, {"doubleValue": 2.5}, {"nullValue": null}
        ]}}}}})
    );
    assert_eq!(
        cell_value(&CellValue::Null, &col("Utf8")),
        json!({"nullValue": null})
    );
}

#[test]
fn the_id_column_names_the_document_and_a_repeat_keeps_the_last_row() {
    let mut data = DataTable::empty();
    data.columns = vec![
        ColumnInfo {
            name: "_id".into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "v".into(),
            data_type: "Int64".into(),
        },
    ];
    data.rows = vec![
        vec![CellValue::String("a".into()), CellValue::Int(1)],
        vec![CellValue::Null, CellValue::Int(2)],
        vec![CellValue::String("a".into()), CellValue::Int(3)],
    ];
    let w = writes(
        "projects/p/databases/(default)/documents",
        "c",
        &data,
        0..3,
        false,
    );
    assert_eq!(w.len(), 2);
    assert_eq!(
        w[0],
        json!({"update": {
            "name": "projects/p/databases/(default)/documents/c/a",
            "fields": {"v": {"integerValue": "3"}}
        }})
    );
    let made = w[1]["update"]["name"].as_str().unwrap();
    assert!(
        made.starts_with("projects/p/databases/(default)/documents/c/"),
        "{made}"
    );
    assert_eq!(made.rsplit('/').next().unwrap().len(), 32);
}

#[test]
fn the_default_database_keeps_its_brackets_in_a_path() {
    assert_eq!(seg("(default)"), "(default)");
    assert_eq!(seg("a b/c"), "a%20b%2Fc");
}

/// A zoned column's cells are clocks in its zone; a timestamp is a moment.
#[test]
fn a_zoned_date_and_time_goes_back_as_its_moment() {
    let col = ColumnInfo {
        name: "t".into(),
        data_type: r#"Timestamp(Microsecond, Some("+02:00"))"#.into(),
    };
    let cell = CellValue::DateTime("2020-07-01 09:35:48".into());
    assert_eq!(
        cell_value(&cell, &col),
        json!({"timestampValue": "2020-07-01T07:35:48Z"})
    );
    assert_eq!(
        crate::db::documents::cell_json(&cell, &col),
        json!("2020-07-01T07:35:48"),
        "the JSON stores read it as UTC too"
    );
}

#[test]
fn an_update_names_the_fields_it_sets_and_quotes_odd_ones() {
    let mut data = DataTable::empty();
    data.columns = ["_id", "v", "a.b", "1st", "x`y"]
        .iter()
        .map(|n| ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    data.rows = vec![vec![CellValue::String("a".into()); 5]];
    let w = writes("root", "c", &data, 0..1, true);
    assert_eq!(
        w[0]["updateMask"],
        json!({"fieldPaths": ["v", "`a.b`", "`1st`", "`x\\`y`"]})
    );
}
