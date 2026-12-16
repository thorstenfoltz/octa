//! File > SEPA transfer file...: the rows shown as payments in a pain.001
//! file for online banking. The work is `octa::data::sepa`, shared with
//! `--sepa` and the MCP tool `sepa_transfer`. Save checks every row first;
//! while any problem is left nothing is written and the problems are listed
//! with their row numbers. The paying account and the format are kept in
//! Settings once a file is written.

use std::time::Instant;

use eframe::egui;
use egui::RichText;

use octa::data::reference::Pick;
use octa::data::sepa::{self, Built, Debtor, SepaSpec, Version};
use octa::data::{DataTable, time_calc};
use octa::i18n::t;
use octa::ui::control_row::{control_grid, control_row, control_text_edit};
use octa::ui::menu_entry::disabled_tip;
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;

/// Where one part of each payment comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    None,
    Column(usize),
    Fixed,
}

pub(crate) struct Field {
    pub(crate) source: Source,
    pub(crate) fixed: String,
}

impl Field {
    fn of(col: Option<usize>) -> Self {
        Field {
            source: col.map_or(Source::None, Source::Column),
            fixed: String::new(),
        }
    }

    fn pick(&self) -> Option<Pick> {
        match self.source {
            Source::None => None,
            Source::Column(c) => Some(Pick::Column(c)),
            Source::Fixed => Some(Pick::Fixed(self.fixed.clone())),
        }
    }
}

pub(crate) struct SepaState {
    pub(crate) debtor: Debtor,
    pub(crate) date: String,
    pub(crate) version: Version,
    pub(crate) name: Field,
    pub(crate) iban: Field,
    pub(crate) amount: Field,
    pub(crate) bic: Field,
    pub(crate) reference: Field,
    pub(crate) end_to_end: Field,
    pub(crate) problems: Vec<String>,
    size: DialogSize,
}

/// The first column not yet `taken` whose name holds one of `words`.
fn guess(names: &[String], words: &[&str], taken: &mut Vec<usize>) -> Option<usize> {
    let found = (0..names.len()).find(|i| {
        let n = names[*i].to_lowercase();
        !taken.contains(i) && words.iter().any(|w| n.contains(w))
    })?;
    taken.push(found);
    Some(found)
}

impl SepaState {
    /// Starts with the account and format kept from the last file, today's
    /// date, and the columns whose names say what they hold.
    pub(crate) fn new(table: &DataTable, debtor: Debtor, version: Version, today: &str) -> Self {
        let names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
        let mut taken = Vec::new();
        let mut g = |words: &[&str]| guess(&names, words, &mut taken);
        let iban = g(&["iban"]);
        let bic = g(&["bic", "swift"]);
        let end_to_end = g(&["end_to_end", "endtoend", "end-to-end", "e2e"]);
        let amount = g(&[
            "amount", "betrag", "montant", "importe", "importo", "bedrag", "sum",
        ]);
        let reference = g(&[
            "reference",
            "verwendungszweck",
            "purpose",
            "memo",
            "remittance",
        ]);
        let name = g(&[
            "payee",
            "recipient",
            "beneficiary",
            "creditor",
            "empf",
            "name",
        ]);
        Self {
            debtor,
            date: today.to_string(),
            version,
            name: Field::of(name),
            iban: Field::of(iban),
            amount: Field::of(amount),
            bic: Field::of(bic),
            reference: Field::of(reference),
            end_to_end: Field::of(end_to_end),
            problems: Vec::new(),
            size: DialogSize::default(),
        }
    }

    /// What the form asks for, or why Save cannot run yet.
    pub(crate) fn spec(&self) -> Result<SepaSpec, String> {
        let required = |f: &Field| f.pick().ok_or_else(|| t("bands.apply_why"));
        Ok(SepaSpec {
            debtor: self.debtor.clone(),
            execution: time_calc::parse_date(&self.date).ok_or_else(|| t("sepa.bad_date"))?,
            version: self.version,
            name: required(&self.name)?,
            iban: required(&self.iban)?,
            amount: required(&self.amount)?,
            bic: self.bic.pick(),
            reference: self.reference.pick(),
            end_to_end: match self.end_to_end.source {
                Source::Column(c) => Some(c),
                _ => None,
            },
        })
    }
}

