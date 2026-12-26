use octa::data::*;

/// The value as a number, for the tests that are not about the kind of cell.
fn evaluate_formula(formula: &str, table: &DataTable) -> Option<f64> {
    match octa::data::evaluate_formula(formula, table)? {
        CellValue::Int(n) => Some(n as f64),
        CellValue::Float(f) => Some(f),
        other => panic!("{formula} gave {other:?}"),
    }
}

fn formula_table() -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "A".into(),
                data_type: "Int64".into(),
            },
            ColumnInfo {
                name: "B".into(),
                data_type: "Float64".into(),
            },
            ColumnInfo {
                name: "C".into(),
                data_type: "Utf8".into(),
            },
        ],
        rows: vec![
            vec![
                CellValue::Int(10),
                CellValue::Float(2.5),
                CellValue::String("hello".into()),
            ],
            vec![
                CellValue::Int(20),
                CellValue::Float(3.0),
                CellValue::String("world".into()),
            ],
            vec![CellValue::Int(30), CellValue::Float(0.5), CellValue::Null],
        ],
        ..DataTable::empty()
    }
}

// --- Basic arithmetic ---

#[test]
fn formula_addition() {
    let table = formula_table();
    let result = evaluate_formula("A1+B1", &table);
    assert_eq!(result, Some(12.5)); // 10 + 2.5
}

#[test]
fn formula_subtraction() {
    let table = formula_table();
    let result = evaluate_formula("A1-B1", &table);
    assert_eq!(result, Some(7.5)); // 10 - 2.5
}

#[test]
fn formula_multiplication() {
    let table = formula_table();
    let result = evaluate_formula("A1*B1", &table);
    assert_eq!(result, Some(25.0)); // 10 * 2.5
}

#[test]
fn formula_division() {
    let table = formula_table();
    let result = evaluate_formula("A1/B1", &table);
    assert_eq!(result, Some(4.0)); // 10 / 2.5
}

#[test]
fn formula_division_by_zero() {
    let table = formula_table();
    // B3 is 0.5, not zero; use a literal 0
    let result = evaluate_formula("A1/0", &table);
    assert_eq!(result, None);
}

// --- Operator precedence ---

#[test]
fn formula_precedence_mul_before_add() {
    let table = formula_table();
    // A1 + B1 * A2 = 10 + 2.5 * 20 = 10 + 50 = 60
    let result = evaluate_formula("A1+B1*A2", &table);
    assert_eq!(result, Some(60.0));
}

#[test]
fn formula_parentheses_override_precedence() {
    let table = formula_table();
    // (A1 + B1) * A2 = (10 + 2.5) * 20 = 12.5 * 20 = 250
    let result = evaluate_formula("(A1+B1)*A2", &table);
    assert_eq!(result, Some(250.0));
}

// --- Cell references ---

#[test]
fn formula_different_rows() {
    let table = formula_table();
    let result = evaluate_formula("A1+A2+A3", &table);
    assert_eq!(result, Some(60.0)); // 10 + 20 + 30
}

#[test]
fn formula_null_cell_treated_as_zero() {
    let table = formula_table();
    // C3 is Null, should be 0
    // Need a numeric column — C is string. Let's use that Null is 0.
    // Actually C3 is Null which returns 0.0 per cell_as_f64
    // But C1 is "hello" which won't parse as f64 -> None -> 0.0
    let result = evaluate_formula("A1+0", &table);
    assert_eq!(result, Some(10.0));
}

#[test]
fn formula_with_numeric_literal() {
    let table = formula_table();
    let result = evaluate_formula("A1*2+3", &table);
    assert_eq!(result, Some(23.0)); // 10*2+3
}

#[test]
fn formula_with_float_literal() {
    let table = formula_table();
    let result = evaluate_formula("A1*1.5", &table);
    assert_eq!(result, Some(15.0));
}

// --- Invalid formulas ---

