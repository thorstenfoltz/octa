use octa::ui::settings::{AppSettings, IconVariant};

use crate::app::state::OctaApp;

fn app(zoom_percent: u32) -> OctaApp {
    OctaApp::new(
        vec![],
        AppSettings {
            zoom_percent,
            ..AppSettings::default()
        },
        IconVariant::Rose,
    )
}

#[test]
fn octa_opens_at_the_zoom_it_was_left_at() {
    assert_eq!(app(150).zoom_percent, 150);
    assert_eq!(app(100).zoom_percent, 100);
    assert_eq!(app(9000).zoom_percent, 500, "a hand-edited settings.toml");
}

// `set_zoom` is `remember_zoom` plus a save, which no test may run: a save here
// writes the developer's real settings.toml. What it would write is checked below.
#[test]
fn a_new_zoom_is_what_the_next_start_reads() {
    let mut app = app(100);
    app.remember_zoom(130);
    assert_eq!(app.zoom_percent, 130);
    let written = toml::to_string(&app.settings).unwrap();
    let next: AppSettings = toml::from_str(&written).unwrap();
    assert_eq!(next.zoom_percent(), 130);

    app.remember_zoom(9000);
    assert_eq!(app.zoom_percent, 500);
    assert_eq!(app.settings.zoom_percent(), 500);
}

fn cell(app: &OctaApp, r: usize, c: usize) -> String {
    app.tabs[app.active_tab]
        .table
        .get(r, c)
        .map(|v| v.to_string())
        .unwrap_or_default()
}

fn shape(app: &OctaApp) -> (usize, usize) {
    let t = &app.tabs[app.active_tab].table;
    (t.row_count(), t.col_count())
}

/// File > New table on a fresh start used to leave the blank tab Octa starts
/// with beside the new one: two "Untitled" tabs.
#[test]
fn a_new_table_takes_the_blank_tab_octa_starts_with() {
    let mut app = app(100);
    assert_eq!(app.tabs.len(), 1);
    app.open_new_table_tab(3, 1);
    assert_eq!(app.tabs.len(), 1, "no stray Untitled beside it");
    assert_eq!(shape(&app), (1, 3));
    // The first one holds a table now, so a second goes beside it.
    app.open_new_table_tab(2, 2);
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(app.active_tab, 1);
    assert_eq!(shape(&app), (2, 2));
}

#[test]
fn a_paste_bigger_than_the_table_grows_it_and_undoes_in_one_step() {
    let mut app = app(100);
    app.open_new_table_tab(3, 1);
    app.paste_text_into_table("a\tb\tc\td\te\n1\t2\t3\t4\t5\n6\t7\t8\t9\t10\n11\t12\t13\t14\t15\n");
    assert_eq!(shape(&app), (4, 5));
    let names: Vec<_> = app.tabs[0]
        .table
        .columns
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["col1", "col2", "col3", "col4", "col5"]);
    assert_eq!(cell(&app, 0, 4), "e");
    assert_eq!(cell(&app, 3, 4), "15");

    assert!(app.tabs[0].table.undo());
    assert_eq!(shape(&app), (1, 3), "one Ctrl+Z takes the whole paste back");
    assert_eq!(cell(&app, 0, 0), "");
}

#[test]
fn a_paste_smaller_than_the_table_leaves_the_rest_empty() {
    let mut app = app(100);
    app.open_new_table_tab(4, 3);
    app.paste_text_into_table("x\ty\n");
    assert_eq!(shape(&app), (3, 4));
    assert_eq!(
        (cell(&app, 0, 0), cell(&app, 0, 1)),
        ("x".into(), "y".into())
    );
    assert_eq!(
        (cell(&app, 0, 2), cell(&app, 1, 0)),
        (String::new(), String::new())
    );
}

/// Rows added at the end of what is loaded would land in the middle of the
/// table, and new columns on a database tab would be a schema change.
#[test]
fn a_paste_stops_at_the_edge_while_rows_are_still_coming_or_on_a_database_tab() {
    let block = "a\tb\tc\n1\t2\t3\n";
    let mut loading = app(100);
    loading.open_new_table_tab(2, 1);
    loading.tabs[0].bg_can_load_more = true;
    loading.paste_text_into_table(block);
    assert_eq!(shape(&loading), (1, 2));
    assert_eq!(cell(&loading, 0, 1), "b");

    let mut partial = app(100);
    partial.open_new_table_tab(2, 1);
    partial.tabs[0].table.total_rows = Some(50);
    partial.paste_text_into_table(block);
    assert_eq!(shape(&partial), (1, 2));

    let mut database = app(100);
    database.open_new_table_tab(2, 1);
    database.tabs[0].db_origin = Some(crate::app::state::DbOrigin {
        conn_id: "c".into(),
        catalog: None,
        schema: "s".into(),
        table: "t".into(),
        identity: None,
    });
    database.paste_text_into_table(block);
    assert_eq!(shape(&database), (1, 2));
}

/// `k` = x y x y, `v` = 1 2 3 4, filtered to `k` = x: rows 0 and 2 show.
fn filtered() -> OctaApp {
    use octa::data::{CellValue, ColumnInfo, DataTable};
    let mut app = app(100);
    let column = |name: &str, data_type: &str| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    };
    let rows = ["x", "y", "x", "y"]
        .iter()
        .zip(1..)
        .map(|(k, v)| vec![CellValue::String((*k).into()), CellValue::Int(v)])
        .collect();
    let tab = &mut app.tabs[0];
    tab.table = DataTable {
        columns: vec![column("k", "Utf8"), column("v", "Int64")],
        rows,
        ..DataTable::empty()
    };
    tab.column_filters
        .insert(0, std::collections::HashSet::from(["x".to_string()]));
    app.recompute_filter();
    assert_eq!(app.tabs[0].filtered_rows, [0, 2]);
    app
}

