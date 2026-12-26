//! Translate keyboard input into state mutations on [`OctaApp`]. All
//! user-configurable bindings live in `self.settings.shortcuts`; the fixed
//! bindings (Ctrl+1..9 tab jump) are
//! hard-coded here because they aren't customizable.

use eframe::egui;

use octa::data::ViewMode;
use octa::ui::shortcuts::ShortcutAction as SA;
use strum::IntoEnumIterator;

use super::state::OctaApp;
use crate::view_modes;

impl OctaApp {
    pub(crate) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // While the Shortcuts grid is capturing a key, that key is input to
        // the grid and nothing else. `KeyCombo::triggered` enforces this for
        // every dispatch site (table view, clipboard actions, this one); the
        // early return here just skips the work.
        if octa::ui::shortcuts::capture_mode() {
            return;
        }
        let shortcuts = self.settings.shortcuts.clone();
        let action_fired = |a: SA| ctx.input(|i| shortcuts.triggered(a, i));

        // A remapped Copy / Cut binding becomes the event egui itself listens
        // for, before any panel renders. The winit layer only turns the
        // *platform* chord (Ctrl+C / Cmd+C) into `Event::Copy`, so without
        // this a user who rebinds Copy loses the ability to copy marked text
        // from a chat bubble, a dialog or any other label. Skipped when the
        // event is already there, so the default binding never fires twice.
        for (action, event) in [(SA::Copy, egui::Event::Copy), (SA::Cut, egui::Event::Cut)] {
            if action_fired(action) {
                ctx.input_mut(|i| {
                    if !i.events.contains(&event) {
                        i.events.push(event.clone());
                    }
                });
            }
        }

