use super::*;

#[test]
fn panel_positions_default_and_round_trip_through_toml() {
    let s = AppSettings::default();
    assert_eq!(s.chat_panel_position, PanelPosition::Right);
    assert_eq!(s.column_navigator_position, PanelPosition::Left);
    assert_eq!(s.edit_audit_position, PanelPosition::Bottom);

    // An existing settings file written before the rename still loads: the
    // variant names are what serialise, and they have not changed.
    let toml = r#"chat_panel_position = "Bottom""#;
    let loaded: AppSettings = toml::from_str(toml).expect("parses");
    assert_eq!(loaded.chat_panel_position, PanelPosition::Bottom);
}

#[test]
fn a_language_saved_under_its_old_code_loads_under_the_new_one() {
    let read = |text: &str| toml::from_str::<AppSettings>(text).unwrap().language;
    assert_eq!(read("language = \"no\""), "nb");
    assert_eq!(read("language = \"pt\""), "pt-pt");
    assert_eq!(read("language = \"sr\""), "sr-cyrl");
    assert_eq!(read("language = \"zh\""), "zh-hans");
    assert_eq!(read("language = \"de\""), "de");
    assert_eq!(read(""), "en");
}

#[test]
fn the_graphs_boxes_show_50_entries_and_unlimited_lifts_it() {
    let mut s = AppSettings::default();
    assert_eq!(s.json_graph_items_cap(), 50);
    let loaded: AppSettings = toml::from_str("json_graph_items = 0").expect("parses");
    assert_eq!(
        loaded.json_graph_items_cap(),
        1,
        "an empty box says nothing"
    );
    s.json_graph_items_unlimited = true;
    assert_eq!(s.json_graph_items_cap(), usize::MAX);
}

#[test]
fn folder_compare_cap_defaults_to_100k_and_unlimited_lifts_it() {
    let mut s = AppSettings::default();
    assert_eq!(s.folder_compare_max_files, 100_000);
    assert_eq!(s.folder_compare_cap(), 100_000);
    // A file written before the field existed gets the same default.
    let loaded: AppSettings = toml::from_str("").expect("parses");
    assert_eq!(loaded.folder_compare_max_files, 100_000);
    s.folder_compare_max_files_unlimited = true;
    assert_eq!(s.folder_compare_cap(), usize::MAX);
}

#[test]
fn time_settings_default_on_and_clock() {
    let s = AppSettings::default();
    assert!(s.detect_times_on_open);
    assert_eq!(s.duration_style, crate::data::times::DurationStyle::Clock);
    let old: AppSettings = toml::from_str("").unwrap();
    assert!(
        old.detect_times_on_open,
        "a settings.toml from before keeps detection on"
    );
}

#[test]
fn zoom_defaults_to_100_and_stays_between_25_and_500() {
    assert_eq!(AppSettings::default().zoom_percent(), 100);
    let old: AppSettings = toml::from_str("").unwrap();
    assert_eq!(old.zoom_percent(), 100, "a settings.toml from before");
    for (written, used) in [(0, 25), (130, 130), (9000, 500)] {
        let s: AppSettings = toml::from_str(&format!("zoom_percent = {written}")).unwrap();
        assert_eq!(s.zoom_percent(), used, "zoom_percent = {written}");
    }
}

#[test]
fn zoom_step_defaults_to_5_and_stays_between_1_and_25() {
    assert_eq!(AppSettings::default().zoom_step(), 5);
    let old: AppSettings = toml::from_str("").unwrap();
    assert_eq!(old.zoom_step(), 5, "a settings.toml from before keeps 5");
    for (written, used) in [(0, 1), (12, 12), (99, 25)] {
        let s: AppSettings = toml::from_str(&format!("zoom_step = {written}")).unwrap();
        assert_eq!(s.zoom_step(), used, "zoom_step = {written}");
    }
}

#[test]
fn every_connection_asks_in_a_settings_file_from_before() {
    let s: AppSettings = toml::from_str("").unwrap();
    assert!(s.assistant_without_asking.is_empty());
}

#[test]
fn consent_keys_name_the_kind_and_the_id() {
    assert_eq!(ConsentKind::Database.key("db-1"), "db:db-1");
    assert_eq!(ConsentKind::Cloud.key("c-2"), "cloud:c-2");
    assert_eq!(ConsentKind::Api.key("api-3"), "api:api-3");
}

/// The user, 2026-11-29: keeping fetched library tables is its own switch,
/// no longer tied to Reopen last session. A settings file from before still
/// keeps them under the old key.
#[test]
fn fetched_library_tables_are_kept_without_reopen_last_session() {
    let old: AppSettings = toml::from_str(
        "restore_session = false\nrestore_session_libraries = true\n\
         library_cache_dir = \"cache\"\n",
    )
    .unwrap();
    assert!(old.keep_library_tables);
    let cfg = old.library_cache_config().expect("a cache folder");
    assert!(cfg.keep, "kept although Reopen last session is off");
    let fresh: AppSettings = toml::from_str("").unwrap();
    assert!(!fresh.keep_library_tables, "off by default");
    let written = toml::to_string(&old).unwrap();
    assert!(written.contains("keep_library_tables = true"), "{written}");
}

#[test]
fn old_settings_files_get_the_word_table_limit() {
    let s: AppSettings = toml::from_str("").unwrap();
    assert_eq!(s.doc_max_auto_tables, 5);
}

#[test]
fn the_map_sample_defaults_to_1000_and_unlimited_reads_every_row() {
    let mut s = AppSettings::default();
    assert_eq!(s.pii_map_sample(), Some(1_000));
    s.pii_map_sample_rows = 0;
    assert_eq!(s.pii_map_sample(), Some(1), "never zero rows");
    s.pii_map_sample_rows_unlimited = true;
    assert_eq!(s.pii_map_sample(), None);
    let old: AppSettings = toml::from_str("").unwrap();
    assert_eq!(
        old.pii_map_sample_rows, 1_000,
        "a settings file from before keeps the default"
    );
}

/// A BigQuery connection saved before 0.23.2 browsed `database` and paid
/// through `billing_project`. It loads with the paying project in Database
/// and the browsed one under Also show, so it reaches the same data.
#[test]
fn an_old_billing_project_loads_as_database_with_the_browsed_project_shown() {
    let mut conn = crate::db::DbConnection::file(
        "bq1".into(),
        "BigQuery",
        crate::db::DbEngine::BigQuery,
        "bigquery-public-data",
        false,
    );
    conn.auth = crate::db::DbAuth::GcpAdc;
    let settings = AppSettings {
        db_connections: vec![conn],
        ..AppSettings::default()
    };
    let new_shape = toml::to_string(&settings).unwrap();
    assert!(!new_shape.contains("also_show"), "empty list not written");
    let old = new_shape.replace(
        "database = \"bigquery-public-data\"",
        "database = \"bigquery-public-data\"\nbilling_project = \"mine\"",
    );
    assert_ne!(old, new_shape, "the old key went in");

    let loaded: AppSettings = toml::from_str(&settle_billing_projects(old)).unwrap();
    let c = &loaded.db_connections[0];
    assert_eq!(c.database, "mine");
    assert_eq!(c.also_show, ["bigquery-public-data"]);

    // A file without the old key is read exactly as written.
    assert_eq!(settle_billing_projects(new_shape.clone()), new_shape);
}