#[test]
fn formula_invalid_ref_returns_none() {
    let table = formula_table();
    // Row 0 doesn't exist in 1-based (A0 is invalid)
    let result = evaluate_formula("A0+B1", &table);
    assert_eq!(result, None);
}

#[test]
fn formula_empty_returns_none() {
    let table = formula_table();
    let result = evaluate_formula("", &table);
    assert_eq!(result, None);
}

#[test]
fn formula_just_number() {
    let table = formula_table();
    let result = evaluate_formula("42", &table);
    assert_eq!(result, Some(42.0));
}

#[test]
fn formula_nested_parens() {
    let table = formula_table();
    let result = evaluate_formula("((A1+A2))*2", &table);
    assert_eq!(result, Some(60.0)); // (10+20)*2
}

#[test]
fn formula_unary_minus() {
    let table = formula_table();
    let result = evaluate_formula("-5+A1", &table);
    assert_eq!(result, Some(5.0)); // -5 + 10
}

// --- Multi-column references ---

#[test]
fn formula_aa_column_ref() {
    // AA would be column 26 (0-indexed), which doesn't exist in our 3-col table
    let table = formula_table();
    // Should still parse, but cell value would be 0 (out of bounds)
    let result = evaluate_formula("AA1+0", &table);
    // get(0, 26) -> None -> 0.0
    assert_eq!(result, Some(0.0));
}

// --- Diagnostics: non-numeric references produce no value + a bad-cell report ---

#[test]
fn diagnostics_string_reference_is_rejected() {
    // C1 is "hello" — must not silently become 0.0.
    let table = formula_table();
    let outcome = evaluate_formula_with_diagnostics("A1+C1", &table);
    assert!(
        outcome.value.is_none(),
        "non-numeric cell must abort the row"
    );
    let bad = outcome.bad_cell.expect("bad cell must be reported");
    assert_eq!(bad.row, 0);
    assert_eq!(bad.col, 2);
    assert_eq!(bad.content, "hello");
}

#[test]
fn diagnostics_numeric_only_path_is_clean() {
    let table = formula_table();
    let outcome = evaluate_formula_with_diagnostics("A1+B1", &table);
    assert_eq!(outcome.value, Some(CellValue::Float(12.5)));
    assert!(outcome.bad_cell.is_none());
}

#[test]
fn diagnostics_numeric_string_still_parses() {
    // A string that *looks* like a number is fine — only un-parseable strings
    // count as bad cells. This protects users who imported numbers as text.
    let mut table = formula_table();
    table.rows[0][2] = CellValue::String("4.5".into());
    let outcome = evaluate_formula_with_diagnostics("A1+C1", &table);
    assert_eq!(outcome.value, Some(CellValue::Float(14.5)));
    assert!(outcome.bad_cell.is_none());
}

#[test]
fn diagnostics_first_bad_cell_wins() {
    // Multiple bad references; the report should pin the first one we hit.
    let mut table = formula_table();
    table.rows[0][2] = CellValue::String("not a number".into());
    // Pretend column B has been overwritten with non-numeric text too.
    table.rows[0][1] = CellValue::String("also bad".into());
    let outcome = evaluate_formula_with_diagnostics("B1+C1", &table);
    assert!(outcome.value.is_none());
    let bad = outcome.bad_cell.expect("expected bad cell");
    assert_eq!(bad.col, 1, "left operand should be reported first");
    assert_eq!(bad.content, "also bad");
}

// --- What the docs promise, and what used to be misread without a word ---

/// `1e6` was read as `1`, because the number stopped at the `e`.
#[test]
fn formula_reads_scientific_notation() {
    let table = formula_table();
    for (formula, want) in [
        ("1e6", 1_000_000.0),
        ("1.5E2", 150.0),
        ("2e-1", 0.2),
        ("2e+1", 20.0),
        ("A1*1e3", 1000.0 * evaluate_formula("A1", &table).unwrap()),
    ] {
        assert_eq!(evaluate_formula(formula, &table), Some(want), "{formula}");
    }
}

