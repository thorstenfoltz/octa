//! Tests for the GUI side of the header actions. Included via `#[path]`
//! from `header_rows.rs`.

use octa::data::{CellValue, ColumnInfo, DataTable};

use crate::app::state::OctaApp;

/// Use as header row re-checks dates; a column mixing zones stays text and
/// gets the banner opening the file would give it.
#[test]
fn a_column_mixing_zones_gets_the_banner_after_use_as_header_row() {
    let settings = octa::ui::settings::AppSettings {
        detect_dates_on_load: true,
        ..Default::default()
    };
    let mut app = OctaApp::new(vec![], settings, octa::ui::settings::IconVariant::Rose);
    let s = |v: &str| CellValue::String(v.into());
    app.tabs[app.active_tab].table = DataTable {
        columns: ["column_1", "column_2"]
            .iter()
            .map(|n| ColumnInfo {
                name: (*n).into(),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows: vec![
            vec![s("id"), s("when")],
            vec![s("a"), s("2020-07-01 07:35:48 UTC")],
            vec![s("b"), s("2020-07-01 09:35:48")],
        ],
        ..DataTable::empty()
    };
    // As drawn: every row on screen, so no filter blocks the action.
    app.tabs[app.active_tab].filtered_rows = vec![0, 1, 2];
    // A machine with no file dialog (CI) starts with a warning about that.
    app.status_message = None;
    app.apply_header_rows(0, 0);
    assert_eq!(app.status_message, None);
    let warning = app
        .pending_date_parse_warning
        .as_ref()
        .expect("the banner names the column");
    let named: Vec<(usize, &str)> = warning
        .zones
        .iter()
        .map(|z| (z.col, z.column_name.as_str()))
        .collect();
    assert_eq!(named, [(1, "when")]);
    assert_eq!(warning.tab_idx, app.active_tab);
}
