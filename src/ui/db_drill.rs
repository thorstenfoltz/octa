//! The catalog > schema > table picker of a saved database connection, as a
//! menu that opens one level at a time. The Settings library form uses it to
//! say which part of a connection a library maps.
//!
//! Asking a level for its children is a network call, so nothing here makes
//! it: a level with no listing yet says so in [`DrillOut::list`], the caller
//! starts the sidebar's background listing, and the menu reads the shared
//! cache ([`DrillMenu::nodes`]) on the next frames. Only a level the user
//! opens is asked for.

use std::collections::HashMap;

use egui::Ui;

/// What the menu needs to walk one connection's tree.
#[derive(Clone, Default)]
pub struct DrillMenu {
    /// Three-level engine (Trino, Snowflake, Databricks, BigQuery): the first
    /// level is catalogs, not schemas.
    pub has_catalogs: bool,
    /// Listings by node path below the connection root (`[]` = the root),
    /// mirrored from the sidebar's shared cache. A path that is absent has
    /// not been asked for yet.
    pub nodes: HashMap<Vec<String>, NodeListing>,
}

/// State of one node's listing in [`DrillMenu::nodes`].
#[derive(Clone, Debug)]
pub enum NodeListing {
    Loading,
    Ready(Vec<String>),
    Failed(String),
}

/// The part of a connection picked: nothing narrowed is the whole of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrillPick {
    pub catalog: Option<String>,
    pub schema: Option<String>,
    pub table: Option<String>,
}

/// What one frame of the menu asks of its caller.
#[derive(Debug, Default)]
pub struct DrillOut {
    /// The user picked this part.
    pub picked: Option<DrillPick>,
    /// This level (a path below the root) has no listing yet: start one.
    pub list: Option<Vec<String>>,
}

/// One level of the menu: the catalogs, schemas or tables under `parts`,
/// plus an entry that picks everything below it. Call inside a
/// `ui.menu_button` with an empty `parts`.
pub fn drill_menu(ui: &mut Ui, drill: &DrillMenu, parts: &mut Vec<String>, out: &mut DrillOut) {
    // Depth whose children are tables rather than another level to open.
    let leaf_depth = if drill.has_catalogs { 2 } else { 1 };
    let Some(listing) = drill.nodes.get(parts) else {
        out.list = Some(parts.clone());
        ui.label(crate::i18n::t("sql.loading"));
        return;
    };
    match listing {
        NodeListing::Loading => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(crate::i18n::t("sql.loading"));
            });
            ui.ctx().request_repaint();
        }
        NodeListing::Failed(e) => {
            crate::ui::message::selectable_message(ui, ui.visuals().error_fg_color, e);
        }
        NodeListing::Ready(items) if items.is_empty() => {
            ui.label(crate::i18n::t("sql.attach_nothing_here"));
        }
        NodeListing::Ready(items) => {
            // "Everything here" is offered at every level a server can
            // answer. A three-level engine cannot be read without a catalog,
            // so its root is the one place that gets no such entry.
            if !(drill.has_catalogs && parts.is_empty()) {
                if ui
                    .button(crate::i18n::t("library.drill_all_here"))
                    .on_hover_text(crate::i18n::t("library.drill_all_here_hint"))
                    .clicked()
                {
                    out.picked = Some(pick_for(drill, parts, None));
                    ui.close();
                }
                ui.separator();
            }
            // Solid scrollbars: a floating one paints over the labels.
            ui.style_mut().spacing.scroll = egui::style::ScrollStyle::solid();
            ui.allocate_ui(level_box_size(ui, items), |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for item in items {
                        if parts.len() == leaf_depth {
                            if ui
                                .button(item)
                                .on_hover_text(crate::i18n::t("library.drill_table_hint"))
                                .clicked()
                            {
                                out.picked = Some(pick_for(drill, parts, Some(item)));
                                ui.close();
                            }
                        } else {
                            parts.push(item.clone());
                            ui.menu_button(item, |ui| drill_menu(ui, drill, parts, out))
                                .response
                                .on_hover_text(crate::i18n::t("library.drill_level_hint"));
                            parts.pop();
                        }
                    }
                });
            });
        }
    }
}

/// Size for one menu level's scrolling list, measured from the entries
/// themselves.
///
/// A menu popup is an auto-sized [`egui::Area`]: it measures itself the first
/// frame it opens and only ever grows when its content's `min_size` grows. A
/// `ScrollArea` never grows - it shrinks into whatever space it is handed,
/// down to its own 64px floor. A submenu therefore opened at the size of the
/// "Loading..." label the listing had not replaced yet, and stayed there,
/// showing two entries however many the server sent. Measuring the box from
/// the entries is what makes the content grow, so the popup grows with it.
fn level_box_size(ui: &Ui, items: &[String]) -> egui::Vec2 {
    /// Taller than this and the popup would run off a laptop screen.
    const MAX_HEIGHT: f32 = 360.0;
    let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let full = items.len() as f32 * row;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let painter = ui.painter();
    let widest = items.iter().fold(0.0_f32, |w, item| {
        let galley = painter.layout_no_wrap(item.clone(), font.clone(), egui::Color32::PLACEHOLDER);
        w.max(galley.size().x)
    });
    // Room for the button padding, a submenu arrow, and the bar when the list
    // is long enough to scroll.
    let bar = if full > MAX_HEIGHT {
        ui.spacing().scroll.allocated_width()
    } else {
        0.0
    };
    egui::vec2(
        widest + ui.spacing().button_padding.x * 2.0 + 24.0 + bar,
        full.min(MAX_HEIGHT),
    )
}

/// A node path (plus the table clicked inside it, if any) as the part
/// picked: `[catalog, ] schema, table`.
fn pick_for(drill: &DrillMenu, parts: &[String], leaf: Option<&String>) -> DrillPick {
    let mut walk = parts.iter().chain(leaf).cloned();
    DrillPick {
        catalog: drill.has_catalogs.then(|| walk.next()).flatten(),
        schema: walk.next(),
        table: walk.next(),
    }
}

#[cfg(test)]
#[path = "db_drill_tests.rs"]
mod tests;
