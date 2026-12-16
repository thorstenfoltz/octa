//! Hiding saved connections and libraries from the side trees: the Databases
//! and Cloud sidebars and the SQL workspace tree.
//!
//! Hiding only tidies those trees. The item stays in Settings, in every picker
//! and in the CLI and MCP, and a hidden library still answers queries (the
//! user's scope, 2026-12-06). What is hidden lives in
//! `AppSettings.hidden_in_sidebar` as `kind:id` keys, so the saved connections
//! themselves never change, and a rename keeps an item hidden.

use std::collections::BTreeSet;

use eframe::egui;

use octa::i18n::t;

use super::state::OctaApp;

/// What kind of item a key names; ids of different kinds may not collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Db,
    Cloud,
    Library,
}

/// The key `AppSettings.hidden_in_sidebar` holds for one item.
pub(crate) fn key(kind: Kind, id: &str) -> String {
    let prefix = match kind {
        Kind::Db => "db",
        Kind::Cloud => "cloud",
        Kind::Library => "lib",
    };
    format!("{prefix}:{id}")
}

/// Split saved items into the ones a tree draws and the `(key, name)` pairs
/// its Hidden section lists, both in saved order.
pub(crate) fn split<T: Clone>(
    items: &[T],
    hidden: &BTreeSet<String>,
    kind: Kind,
    id: impl Fn(&T) -> &str,
    name: impl Fn(&T) -> &str,
) -> (Vec<T>, Vec<(String, String)>) {
    let mut shown = Vec::new();
    let mut gone = Vec::new();
    for item in items {
        let k = key(kind, id(item));
        if hidden.contains(&k) {
            gone.push((k, name(item).to_string()));
        } else {
            shown.push(item.clone());
        }
    }
    (shown, gone)
}

/// **Hide** for a row's right-click menu. True when clicked; closes the menu.
pub(crate) fn hide_entry(ui: &mut egui::Ui) -> bool {
    let clicked = ui
        .button(t("sidebar.hide"))
        .on_hover_text(t("sidebar.hide_hint"))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// The greyed **Hidden (n)** line at the bottom of a tree; opened, every
/// hidden item greyed with a **Show** button and the same entry on a
/// right-click. `items` are `(key, label)`. Returns the key to show again.
/// Draws nothing while nothing is hidden.
pub(crate) fn hidden_section(
    ui: &mut egui::Ui,
    id_salt: &str,
    items: &[(String, String)],
) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let weak = ui.visuals().weak_text_color();
    let title = t("sidebar.hidden_count").replace("{n}", &items.len().to_string());
    let mut show = None;
    let section = egui::CollapsingHeader::new(egui::RichText::new(title).color(weak))
        .id_salt(("sidebar_hidden", id_salt))
        .default_open(false)
        .show(ui, |ui| {
            for (key, label) in items {
                let name = ui
                    .horizontal(|ui| {
                        let name = ui
                            .add(
                                egui::Label::new(egui::RichText::new(label).color(weak))
                                    .sense(egui::Sense::click()),
                            )
                            .on_hover_text(t("sidebar.show_hint"));
                        if ui
                            .small_button(t("sidebar.show"))
                            .on_hover_text(t("sidebar.show_hint"))
                            .clicked()
                        {
                            show = Some(key.clone());
                        }
                        name
                    })
                    .inner;
                // The menu is a popup, not part of the row of small controls.
                name.context_menu(|ui| {
                    if ui
                        .button(t("sidebar.show"))
                        .on_hover_text(t("sidebar.show_hint"))
                        .clicked()
                    {
                        show = Some(key.clone());
                        ui.close();
                    }
                });
            }
        });
    section
        .header_response
        .on_hover_text(t("sidebar.hidden_hint"));
    show
}

impl OctaApp {
    /// Hide an item from its side tree, or show it again, and save at once:
    /// a right-click is not a Settings edit waiting for Apply.
    pub(crate) fn set_sidebar_hidden(&mut self, key: String, hidden: bool) {
        let changed = if hidden {
            self.settings.hidden_in_sidebar.insert(key)
        } else {
            self.settings.hidden_in_sidebar.remove(&key)
        };
        if changed {
            self.settings.save();
        }
    }
}

#[cfg(test)]
#[path = "sidebar_hidden_tests.rs"]
mod tests;
