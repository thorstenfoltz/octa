use super::*;

#[test]
fn auth_options_follow_engine() {
    for &e in DbEngine::ALL {
        assert_eq!(auth_options(e), e.supported_auth(), "{e:?}");
    }
}

#[test]
fn secret_bearing_kinds() {
    assert!(auth_uses_secret(DbAuthKind::Token));
    assert!(auth_uses_secret(DbAuthKind::OAuthClientCredentials));
    assert!(!auth_uses_secret(DbAuthKind::GcpAdc));
    assert!(!auth_uses_secret(DbAuthKind::OAuthBrowser));
}

/// Every text one frame of the SSL block paints, for `engine` and `mode`,
/// with its colour.
fn ssl_block_text(engine: DbEngine, mode: TlsMode) -> Vec<(String, egui::Color32)> {
    let mut dialog = SettingsDialog {
        db_form_engine: engine,
        db_form_ssl_mode: mode,
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let mut shapes = Vec::new();
    // The first frame only measures; the second paints settled text.
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| dialog.draw_db_tls_fields(ui));
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.job.sections[0].format.color,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn every_ssl_mode_says_what_it_does() {
    // The closed combo shows only the mode's word (`require`), so the line
    // under it has to explain every mode, not only the weak ones.
    for engine in [DbEngine::Postgres, DbEngine::Redshift, DbEngine::MySql] {
        for &mode in TlsMode::offered(engine) {
            let texts = ssl_block_text(engine, mode);
            let desc = t(&format!("db.{}_desc", mode.i18n_key()));
            assert!(
                !desc.starts_with("db."),
                "{mode:?} has no description string"
            );
            // Every mode's line in the one warning colour, never the plain one.
            let warn = egui::Context::default()
                .global_style()
                .visuals
                .warn_fg_color;
            assert!(
                texts.iter().any(|(s, c)| s == &desc && *c == warn),
                "{engine:?} {mode:?}: description not shown in the warning colour in {texts:?}"
            );
            assert!(
                texts.iter().any(|(s, _)| s == mode.label(engine)),
                "{engine:?} {mode:?}: the combo does not show the mode's word"
            );
            assert!(
                texts.iter().any(|(s, _)| s == &t("dialog.swb_browse")),
                "no Browse button next to the CA file"
            );
        }
    }
}

/// Every text one frame of the add/edit form paints for `engine`.
fn form_text(engine: DbEngine) -> Vec<String> {
    let mut dialog = SettingsDialog {
        db_form_engine: engine,
        ..Default::default()
    };
    texts_at(&mut dialog, |d, ui| d.db_connection_form(ui))
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// Every text one frame of `draw` paints, with its top edge.
fn texts_at(
    dialog: &mut SettingsDialog,
    draw: fn(&mut SettingsDialog, &mut egui::Ui),
) -> Vec<(String, f32)> {
    let ctx = egui::Context::default();
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 2000.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| draw(dialog, ui));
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

/// The top of the first painted `text`.
fn top_of(texts: &[(String, f32)], text: &str) -> f32 {
    texts
        .iter()
        .find(|(s, _)| s == text)
        .unwrap_or_else(|| panic!("{text:?} is not painted: {texts:?}"))
        .1
}

#[test]
fn every_field_comes_before_save_connection() {
    // The SSL mode, the query timeout, Athena's result location and SQL
    // Server's datetimeoffset switch all sat under the Save button.
    for (engine, last) in [
        (DbEngine::Postgres, "db.ssl_mode"),
        (DbEngine::Trino, "db.query_timeout"),
        (DbEngine::Athena, "db.athena_output"),
        (DbEngine::Mssql, "db.dto_as_timestamp"),
    ] {
        let mut dialog = SettingsDialog {
            db_form_engine: engine,
            ..Default::default()
        };
        let texts = texts_at(&mut dialog, |d, ui| d.db_connection_form(ui));
        assert!(
            top_of(&texts, &t(last)) < top_of(&texts, &t("cloud.save_connection")),
            "{engine:?}: {last} comes after Save connection"
        );
    }
}

#[test]
fn the_form_heading_says_add_or_edit() {
    // The form is where a connection is added; Edit in the list above
    // fills it with that connection instead.
    let count =
        |texts: &[(String, f32)], key: &str| texts.iter().filter(|(s, _)| *s == t(key)).count();
    let mut dialog = SettingsDialog::default();
    let texts = texts_at(&mut dialog, |d, ui| d.db_section_body(ui));
    assert_eq!(count(&texts, "db.add_connection"), 1, "{texts:?}");
    // The old heading promised editing in a place that only adds.
    assert!(!texts.iter().any(|(s, _)| s == "Add or edit a connection"));
    assert_eq!(count(&texts, "db.edit_connection"), 0);

    let mut dialog = SettingsDialog {
        db_form_id: "probe".into(),
        ..Default::default()
    };
    let texts = texts_at(&mut dialog, |d, ui| d.db_section_body(ui));
    assert_eq!(count(&texts, "db.edit_connection"), 1, "{texts:?}");
    assert_eq!(count(&texts, "db.add_connection"), 0);
}

#[test]
fn a_file_engine_asks_for_a_file_and_nothing_a_server_needs() {
    for engine in [DbEngine::DuckDb, DbEngine::Sqlite] {
        let texts = form_text(engine);
        for wanted in [t("db.file"), t("dialog.swb_browse"), t("db.allow_writes")] {
            assert!(
                texts.contains(&wanted),
                "{engine:?}: no {wanted:?} in {texts:?}"
            );
        }
        for gone in [
            t("db.host"),
            t("db.port"),
            t("db.username"),
            t("db.auth"),
            t("db.password"),
            t("db.ssh_section"),
            t("db.ssl_mode"),
        ] {
            assert!(!texts.contains(&gone), "{engine:?}: {gone:?} is shown");
        }
    }
    // A server engine still shows its fields and no File row.
    let pg = form_text(DbEngine::Postgres);
    assert!(pg.contains(&t("db.host")));
    assert!(!pg.contains(&t("db.file")));
}

#[test]
fn a_file_connection_is_saved_with_its_path_and_no_server_fields() {
    let mut dialog = SettingsDialog {
        db_form_engine: DbEngine::Sqlite,
        db_form_name: "shop".into(),
        db_form_database: "~/data/shop.sqlite".into(),
        db_form_host: "left.over".into(),
        db_form_username: "anna".into(),
        ..Default::default()
    };
    dialog.save_db_form();
    let c = dialog.draft.db_connections.last().expect("saved");
    assert_eq!(c.engine, DbEngine::Sqlite);
    assert_eq!(c.database, "~/data/shop.sqlite");
    assert!(
        c.host.is_empty() && c.username.is_empty() && c.port == 0,
        "{c:?}"
    );
    assert!(c.ssh.is_none());

    let mut nameless = SettingsDialog {
        db_form_engine: DbEngine::DuckDb,
        db_form_name: "x".into(),
        ..Default::default()
    };
    nameless.save_db_form();
    assert!(nameless.draft.db_connections.is_empty());
    assert_eq!(nameless.db_test_msg, Some((false, t("db.need_name_file"))));
}

/// The Assistant box: a new connection asks, unticking it lets the Assistant
/// in without asking, and editing the connection shows the box as saved.
#[test]
fn the_assistant_box_is_saved_per_connection() {
    let mut dialog = SettingsDialog {
        db_form_engine: DbEngine::Sqlite,
        db_form_name: "shop".into(),
        db_form_database: "shop.sqlite".into(),
        ..Default::default()
    };
    dialog.save_db_form();
    let id = dialog.draft.db_connections[0].id.clone();
    assert!(dialog.draft.assistant_asks(ConsentKind::Database, &id));

    dialog.load_db_form(0);
    assert!(!dialog.db_form_skip_ask);
    dialog.db_form_skip_ask = true;
    dialog.save_db_form();
    assert!(!dialog.draft.assistant_asks(ConsentKind::Database, &id));
    assert_eq!(dialog.draft.assistant_without_asking.len(), 1);

    dialog.clear_db_form();
    assert!(!dialog.db_form_skip_ask, "a fresh form asks");
    dialog.load_db_form(0);
    assert!(dialog.db_form_skip_ask, "the form shows the saved box");
}

fn db_list(dialog: &mut SettingsDialog, ui: &mut egui::Ui) {
    dialog.db_connection_list(ui);
}

fn three_db_connections() -> SettingsDialog {
    let mut dialog = SettingsDialog::default();
    dialog.draft.db_connections = ["a", "b", "c"]
        .map(|n| DbConnection::file(n.into(), n, DbEngine::DuckDb, "/tmp/x.duckdb", false))
        .to_vec();
    dialog
}

fn db_order(dialog: &SettingsDialog) -> Vec<String> {
    dialog
        .draft
        .db_connections
        .iter()
        .map(|c| c.id.clone())
        .collect()
}

#[test]
fn the_arrows_move_a_connection_one_place_and_stop_at_the_ends() {
    let h = crate::ui::reorder::testing::Harness::new();
    let mut dialog = three_db_connections();
    let downs = h.arrows(&mut dialog, db_list, false);
    assert_eq!(downs.len(), 3);
    h.click(&mut dialog, db_list, downs[0]);
    assert_eq!(db_order(&dialog), ["b", "a", "c"]);
    // The first row's up arrow and the last row's down arrow are greyed.
    let ups = h.arrows(&mut dialog, db_list, true);
    h.click(&mut dialog, db_list, ups[0]);
    let downs = h.arrows(&mut dialog, db_list, false);
    h.click(&mut dialog, db_list, downs[2]);
    assert_eq!(db_order(&dialog), ["b", "a", "c"]);
}

#[test]
fn dragging_the_handle_puts_a_connection_where_it_is_dropped() {
    let h = crate::ui::reorder::testing::Harness::new();
    let mut dialog = three_db_connections();
    let handles = h.handles(&mut dialog, db_list);
    assert_eq!(handles.len(), 3);
    h.drag(&mut dialog, db_list, handles[2], handles[0]);
    assert_eq!(db_order(&dialog), ["c", "a", "b"]);
}

#[test]
fn a_connection_name_already_saved_is_refused_ignoring_case() {
    // The list is seeded, not saved through the form: a successful
    // `save_db_form` deletes the SSH secret in the real OS keyring.
    let mut dialog = SettingsDialog::default();
    dialog.draft.db_connections = vec![DbConnection::file(
        "db-1".into(),
        "Prod",
        DbEngine::DuckDb,
        "/tmp/a.duckdb",
        false,
    )];
    dialog.db_form_engine = DbEngine::DuckDb;
    dialog.db_form_name = "prod".into();
    dialog.db_form_database = "/tmp/b.duckdb".into();
    dialog.save_db_form();
    assert_eq!(
        dialog.draft.db_connections.len(),
        1,
        "a second Prod was saved"
    );
    assert_eq!(dialog.db_test_msg, Some((false, t("cloud.name_taken"))));
}

/// Save asks only for what Test connection cannot do without. A ClickHouse
/// connection with no Database connected under Test and was then refused by
/// Save, the refusal drawn green below the secret row, so the button seemed
/// dead. The tunnel switch stays on: a save with it off deletes the SSH
/// secret in the real OS keyring.
#[test]
fn save_keeps_what_test_connection_accepts_and_says_why_it_refuses() {
    let server = |engine: DbEngine, host: &str| SettingsDialog {
        db_form_engine: engine,
        db_form_name: "x".into(),
        db_form_host: host.into(),
        db_form_ssh_on: true,
        ..Default::default()
    };
    // The engine falls back to its own default database.
    let mut clickhouse = server(DbEngine::ClickHouse, "ch.internal");
    clickhouse.save_db_form();
    assert_eq!(
        clickhouse.draft.db_connections.len(),
        1,
        "{:?}",
        clickhouse.db_test_msg
    );
    // The form's hint says to leave Host empty for the AWS service.
    let mut dynamo = server(DbEngine::DynamoDb, "");
    dynamo.save_db_form();
    assert_eq!(
        dynamo.draft.db_connections.len(),
        1,
        "{:?}",
        dynamo.db_test_msg
    );

    // A server still needs its host, and the refusal is the red line
    // under the Save row.
    let mut pg = server(DbEngine::Postgres, "");
    pg.save_db_form();
    assert!(pg.draft.db_connections.is_empty());
    assert_eq!(pg.db_test_msg, Some((false, t("db.need_fields"))));
}
