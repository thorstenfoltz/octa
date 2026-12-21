//! Re-type columns after load (**Columns -> Change type...**).
//!
//! The dialog is the slow door onto [`octa::data::retype`]: pick columns and
//! a target, read how many values convert and which ones will not, then
//! apply. The fast door is the column header's **Change type** submenu, which
//! acts on the right-clicked column, or on the whole column selection when
//! that column is part of it. It applies straight away when everything
//! converts and raises this dialog when something does not, so the two can
//! never disagree about the rules: both end in [`OctaApp::run_retype`].
//!
//! Applying is one entry on the undo stack however many columns change, and
//! the values that kept their text land in `TabState::retype_kept_as_text`,
//! so F10 walks them like any other flagged cell. A column an Apply leaves
//! alone (nothing in it converts, or the strict option refused it) stays in
//! the dialog, named with its reason beside the button.
//!
//! A date-and-time column that mixes time zones is named with its zones, and
//! two choices settle it: how values without a zone are read, and whether
//! each value's zone goes into a new column.

use eframe::egui;
use egui::RichText;

use octa::data::retype::{
    RetypePreview, TargetType, ZoneOptions, ZonelessAs, preview_retype, preview_with_zones,
};
use octa::i18n::t;
use octa::ui::settings::{DialogSize, dialog_header, remember_dialog_rect, size_dialog_window};

use crate::app::dialogs::widgets::{multi_col_picker, tz_filter_row, zone_combo, zones_matching};
use crate::app::state::{OctaApp, RetypeState};

/// How many failing values the dialog lists per column. The engine samples
/// up to `retype::FAILURE_SAMPLE`; this is the shorter list a person
/// actually reads, and the count beside it is always the true total.
const LISTED_FAILURES: usize = 10;

/// Apply is live only when the conversion would do something and the session
/// is writable. The disabled state carries a hover saying which of the two
/// reasons applies.
pub(crate) fn apply_enabled(convertible: usize, readonly: bool) -> bool {
    convertible > 0 && !readonly
}

/// Why a conversion leaves a column exactly as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LeftAlone {
    /// As a number this value, in this row, would lose its leading zero.
    LeadingZero(usize, String),
    /// Not one value in the column converts to the target.
    NothingConverts,
    /// The strict option is on and this many values would not convert.
    Refused(usize),
}

/// Whether converting under `preview` leaves the column alone, and why.
/// A column of blanks only is not left alone: it has nothing to refuse.
pub(crate) fn left_alone(preview: &RetypePreview, strict: bool) -> Option<LeftAlone> {
    if let Some((row, value)) = &preview.leading_zero {
        Some(LeftAlone::LeadingZero(*row, value.clone()))
    } else if preview.failed == 0 {
        None
    } else if preview.convertible == 0 {
        Some(LeftAlone::NothingConverts)
    } else if strict {
        Some(LeftAlone::Refused(preview.failed))
    } else {
        None
    }
}

/// One line per column left alone, naming it and the reason, plus the way
/// out of the strict option when that is what stopped one.
pub(crate) fn left_alone_message(names: &[String], left: &[(usize, LeftAlone)]) -> String {
    let name = |c: usize| names.get(c).cloned().unwrap_or_default();
    let mut lines: Vec<String> = left
        .iter()
        .map(|(c, why)| match why {
            LeftAlone::LeadingZero(row, value) => t("retype.leading_zero_column")
                .replace("{column}", &name(*c))
                .replace("{row}", &(row + 1).to_string())
                .replace("{value}", value),
            LeftAlone::NothingConverts => t("retype.nothing_column").replace("{column}", &name(*c)),
            LeftAlone::Refused(n) => t("retype.refused_column")
                .replace("{column}", &name(*c))
                .replace("{count}", &n.to_string()),
        })
        .collect();
    if left
        .iter()
        .any(|(_, why)| matches!(why, LeftAlone::Refused(_)))
    {
        lines.push(t("retype.strict_untick"));
    }
    lines.join("\n")
}

