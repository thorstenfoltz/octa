use super::*;
use octa::data::{ColumnInfo, SearchMode};

fn table(values: &[&str]) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "a".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = values
        .iter()
        .map(|v| vec![CellValue::String((*v).into())])
        .collect();
    t
}

/// Draw until the diff is there. Usually one frame, but on a busy machine the
/// hashing runs out of its time per frame and goes on in the next.
fn frame(ctx: &egui::Context, tab: &mut TabState) {
    for _ in 0..10 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            render(ui, tab, ThemeMode::Dark)
        });
        output.textures_delta.clear();
        if matches!(tab.compare_cache, Some(CompareCache::Rows(_))) {
            return;
        }
    }
}

fn cache(tab: &TabState) -> &RowDiffCache {
    match &tab.compare_cache {
        Some(CompareCache::Rows(c)) => c,
        _ => panic!("no row diff cached"),
    }
}

/// Two 20 MB Parquet files froze the window: every frame hashed every row
/// of both again.
#[test]
fn the_diff_is_worked_out_once_not_every_frame() {
    let mut tab = TabState::new(SearchMode::Plain);
    tab.table = table(&["x", "y"]);
    tab.compare_right_table = Some(Box::new(table(&["y", "z"])));
    let ctx = egui::Context::default();

    frame(&ctx, &mut tab);
    let c = cache(&tab);
    assert_eq!(
        (c.left_only.len(), c.right_only.len(), c.both.len()),
        (1, 1, 1)
    );
    let worked_out = c.both.as_ptr();
    frame(&ctx, &mut tab);
    assert_eq!(cache(&tab).both.as_ptr(), worked_out, "recomputed");

    // A changed right side is worked out again.
    tab.compare_right_table = Some(Box::new(table(&["x", "y"])));
    frame(&ctx, &mut tab);
    let c = cache(&tab);
    assert_eq!(
        (c.left_only.len(), c.right_only.len(), c.both.len()),
        (0, 0, 2)
    );
}

/// Hashing goes a slice at a time, so the window draws in between: hashed
/// once in one frame, two 20 MB Parquet files still held it a second.
#[test]
fn hashing_goes_a_slice_at_a_time() {
    let left = table(&["x", "y", "z"]);
    let right = table(&["y", "w"]);
    let key = RowDiffKey {
        left_cols: Vec::new(),
        right_cols: Vec::new(),
        left: generation(&left),
        right: generation(&right),
    };
    let mut job = RowDiffJob::new(&left, &right, key);
    job.slice = 1;
    let mut steps = 0;
    while !job.step(&left, &right, Duration::ZERO) {
        steps += 1;
        assert_eq!(job.done(), steps as f32 / 5.0);
    }
    assert_eq!(steps, 5, "one row per step");
    let c = job.finish(&left, &right);
    assert_eq!(
        (c.left_only.len(), c.right_only.len(), c.both.len()),
        (2, 1, 1)
    );
}
