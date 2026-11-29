use super::*;
use crate::ui::settings::AppSettings;
use crate::ui::settings::chat_profiles::seed_profile_from_legacy;

/// Edit shows a profile's own limits and folder, and saving the form unchanged
/// gives the same profile back: the thousands separator the form writes is
/// read again, and an empty field stays "use the general value".
#[test]
fn the_form_keeps_a_profiles_own_limits_and_folder() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    let own = ChatModelProfile {
        max_tokens: Some(32_000),
        max_tool_iterations: Some(5),
        result_row_limit: Some(1_500),
        unlimited_rows: true,
        export_dir: "/data/exports".to_string(),
        ..seed_profile_from_legacy(&AppSettings::default())
    };
    let plain = ChatModelProfile {
        id: "plain".to_string(),
        ..seed_profile_from_legacy(&AppSettings::default())
    };
    dialog.draft.chat_profiles = vec![own.clone(), plain.clone()];

    dialog.load_chat_profile_form(0);
    assert_eq!(dialog.chat_profile_form_max_tokens, "32,000");
    assert_eq!(dialog.profile_from_form(), own);

    dialog.load_chat_profile_form(1);
    assert!(dialog.chat_profile_form_row_limit.is_empty());
    assert_eq!(dialog.profile_from_form(), plain);

    // Many rounds are allowed, but not without end.
    dialog.chat_profile_form_max_iterations = "400".to_string();
    assert_eq!(dialog.profile_from_form().max_tool_iterations, Some(400));
    dialog.chat_profile_form_max_iterations = "5,000".to_string();
    assert_eq!(dialog.profile_from_form().max_tool_iterations, Some(1000));
}

/// The user's report: a working test read "Connection OK OK".
#[test]
fn a_test_that_worked_says_ok_once() {
    let ok = crate::i18n::t("db.test_ok");
    for reply in ["OK", "ok", " OK. ", "Ok!", ""] {
        assert_eq!(test_ok_message(reply), ok, "{reply:?}");
    }
    assert_eq!(test_ok_message("Hello"), format!("{ok} Hello"));
}

fn profile_list(dialog: &mut SettingsDialog, ui: &mut egui::Ui) {
    dialog.chat_profile_list(ui);
}

#[test]
fn the_arrows_move_a_chat_profile() {
    let h = crate::ui::reorder::testing::Harness::new();
    let mut dialog = SettingsDialog::default();
    dialog.draft.chat_profiles = ["a", "b", "c"]
        .map(|n| ChatModelProfile {
            id: n.into(),
            name: n.into(),
            ..seed_profile_from_legacy(&AppSettings::default())
        })
        .to_vec();
    let downs = h.arrows(&mut dialog, profile_list, false);
    h.click(&mut dialog, profile_list, downs[0]);
    let order: Vec<&str> = dialog
        .draft
        .chat_profiles
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(order, ["b", "a", "c"]);
}