/// A column, one value for every row (`fixed`), or nothing (`optional`).
fn source_combo(
    ui: &mut egui::Ui,
    id: &str,
    field: &mut Field,
    cols: &[String],
    optional: bool,
    fixed: bool,
    hint: &str,
) {
    let shown = match field.source {
        Source::None if optional => t("sepa.none"),
        Source::None => t("dialog.pv_pick"),
        Source::Column(c) => cols.get(c).cloned().unwrap_or_default(),
        Source::Fixed => t("sepa.fixed"),
    };
    control_row(ui, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .width(200.0)
            .show_ui(ui, |ui| {
                if optional {
                    ui.selectable_value(&mut field.source, Source::None, t("sepa.none"));
                }
                for (i, c) in cols.iter().enumerate() {
                    ui.selectable_value(&mut field.source, Source::Column(i), c);
                }
                if fixed {
                    ui.selectable_value(&mut field.source, Source::Fixed, t("sepa.fixed"));
                }
            })
            .response
            .on_hover_text(t(hint));
        if field.source == Source::Fixed {
            control_text_edit(ui, 200.0, egui::TextEdit::singleline(&mut field.fixed))
                .on_hover_text(t("sepa.fixed_hint"));
        }
    });
}

fn text_row(ui: &mut egui::Ui, label: &str, hint: &str, text: &mut String) {
    ui.label(t(label)).on_hover_text(t(hint));
    control_text_edit(ui, 260.0, egui::TextEdit::singleline(text)).on_hover_text(t(hint));
    ui.end_row();
}

impl OctaApp {
    /// File > SEPA transfer file... and the shortcut.
    pub(crate) fn open_sepa(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.table.col_count() == 0 {
            return;
        }
        let today = chrono::Local::now().date_naive().to_string();
        self.sepa_dialog = Some(SepaState::new(
            &tab.table,
            self.settings.sepa_debtor.clone(),
            self.settings.sepa_version,
            &today,
        ));
    }
}

