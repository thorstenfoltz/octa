use super::*;
use scylla::cluster::metadata::CollectionType;

#[test]
fn varint_and_decimal_bytes_read_as_their_digits() {
    assert_eq!(scaled_text(&[0x00], 0), "0");
    assert_eq!(scaled_text(&[0x7f], 0), "127");
    assert_eq!(scaled_text(&[0xff], 0), "-1");
    assert_eq!(scaled_text(&[0x80], 0), "-128");
    assert_eq!(scaled_text(&[0x01, 0x00], 0), "256");
    // 12345 with scale 2
    assert_eq!(scaled_text(&12345i32.to_be_bytes(), 2), "123.45");
    assert_eq!(scaled_text(&(-5i16).to_be_bytes(), 3), "-0.005");
    assert_eq!(scaled_text(&7i8.to_be_bytes(), -2), "700");
    // Past i128: 2^130.
    let mut big = vec![0x04];
    big.extend(std::iter::repeat_n(0u8, 16));
    assert_eq!(
        scaled_text(&big, 0),
        "1361129467683753853853498429727072845824"
    );
}

#[test]
fn a_decimal_cell_goes_back_as_the_same_number() {
    let t = ColumnType::Native(NativeType::Decimal);
    let Some(CqlValue::Decimal(d)) = to_cql(&CellValue::String("-12.0450".into()), &t).unwrap()
    else {
        panic!("a decimal")
    };
    let (bytes, scale) = d.as_signed_be_bytes_slice_and_exponent();
    // Written with the digits it was given; read back as the same value.
    assert_eq!(scaled_text(bytes, scale), "-12.0450");
    assert!(matches!(cell(CqlValue::Decimal(d)), CellValue::Float(f) if f == -12.045));
}

#[test]
fn dates_times_and_durations_read_as_octas_cells() {
    use scylla::value::{CqlDate, CqlDuration, CqlTime, CqlTimestamp};
    let epoch = CqlDate(1u32 << 31);
    assert_eq!(
        cell(CqlValue::Date(epoch)),
        CellValue::Date("1970-01-01".into())
    );
    assert_eq!(
        cell(CqlValue::Timestamp(CqlTimestamp(1_700_000_000_123))),
        CellValue::DateTime("2023-11-14 22:13:20.123".into())
    );
    assert_eq!(cell(CqlValue::Time(CqlTime(5))), CellValue::Time(5));
    let day = crate::data::times::NANOS_PER_DAY;
    assert_eq!(
        cell(CqlValue::Duration(CqlDuration {
            months: 0,
            days: 2,
            nanoseconds: 7
        })),
        CellValue::Duration(2 * day + 7)
    );
    assert_eq!(
        cell(CqlValue::Duration(CqlDuration {
            months: 1,
            days: 2,
            nanoseconds: 0
        })),
        CellValue::String("1mo2d".into())
    );
    // Back: a date cell into a date column lands on the same day.
    let Some(CqlValue::Date(d)) = to_cql(
        &CellValue::Date("1970-01-02".into()),
        &ColumnType::Native(NativeType::Date),
    )
    .unwrap() else {
        panic!("a date")
    };
    assert_eq!(d.0, (1u32 << 31) + 1);
}

#[test]
fn collections_show_as_cql_literals() {
    let v = CqlValue::Map(vec![(
        CqlValue::Text("it's".into()),
        CqlValue::List(vec![CqlValue::Int(1), CqlValue::Int(2)]),
    )]);
    assert_eq!(cell(v), CellValue::Nested("{'it''s': [1, 2]}".into()));
    let set = CqlValue::Set(vec![CqlValue::Blob(vec![0xab])]);
    assert_eq!(cell(set), CellValue::Nested("{0xab}".into()));
}

#[test]
fn a_float_reads_as_its_shortest_text() {
    assert_eq!(cell(CqlValue::Float(0.1)), CellValue::Float(0.1));
}

/// The paged read the GUI's load-more sends comes apart again for CQL.
#[test]
fn octas_own_page_comes_apart() {
    let base = crate::db::select_all_sql(DbEngine::Cassandra, None, "ks", "t");
    let paged = crate::db::paged_sql(DbEngine::Cassandra, &base, 100, 300);
    assert_eq!(
        super::super::sql_builders::unwrap_page(&paged),
        Some((base.as_str(), 100, 300))
    );
    assert_eq!(super::super::sql_builders::unwrap_page("SELECT 1"), None);
}

#[test]
fn a_collection_column_is_refused_on_write_with_its_type() {
    let t = ColumnType::Collection {
        frozen: false,
        typ: CollectionType::List(Box::new(ColumnType::Native(NativeType::Int))),
    };
    let e = to_cql(&CellValue::String("[1]".into()), &t).unwrap_err();
    assert!(e.to_string().contains("cannot write"), "{e}");
}

#[test]
fn the_primary_key_is_its_partition_columns_then_the_clustering_ones() {
    let mut t = DataTable::empty();
    t.columns = ["column_name", "kind", "position"]
        .iter()
        .map(|n| crate::data::ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    let row = |name: &str, kind: &str, position: i64| {
        vec![
            CellValue::String(name.into()),
            CellValue::String(kind.into()),
            CellValue::Int(position),
        ]
    };
    t.rows = vec![
        row("at", "clustering", 0),
        row("note", "regular", -1),
        row("z", "partition_key", 0),
        row("a", "partition_key", 1),
    ];
    assert_eq!(key_columns(&t), ["z", "a", "at"]);
}
