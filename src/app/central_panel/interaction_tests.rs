use super::*;
use octa::data::{ColumnInfo, DataTable};

fn app(names: &[&str]) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let mut table = DataTable::empty();
    table.columns = names
        .iter()
        .map(|n| ColumnInfo {
            name: (*n).into(),
            data_type: "Utf8".into(),
        })
        .collect();
    app.tabs[app.active_tab].table = table;
    app
}

fn rename(app: &mut OctaApp, col: usize, to: &str) {
    let interaction = ui::table_view::TableInteraction {
        rename_column: Some((col, to.into())),
        ..Default::default()
    };
    app.handle_table_interaction(interaction, &egui::Context::default());
}

fn names(app: &OctaApp) -> Vec<String> {
    let tab = &app.tabs[app.active_tab];
    tab.table.columns.iter().map(|c| c.name.clone()).collect()
}

/// Typing a name another column has into a header made two columns of one
/// name, which a saved file, a recipe and SQL cannot tell apart.
#[test]
fn a_header_renamed_to_a_name_in_use_keeps_its_name_and_says_why() {
    let mut app = app(&["id", "amount", "status"]);
    rename(&mut app, 1, "status");
    assert_eq!(names(&app), ["id", "amount", "status"]);
    let said = app.status_message.as_ref().map(|(m, _)| m.clone());
    assert_eq!(said, Some(octa::i18n::t("hashcols.name_taken")));

    rename(&mut app, 1, "total");
    assert_eq!(names(&app), ["id", "total", "status"]);
}
