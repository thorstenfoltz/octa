use super::*;
use crate::i18n::t;
use crate::ui::settings::AppSettings;

#[test]
fn apply_keeps_settings_written_outside_the_dialog() {
    // The dialog opened, then the sidebar cleared a saved cloud secret and a
    // tab got pinned. Applying must not resurrect the secret or drop the pin.
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    dialog
        .draft
        .cloud_secrets
        .insert("conn".into(), "sekrit".into());
    dialog
        .seed
        .cloud_secrets
        .insert("conn".into(), "sekrit".into());

    let mut live = dialog.seed.clone();
    live.cloud_secrets.remove("conn");
    live.pinned_tabs.push("/data/sales.parquet".into());

    let mut applied = dialog.draft.clone();
    dialog.carry_external_edits(&mut applied, &live);

    assert!(applied.cloud_secrets.is_empty(), "cleared secret came back");
    assert_eq!(applied.pinned_tabs, live.pinned_tabs, "pin was reverted");
}

#[test]
fn apply_keeps_a_zoom_changed_behind_the_open_dialog() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    let mut live = dialog.seed.clone();
    live.zoom_percent = 150;

    let mut applied = dialog.draft.clone();
    dialog.carry_external_edits(&mut applied, &live);

    assert_eq!(applied.zoom_percent, 150);
}

/// Hide is a right-click in a side tree, which works while Settings is open.
/// Apply must not bring the hidden item back.
#[test]
fn apply_keeps_an_item_hidden_behind_the_open_dialog() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    let mut live = dialog.seed.clone();
    live.hidden_in_sidebar.insert("db:warehouse".into());

    let mut applied = dialog.draft.clone();
    dialog.carry_external_edits(&mut applied, &live);

    assert!(applied.hidden_in_sidebar.contains("db:warehouse"));
}

#[test]
fn apply_still_wins_for_fields_the_dialog_changed() {
    // Same contested field, but this time the user edited it in the dialog:
    // their choice must survive whatever the live settings hold.
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    dialog.draft.show_readonly_notice = false;

    let mut live = dialog.seed.clone();
    live.show_readonly_notice = true;

    let mut applied = dialog.draft.clone();
    dialog.carry_external_edits(&mut applied, &live);

    assert!(
        !applied.show_readonly_notice,
        "the dialog's own edit was lost"
    );
}

#[test]
fn reset_to_defaults_keeps_connections_and_secrets() {
    let mut settings = AppSettings {
        font_size: 22.0,
        grep_max_file_size_mb: 999,
        ..Default::default()
    };
    settings.cloud_secrets.insert("s3".into(), "sekrit".into());
    settings.pinned_tabs.push("/data/sales.parquet".into());
    settings.api_connections.push(crate::api::ApiConnection {
        id: "api-1".into(),
        name: "Weather".into(),
        ..Default::default()
    });
    settings.api_secrets.insert("api-1".into(), "token".into());
    settings.libraries.push(crate::sql::library::Library::new(
        "shop",
        crate::sql::library::LibrarySource::Local {
            path: "/data".into(),
            table: None,
        },
    ));

    let mut dialog = SettingsDialog::default();
    dialog.open(&settings);
    dialog.reset_draft();
    assert_eq!(dialog.draft.api_connections.len(), 1, "API endpoints kept");
    assert_eq!(
        dialog.draft.api_secrets.get("api-1").map(String::as_str),
        Some("token")
    );
    assert_eq!(dialog.draft.libraries.len(), 1, "libraries kept");

    assert_eq!(dialog.draft.font_size, AppSettings::default().font_size);
    assert_eq!(
        dialog.draft.cloud_secrets.get("s3").map(String::as_str),
        Some("sekrit"),
        "a reset must not orphan the keyring entry it cannot restore"
    );
    assert_eq!(dialog.draft.pinned_tabs.len(), 1);
}