impl OctaApp {
    /// The date banner's **Change type...**: the dialog on the columns it
    /// names, with Date and time chosen. Each is taken where it was found
    /// while that column still has its name, else by name (it moved since
    /// the banner went up), never one column twice: two columns may share
    /// a name.
    pub(crate) fn open_retype_on_zone_columns(&mut self, zones: &[(usize, String)]) {
        let table = &self.tabs[self.active_tab].table;
        let mut cols: Vec<usize> = Vec::new();
        for (at, name) in zones {
            let named = |c: usize| table.columns.get(c).is_some_and(|i| &i.name == name);
            let found = Some(*at)
                .filter(|&c| named(c))
                .or_else(|| (0..table.col_count()).find(|&c| named(c) && !cols.contains(&c)));
            if let Some(c) = found.filter(|c| !cols.contains(c)) {
                cols.push(c);
            }
        }
        cols.sort_unstable();
        if !cols.is_empty() {
            self.retype_dialog = Some(RetypeState::new(cols, TargetType::DateTime));
        }
    }

    /// **Columns -> Change type...** and its shortcut: open the dialog on the
    /// selected columns, else on the column of the selected cell.
    pub(crate) fn open_retype_dialog(&mut self) {
        let state = &self.tabs[self.active_tab].table_state;
        let mut cols: Vec<usize> = state.selected_cols.iter().copied().collect();
        cols.sort_unstable();
        if cols.is_empty() {
            cols.push(state.selected_cell.map_or(0, |(_, c)| c));
        }
        self.retype_dialog = Some(RetypeState::new(cols, TargetType::Text));
    }

    /// The fast path from the header submenu: convert straight away when
    /// every value in every column converts, and raise the dialog when one
    /// does not, rather than silently half-converting columns the user
    /// clicked through in one gesture.
    pub(crate) fn retype_or_prompt(&mut self, mut cols: Vec<usize>, target: TargetType) {
        if self.is_readonly() {
            self.status_message = Some((t("retype.readonly"), std::time::Instant::now()));
            return;
        }
        let table = &self.tabs[self.active_tab].table;
        cols.retain(|&c| c < table.columns.len());
        if cols.is_empty() {
            return;
        }
        // On the spot only when everything converts and no column mixes
        // zones: a mixed column needs the dialog's two choices.
        let clean = cols.iter().all(|&c| {
            let p = preview_retype(table, c, target);
            p.failed == 0 && !p.zones.is_mixed()
        });
        if clean {
            self.run_retype(&cols, target);
        } else {
            self.retype_dialog = Some(RetypeState::new(cols, target));
        }
    }

    /// Convert the columns and report it. The single place either door ends
    /// in, so the instant path and the dialog cannot drift apart.
    pub(crate) fn run_retype(
        &mut self,
        cols: &[usize],
        target: TargetType,
    ) -> Vec<(usize, LeftAlone)> {
        self.run_retype_with(cols, target, false, ZoneOptions::default())
    }

