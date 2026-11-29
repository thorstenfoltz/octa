use super::*;
use eframe::egui;

#[test]
fn move_item_moves_one_row_and_shifts_the_rest() {
    let mut v = vec!["a", "b", "c", "d"];
    move_item(&mut v, 3, 0);
    assert_eq!(v, ["d", "a", "b", "c"]);
    move_item(&mut v, 0, 3);
    assert_eq!(v, ["a", "b", "c", "d"]);
    move_item(&mut v, 1, 2);
    assert_eq!(v, ["a", "c", "b", "d"]);
}

#[test]
fn move_item_ignores_the_same_place_and_indexes_out_of_range() {
    let mut v = vec![1, 2, 3];
    move_item(&mut v, 1, 1);
    move_item(&mut v, 3, 0);
    move_item(&mut v, 0, 3);
    assert_eq!(v, [1, 2, 3]);
}

#[test]
fn arrows_step_one_place_and_stop_at_the_ends() {
    assert_eq!(step_target(2, 5, true), Some(1));
    assert_eq!(step_target(2, 5, false), Some(3));
    assert_eq!(step_target(0, 5, true), None);
    assert_eq!(step_target(4, 5, false), None);
    assert_eq!(step_target(0, 1, true), None);
    assert_eq!(step_target(0, 1, false), None);
}

/// The five lists live in different Settings sections, so a drag between
/// two of them cannot be driven through the dialog; the rule is pinned here.
#[test]
fn a_row_drops_only_into_its_own_list() {
    let from_cloud = ReorderPayload {
        list: ReorderList::Cloud,
        index: 2,
    };
    assert_eq!(drop_move(&from_cloud, ReorderList::Database, 0), None);
    assert_eq!(drop_move(&from_cloud, ReorderList::Cloud, 0), Some((2, 0)));
}

fn draw_list(rows: &mut Vec<&'static str>, ui: &mut egui::Ui) {
    let len = rows.len();
    let mut moved = None;
    for (i, name) in rows.iter().enumerate() {
        let controls = RowControls::show(ui, ReorderList::Library, i, len);
        let last = ui.label(*name);
        if let Some(m) = controls.end(ui, &last) {
            moved = Some(m);
        }
    }
    if let Some((from, to)) = moved {
        move_item(rows, from, to);
    }
}

#[test]
fn the_arrows_and_the_handle_move_rows_through_real_pointer_events() {
    let h = testing::Harness::new();
    let mut rows = vec!["a", "b", "c"];

    let down = h.arrows(&mut rows, draw_list, false);
    assert_eq!(down.len(), 3);
    h.click(&mut rows, draw_list, down[0]);
    assert_eq!(rows, ["b", "a", "c"]);

    let up = h.arrows(&mut rows, draw_list, true);
    h.click(&mut rows, draw_list, up[2]);
    assert_eq!(rows, ["b", "c", "a"]);

    let handles = h.handles(&mut rows, draw_list);
    assert_eq!(handles.len(), 3);
    h.drag(&mut rows, draw_list, handles[2], handles[0]);
    assert_eq!(rows, ["a", "b", "c"]);
}
