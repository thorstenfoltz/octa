//! Load-time banners above the table (promoted dates and numbers, trimmed
//! whitespace, unparsed dates, the per-tab notice) and the reverts their
//! Dismiss buttons run.

use eframe::egui;

use octa::data::ViewMode;
use octa::i18n::t;
use octa::ui;

use crate::app::state::OctaApp;

impl OctaApp {
    pub(super) fn render_load_banners(&mut self, ui: &mut egui::Ui) {
        self.render_view_banner(ui);
        // A result the database computed says over how many rows, and which
        // parts came from the loaded rows instead. Not dismissable either.
        if let Some(note) = self.tabs[self.active_tab].pushdown_note.clone() {
            let lines = note.lines();
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(&lines.server)
                        .color(colors.text_muted)
                        .size(12.0),
                );
            });
            let source = note.source.find(&self.tabs);
            let mut load_whole = false;
            if let Some(local) = &lines.local {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui::message::partial_note_label(ui, local);
                    let has_more = source.is_some_and(|i| self.tabs[i].source_has_more());
                    let btn =
                        ui.add_enabled(has_more, egui::Button::new(t("loadall.menu")).small());
                    load_whole = btn.clicked();
                    if has_more {
                        btn.on_hover_text(t("pushdown.load_whole_hint"));
                    } else if source.is_some() {
                        btn.on_disabled_hover_text(t("loadall.menu_disabled_hint"));
                    } else {
                        btn.on_disabled_hover_text(t("pushdown.source_closed_hint"));
                    }
                });
            }
            if let Some(unsaved) = &lines.unsaved {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui::message::partial_note_label(ui, unsaved);
                });
            }
            if let Some(more) = &lines.more {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui::message::partial_note_label(ui, more);
                });
            }
            ui.add_space(4.0);
            if load_whole && let Some(idx) = source {
                self.active_tab = idx;
                self.open_load_all(ui.ctx());
                return;
            }
        }
        // A result computed from a table that held only part of its
        // source says so, above the result. Not dismissable: it is not an
        // event that happened once, it is what this tab *is*.
        if let Some((loaded, known_total)) = self.tabs[self.active_tab].partial_source_note {
            octa::ui::message::partial_note(ui, loaded, known_total);
            ui.add_space(4.0);
        }
        // Why this result covers the loaded rows, with Load whole table.
        if let Some((reason, key)) = self.tabs[self.active_tab].loaded_rows_note.clone() {
            let source = key.find(&self.tabs);
            let mut load_whole = false;
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui::message::partial_note_label(ui, &reason);
                let has_more = source.is_some_and(|i| self.tabs[i].source_has_more());
                let btn = ui.add_enabled(has_more, egui::Button::new(t("loadall.menu")).small());
                load_whole = btn.clicked();
                if has_more {
                    btn.on_hover_text(t("pushdown.load_whole_hint"));
                } else if source.is_some() {
                    btn.on_disabled_hover_text(t("loadall.menu_disabled_hint"));
                } else {
                    btn.on_disabled_hover_text(t("pushdown.source_closed_hint"));
                }
            });
            ui.add_space(4.0);
            if load_whole && let Some(idx) = source {
                self.active_tab = idx;
                self.open_load_all(ui.ctx());
                return;
            }
        }

        // Date format-change banner. Stays visible until the user
        // dismisses it; the inference pass only sets it when the source
        // layout differs from the canonical ISO display.
        let mut dismiss_warning = false;
        let mut keep_dates = false;
        if let Some(warning) = self
            .pending_date_warning
            .as_ref()
            .filter(|w| w.tab_idx == self.active_tab && !w.entries.is_empty())
        {
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            let names: Vec<String> = warning
                .entries
                .iter()
                .map(|e| {
                    format!(
                        "{} ({})",
                        e.column_name,
                        octa::data::date_infer::label_in_language(e.source_label)
                    )
                })
                .collect();
            // Bounded, and the row wraps: a wide file can promote two
            // hundred columns, and spelled out in one non-wrapping row
            // that label pushes Okay and Dismiss off the screen edge.
            let summary = ui::message::elide_list(&names, ui::message::BANNER_LIST_MAX);
            let full = names.join(", ");
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        octa::i18n::t("banner.dates_detected").replace("{cols}", &summary),
                    )
                    .color(colors.warning)
                    .size(12.0),
                )
                .on_hover_text(&full);
                // "Okay" accepts the date display and closes the banner;
                // "Dismiss" reverts the promoted columns back to text.
                if ui
                    .small_button(octa::i18n::t("banner.okay"))
                    .on_hover_text(octa::i18n::t("banner.dates_keep_tip"))
                    .clicked()
                {
                    keep_dates = true;
                }
                if ui
                    .small_button(octa::i18n::t("banner.dismiss"))
                    .on_hover_text(octa::i18n::t("banner.dates_revert_tip"))
                    .clicked()
                {
                    dismiss_warning = true;
                }
                ui.label(
                    egui::RichText::new(octa::i18n::t("banner.disable_hint"))
                        .color(colors.text_muted)
                        .size(11.0),
                );
            });
            ui.add_space(4.0);
        }
        if dismiss_warning {
            self.revert_promoted_date_columns();
        } else if keep_dates {
            self.pending_date_warning = None;
        }

        // Near-miss date banner. Lists columns that looked date-shaped but
        // had values that could not be parsed, so they stayed text. This
        // explains *why* a column the user expected to be a date is still
        // text. Dismiss-only - nothing was changed.
        let mut dismiss_date_parse = false;
        let mut dismiss_zones = false;
        let mut retype_zones: Option<Vec<(usize, String)>> = None;
        if let Some(warning) = self
            .pending_date_parse_warning
            .as_ref()
            .filter(|w| w.tab_idx == self.active_tab)
        {
            if !warning.entries.is_empty() {
                let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
                let names: Vec<String> = warning
                    .entries
                    .iter()
                    .map(|e| {
                        let samples = e.samples.join(", ");
                        octa::i18n::t("gui.dates_near_miss")
                            .replace("{column}", &e.column_name)
                            .replace(
                                "{layout}",
                                &octa::data::date_infer::label_in_language(e.source_label),
                            )
                            .replace("{parsed}", &e.parsed.to_string())
                            .replace("{total}", &e.total.to_string())
                            .replace("{samples}", &samples)
                    })
                    .collect();
                // These entries are long sentences, so the cap is lower.
                let summary = ui::message::elide_list(&names, 2);
                let full = names.join("; ");
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            octa::i18n::t("banner.dates_unparsed").replace("{cols}", &summary),
                        )
                        .color(colors.warning)
                        .size(12.0),
                    )
                    .on_hover_text(&full);
                    if ui
                        .small_button(octa::i18n::t("banner.dismiss"))
                        .on_hover_text(octa::i18n::t("banner.close_tip"))
                        .clicked()
                    {
                        dismiss_date_parse = true;
                    }
                    ui.label(
                        egui::RichText::new(octa::i18n::t("banner.disable_hint"))
                            .color(colors.text_muted)
                            .size(11.0),
                    );
                });
                ui.add_space(4.0);
            }
            if !warning.zones.is_empty() {
                let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
                let no_zone = octa::i18n::t("retype.no_zone");
                let names: Vec<String> = warning
                    .zones
                    .iter()
                    .map(|z| format!("{} ({})", z.column_name, z.mix.summary(&no_zone)))
                    .collect();
                let summary = ui::message::elide_list(&names, ui::message::BANNER_LIST_MAX);
                let full = names.join(", ");
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            octa::i18n::t("banner.zones_mixed").replace("{cols}", &summary),
                        )
                        .color(colors.warning)
                        .size(12.0),
                    )
                    .on_hover_text(&full);
                    if ui
                        .small_button(octa::i18n::t("retype.menu_entry"))
                        .on_hover_text(octa::i18n::t("banner.zones_change_type_hint"))
                        .clicked()
                    {
                        retype_zones = Some(
                            warning
                                .zones
                                .iter()
                                .map(|z| (z.col, z.column_name.clone()))
                                .collect(),
                        );
                    }
                    if ui
                        .small_button(octa::i18n::t("banner.dismiss"))
                        .on_hover_text(octa::i18n::t("banner.close_tip"))
                        .clicked()
                    {
                        dismiss_zones = true;
                    }
                });
                ui.add_space(4.0);
            }
        }
        if let Some(w) = self.pending_date_parse_warning.as_mut() {
            if dismiss_date_parse {
                w.entries.clear();
            }
            if dismiss_zones || retype_zones.is_some() {
                w.zones.clear();
            }
            if w.entries.is_empty() && w.zones.is_empty() {
                self.pending_date_parse_warning = None;
            }
        }
        if let Some(zones) = retype_zones {
            self.open_retype_on_zone_columns(&zones);
        }

        // Whitespace-trim banner. Lists the columns whose string cells had
        // leading/trailing whitespace stripped on load. Dismiss-only - the
        // trimming itself already happened.
        let mut dismiss_trim = false;
        let mut undo_trim = false;
        if let Some(warning) = self
            .pending_trim_warning
            .as_ref()
            .filter(|w| w.tab_idx == self.active_tab && !w.columns.is_empty())
        {
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            let summary = ui::message::elide_list(&warning.columns, ui::message::BANNER_LIST_MAX);
            let full = warning.columns.join(", ");
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        octa::i18n::t("banner.trimmed")
                            .replace("{n}", &warning.columns.len().to_string())
                            .replace("{cols}", &summary),
                    )
                    .color(colors.warning)
                    .size(12.0),
                )
                .on_hover_text(&full);
                // "Okay" accepts the trim and closes the banner; "Dismiss"
                // undoes it, restoring the original leading/trailing
                // whitespace.
                if ui
                    .small_button(octa::i18n::t("banner.okay"))
                    .on_hover_text(octa::i18n::t("banner.trim_keep_tip"))
                    .clicked()
                {
                    dismiss_trim = true;
                }
                if ui
                    .small_button(octa::i18n::t("banner.dismiss"))
                    .on_hover_text(octa::i18n::t("banner.trim_undo_tip"))
                    .clicked()
                {
                    undo_trim = true;
                }
                ui.label(
                    egui::RichText::new(octa::i18n::t("banner.disable_hint"))
                        .color(colors.text_muted)
                        .size(11.0),
                );
            });
            ui.add_space(4.0);
        }
        if undo_trim {
            self.revert_trimmed_columns();
        } else if dismiss_trim {
            self.pending_trim_warning = None;
        }

        // Number-promotion banner. Lists the text columns that were read as
        // European- or English-formatted numbers. Okay accepts, Dismiss
        // puts the original strings back.
        let mut dismiss_numbers = false;
        let mut undo_numbers = false;
        if let Some(warning) = self
            .pending_number_warning
            .as_ref()
            .filter(|w| w.tab_idx == self.active_tab && !w.entries.is_empty())
        {
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            let names: Vec<String> = warning
                .entries
                .iter()
                .map(|e| e.column_name.clone())
                .collect();
            let summary = ui::message::elide_list(&names, ui::message::BANNER_LIST_MAX);
            let full = names.join(", ");
            let style_label =
                octa::data::date_infer::label_in_language(warning.entries[0].style_label);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        octa::i18n::t("banner.numbers_promoted")
                            .replace("{n}", &warning.entries.len().to_string())
                            .replace("{cols}", &summary)
                            .replace("{style}", &style_label),
                    )
                    .color(colors.warning)
                    .size(12.0),
                )
                .on_hover_text(&full);
                if ui
                    .small_button(octa::i18n::t("banner.okay"))
                    .on_hover_text(octa::i18n::t("banner.numbers_keep_tip"))
                    .clicked()
                {
                    dismiss_numbers = true;
                }
                if ui
                    .small_button(octa::i18n::t("banner.dismiss"))
                    .on_hover_text(octa::i18n::t("banner.numbers_undo_tip"))
                    .clicked()
                {
                    undo_numbers = true;
                }
            });
            ui.add_space(4.0);
        }
        if undo_numbers {
            self.revert_promoted_number_columns();
        } else if dismiss_numbers {
            self.pending_number_warning = None;
        }

        // The real header looks like it sits further down. Nothing changed
        // on load, so Dismiss only closes the banner.
        let mut use_suggestion = None;
        let mut dismiss_suggestion = false;
        if let Some(s) = self.tabs[self.active_tab].header_suggestion {
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            let (text, button) = if s.first == s.last {
                let row = (s.last + 1).to_string();
                (
                    t("banner.header_suggest").replace("{row}", &row),
                    t("banner.header_use_row").replace("{row}", &row),
                )
            } else {
                let (first, last) = ((s.first + 1).to_string(), (s.last + 1).to_string());
                (
                    t("banner.header_suggest_rows")
                        .replace("{first}", &first)
                        .replace("{last}", &last),
                    t("banner.header_use_rows")
                        .replace("{first}", &first)
                        .replace("{last}", &last),
                )
            };
            let blocked = self.header_row_block_reason(true);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(text).color(colors.warning).size(12.0));
                let use_btn = ui.add_enabled(blocked.is_none(), egui::Button::new(button).small());
                if use_btn
                    .on_hover_text(t("banner.header_use_tip"))
                    .on_disabled_hover_text(blocked.clone().unwrap_or_default())
                    .clicked()
                {
                    use_suggestion = Some(s);
                }
                if ui
                    .small_button(t("banner.dismiss"))
                    .on_hover_text(t("banner.close_tip"))
                    .clicked()
                {
                    dismiss_suggestion = true;
                }
            });
            ui.add_space(4.0);
        }
        if let Some(s) = use_suggestion {
            self.apply_header_rows(s.first, s.last);
        } else if dismiss_suggestion {
            self.tabs[self.active_tab].header_suggestion = None;
        }

        // The sheet holds several tables; one click opens each in its own tab.
        let found = self.tabs[self.active_tab].sheet_tables.len();
        if found > 0 {
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            let n = found.to_string();
            let (mut open, mut dismiss) = (false, false);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(t("banner.sheet_tables").replace("{n}", &n))
                        .color(colors.warning)
                        .size(12.0),
                );
                open = ui
                    .small_button(t("banner.sheet_tables_open").replace("{n}", &n))
                    .on_hover_text(t("banner.sheet_tables_open_hint"))
                    .clicked();
                dismiss = ui
                    .small_button(t("banner.dismiss"))
                    .on_hover_text(t("banner.close_tip"))
                    .clicked();
            });
            ui.add_space(4.0);
            if open {
                self.open_sheet_tables();
            } else if dismiss {
                self.tabs[self.active_tab].sheet_tables.clear();
            }
        }

        // What Excel hides, while the tab still hides some of it or the
        // workbook hides sheets.
        let tab = &self.tabs[self.active_tab];
        let excel_note = tab.excel_note.as_ref().and_then(|note| {
            note.text_in_effect(
                &tab.hidden_columns,
                !tab.table.hidden_rows.is_empty(),
                tab.table.col_count(),
            )
        });
        if let Some(text) = excel_note {
            let colors = ui::theme::ThemeColors::for_mode(self.theme_mode);
            let mut dismiss = false;
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(text).color(colors.warning).size(12.0));
                dismiss = ui
                    .small_button(t("banner.dismiss"))
                    .on_hover_text(t("banner.close_tip"))
                    .clicked();
            });
            ui.add_space(4.0);
            if dismiss && let Some(note) = &mut self.tabs[self.active_tab].excel_note {
                note.dismiss();
            }
        }

        // Per-tab notice banner (parse fallback, inventory truncation, the
        // file-internals facts). The Raw view renders this itself inside
        // its scroll area, so only the other views need it here - without
        // this, a banner set on a table-shaped tab was simply invisible.
        if self.tabs[self.active_tab].view_mode != ViewMode::Raw
            && let Some(text) = self.tabs[self.active_tab].parse_error_banner.clone()
            && crate::view_modes::raw_text::render_parse_error_banner(ui, &text, self.theme_mode)
        {
            self.tabs[self.active_tab].parse_error_banner = None;
        }
    }

    /// Revert every column that the date inference pass promoted under a
    /// non-canonical layout, restoring the source strings the user saw on
    /// disk and switching the column type back to `Utf8`. Called from the
    /// "Dismiss" button on the date-format-change banner.
    fn revert_promoted_date_columns(&mut self) {
        use octa::data::CellValue;
        let Some(warning) = self.pending_date_warning.take() else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(warning.tab_idx) else {
            return;
        };
        for entry in &warning.entries {
            if entry.col_idx >= tab.table.col_count() {
                continue;
            }
            for (row, original) in entry.original_values.iter().enumerate() {
                if row >= tab.table.row_count() {
                    break;
                }
                let new_cell = match original {
                    Some(s) => CellValue::String(s.clone()),
                    None => CellValue::Null,
                };
                tab.table.rows[row][entry.col_idx] = new_cell;
            }
            if let Some(col) = tab.table.columns.get_mut(entry.col_idx) {
                col.data_type = "Utf8".to_string();
            }
        }
        tab.table.snapshot_sheet_origin();
        tab.filter_dirty = true;
        tab.table_state.invalidate_row_heights();
    }

    /// Undo the load-time number promotion, putting the original strings back
    /// and returning the columns to text. Called from the "Dismiss" button on
    /// the number banner; the sibling of `revert_promoted_date_columns`.
    fn revert_promoted_number_columns(&mut self) {
        use octa::data::CellValue;
        let Some(warning) = self.pending_number_warning.take() else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(warning.tab_idx) else {
            return;
        };
        for entry in &warning.entries {
            if entry.col_idx >= tab.table.col_count() {
                continue;
            }
            for (row, original) in entry.original_values.iter().enumerate() {
                if row >= tab.table.row_count() {
                    break;
                }
                tab.table.rows[row][entry.col_idx] = match original {
                    Some(s) => CellValue::String(s.clone()),
                    None => CellValue::Null,
                };
            }
            if let Some(col) = tab.table.columns.get_mut(entry.col_idx) {
                col.data_type = "Utf8".to_string();
            }
        }
        tab.table.snapshot_sheet_origin();
        tab.filter_dirty = true;
        tab.table_state.invalidate_row_heights();
    }

    /// Undo the load-time whitespace trim, restoring the original column titles
    /// and cell whitespace recorded in the trim banner's undo log. Called from
    /// the "Dismiss" button on the whitespace-trim banner.
    fn revert_trimmed_columns(&mut self) {
        use octa::data::CellValue;
        let Some(warning) = self.pending_trim_warning.take() else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(warning.tab_idx) else {
            return;
        };
        for (col_idx, title) in &warning.undo.titles {
            if let Some(col) = tab.table.columns.get_mut(*col_idx) {
                col.name = title.clone();
            }
        }
        for (col_idx, cells) in &warning.undo.cells {
            for (row_idx, value) in cells {
                if *row_idx < tab.table.row_count() && *col_idx < tab.table.col_count() {
                    tab.table.rows[*row_idx][*col_idx] = CellValue::String(value.clone());
                }
            }
        }
        // Restoring whitespace is an in-place change; re-sync the DB diff-save
        // baseline so it isn't later seen as an edit / schema change.
        crate::app::file_io::resync_db_meta_baseline(tab);
        tab.table.snapshot_sheet_origin();
        // Nothing the SQL panel's stamp looks at changed, only the cells.
        tab.sql_data_stamp = None;
        // Rows streamed in from now on keep their whitespace too.
        tab.chunk_trim = false;
        tab.filter_dirty = true;
        tab.table_state.invalidate_row_heights();
    }
}
