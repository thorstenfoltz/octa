use super::*;

/// The worked example of Microsoft's REST documentation ("Access control
/// in the Azure Cosmos DB SQL API"). The emulator accepts any key, so this
/// is the only check of the signature.
#[test]
fn the_key_signature_matches_microsofts_example() {
    use base64::Engine as _;
    let key = base64::engine::general_purpose::STANDARD
        .decode("dsZQi3KtZmCv1ljt3VNWNm7sQUF1y5rJfC6kv5JiwvW0EndXdDku/dkKBp8/ufDToSxLzR4y+O/0H/t4bQtVNw==")
        .unwrap();
    let header = key_signature(
        &key,
        "GET",
        "dbs",
        "dbs/ToDoList",
        "Thu, 27 Apr 2017 00:51:12 GMT",
    );
    let decoded = percent_encoding::percent_decode_str(&header)
        .decode_utf8()
        .unwrap();
    assert_eq!(
        decoded,
        "type=master&ver=1.0&sig=c09PEVJrgp2uQRkr934kFbTqhByc7TVr3OHyqlu+c+c="
    );
}

#[test]
fn the_word_after_from_names_the_container() {
    assert_eq!(
        from_word("SELECT * FROM orders o").as_deref(),
        Some("orders")
    );
    assert_eq!(
        from_word("select c.id from  c where c.n > 1").as_deref(),
        Some("c")
    );
    // FROM inside a string or a longer word does not count.
    assert_eq!(
        from_word("SELECT 'from x' AS fromage FROM people p").as_deref(),
        Some("people")
    );
    assert_eq!(
        from_word(r#"SELECT * FROM c WHERE c.s = "a \" from b""#).as_deref(),
        Some("c")
    );
    assert_eq!(from_word("SELECT 1"), None);
}

#[test]
fn an_alias_falls_back_to_the_only_container() {
    let one = vec!["orders".to_string()];
    let two = vec!["Orders".to_string(), "people".to_string()];
    assert_eq!(pick_container(Some("c"), &one).as_deref(), Some("orders"));
    assert_eq!(
        pick_container(Some("people"), &two).as_deref(),
        Some("people")
    );
    assert_eq!(
        pick_container(Some("orders"), &two).as_deref(),
        Some("Orders")
    );
    assert_eq!(pick_container(Some("c"), &two), None);
    assert_eq!(pick_container(None, &two), None);
}

#[test]
fn the_partition_header_carries_the_value_at_the_path() {
    let doc: Document = serde_json::from_value(json!({
        "id": "a", "n": 3, "addr": {"city": "Köln"}, "gone": null
    }))
    .unwrap();
    assert_eq!(partition_header(&doc, "/id"), r#"["a"]"#);
    assert_eq!(partition_header(&doc, "/n"), "[3]");
    assert_eq!(partition_header(&doc, "/addr/city"), r#"["Köln"]"#);
    assert_eq!(partition_header(&doc, "/gone"), "[{}]");
    assert_eq!(partition_header(&doc, "/none/x"), "[{}]");
}

#[test]
fn a_stored_row_has_a_text_id() {
    let mut data = DataTable::empty();
    data.columns = vec![
        ColumnInfo {
            name: "id".into(),
            data_type: "Int64".into(),
        },
        ColumnInfo {
            name: "v".into(),
            data_type: "Utf8".into(),
        },
    ];
    data.rows = vec![
        vec![CellValue::Int(7), CellValue::String("x".into())],
        vec![CellValue::Null, CellValue::String("y".into())],
    ];
    assert_eq!(row_to_store(&data, 0)["id"], json!("7"));
    let made = row_to_store(&data, 1)["id"].as_str().unwrap().to_string();
    assert_eq!(made.len(), 32);
    assert_ne!(made, row_to_store(&data, 1)["id"].as_str().unwrap());
}

#[test]
fn system_fields_are_left_out_and_ts_stays() {
    let doc: Document = serde_json::from_value(json!({
        "id": "a", "_rid": "r", "_self": "s", "_etag": "e", "_attachments": "x", "_ts": 1
    }))
    .unwrap();
    assert_eq!(Value::Object(clean(doc)), json!({"id": "a", "_ts": 1}));
}

#[test]
fn ids_are_spelled_as_json_texts_in_a_lookup() {
    assert_eq!(
        ids_sql(&["a".into(), "b\"c\\".into()]),
        r#"SELECT * FROM c WHERE c.id IN ("a", "b\"c\\")"#
    );
    assert_eq!(top_field("/a/b"), "a");
    assert_eq!(top_field("/id"), "id");
}
