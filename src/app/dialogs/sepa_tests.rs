use super::*;
use octa::data::{CellValue, ColumnInfo};

fn table(cols: &[&str]) -> DataTable {
    DataTable {
        columns: cols
            .iter()
            .map(|c| ColumnInfo {
                name: c.to_string(),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows: vec![vec![CellValue::Null; cols.len()]],
        ..DataTable::empty()
    }
}

fn state(cols: &[&str]) -> SepaState {
    SepaState::new(&table(cols), Debtor::default(), Version::V03, "2026-12-04")
}

#[test]
fn columns_are_guessed_by_their_names_each_once() {
    let st = state(&[
        "Invoice",
        "Payee name",
        "IBAN",
        "Amount",
        "Verwendungszweck",
        "BIC",
    ]);
    assert_eq!(st.name.source, Source::Column(1));
    assert_eq!(st.iban.source, Source::Column(2));
    assert_eq!(st.amount.source, Source::Column(3));
    assert_eq!(st.reference.source, Source::Column(4));
    assert_eq!(st.bic.source, Source::Column(5));
    assert_eq!(st.end_to_end.source, Source::None);
    assert_eq!(st.version, Version::V03, "the kept format is the start");
}

#[test]
fn save_waits_for_the_three_required_fields_and_a_date() {
    let mut st = state(&["a", "b"]);
    assert_eq!(st.spec().unwrap_err(), t("bands.apply_why"));
    st.name.source = Source::Fixed;
    st.name.fixed = "Lieferant".into();
    st.iban.source = Source::Column(0);
    st.amount.source = Source::Column(1);
    let spec = st.spec().unwrap();
    assert_eq!(spec.name, Pick::Fixed("Lieferant".into()));
    assert_eq!(spec.bic, None);
    assert_eq!(spec.execution.to_string(), "2026-12-04");
    st.date = "soon".into();
    assert_eq!(st.spec().unwrap_err(), t("sepa.bad_date"));
}