// Lives here rather than in `settings/mod_tests.rs` because it reads
// `SettingsDialog`'s private buffer fields, which are visible only inside
// this module and its children.
#[test]
fn reset_to_defaults_re_seeds_every_buffer() {
    // Apply parses all the text buffers back over the draft, so any buffer
    // the reset forgets silently restores the old value.
    let settings = AppSettings {
        grep_max_file_size_mb: 999,
        excel_max_auto_sheets: 42,
        doc_max_auto_tables: 7,
        auto_save_interval_minutes: 17,
        ..Default::default()
    };

    let mut dialog = SettingsDialog::default();
    dialog.open(&settings);
    assert_eq!(dialog.grep_max_file_size_buf, "999");
    dialog.reset_draft();

    let d = AppSettings::default();
    assert_eq!(
        dialog.grep_max_file_size_buf,
        d.grep_max_file_size_mb.to_string()
    );
    assert_eq!(
        dialog.excel_max_auto_sheets_buf,
        d.excel_max_auto_sheets.to_string()
    );
    assert_eq!(
        dialog.doc_max_auto_tables_buf,
        d.doc_max_auto_tables.to_string()
    );
    assert_eq!(
        dialog.auto_save_interval_buf,
        d.auto_save_interval_minutes.to_string()
    );
}

/// A connection typed into the form and never saved with its own button is
/// saved by Apply, not dropped without a word.
#[test]
fn apply_saves_the_connection_still_in_the_form() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    dialog.cloud_form_kind = crate::cloud::CloudKind::S3;
    dialog.cloud_form_name = "Reports".into();
    dialog.cloud_form_bucket = "reports-bucket".into();

    assert!(dialog.save_pending_forms());
    let saved: Vec<_> = dialog
        .draft
        .cloud_connections
        .iter()
        .map(|c| (c.name.as_str(), c.bucket.as_str()))
        .collect();
    assert_eq!(saved, vec![("Reports", "reports-bucket")]);
    assert!(dialog.cloud_form_name.is_empty(), "the form is done with");
}

/// A form that cannot be saved yet keeps the dialog open, with the form
/// shown and its reason in it, instead of Apply quietly losing the edit.
#[test]
fn apply_waits_for_a_form_that_cannot_be_saved() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    dialog.cloud_form_bucket = "no-name-yet".into();
    dialog.db_form_host = "db.example.com".into();

    assert!(!dialog.save_pending_forms());
    assert!(dialog.draft.cloud_connections.is_empty());
    assert!(dialog.draft.db_connections.is_empty());
    assert_eq!(dialog.cloud_form_bucket, "no-name-yet", "the edit is kept");
    assert!(dialog.cloud_secret_status_msg.is_some());
    assert_eq!(
        dialog.db_test_msg,
        Some((false, crate::i18n::t("db.need_fields")))
    );
    assert!(dialog.focus_cloud_form, "the form opens to show why");
}

/// Nothing typed anywhere: Apply has nothing to save and goes ahead.
#[test]
fn apply_with_empty_forms_goes_ahead() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    assert!(dialog.save_pending_forms());
    assert!(dialog.draft.cloud_connections.is_empty());
}

#[test]
fn the_refresh_field_refuses_zero_and_keeps_the_last_good_number() {
    let mut form = super::online_data_section::OnlineForm::default();
    let mut s = crate::reference::SourceSettings::default();
    assert!(
        form.take_every(crate::reference::Dataset::Inflation, "0", &mut s)
            .is_err()
    );
    assert_eq!(s.every, 1);
    assert!(
        form.take_every(crate::reference::Dataset::Inflation, " 3 ", &mut s)
            .is_ok()
    );
    assert_eq!(s.every, 3);
    assert!(
        form.take_every(crate::reference::Dataset::Inflation, "drei", &mut s)
            .is_err()
    );
    assert_eq!(s.every, 3);
}

/// Click the bottom-row button labelled `key` and return what `show` gave.
fn click_button(dialog: &mut SettingsDialog, key: &str) -> Option<AppSettings> {
    let ctx = egui::Context::default();
    let frame = |dialog: &mut SettingsDialog, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut applied = None;
        let mut full = ctx.run_ui(input, |ui| applied = dialog.show(ui.ctx(), None));
        full.textures_delta.clear();
        (full, applied)
    };
    let mut target = None;
    for _ in 0..3 {
        let (full, _) = frame(dialog, Vec::new());
        // The lowest one: a section higher up may hold a button of that name.
        target = full
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == crate::i18n::t(key) => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .max_by(|a, b| a.y.total_cmp(&b.y));
    }
    let pos = target.expect("the button is drawn");
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(dialog, vec![egui::Event::PointerMoved(pos), press(true)]);
    frame(dialog, vec![press(false)]).1
}

