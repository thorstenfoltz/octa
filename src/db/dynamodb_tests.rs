use super::*;

fn col(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    }
}

#[test]
fn every_attribute_type_reads_as_plain_json() {
    let item = json!({
        "id": {"S": "a1"},
        "n": {"N": "12.50"},
        "big": {"N": "123456789012345678901234.5"},
        "ok": {"BOOL": true},
        "none": {"NULL": true},
        "bytes": {"B": "AQL/"},
        "m": {"M": {"k": {"N": "1"}, "l": {"L": [{"S": "x"}, {"NULL": true}]}}},
        "ss": {"SS": ["a", "b"]},
        "ns": {"NS": ["1", "2.5"]},
        "bs": {"BS": ["AQ=="]},
        "odd": {"XYZ": 1}
    });
    assert_eq!(
        Value::Object(item_document(&item)),
        json!({
            "id": "a1",
            "n": 12.5,
            "big": "123456789012345678901234.5",
            "ok": true,
            "none": null,
            "bytes": "AQL/",
            "m": {"k": 1, "l": ["x", null]},
            "ss": ["a", "b"],
            "ns": [1, 2.5],
            "bs": ["AQ=="],
            "odd": {"XYZ": 1}
        })
    );
}

#[test]
fn cells_go_back_as_attribute_values() {
    let cols = [
        col("s", "Utf8"),
        col("i", "Int64"),
        col("dec", "Decimal128(30, 2)"),
        col("bin", "Binary"),
        col("nested", "Utf8"),
    ];
    assert_eq!(cell_attribute(&CellValue::Null, &cols[0]), None);
    assert_eq!(
        cell_attribute(&CellValue::String("x".into()), &cols[0]),
        Some(json!({"S": "x"}))
    );
    assert_eq!(
        cell_attribute(&CellValue::Int(7), &cols[1]),
        Some(json!({"N": "7"}))
    );
    // A decimal a double would round keeps every digit as a number.
    assert_eq!(
        cell_attribute(
            &CellValue::String("12345678901234567890.12".into()),
            &cols[2]
        ),
        Some(json!({"N": "12345678901234567890.12"}))
    );
    assert_eq!(
        cell_attribute(&CellValue::String("12.50".into()), &cols[2]),
        Some(json!({"N": "12.5"}))
    );
    assert_eq!(
        cell_attribute(&CellValue::Binary(vec![1, 2, 255]), &cols[3]),
        Some(json!({"B": "AQL/"}))
    );
    assert_eq!(
        cell_attribute(&CellValue::Nested(r#"{"a":[1,null]}"#.into()), &cols[4]),
        Some(json!({"M": {"a": {"L": [{"N": "1"}, {"NULL": true}]}}}))
    );
}

#[test]
fn a_new_table_is_keyed_on_id_else_the_first_column() {
    let mut data = DataTable::empty();
    data.columns = vec![col("name", "Utf8"), col("id", "Int64")];
    assert_eq!(
        key_for(&data),
        Some(KeyPart {
            name: "id".into(),
            kind: "N".into(),
            role: "HASH".into()
        })
    );
    data.columns = vec![col("name", "Utf8"), col("ID", "Int64")];
    assert_eq!(
        key_for(&data).map(|k| (k.name, k.kind)),
        Some(("name".into(), "S".into()))
    );
    data.columns.clear();
    assert_eq!(key_for(&data), None);
}

#[test]
fn a_described_key_puts_the_partition_key_first() {
    let t = json!({
        "AttributeDefinitions": [
            {"AttributeName": "at", "AttributeType": "N"},
            {"AttributeName": "user", "AttributeType": "S"}
        ],
        "KeySchema": [
            {"AttributeName": "at", "KeyType": "RANGE"},
            {"AttributeName": "user", "KeyType": "HASH"}
        ]
    });
    let parts = key_parts(&t);
    assert_eq!(
        parts
            .iter()
            .map(|k| (k.name.as_str(), k.kind.as_str(), k.role.as_str()))
            .collect::<Vec<_>>(),
        [("user", "S", "HASH"), ("at", "N", "RANGE")]
    );
}

#[test]
fn a_batch_names_each_item_once_and_leaves_empty_cells_out() {
    let mut data = DataTable::empty();
    data.columns = vec![col("id", "Utf8"), col("v", "Int64")];
    data.rows = vec![
        vec![CellValue::String("a".into()), CellValue::Int(1)],
        vec![CellValue::String("b".into()), CellValue::Null],
        vec![CellValue::String("a".into()), CellValue::Int(3)],
    ];
    let keys = key_for(&data).into_iter().collect::<Vec<_>>();
    assert_eq!(
        put_requests(&data, 0..3, &keys),
        vec![
            json!({"PutRequest": {"Item": {"id": {"S": "a"}, "v": {"N": "3"}}}}),
            json!({"PutRequest": {"Item": {"id": {"S": "b"}}}}),
        ]
    );
}

#[test]
fn a_row_without_its_key_is_found_before_anything_is_sent() {
    let mut data = DataTable::empty();
    data.columns = vec![col("id", "Utf8"), col("v", "Int64")];
    data.rows = vec![
        vec![CellValue::String("a".into()), CellValue::Int(1)],
        vec![CellValue::Null, CellValue::Int(2)],
    ];
    let keys = key_for(&data).into_iter().collect::<Vec<_>>();
    assert_eq!(row_without_key(&data, &keys), Some((2, "id".into())));
    let missing = [KeyPart {
        name: "pk".into(),
        kind: "S".into(),
        role: "HASH".into(),
    }];
    assert_eq!(row_without_key(&data, &missing), Some((1, "pk".into())));
    data.rows.pop();
    assert_eq!(row_without_key(&data, &keys), None);
}

#[test]
fn describe_table_gives_items_and_bytes() {
    let t = serde_json::json!({ "TableName": "people", "ItemCount": 42, "TableSizeBytes": 9000 });
    assert_eq!(table_figures(&t), (Some(42), Some(9000)));
    assert_eq!(table_figures(&serde_json::json!({})), (None, None));
}

#[test]
fn an_update_sets_filled_cells_and_removes_empty_ones() {
    let mut data = DataTable::empty();
    data.columns = vec![col("id", "Utf8"), col("n", "Int64"), col("name", "Utf8")];
    data.rows = vec![
        vec![
            CellValue::String("a".into()),
            CellValue::Int(5),
            CellValue::Null,
        ],
        vec![
            CellValue::String("b".into()),
            CellValue::Null,
            CellValue::Null,
        ],
    ];
    let keys = ["id".to_string()];
    assert_eq!(
        update_request("t", &data, 0, &keys),
        json!({
            "TableName": "t",
            "Key": {"id": {"S": "a"}},
            "UpdateExpression": "SET #a1 = :v1 REMOVE #a2",
            "ExpressionAttributeNames": {"#a1": "n", "#a2": "name"},
            "ExpressionAttributeValues": {":v1": {"N": "5"}}
        })
    );
    // The service refuses an empty list of values, and of names.
    let removing = update_request("t", &data, 1, &keys);
    assert_eq!(removing["UpdateExpression"], json!("REMOVE #a1, #a2"));
    assert!(removing.get("ExpressionAttributeValues").is_none());
    data.columns.truncate(1);
    data.rows[0].truncate(1);
    let bare = update_request("t", &data, 0, &keys);
    assert_eq!(bare, json!({"TableName": "t", "Key": {"id": {"S": "a"}}}));
}

#[test]
fn a_number_key_is_the_same_however_it_is_spelled() {
    let keys = ["n".to_string()];
    let of = |n: &str| key_text(&json!({"n": {"N": n}}), &keys);
    assert_eq!(of("5.0"), of("5"));
    let text = |s: &str| key_text(&json!({"n": {"S": s}}), &keys);
    assert_ne!(text("5.0"), text("5"));
}
