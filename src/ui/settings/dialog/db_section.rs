//! Databases section of the Settings dialog: the saved-connection list, an
//! add/edit form (engine, host, auth mode, per-connection "Allow writes"),
//! and secret management - mirroring `cloud_section.rs` field for field.
//!
//! All edits land in `self.draft` (committed on Apply); secrets are written
//! immediately through `db_secrets` (keyring, plaintext fallback in the
//! draft).

use eframe::egui;

use super::ask_box;
use crate::db::ssh_tunnel::SshAuth;
use crate::db::tls::TlsMode;
use crate::db::{DEFAULT_QUERY_TIMEOUT_SECS, DbAuth, DbAuthKind, DbConnection, DbEngine};
use crate::i18n::t;
use crate::ui::settings::db_secrets;
use crate::ui::settings::secrets::KeyStorage;
use crate::ui::settings::{ConsentKind, SecretPurge, SettingsDialog};

/// Short auth-mode label for the combo + list rows.
fn auth_label(auth: &DbAuth) -> String {
    t(&format!("db.{}", auth.kind().i18n_key()))
}

/// The auth kinds offered for an engine, in picker order (thin wrapper so the
/// form and its test share one source of truth).
fn auth_options(engine: DbEngine) -> &'static [DbAuthKind] {
    engine.supported_auth()
}

