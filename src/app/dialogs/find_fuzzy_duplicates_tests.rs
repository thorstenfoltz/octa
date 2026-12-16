use super::*;
use octa::data::fuzzy_duplicates::FuzzyCluster;

#[test]
fn clusters_become_sorted_groups() {
    let res = FuzzyResult {
        clusters: vec![
            FuzzyCluster {
                rows: vec![4, 1],
                score: 0.9,
            },
            FuzzyCluster {
                rows: vec![0, 2],
                score: 0.95,
            },
        ],
        compared_rows: 5,
        capped: false,
    };
    assert_eq!(fuzzy_groups(&res), vec![vec![0, 2], vec![1, 4]]);
}

/// name / Ann Lee / Bob / Ann  Lee in the app's first tab.
fn app_with_names() -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.tabs[0].table = DataTable {
        columns: vec![ColumnInfo {
            name: "name".into(),
            data_type: "Utf8".into(),
        }],
        rows: ["Ann Lee", "Bob", "Ann  Lee"]
            .map(|v| vec![CellValue::String(v.into())])
            .to_vec(),
        ..DataTable::empty()
    };
    app
}

#[test]
fn a_merge_waits_for_the_confirm_and_refuses_a_changed_table() {
    let mut app = app_with_names();
    let mut st = FuzzyDuplicatesState {
        out_merge: true,
        ..Default::default()
    };
    st.merge.fit(1);
    *st.result.lock().unwrap() = Some(FuzzyResult {
        clusters: vec![FuzzyCluster {
            rows: vec![0, 2],
            score: 0.97,
        }],
        compared_rows: 3,
        capped: false,
    });
    apply_output(&mut app, &mut st, &["name".to_string()]);
    assert_eq!(
        app.tabs[0].table.row_count(),
        3,
        "nothing merged before the confirm"
    );
    assert_eq!(st.pending_merge.as_ref().unwrap().rows, 2);

    // An edit in between: the scan's row numbers no longer hold.
    app.tabs[0].table.set(1, 0, CellValue::String("Rob".into()));
    confirm_merge(&mut app, &mut st);
    assert_eq!(app.tabs[0].table.row_count(), 3);
    assert!(st.pending_merge.is_none());
    assert!(st.error.is_some());
}

#[test]
fn a_confirmed_merge_is_one_undo_step() {
    let mut app = app_with_names();
    let mut st = FuzzyDuplicatesState {
        out_merge: true,
        ..Default::default()
    };
    st.merge.fit(1);
    st.pending_merge = Some(PendingMerge {
        tab: app.tabs[0].id,
        groups: vec![vec![0, 2]],
        rows: 2,
        row_count: 3,
        undo_len: app.tabs[0].table.undo_stack.len(),
    });
    confirm_merge(&mut app, &mut st);
    assert_eq!(app.tabs[0].table.row_count(), 2);
    app.do_undo();
    assert_eq!(app.tabs[0].table.row_count(), 3);
}
