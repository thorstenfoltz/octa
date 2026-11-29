use super::*;

#[test]
fn a_folder_is_stored_without_slashes_at_either_end() {
    assert_eq!(form_prefix("/home/anna/"), Some("home/anna/".to_string()));
    assert_eq!(form_prefix("team-a"), Some("team-a/".to_string()));
    assert_eq!(form_prefix("  /  "), None);
}

#[test]
fn an_sftp_form_saves_host_and_port_as_the_bucket() {
    let mut d = SettingsDialog {
        cloud_form_kind: CloudKind::Sftp,
        cloud_form_bucket: "files.example.com".into(),
        cloud_form_port: "2222".into(),
        cloud_form_prefix: "/upload".into(),
        ..Default::default()
    };
    assert_eq!(
        d.sftp_form_location(),
        Ok((
            "files.example.com:2222".to_string(),
            Some("upload/".to_string())
        ))
    );
    d.cloud_form_port = String::new();
    assert_eq!(d.sftp_form_location().unwrap().0, "files.example.com");
    d.cloud_form_port = "0".into();
    assert!(d.sftp_form_location().is_err());
    d.cloud_form_port = "22".into();
    d.cloud_form_bucket = " ".into();
    assert!(d.sftp_form_location().is_err());
}

/// Every text one frame of the section paints with the form open, with its
/// top edge.
fn section_texts(dialog: &mut SettingsDialog) -> Vec<(String, f32)> {
    let ctx = egui::Context::default();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        // The first frame takes this and opens the form for good.
        dialog.focus_cloud_form = true;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 2000.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| dialog.cloud_section_body(ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) => {
                Some((t.galley.text().to_string(), t.visual_bounding_rect().top()))
            }
            _ => None,
        })
        .collect()
}

fn top_of(texts: &[(String, f32)], key: &str) -> f32 {
    texts
        .iter()
        .find(|(s, _)| *s == t(key))
        .unwrap_or_else(|| panic!("{key} is not painted: {texts:?}"))
        .1
}

#[test]
fn the_secret_comes_before_save_connection() {
    // Save connection stores the secret typed into the form, so the secret
    // has to be filled in first, not found under the button.
    for (kind, label) in [
        (CloudKind::S3, "cloud.secret"),
        (CloudKind::Sftp, "db.ssh_password"),
        (CloudKind::WebDav, "cloud.webdav_password"),
    ] {
        let mut dialog = SettingsDialog {
            cloud_form_kind: kind,
            // SFTP's default, the SSH agent, needs no secret at all.
            cloud_form_ssh_auth: SshAuth::Password,
            ..Default::default()
        };
        let texts = section_texts(&mut dialog);
        assert!(
            top_of(&texts, label) < top_of(&texts, "cloud.save_connection"),
            "{kind:?}: the secret comes after Save connection"
        );
    }
}

#[test]
fn the_secret_field_sits_beside_its_label() {
    // It sat two rows under a "Secret" heading (S3 put Access key ID in
    // between), named only by the placeholder inside it.
    for (kind, label) in [
        (CloudKind::S3, "cloud.secret"),
        (CloudKind::AzureBlob, "cloud.secret"),
        (CloudKind::Sftp, "db.ssh_password"),
        (CloudKind::WebDav, "cloud.webdav_password"),
    ] {
        let mut dialog = SettingsDialog {
            cloud_form_kind: kind,
            cloud_form_ssh_auth: SshAuth::Password,
            // A typed secret paints as a row of mask characters.
            cloud_form_secret: "typed".into(),
            ..Default::default()
        };
        let texts = section_texts(&mut dialog);
        let mask = egui::epaint::text::PASSWORD_REPLACEMENT_CHAR
            .to_string()
            .repeat(5);
        let field = texts
            .iter()
            .find(|(s, _)| *s == mask)
            .unwrap_or_else(|| panic!("{kind:?}: no secret field painted: {texts:?}"))
            .1;
        let label = top_of(&texts, label);
        // Same row: rows are ~30 px apart, and the mask's dots sit a few
        // pixels lower in their line than letters do.
        assert!(
            (field - label).abs() < 8.0,
            "{kind:?}: label at {label}, its field at {field}"
        );
    }
}

