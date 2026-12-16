use super::*;
use octa::data::{CellValue, ColumnInfo};

/// `name` = apple pear plum, `qty` = 1 2 3, from `fruit.csv`.
fn fruit() -> DataTable {
    let text = |s: &str| CellValue::String(s.into());
    DataTable {
        columns: [("name", "Utf8"), ("qty", "Int64")]
            .map(|(name, data_type)| ColumnInfo {
                name: name.into(),
                data_type: data_type.into(),
            })
            .to_vec(),
        rows: vec![
            vec![text("apple"), CellValue::Int(1)],
            vec![text("pear"), CellValue::Int(2)],
            vec![text("plum"), CellValue::Int(3)],
        ],
        source_path: Some("fruit.csv".into()),
        ..DataTable::empty()
    }
}

/// The duplicates are found in the values on screen, edits included, so the
/// tab listing them must show those values too, not the ones loaded.
#[test]
fn the_duplicates_tab_shows_the_edited_values_it_matched() {
    let mut table = fruit();
    table.set(2, 0, CellValue::String("apple".into()));
    table.set(2, 1, CellValue::Int(30));
    let rows = find_duplicate_rows(&table, &[0]);
    assert_eq!(rows, [0, 2]);

    let tab = build_duplicates_table(&table, &rows, "name");
    assert_eq!(tab.row_count(), 2);
    assert_eq!(tab.get(1, 0), Some(&CellValue::String("apple".into())));
    assert_eq!(tab.get(1, 1), Some(&CellValue::Int(30)));
    // A tab of its own: no file behind it, nothing to save yet.
    assert_eq!(tab.source_path, None);
    assert!(!tab.is_modified());
    // The source keeps its edits pending.
    assert_eq!(table.rows[2][0], CellValue::String("plum".into()));
    assert_eq!(table.edits.len(), 2);
}

/// id,name,city / 1,Ann, / 1,,Oslo / 2,Bob,Rome in the app's first tab.
fn app_with_people() -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let s = |v: &str| {
        if v.is_empty() {
            CellValue::Null
        } else {
            CellValue::String(v.into())
        }
    };
    app.tabs[0].table = DataTable {
        columns: ["id", "name", "city"]
            .map(|name| ColumnInfo {
                name: name.into(),
                data_type: "Utf8".into(),
            })
            .to_vec(),
        rows: vec![
            vec![s("1"), s("Ann"), s("")],
            vec![s("1"), s(""), s("Oslo")],
            vec![s("2"), s("Bob"), s("Rome")],
        ],
        ..DataTable::empty()
    };
    app
}

#[test]
fn merge_mode_merges_as_one_undo_step() {
    let mut app = app_with_people();
    let mut draft = MergeRulesDraft::default();
    draft.fit(3);
    draft.rules[1] = octa::data::merge_duplicates::MergeRule::Longest;
    merge_duplicates(&mut app, &[0], &draft);
    // Recorded by name, the columns left on First kept out.
    let step = &app.tabs[0].recipe.last().expect("a recipe step").step;
    assert_eq!(
        step,
        &octa::data::recipe::RecipeStep::MergeDuplicates(octa::data::recipe::MergeDuplicates::new(
            vec!["id".into()],
            vec![(
                "name".into(),
                octa::data::merge_duplicates::MergeRule::Longest
            )],
            None,
        ))
    );
    let t = &app.tabs[0].table;
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.get(0, 1).map(|v| v.to_string()).as_deref(), Some("Ann"));
    assert_eq!(t.get(0, 2).map(|v| v.to_string()).as_deref(), Some("Oslo"));
    let status = &app.status_message.as_ref().unwrap().0;
    assert!(status.contains('2') && status.contains('1'), "{status}");
    app.do_undo();
    assert_eq!(app.tabs[0].table.row_count(), 3);
}

#[test]
fn merge_does_nothing_in_read_only_mode() {
    let mut app = app_with_people();
    app.readonly_mode = true;
    let mut draft = MergeRulesDraft::default();
    draft.fit(3);
    merge_duplicates(&mut app, &[0], &draft);
    assert_eq!(app.tabs[0].table.row_count(), 3);
}
