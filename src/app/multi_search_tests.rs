use super::*;
use octa::data::{CellValue, ColumnInfo, DataTable};

fn app() -> OctaApp {
    OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    )
}

fn five_rows(path: &str) -> DataTable {
    DataTable {
        columns: vec![ColumnInfo {
            name: "a".into(),
            data_type: "Utf8".into(),
        }],
        rows: (0..5)
            .map(|i| vec![CellValue::String(i.to_string())])
            .collect(),
        source_path: Some(path.into()),
        ..DataTable::empty()
    }
}

/// Chosen places opens the Where window for a search; open tabs search at once.
#[test]
fn chosen_places_open_the_where_window() {
    let mut app = app();
    app.multi_search.query = "3".into();
    app.tabs[app.active_tab].table = five_rows("/x.csv");
    app.start_multi_search();
    assert_eq!(app.multi_search.results.lock().unwrap().len(), 1);
    assert!(app.run_flow.is_none());
    app.multi_search.scope = MultiSearchScope::Places;
    app.start_multi_search();
    assert!(
        app.run_flow
            .as_ref()
            .is_some_and(|f| f.work == octa::data::sources::Work::Search)
    );
}

/// A hit that waited for its file puts the cursor on its cell when the file
/// lands, and only then.
#[test]
fn a_waiting_hit_lands_on_its_cell() {
    let mut app = app();
    app.tabs[app.active_tab].table = five_rows("/x.csv");
    let wait = HitFocus {
        at: HitAt::Path("/x.csv".into()),
        row: 3,
        col: 0,
    };
    app.pending_hit = Some(wait.clone());
    app.focus_pending_hit(false);
    assert!(app.pending_hit.is_none(), "another file landing drops it");
    assert_eq!(app.tabs[app.active_tab].table_state.selected_cell, None);
    app.pending_hit = Some(wait);
    app.focus_pending_hit(true);
    assert_eq!(
        app.tabs[app.active_tab].table_state.selected_cell,
        Some((3, 0))
    );
}

#[test]
fn a_cloud_hit_waits_for_the_file_its_object_lands_as() {
    let mut app = app();
    app.pending_hit = Some(HitFocus {
        at: HitAt::Cloud {
            conn_id: "s3".into(),
            key: "data/a.csv".into(),
        },
        row: 1,
        col: 0,
    });
    app.retarget_cloud_hit("s3", "data/b.csv", std::path::Path::new("/tmp/b.csv"));
    assert!(matches!(
        app.pending_hit.as_ref().unwrap().at,
        HitAt::Cloud { .. }
    ));
    app.retarget_cloud_hit("s3", "data/a.csv", std::path::Path::new("/tmp/a.csv"));
    assert_eq!(
        app.pending_hit.as_ref().unwrap().at,
        HitAt::Path("/tmp/a.csv".into())
    );
}
