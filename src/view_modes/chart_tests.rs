use super::*;

/// Every length of number: the first group may be one, two or three digits.
#[test]
fn counts_are_grouped_in_threes_from_the_right() {
    for (n, shown) in [
        (0, "0"),
        (7, "7"),
        (24, "24"),
        (123, "123"),
        (1_234, "1,234"),
        (12_345, "12,345"),
        (123_456, "123,456"),
        (1_234_567, "1,234,567"),
    ] {
        assert_eq!(fmt_count(n), shown);
    }
}

/// A chart is worked out once, not on every frame, and again as soon as its
/// rows, its filter or its settings change, or it was out of sight.
#[test]
fn a_chart_is_worked_out_again_only_when_something_changed() {
    use octa::data::{CellValue, ColumnInfo};
    let mut tab = TabState::new(octa::data::SearchMode::Plain);
    tab.table.columns = ["x", "y"]
        .map(|n| ColumnInfo {
            name: n.into(),
            data_type: "Int64".into(),
        })
        .to_vec();
    tab.table.rows = (0..5)
        .map(|i| vec![CellValue::Int(i), CellValue::Int(i * 10)])
        .collect();
    tab.filtered_rows = (0..5).collect();
    let mut cfg = ChartConfig {
        kind: ChartKind::Scatter,
        x_col: Some(0),
        y_cols: vec![1],
        ..Default::default()
    };
    let limits = ChartLimits::default();
    let top = |tab: &mut TabState, cfg: &ChartConfig, pass| {
        let ChartData::Scatter { series, .. } = local_chart(tab, cfg, limits, pass).unwrap().data
        else {
            panic!("a scatter chart has points");
        };
        let ys = series[0].points.iter().map(|p| p[1]);
        ys.fold(f64::MIN, f64::max)
    };
    assert_eq!(top(&mut tab, &cfg, 1), 40.0);
    // Written behind the table's back, which nothing in Octa does: the only
    // way to see that the stored chart was used.
    tab.table.rows[4][1] = CellValue::Int(70);
    assert_eq!(top(&mut tab, &cfg, 2), 40.0, "not worked out again");
    assert_eq!(top(&mut tab, &cfg, 4), 70.0, "out of sight for a pass");
    tab.table.set(4, 1, CellValue::Int(90));
    assert_eq!(top(&mut tab, &cfg, 5), 90.0, "an edit");
    tab.filtered_rows = vec![0, 1, 2, 3, 0];
    assert_eq!(
        top(&mut tab, &cfg, 6),
        30.0,
        "another filter of the same size"
    );
    cfg.y_cols = vec![0];
    assert_eq!(top(&mut tab, &cfg, 7), 3.0, "another column");
}