#[test]
fn save_commits_and_keeps_the_window_open_apply_closes_it() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    assert!(
        click_button(&mut dialog, "common.save").is_some(),
        "Save committed nothing"
    );
    assert!(dialog.open, "Save closed the window");
    assert!(click_button(&mut dialog, "common.apply").is_some());
    assert!(!dialog.open, "Apply left the window open");
}

/// After Save the window stays open: the next Save compares against what
/// was just committed, so a zoom changed since survives and an icon, font
/// or theme already applied is not applied again.
#[test]
fn save_rebases_the_window_on_what_it_committed() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings {
        zoom_percent: 150,
        ..AppSettings::default()
    });
    // Reset to defaults put the zoom back to 100 and flagged the rest.
    dialog.draft.zoom_percent = 100;
    dialog.icon_changed = true;
    dialog.font_changed = true;
    dialog.theme_changed = true;
    let committed = dialog.draft.clone();
    dialog.rebase(&committed, Ok(()));
    assert!(!dialog.icon_changed && !dialog.font_changed && !dialog.theme_changed);

    // The zoom keys move it on while the window is open, then Save again.
    let mut live = committed.clone();
    live.zoom_percent = 120;
    let mut applied = dialog.draft.clone();
    dialog.carry_external_edits(&mut applied, &live);
    assert_eq!(applied.zoom_percent, 120, "the second Save undid the zoom");
}

/// Every text the dialog draws in one frame.
fn drawn_texts(dialog: &mut SettingsDialog) -> Vec<String> {
    let ctx = egui::Context::default();
    let mut texts = Vec::new();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            dialog.show(ui.ctx(), None);
        });
        full.textures_delta.clear();
        texts = full
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
    }
    texts
}

/// The user's ask: Save says that it saved, or why it could not.
#[test]
fn save_says_whether_the_settings_were_written() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    let saved = crate::i18n::t("settings.saved");
    assert!(!drawn_texts(&mut dialog).contains(&saved));

    let committed = dialog.draft.clone();
    dialog.rebase(&committed, Ok(()));
    assert!(drawn_texts(&mut dialog).contains(&saved));

    let error = "Could not write /cfg/settings.toml: disk full".to_string();
    dialog.rebase(&committed, Err(error.clone()));
    let texts = drawn_texts(&mut dialog);
    assert!(texts.contains(&error), "the error is not shown");
    assert!(!texts.contains(&saved));

    // Opening the window again starts without either.
    dialog.open(&AppSettings::default());
    assert!(!drawn_texts(&mut dialog).contains(&error));
}