    /// [`Self::run_retype`] with the strictness chosen explicitly. Returns
    /// the columns it left alone, each with its reason; every other column
    /// was converted, all of them as ONE undo step.
    pub(crate) fn run_retype_with(
        &mut self,
        cols: &[usize],
        target: TargetType,
        strict: bool,
        zones: ZoneOptions,
    ) -> Vec<(usize, LeftAlone)> {
        if self.is_readonly() {
            self.status_message = Some((t("retype.readonly"), std::time::Instant::now()));
            return Vec::new();
        }
        let strictness = if strict {
            octa::data::retype::Strictness::Strict
        } else {
            octa::data::retype::Strictness::Mixed
        };
        let tab = &mut self.tabs[self.active_tab];
        let start = tab.table.undo_stack.len();
        let mut left = Vec::new();
        let mut done: Vec<(String, bool)> = Vec::new();
        let mut converted = 0;
        let mut kept = Vec::new();
        // A zone column goes in right after its column, so every column
        // after it moves one to the right.
        let mut shift = 0;
        let mut added: Vec<String> = Vec::new();
        // Ascending, so a zone column inserted for one pick lands after every
        // column still to come; the dialog hands the picks over in tick order.
        let mut picks = cols.to_vec();
        picks.sort_unstable();
        picks.dedup();
        for picked in picks {
            let col = picked + shift;
            if col >= tab.table.columns.len() {
                continue;
            }
            let preview = preview_with_zones(&tab.table, col, target, zones);
            if let Some(why) = left_alone(&preview, strict) {
                left.push((col, why));
                continue;
            }
            let outcome = octa::data::retype::apply_with_zones(
                &mut tab.table,
                col,
                target,
                strictness,
                zones,
            );
            if let Some(n) = outcome.refused {
                left.push((col, LeftAlone::Refused(n)));
                continue;
            }
            converted += outcome.converted;
            kept.extend(outcome.kept_as_text);
            done.push((
                tab.table.columns[col].name.clone(),
                preview.zones.is_mixed(),
            ));
            if let Some(name) = outcome.zone_column {
                added.push(name);
                shift += 1;
            }
        }
        if done.is_empty() {
            // Nothing changed, so nothing downstream is dirty.
            return left;
        }
        tab.table.coalesce_undo_since(start);
        // Replaced, not extended: these coordinates describe this conversion
        // only, so a later undo cannot leave phantom problem cells behind.
        tab.retype_kept_as_text = kept.iter().copied().collect();
        tab.filter_dirty = true;
        tab.table_state.widths_initialized = false;

        // Recorded after the fold, so every step remembers the one undo
        // entry they share and a redo brings all of them back.
        for (column, mixed) in done {
            let step = octa::data::recipe::ChangeType::new(column, target, strict);
            // The zone options matter only to a column that mixes zones.
            let step = if target == TargetType::DateTime && mixed {
                step.with_zones(zones)
            } else {
                step
            };
            self.record_step(octa::data::recipe::RecipeStep::ChangeType(step));
        }
        let message = if kept.is_empty() {
            t("retype.done").replace("{count}", &converted.to_string())
        } else {
            t("retype.done_partial")
                .replace("{count}", &converted.to_string())
                .replace("{kept}", &kept.len().to_string())
        };
        let message = if added.is_empty() {
            message
        } else {
            let said = if added.len() == 1 {
                t("retype.zone_column_added").replace("{column}", &added[0])
            } else {
                t("retype.zone_columns_added").replace("{columns}", &added.join(", "))
            };
            format!("{message} {said}")
        };
        self.status_message = Some((message, std::time::Instant::now()));
        left
    }
}

