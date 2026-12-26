//! Binary-only application shell: the `OctaApp` struct and everything that
//! drives it (dialogs, toolbar actions, keyboard shortcuts, view-mode
//! rendering, update-install flow). Lives under `src/app/` so it stays out
//! of the public library surface.

pub(crate) mod api_browser;
pub(crate) mod archives;
pub(crate) mod ask_box;
pub(crate) mod ask_filter_job;
pub(crate) mod ask_history;
pub(crate) mod ask_sql_job;
pub(crate) mod auto_save;
pub(crate) mod bg_rows;
pub(crate) mod central_panel;
pub(crate) mod chart_server;
pub(crate) mod chat;
pub(crate) mod chat_panel;
pub(crate) mod chat_prompts;
pub(crate) mod cleanup_panel;
pub(crate) mod clipboard;
pub(crate) mod cloud_browser;
pub(crate) mod cloud_tree;
pub(crate) mod column_cast_job;
pub(crate) mod column_navigator;
pub(crate) mod command_search;
pub(crate) mod config_json;
pub(crate) mod date_detect;
pub(crate) mod db_browser;
pub(crate) mod db_conn_cache;
pub(crate) mod db_tree;
pub(crate) mod db_view;
pub(crate) mod dialogs;
pub(crate) mod easter_eggs;
pub(crate) mod edit_audit;
pub(crate) mod edit_ops;
pub(crate) mod file_io;
pub(crate) mod find_replace;
pub(crate) mod flag_guard;
pub(crate) mod folder_compare;
pub(crate) mod full_scan;
pub(crate) mod git_marks;
pub(crate) mod header_rows;
pub(crate) mod hide;
pub(crate) mod init;
pub(crate) mod instance;
pub(crate) mod large_file;
pub(crate) mod libraries;
pub(crate) mod live;
pub(crate) mod mark_bookmark;
pub(crate) mod multi_search;
pub(crate) mod notify_watch;
pub(crate) mod pushdown;
#[cfg(all(test, target_os = "linux"))]
mod random_clicks_tests;
pub(crate) mod recipe;
pub(crate) mod refresh;
pub(crate) mod rows_behind;
pub(crate) mod search_history;
pub(crate) mod session;
pub(crate) mod shortcuts_dispatch;
pub(crate) mod sidebar;
pub(crate) mod sidebar_hidden;
pub(crate) mod slice_feed;
pub(crate) mod sql_panel;
pub(crate) mod sql_snippets;
pub(crate) mod state;
pub(crate) mod status_bar;
pub(crate) mod tabs;
pub(crate) mod toolbar_handler;
pub(crate) mod update_check;
pub(crate) mod update_loop;
pub(crate) mod view_sync;

pub(crate) use state::OctaApp;
