//! Application startup: icon rendering, recent-files persistence,
//! and [`OctaApp::new`].

use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::ui::settings::{AppSettings, IconVariant, SettingsDialog};

use super::state::{OctaApp, TabState, UpdateState};

/// Render an SVG source string into a window-icon bitmap.
pub(crate) fn render_icon(svg_source: &str) -> egui::IconData {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg_source, &opt).expect("Failed to parse SVG");
    let icon_size = 256u32;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(icon_size, icon_size).expect("Failed to create pixmap");
    let size = tree.size();
    let sx = icon_size as f32 / size.width();
    let sy = icon_size as f32 / size.height();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    egui::IconData {
        rgba: pixmap.data().to_vec(),
        width: icon_size,
        height: icon_size,
    }
}

pub(crate) const COLUMN_TYPES: &[&str] = &[
    "String",
    "Int64",
    "Float64",
    "Boolean",
    "Date32",
    "Timestamp(Microsecond, None)",
    "Time64(Microsecond)",
    "Duration(Microsecond)",
];

impl OctaApp {
    pub(crate) fn new(
        initial_files: Vec<std::path::PathBuf>,
        settings: AppSettings,
        resolved_icon: IconVariant,
    ) -> Self {
        let theme_mode = settings.default_theme;
        let search_mode = settings.default_search_mode;
        let search_result_mode = settings.search_result_mode;
        let recent_files = Self::load_recent_files();
        // Push the configured first-load row cap into the streaming readers
        // (Parquet, CSV, TSV) which consult a process-wide atomic instead of
        // a hardcoded const. Re-applied whenever the user changes the setting.
        // The "Unlimited" checkbox overrides the numeric value with usize::MAX.
        let initial_cap = if settings.initial_load_rows_unlimited {
            usize::MAX
        } else {
            settings.initial_load_rows
        };
        octa::formats::set_initial_load_rows(initial_cap);
        // The app loads the rest of a file later and saves all of it back,
        // so its CSV/TSV reads check the whole file's character set first.
        // The CLI and `--mcp` never set this.
        octa::data::encoding::set_check_whole_file(true);
        octa::formats::compression::set_max_decompressed(settings.max_decompressed());
        settings.apply_time_settings();
        // Same shape for the date-layout vote in Change type: the numeric
        // value unless the Unlimited box overrides it.
        octa::data::retype::set_layout_sample(if settings.retype_layout_sample_unlimited {
            usize::MAX
        } else {
            settings.retype_layout_sample
        });
        // Apply the persisted UI language before any frame renders.
        octa::i18n::set_language(&settings.language);
        // Plain copies of protected files that a crashed session left behind.
        // A running Octa's folders hold their lock and are left alone.
        octa::formats::encrypt::sweep_stale_protected_dirs(&std::env::temp_dir());
        // Warn once at startup if the chat audit logs have grown past the
        // configured limit (so they don't accumulate unnoticed).
        let audit_warning = if settings.chat_audit_log_warn_enabled {
            let total = super::chat::audit::total_size_bytes();
            if total > settings.chat_audit_log_warn_bytes {
                Some((
                    format!(
                        "{} ({:.1} MB)",
                        octa::i18n::t("chat.audit_size_warning"),
                        total as f64 / (1024.0 * 1024.0),
                    ),
                    std::time::Instant::now(),
                ))
            } else {
                None
            }
        } else {
            None
        };
        // A GUI whose Open button silently does nothing is indistinguishable
        // from a hung one, and that is exactly what a missing desktop portal
        // looks like (see `file_io::file_dialog_available`). Say so, and put
        // it ahead of the audit warning: this one breaks opening files.
        let startup_warning = if super::file_io::file_dialog_available() {
            audit_warning
        } else {
            Some((
                octa::i18n::t("status_bar.no_file_dialog"),
                std::time::Instant::now(),
            ))
        };
        // A new version brings its own notes with it. They are baked into the
        // binary, so this needs neither a network round-trip nor the update
        // check: it is a fact about the build the user is running.
        let show_release_notes = super::dialogs::release_notes::should_show(
            settings.show_release_notes,
            &settings.last_release_notes_version,
            env!("CARGO_PKG_VERSION"),
        );
        // Build the chat panel state from settings before `settings` is moved.
        let chat = super::chat_panel::ChatPanelState::new(&settings);
        Self {
            chat,
            // Set by `main.rs`, the GUI start: the crash sentinel lives in the
            // real logs folder, and the unit tests build an `OctaApp` too.
            pending_crash_offer: false,
            tabs: vec![TabState::new(search_mode)],
            active_tab: 0,
            pending_close_tab: None,
            registry: octa::formats::FormatRegistry::new(),
            theme_mode,
            search_result_mode,
            search_history: super::search_history::load(),
            ask_history: super::ask_history::AskHistory::load(),
            sql_snippets: super::sql_snippets::load(),
            sql_snippet_save: None,
            sql_snippets_window_open: false,
            pending_snippet_delete: None,
            pending_same_source: None,
            tab_groups: Vec::new(),
            tile_sets: Vec::new(),
            tile_drawing: None,
            tab_group_dialog: None,
            close_queue: Vec::new(),
            exit_queue: None,
            exit_after_uploads: false,
            exit_after_copies: None,
            stop_ask: None,
            sql_snippets_window_size: octa::ui::settings::DialogSize::default(),
            chat_prompts: super::chat_prompts::load(),
            chat_prompt_save: None,
            zoom_percent: settings.zoom_percent(),
            settings,
            resolved_icon,
            settings_dialog: SettingsDialog::default(),
            search_focus_requested: false,
            show_close_confirm: false,
            confirmed_close: false,
            logo_texture: None,
            welcome_logo_texture: None,
            initial_files,
            instance: None,
            attention_pending: false,
            long_task: None,
            long_tasks: Default::default(),
            taskbar_icon_pending: true,
            pending_open_file: false,
            show_open_confirm: false,
            show_about_dialog: false,
            show_ai_report_dialog: false,
            my_address: None,
            last_work_calendar: None,
            show_documentation_dialog: false,
            documentation_size: octa::ui::settings::DialogSize::Normal,
            docs_active_section: 0,
            docs_search_query: String::new(),
            show_update_dialog: false,
            show_unalign_confirm: false,
            update_state: Arc::new(Mutex::new(UpdateState::Idle)),
            startup_update_started: false,
            startup_update_seen: false,
            pending_release_notes: show_release_notes,
            status_message: startup_warning,
            status_success: None,
            last_auto_save: std::time::Instant::now(),
            recent_files,
            nav_input: String::new(),
            nav_focus_requested: false,
            reload_target: None,
            pending_refresh: None,
            pending_overwrite_confirm: None,
            pending_partial_save_confirm: None,
            load_all: None,
            view_edit_prompt: None,
            partial_save_acknowledged: false,
            pending_table_picker: None,
            pending_sheet_picker: None,
            pending_compressed_origins: Vec::new(),
            pending_protected_origins: Vec::new(),
            pending_loads: Vec::new(),
            open_order: Default::default(),
            union_prep: None,
            union_progress: None,
            pending_layout: None,
            pending_editors: Vec::new(),
            pending_open_queue: std::collections::VecDeque::new(),
            recently_closed_tabs: std::collections::VecDeque::new(),
            tab_multi_selection: std::collections::HashSet::new(),
            welcome_logo_click_count: 0,
            welcome_logo_last_click: None,
            snowfall_until: None,
            christmas_until: None,
            new_year_until: None,
            pending_date_pickers: std::collections::VecDeque::new(),
            pending_raw_perf_prompt: None,
            pending_date_warning: None,
            pending_date_parse_warning: None,
            pending_trim_warning: None,
            pending_number_warning: None,
            pending_number_pickers: std::collections::VecDeque::new(),
            pending_file_repair: None,
            pending_round_save: None,
            write_refusal: None,
            pending_xlsx_style_save: None,
            pending_zone_save: None,
            pending_emptied_save: None,
            pending_workbook_prompt: None,
            pending_save_as: None,
            password_save: None,
            saving_automatically: false,
            versioned_paths: std::collections::HashSet::new(),
            file_versions_dialog: None,
            xlsx_style_remember: false,
            pending_schema_change_save: None,
            pending_db_write_back: None,
            db_write_back_job: None,
            db_conflicts: None,
            ask_filter_job: None,
            full_scan_job: None,
            load_cap_to_restore: None,
            ask_sql_job: None,
            join_keys_dialog: None,
            join_diag_dialog: None,
            harmonise_dialog: None,
            db_compare_dialog: None,
            folder_compare: None,
            pending_pair_compare: None,
            pending_hit: None,
            pending_db_search: None,
            drift_dialog: None,
            merge_versions_dialog: None,
            test_data_dialog: None,
            pending_large_file_notice: None,
            large_convert_job: None,
            large_open_job: None,
            graph_exports: Vec::new(),
            large_check_bypass: None,
            rel_map_dialog: None,
            run_flow: None,
            db_copy_dialog: None,
            closed_db_copies: Vec::new(),
            db_export_dialog: None,
            cloud_transfer_dialog: None,
            closed_transfers: Vec::new(),
            cloud_upload_dialog: None,
            pending_uploads: Vec::new(),
            pending_parse_modal: None,
            schema_export: None,
            pivot_dialog: None,
            timeseries_dialog: None,
            batch_convert_dialog: None,
            workbook_dialog: None,
            open_url_dialog: None,
            api_endpoint_dialog: None,
            schema_drift_dialog: None,
            report_dialog: None,
            fuzzy_join_dialog: None,
            last_report_path: None,
            multi_sort_dialog: None,
            git_compare_dialog: None,
            correlation_dialog: None,
            lookups_dialog: None,
            cell_history_dialog: None,
            binary_viewer: None,
            binary_temp_dir: None,
            dist_compare_dialog: None,
            referential_dialog: None,
            units_dialog: None,
            transform_dialog: None,
            conditional_column_dialog: None,
            rename_columns_state: None,
            random_sample_dialog: None,
            hash_columns_dialog: None,
            calculated_column_dialog: None,
            classify_dialog: None,
            fill_series_dialog: None,
            command_search: None,
            cohort_dialog: None,
            funnel_dialog: None,
            rfm_dialog: None,
            bands_dialog: None,
            pseudonymise_dialog: None,
            restore_values_dialog: None,
            convert_units_dialog: None,
            sepa_dialog: None,
            reference_jobs: Default::default(),
            reference_started: false,
            reference_errors: Vec::new(),
            ocr_work: Default::default(),
            pending_ocr_prompt: None,
            ocr_declined: Default::default(),
            reference_dialog: None,
            new_table_dialog: None,
            tidy_up_dialog: None,
            pdf_export_dialog: None,
            bookmark_draft: None,
            auto_refresh_dialog: None,
            billed_warned: std::collections::HashSet::new(),
            tab_rename_draft: None,
            anonymize_dialog: None,
            impute_dialog: None,
            retype_dialog: None,
            passphrase_prompt: None,
            show_tab_memory: false,
            tab_memory_size: Default::default(),
            outlier_dialog: None,
            pii_dialog: None,
            fuzzy_duplicates_dialog: None,
            partition_dialog: None,
            union_dialog: None,
            join_dialog: None,
            directory_tree: None,
            git_marks: crate::app::git_marks::GitMarksCache::new(),
            konami_index: 0,
            confetti_until: None,
            logo_click_count: 0,
            logo_last_click: None,
            rainbow_active: false,
            eggs: Default::default(),
            readonly_mode: false,
            pending_readonly_notice: None,
            startup_pin_load_done: false,
            multi_search: super::multi_search::MultiSearchState::new(search_mode),
            cleanup_panel: super::cleanup_panel::CleanupPanelState::default(),
            column_navigator_visible: false,
            column_navigator_query: String::new(),
            edit_audit_visible: false,
            recipe_panel_visible: false,
            apply_recipe_dialog: None,
            recipe_key_dialog: None,
            api_pending_open: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            api_reads: Vec::new(),
            pending_tab_edits: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            cloud_browser: super::cloud_browser::CloudBrowserState::default(),
            db_browser: super::db_browser::DbBrowserState::default(),
            db_conn_cache: super::db_conn_cache::DbConnCache::default(),
            sql_server_job: None,
            pushdown_job: None,
            rows_behind_job: None,
            pushdown_error: None,
            sql_history: octa::sql::history::load(),
            server_columns: Default::default(),
            db_load_job: None,
        }
    }

