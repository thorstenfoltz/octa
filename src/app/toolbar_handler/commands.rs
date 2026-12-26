//! The commands that are a menu entry and nothing else. Find a command and a
//! key bound to one make the menu's own choice: the same [`ToolbarAction`],
//! through the same handlers.

use eframe::egui;

use octa::data::ViewMode;
use octa::ui::shortcuts::ShortcutAction as SA;
use octa::ui::toolbar::{ParseScope, ToolbarAction};

use crate::app::state::OctaApp;

impl OctaApp {
    /// What the menu entry behind `a` asks for, with the selection as it is
    /// now. `None` for a command that has code of its own.
    fn menu_choice(&self, a: SA) -> Option<ToolbarAction> {
        let cell = self.tabs[self.active_tab].table_state.selected_cell;
        let mut x = ToolbarAction::default();
        match a {
            SA::InsertColumn => x.add_column = true,
            SA::DeleteColumns => x.delete_column = true,
            SA::DetectDates => x.detect_dates = true,
            SA::FixDuplicateNames => x.fix_duplicate_columns = true,
            SA::MoveColumnLeft => x.move_col_left = true,
            SA::MoveColumnRight => x.move_col_right = true,
            SA::SortColumnsAsc => x.sort_columns_asc = true,
            SA::SortColumnsDesc => x.sort_columns_desc = true,
            SA::ShowHiddenColumns => x.show_all_columns = true,
            SA::MoveRowUp => x.move_row_up = true,
            SA::MoveRowDown => x.move_row_down = true,
            SA::ParseCell => {
                x.parse_in_new_tab = cell.map(|(row, col)| ParseScope::Cell { row, col });
            }
            SA::ParseRow => x.parse_in_new_tab = cell.map(|(row, _)| ParseScope::Row { row }),
            SA::ParseColumn => x.parse_in_new_tab = cell.map(|(_, col)| ParseScope::Column { col }),
            SA::ParseTable => x.parse_in_new_tab = Some(ParseScope::Table),
            SA::SortRowsAsc => x.sort_rows_asc_by = cell.map(|(_, col)| col),
            SA::SortRowsDesc => x.sort_rows_desc_by = cell.map(|(_, col)| col),
            SA::ClearMark => x.clear_marks = self.selection_mark_keys(),
            SA::ClearAllMarks => x.clear_all_marks = true,
            SA::FirstRowIsHeader => x.toggle_first_row_header = true,
            SA::DiscardEdits => x.discard_edits = true,
            SA::ViewTable => x.view_mode_changed = Some(ViewMode::Table),
            SA::ViewRaw => x.view_mode_changed = Some(ViewMode::Raw),
            SA::ViewMarkdown => x.view_mode_changed = Some(ViewMode::Markdown),
            SA::ViewNotebook => x.view_mode_changed = Some(ViewMode::Notebook),
            SA::ViewEpub => x.view_mode_changed = Some(ViewMode::EpubReader),
            SA::ViewMap => x.view_mode_changed = Some(ViewMode::Map),
            SA::ViewRecord => x.view_mode_changed = Some(ViewMode::Record),
            SA::ViewTimeline => x.view_mode_changed = Some(ViewMode::Timeline),
            SA::ViewJsonTree => x.view_mode_changed = Some(ViewMode::JsonTree),
            SA::ViewYamlTree => x.view_mode_changed = Some(ViewMode::YamlTree),
            SA::CompareWith => x.compare_with = true,
            SA::ToggleInvisibles => x.toggle_invisibles = true,
            SA::CloseDirectory => x.close_directory = true,
            SA::CheckForUpdates if octa::platform::is_store_packaged() => x.open_store_page = true,
            SA::CheckForUpdates => x.check_for_updates = true,
            SA::ExportDebugReport => x.export_debug_report = true,
            SA::ShowAbout => x.show_about = true,
            _ => return None,
        }
        Some(x)
    }

    /// Run `a` as its menu entry would, unless the menu greys that now.
    pub(crate) fn run_menu_command(&mut self, ctx: &egui::Context, a: SA) {
        if let Some(choice) = self.menu_choice(a)
            && self.command_unavailable(a).is_none()
        {
            self.dispatch_toolbar_action(ctx, choice);
        }
    }
}