/// Trim a buffer, mapping empty to None.
fn trim_opt(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Whether an auth kind stores a secret in the keyring (so the form shows a
/// secret field + the Clear-secret controls).
fn auth_uses_secret(kind: DbAuthKind) -> bool {
    matches!(
        kind,
        DbAuthKind::Password
            | DbAuthKind::Token
            | DbAuthKind::KeyPairJwt
            | DbAuthKind::OAuthClientCredentials
            // GcpIam stores the optional Google OAuth client secret for the
            // browser sign-in fallback in the same secret slot.
            | DbAuthKind::GcpIam
    )
}

impl SettingsDialog {
    /// Body of the "Databases" Settings section.
    pub(super) fn db_section_body(&mut self, ui: &mut egui::Ui) {
        crate::ui::control_row::control_row(ui, |ui| {
            ui.label(t("settings.confirm_db_write_back"))
                .on_hover_text(t("settings_hint.confirm_db_write_back"));
            ui.checkbox(&mut self.draft.confirm_db_write_back, "")
                .on_hover_text(t("settings_hint.confirm_db_write_back"));
        });
        // Database FILES have no connection, so no Allow writes switch
        // covers them. This one does, for saves here and the MCP server.
        crate::ui::control_row::control_row(ui, |ui| {
            ui.label(t("settings.write_protection"))
                .on_hover_text(t("settings_hint.write_protection"));
            ui.checkbox(&mut self.draft.write_protection, "")
                .on_hover_text(t("settings_hint.write_protection"));
        });
        crate::ui::control_row::control_row(ui, |ui| {
            ui.label(t("settings.db_pushdown"))
                .on_hover_text(t("settings_hint.db_pushdown"));
            ui.checkbox(&mut self.draft.db_pushdown, "")
                .on_hover_text(t("settings_hint.db_pushdown"));
        });
        for (label, hint, buf) in [
            (
                "settings.auto_refresh_min",
                "settings_hint.auto_refresh_min",
                &mut self.auto_refresh_min_buf,
            ),
            (
                "settings.auto_refresh_min_billed",
                "settings_hint.auto_refresh_min_billed",
                &mut self.auto_refresh_min_billed_buf,
            ),
        ] {
            crate::ui::control_row::control_row(ui, |ui| {
                ui.label(t(label)).on_hover_text(t(hint));
                ui.add(egui::TextEdit::singleline(buf).desired_width(80.0))
                    .on_hover_text(t(hint));
            });
        }
        ui.separator();
        self.db_connection_list(ui);
        ui.separator();
        // The add/edit form lives behind its own sub-header so the section
        // opens as a readable connection list; clicking Edit on a row forces
        // the form open, and the header says which of the two it is doing.
        let editing = !self.db_form_id.is_empty();
        let heading = t(if editing {
            "db.edit_connection"
        } else {
            "db.add_connection"
        });
        let form = egui::CollapsingHeader::new(egui::RichText::new(heading).strong())
            .id_salt("settings_db_sub_form")
            .open(editing.then_some(true))
            .show(ui, |ui| {
                self.db_connection_form(ui);
            });
        self.bring_form_into_view(&form.header_response);
    }

    /// The saved-connection list with per-row Edit / Remove.
    fn db_connection_list(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(t("db.connections")).strong());
        if self.draft.db_connections.is_empty() {
            ui.weak(t("db.no_connections"));
        }
        let mut remove_idx: Option<usize> = None;
        let mut edit_idx: Option<usize> = None;
        let mut moved: Option<(usize, usize)> = None;
        let len = self.draft.db_connections.len();
        let (edit, remove) = (t("cloud.edit"), t("cloud.remove"));
        let lead = crate::ui::reorder::controls_width(ui);
        crate::ui::control_row::button_list_grid(ui, "db_conn_list", lead, &[&edit, &remove]).show(
            ui,
            |ui| {
                for (i, conn) in self.draft.db_connections.iter().enumerate() {
                    let controls = crate::ui::reorder::RowControls::show(
                        ui,
                        crate::ui::reorder::ReorderList::Database,
                        i,
                        len,
                    );
                    let writes = if conn.allow_writes {
                        format!("  [{}]", t("db.writes_on"))
                    } else {
                        String::new()
                    };
                    let signed_in = if crate::db::auth::has_browser_token(&conn.id) {
                        format!("  [{}]", t("db.signed_in_browser"))
                    } else {
                        String::new()
                    };
                    ui.label(format!(
                        "{}  ({}: {}){}{}",
                        conn.name,
                        conn.engine.label(),
                        conn.target_text(),
                        writes,
                        signed_in
                    ));
                    if ui.small_button(&edit).clicked() {
                        edit_idx = Some(i);
                    }
                    let last = ui.small_button(&remove);
                    if last.clicked() {
                        remove_idx = Some(i);
                    }
                    moved = moved.or(controls.end(ui, &last));
                    ui.end_row();
                }
            },
        );
        if let Some((from, to)) = moved {
            crate::ui::reorder::move_item(&mut self.draft.db_connections, from, to);
        }
        if let Some(i) = remove_idx
            && i < self.draft.db_connections.len()
        {
            let conn = self.draft.db_connections.remove(i);
            db_secrets::delete_db_secret(&conn.id, &mut self.draft);
            db_secrets::delete_ssh_secret(&conn.id, &mut self.draft);
            self.purge_secret(SecretPurge::Db(conn.id.clone()));
            self.draft
                .set_assistant_asks(ConsentKind::Database, &conn.id, true);
            if self.db_form_id == conn.id {
                self.clear_db_form();
            }
        }
        if let Some(i) = edit_idx {
            self.load_db_form(i);
            self.scroll_to_form = true;
        }
    }

    /// The add / edit connection form.
    fn db_connection_form(&mut self, ui: &mut egui::Ui) {
        // Drain a finished connection test into the status line.
        if let Some(slot) = &self.db_test_result
            && let Some(res) = slot.lock().ok().and_then(|mut g| g.take())
        {
            self.db_test_msg = Some(match res {
                Ok(()) => (true, t("db.test_ok")),
                Err(e) => (false, format!("{} {e}", t("db.test_failed"))),
            });
            self.db_test_result = None;
        }
        // Drain a finished browser sign-in into its status line.
        if let Some(slot) = &self.db_signin_result
            && let Some(res) = slot.lock().ok().and_then(|mut g| g.take())
        {
            self.db_signin_msg = Some(match res {
                Ok(()) => (true, t("db.signed_in_browser")),
                Err(e) => (false, e),
            });
            self.db_signin_result = None;
        }
        let editing = !self.db_form_id.is_empty();

        crate::ui::control_row::wrapping_grid(ui, "db_conn_form")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                crate::ui::control_row::pin_control_height(ui);
                ui.label(t("cloud.name")).on_hover_text(t("db.name_hint"));
                ui.text_edit_singleline(&mut self.db_form_name)
                    .on_hover_text(t("db.name_hint"));
                ui.end_row();

                ui.label(t("db.engine")).on_hover_text(t("db.engine_hint"));
                let prev_engine = self.db_form_engine;
                egui::ComboBox::from_id_salt("db_form_engine")
                    .selected_text(self.db_form_engine.label())
                    .show_ui(ui, |ui| {
                        for &e in DbEngine::ALL {
                            ui.selectable_value(&mut self.db_form_engine, e, e.label());
                        }
                    })
                    .response
                    .on_hover_text(t("db.engine_hint"));
                if self.db_form_engine != prev_engine {
                    // Auto-fill the conventional port unless the user typed
                    // a custom one.
                    let old_default = prev_engine.default_port().to_string();
                    if self.db_form_port.trim().is_empty() || self.db_form_port == old_default {
                        self.db_form_port = self.db_form_engine.default_port().to_string();
                    }
                    // Reset the auth mode when the new engine doesn't offer the
                    // current one (each engine advertises its own set).
                    let options = auth_options(self.db_form_engine);
                    if !options.contains(&self.db_form_auth.kind()) {
                        self.db_form_auth =
                            self.auth_from_kind(*options.first().unwrap_or(&DbAuthKind::Password));
                    }
                    // MySQL has no verify_ca; the stricter mode, never a weaker one.
                    if !TlsMode::offered(self.db_form_engine).contains(&self.db_form_ssl_mode) {
                        self.db_form_ssl_mode = TlsMode::VerifyFull;
                    }
                }
                ui.end_row();

                if self.db_form_engine.is_file() {
                    // A file on this computer: no host, port, user, sign-in,
                    // tunnel or SSL mode. Its path goes in the Database field.
                    ui.label(t("db.file")).on_hover_text(t("db.file_hint"));
                    crate::ui::control_row::control_line(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.db_form_database)
                                .desired_width(260.0),
                        )
                        .on_hover_text(t("db.file_hint"));
                        if ui
                            .button(t("dialog.swb_browse"))
                            .on_hover_text(t("db.file_browse_hint"))
                            .clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    "DuckDB / SQLite",
                                    &["duckdb", "ddb", "sqlite", "sqlite3", "db"],
                                )
                                .add_filter("*", &["*"])
                                .pick_file()
                        {
                            self.db_form_database = p.to_string_lossy().into_owned();
                        }
                    });
                    ui.end_row();

                    ui.label("");
                    ui.checkbox(&mut self.db_form_allow_writes, t("db.allow_writes"))
                        .on_hover_text(t("db.allow_writes_hint"));
                    ui.end_row();
                    ui.label("");
                    ask_box(
                        ui,
                        &mut self.db_form_skip_ask,
                        t("db.assistant_asks"),
                        t("db.assistant_asks_hint"),
                    );
                    ui.end_row();
                } else {
                    let host_hint = host_hint(self.db_form_engine);
                    ui.label(t("db.host")).on_hover_text(&host_hint);
                    ui.text_edit_singleline(&mut self.db_form_host)
                        .on_hover_text(&host_hint);
                    ui.end_row();

                    ui.label(t("db.port")).on_hover_text(t("db.port_hint"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.db_form_port)
                            .desired_width(80.0)
                            .hint_text(self.db_form_engine.default_port().to_string()),
                    )
                    .on_hover_text(t("db.port_hint"));
                    ui.end_row();

                    let database_hint = database_hint(self.db_form_engine);
                    ui.label(t("db.database")).on_hover_text(&database_hint);
                    ui.text_edit_singleline(&mut self.db_form_database)
                        .on_hover_text(&database_hint);
                    ui.end_row();

                    let username_hint = username_hint(self.db_form_engine);
                    ui.label(t("db.username")).on_hover_text(&username_hint);
                    ui.text_edit_singleline(&mut self.db_form_username)
                        .on_hover_text(&username_hint);
                    ui.end_row();

                    ui.label(t("db.auth")).on_hover_text(t("db.auth_hint"));
                    let mut selected_kind = self.db_form_auth.kind();
                    egui::ComboBox::from_id_salt("db_form_auth")
                        .selected_text(auth_label(&self.db_form_auth))
                        .show_ui(ui, |ui| {
                            for &kind in auth_options(self.db_form_engine) {
                                ui.selectable_value(
                                    &mut selected_kind,
                                    kind,
                                    t(&format!("db.{}", kind.i18n_key())),
                                );
                            }
                        })
                        .response
                        .on_hover_text(t("db.auth_hint"));
                    if selected_kind != self.db_form_auth.kind() {
                        self.db_form_auth = self.auth_from_kind(selected_kind);
                    }
                    ui.end_row();

                    // Every auth field is labelled and hinted the same way. The
                    // hint goes on BOTH the label and the field: a tooltip on the
                    // label alone does not answer a hover over the widget beside
                    // it, which is what a user actually points at.
                    let text_field_h =
                        |ui: &mut egui::Ui, buf: &mut String, label: String, hint: String| {
                            ui.label(label).on_hover_text(hint.clone());
                            ui.add(egui::TextEdit::singleline(buf).desired_width(260.0))
                                .on_hover_text(hint);
                            ui.end_row();
                        };
                    let secret_field_h =
                        |ui: &mut egui::Ui, buf: &mut String, label: String, hint: String| {
                            ui.label(label).on_hover_text(hint.clone());
                            ui.add(
                                egui::TextEdit::singleline(buf)
                                    .password(true)
                                    .desired_width(220.0),
                            )
                            .on_hover_text(hint);
                            ui.end_row();
                        };
                    let note = |ui: &mut egui::Ui, msg: String| {
                        ui.label("");
                        ui.label(msg);
                        ui.end_row();
                    };
                    // Same labelled-and-hinted field, but stacked rather than in a
                    // grid row: the Advanced body is its own little column, not
                    // part of the form grid, so it must not call `end_row`.
                    let field_v =
                        |ui: &mut egui::Ui, buf: &mut String, label: String, hint: String| {
                            ui.label(label).on_hover_text(hint.clone());
                            ui.add(egui::TextEdit::singleline(buf).desired_width(260.0))
                                .on_hover_text(hint);
                        };
                    let secret_v =
                        |ui: &mut egui::Ui, buf: &mut String, label: String, hint: String| {
                            ui.label(label).on_hover_text(hint.clone());
                            ui.add(
                                egui::TextEdit::singleline(buf)
                                    .password(true)
                                    .desired_width(220.0),
                            )
                            .on_hover_text(hint);
                        };
                    let advanced =
                        |ui: &mut egui::Ui, id: &str, body: &mut dyn FnMut(&mut egui::Ui)| {
                            egui::CollapsingHeader::new(t("db.advanced"))
                                .id_salt(id)
                                .default_open(false)
                                .show(ui, |ui| {
                                    ui.label(t("db.advanced_hint"));
                                    body(ui);
                                })
                                .header_response
                                .on_hover_text(t("db.advanced_hint"));
                        };
                    match self.db_form_auth.kind() {
                        DbAuthKind::Password => {
                            secret_field_h(
                                ui,
                                &mut self.db_form_secret,
                                t("db.password"),
                                secret_hint(self.db_form_engine, DbAuthKind::Password),
                            );
                        }
                        DbAuthKind::AwsIam => {
                            ui.label(t("cloud.region"))
                                .on_hover_text(t("db.aws_region_hint"));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.db_form_region)
                                    .hint_text(t("db.aws_region_hint")),
                            )
                            .on_hover_text(t("db.aws_region_hint"));
                            ui.end_row();
                            note(ui, t("db.aws_iam_note"));
                            note(ui, t("db.aws_sso_note"));
                            text_field_h(
                                ui,
                                &mut self.db_form_sso_start_url,
                                t("db.field_sso_start_url"),
                                t("db.field_sso_start_url_hint"),
                            );
                            text_field_h(
                                ui,
                                &mut self.db_form_sso_region,
                                t("db.field_sso_region"),
                                t("db.field_sso_region_hint"),
                            );
                            text_field_h(
                                ui,
                                &mut self.db_form_sso_account,
                                t("db.field_sso_account"),
                                t("db.field_sso_account_hint"),
                            );
                            text_field_h(
                                ui,
                                &mut self.db_form_sso_role,
                                t("db.field_sso_role"),
                                t("db.field_sso_role_hint"),
                            );
                        }
                        DbAuthKind::AzureAd => {
                            note(ui, t("db.azure_ad_note"));
                            note(ui, t("db.browser_signin_hint"));
                            // The client id and tenant are collapsed away. Shown as
                            // plain fields they read as required, and the one thing
                            // a user cannot supply on their own is a client id -
                            // which is exactly what made people give up here. The
                            // CLI sign-in below needs neither.
                            ui.label("");
                            advanced(ui, "db_adv_azure", &mut |ui: &mut egui::Ui| {
                                field_v(
                                    ui,
                                    &mut self.db_form_oauth_client_id,
                                    t("db.field_oauth_client_id"),
                                    t("db.field_oauth_client_id_hint"),
                                );
                                field_v(
                                    ui,
                                    &mut self.db_form_oauth_tenant,
                                    t("db.field_oauth_tenant"),
                                    t("db.field_oauth_tenant_hint"),
                                );
                            });
                            ui.end_row();
                        }
                        DbAuthKind::GcpIam => {
                            note(ui, t("db.gcp_iam_note"));
                            note(ui, t("db.browser_signin_hint"));
                            ui.label("");
                            advanced(ui, "db_adv_gcp", &mut |ui: &mut egui::Ui| {
                                field_v(
                                    ui,
                                    &mut self.db_form_oauth_client_id,
                                    t("db.field_oauth_client_id"),
                                    t("db.field_oauth_client_id_hint"),
                                );
                                secret_v(
                                    ui,
                                    &mut self.db_form_secret,
                                    t("db.field_oauth_client_secret"),
                                    t("db.field_oauth_client_secret_hint"),
                                );
                            });
                            ui.end_row();
                        }
                        DbAuthKind::Token => {
                            secret_field_h(
                                ui,
                                &mut self.db_form_secret,
                                t("db.field_pat"),
                                secret_hint(self.db_form_engine, DbAuthKind::Token),
                            );
                        }
                        DbAuthKind::KeyPairJwt => {
                            text_field_h(
                                ui,
                                &mut self.db_form_private_key,
                                t("db.field_private_key"),
                                t("db.field_private_key_hint"),
                            );
                            secret_field_h(
                                ui,
                                &mut self.db_form_secret,
                                t("db.field_passphrase"),
                                t("db.password_hint"),
                            );
                        }
                        DbAuthKind::OAuthClientCredentials => {
                            text_field_h(
                                ui,
                                &mut self.db_form_client_id,
                                t("db.field_client_id"),
                                t("db.field_client_id_hint"),
                            );
                            text_field_h(
                                ui,
                                &mut self.db_form_token_url,
                                t("db.field_token_url"),
                                t("db.field_token_url_hint"),
                            );
                            secret_field_h(
                                ui,
                                &mut self.db_form_secret,
                                t("db.field_client_secret"),
                                t("db.password_hint"),
                            );
                        }
                        DbAuthKind::OAuthBrowser => note(ui, t("db.auth_oauth_browser_note")),
                        DbAuthKind::GcpAdc => note(ui, t("db.auth_gcp_adc_note")),
                        DbAuthKind::GcpServiceAccount => {
                            text_field_h(
                                ui,
                                &mut self.db_form_sa_key,
                                t("db.field_sa_key"),
                                t("db.field_sa_key_hint"),
                            );
                        }
                    }

                    ui.label("");
                    ui.checkbox(&mut self.db_form_allow_writes, t("db.allow_writes"))
                        .on_hover_text(t("db.allow_writes_hint"));
                    ui.end_row();
                    ui.label("");
                    ask_box(
                        ui,
                        &mut self.db_form_skip_ask,
                        t("db.assistant_asks"),
                        t("db.assistant_asks_hint"),
                    );
                    ui.end_row();

                    // Jump host. Collapsed and off by default: most connections are
                    // direct, and the section is only interesting to the people who
                    // today have to open a tunnel in a terminal first.
                    ui.label("");
                    egui::CollapsingHeader::new(t("db.ssh_section"))
                        .id_salt("db_ssh_section")
                        .default_open(self.db_form_ssh_on)
                        .show(ui, |ui| {
                            ui.checkbox(&mut self.db_form_ssh_on, t("db.ssh_enable"))
                                .on_hover_text(t("db.ssh_enable_hint"));
                            if !self.db_form_ssh_on {
                                return;
                            }
                            ui.add_space(4.0);
                            field_v(
                                ui,
                                &mut self.db_form_ssh_host,
                                t("db.ssh_host"),
                                t("db.ssh_host_hint"),
                            );
                            field_v(
                                ui,
                                &mut self.db_form_ssh_port,
                                t("db.ssh_port"),
                                t("db.ssh_port_hint"),
                            );
                            field_v(
                                ui,
                                &mut self.db_form_ssh_user,
                                t("db.ssh_user"),
                                t("db.ssh_user_hint"),
                            );

                            ui.label(t("db.ssh_auth"))
                                .on_hover_text(t("db.ssh_auth_hint"));
                            let current = self.db_form_ssh_auth.clone();
                            egui::ComboBox::from_id_salt("db_ssh_auth")
                                .selected_text(t(&format!("db.{}", current.i18n_key())))
                                .show_ui(ui, |ui| {
                                    for option in [
                                        SshAuth::Agent,
                                        SshAuth::PrivateKey {
                                            path: String::new(),
                                        },
                                        SshAuth::Password,
                                    ] {
                                        let label = t(&format!("db.{}", option.i18n_key()));
                                        let selected = std::mem::discriminant(&current)
                                            == std::mem::discriminant(&option);
                                        if ui.selectable_label(selected, label).clicked() {
                                            self.db_form_ssh_auth = option;
                                        }
                                    }
                                })
                                .response
                                .on_hover_text(t("db.ssh_auth_hint"));

                            match &self.db_form_ssh_auth {
                                SshAuth::Agent => {
                                    ui.label(t("db.ssh_agent_note"));
                                }
                                SshAuth::PrivateKey { .. } => {
                                    field_v(
                                        ui,
                                        &mut self.db_form_ssh_key_path,
                                        t("db.ssh_key_path"),
                                        t("db.ssh_key_path_hint"),
                                    );
                                    secret_v(
                                        ui,
                                        &mut self.db_form_ssh_secret,
                                        t("db.ssh_passphrase"),
                                        t("db.ssh_passphrase_hint"),
                                    );
                                }
                                SshAuth::Password => {
                                    secret_v(
                                        ui,
                                        &mut self.db_form_ssh_secret,
                                        t("db.ssh_password"),
                                        t("db.ssh_password_hint"),
                                    );
                                }
                            }
                            // The key path lives in the enum, so keep the variant in
                            // step with the text field the user is typing into.
                            if let SshAuth::PrivateKey { path } = &mut self.db_form_ssh_auth {
                                *path = self.db_form_ssh_key_path.trim().to_string();
                            }

                            ui.add_space(4.0);
                            ui.checkbox(&mut self.db_form_ssh_accept_new, t("db.ssh_accept_new"))
                                .on_hover_text(t("db.ssh_accept_new_hint"));
                        })
                        .header_response
                        .on_hover_text(t("db.ssh_section_hint"));
                    ui.end_row();
                }
            });

        if self.db_form_engine.polls_for_results() {
            // These engines submit a statement and then ask the server whether
            // it has finished yet, so how long to keep asking is Octa's call
            // and belongs to the connection, not to one global number: a
            // warehouse that cold-starts needs minutes where a Trino cluster
            // answers in seconds.
            crate::ui::control_row::wrapping_grid(ui, "db_conn_form_timeout")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label(t("db.query_timeout"))
                        .on_hover_text(t("db.query_timeout_hint"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.db_form_query_timeout)
                            .desired_width(80.0)
                            .hint_text(DEFAULT_QUERY_TIMEOUT_SECS.to_string()),
                    )
                    .on_hover_text(t("db.query_timeout_hint"));
                    ui.end_row();
                });
        }
        if self.db_form_engine == DbEngine::Athena {
            // Engine fields, not auth fields: Athena needs them whichever
            // credentials sign the request.
            crate::ui::control_row::wrapping_grid(ui, "db_conn_form_athena")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    let field =
                        |ui: &mut egui::Ui, buf: &mut String, label: String, hint: String| {
                            ui.label(label).on_hover_text(hint.clone());
                            ui.add(egui::TextEdit::singleline(buf).desired_width(260.0))
                                .on_hover_text(hint);
                            ui.end_row();
                        };
                    field(
                        ui,
                        &mut self.db_form_athena_workgroup,
                        t("db.athena_workgroup"),
                        t("db.athena_workgroup_hint"),
                    );
                    field(
                        ui,
                        &mut self.db_form_athena_output,
                        t("db.athena_output"),
                        t("db.athena_output_hint"),
                    );
                });
        }
        if self.db_form_engine == DbEngine::BigQuery {
            // An engine field, like Athena's: projects the tree lists besides
            // the user's own, which Google's project list leaves out.
            crate::ui::control_row::wrapping_grid(ui, "db_conn_form_bigquery")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    let hint = t("db.bq_also_show_hint");
                    ui.label(t("db.bq_also_show")).on_hover_text(hint.clone());
                    ui.add(
                        egui::TextEdit::singleline(&mut self.db_form_bq_also_show)
                            .desired_width(260.0),
                    )
                    .on_hover_text(hint);
                    ui.end_row();
                });
        }
        if self.db_form_engine == DbEngine::Mssql {
            // An engine option, like Athena's: how DATETIMEOFFSET reads.
            ui.checkbox(&mut self.db_form_dto_as_timestamp, t("db.dto_as_timestamp"))
                .on_hover_text(t("db.dto_as_timestamp_hint"));
        }
        if crate::db::tls::guards_secret_over_http(self.db_form_engine) {
            // An engine option, like SQL Server's: whether a trusted network
            // may carry the password in plain HTTP.
            ui.checkbox(
                &mut self.db_form_password_over_http,
                t("db.password_over_http"),
            )
            .on_hover_text(t("db.password_over_http_hint"));
        }
        if self.db_form_engine == DbEngine::MongoDb {
            // Engine fields, like Athena's: how MongoDB finds its servers and
            // where the user is defined.
            crate::ui::control_row::wrapping_grid(ui, "db_conn_form_mongo")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("");
                    ui.checkbox(&mut self.db_form_srv, t("db.mongo_srv"))
                        .on_hover_text(t("db.mongo_srv_hint"));
                    ui.end_row();
                    ui.label(t("db.auth_database"))
                        .on_hover_text(t("db.auth_database_hint"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.db_form_auth_database)
                            .desired_width(260.0)
                            .hint_text("admin"),
                    )
                    .on_hover_text(t("db.auth_database_hint"));
                    ui.end_row();
                });
        }
        if crate::db::tls::applies_to(self.db_form_engine) {
            self.draw_db_tls_fields(ui);
        }
        // Under every field: Save stores what they hold.
        crate::ui::control_row::control_line(ui, |ui| {
            let taken = crate::ui::settings::named::name_taken(
                &self.draft.db_connections,
                &self.db_form_name,
                &self.db_form_id,
            );
            if ui
                .add_enabled(!taken, egui::Button::new(t("cloud.save_connection")))
                .on_disabled_hover_text(t("cloud.name_taken"))
                .clicked()
            {
                self.save_db_form();
            }
            let testing = self.db_test_result.is_some();
            if ui
                .add_enabled(!testing, egui::Button::new(t("db.test_connection")))
                .on_hover_text(t("db.test_connection_hint"))
                .on_disabled_hover_text(t("api.test_running_hint"))
                .clicked()
            {
                self.start_db_test(ui.ctx().clone());
            }
            if testing {
                ui.spinner();
                ui.label(t("db.test_running"));
            }
            if ui
                .button(t("my_address.menu"))
                .on_hover_text(t("my_address.menu_hint"))
                .clicked()
            {
                self.my_address_request = true;
            }
            if ui
                .add_enabled(editing, egui::Button::new(t("cloud.cancel_edit")))
                .on_disabled_hover_text(t("greyed.need_saved_entry"))
                .clicked()
            {
                self.clear_db_form();
            }
        });
        if let Some((ok, msg)) = &self.db_test_msg {
            // Own row + wrapped: a driver's connection error is long, and the
            // useful half is at the end.
            crate::ui::settings::draw_result_message(ui, *ok, msg);
        }

        // Browser sign-in row: shown for Azure AD / GCP IAM once a client id is
        // set. Signs in and caches a token that every DB connect path then uses.
        let kind = self.db_form_auth.kind();
        // Always offered for Azure AD / GCP IAM. It used to appear only once a
        // client id was typed, which hid the very button that makes a client id
        // unnecessary: without one, sign-in runs the vendor CLI's own login.
        let aad_gcp = matches!(kind, DbAuthKind::AzureAd | DbAuthKind::GcpIam);
        // Databricks user-to-machine browser OAuth (default `databricks-cli`
        // client, so no client id required) and Snowflake's external
        // browser SSO.
        let databricks_browser = kind == DbAuthKind::OAuthBrowser
            && matches!(
                self.db_form_engine,
                DbEngine::Databricks | DbEngine::Snowflake
            );
        // AWS IAM Identity Center: eligible once a portal start URL is set.
        let aws_sso = kind == DbAuthKind::AwsIam && !self.db_form_sso_start_url.trim().is_empty();
        let signin_eligible = aad_gcp || databricks_browser || aws_sso;
        if signin_eligible {
            crate::ui::control_row::control_line(ui, |ui| {
                let signing_in = self.db_signin_result.is_some();
                if ui
                    .add_enabled(!signing_in, egui::Button::new(t("db.signin_button")))
                    .on_hover_text(t("db.signin_button_hint"))
                    .clicked()
                {
                    self.start_db_browser_signin(ui.ctx().clone());
                }
                if signing_in {
                    ui.spinner();
                    ui.label(t("db.signin_needed"));
                } else {
                    // What state is this connection actually in? Without this
                    // the only way to find out was to try connecting.
                    let conn_id = self.db_form_id.as_str();
                    match crate::db::auth::browser_token_minutes_left(conn_id) {
                        Some(mins) => {
                            ui.label(t("db.signin_status_in").replace("{n}", &mins.to_string()));
                            if ui
                                .button(t("db.signout_button"))
                                .on_hover_text(t("db.signout_button_hint"))
                                .clicked()
                            {
                                crate::db::auth::forget_browser_token(conn_id);
                                self.db_signin_msg = None;
                            }
                        }
                        None => {
                            ui.label(t("db.signin_status_out"));
                        }
                    }
                }
            });
            if let Some((ok, msg)) = &self.db_signin_msg {
                let color = if *ok {
                    egui::Color32::from_rgb(0x30, 0x80, 0x30)
                } else {
                    egui::Color32::from_rgb(0xd9, 0x53, 0x4f)
                };
                crate::ui::message::selectable_message(ui, color, msg);
            }
        }

        // Clear-secret with the armed-confirm guard (secret-bearing auth only).
        if auth_uses_secret(self.db_form_auth.kind()) {
            crate::ui::control_row::control_line(ui, |ui| {
                if ui
                    .add_enabled(editing, egui::Button::new(t("cloud.secret_clear")))
                    .on_disabled_hover_text(t("greyed.need_saved_entry"))
                    .clicked()
                {
                    self.db_secret_clear_confirm = Some(self.db_form_id.clone());
                    self.db_secret_status_msg = None;
                }
                let where_msg = match db_secrets::db_secret_storage(&self.db_form_id, &self.draft) {
                    KeyStorage::Env(var) => format!("{} {var}", t("chat.key_source_env")),
                    KeyStorage::Keyring => t("chat.key_source_keyring"),
                    KeyStorage::Plaintext(path) => {
                        format!("{} {}", t("chat.key_source_plaintext"), path.display())
                    }
                    KeyStorage::None => t("chat.key_source_none"),
                };
                ui.label(format!("{} {where_msg}", t("cloud.secret_storage")));
            });
            if self.db_secret_clear_confirm.as_deref() == Some(self.db_form_id.as_str()) {
                crate::ui::control_row::control_line(ui, |ui| {
                    ui.label(
                        egui::RichText::new(t("cloud.secret_clear_confirm"))
                            .color(egui::Color32::from_rgb(0xd9, 0x53, 0x4f)),
                    );
                    if ui.button(t("cloud.secret_clear_yes")).clicked() {
                        db_secrets::delete_db_secret(&self.db_form_id, &mut self.draft);
                        // The bastion credential is part of this connection's
                        // stored secrets: clearing one and leaving the other
                        // behind would be a surprise.
                        db_secrets::delete_ssh_secret(&self.db_form_id, &mut self.draft);
                        self.purge_secret(SecretPurge::Db(self.db_form_id.clone()));
                        self.db_secret_status_msg = Some(t("cloud.secret_cleared"));
                        self.db_secret_clear_confirm = None;
                    }
                    if ui.button(t("cloud.secret_clear_cancel")).clicked() {
                        self.db_secret_clear_confirm = None;
                    }
                });
            }
        }
        if let Some(msg) = &self.db_secret_status_msg {
            crate::ui::message::selectable_message(
                ui,
                egui::Color32::from_rgb(0x30, 0x80, 0x30),
                msg,
            );
        }
    }

    /// SSL mode, CA file and Connect via, each word in the engine's own
    /// spelling (libpq's or the `mysql` client's).
    fn draw_db_tls_fields(&mut self, ui: &mut egui::Ui) {
        let engine = self.db_form_engine;
        crate::ui::control_row::control_grid(ui, "db_conn_form_tls", |ui| {
            ui.label(t("db.ssl_mode"))
                .on_hover_text(t("db.ssl_mode_hint"));
            egui::ComboBox::from_id_salt("db_form_ssl_mode")
                .selected_text(self.db_form_ssl_mode.label(engine))
                .show_ui(ui, |ui| {
                    for &mode in TlsMode::offered(engine) {
                        let text = format!(
                            "{} ({})",
                            mode.label(engine),
                            t(&format!("db.{}", mode.i18n_key()))
                        );
                        ui.selectable_value(&mut self.db_form_ssl_mode, mode, text)
                            .on_hover_text(t(&format!("db.{}_desc", mode.i18n_key())));
                    }
                })
                .response
                .on_hover_text(t("db.ssl_mode_hint"));
            ui.end_row();

            ui.label(t("db.ssl_ca_file"))
                .on_hover_text(t("db.ssl_ca_file_hint"));
            crate::ui::control_row::control_line(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.db_form_ca_file).desired_width(260.0))
                    .on_hover_text(t("db.ssl_ca_file_hint"));
                if ui
                    .button(t("dialog.swb_browse"))
                    .on_hover_text(t("db.ssl_ca_browse_hint"))
                    .clicked()
                    && let Some(p) = rfd::FileDialog::new()
                        .add_filter("PEM (.crt, .pem, .cer)", &["crt", "pem", "cer"])
                        .add_filter("*", &["*"])
                        .pick_file()
                {
                    self.db_form_ca_file = p.to_string_lossy().into_owned();
                }
            });
            ui.end_row();

            // The tunnel already decides where the socket goes.
            let tunnelled = self.db_form_ssh_on;
            ui.label(t("db.connect_via"))
                .on_hover_text(t("db.connect_via_hint"));
            ui.add_enabled(
                !tunnelled,
                egui::TextEdit::singleline(&mut self.db_form_connect_via)
                    .hint_text("127.0.0.1")
                    .desired_width(160.0),
            )
            .on_hover_text(t("db.connect_via_hint"))
            .on_disabled_hover_text(t("db.connect_via_tunnel"));
            ui.end_row();
        });
        // What the chosen mode does, for every mode, since the closed combo
        // shows only its word. One colour for all of them (the user's call,
        // 2026-10-21).
        let mode = self.db_form_ssl_mode;
        let warn = ui.visuals().warn_fg_color;
        let desc = t(&format!("db.{}_desc", mode.i18n_key()));
        ui.label(egui::RichText::new(desc).color(warn));
        let token = self.db_form_auth.kind() != DbAuthKind::Password;
        if token && matches!(mode, TlsMode::Disable | TlsMode::Prefer) {
            let note = t("db.ssl_token_note").replace("{mode}", TlsMode::Require.label(engine));
            ui.label(egui::RichText::new(note).color(warn));
        }
    }

    /// Build the `DbAuth` for a kind from the current form buffers.
    fn auth_from_kind(&self, kind: DbAuthKind) -> DbAuth {
        let opt = |s: &str| {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        match kind {
            DbAuthKind::Password => DbAuth::Password,
            DbAuthKind::AwsIam => DbAuth::AwsIam {
                region: opt(&self.db_form_region),
                sso_start_url: opt(&self.db_form_sso_start_url),
                sso_region: opt(&self.db_form_sso_region),
                sso_account_id: opt(&self.db_form_sso_account),
                sso_role: opt(&self.db_form_sso_role),
            },
            DbAuthKind::AzureAd => DbAuth::AzureAd,
            DbAuthKind::GcpIam => DbAuth::GcpIam,
            DbAuthKind::Token => DbAuth::Token,
            DbAuthKind::KeyPairJwt => DbAuth::KeyPairJwt {
                private_key_path: self.db_form_private_key.trim().to_string(),
            },
            DbAuthKind::OAuthClientCredentials => DbAuth::OAuthClientCredentials {
                client_id: self.db_form_client_id.trim().to_string(),
                token_url: opt(&self.db_form_token_url),
            },
            DbAuthKind::OAuthBrowser => DbAuth::OAuthBrowser,
            DbAuthKind::GcpAdc => DbAuth::GcpAdc,
            DbAuthKind::GcpServiceAccount => DbAuth::GcpServiceAccount {
                key_path: self.db_form_sa_key.trim().to_string(),
            },
        }
    }

    /// Build a `DbConnection` from the current form buffers (no validation).
    fn form_connection(&self, id: String) -> DbConnection {
        let port: u16 = self
            .db_form_port
            .trim()
            .parse()
            .unwrap_or_else(|_| self.db_form_engine.default_port());
        let auth = self.auth_from_kind(self.db_form_auth.kind());
        let file = self.db_form_engine.is_file();
        DbConnection {
            id,
            name: self.db_form_name.trim().to_string(),
            engine: self.db_form_engine,
            host: if file {
                String::new()
            } else {
                self.db_form_host.trim().to_string()
            },
            port: if file { 0 } else { port },
            database: self.db_form_database.trim().to_string(),
            username: if file {
                String::new()
            } else {
                self.db_form_username.trim().to_string()
            },
            auth,
            allow_writes: self.db_form_allow_writes,
            oauth_client_id: trim_opt(&self.db_form_oauth_client_id),
            oauth_tenant: trim_opt(&self.db_form_oauth_tenant),
            athena_workgroup: trim_opt(&self.db_form_athena_workgroup),
            athena_output_location: trim_opt(&self.db_form_athena_output),
            datetimeoffset_as_timestamp: self.db_form_dto_as_timestamp,
            also_show: if self.db_form_engine == DbEngine::BigQuery {
                crate::db::bigquery::split_projects(&self.db_form_bq_also_show)
            } else {
                Vec::new()
            },
            srv: self.db_form_srv,
            auth_database: (!self.db_form_auth_database.trim().is_empty())
                .then(|| self.db_form_auth_database.trim().to_string()),
            query_timeout_secs: self
                .db_form_query_timeout
                .trim()
                .parse()
                .unwrap_or(DEFAULT_QUERY_TIMEOUT_SECS)
                .max(1),
            ssh: if file { None } else { self.ssh_from_form() },
            tls: if crate::db::tls::applies_to(self.db_form_engine) {
                crate::db::tls::DbTls {
                    mode: self.db_form_ssl_mode,
                    ca_file: trim_opt(&self.db_form_ca_file),
                    connect_via: trim_opt(&self.db_form_connect_via),
                    password_over_http: false,
                }
            } else {
                crate::db::tls::DbTls {
                    password_over_http: crate::db::tls::guards_secret_over_http(
                        self.db_form_engine,
                    ) && self.db_form_password_over_http,
                    ..Default::default()
                }
            },
            // A live tunnel's port; never comes from the form.
            tunnel_port: None,
        }
    }

    /// The jump-host settings from the form, or `None` when the tunnel is
    /// switched off. A tunnel with no host is `None` too: half-filled settings
    /// would fail at connect time rather than at save time.
    fn ssh_from_form(&self) -> Option<crate::db::ssh_tunnel::SshTunnel> {
        use crate::db::ssh_tunnel::SshTunnel;
        if !self.db_form_ssh_on || self.db_form_ssh_host.trim().is_empty() {
            return None;
        }
        Some(SshTunnel {
            host: self.db_form_ssh_host.trim().to_string(),
            port: self.db_form_ssh_port.trim().parse().unwrap_or(22),
            username: self.db_form_ssh_user.trim().to_string(),
            auth: self.db_form_ssh_auth.clone(),
            accept_new_host_key: self.db_form_ssh_accept_new,
        })
    }

    /// Spawn a worker that connects with the CURRENT form values (saved or
    /// not) and runs `SELECT 1`. Deliberately a fresh connection every time:
    /// exercising the real handshake is the point of the button. Token auth
    /// shells out to a CLI, so this must stay off the UI thread.
    fn start_db_test(&mut self, ctx: egui::Context) {
        let conn = self.form_connection(if self.db_form_id.is_empty() {
            "test".to_string()
        } else {
            self.db_form_id.clone()
        });
        let typed = self.db_form_secret.trim();
        let secret = if typed.is_empty() {
            db_secrets::get_db_secret(&self.db_form_id, &self.draft)
        } else {
            Some(typed.to_string())
        };
        // Same rule for the bastion credential: whatever is typed in the form
        // wins, so Test connection exercises the values on screen rather than
        // the ones last saved.
        let typed_ssh = self.db_form_ssh_secret.trim();
        let ssh_secret = if typed_ssh.is_empty() {
            db_secrets::get_ssh_secret(&self.db_form_id, &self.draft)
        } else {
            Some(typed_ssh.to_string())
        };
        let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
        self.db_test_result = Some(slot.clone());
        self.db_test_msg = None;
        std::thread::spawn(move || {
            let res = crate::db::connect(&conn, secret.as_deref(), ssh_secret.as_deref())
                .and_then(|mut c| c.query("SELECT 1").map(|_| ()))
                .map_err(|e| format!("{e:#}"));
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
            ctx.request_repaint();
        });
    }

    /// Run the browser OAuth sign-in for the current form's Azure AD / GCP IAM
    /// connection on a worker thread, caching the token on success so every DB
    /// connect path uses it.
    fn start_db_browser_signin(&mut self, ctx: egui::Context) {
        // A saved connection keeps its frozen id; a new one gets a temporary id
        // so the token cache still keys consistently once saved (the user should
        // save first, but signing in early still works for a test).
        let id = if self.db_form_id.is_empty() {
            DbConnection::fresh_id()
        } else {
            self.db_form_id.clone()
        };
        let conn = self.form_connection(id.clone());
        // The Google client secret (if any) lives in the secret buffer or the
        // stored keyring secret.
        let typed = self.db_form_secret.trim();
        let client_secret = if typed.is_empty() {
            db_secrets::get_db_secret(&id, &self.draft)
        } else {
            Some(typed.to_string())
        };
        let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
        self.db_signin_result = Some(slot.clone());
        self.db_signin_msg = None;
        std::thread::spawn(move || {
            let res = crate::db::auth::browser_signin(&conn, client_secret.as_deref());
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
            ctx.request_repaint();
        });
    }

    /// Load an existing connection into the form (not its secret).
    fn load_db_form(&mut self, index: usize) {
        let Some(conn) = self.draft.db_connections.get(index) else {
            return;
        };
        self.db_form_id = conn.id.clone();
        self.db_form_name = conn.name.clone();
        self.db_form_engine = conn.engine;
        self.db_form_host = conn.host.clone();
        self.db_form_port = conn.port.to_string();
        self.db_form_database = conn.database.clone();
        self.db_form_query_timeout = conn.query_timeout_secs.to_string();
        self.db_form_athena_workgroup = conn.athena_workgroup.clone().unwrap_or_default();
        self.db_form_athena_output = conn.athena_output_location.clone().unwrap_or_default();
        self.db_form_dto_as_timestamp = conn.datetimeoffset_as_timestamp;
        self.db_form_password_over_http = conn.tls.password_over_http;
        self.db_form_bq_also_show = conn.also_show.join(", ");
        self.db_form_srv = conn.srv;
        self.db_form_auth_database = conn.auth_database.clone().unwrap_or_default();
        self.db_form_ssl_mode = conn.tls.mode;
        self.db_form_ca_file = conn.tls.ca_file.clone().unwrap_or_default();
        self.db_form_connect_via = conn.tls.connect_via.clone().unwrap_or_default();
        self.db_form_username = conn.username.clone();
        self.db_form_auth = conn.auth.clone();
        self.db_form_region = match &conn.auth {
            DbAuth::AwsIam { region, .. } => region.clone().unwrap_or_default(),
            _ => String::new(),
        };
        (
            self.db_form_sso_start_url,
            self.db_form_sso_region,
            self.db_form_sso_account,
            self.db_form_sso_role,
        ) = match &conn.auth {
            DbAuth::AwsIam {
                sso_start_url,
                sso_region,
                sso_account_id,
                sso_role,
                ..
            } => (
                sso_start_url.clone().unwrap_or_default(),
                sso_region.clone().unwrap_or_default(),
                sso_account_id.clone().unwrap_or_default(),
                sso_role.clone().unwrap_or_default(),
            ),
            _ => Default::default(),
        };
        self.db_form_private_key = match &conn.auth {
            DbAuth::KeyPairJwt { private_key_path } => private_key_path.clone(),
            _ => String::new(),
        };
        (self.db_form_client_id, self.db_form_token_url) = match &conn.auth {
            DbAuth::OAuthClientCredentials {
                client_id,
                token_url,
            } => (client_id.clone(), token_url.clone().unwrap_or_default()),
            _ => (String::new(), String::new()),
        };
        self.db_form_sa_key = match &conn.auth {
            DbAuth::GcpServiceAccount { key_path } => key_path.clone(),
            _ => String::new(),
        };
        self.db_form_oauth_client_id = conn.oauth_client_id.clone().unwrap_or_default();
        self.db_form_oauth_tenant = conn.oauth_tenant.clone().unwrap_or_default();
        self.db_form_allow_writes = conn.allow_writes;
        self.db_form_skip_ask = !self.draft.assistant_asks(ConsentKind::Database, &conn.id);
        match conn.ssh.as_ref() {
            Some(t) => {
                self.db_form_ssh_on = true;
                self.db_form_ssh_host = t.host.clone();
                self.db_form_ssh_port = t.port.to_string();
                self.db_form_ssh_user = t.username.clone();
                self.db_form_ssh_auth = t.auth.clone();
                self.db_form_ssh_key_path = match &t.auth {
                    crate::db::ssh_tunnel::SshAuth::PrivateKey { path } => path.clone(),
                    _ => String::new(),
                };
                self.db_form_ssh_accept_new = t.accept_new_host_key;
            }
            None => {
                self.db_form_ssh_on = false;
                self.db_form_ssh_host.clear();
                self.db_form_ssh_port = "22".to_string();
                self.db_form_ssh_user.clear();
                self.db_form_ssh_auth = crate::db::ssh_tunnel::SshAuth::Agent;
                self.db_form_ssh_key_path.clear();
                self.db_form_ssh_accept_new = false;
            }
        }
        // Never round-trips out of the keyring, same as the database secret.
        self.db_form_ssh_secret.clear();
        self.db_form_secret.clear();
        self.db_secret_status_msg = None;
        self.db_secret_clear_confirm = None;
        self.db_test_result = None;
        self.db_test_msg = None;
    }

    /// Reset the form to "add a new connection".
    /// Whether the form holds anything: a connection being edited, or a new
    /// one with something typed in.
    fn db_form_started(&self) -> bool {
        !self.db_form_id.is_empty()
            || [
                &self.db_form_name,
                &self.db_form_host,
                &self.db_form_database,
                &self.db_form_username,
                &self.db_form_secret,
                &self.db_form_ssh_host,
            ]
            .iter()
            .any(|s| !s.trim().is_empty())
    }

    /// Apply's turn, as for the cloud form: what the form still holds is
    /// saved as **Save connection** would save it. `false` when it cannot be
    /// saved yet; the form's message says why.
    pub(super) fn save_pending_db_form(&mut self) -> bool {
        if !self.db_form_started() {
            return true;
        }
        self.save_db_form();
        let saved = !self.db_form_started();
        if !saved {
            self.focus_db_section = true;
        }
        saved
    }

    pub(super) fn clear_db_form(&mut self) {
        self.db_form_id.clear();
        self.db_form_name.clear();
        self.db_form_engine = DbEngine::Postgres;
        self.db_form_host.clear();
        self.db_form_port = DbEngine::Postgres.default_port().to_string();
        self.db_form_database.clear();
        self.db_form_query_timeout = DEFAULT_QUERY_TIMEOUT_SECS.to_string();
        self.db_form_athena_workgroup.clear();
        self.db_form_athena_output.clear();
        self.db_form_dto_as_timestamp = false;
        self.db_form_password_over_http = false;
        self.db_form_bq_also_show.clear();
        self.db_form_srv = false;
        self.db_form_auth_database.clear();
        self.db_form_ssl_mode = TlsMode::default();
        self.db_form_ca_file.clear();
        self.db_form_connect_via.clear();
        self.db_form_username.clear();
        self.db_form_auth = DbAuth::Password;
        self.db_form_region.clear();
        self.db_form_sso_start_url.clear();
        self.db_form_sso_region.clear();
        self.db_form_sso_account.clear();
        self.db_form_sso_role.clear();
        self.db_form_private_key.clear();
        self.db_form_client_id.clear();
        self.db_form_token_url.clear();
        self.db_form_sa_key.clear();
        self.db_form_oauth_client_id.clear();
        self.db_form_oauth_tenant.clear();
        self.db_form_allow_writes = false;
        self.db_form_skip_ask = false;
        self.db_form_ssh_on = false;
        self.db_form_ssh_host.clear();
        self.db_form_ssh_port = "22".to_string();
        self.db_form_ssh_user.clear();
        self.db_form_ssh_auth = crate::db::ssh_tunnel::SshAuth::Agent;
        self.db_form_ssh_key_path.clear();
        self.db_form_ssh_secret.clear();
        self.db_form_ssh_accept_new = false;
        self.db_form_secret.clear();
        self.db_secret_status_msg = None;
        self.db_secret_clear_confirm = None;
        self.db_test_result = None;
        self.db_test_msg = None;
    }

    /// Validate + upsert the form into `draft.db_connections`, storing any
    /// entered password. Stable id: kept on edit, minted fresh on add.
    ///
    /// It asks only for what Test connection cannot do without (see
    /// [`DbEngine::needs_host`]). A refusal goes on the result line under the
    /// Save row, in red: drawn green under the secret row, it read as nothing
    /// happening.
    fn save_db_form(&mut self) {
        let name = self.db_form_name.trim().to_string();
        let engine = self.db_form_engine;
        let missing = if engine.is_file() {
            (name.is_empty() || self.db_form_database.trim().is_empty())
                .then_some("db.need_name_file")
        } else if engine.needs_host() {
            (name.is_empty() || self.db_form_host.trim().is_empty()).then_some("db.need_fields")
        } else {
            name.is_empty().then_some("dialog.snip_need_name")
        };
        if let Some(key) = missing {
            self.db_test_msg = Some((false, t(key)));
            return;
        }
        if crate::ui::settings::named::name_taken(
            &self.draft.db_connections,
            &name,
            &self.db_form_id,
        ) {
            self.db_test_msg = Some((false, t("cloud.name_taken")));
            return;
        }
        let via = self.db_form_connect_via.trim();
        if crate::db::tls::applies_to(engine)
            && !via.is_empty()
            && via.parse::<std::net::IpAddr>().is_err()
        {
            self.db_test_msg = Some((false, t("db.connect_via_not_ip")));
            return;
        }
        let id = if self.db_form_id.is_empty() {
            DbConnection::fresh_id()
        } else {
            self.db_form_id.clone()
        };
        let conn = self.form_connection(id.clone());
        match self.draft.db_connections.iter().position(|c| c.id == id) {
            Some(i) => self.draft.db_connections[i] = conn,
            None => self.draft.db_connections.push(conn),
        }
        let asks = !self.db_form_skip_ask;
        self.draft
            .set_assistant_asks(ConsentKind::Database, &id, asks);
        // The bastion credential is a second, separate keyring entry, so a
        // connection can carry both a database password and an SSH one.
        let ssh_secret = self.db_form_ssh_secret.trim().to_string();
        if !ssh_secret.is_empty() {
            let _ = db_secrets::set_ssh_secret(&id, &ssh_secret, &mut self.draft);
        } else if !self.db_form_ssh_on {
            // The tunnel was switched off: do not leave its credential behind.
            db_secrets::delete_ssh_secret(&id, &mut self.draft);
        }
        let secret = self.db_form_secret.trim().to_string();
        if !secret.is_empty() {
            match db_secrets::set_db_secret(&id, &secret, &mut self.draft) {
                Ok(true) => {
                    self.db_secret_status_msg = Some(t("cloud.secret_saved_keyring"));
                }
                Ok(false) => {
                    self.db_secret_status_msg = Some(t("cloud.secret_saved_plaintext"));
                }
                Err(e) => self.db_secret_status_msg = Some(e),
            }
        } else {
            self.db_secret_status_msg = Some(t("cloud.connection_saved"));
        }
        self.clear_db_form();
    }
}

