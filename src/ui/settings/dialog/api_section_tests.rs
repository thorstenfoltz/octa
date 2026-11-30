use super::*;

fn api_list(dialog: &mut SettingsDialog, ui: &mut egui::Ui) {
    dialog.api_connection_list(ui);
}

#[test]
fn the_arrows_move_an_endpoint() {
    let h = crate::ui::reorder::testing::Harness::new();
    let mut dialog = SettingsDialog::default();
    dialog.draft.api_connections = ["a", "b", "c"]
        .map(|n| crate::api::ApiConnection {
            id: n.into(),
            name: n.into(),
            base_url: "https://api.example.com".into(),
            ..Default::default()
        })
        .to_vec();
    let ups = h.arrows(&mut dialog, api_list, true);
    h.click(&mut dialog, api_list, ups[2]);
    let order: Vec<&str> = dialog
        .draft
        .api_connections
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(order, ["a", "c", "b"]);
}

#[test]
fn an_endpoint_name_already_saved_is_refused_ignoring_case() {
    let mut dialog = SettingsDialog::default();
    dialog.draft.api_connections = vec![crate::api::ApiConnection {
        id: "api-1".into(),
        name: "Orders".into(),
        base_url: "https://api.example.com".into(),
        ..Default::default()
    }];
    dialog.api_form_name = "orders".into();
    dialog.api_form_base_url = "https://other.example.com".into();
    assert!(!dialog.save_api_form(), "a second Orders was saved");
    assert_eq!(dialog.draft.api_connections.len(), 1);
}
