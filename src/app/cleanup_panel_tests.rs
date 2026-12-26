use super::*;
use octa::data::{CellValue, ColumnInfo};

/// Wait for the scan and return what the panel says without suggestions.
fn said_after(app: &mut OctaApp) -> &'static str {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.cleanup_panel.running.load(Ordering::Acquire) {
        assert!(std::time::Instant::now() < until, "the scan never ended");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.cleanup_panel.empty_text()
}

fn app_with(values: &[&str]) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let table = &mut app.tabs[0].table;
    table.columns = vec![ColumnInfo {
        name: "price".into(),
        data_type: "Utf8".into(),
    }];
    table.rows = values
        .iter()
        .map(|v| vec![CellValue::String((*v).into())])
        .collect();
    app
}

/// A price list with a euro sign broke the scan, and the panel then called the
/// table clean.
#[test]
fn a_table_is_only_called_clean_after_a_whole_scan() {
    let mut app = app_with(&["\u{20ac}5"; 12]);
    app.start_cleanup_scan(&egui::Context::default());
    assert_eq!(said_after(&mut app), "cleanup.none");

    // What a scan that broke, or was cancelled, leaves behind.
    app.cleanup_panel.finished.store(false, Ordering::Relaxed);
    assert_eq!(said_after(&mut app), "cleanup.unfinished");
}
