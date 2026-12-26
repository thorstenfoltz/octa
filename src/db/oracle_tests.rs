use super::*;

fn col(oracle_type: OracleType, precision: i16, scale: i16) -> oracle_rs::ColumnInfo {
    oracle_rs::ColumnInfo {
        name: "C".to_string(),
        oracle_type,
        data_size: 22,
        buffer_size: 22,
        precision,
        scale,
        nullable: true,
        csfrm: 1,
        type_schema: None,
        type_name: None,
        domain_schema: None,
        domain_name: None,
        is_json: false,
        is_oson: false,
        vector_dimensions: None,
        vector_format: None,
        element_type: None,
    }
}

/// NUMBER is Oracle's only numeric type, so the integer/decimal split has
/// to come out of the precision and scale or every id column reads as a
/// decimal. Everything not a fitting whole number is an exact decimal, sized
/// later from the values (`settle_server_decimals`).
#[test]
fn number_scale_decides_int_or_decimal() {
    use crate::data::decimal::SERVER_DECIMAL;
    assert_eq!(arrow_type(&col(OracleType::Number, 18, 0)), "Int64");
    assert_eq!(arrow_type(&col(OracleType::Number, 38, 0)), SERVER_DECIMAL);
    assert_eq!(arrow_type(&col(OracleType::Number, 10, 2)), SERVER_DECIMAL);
    assert_eq!(
        arrow_type(&col(OracleType::Number, 0, -127)),
        SERVER_DECIMAL
    );
}

/// An Oracle DATE carries a time of day, unlike a SQL DATE.
#[test]
fn date_is_a_timestamp() {
    assert_eq!(
        arrow_type(&col(OracleType::Date, 0, 0)),
        "Timestamp(Microsecond, None)"
    );
    assert_eq!(arrow_type(&col(OracleType::Blob, 0, 0)), "Binary");
    assert_eq!(arrow_type(&col(OracleType::Varchar, 0, 0)), "Utf8");
}

/// A page must fit one network packet even when every column is as long as it
/// can be, and never asks for no rows at all.
#[test]
fn a_page_fits_one_packet_at_its_widest() {
    let col = |ty: OracleType, size: u32| {
        let mut c = oracle_rs::ColumnInfo::new("c", ty);
        c.data_size = size;
        c
    };
    assert_eq!(page_rows(&[col(OracleType::Number, 22)]), FETCH_ROWS);
    let text = col(OracleType::Varchar, 4_000);
    assert_eq!(page_rows(std::slice::from_ref(&text)), 4);
    assert_eq!(page_rows(&vec![text; 20]), 1);
    assert_eq!(page_rows(&[col(OracleType::Long, 0)]), 1);
}

#[test]
fn only_a_select_is_opened_as_a_cursor() {
    for sql in [
        "select 1 from dual",
        "  WITH a AS (x) SELECT 1",
        "(SELECT 1 FROM dual)",
    ] {
        assert!(is_select(sql), "{sql}");
    }
    for sql in ["UPDATE t SET a = 1", "SELECTED", "BEGIN NULL; END;", ""] {
        assert!(!is_select(sql), "{sql}");
    }
}