/// A field's hover text, with the sentence saying what the field means on
/// an engine where it means something of its own.
fn with_extra(base: &str, extra: Option<&str>) -> String {
    match extra {
        Some(key) => format!("{} {}", t(base), t(key)),
        None => t(base),
    }
}

/// The Host field's hover text: what the engines that take several servers
/// make of a list, and where the HTTP engines need no host at all.
fn host_hint(engine: DbEngine) -> String {
    with_extra(
        "db.host_hint",
        match engine {
            DbEngine::MongoDb | DbEngine::Cassandra => Some("db.host_hint_many"),
            DbEngine::Elasticsearch | DbEngine::OpenSearch => Some("db.host_hint_search"),
            DbEngine::DynamoDb => Some("db.host_hint_dynamodb"),
            DbEngine::CosmosDb => Some("db.host_hint_cosmos"),
            DbEngine::Firestore => Some("db.host_hint_firestore"),
            _ => None,
        },
    )
}

/// The Database field's hover text, with what it means on the engines where
/// it is no database in the usual sense.
fn database_hint(engine: DbEngine) -> String {
    with_extra(
        "db.database_hint",
        match engine {
            DbEngine::Cassandra => Some("db.database_hint_keyspace"),
            DbEngine::MongoDb => Some("db.database_hint_mongodb"),
            DbEngine::Hana => Some("db.database_hint_hana"),
            DbEngine::Elasticsearch | DbEngine::OpenSearch => Some("db.database_hint_search"),
            DbEngine::DynamoDb => Some("db.database_hint_dynamodb"),
            DbEngine::CosmosDb => Some("db.database_hint_cosmos"),
            DbEngine::Firestore => Some("db.database_hint_firestore"),
            DbEngine::BigQuery => Some("db.database_hint_bigquery"),
            _ => None,
        },
    )
}

/// The Username field's hover text.
fn username_hint(engine: DbEngine) -> String {
    with_extra(
        "db.username_hint",
        match engine {
            DbEngine::Elasticsearch | DbEngine::OpenSearch => Some("db.username_hint_search"),
            DbEngine::DynamoDb => Some("db.username_hint_dynamodb"),
            DbEngine::CosmosDb => Some("db.username_hint_cosmos"),
            _ => None,
        },
    )
}

/// The secret field's hover text: what the secret is on the engines where
/// it is no password, then where it is kept. (The keyring sentence has no
/// full stop in any language, so it goes last.)
fn secret_hint(engine: DbEngine, kind: DbAuthKind) -> String {
    let what = match (engine, kind) {
        (DbEngine::DynamoDb, DbAuthKind::Password) => "db.password_hint_dynamodb",
        (DbEngine::CosmosDb, DbAuthKind::Password) => "db.password_hint_cosmos",
        (DbEngine::Elasticsearch | DbEngine::OpenSearch, DbAuthKind::Token) => {
            "db.token_hint_search"
        }
        _ => return t("db.password_hint"),
    };
    format!("{} {}", t(what), t("db.password_hint"))
}

#[cfg(test)]
#[path = "db_section_tests.rs"]
mod tests;
