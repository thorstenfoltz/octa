use super::*;

#[test]
fn european_strings_convert_to_numbers() {
    let v = CellValue::String("1.234,56".to_string());
    assert!(can_convert_value(&v, "Float64"));
    assert_eq!(convert_value(&v, "Float64"), CellValue::Float(1234.56));

    let v = CellValue::String("3,25".to_string());
    assert!(can_convert_value(&v, "Float64"));
    assert_eq!(convert_value(&v, "Float64"), CellValue::Float(3.25));

    // A European thousands group with no decimal part is a whole number.
    let v = CellValue::String("1.234.567".to_string());
    assert!(can_convert_value(&v, "Int64"));
    assert_eq!(convert_value(&v, "Int64"), CellValue::Int(1_234_567));
}

#[test]
fn plain_english_numbers_are_unchanged() {
    // The relaxed parser tries the bare English form first, so nothing that
    // worked before this feature reads differently now.
    let v = CellValue::String("1.234".to_string());
    assert!(can_convert_value(&v, "Float64"));
    assert_eq!(convert_value(&v, "Float64"), CellValue::Float(1.234));

    let v = CellValue::String("-42".to_string());
    assert!(can_convert_value(&v, "Int64"));
    assert_eq!(convert_value(&v, "Int64"), CellValue::Int(-42));
}

#[test]
fn non_numbers_are_still_refused() {
    let v = CellValue::String("abc".to_string());
    assert!(!can_convert_value(&v, "Float64"));
    assert!(!can_convert_value(&v, "Int64"));

    // A decimal is not an integer under either convention.
    let v = CellValue::String("1.234,56".to_string());
    assert!(!can_convert_value(&v, "Int64"));
}

/// Change type on ISO text kept the `T`, and Parquet / the SQL workspace then
/// wrote every such cell as NULL.
#[test]
fn iso_text_becomes_a_datetime_every_writer_reads() {
    let ts = "Timestamp(Microsecond, None)";
    let v = CellValue::String("2024-01-02T03:04:05".to_string());
    assert!(can_convert_value(&v, ts));
    assert_eq!(
        convert_value(&v, ts),
        CellValue::DateTime("2024-01-02 03:04:05".into())
    );
    assert_eq!(
        canonical_datetime("2024-01-02T03:04:05.123Z"),
        "2024-01-02 03:04:05.123"
    );
    assert_eq!(
        canonical_datetime("2024-01-02 03:04:05.123456"),
        "2024-01-02 03:04:05.123456"
    );
    assert_eq!(canonical_datetime("not a date"), "not a date");
}

#[test]
fn time_and_duration_show_sort_and_parse_back() {
    use crate::data::times::NANOS_PER_SEC;
    let h = 3_600 * NANOS_PER_SEC;
    assert_eq!(
        CellValue::Time(14 * h + 30 * 60 * NANOS_PER_SEC).to_string(),
        "14:30:00"
    );
    assert_eq!(CellValue::Duration(-h).to_string(), "-01:00:00");
    let mut v = vec![
        CellValue::Duration(30 * h),
        CellValue::Duration(-h),
        CellValue::Null,
        CellValue::Duration(9 * h),
    ];
    v.sort_by(cmp_cell_values);
    assert_eq!(
        v,
        vec![
            CellValue::Null,
            CellValue::Duration(-h),
            CellValue::Duration(9 * h),
            CellValue::Duration(30 * h)
        ]
    );
    assert_eq!(
        CellValue::parse_like(&CellValue::Time(0), "2:30 PM"),
        CellValue::Time(14 * h + 30 * 60 * NANOS_PER_SEC)
    );
    assert_eq!(
        CellValue::parse_like(&CellValue::Duration(0), "1 day"),
        CellValue::Duration(24 * h)
    );
    assert_eq!(
        CellValue::parse_like(&CellValue::Time(0), "lunch"),
        CellValue::String("lunch".into())
    );
    assert!(is_right_aligned_type("Time64(µs)"));
    assert!(is_right_aligned_type("Duration(Microsecond)"));
    assert!(!is_right_aligned_type("Utf8"));
}