/// What one frame of `act` puts on the clipboard.
fn copied(app: &mut OctaApp, act: impl FnOnce(&mut OctaApp, &eframe::egui::Context)) -> String {
    let ctx = eframe::egui::Context::default();
    let mut act = Some(act);
    let mut out = ctx.run_ui(Default::default(), |ui| {
        if let Some(act) = act.take() {
            act(app, ui.ctx());
        }
    });
    // Nothing paints the textures in a test.
    out.textures_delta.clear();
    out.platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            eframe::egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn a_copied_column_leaves_out_the_rows_the_filter_hides() {
    use octa::data::copy_formats::CopyAs;
    let mut app = filtered();
    app.tabs[0].table_state.selected_cols.insert(1);
    assert_eq!(copied(&mut app, |a, ctx| a.do_copy(ctx)), "1\n3");
    let markdown = copied(&mut app, |a, ctx| a.do_copy_as(ctx, CopyAs::Markdown));
    assert_eq!(markdown, "| v |\n| --- |\n| 1 |\n| 3 |\n");
    let json = copied(&mut app, |a, ctx| a.do_copy_as(ctx, CopyAs::Json));
    assert!(json.contains('1') && json.contains('3'), "{json}");
    assert!(!json.contains('2') && !json.contains('4'), "{json}");
    let insert = copied(&mut app, |a, ctx| a.do_copy_as(ctx, CopyAs::Insert));
    assert_eq!(insert.lines().count(), 2, "{insert}");
    let in_list = copied(&mut app, |a, ctx| a.do_copy_as(ctx, CopyAs::InList));
    assert_eq!(in_list, "(1, 3)");
}

/// Shift+click from the first to the second row on screen selects data rows
/// 0 and 2: the row the filter hides between them is no blank line.
#[test]
fn a_copied_range_of_cells_skips_the_rows_the_filter_hides() {
    let mut app = filtered();
    let state = &mut app.tabs[0].table_state;
    state
        .selected_cells
        .extend([(0, 0), (0, 1), (2, 0), (2, 1)]);
    assert_eq!(copied(&mut app, |a, ctx| a.do_copy(ctx)), "x\t1\nx\t3");
}

#[test]
fn copied_rows_follow_the_filter_and_take_hidden_columns_unless_settings_say_no() {
    let mut app = filtered();
    app.tabs[0].hidden_columns.insert(0);
    // Row 1 was selected before the filter took it away.
    app.tabs[0].table_state.selected_rows.extend([0, 1, 2]);
    assert_eq!(copied(&mut app, |a, ctx| a.do_copy(ctx)), "x\t1\nx\t3");
    app.settings.copy_hidden_columns = false;
    assert_eq!(copied(&mut app, |a, ctx| a.do_copy(ctx)), "1\n3");
}

/// A cell holding a line break, a tab or a leading quote comes back as one
/// cell when the copy is pasted, a block and a lone cell alike.
#[test]
fn awkward_cells_survive_a_copy_and_a_paste() {
    use octa::data::{CellValue, ColumnInfo, DataTable};
    let mut app = app(100);
    let text = |s: &str| CellValue::String(s.into());
    let awkward = ["two\nlines", "a\tb", "\"quoted\" start", "crlf\r\nend"];
    app.tabs[0].table = DataTable {
        columns: ["a", "b", "c", "d"]
            .map(|name| ColumnInfo {
                name: name.into(),
                data_type: "Utf8".into(),
            })
            .to_vec(),
        rows: vec![
            awkward.map(text).to_vec(),
            vec![text(""); 4],
            vec![text(""); 4],
        ],
        ..DataTable::empty()
    };
    app.recompute_filter();
    let row = |app: &OctaApp, r: usize| (0..4).map(|c| cell(app, r, c)).collect::<Vec<_>>();

    app.tabs[0].table_state.selected_rows.insert(0);
    let block = copied(&mut app, |a, ctx| a.do_copy(ctx));
    app.tabs[0].table_state.selected_rows.clear();
    app.tabs[0].table_state.selected_cell = Some((1, 0));
    app.paste_text_into_table(&block);
    assert_eq!(row(&app, 1), awkward);

    let lone = copied(&mut app, |a, ctx| a.do_copy(ctx));
    app.tabs[0].table_state.selected_cell = Some((2, 3));
    app.paste_text_into_table(&lone);
    assert_eq!(cell(&app, 2, 3), "two\nlines");
    assert_eq!(cell(&app, 3, 0), "", "no row was added for the second line");
}

#[test]
fn cut_empties_only_the_cells_it_copied_and_undoes_in_one_step() {
    let mut app = filtered();
    app.tabs[0].table_state.selected_cols.insert(1);
    let undo_before = app.tabs[0].table.undo_stack.len();
    assert_eq!(copied(&mut app, |a, ctx| a.do_cut(ctx)), "1\n3");
    let values = |app: &OctaApp| (0..4).map(|r| cell(app, r, 1)).collect::<Vec<_>>();
    assert_eq!(
        values(&app),
        ["", "2", "", "4"],
        "hidden rows keep their values"
    );
    assert_eq!(app.tabs[0].table.undo_stack.len(), undo_before + 1);
    app.do_undo();
    assert_eq!(values(&app), ["1", "2", "3", "4"]);
}
