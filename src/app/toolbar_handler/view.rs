//! Dispatch for the View menu's [`ToolbarAction`] fields.
//!
//! One file per menu, mirroring `ui::toolbar::view_menu`, so a menu entry and
//! the code it runs sit in matching files.

use eframe::egui;

use octa::ui;

use crate::app::state::OctaApp;

impl OctaApp {
    /// Run every View-menu action set on `action`.
    pub(super) fn dispatch_view_menu(
        &mut self,
        ctx: &egui::Context,
        action: &ui::toolbar::ToolbarAction,
    ) {
        if action.zoom_in {
            self.set_zoom(ctx, self.zoom_percent + self.settings.zoom_step());
        }
        if action.zoom_out {
            self.set_zoom(
                ctx,
                self.zoom_percent.saturating_sub(self.settings.zoom_step()),
            );
        }
        if action.zoom_reset {
            self.set_zoom(ctx, 100);
        }
        if let Some(new_mode) = action.view_mode_changed {
            self.tabs[self.active_tab].view_mode = new_mode;
        }
        if let Some(layout) = action.tile {
            self.tile_selected(self.active_tab, layout);
        }
        if action.untile {
            self.untile_active();
        }
        if action.toggle_readonly {
            self.toggle_readonly();
        }
        if action.toggle_follow {
            self.toggle_follow(self.active_tab);
        }
        if action.open_auto_refresh {
            self.open_auto_refresh(self.active_tab);
        }
        if action.toggle_invisibles {
            self.settings.show_invisible_chars = !self.settings.show_invisible_chars;
            self.settings.save();
        }
        // Each entry owns one orientation: clicking it turns the split on in
        // that orientation, or off again when it is already the one showing.
        if action.toggle_split_view {
            let state = &mut self.tabs[self.active_tab].table_state;
            state.set_split(!(state.is_split() && !state.split_side_by_side), false);
        }
        if action.toggle_split_side_by_side {
            let state = &mut self.tabs[self.active_tab].table_state;
            state.set_split(!(state.is_split() && state.split_side_by_side), true);
        }
        if action.add_split_pane {
            self.change_split_panes(true);
        }
        if action.remove_split_pane {
            self.change_split_panes(false);
        }
        if action.compare_with {
            self.begin_compare_with();
        }
        if action.open_git_compare {
            self.open_git_compare_dialog();
        }
        if let Some(reader_name) = action.open_as {
            self.reopen_active_as(reader_name);
        }
        if let Some(id) = action.reopen_charset {
            self.reopen_active_with_charset(id);
        }
        if action.open_tab_memory {
            self.open_tab_memory();
        }
        if action.toggle_edit_audit {
            self.toggle_edit_audit();
        }
        if action.toggle_recipe_panel {
            self.toggle_recipe_panel();
        }
        if action.open_apply_recipe {
            self.pick_and_apply_recipe();
        }
    }

    /// One more band, or one fewer, within the 2..=`MAX_SPLIT_PANES` range.
    /// Silent when it cannot: the menu entry that asks for this is disabled
    /// with a hint saying why, and a key bound to it should not nag.
    pub(crate) fn change_split_panes(&mut self, add: bool) {
        let state = &mut self.tabs[self.active_tab].table_state;
        if add {
            state.add_split_pane();
        } else {
            state.remove_split_pane();
        }
    }
}
