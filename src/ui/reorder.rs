//! Rows of a saved list that can change place: a `::` drag handle and two
//! arrows in front of each row. Settings uses it for the database, cloud,
//! API endpoint, library and chat profile lists; the column navigator shares
//! the arrows. Everything else that shows these lists walks them in stored
//! order, so a move here is a move everywhere.

use eframe::egui;

use crate::i18n::t;

/// Which list a row belongs to, so a row drops only into its own list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReorderList {
    Database,
    Cloud,
    Api,
    Library,
    ChatProfile,
    /// The values of one Multi-sort key, in its own order.
    SortOrder,
}

/// What a drag carries: the list and the row it started on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReorderPayload {
    pub list: ReorderList,
    pub index: usize,
}

const HANDLE: &str = "::";
const ARROW_WIDTH: f32 = 20.0;

/// Move `items[from]` to `to`, shifting the rows between. Nothing happens
/// when the two are equal or either is out of range.
pub fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) {
    if from == to || from >= items.len() || to >= items.len() {
        return;
    }
    let item = items.remove(from);
    items.insert(to, item);
}

/// Where one step up or down takes row `index` of `len`. `None` at either
/// end, where the step has nowhere to go.
pub fn step_target(index: usize, len: usize, up: bool) -> Option<usize> {
    if up {
        index.checked_sub(1)
    } else {
        (index + 1 < len).then_some(index + 1)
    }
}

/// A small button with a painted triangle. Painted rather than a glyph:
/// egui's bundled font draws the arrow characters as tofu.
pub fn arrow_button(ui: &mut egui::Ui, up: bool, enabled: bool) -> egui::Response {
    let size = egui::vec2(ARROW_WIDTH, crate::ui::control_row::control_height(ui));
    let response = ui.add_enabled(enabled, egui::Button::new("").min_size(size));
    let color = if enabled {
        ui.style().interact(&response).fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    let c = response.rect.center();
    let s = 4.0;
    let tip = if up { -s } else { s };
    let base = -tip * 0.6;
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(c.x, c.y + tip),
            egui::pos2(c.x + s, c.y + base),
            egui::pos2(c.x - s, c.y + base),
        ],
        color,
        egui::Stroke::NONE,
    ));
    response
}

/// The move a dropped `payload` asks of row `index` in `list`; `None` when
/// it came from another list.
pub fn drop_move(
    payload: &ReorderPayload,
    list: ReorderList,
    index: usize,
) -> Option<(usize, usize)> {
    (payload.list == list).then_some((payload.index, index))
}

/// How wide the controls are, for a grid that caps its label column.
pub fn controls_width(ui: &egui::Ui) -> f32 {
    let handle = egui::WidgetText::from(HANDLE)
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x;
    handle + 2.0 * ARROW_WIDTH + 2.0 * ui.spacing().item_spacing.x
}

/// The controls in front of one row. Draw them first in the row with
/// [`RowControls::show`], then call [`RowControls::end`] after the row's
/// last widget.
pub struct RowControls {
    list: ReorderList,
    index: usize,
    rect: egui::Rect,
    clicked: Option<(usize, usize)>,
}

impl RowControls {
    pub fn show(ui: &mut egui::Ui, list: ReorderList, index: usize, len: usize) -> Self {
        let mut clicked = None;
        let line = crate::ui::control_row::control_line(ui, |ui| {
            let id = egui::Id::new(("octa_reorder_drag", list, index));
            ui.dnd_drag_source(id, ReorderPayload { list, index }, |ui| {
                ui.label(HANDLE);
            })
            .response
            .on_hover_text(t(match list {
                ReorderList::SortOrder => "reorder.drag_value_hint",
                _ => "reorder.drag_hint",
            }));
            for (up, hint, end_hint) in [
                (true, "reorder.up_hint", "reorder.first_hint"),
                (false, "reorder.down_hint", "reorder.last_hint"),
            ] {
                let target = step_target(index, len, up);
                if arrow_button(ui, up, target.is_some())
                    .on_hover_text(t(hint))
                    .on_disabled_hover_text(t(end_hint))
                    .clicked()
                    && let Some(to) = target
                {
                    clicked = Some((index, to));
                }
            }
        });
        Self {
            list,
            index,
            rect: line.response.rect,
            clicked,
        }
    }

    /// This row's move this frame: an arrow click, or a row of the same list
    /// dropped on it. `last` is the row's last widget; the row from the
    /// controls to it is outlined while a drag of this list hovers it.
    pub fn end(self, ui: &mut egui::Ui, last: &egui::Response) -> Option<(usize, usize)> {
        let row = self.rect.union(last.rect);
        let id = egui::Id::new(("octa_reorder_drop", self.list, self.index));
        let drop = ui.interact(row, id, egui::Sense::hover());
        let dropped = drop
            .dnd_release_payload::<ReorderPayload>()
            .and_then(|p| drop_move(&p, self.list, self.index));
        if drop
            .dnd_hover_payload::<ReorderPayload>()
            .is_some_and(|p| p.list == self.list)
        {
            ui.painter().rect_stroke(
                row,
                2.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Middle,
            );
        }
        self.clicked.or(dropped)
    }
}

#[cfg(test)]
#[path = "reorder_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "reorder_testing.rs"]
pub(crate) mod testing;
