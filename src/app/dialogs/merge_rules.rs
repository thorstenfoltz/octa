//! The rules list shared by Find duplicates and Find near-duplicates: one
//! rule per column and the Newest by column.

use eframe::egui;
use octa::data::DataTable;
use octa::data::merge_duplicates::{MergeRule, why_not};
use octa::i18n::t;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MergeRulesDraft {
    pub(crate) rules: Vec<MergeRule>,
    pub(crate) newest_by: Option<usize>,
}

impl MergeRulesDraft {
    /// One rule per column: new columns start on First, a Newest by column
    /// that is gone is cleared.
    pub(crate) fn fit(&mut self, col_count: usize) {
        self.rules.resize(col_count, MergeRule::First);
        if self.newest_by.is_some_and(|c| c >= col_count) {
            self.newest_by = None;
        }
    }

    /// Rules a column change made unfit go back to First.
    pub(crate) fn drop_unfit(&mut self, table: &DataTable) {
        let has_newest = self.newest_by.is_some();
        for (rule, col) in self.rules.iter_mut().zip(&table.columns) {
            if why_not(*rule, &col.data_type, has_newest).is_some() {
                *rule = MergeRule::First;
            }
        }
    }
}

pub(crate) fn merge_rules_ui(
    ui: &mut egui::Ui,
    salt: &str,
    draft: &mut MergeRulesDraft,
    table: &DataTable,
) {
    draft.fit(table.col_count());
    ui.label(egui::RichText::new(t("merge.rules_title")).strong());
    ui.label(egui::RichText::new(t("merge.rules_intro")).small().weak());
    octa::ui::control_row::control_line(ui, |ui| {
        ui.label(t("merge.newest_by"))
            .on_hover_text(t("merge.newest_by_hint"));
        let shown = draft.newest_by.map_or_else(
            || t("merge.newest_by_none"),
            |c| table.columns[c].name.clone(),
        );
        egui::ComboBox::from_id_salt((salt, "newest_by"))
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut draft.newest_by, None, t("merge.newest_by_none"));
                for (c, col) in table.columns.iter().enumerate() {
                    // Dates, date-times and numbers: what Largest orders.
                    if why_not(MergeRule::Largest, &col.data_type, true).is_none() {
                        ui.selectable_value(&mut draft.newest_by, Some(c), &col.name);
                    }
                }
            })
            .response
            .on_hover_text(t("merge.newest_by_hint"));
    });
    let has_newest = draft.newest_by.is_some();
    egui::ScrollArea::vertical()
        .id_salt((salt, "rules"))
        .max_height(260.0)
        .show(ui, |ui| {
            octa::ui::control_row::control_grid(ui, format!("{salt}_rules"), |ui| {
                for (c, col) in table.columns.iter().enumerate() {
                    ui.label(&col.name);
                    let rule = &mut draft.rules[c];
                    egui::ComboBox::from_id_salt((salt, c))
                        .selected_text(t(rule.label_key()))
                        .show_ui(ui, |ui| {
                            for r in MergeRule::ALL {
                                match why_not(r, &col.data_type, has_newest) {
                                    None => {
                                        ui.selectable_value(rule, r, t(r.label_key()))
                                            .on_hover_text(t(r.hint_key()));
                                    }
                                    Some(why) => {
                                        ui.add_enabled(
                                            false,
                                            egui::Button::selectable(false, t(r.label_key())),
                                        )
                                        .on_disabled_hover_text(t(why));
                                    }
                                }
                            }
                        })
                        .response
                        .on_hover_text(t(rule.hint_key()));
                    ui.end_row();
                }
            });
        });
    // Newest by switched back to none while a column used From the newest row.
    draft.drop_unfit(table);
}

#[cfg(test)]
#[path = "merge_rules_tests.rs"]
mod tests;