#[test]
fn conversions_to_and_from_the_time_types() {
    use crate::data::times::NANOS_PER_SEC;
    let h = 3_600 * NANOS_PER_SEC;
    let t = "Time64(Microsecond)";
    let d = "Duration(Microsecond)";
    let s = |x: &str| CellValue::String(x.into());
    assert!(can_convert_value(&s("14:30"), t));
    assert!(!can_convert_value(&s("25:00"), t));
    assert!(can_convert_value(&s("25:00"), d));
    assert!(!can_convert_value(&s("soon"), d));
    assert_eq!(
        convert_value(&s("2:30 PM"), t),
        CellValue::Time(14 * h + 30 * 60 * NANOS_PER_SEC)
    );
    let dt = CellValue::DateTime("2024-01-02 14:30:00.5".into());
    assert!(can_convert_value(&dt, t));
    assert_eq!(
        convert_value(&dt, t),
        CellValue::Time(14 * h + 30 * 60 * NANOS_PER_SEC + 500_000_000)
    );
    assert!(!can_convert_value(&CellValue::Date("2024-01-02".into()), t));
    assert_eq!(
        convert_value(&CellValue::Time(5 * h), d),
        CellValue::Duration(5 * h)
    );
    assert!(can_convert_value(&CellValue::Duration(5 * h), t));
    assert!(!can_convert_value(&CellValue::Duration(25 * h), t));
    assert!(!can_convert_value(&CellValue::Duration(-h), t));
    assert_eq!(
        convert_value(&CellValue::Duration(-h), "Utf8"),
        s("-01:00:00")
    );
    assert!(
        !can_convert_value(&CellValue::Int(5), d),
        "numbers need an explicit unit (Date/Time calculation)"
    );
}

#[test]
fn a_zero_padded_code_makes_its_column_text() {
    let cells = [CellValue::String("0007".into()), CellValue::Int(12)];
    assert_eq!(column_type_from_cells(&cells), "Utf8");
    // Long digits without padding still read as an exact decimal.
    let long = [CellValue::String("12345678901234567890".into())];
    assert_ne!(column_type_from_cells(&long), "Utf8");
}