    pub(crate) fn recent_files_path() -> Option<std::path::PathBuf> {
        octa::config_paths::RECENT.path()
    }

    pub(crate) fn load_recent_files() -> Vec<String> {
        #[derive(serde::Deserialize)]
        struct RecentData {
            #[serde(default)]
            files: Vec<String>,
        }
        Self::recent_files_path()
            .and_then(|p| {
                octa::config_paths::read_own(&p, |s| toml::from_str::<RecentData>(s).ok())
            })
            .map(|d| d.files)
            .unwrap_or_default()
    }

    pub(crate) fn save_recent_files(&self) {
        #[derive(serde::Serialize)]
        struct RecentData<'a> {
            files: &'a [String],
        }
        if let Some(path) = Self::recent_files_path() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(contents) = toml::to_string_pretty(&RecentData {
                files: &self.recent_files,
            }) {
                let _ = octa::formats::write_atomically(&path, |tmp| {
                    Ok(std::fs::write(tmp, contents)?)
                });
            }
        }
    }

    pub(crate) fn add_recent_file(&mut self, file_path: &str) {
        let canonical = std::fs::canonicalize(file_path)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| file_path.to_string());
        self.recent_files.retain(|p| p != &canonical);
        self.recent_files.insert(0, canonical);
        let max = self.settings.max_recent_files;
        self.recent_files.truncate(max);
        self.save_recent_files();
    }
}