pub(crate) fn render_sepa_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(mut st) = app.sepa_dialog.take() else {
        return;
    };
    if app.tabs[app.active_tab].filter_dirty {
        app.recompute_filter();
    }
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let cols: Vec<String> = tab.table.columns.iter().map(|c| c.name.clone()).collect();
    for f in [
        &mut st.name,
        &mut st.iban,
        &mut st.amount,
        &mut st.bic,
        &mut st.reference,
        &mut st.end_to_end,
    ] {
        if matches!(f.source, Source::Column(c) if c >= cols.len()) {
            f.source = Source::None;
        }
    }
    let mut rows_note = t("sepa.rows_note").replace("{n}", &tab.filtered_rows.len().to_string());
    if tab.source_has_more() {
        rows_note = format!("{rows_note} {}", t("cohort.loaded_note"));
    }
    let why_not = st.spec().err();

    let mut close = false;
    let mut save = false;
    let dialog_id = egui::Id::new("octa_sepa_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or(st.size));
    let minimized = size == DialogSize::Minimized;

    let center = center_on_first_show(ctx, egui::vec2(560.0, 560.0));
    let window = egui::Window::new("octa_sepa")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(560.0)
            .default_height(560.0)
            .min_width(420.0)
            .default_pos(center)
    });

    let inner = window.show(ctx, |ui| {
        if dialog_header(ui, "sepa_header", RichText::new(t("sepa.title")), &mut size) {
            close = true;
        }
        if minimized {
            return;
        }

        egui::Panel::bottom("sepa_footer")
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                control_row(ui, |ui| {
                    let b = ui.add_enabled(why_not.is_none(), egui::Button::new(t("sepa.save")));
                    if b.clicked() {
                        save = true;
                    }
                    match &why_not {
                        None => {
                            b.on_hover_text(t("sepa.save_hint"));
                        }
                        Some(w) => {
                            b.on_disabled_hover_text(disabled_tip(&t("sepa.save_hint"), w));
                        }
                    }
                    if ui
                        .button(t("common.cancel"))
                        .on_hover_text(t("sepa.cancel_hint"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(RichText::new(t("sepa.debtor")).strong());
                control_grid(ui, "sepa_debtor_grid", |ui| {
                    text_row(
                        ui,
                        "sepa.debtor_name",
                        "sepa.debtor_name_hint",
                        &mut st.debtor.name,
                    );
                    text_row(
                        ui,
                        "sepa.debtor_iban",
                        "sepa.debtor_iban_hint",
                        &mut st.debtor.iban,
                    );
                    text_row(
                        ui,
                        "sepa.debtor_bic",
                        "sepa.debtor_bic_hint",
                        &mut st.debtor.bic,
                    );
                    text_row(ui, "sepa.date", "sepa.date_hint", &mut st.date);
                    ui.label(t("sepa.version"))
                        .on_hover_text(t("sepa.version_hint"));
                    egui::ComboBox::from_id_salt("sepa_version")
                        .selected_text(st.version.id())
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for v in Version::ALL {
                                ui.selectable_value(&mut st.version, v, v.id());
                            }
                        })
                        .response
                        .on_hover_text(t("sepa.version_hint"));
                    ui.end_row();
                });
                ui.add_space(8.0);
                ui.label(RichText::new(t("sepa.payments")).strong());
                control_grid(ui, "sepa_payments_grid", |ui| {
                    let rows: [(&str, &mut Field, bool, bool); 6] = [
                        ("name", &mut st.name, false, true),
                        ("iban", &mut st.iban, false, true),
                        ("amount", &mut st.amount, false, true),
                        ("bic", &mut st.bic, true, true),
                        ("reference", &mut st.reference, true, true),
                        ("end_to_end", &mut st.end_to_end, true, false),
                    ];
                    for (key, field, optional, fixed) in rows {
                        let hint = format!("sepa.{key}_hint");
                        ui.label(t(&format!("sepa.{key}"))).on_hover_text(t(&hint));
                        source_combo(
                            ui,
                            &format!("sepa_{key}"),
                            field,
                            &cols,
                            optional,
                            fixed,
                            &hint,
                        );
                        ui.end_row();
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(&rows_note).weak());
                if !st.problems.is_empty() {
                    ui.add_space(6.0);
                    let red = ui.visuals().error_fg_color;
                    ui.label(RichText::new(t("sepa.problems")).color(red).strong());
                    octa::ui::message::selectable_message(ui, red, &st.problems.join("\n"));
                }
            });
        });
    });

    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    st.size = size;
    ctx.data_mut(|d| d.insert_temp(size_key, size));

    if save && let Ok(spec) = st.spec() {
        let tab = &app.tabs[app.active_tab];
        let now = chrono::Local::now().naive_local();
        match sepa::build(&tab.table, &tab.filtered_rows, &spec, now) {
            Err(problems) => st.problems = problems.iter().map(sepa::Problem::text).collect(),
            Ok(built) => {
                st.problems.clear();
                // The picker blocks, so it runs after the frame is laid out.
                let picked = rfd::FileDialog::new()
                    .add_filter("XML", &["xml"])
                    .set_file_name(format!("sepa-{}.xml", spec.execution.format("%Y%m%d")))
                    .save_file();
                if let Some(path) = picked {
                    match write(app, &st, &built, &path) {
                        Ok(()) => return,
                        Err(e) => st.problems = vec![e],
                    }
                }
            }
        }
    }
    if !close {
        app.sepa_dialog = Some(st);
    }
}

/// Writes the file, keeps the account and format for next time, and says so.
fn write(
    app: &mut OctaApp,
    st: &SepaState,
    built: &Built,
    path: &std::path::Path,
) -> Result<(), String> {
    std::fs::write(path, &built.xml).map_err(|e| format!("{} ({e})", path.display()))?;
    app.settings.sepa_debtor = st.debtor.clone();
    app.settings.sepa_version = st.version;
    app.settings.save();
    app.status_message = Some((
        format!("{} {}", sepa::summary(built), path.display()),
        Instant::now(),
    ));
    Ok(())
}

#[cfg(test)]
#[path = "sepa_tests.rs"]
mod tests;
