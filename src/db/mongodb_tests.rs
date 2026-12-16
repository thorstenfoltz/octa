use super::*;
use crate::db::{count_sql, paged_sql, select_all_sql, select_sample_sql};

const E: DbEngine = DbEngine::MongoDb;

/// Every statement Octa writes for a table reads back as what it asked for,
/// so a change to the builders cannot quietly break MongoDB.
#[test]
fn octas_own_statements_read_back() {
    let docs = |skip, limit| Read::Docs {
        db: "shop".into(),
        coll: "it\"s".into(),
        skip,
        limit,
    };
    assert_eq!(
        parse_read(&select_sample_sql(E, None, "shop", "it\"s", 50), "x"),
        Some(docs(0, Some(50)))
    );
    let all = select_all_sql(E, None, "shop", "it\"s");
    assert_eq!(parse_read(&all, "x"), Some(docs(0, None)));
    assert_eq!(
        parse_read(&paged_sql(E, &all, 100, 300), "x"),
        Some(docs(300, Some(100)))
    );
    assert_eq!(
        parse_read(&count_sql(E, None, "shop", "it\"s"), "x"),
        Some(Read::Count {
            db: "shop".into(),
            coll: "it\"s".into()
        })
    );
    assert_eq!(parse_read("SELECT 1", "x"), Some(Read::Ping));
    assert_eq!(parse_read("select 1 as one", "x"), Some(Read::Ping));
    // A collection named alone reads the connection's database.
    assert_eq!(
        parse_read("SELECT * FROM \"orders\"", "shop"),
        Some(Read::Docs {
            db: "shop".into(),
            coll: "orders".into(),
            skip: 0,
            limit: None
        })
    );
}

#[test]
fn anything_else_is_not_read() {
    for sql in [
        "SELECT a FROM \"db\".\"c\"",
        "SELECT * FROM \"db\".\"c\" WHERE x = 1",
        "DELETE FROM \"db\".\"c\"",
        "SELECT * FROM db.c",
        "db.c.find({})",
    ] {
        assert_eq!(parse_read(sql, "db"), None, "{sql}");
    }
}

#[test]
fn a_field_s_kinds_decide_its_column() {
    use std::collections::HashSet;
    let set = |k: &[Kind]| k.iter().copied().collect::<HashSet<_>>();
    assert_eq!(column_type(&set(&[Kind::Int])), "Int64");
    assert_eq!(column_type(&set(&[Kind::Int, Kind::Float])), "Float64");
    assert_eq!(
        column_type(&set(&[Kind::Int, Kind::Decimal])),
        crate::data::decimal::SERVER_DECIMAL
    );
    assert_eq!(column_type(&set(&[Kind::Int, Kind::Text])), "Utf8");
    assert_eq!(
        column_type(&set(&[Kind::Date])),
        "Timestamp(Microsecond, None)"
    );
    assert_eq!(column_type(&set(&[])), "Utf8");
    assert_eq!(kind_of_name("long"), Some(Kind::Int));
    assert_eq!(kind_of_name("null"), None);
}

#[test]
fn documents_become_top_level_columns_with_id_first() {
    let a = doc! { "name": "ada", "_id": 1, "tags": ["x", "y"], "n": 2 };
    let b = doc! { "_id": 2, "n": 2.5, "extra": { "k": true } };
    let t = documents_table(&[a, b], None);
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["_id", "name", "tags", "n", "extra"]);
    assert_eq!(t.columns[3].data_type, "Float64");
    // Missing is NULL; a whole number in a double column is a double.
    assert_eq!(t.rows[1][1], CellValue::Null);
    assert_eq!(t.rows[0][3], CellValue::Float(2.0));
    assert_eq!(t.rows[0][2], CellValue::Nested("[\"x\",\"y\"]".into()));
    assert_eq!(t.rows[1][4], CellValue::Nested("{\"k\":true}".into()));
}

#[test]
fn cells_go_back_as_the_values_they_came_from() {
    let col = |name: &str, ty: &str| ColumnInfo {
        name: name.into(),
        data_type: ty.into(),
    };
    let oid = mongodb::bson::oid::ObjectId::new();
    assert_eq!(
        cell_bson(&CellValue::String(oid.to_hex()), &col("_id", "Utf8")),
        Bson::ObjectId(oid)
    );
    // The same text in another column stays text.
    assert_eq!(
        cell_bson(&CellValue::String(oid.to_hex()), &col("ref", "Utf8")),
        Bson::String(oid.to_hex())
    );
    assert_eq!(
        cell_bson(
            &CellValue::Nested("{\"k\":[1,2]}".into()),
            &col("x", "Utf8")
        ),
        Bson::Document(doc! { "k": [1, 2] })
    );
    let Bson::Decimal128(d) = cell_bson(
        &CellValue::String("123456789012345678.25".into()),
        &col("x", "Decimal128(20, 2)"),
    ) else {
        panic!("a decimal");
    };
    assert_eq!(d.to_string(), "123456789012345678.25");
    // Round trip through a read.
    let back = bson_cell(Bson::Decimal128(d));
    assert_eq!(back.to_string(), "123456789012345678.25");
    assert_eq!(
        cell_bson(
            &CellValue::DateTime("2024-01-02 03:04:05.5".into()),
            &col("t", "Utf8")
        ),
        Bson::DateTime(mongodb::bson::DateTime::from_millis(1_704_164_645_500))
    );
}

#[test]
fn quoted_names_read_with_their_quotes_doubled() {
    assert_eq!(
        parse_name("\"a\"\"b\".\"c\""),
        Some((Some("a\"b".into()), "c".into()))
    );
    assert_eq!(parse_name("\"c\""), Some((None, "c".into())));
    assert_eq!(parse_name("\"a\".\"b\".\"c\""), None);
    assert_eq!(parse_name("c"), None);
}

/// `$collStats` answers Int32, Int64 or Double depending on the size.
#[test]
fn a_count_is_read_from_any_bson_number() {
    use mongodb::bson::Bson;
    assert_eq!(bson_count(Some(&Bson::Int32(7))), Some(7));
    assert_eq!(bson_count(Some(&Bson::Int64(1 << 40))), Some(1 << 40));
    assert_eq!(bson_count(Some(&Bson::Double(12.0))), Some(12));
    assert_eq!(bson_count(Some(&Bson::Int32(-1))), None);
    assert_eq!(bson_count(Some(&Bson::String("7".into()))), None);
    assert_eq!(bson_count(None), None);
}

/// A zoned column's cells are clocks in its zone; a BSON date is a moment.
#[test]
fn a_zoned_date_and_time_is_stored_as_its_moment() {
    let col = ColumnInfo {
        name: "t".into(),
        data_type: r#"Timestamp(Microsecond, Some("+02:00"))"#.into(),
    };
    let Bson::DateTime(d) = cell_bson(&CellValue::DateTime("2020-07-01 09:35:48".into()), &col)
    else {
        panic!("a date");
    };
    let utc = chrono::NaiveDate::from_ymd_opt(2020, 7, 1)
        .and_then(|d| d.and_hms_opt(7, 35, 48))
        .unwrap()
        .and_utc();
    assert_eq!(d.timestamp_millis(), utc.timestamp_millis());
}
