use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};

fn table() -> DataTable {
    DataTable {
        columns: vec![
            ColumnInfo {
                name: "name".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "n".into(),
                data_type: "Int64".into(),
            },
        ],
        rows: vec![vec![
            CellValue::String("M\u{fc}ller".into()),
            CellValue::Int(42),
        ]],
        ..DataTable::empty()
    }
}

#[test]
fn a_typed_width_wins_and_a_bad_one_keeps_the_last_good_one() {
    let mut d = FwfDraft::new(&table(), false);
    assert_eq!(d.width_bufs, vec!["6".to_string(), "2".to_string()]);
    d.width_bufs[0] = "10".into();
    d.sync_widths();
    assert_eq!(d.options().columns[0].width, 10);
    d.width_bufs[0] = "x".into();
    d.sync_widths();
    assert_eq!(d.options().columns[0].width, 10);
    d.width_bufs[0] = "0".into();
    d.sync_widths();
    assert_eq!(d.options().columns[0].width, 10);
}

#[test]
fn zeros_switch_off_when_a_column_turns_left() {
    let mut d = FwfDraft::new(&table(), false);
    d.columns[1].zeros = true;
    d.columns[1].right = false;
    d.sync_widths();
    assert!(!d.options().columns[1].zeros);
}

#[test]
fn the_section_draws_in_a_headless_frame() {
    let ctx = egui::Context::default();
    let mut d = FwfDraft::new(&table(), false);
    d.width_bufs[0] = "8".into();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        fwf_section(ui, &mut d, &table(), false);
    });
    out.textures_delta.clear();
    assert_eq!(d.options().columns[0].width, 8);
}
