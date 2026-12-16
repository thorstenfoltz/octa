use super::*;

/// The worker converts a date column, keeps its nulls and hands back what
/// it held for undo; a text column comes back untouched.
#[test]
fn the_worker_converts_date_columns_and_keeps_the_old_values() {
    let s = |v: &str| CellValue::String(v.into());
    let dates = vec![s("15.04.2024"), CellValue::Null, s("01.12.2025")];
    let text = vec![s("Mortgage"), s("Debt collection"), CellValue::Null];
    let found = detect(
        vec![(0, "d".into()), (3, "p".into())],
        vec![dates.clone(), text],
    );
    assert_eq!(found.findings.promoted, [0]);
    assert_eq!(found.converted.len(), 1);
    let conv = &found.converted[0];
    assert_eq!(conv.col_idx, 0);
    assert_eq!(conv.data_type, date_infer::DATE_TYPE);
    assert_eq!(conv.old_values, dates);
    assert_eq!(
        conv.cells,
        [
            CellValue::Date("2024-04-15".into()),
            CellValue::Null,
            CellValue::Date("2025-12-01".into())
        ]
    );
    assert_eq!(conv.cells, conv.new_values);
}

/// Detect dates leaves a column mixing zones as text and names it.
#[test]
fn a_column_mixing_zones_stays_text_and_is_named() {
    let s = |v: &str| CellValue::String(v.into());
    let found = detect(
        vec![(0, "pickup".into())],
        vec![vec![s("2020-07-01 07:35:48 UTC"), s("2020-07-01 09:35:48")]],
    );
    assert!(found.converted.is_empty());
    assert_eq!(found.findings.mixed_zones.len(), 1);
    assert_eq!(found.findings.mixed_zones[0].column_name, "pickup");
    assert_eq!(found.findings.mixed_zones[0].mix.none, 1);
}

/// Cells the CSV reader typed alone count as text here too.
#[test]
fn typed_date_cells_in_a_text_column_are_read_as_text() {
    let found = detect(
        vec![(0, "pickup".into())],
        vec![vec![
            CellValue::String("2020-07-01 07:35:48 UTC".into()),
            CellValue::DateTime("2020-07-01 09:35:48 +02:00".into()),
        ]],
    );
    assert_eq!(found.findings.mixed_zones.len(), 1);
}