#[test]
fn the_form_heading_says_add_or_edit() {
    let count =
        |texts: &[(String, f32)], key: &str| texts.iter().filter(|(s, _)| *s == t(key)).count();
    let texts = section_texts(&mut SettingsDialog::default());
    assert_eq!(count(&texts, "cloud.add_connection"), 1, "{texts:?}");
    // The old heading promised editing in a place that only adds.
    assert!(!texts.iter().any(|(s, _)| s == "Add or edit a connection"));
    assert_eq!(count(&texts, "cloud.edit_connection"), 0);

    let texts = section_texts(&mut SettingsDialog {
        cloud_form_id: "probe".into(),
        ..Default::default()
    });
    assert_eq!(count(&texts, "cloud.edit_connection"), 1, "{texts:?}");
    assert_eq!(count(&texts, "cloud.add_connection"), 0);
}

/// A connection's own Parallel connections number: empty leaves it to
/// Settings, a whole number from 1 is kept and comes back for editing, and
/// anything else is refused with the reason instead of being saved.
#[test]
fn a_connection_keeps_its_own_parallel_number_and_refuses_a_bad_one() {
    assert_eq!(parse_parallel(""), Ok(None));
    assert_eq!(parse_parallel(" 3 "), Ok(Some(3)));
    assert_eq!(parse_parallel("0"), Err(()));
    assert_eq!(parse_parallel("two"), Err(()));

    let mut d = SettingsDialog {
        cloud_form_kind: CloudKind::S3,
        cloud_form_name: "lake".into(),
        cloud_form_bucket: "bucket".into(),
        cloud_form_parallel: "0".into(),
        ..Default::default()
    };
    d.save_cloud_form();
    assert!(d.draft.cloud_connections.is_empty(), "a 0 is not saved");
    assert_eq!(d.cloud_secret_status_msg, Some(t("cloud.parallel_bad")));

    d.cloud_form_parallel = "3".into();
    d.save_cloud_form();
    assert_eq!(d.draft.cloud_connections[0].parallel, Some(3));
    assert!(d.cloud_form_parallel.is_empty(), "the form is cleared");
    d.load_cloud_form(0);
    assert_eq!(d.cloud_form_parallel, "3");
}

fn cloud_list(dialog: &mut SettingsDialog, ui: &mut egui::Ui) {
    dialog.cloud_connection_list(ui);
}

#[test]
fn the_arrows_move_a_cloud_connection() {
    let h = crate::ui::reorder::testing::Harness::new();
    let mut dialog = SettingsDialog::default();
    dialog.draft.cloud_connections = ["a", "b", "c"]
        .map(|n| crate::cloud::CloudConnection {
            id: n.into(),
            name: n.into(),
            bucket: "b".into(),
            ..Default::default()
        })
        .to_vec();
    let downs = h.arrows(&mut dialog, cloud_list, false);
    h.click(&mut dialog, cloud_list, downs[1]);
    let order: Vec<&str> = dialog
        .draft
        .cloud_connections
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(order, ["a", "c", "b"]);
}

#[test]
fn a_cloud_name_already_saved_is_refused_ignoring_case() {
    let mut d = SettingsDialog {
        cloud_form_kind: CloudKind::S3,
        cloud_form_name: "Lake".into(),
        cloud_form_bucket: "one".into(),
        ..Default::default()
    };
    d.save_cloud_form();
    assert_eq!(d.draft.cloud_connections.len(), 1);
    let id = d.draft.cloud_connections[0].id.clone();
    d.cloud_form_id.clear();
    d.cloud_form_name = "lake".into();
    d.cloud_form_bucket = "two".into();
    d.save_cloud_form();
    assert_eq!(
        d.draft.cloud_connections.len(),
        1,
        "a second Lake was saved"
    );
    assert_eq!(d.cloud_secret_status_msg, Some(t("cloud.name_taken")));
    d.cloud_form_id = id;
    d.cloud_form_name = "LAKE".into();
    d.save_cloud_form();
    assert_eq!(d.draft.cloud_connections[0].name, "LAKE");
}