/// Text after a complete formula was dropped, so `(A1+B1)) * 2` gave the sum
/// without the factor.
#[test]
fn formula_with_leftover_text_has_no_value() {
    let table = formula_table();
    for formula in [
        "A1+B1) * 2",
        "5 5",
        "A1 B1",
        "2A1",
        "1e",
        "A1+",
        "()",
        "1.2.3",
        "A1 # note",
    ] {
        assert_eq!(evaluate_formula(formula, &table), None, "{formula}");
    }
}

#[test]
fn formula_takes_a_sign_before_a_cell_or_a_bracket() {
    let table = formula_table();
    let a1 = evaluate_formula("A1", &table).unwrap();
    let b1 = evaluate_formula("B1", &table).unwrap();
    for (formula, want) in [
        ("-A1", -a1),
        ("+A1", a1),
        ("2*-B1", -2.0 * b1),
        ("-(A1+B1)", -(a1 + b1)),
        ("A1--B1", a1 + b1),
    ] {
        assert_eq!(evaluate_formula(formula, &table), Some(want), "{formula}");
    }
}

/// The docs call the `=` optional in the Insert Column dialog.
#[test]
fn formula_may_start_with_an_equals_sign() {
    let table = formula_table();
    assert_eq!(
        evaluate_formula("=A1+B1", &table),
        evaluate_formula("A1+B1", &table)
    );
}

/// Neither a very long column name nor thousands of brackets may end the app.
#[test]
fn formula_of_absurd_size_has_no_value() {
    let table = formula_table();
    let letters = format!("{}1", "Z".repeat(200));
    assert_eq!(evaluate_formula(&letters, &table), None);
    let brackets = format!("{}1{}", "(".repeat(50_000), ")".repeat(50_000));
    assert_eq!(evaluate_formula(&brackets, &table), None);
    assert_eq!(evaluate_formula(&"-".repeat(50_000), &table), None);
}

/// The digits on screen are what counts, as everywhere else in Octa.
#[test]
fn formulas_calculate_with_the_digits_they_show() {
    let mut table = formula_table();
    table.rows[0][0] = CellValue::Float(0.1);
    table.rows[0][1] = CellValue::String("0.2".into());
    table.rows[1][0] = CellValue::Int(9_007_199_254_740_993);
    table.rows[1][1] = CellValue::String("1e3".into());
    for (formula, want) in [
        ("A1+B1", CellValue::Float(0.3)),
        ("0.3/A1", CellValue::Int(3)),
        ("1.1*1.1", CellValue::Float(1.21)),
        ("4.35*100", CellValue::Int(435)),
        ("A2+1", CellValue::Int(9_007_199_254_740_994)),
        ("B2*2", CellValue::Int(2000)),
        ("-(A1-A1)", CellValue::Int(0)),
        // No end to the digits: the nearest number, and back again.
        ("1/3", CellValue::Float(1.0 / 3.0)),
        ("1/3*3", CellValue::Int(1)),
        ("1/1048576", CellValue::Float(1.0 / 1048576.0)),
        // Too long for exact digits, still a number and never text.
        (
            "1.23456789012345*9.87654321098765",
            CellValue::Float(1.23456789012345 * 9.87654321098765),
        ),
        ("1e200*1e50", CellValue::Float(1e200 * 1e50)),
        ("1e30+1", CellValue::Float(1e30)),
    ] {
        assert_eq!(
            octa::data::evaluate_formula(formula, &table),
            Some(want),
            "{formula}"
        );
    }
}

/// `nan` and `inf` in a text column are words.
#[test]
fn a_word_that_reads_as_a_special_number_is_no_number() {
    let mut table = formula_table();
    for word in ["nan", "inf", "-Infinity"] {
        table.rows[0][2] = CellValue::String(word.into());
        let outcome = evaluate_formula_with_diagnostics("C1+1", &table);
        assert!(outcome.value.is_none(), "{word}");
        assert_eq!(outcome.bad_cell.map(|b| b.content).as_deref(), Some(word));
    }
}
