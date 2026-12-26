use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};

fn table(values: &[&str]) -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "weight".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "n".into(),
                data_type: "Int64".into(),
            },
        ],
        rows: values
            .iter()
            .map(|v| vec![CellValue::String(v.to_string()), CellValue::Int(1)])
            .collect(),
        ..DataTable::empty()
    }
}

#[test]
fn a_column_written_with_units_starts_on_the_cells_and_their_quantity() {
    let tbl = table(&["12 kg", "3 kg", "7.5 kg", "1 kg"]);
    let st = ConvertUnitsState::new(&tbl, Some(0));
    assert_eq!(st.source, Source::InCells);
    let to = st.to.expect("a target of the same quantity");
    assert_eq!(to.quantity, Quantity::Mass);
    assert_ne!(to.id, "kg");
    assert!(st.spec().is_ok());
}

#[test]
fn a_number_column_starts_on_one_unit_and_asks_for_it() {
    let tbl = table(&["a", "b", "c"]);
    let mut st = ConvertUnitsState::new(&tbl, Some(1));
    assert_eq!(st.source, Source::Fixed);
    assert_eq!(st.spec().unwrap_err(), t("unitconv.why_from"));
    st.from = unit_convert::unit_by_id("kg");
    st.to = unit_convert::unit_by_id("m");
    assert_eq!(st.spec().unwrap_err(), t("unitconv.err_other_quantity"));
    st.to = unit_convert::unit_by_id("lb");
    assert!(st.spec().is_ok());
    st.source = Source::Column;
    st.unit_col = Some(1);
    assert_eq!(st.spec().unwrap_err(), t("unitconv.err_same_column"));
}

/// Opening the window reads the column at once, on the thread that draws: a
/// panic there closed Octa with everything unsaved.
#[test]
fn it_opens_on_text_in_any_alphabet() {
    for v in ["\u{20ac}5", "Jos\u{e9}", "\u{fc}ber", "\u{65e5}\u{672c}"] {
        let st = ConvertUnitsState::new(&table(&[v; 12]), Some(0));
        assert_eq!(st.source, Source::Fixed, "{v}");
    }
}
