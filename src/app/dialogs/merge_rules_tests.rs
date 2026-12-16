use super::*;

#[test]
fn the_draft_follows_the_column_count() {
    let mut d = MergeRulesDraft::default();
    d.fit(3);
    assert_eq!(d.rules, vec![MergeRule::First; 3]);
    d.rules[2] = MergeRule::Sum;
    d.fit(4);
    assert_eq!(d.rules[2], MergeRule::Sum);
    assert_eq!(d.rules.len(), 4);
    d.newest_by = Some(3);
    d.fit(2);
    assert_eq!((d.rules.len(), d.newest_by), (2, None));
}

#[test]
fn a_rule_that_no_longer_fits_falls_back_to_first() {
    let mut d = MergeRulesDraft {
        rules: vec![MergeRule::Newest],
        newest_by: None,
    };
    let t = octa::data::DataTable {
        columns: vec![octa::data::ColumnInfo {
            name: "a".into(),
            data_type: "Utf8".into(),
        }],
        ..octa::data::DataTable::empty()
    };
    d.drop_unfit(&t);
    assert_eq!(d.rules, vec![MergeRule::First]);
}

#[test]
fn the_list_draws_in_a_headless_frame() {
    let ctx = egui::Context::default();
    let t = octa::data::DataTable {
        columns: vec![
            octa::data::ColumnInfo {
                name: "a".into(),
                data_type: "Utf8".into(),
            },
            octa::data::ColumnInfo {
                name: "n".into(),
                data_type: "Int64".into(),
            },
        ],
        ..octa::data::DataTable::empty()
    };
    let mut d = MergeRulesDraft::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        merge_rules_ui(ui, "t", &mut d, &t);
    });
    out.textures_delta.clear();
    assert_eq!(d.rules.len(), 2);
}
