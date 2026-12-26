//! Compare view: side-by-side comparison of two files. Two sub-modes that
//! the user toggles in the view's toolbar:
//!
//! - **TextDiff** - line-by-line git-style diff of raw content (`similar` crate).
//! - **RowHashDiff** - hash user-picked columns per row, set-difference rows
//!   between left and right (`blake3` crate). Order doesn't matter; only the
//!   column content. Cross-format because hashing sees only cell text.
//!
//! The left side is the active tab; the right side lives on
//! `TabState::compare_right_*` and is populated by the
//! "View -> Compare with..." menu entry.

use eframe::egui;
use egui::RichText;

use octa::data::CompareMode;

use crate::app::state::TabState;
use crate::ui;
use ui::theme::ThemeMode;

pub mod hash;
pub mod key_diff;
pub mod row_diff;
pub mod text_diff;
pub mod tolerance;

/// The last worked-out comparison of the table-based sub-modes, kept on
/// the tab so a frame draws it instead of computing it again. One slot:
/// switching sub-mode works the new one out once.
pub enum CompareCache {
    Keys(Box<key_diff::KeyDiffCache>),
    Rows(Box<row_diff::RowDiffCache>),
    /// A row hash diff still being worked out, a slice per frame.
    RowsHashing(Box<row_diff::RowDiffJob>),
}

/// User actions emitted by the Compare view in one frame.
#[derive(Default)]
pub struct CompareAction {
    /// Clear the right-side and exit Compare back to Table view.
    pub close: bool,
    /// **Open as table** on an Ordered or Join result: the whole result,
    /// for the app to open in a tab of its own.
    pub open_table: Option<octa::data::DataTable>,
}

/// Render the Compare view. Returns user actions for the app shell to dispatch.
pub fn render_compare_view(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    theme_mode: ThemeMode,
    syntax_highlight_max_bytes: usize,
    readonly: bool,
    tab_size: usize,
) -> CompareAction {
    let mut action = CompareAction::default();
    let colors = ui::theme::ThemeColors::for_mode(theme_mode);

    // Dismissable error banner. Shown when the right-side file failed to
    // load via the standard FormatRegistry path.
    if let Some(err) = tab.compare_error.clone() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("⚠ {err}"))
                    .color(colors.warning)
                    .size(12.0),
            );
            if ui.small_button("✕").clicked() {
                tab.compare_error = None;
            }
        });
        ui.add_space(4.0);
    }

    // Toolbar: which file is on which side + mode toggle + close.
    octa::ui::control_row::control_line(ui, |ui| {
        let left_full = tab
            .table
            .source_path
            .clone()
            .unwrap_or_else(|| octa::i18n::t("msg.tab_untitled"));
        let right_full = tab
            .compare_right_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| octa::i18n::t("views.no_file"));
        let left_label = short_filename(&left_full);
        // The name the status column uses: another tab's name, else the file.
        let right_label = tab.compare_right_name();
        // The text diff's left pane is a real editor, so say so on the row
        // that names the side, and say why when it is not.
        // A binary format has no text on either side, so neither note is
        // true of it; only a genuinely locked tab gets the read-only reason.
        let left_note = match (tab.compare_mode, readonly, tab.raw_content.is_some()) {
            (CompareMode::TextDiff, true, _) => Some(octa::i18n::t("compare.left_readonly")),
            (CompareMode::TextDiff, false, true) => Some(octa::i18n::t("compare.left_editable")),
            _ => None,
        };
        let left_hover = match left_note {
            Some(note) => format!("{left_full}\n{note}"),
            None => left_full.clone(),
        };
        let right_hover = if tab.compare_mode == CompareMode::TextDiff {
            format!("{right_full}\n{}", octa::i18n::t("compare.right_readonly"))
        } else {
            right_full.clone()
        };
        ui.label(RichText::new(octa::i18n::t("views.left_label")).strong())
            .on_hover_text(&left_hover);
        ui.label(RichText::new(left_label).color(colors.text_secondary))
            .on_hover_text(&left_hover);
        ui.add_space(12.0);
        ui.label(RichText::new(octa::i18n::t("views.right_label")).strong())
            .on_hover_text(&right_hover);
        ui.label(RichText::new(right_label).color(colors.text_secondary))
            .on_hover_text(&right_hover);
        ui.add_space(16.0);
        // Mode toggle. Each radio commits the new mode immediately -
        // there's no Apply step, the renderers are cheap enough.
        for mode in [
            CompareMode::TextDiff,
            CompareMode::RowHashDiff,
            CompareMode::Ordered,
            CompareMode::Join,
        ] {
            if ui
                .radio_value(&mut tab.compare_mode, mode, mode.label_t())
                .clicked()
            {
                // Selecting a new mode is the moment to clear stale
                // per-mode UI state (e.g. column-pick highlights), but
                // both modes are stateless beyond the columns the user
                // picked, so nothing to do here yet.
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(octa::i18n::t("common.close")).clicked() {
                action.close = true;
            }
        });
    });
    ui.separator();

    // Refuse to render when nothing was loaded for the right side. Should
    // be unreachable if the menu entry validated before setting view_mode.
    if tab.compare_right_path.is_none() {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new(octa::i18n::t("views.pick_right").replace(
                    "{menu}",
                    &format!(
                        "{} > {}",
                        octa::i18n::t("menu.view"),
                        octa::i18n::t("view_menu.compare_with")
                    ),
                ))
                .color(colors.text_muted),
            );
        });
        return action;
    }

    // The right-hand file is still being read on a worker.
    if tab.compare_loading.is_some() {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new(octa::i18n::t("msg.busy_loading_file")).color(colors.text_muted),
            );
        });
        return action;
    }

    match tab.compare_mode {
        CompareMode::TextDiff => {
            text_diff::render(
                ui,
                tab,
                theme_mode,
                syntax_highlight_max_bytes,
                readonly,
                tab_size,
            );
        }
        CompareMode::RowHashDiff => {
            row_diff::render(ui, tab, theme_mode);
        }
        CompareMode::Ordered => {
            action.open_table = key_diff::render(ui, tab, theme_mode, false);
        }
        CompareMode::Join => {
            action.open_table = key_diff::render(ui, tab, theme_mode, true);
        }
    }

    action
}

/// Trim a path to the bare filename for compact toolbar labels.
fn short_filename(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}