pub(crate) fn render_retype_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    if app.retype_dialog.is_none() {
        return;
    }

    let col_names: Vec<String> = app.tabs[app.active_tab]
        .table
        .columns
        .iter()
        .map(|c| c.name.clone())
        .collect();

    // Close silently if the table has no columns to re-type.
    if col_names.is_empty() {
        app.retype_dialog = None;
        return;
    }

    let mut close = false;
    let mut apply = false;
    let mut st = app.retype_dialog.take().unwrap();

    // A column may have gone while the dialog was open.
    st.cols.retain(|&c| c < col_names.len());

    let readonly = app.is_readonly();
    let table = &app.tabs[app.active_tab].table;
    let partial = table.partial_note();
    let types: Vec<String> = table
        .columns
        .iter()
        .map(|c| octa::data::type_label(&c.data_type).into_owned())
        .collect();

    // Recompute the previews only when what they describe has changed: a
    // date preview parses every value under seven layouts.
    let key = (
        st.cols.clone(),
        st.target_idx,
        table.row_count(),
        // Not `edits.len()` alone: replacing one edit with another leaves the
        // map the same size, and every edit pushes an undo entry.
        table.undo_stack.len(),
        st.zones,
    );
    if st.preview_key.as_ref() != Some(&key) {
        // The message is about the choice just made, not the one before it.
        // After an Apply there is no key, and its message stays.
        if st.preview_key.is_some() {
            st.error = None;
        }
        let target = st.target();
        st.preview = Some(
            st.cols
                .iter()
                .map(|&c| preview_with_zones(table, c, target, st.zones))
                .collect(),
        );
        st.preview_key = Some(key);
    }
    let previews = st.preview.clone().unwrap_or_default();
    let convertible: usize = previews
        .iter()
        .filter(|p| p.leading_zero.is_none())
        .map(|p| p.convertible)
        .sum();
    // A leading zero is an error the moment it is seen, not after Convert.
    let zeros: Vec<(usize, LeftAlone)> = st
        .cols
        .iter()
        .zip(&previews)
        .filter(|(_, p)| p.leading_zero.is_some())
        .filter_map(|(&c, p)| Some((c, left_alone(p, st.strict)?)))
        .collect();
    let error = st
        .error
        .clone()
        .or_else(|| (!zeros.is_empty()).then(|| left_alone_message(&col_names, &zeros)));

    let mut size = st.size;
    let minimized = size == DialogSize::Minimized;

    let dialog_id = egui::Id::new("octa_retype_dialog");
    let window = egui::Window::new("octa_retype")
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(520.0)
            .default_height(460.0)
            .min_width(340.0)
            .min_height(260.0)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "retype_header",
            RichText::new(t("retype.title")),
            &mut size,
        ) {
            close = true;
        }

        if minimized {
            return;
        }

        egui::Panel::bottom("retype_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                if let Some(err) = &error {
                    let colour = ui.visuals().error_fg_color;
                    octa::ui::message::selectable_message(ui, colour, err);
                    ui.add_space(4.0);
                }
                octa::ui::control_row::control_line(ui, |ui| {
                    let enabled = apply_enabled(convertible, readonly);
                    let btn = ui.add_enabled(enabled, egui::Button::new(t("retype.apply")));
                    let btn = if enabled {
                        btn.on_hover_text(t("retype.apply_hint"))
                    } else if readonly {
                        btn.on_disabled_hover_text(t("retype.readonly"))
                    } else {
                        btn.on_disabled_hover_text(t("retype.apply_nothing_hint"))
                    };
                    if btn.clicked() {
                        apply = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(t("retype.cancel"))
                            .on_hover_text(t("retype.cancel_hint"))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(RichText::new(t("retype.column_label")).strong())
                .on_hover_text(t("retype.column_hint"));
            ui.scope(|ui| multi_col_picker(ui, "retype_cols", &mut st.cols, &col_names))
                .response
                .on_hover_text(t("retype.column_hint"));

            ui.add_space(6.0);

            octa::ui::control_row::control_line(ui, |ui| {
                ui.label(RichText::new(t("retype.target_label")).strong());
                egui::ComboBox::from_id_salt("retype_target")
                    .selected_text(t(st.target().i18n_key()))
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for (idx, &target) in TargetType::ALL.iter().enumerate() {
                            if ui
                                .selectable_label(st.target_idx == idx, t(target.i18n_key()))
                                .clicked()
                            {
                                st.target_idx = idx;
                            }
                        }
                    })
                    .response
                    .on_hover_text(t("retype.target_hint"));
            });

            ui.add_space(6.0);
            ui.checkbox(&mut st.strict, t("retype.strict"))
                .on_hover_text(t("retype.strict_hint"));
            if st.target() == TargetType::DateTime {
                let any_mixed = previews.iter().any(|p| p.zones.is_mixed());
                zone_choices(ui, &mut st, any_mixed);
            }

            ui.add_space(8.0);
            ui.separator();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // One line per column: its name, its type now (and for
                    // a date and time the type it will get), and what the
                    // conversion would do to it. A column the conversion
                    // would leave alone is in the error colour, with why on
                    // hover.
                    egui::Grid::new("retype_summary")
                        .num_columns(3)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            for (&c, p) in st.cols.iter().zip(&previews) {
                                ui.label(RichText::new(&col_names[c]).strong());
                                // A date and time names the zone it will
                                // get, which the zone choices can change.
                                if st.target() == TargetType::DateTime {
                                    ui.weak(format!(
                                        "{} -> {}",
                                        types[c],
                                        octa::data::type_label(
                                            &octa::data::date_infer::datetime_type(
                                                p.zone.as_deref()
                                            )
                                        )
                                    ));
                                } else {
                                    ui.weak(&types[c]);
                                }
                                let text = t("retype.summary")
                                    .replace("{ok}", &p.convertible.to_string())
                                    .replace("{total}", &p.total.to_string())
                                    .replace("{bad}", &p.failed.to_string());
                                match left_alone(p, st.strict) {
                                    Some(why) => {
                                        let colour = ui.visuals().error_fg_color;
                                        ui.label(RichText::new(text).color(colour)).on_hover_text(
                                            left_alone_message(&col_names, &[(c, why)]),
                                        );
                                    }
                                    None => {
                                        ui.label(text);
                                    }
                                }
                                ui.end_row();
                                if p.zones.is_mixed() {
                                    ui.label("");
                                    ui.label("");
                                    let colour = ui.visuals().warn_fg_color;
                                    ui.label(
                                        RichText::new(t("retype.zones_mixed").replace(
                                            "{zones}",
                                            &p.zones.summary(&t("retype.no_zone")),
                                        ))
                                        .color(colour),
                                    );
                                    ui.end_row();
                                }
                            }
                        });
                    if let Some((loaded, known_total)) = partial {
                        octa::ui::message::partial_note(ui, loaded, known_total);
                    }

                    if previews.iter().any(|p| p.failed > 0) {
                        ui.add_space(6.0);
                        // Only where the column is converted around them.
                        if previews
                            .iter()
                            .any(|p| p.failed > 0 && left_alone(p, st.strict).is_none())
                        {
                            ui.weak(t("retype.keeps_text_note"));
                        }
                        for (&c, p) in st.cols.iter().zip(&previews) {
                            if p.failed == 0 {
                                continue;
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new(&col_names[c]).strong());
                            for (row, value) in p.failures.iter().take(LISTED_FAILURES) {
                                ui.label(
                                    t("retype.failure_row")
                                        .replace("{row}", &(row + 1).to_string())
                                        .replace("{value}", value),
                                );
                            }
                            if p.failed > LISTED_FAILURES {
                                ui.weak(
                                    t("retype.more_failures").replace(
                                        "{count}",
                                        &(p.failed - LISTED_FAILURES).to_string(),
                                    ),
                                );
                            }
                        }
                    }
                });
        });
    });

    if let Some(inner) = inner.as_ref() {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;

    if apply {
        let cols = st.cols.clone();
        let left = app.run_retype_with(&cols, st.target(), st.strict, st.zones);
        if left.is_empty() {
            return;
        }
        // The dialog stays open on the columns left alone, saying why, so
        // nothing is skipped without a word.
        st.cols = left.iter().map(|&(c, _)| c).collect();
        let names: Vec<String> = app.tabs[app.active_tab]
            .table
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect();
        st.error = Some(left_alone_message(&names, &left));
        st.preview_key = None;
        app.retype_dialog = Some(st);
        return;
    }
    if !close {
        app.retype_dialog = Some(st);
    }
}

