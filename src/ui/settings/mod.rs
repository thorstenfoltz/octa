pub mod api_secrets;
pub mod chat_models;
pub mod chat_profiles;
pub mod chat_tools;
pub mod chat_troubleshoot;
pub mod cli_models;
pub mod cloud_secrets;
pub mod db_secrets;
mod dialog;
pub mod named;
pub mod secrets;
pub mod write_options_ui;
pub use write_options_ui::render_write_options;
mod zone_rows;
pub use zone_rows::zone_rows;

mod app_settings;
mod enums;

pub use app_settings::*;
pub use enums::*;
// Declared inside `dialog/` so the per-section renderers, which are its
// children, can reach `SettingsDialog`'s private fields.
pub use dialog::{
    ChatTestRequest, LibraryDrills, LibraryForm, LibraryFormKind, SecretPurge, SettingsDialog,
    ShortcutTakeover,
};
// Chrome shared by ~70 dialogs. It lives in `ui::dialog_chrome` now; the
// re-export keeps every `ui::settings::DialogSize` import working.
pub use super::dialog_chrome::{
    DialogSize, center_on_first_show, dialog_header, draw_result_message, draw_title_bar,
    draw_window_controls, remember_dialog_rect, size_dialog_window,
};

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