        if action_fired(SA::NewFile) {
            self.new_file();
        }
        if action_fired(SA::NewTable) {
            self.new_table_dialog = Some(super::state::NewTableState::default());
        }
        if action_fired(SA::OpenFile) {
            self.open_file();
        }
        if action_fired(SA::SaveFile) {
            // In the SQL editor, Save means the query's file, not the table.
            let tab = &self.tabs[self.active_tab];
            let in_sql_editor = tab.sql_panel_open
                && ctx.memory(|m| m.focused()) == Some(view_modes::sql_editor_id(tab.sql.id));
            if in_sql_editor {
                self.save_sql_file();
            } else if self.tabs[self.active_tab].saves_in_place() {
                self.save_file();
            } else if self.tabs[self.active_tab].table.col_count() > 0
                || self.tabs[self.active_tab].raw_content_modified
            {
                self.save_file_as();
            }
        }
        if action_fired(SA::SaveDbSql) {
            self.save_db_sql(self.active_tab);
        }
        // In the SQL editor (or its find box) Find and Replace mean the
        // query text, like Save means the query's file.
        let in_sql_find = {
            let tab = &self.tabs[self.active_tab];
            tab.sql_panel_open && view_modes::sql::find::owns_keyboard(ctx, tab.sql.id)
        };
        if action_fired(SA::FocusSearch) {
            if in_sql_find {
                view_modes::sql::find::open(&mut self.tabs[self.active_tab], ctx, false);
            } else {
                self.search_focus_requested = true;
            }
        }
        if action_fired(SA::ToggleFindReplace) {
            // A text editor reads Ctrl+H as "delete the character before the
            // caret" (egui's emacs binding), so the key has to stop here or
            // opening Replace also eats a character.
            ctx.input_mut(|i| shortcuts.combo(SA::ToggleFindReplace).consume(i));
            if in_sql_find {
                view_modes::sql::find::open(&mut self.tabs[self.active_tab], ctx, true);
            } else {
                self.open_find_box();
            }
        }
        if action_fired(SA::FindCommand) {
            // egui's text fields read Ctrl+K as "delete to the end of the line".
            ctx.input_mut(|i| shortcuts.combo(SA::FindCommand).consume(i));
            self.open_command_search(ctx);
        }
        if action_fired(SA::QuitApp) {
            self.request_exit(ctx);
        }
        if action_fired(SA::CloseTab) {
            if self.tabs[self.active_tab].is_modified() {
                self.pending_close_tab = Some(self.active_tab);
                self.show_close_confirm = true;
            } else {
                self.close_tab(self.active_tab);
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                    self.tabs[self.active_tab].title_display(),
                ));
            }
        }
        if action_fired(SA::NextTab) {
            self.active_tab = (self.active_tab + 1) % self.tabs.len();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                self.tabs[self.active_tab].title_display(),
            ));
        }
        if action_fired(SA::PrevTab) {
            if self.active_tab == 0 {
                self.active_tab = self.tabs.len() - 1;
            } else {
                self.active_tab -= 1;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                self.tabs[self.active_tab].title_display(),
            ));
        }
        // Ctrl+1..9: jump to tab by number (not user-configurable)
        let ctrl_held = ctx.input(|i| i.modifiers.command);
        for n in 1..=9u8 {
            let key = match n {
                1 => egui::Key::Num1,
                2 => egui::Key::Num2,
                3 => egui::Key::Num3,
                4 => egui::Key::Num4,
                5 => egui::Key::Num5,
                6 => egui::Key::Num6,
                7 => egui::Key::Num7,
                8 => egui::Key::Num8,
                9 => egui::Key::Num9,
                _ => unreachable!(),
            };
            if ctrl_held && ctx.input(|i| i.key_pressed(key)) {
                let idx = (n as usize) - 1;
                if idx < self.tabs.len() {
                    self.active_tab = idx;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                        self.tabs[self.active_tab].title_display(),
                    ));
                }
            }
        }
        // Only select all table rows when no TextEdit has focus - otherwise
        // Ctrl+A should scope to the text editor (SQL, raw, search bars, etc.)
        // and leave the table alone.
        let text_edit_focused = !octa::ui::shortcuts::command_firing()
            && ctx
                .memory(|m| m.focused())
                .and_then(|id| egui::TextEdit::load_state(ctx, id).map(|_| ()))
                .is_some();
        if action_fired(SA::SelectAllRows)
            && !text_edit_focused
            && self.tabs[self.active_tab].table.col_count() > 0
            && self.tabs[self.active_tab].table.row_count() > 0
        {
            self.tabs[self.active_tab].table_state.selected_rows.clear();
            self.tabs[self.active_tab].table_state.selected_cols.clear();
            for r in 0..self.tabs[self.active_tab].table.row_count() {
                self.tabs[self.active_tab]
                    .table_state
                    .selected_rows
                    .insert(r);
            }
        }
        // Copy / Cut / Paste - handled inside `render_central_panel` so SQL
        // editor, raw text editor, search bar, and any other earlier-rendered
        // TextEdits consume the clipboard events first. This avoids the
        // "Ctrl+V into the SQL editor also pastes into the table" bug.

        if action_fired(SA::ExportSqlResult)
            && self.tabs[self.active_tab]
                .sql
                .result
                .as_ref()
                .is_some_and(|t| t.col_count() > 0)
        {
            self.export_sql_result();
        }

        // ZoomIn also accepts Ctrl+Equals in addition to the user's binding -
        // on US layouts Ctrl++ is typed as Ctrl+= by the keyboard driver.
        let zoom_equals_fallback = shortcuts.combo(SA::ZoomIn).key == Some(egui::Key::Plus)
            && ctx.input(|i| {
                i.modifiers.command
                    && !i.modifiers.alt
                    && !i.modifiers.shift
                    && i.key_pressed(egui::Key::Equals)
            });
        if action_fired(SA::ZoomIn) || zoom_equals_fallback {
            self.set_zoom(ctx, self.zoom_percent + self.settings.zoom_step());
        }
        if action_fired(SA::ZoomOut) {
            self.set_zoom(
                ctx,
                self.zoom_percent.saturating_sub(self.settings.zoom_step()),
            );
        }
        if action_fired(SA::ZoomReset) {
            self.set_zoom(ctx, 100);
        }

        let lower_fired = action_fired(SA::LowercaseSelection);
        let upper_fired = action_fired(SA::UppercaseSelection);
        if lower_fired || upper_fired {
            let op = if upper_fired {
                view_modes::text_ops::CaseOp::Upper
            } else {
                view_modes::text_ops::CaseOp::Lower
            };
            // Consume the key press so built-in TextEdit bindings (e.g. egui's
            // Ctrl+U = delete-to-start-of-line, which ignores Alt) don't also
            // fire on the same event.
            let combo = self.settings.shortcuts.combo(if upper_fired {
                SA::UppercaseSelection
            } else {
                SA::LowercaseSelection
            });
            if let Some(key) = combo.key {
                let modifiers = egui::Modifiers {
                    alt: combo.alt,
                    ctrl: combo.ctrl,
                    shift: combo.shift,
                    mac_cmd: false,
                    command: combo.ctrl,
                };
                ctx.input_mut(|i| i.consume_key(modifiers, key));
            }
            let sql_id = view_modes::sql_editor_id(self.tabs[self.active_tab].sql.id);
            let raw_id = view_modes::raw_text::raw_editor_id(self.tabs[self.active_tab].id);
            let focused = ctx.memory(|m| m.focused());
            if focused == Some(sql_id) {
                let tab = &mut self.tabs[self.active_tab];
                view_modes::text_ops::apply_case_to_selection(ctx, sql_id, &mut tab.sql.query, op);
            } else if focused == Some(raw_id) {
                let readonly = self.is_readonly();
                let tab = &mut self.tabs[self.active_tab];
                if !readonly
                    && let Some(ref mut content) = tab.raw_content
                    && view_modes::text_ops::apply_case_to_selection(ctx, raw_id, content, op)
                {
                    tab.raw_content_modified = true;
                }
            } else if lower_fired {
                self.transform_selected_cells(str::to_lowercase);
            } else {
                self.transform_selected_cells(str::to_uppercase);
            }
        }
        if action_fired(SA::SaveFileAs)
            && (self.tabs[self.active_tab].table.col_count() > 0
                || self.tabs[self.active_tab].raw_content_modified)
        {
            self.save_file_as();
        }
        if action_fired(SA::SaveWithPassword)
            && (self.tabs[self.active_tab].table.col_count() > 0
                || self.tabs[self.active_tab].raw_content_modified)
        {
            self.begin_save_with_password();
        }
        if action_fired(SA::SaveToCloud)
            && (self.tabs[self.active_tab].table.col_count() > 0
                || self.tabs[self.active_tab].raw_content_modified)
        {
            self.open_cloud_upload(None);
        }
        if action_fired(SA::ReloadFile) {
            // Every tab with a source refreshes: a file, a database table, a
            // cloud object or an endpoint. Same key, same meaning: get me the
            // current data.
            self.request_refresh(self.active_tab, ctx);
        }
        if action_fired(SA::GoToCell) {
            self.nav_focus_requested = true;
        }
        if action_fired(SA::EditCell)
            && self.tabs[self.active_tab].table.col_count() > 0
            && !self.is_readonly()
        {
            let tab = &mut self.tabs[self.active_tab];
            let binary_mode = self.settings.binary_display_mode;
            if let Some((r, c)) = tab.table_state.selected_cell {
                let text = tab
                    .table
                    .get(r, c)
                    .map(|v| v.display_with_binary_mode(binary_mode))
                    .unwrap_or_default();
                tab.table_state.begin_edit(r, c, text);
            }
        }
        if action_fired(SA::DuplicateRow) && !self.is_readonly() {
            self.duplicate_selected_rows();
        }
        if action_fired(SA::DeleteRow) && !self.is_readonly() {
            self.delete_selected_rows();
        }
        if action_fired(SA::InsertRowBelow)
            && self.tabs[self.active_tab].table.col_count() > 0
            && !self.is_readonly()
        {
            let tab = &mut self.tabs[self.active_tab];
            let insert_at = tab
                .table_state
                .selected_cell
                .map(|(r, _)| r + 1)
                .unwrap_or(tab.table.row_count());
            tab.table.insert_row(insert_at);
            tab.filter_dirty = true;
        }
        if action_fired(SA::ToggleSqlPanel)
            && self.tabs[self.active_tab].view_mode == ViewMode::Table
        {
            self.toggle_sql_panel(self.active_tab);
        }
        // Outside the TextEdit guard below on purpose: the SQL editor having
        // focus is exactly when this is pressed. Acts on the editor's stored
        // selection, which survives focus moving elsewhere, like Run does.
        if action_fired(SA::ToggleSqlComment) {
            let shell = self.tabs[self.active_tab]
                .sql_target
                .as_deref()
                .and_then(|id| self.find_db_conn(id))
                .is_some_and(|c| {
                    c.engine.query_language() == Some(octa::db::QueryLanguage::MongoShell)
                });
            let tab = &mut self.tabs[self.active_tab];
            if tab.sql_panel_open && tab.view_mode == ViewMode::Table {
                let marker = if shell { "//" } else { "--" };
                view_modes::sql::toggle_comment_in_editor(ctx, &mut tab.sql, marker);
            }
        }
        // Works from inside the editor too, which is where it gets pressed.
        if action_fired(SA::AddSqlEditor) && self.tabs[self.active_tab].view_mode == ViewMode::Table
        {
            if self.tabs[self.active_tab].sql_panel_open {
                self.tabs[self.active_tab].add_sql_pane();
            } else {
                self.open_sql_panel(self.active_tab);
            }
        }
        if action_fired(SA::FormatSql) {
            let tab = &self.tabs[self.active_tab];
            if tab.sql_panel_open && tab.view_mode == ViewMode::Table {
                self.format_sql_editor(ctx);
            }
        }
        if action_fired(SA::ToggleSqlLibraries) {
            let tab = &mut self.tabs[self.active_tab];
            let on = !tab.sql_libraries;
            tab.set_sql_libraries(on);
        }
        if action_fired(SA::FitSqlResultColumns) {
            // Applied by the result grid on its next frame, where it can
            // measure text.
            let tab = &mut self.tabs[self.active_tab];
            if tab.sql_panel_open && tab.view_mode == ViewMode::Table {
                tab.sql.fit_columns = true;
            }
        }
        if action_fired(SA::OpenSqlFile) && self.tabs[self.active_tab].view_mode == ViewMode::Table
        {
            if !self.tabs[self.active_tab].sql_panel_open {
                self.open_sql_panel(self.active_tab);
            }
            self.open_sql_file();
        }
        if action_fired(SA::SaveSqlFileAs) {
            let tab = &self.tabs[self.active_tab];
            if tab.sql_panel_open && tab.view_mode == ViewMode::Table {
                self.save_sql_file_as();
            }
        }
        if action_fired(SA::ExplainQuery) {
            let tab = &self.tabs[self.active_tab];
            if tab.sql_panel_open && tab.view_mode == ViewMode::Table {
                self.explain_query(ctx);
            }
        }

        // Undo / Redo / Mark / OpenSettings / OpenDocumentation - gated on no
        // TextEdit being focused so Ctrl+Z inside the SQL editor / raw editor
        // / search bar undoes *text*, not the table, and so the F-key dialog
        // shortcuts don't pop a window out from under the user mid-typing.
        if !text_edit_focused {
            for a in SA::iter().filter(|a| action_fired(*a)) {
                self.run_menu_command(ctx, a);
            }
            if action_fired(SA::ExportWorkbook) {
                self.open_workbook_dialog();
            }
            if action_fired(SA::OpenUrl) {
                self.open_url_dialog();
            }
            if action_fired(SA::OpenApiEndpoint) {
                self.open_api_dialog();
            }
            if action_fired(SA::Undo) && !self.is_readonly() {
                self.do_undo();
            }
            if action_fired(SA::Redo) && !self.is_readonly() {
                self.do_redo();
            }
            // Colour marks are view state (`DataTable.marks`), not a data
            // edit. The context menu (`table_view/rows.rs`, `header.rs`)
            // and Edit -> Mark never consult `is_readonly()`, so gating
            // only the chord on it made Ctrl+M a silent no-op on every
            // live-DB tab that is not write-enabled - marking by menu
            // worked, the shortcut did nothing. All three paths agree now.
            if action_fired(SA::Mark) {
                let color = self.settings.default_mark_color;
                self.mark_selection_default(color);
            }
            if action_fired(SA::OpenSettings) {
                self.settings_dialog.open(&self.settings);
            }
            if action_fired(SA::OpenDocumentation) {
                self.show_documentation_dialog = true;
            }
            if action_fired(SA::OpenColumnFilter) {
                self.open_column_filter_dialog(None);
            }
            if action_fired(SA::CycleViewMode) {
                let tab = &mut self.tabs[self.active_tab];
                let modes = tab.available_view_modes();
                if modes.len() > 1 {
                    let current_idx = modes.iter().position(|m| *m == tab.view_mode).unwrap_or(0);
                    let next_idx = (current_idx + 1) % modes.len();
                    tab.view_mode = modes[next_idx];
                }
            }
            if action_fired(SA::ToggleReadOnly) {
                self.toggle_readonly();
            }
            if action_fired(SA::OpenJsonGraph) {
                let tab = &mut self.tabs[self.active_tab];
                if tab.available_view_modes().contains(&ViewMode::Graph) {
                    tab.view_mode = ViewMode::Graph;
                }
            }
            if action_fired(SA::ToggleFollow) {
                self.toggle_follow(self.active_tab);
            }
            if action_fired(SA::OpenAutoRefresh) {
                self.open_auto_refresh(self.active_tab);
            }
            if action_fired(SA::FitAllColumns) {
                // Cannot measure font widths without a Ui; queue the request
                // and let `draw_table` fulfil it on the next frame.
                self.tabs[self.active_tab]
                    .table_state
                    .fit_all_columns_requested = true;
            }
            if action_fired(SA::FitAllRows) {
                self.fit_all_rows();
            }
            if action_fired(SA::HideSelectedColumns) {
                self.tabs[self.active_tab].hide_columns_from(None);
            }
            if action_fired(SA::HideSelectedRows) {
                self.tabs[self.active_tab].hide_rows_from(None);
            }
            if action_fired(SA::ShowHiddenRows) {
                self.tabs[self.active_tab].show_hidden_rows();
            }
            if action_fired(SA::ReopenLastClosedTab) {
                self.reopen_last_closed_tab(ctx);
            }
            if action_fired(SA::CompareSelectedTabs) {
                // Needs exactly one Ctrl-click-selected tab. Multiple
                // selections are ambiguous (no defined left/right); zero
                // means the user pressed the key without staging anything.
                if self.tab_multi_selection.len() == 1
                    && let Some(&target) = self.tab_multi_selection.iter().next()
                {
                    self.begin_compare_with_tab(target);
                }
            }
            if action_fired(SA::ColumnValueFrequency) {
                let tab = &mut self.tabs[self.active_tab];
                if tab.table.col_count() > 0 {
                    // Prefer the column of the selected cell. With no cell
                    // selected we don't know which column the user means, so
                    // open the column picker instead of guessing column 0.
                    match tab
                        .table_state
                        .selected_cell
                        .map(|(_, c)| c)
                        .filter(|&c| c < tab.table.col_count())
                    {
                        Some(col) => {
                            tab.value_frequency_col = Some(col);
                            tab.value_frequency_size = octa::ui::settings::DialogSize::default();
                        }
                        None => tab.value_frequency_pick = true,
                    }
                }
            }
            if action_fired(SA::ExportSchema) {
                super::dialogs::schema_export::open(self);
            }
            if action_fired(SA::SaveTableToDb) {
                self.open_table_to_db_dialog();
            }
            if action_fired(SA::MultiSearch) {
                self.toggle_multi_search();
            }
            if action_fired(SA::ToggleChatMaximise) {
                self.toggle_chat_maximise();
            }
            if action_fired(SA::ToggleChatPanel) {
                self.toggle_chat_panel();
                // Consume the key so a focused TextEdit (e.g. the Markdown
                // editor) doesn't also act on it - egui's select-all is Ctrl+A
                // and ignores Shift, so the default Ctrl+Shift+A would otherwise
                // select all text in the editor too.
                let combo = self.settings.shortcuts.combo(SA::ToggleChatPanel);
                if let Some(key) = combo.key {
                    let modifiers = egui::Modifiers {
                        alt: combo.alt,
                        ctrl: combo.ctrl,
                        shift: combo.shift,
                        mac_cmd: false,
                        command: combo.ctrl,
                    };
                    ctx.input_mut(|i| i.consume_key(modifiers, key));
                }
            }
            if action_fired(SA::OpenChart) {
                self.open_chart_tab();
            }
            if action_fired(SA::FindDuplicates) {
                let tab = &mut self.tabs[self.active_tab];
                if tab.table.col_count() > 0 {
                    // Seed key from selection so the common one-column dedupe
                    // is two keys away (Ctrl+Shift+D, then Apply). Matches the
                    // toolbar-handler seeding path.
                    tab.find_duplicates_key_cols.clear();
                    if !tab.table_state.selected_cols.is_empty() {
                        for &c in &tab.table_state.selected_cols {
                            if c < tab.table.col_count() {
                                tab.find_duplicates_key_cols.insert(c);
                            }
                        }
                    } else if let Some((_, c)) = tab.table_state.selected_cell
                        && c < tab.table.col_count()
                    {
                        tab.find_duplicates_key_cols.insert(c);
                    }
                    tab.show_find_duplicates = true;
                }
            }
            if action_fired(SA::OpenFuzzyDuplicates)
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                let mut st = super::state::FuzzyDuplicatesState::default();
                if let Some((_, c)) = self.tabs[self.active_tab].table_state.selected_cell
                    && c < self.tabs[self.active_tab].table.col_count()
                {
                    st.key_cols.insert(c);
                }
                self.fuzzy_duplicates_dialog = Some(st);
            }
            if action_fired(SA::OpenPivot) && self.tabs[self.active_tab].table.col_count() > 0 {
                self.pivot_dialog = Some(super::state::PivotState::default());
            }
            if action_fired(SA::OpenTransform)
                && self.tabs[self.active_tab].table.col_count() > 0
                && !self.is_readonly()
            {
                self.transform_dialog = Some(super::state::TransformState::default());
            }
            if action_fired(SA::OpenHashColumns) {
                self.open_hash_columns();
            }
            if action_fired(SA::OpenCalculatedColumn) {
                self.open_calculated_column();
            }
            if action_fired(SA::OpenBands) {
                self.open_bands();
            }
            if action_fired(SA::OpenPseudonymise) {
                self.open_pseudonymise();
            }
            if action_fired(SA::OpenRestoreValues) {
                self.open_restore_values();
            }
            if action_fired(SA::OpenConvertUnits) {
                self.open_convert_units();
            }
            if action_fired(SA::OpenSepa) {
                self.open_sepa();
            }
            if action_fired(SA::OpenReferenceData) {
                self.open_reference_data();
            }
            if action_fired(SA::OpenClassify) {
                self.open_classify();
            }
            if action_fired(SA::FillSeries) {
                self.open_fill_series();
            }
            if action_fired(SA::OpenConditionalColumn)
                && self.tabs[self.active_tab].table.col_count() > 0
                && !self.is_readonly()
            {
                self.conditional_column_dialog =
                    Some(super::state::ConditionalColumnState::default());
            }
            if action_fired(SA::OpenAnonymize)
                && self.tabs[self.active_tab].table.col_count() > 0
                && !self.is_readonly()
            {
                self.anonymize_dialog = Some(super::state::AnonymizeState::default());
            }
            if action_fired(SA::OpenConditionalFormat)
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.tabs[self.active_tab].show_conditional_format = true;
            }
            if action_fired(SA::OpenValidation) && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.tabs[self.active_tab].show_validation = true;
            }
            if action_fired(SA::OpenMultiSort) && self.tabs[self.active_tab].table.col_count() > 0 {
                self.multi_sort_dialog = Some(super::state::MultiSortState::default());
            }
            if action_fired(SA::OpenSummary) && self.tabs[self.active_tab].table.col_count() > 0 {
                self.open_describe_tab(ctx);
            }
            if action_fired(SA::OpenNumberFormat)
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.open_column_format_for_selection();
            }
            if action_fired(SA::CopyAsMarkdown) {
                self.do_copy_markdown(ctx);
            }
            if action_fired(SA::CopyAsInList) {
                self.do_copy_in_list(ctx);
            }
            if action_fired(SA::CopyAsJson) {
                self.do_copy_as(ctx, octa::data::copy_formats::CopyAs::Json);
            }
            if action_fired(SA::CopyAsInsert) {
                self.do_copy_as(ctx, octa::data::copy_formats::CopyAs::Insert);
            }
            if action_fired(SA::OpenDedupe) && !self.is_readonly() {
                let tab = &mut self.tabs[self.active_tab];
                if tab.table.col_count() > 0 {
                    // Same dialog as Find duplicates, preset to the old
                    // Drop-duplicate-rows defaults: whole-row key, keep first.
                    tab.find_duplicates_key_cols = (0..tab.table.col_count()).collect();
                    tab.find_duplicates_mode = super::state::FindDuplicatesMode::Drop(
                        octa::data::dedupe::KeepWhich::First,
                    );
                    tab.show_find_duplicates = true;
                }
            }
            if action_fired(SA::OpenTabMemory) && !text_edit_focused {
                self.open_tab_memory();
            }
            if action_fired(SA::OpenRetypeColumn)
                && !text_edit_focused
                && !self.is_readonly()
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.open_retype_dialog();
            }
            if action_fired(SA::OpenImpute)
                && self.tabs[self.active_tab].table.col_count() > 0
                && !self.is_readonly()
            {
                self.impute_dialog = Some(super::state::ImputeState::default());
            }
            if action_fired(SA::OpenBatchConvert)
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                super::dialogs::batch_convert::open_for_folder(self, &path);
            }
            if action_fired(SA::OpenMergeVersions) {
                self.open_merge_versions_dialog();
            }
            if action_fired(SA::OpenFileVersions) {
                self.open_file_versions_dialog();
            }
            if action_fired(SA::ClearRecentFiles) {
                self.recent_files.clear();
                self.save_recent_files();
            }
            if action_fired(SA::OpenDbExport) {
                self.open_db_export_for_active_tab(ctx);
            }
            if action_fired(SA::LoadIntoDatabase) {
                self.open_cloud_load_for_active_tab();
            }
            if action_fired(SA::Libraries) {
                self.open_library_form(None);
            }
            if action_fired(SA::OpenTestData) && self.tabs[self.active_tab].table.col_count() > 0 {
                self.open_test_data_dialog();
            }
            if action_fired(SA::OpenSchemaDrift) {
                self.schema_drift_dialog = Some(super::state::SchemaDriftState::new(String::new()));
            }
            if action_fired(SA::OpenReport) && self.tabs[self.active_tab].table.col_count() > 0 {
                super::dialogs::report::open_report_dialog(self);
            }
            if action_fired(SA::OpenFuzzyJoin) {
                super::dialogs::fuzzy_join::open_fuzzy_join_dialog(self);
            }
            if action_fired(SA::OpenFileInternals)
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.open_file_internals_tab();
            }
            // These three surface their own status message when there is no
            // table, so they need no col_count guard.
            if action_fired(SA::OpenDbCompare) {
                self.open_db_compare_dialog(None, None);
            }
            if action_fired(SA::OpenFolderCompare) {
                self.folder_compare
                    .get_or_insert_with(super::dialogs::folder_compare::FolderCompareState::new);
            }
            if action_fired(SA::OpenDataDrift) {
                self.open_drift_dialog();
            }
            if action_fired(SA::OpenRelMap) {
                self.open_rel_map_dialog();
            }
            if action_fired(SA::OpenDbOverview) && !self.settings.db_connections.is_empty() {
                self.open_db_overview(None);
            }
            if action_fired(SA::OpenJoinKeys) {
                self.open_join_keys_dialog();
            }
            if action_fired(SA::OpenJoinDiag) {
                self.open_join_diag_dialog();
            }
            if action_fired(SA::OpenHarmonise) {
                self.harmonise_dialog = Some(super::state::HarmoniseState::new(String::new()));
            }
            if action_fired(SA::ToggleAskFilter) {
                let tab = &mut self.tabs[self.active_tab];
                tab.search_ask_mode = !tab.search_ask_mode;
                // As the toolbar's button does: the search text leaves the
                // screen, so the filter it applied goes with it.
                if !tab.search_text.is_empty() {
                    tab.search_text.clear();
                    tab.search_nav.reset();
                    tab.filter_dirty = true;
                }
                // Same follow-up as Toggle find & replace: flipping the mode is
                // only useful with the cursor in the box.
                self.search_focus_requested = true;
            }
            if action_fired(SA::OpenTimeseries) && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.timeseries_dialog = Some(super::state::TimeseriesState::default());
            }
            if action_fired(SA::OpenCohorts) {
                self.open_cohorts();
            }
            if action_fired(SA::OpenFunnel) {
                self.open_funnel();
            }
            if action_fired(SA::OpenRfm) {
                self.open_rfm();
            }
            if action_fired(SA::NextProblem) {
                self.jump_to_problem(true);
            }
            if action_fired(SA::PrevProblem) {
                self.jump_to_problem(false);
            }
            if action_fired(SA::OpenCleanupPanel)
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.toggle_cleanup_panel();
            }
            if action_fired(SA::ToggleColumnNavigator) {
                self.toggle_column_navigator();
            }
            if action_fired(SA::ToggleRecipePanel) {
                self.toggle_recipe_panel();
            }
            if action_fired(SA::ApplyRecipe) {
                self.pick_and_apply_recipe();
            }
            if action_fired(SA::ChooseRecipeKey) {
                self.open_recipe_key_dialog(false);
            }
            if action_fired(SA::ToggleEditAudit) {
                self.toggle_edit_audit();
            }
            // Union and Join need a second open table; tell the user instead
            // of failing silently when only one tab is open.
            if (action_fired(SA::OpenUnion) || action_fired(SA::OpenJoin)) && self.tabs.len() < 2 {
                self.status_message =
                    Some((octa::i18n::t("union.need_open"), std::time::Instant::now()));
            }
            if action_fired(SA::OpenUnion) && self.tabs.len() >= 2 {
                let active = self.active_tab;
                let mut selected = vec![false; self.tabs.len()];
                if active < selected.len() {
                    selected[active] = true;
                }
                let plan = octa::data::union::plan_union(
                    &self
                        .tabs
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| selected.get(*i).copied().unwrap_or(false))
                        .map(|(_, t)| t.table.columns.as_slice())
                        .collect::<Vec<_>>(),
                    false,
                );
                self.union_dialog = Some(super::state::UnionState {
                    ignore_case: false,
                    selected_tabs: selected,
                    plan,
                    error: None,
                    size: octa::ui::settings::DialogSize::default(),
                    file_sources: Vec::new(),
                    file_names: Vec::new(),
                    file_tables: Vec::new(),
                    file_selected: Vec::new(),
                });
            }
            if action_fired(SA::OpenPartition)
                && !self.tabs.is_empty()
                && self.tabs[self.active_tab].table.col_count() > 0
            {
                self.partition_dialog = Some(super::state::PartitionState {
                    zones: self.settings.write_options.zones.clone(),
                    ..super::state::PartitionState::new()
                });
            }
            if action_fired(SA::OpenJoin) && self.tabs.len() >= 2 {
                self.join_dialog = Some(self.default_join_state());
            }
            if action_fired(SA::OpenOutliers) && self.tabs[self.active_tab].table.col_count() > 0 {
                self.outlier_dialog = Some(super::state::OutlierState::for_table(
                    &self.tabs[self.active_tab].table,
                ));
            }
            if action_fired(SA::OpenPii) && self.tabs[self.active_tab].table.col_count() > 0 {
                self.open_pii_dialog();
            }
            if action_fired(SA::OpenPiiMap) {
                self.open_pii_map();
            }
            if action_fired(SA::FilterToMarked) {
                self.toggle_filter_to_marked();
            }
            if action_fired(SA::OpenQualityReport) {
                self.open_quality_tab(ctx);
            }
            if action_fired(SA::OpenRenameColumns)
                && self.tabs[self.active_tab].table.col_count() > 0
                && !self.is_readonly()
            {
                let columns: Vec<String> = self.tabs[self.active_tab]
                    .table
                    .columns
                    .iter()
                    .map(|c| c.name.clone())
                    .collect();
                self.rename_columns_state =
                    Some(super::state::RenameColumnsState::from_columns(&columns));
            }
            if action_fired(SA::AddBookmark) {
                self.begin_add_bookmark();
            }
            if action_fired(SA::RenameActiveTab) {
                self.begin_rename_tab(self.active_tab);
            }
            if action_fired(SA::NextTabColour) {
                let tab = &mut self.tabs[self.active_tab];
                tab.colour = crate::app::tabs::groups::next_tab_colour(tab.colour);
            }
            if action_fired(SA::NewTabGroup) {
                // The Ctrl-click selection, else the active tab.
                let first = self.tab_multi_selection.iter().min().copied();
                self.open_new_group(self.group_candidates(first.unwrap_or(self.active_tab)));
            }
            if action_fired(SA::Ungroup) {
                match self.tabs[self.active_tab].group {
                    Some(g) => self.ungroup(g),
                    None => {
                        self.status_message = Some((
                            octa::i18n::t("greyed.not_in_group"),
                            std::time::Instant::now(),
                        ))
                    }
                }
            }
            for (sa, layout) in [
                (SA::TileSideBySide, octa::ui::tiles::TileLayout::SideBySide),
                (SA::TileStacked, octa::ui::tiles::TileLayout::Stacked),
                (SA::TileGrid, octa::ui::tiles::TileLayout::Grid),
            ] {
                if action_fired(sa) {
                    self.tile_selected(self.active_tab, layout);
                }
            }
            if action_fired(SA::Untile) {
                self.untile_active();
            }
            if action_fired(SA::OpenTableFolder)
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                // Same handler as File -> Open table folder...
                self.load_file_in_new_tab(path);
            }
            if action_fired(SA::ListCloudInventory) && self.cloud_browser.visible {
                // Inventory the first cloud connection whose root is expanded.
                let target = self.settings.cloud_connections.iter().find_map(|c| {
                    let root = super::cloud_browser::root_prefix(c);
                    self.cloud_browser
                        .expanded
                        .contains(&(c.id.clone(), root.clone()))
                        .then_some((c.id.clone(), root))
                });
                if let Some((conn_id, prefix)) = target {
                    self.cloud_inventory(ctx, conn_id, prefix);
                }
            }
            if action_fired(SA::RunSqlOnServer) {
                let tab = &self.tabs[self.active_tab];
                if tab.sql_panel_open && tab.sql_target.is_some() {
                    let query = view_modes::sql::query_to_run(ctx, &tab.sql);
                    self.run_server_query(ctx, query, false);
                }
            }

            // Menu entries that had no bindable action until now. Each arm
            // does exactly what `toolbar_handler` does for the same entry,
            // guards included, so a key and a click cannot drift apart.
            let has_columns = self.tabs[self.active_tab].table.col_count() > 0;
            if action_fired(SA::OpenCorrelation) && has_columns {
                self.correlation_dialog = Some(super::state::CorrelationState {
                    method: octa::data::correlation::CorrMethod::Pearson,
                    size: octa::ui::settings::DialogSize::default(),
                });
            }
            if action_fired(SA::OpenLookups) && has_columns {
                let mut st = super::state::LookupsState::new(self.active_tab);
                super::dialogs::lookups::start_scan(self, &mut st);
                self.lookups_dialog = Some(st);
            }
            if action_fired(SA::OpenCellHistory)
                && let Some((r, c)) = self.tabs[self.active_tab].table_state.selected_cell
            {
                self.open_cell_history(r, c);
            }
            if action_fired(SA::ShowRowsBehind)
                && let Some((r, c)) = self.tabs[self.active_tab].table_state.selected_cell
            {
                self.show_rows_behind(r, c);
            }
            if action_fired(SA::OpenBinaryViewer)
                && let Some((r, c)) = self.tabs[self.active_tab].table_state.selected_cell
            {
                self.open_binary_viewer(r, c);
            }
            {
                use octa::ui::table_view::CellFileAction as F;
                for (sa, action) in [
                    (SA::OpenCellFile, F::Open),
                    (SA::RevealCellFile, F::Reveal),
                    (SA::OpenCellFileInTab, F::OpenInTab),
                    (SA::CopyCellFilePath, F::CopyPath),
                ] {
                    if action_fired(sa)
                        && let Some((r, c)) = self.tabs[self.active_tab].table_state.selected_cell
                    {
                        self.cell_file_action(ctx, action, r, c);
                    }
                }
            }
            if action_fired(SA::OpenDistCompare) && has_columns {
                self.dist_compare_dialog = Some(super::state::DistCompareState {
                    tab_a: self.active_tab,
                    col_a: None,
                    tab_b: self.active_tab,
                    col_b: None,
                    size: octa::ui::settings::DialogSize::default(),
                });
            }
            if action_fired(SA::OpenReferential) && has_columns {
                self.referential_dialog = Some(super::state::ReferentialState {
                    parent_tab: self.active_tab,
                    parent_col: None,
                    child_tab: self.active_tab,
                    child_col: None,
                    size: octa::ui::settings::DialogSize::default(),
                });
            }
            if action_fired(SA::OpenTranspose) {
                self.open_transpose_tab();
            }
            if action_fired(SA::OpenRowCompare) {
                self.open_row_compare_tab();
            }
            if action_fired(SA::LoadWholeTable) {
                self.open_load_all(ctx);
            }
            if action_fired(SA::OpenRandomSample) && has_columns {
                self.random_sample_dialog = Some(super::state::RandomSampleState::default());
            }
            // Tidy up rewrites cells, so it obeys the read-only chokepoint.
            if action_fired(SA::OpenTidyUp) && has_columns && !self.is_readonly() {
                self.tidy_up_dialog = Some(super::state::TidyUpState::default());
            }
            if action_fired(SA::OpenTimeCalc) {
                self.open_time_calc_dialog();
            }
            if action_fired(SA::ExportPdf) && has_columns {
                self.pdf_export_dialog = Some(super::state::PdfExportState::default());
            }
            if action_fired(SA::OpenDirectory)
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.directory_tree = Some(octa::ui::directory_tree::DirectoryTreeState::new(path));
            }
            if action_fired(SA::OpenGitCompare) {
                self.open_git_compare_dialog();
            }
            if action_fired(SA::ExplainFile) {
                self.explain_active_file(ctx);
            }
            if action_fired(SA::OpenAiReport) {
                self.show_ai_report_dialog = true;
            }
            if action_fired(SA::OpenMyAddress) {
                self.open_my_address(ctx);
            }
            if action_fired(SA::ToggleCloudBrowser) {
                self.toggle_cloud_browser();
            }
            if action_fired(SA::ToggleDbBrowser) {
                self.toggle_db_browser();
            }
            // Same toggle semantics as the View menu: firing it while that
            // split is already showing closes it, and firing the other
            // orientation switches to it rather than closing.
            if action_fired(SA::ToggleSplitView) {
                let state = &mut self.tabs[self.active_tab].table_state;
                state.set_split(!(state.is_split() && !state.split_side_by_side), false);
            }
            if action_fired(SA::ToggleSplitSideBySide) {
                let state = &mut self.tabs[self.active_tab].table_state;
                state.set_split(!(state.is_split() && state.split_side_by_side), true);
            }
            if action_fired(SA::AddSplitPane) {
                self.change_split_panes(true);
            }
            if action_fired(SA::RemoveSplitPane) {
                self.change_split_panes(false);
            }
        }

        // --- Handle close request ---
        if ctx.input(|i| i.viewport().close_requested())
            && self.exit_has_work()
            && !self.confirmed_close
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_exit(ctx);
        }
    }

    /// Single chokepoint for "is the app currently locked". Every editing
    /// path that gates on read-only mode should call this rather than
    /// reading `self.readonly_mode` directly, so the gate stays auditable.
    pub(crate) fn is_readonly(&self) -> bool {
        self.tab_is_readonly(self.active_tab)
    }

    /// [`Self::is_readonly`] for any tab.
    pub(crate) fn tab_is_readonly(&self, idx: usize) -> bool {
        // Live-database tabs are read-only unless their connection allows
        // writes AND the table has a primary key (row identity for the
        // confirmed write-back on Save). Computed live so editing the
        // connection in Settings takes effect immediately.
        // A large-file tab is read-only for a simpler reason: its rows are a
        // page fetched from disk, so an edit would be written onto a window
        // that scrolls away. A tab whose database sort or filter is running
        // is read-only until the new rows land, as they replace the old ones
        // and would drop an edit made meanwhile. Any job that holds the rows
        // likewise (`TabState::holds_rows`): Detect dates and a picker answer
        // put their columns back by row number, a background save is still
        // reading them. What closes by itself once an upload has arrived takes
        // no edits either: nobody would be asked about them. This is the single
        // chokepoint every edit path funnels through, so no other gate is
        // needed. A view out of a database file has no rows of its own to
        // write an edit back to.
        self.readonly_mode
            || self.exit_after_uploads
            || self.stop_ask == Some(crate::app::dialogs::big_copy::StopAsk::Quit)
            || self.tabs.get(idx).is_some_and(|t| {
                t.large.is_some()
                    || t.close_after_upload
                    || t.view_task.is_some()
                    || t.holds_rows()
                    || t.table.is_view()
                    || t.db_origin
                        .as_ref()
                        .is_some_and(|o| !self.db_origin_writable(o))
            })
    }

    /// A db-origin tab is editable iff its connection still exists, allows
    /// writes, and Octa found a way to address one server row (a key, or a
    /// full-row match) for the write-back.
    pub(crate) fn db_origin_writable(&self, o: &super::state::DbOrigin) -> bool {
        o.identity.is_some()
            && self
                .settings
                .db_connections
                .iter()
                .any(|c| c.id == o.conn_id && c.allow_writes)
    }

    /// Flip the read-only mode flag. Queues a notice modal unless the user
    /// previously checked "Don't show this again".
    pub(crate) fn toggle_readonly(&mut self) {
        self.readonly_mode = !self.readonly_mode;
        if self.readonly_mode {
            self.stop_reply_that_may_write();
        }
        if self.settings.show_readonly_notice {
            self.pending_readonly_notice = Some(super::state::ReadOnlyNotice {
                is_active: self.readonly_mode,
                suppress_future: false,
            });
        }
    }
}