/// The choices for columns that mix time zones, under the target when it
/// is Date and time. Greyed with the reason while no ticked column mixes.
fn zone_choices(ui: &mut egui::Ui, st: &mut RetypeState, any_mixed: bool) {
    use octa::ui::menu_entry::disabled_tip;
    let why = t("greyed.no_mixed_zones");
    ui.add_space(6.0);
    ui.label(RichText::new(t("retype.zones_heading")).strong());
    ui.add_enabled_ui(any_mixed, |ui| {
        octa::ui::control_row::control_line(ui, |ui| {
            let hint = t("retype.zoneless_hint");
            ui.label(t("retype.zoneless_label")).on_hover_text(&hint);
            let name = |z: ZonelessAs| {
                t(match z {
                    ZonelessAs::Text => "retype.zoneless_text",
                    ZonelessAs::Utc => "retype.zoneless_utc",
                    ZonelessAs::Zone(_) => "retype.zoneless_zone",
                })
            };
            egui::ComboBox::from_id_salt("retype_zoneless")
                .selected_text(name(st.zones.zoneless))
                .show_ui(ui, |ui| {
                    for choice in [ZonelessAs::Text, ZonelessAs::Utc, ZonelessAs::Zone(st.zone)] {
                        let on = std::mem::discriminant(&st.zones.zoneless)
                            == std::mem::discriminant(&choice);
                        if ui.selectable_label(on, name(choice)).clicked() {
                            st.zones.zoneless = choice;
                        }
                    }
                })
                .response
                .on_hover_text(&hint)
                .on_disabled_hover_text(disabled_tip(&hint, &why));
        });
        if matches!(st.zones.zoneless, ZonelessAs::Zone(_)) {
            tz_filter_row(ui, &mut st.zone_filter)
                .on_disabled_hover_text(disabled_tip(&t("dialog.tc_tz_filter_hint"), &why));
            let zones = zones_matching(&st.zone_filter);
            let pick_hint = t("retype.zone_pick_hint");
            zone_combo(
                ui,
                "retype_zone",
                &t("retype.zone_pick"),
                &pick_hint,
                &zones,
                &mut st.zone,
            )
            .on_disabled_hover_text(disabled_tip(&pick_hint, &why));
            st.zones.zoneless = ZonelessAs::Zone(st.zone);
        }
        let hint = t("retype.keep_zone_hint");
        ui.checkbox(&mut st.zones.keep_zone, t("retype.keep_zone"))
            .on_hover_text(&hint)
            .on_disabled_hover_text(disabled_tip(&hint, &why));
    });
}

#[cfg(test)]
#[path = "retype_column_tests.rs"]
mod tests;