/// One frame of the section with the form open: every painted text and its
/// rectangle.
fn section_frame(
    ctx: &egui::Context,
    dialog: &mut SettingsDialog,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    dialog.focus_cloud_form = true;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 2000.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| dialog.cloud_section_body(ui));
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect()
}

/// Press and release the mouse on **Test connection**, as a user would.
fn click_test(dialog: &mut SettingsDialog) -> egui::Context {
    let ctx = egui::Context::default();
    let mut texts = Vec::new();
    for _ in 0..2 {
        texts = section_frame(&ctx, dialog, Vec::new());
    }
    let pos = texts
        .iter()
        .find(|(s, _)| *s == t("db.test_connection"))
        .expect("Test connection is drawn")
        .1
        .center();
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    section_frame(
        &ctx,
        dialog,
        vec![egui::Event::PointerMoved(pos), press(true)],
    );
    section_frame(&ctx, dialog, vec![press(false)]);
    ctx
}

#[test]
fn test_connection_sits_beside_save_and_asks_for_a_bucket_first() {
    let mut dialog = SettingsDialog {
        cloud_form_kind: CloudKind::S3,
        ..Default::default()
    };
    let texts = section_texts(&mut dialog);
    assert!(
        (top_of(&texts, "db.test_connection") - top_of(&texts, "cloud.save_connection")).abs()
            < 1.0,
        "Test connection is not in the row of Save connection"
    );
    let ctx = click_test(&mut dialog);
    assert!(
        dialog.cloud_test_result.is_none(),
        "a test started without a bucket"
    );
    assert_eq!(
        dialog.cloud_test_msg,
        Some((false, t("cloud.test_need_bucket")))
    );
    let painted = section_frame(&ctx, &mut dialog, Vec::new());
    assert!(
        painted
            .iter()
            .any(|(s, _)| *s == t("cloud.test_need_bucket")),
        "the reason is not shown"
    );
}

#[test]
fn a_test_of_a_server_that_is_not_there_says_so_under_the_buttons() {
    // A port that was free a moment ago, so the sign-in is refused at once.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut dialog = SettingsDialog {
        cloud_form_kind: CloudKind::Sftp,
        cloud_form_bucket: "127.0.0.1".into(),
        cloud_form_port: port.to_string(),
        cloud_form_username: "u".into(),
        cloud_form_ssh_auth: SshAuth::Password,
        cloud_form_secret: "pw".into(),
        ..Default::default()
    };
    let ctx = click_test(&mut dialog);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while dialog.cloud_test_msg.is_none() && std::time::Instant::now() < deadline {
        section_frame(&ctx, &mut dialog, Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (ok, msg) = dialog
        .cloud_test_msg
        .clone()
        .expect("the test never finished");
    assert!(!ok, "{msg}");
    assert!(msg.starts_with(&t("db.test_failed")), "{msg}");
    let painted = section_frame(&ctx, &mut dialog, Vec::new());
    assert!(
        painted.iter().any(|(s, _)| *s == msg),
        "the failure is not shown"
    );
}

#[test]
fn a_gcs_form_asks_for_hmac_keys_and_no_other_kind_does() {
    for (kind, shown) in [
        (CloudKind::Gcs, true),
        (CloudKind::S3, false),
        (CloudKind::AzureBlob, false),
        (CloudKind::Sftp, false),
    ] {
        let mut dialog = SettingsDialog {
            cloud_form_kind: kind,
            ..Default::default()
        };
        let texts = section_texts(&mut dialog);
        for key in ["cloud.gcs_hmac_id", "cloud.gcs_hmac_secret"] {
            assert_eq!(
                texts.iter().any(|(s, _)| *s == t(key)),
                shown,
                "{kind:?}: {key}"
            );
        }
    }
}