#[test]
fn apply_refuses_an_endpoint_form_whose_name_is_taken() {
    let mut dialog = SettingsDialog::default();
    let settings = AppSettings {
        api_connections: vec![crate::api::ApiConnection {
            id: "api-1".into(),
            name: "Orders".into(),
            base_url: "https://api.example.com".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    dialog.open(&settings);
    dialog.api_form_name = "ORDERS".into();
    dialog.api_form_base_url = "https://other.example.com".into();
    assert!(!dialog.save_pending_forms(), "Apply went ahead");
    assert!(dialog.focus_api_section);
}

/// Each saved list with many rows, its Edit label and the heading of the
/// form under it.
type LongList = (
    fn(&mut SettingsDialog),
    fn(&mut SettingsDialog, &mut egui::Ui),
    &'static str,
    &'static str,
);

/// Enough rows to push the form under a 300 px view.
fn names() -> impl Iterator<Item = String> {
    (0..30).map(|i| format!("entry {i}"))
}

fn long_lists() -> Vec<LongList> {
    vec![
        (
            |d| {
                d.draft.db_connections = names()
                    .map(|n| {
                        crate::db::DbConnection::file(
                            n.clone(),
                            &n,
                            crate::db::DbEngine::DuckDb,
                            "/tmp/x.duckdb",
                            false,
                        )
                    })
                    .collect();
            },
            |d, ui| d.db_section_body(ui),
            "cloud.edit",
            "db.edit_connection",
        ),
        (
            |d| {
                d.draft.cloud_connections = names()
                    .map(|n| crate::cloud::CloudConnection {
                        id: n.clone(),
                        name: n,
                        bucket: "b".into(),
                        ..Default::default()
                    })
                    .collect();
            },
            |d, ui| d.cloud_section_body(ui),
            "cloud.edit",
            "cloud.edit_connection",
        ),
        (
            |d| {
                d.draft.api_connections = names()
                    .map(|n| crate::api::ApiConnection {
                        id: n.clone(),
                        name: n,
                        base_url: "https://api.example.com".into(),
                        ..Default::default()
                    })
                    .collect();
            },
            |d, ui| d.api_section_body(ui),
            "api.edit",
            "api.form_edit",
        ),
        (
            |d| {
                d.draft.libraries = names()
                    .map(|n| {
                        crate::sql::library::Library::new(
                            &n,
                            crate::sql::library::LibrarySource::Db {
                                connection: "none".into(),
                                catalog: None,
                                schema: None,
                                table: None,
                            },
                        )
                    })
                    .collect();
            },
            |d, ui| d.library_section_body(ui),
            "library.edit",
            "library.form_edit",
        ),
        (
            |d| {
                d.draft.chat_profiles = names()
                    .map(|n| crate::ui::settings::chat_profiles::ChatModelProfile {
                        id: n.clone(),
                        name: n,
                        ..crate::ui::settings::chat_profiles::seed_profile_from_legacy(
                            &AppSettings::default(),
                        )
                    })
                    .collect();
            },
            |d, ui| d.chat_profiles_section(ui),
            "cloud.edit",
            "chat.edit_profile",
        ),
    ]
}

/// One frame of `draw` in a view 300 px tall: every painted text with its
/// rectangle and the clip it is painted in.
fn short_view_frame(
    ctx: &egui::Context,
    dialog: &mut SettingsDialog,
    draw: fn(&mut SettingsDialog, &mut egui::Ui),
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 900.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .auto_shrink([false; 2])
            .show(ui, |ui| draw(dialog, ui));
    });
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.visual_bounding_rect(),
                cs.clip_rect,
            )),
            _ => None,
        })
        .collect()
}

fn shown(texts: &[(String, egui::Rect, egui::Rect)], text: &str) -> Option<egui::Rect> {
    texts
        .iter()
        .find(|(s, rect, clip)| s == text && clip.expand(1.0).contains_rect(*rect))
        .map(|(_, rect, _)| *rect)
}

/// The user's report (2026-12-03): with many saved connections, Edit opened
/// the form below the last row, out of sight, so it seemed to do nothing.
#[test]
fn edit_in_a_long_list_brings_its_form_into_view() {
    for (seed, draw, edit, heading) in long_lists() {
        let ctx = egui::Context::default();
        let mut dialog = SettingsDialog::default();
        seed(&mut dialog);
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = short_view_frame(&ctx, &mut dialog, draw, Vec::new());
        }
        assert!(
            shown(&texts, &t(heading)).is_none(),
            "{heading}: the list is not long enough to hide the form"
        );
        let at = shown(&texts, &t(edit))
            .unwrap_or_else(|| panic!("{edit}: no Edit button in view"))
            .center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        short_view_frame(&ctx, &mut dialog, draw, vec![egui::Event::PointerMoved(at)]);
        short_view_frame(&ctx, &mut dialog, draw, vec![press(true)]);
        short_view_frame(&ctx, &mut dialog, draw, vec![press(false)]);
        // The form opens over a few frames and the view scrolls after it.
        for _ in 0..60 {
            texts = short_view_frame(&ctx, &mut dialog, draw, Vec::new());
        }
        assert!(
            shown(&texts, &t(heading)).is_some(),
            "{heading}: Edit left the form out of sight"
        );
        assert!(
            !dialog.scroll_to_form,
            "{heading}: the scroll was never taken"
        );
    }
}