/// A timestamp is shown with its zone only, whichever spelling it came in.
#[test]
fn a_timestamp_type_is_shown_with_its_zone_only() {
    assert_eq!(
        type_label(r#"Timestamp(Microsecond, Some("UTC"))"#),
        "Timestamp(UTC)"
    );
    assert_eq!(
        type_label(r#"Timestamp(µs, "Europe/Berlin")"#),
        "Timestamp(Europe/Berlin)"
    );
    assert_eq!(type_label("Timestamp(Microsecond, None)"), "Timestamp");
    assert_eq!(type_label("Timestamp(µs)"), "Timestamp");
    assert_eq!(type_label("Utf8"), "Utf8");
    assert_eq!(
        type_label("TIMESTAMP WITH TIME ZONE"),
        "TIMESTAMP WITH TIME ZONE"
    );
}

/// A text with a leading zero is a code: as a number it would lose the zero.
#[test]
fn a_leading_zero_is_no_number_to_cast_to() {
    for ty in ["Int64", "Float64"] {
        for code in ["01067", "0171 123 456", "-007"] {
            let v = CellValue::String(code.into());
            assert!(!can_convert_value(&v, ty), "{code} to {ty}");
        }
        assert!(can_convert_value(&CellValue::String("0".into()), ty));
    }
    let half = CellValue::String("0,5".into());
    assert_eq!(convert_value(&half, "Float64"), CellValue::Float(0.5));
}

/// Follow file and Fill series cast without asking first. A text that does
/// not read keeps its text; it became 0, `false` or an unreadable date.
#[test]
fn a_text_that_does_not_convert_is_never_replaced_by_a_made_up_value() {
    for ty in [
        "Int64",
        "Float64",
        "Boolean",
        "Date32",
        "Time64(Microsecond)",
    ] {
        for text in ["n/a", "01067"] {
            let v = CellValue::String(text.into());
            assert_eq!(convert_value(&v, ty), v, "{text} to {ty}");
        }
    }
}

/// An id of 16 digits and more went through a float and came back as its
/// neighbour.
#[test]
fn a_long_whole_number_converts_digit_for_digit() {
    for s in ["9007199254740993", "-9223372036854775808"] {
        let v = CellValue::String(s.into());
        assert!(can_convert_value(&v, "Int64"));
        assert_eq!(convert_value(&v, "Int64").to_string(), s);
    }
    let grouped = CellValue::String("9.007.199.254.740.993".into());
    assert!(!can_convert_value(&grouped, "Int64"));
    assert_eq!(convert_value(&grouped, "Int64"), grouped);
}

/// Nothing converted to a decimal, so harmonise refused `7` in a price column.
#[test]
fn a_number_converts_to_the_decimal_that_holds_it() {
    let text = |s: &str| CellValue::String(s.into());
    let fits = |cell: &CellValue| can_convert_value(cell, "Decimal128(4, 2)");
    for cell in [
        CellValue::Int(7),
        CellValue::Float(12.5),
        text("12.50"),
        text(""),
        CellValue::Null,
    ] {
        assert!(fits(&cell), "{cell:?}");
    }
    for cell in [
        CellValue::Int(100),
        CellValue::Float(1.125),
        text("n/a"),
        text("007"),
        CellValue::Bool(true),
    ] {
        assert!(!fits(&cell), "{cell:?}");
    }
    assert!(can_convert_value(
        &CellValue::Float(0.25),
        "Decimal128(2, 2)"
    ));
    assert_eq!(
        convert_value(&text("12.50"), "Decimal128(4, 2)"),
        CellValue::Float(12.5)
    );
}

/// Two values that name their offset sort by the moment: the second 02:30 of
/// an autumn night is the later one, though `+01:00` reads before `+02:00`.
#[test]
fn values_naming_their_offset_sort_by_the_moment() {
    use std::cmp::Ordering;
    let cell = |s: &str| CellValue::DateTime(s.into());
    let first = cell("2024-10-27 02:30:00+02:00");
    let second = cell("2024-10-27 02:30:00+01:00");
    assert_eq!(cmp_cell_values(&first, &second), Ordering::Less);
    assert_eq!(
        cmp_cell_values(&second, &cell("2024-10-27 02:45:00+02:00"),),
        Ordering::Greater
    );
    // A clock without one still sorts as written.
    assert_eq!(
        cmp_cell_values(&second, &cell("2024-10-27 03:00:00")),
        Ordering::Less
    );
}

/// A float32 reads as the number written into it, and a save narrows it back
/// to the same bits. Checked over a stride of every bit pattern, since a value
/// whose shortest text rounds to a neighbour would come back as another f32.
#[test]
fn a_float32_is_its_shortest_number_and_narrows_back_to_itself() {
    assert_eq!(f32_number(0.1), 0.1);
    assert_eq!(f32_number(-3.4028235e38), -3.4028235e38);
    assert_eq!(f32_number(f32::INFINITY), f64::INFINITY);
    assert!(f32_number(f32::NAN).is_nan());
    for bits in (0..=u32::MAX).step_by(4099) {
        let f = f32::from_bits(bits);
        if f.is_nan() {
            continue;
        }
        assert_eq!((f32_number(f) as f32).to_bits(), bits, "{f:e}");
    }
}

/// The answer without writing the two cells is the answer of writing them.
#[test]
fn the_same_value_is_the_same_text() {
    let text = |s: &str| CellValue::String(s.into());
    let at = |s: &str| CellValue::DateTime(s.into());
    let cells = [
        CellValue::Null,
        CellValue::Bool(true),
        CellValue::Int(10),
        CellValue::Int(-1),
        CellValue::Float(10.0),
        CellValue::Float(0.0),
        CellValue::Float(-0.0),
        CellValue::Float(f64::NAN),
        CellValue::Float(0.1),
        text(""),
        text("10"),
        text("10.0"),
        text("10.00"),
        text("true"),
        text("2024-01-02 09:00:00"),
        at("2024-01-02 09:00:00"),
        at("2024-01-02 09:00:00.000"),
        at("2024-01-02 10:00:00"),
        CellValue::Date("2024-01-02".into()),
        CellValue::Time(5),
    ];
    for (a, b) in cells.iter().flat_map(|a| cells.iter().map(move |b| (a, b))) {
        for numbers in [false, true] {
            let expected = compare_text(a, numbers) == compare_text(b, numbers);
            assert_eq!(same_value(a, b, numbers), expected, "{a:?} {b:?} {numbers}");
        }
    }
}
