//! The menus and Find a command, held against each other: the real toolbar is
//! drawn, every menu opened, and each entry looked up in the list.

use std::collections::BTreeMap;

use octa::data::{CellValue, ColumnInfo, DataTable, MarkColor, MarkKey};

use super::*;

/// A menu entry as egui reports it to a screen reader.
#[derive(Clone, Debug)]
struct Entry {
    greyed: bool,
    at: egui::Pos2,
}

const MENUS: &[&str] = &[
    "menu.file",
    "menu.edit",
    "menu.columns",
    "menu.data",
    "menu.view",
    "menu.search",
    "menu.analyse",
    "menu.help",
];

/// Entries that open a further menu. Its choices are looked up together with
/// this name: `Open as...` and `CSV` as "Open as CSV".
const SUBMENUS: &[&str] = &[
    "file_menu.open_as",
    "copy_as.menu",
    "edit_menu.parse_in_new_tab",
    "edit_menu.mark",
    "view_menu.reopen_as",
    "reopen.charset",
    "tiles.tile",
];

/// Entries the list has under another name, or not at all, and why.
const OTHERWISE: &[(&str, &str)] = &[
    ("view_menu.zoom_reset", "listed as Reset zoom"),
    ("edit_menu.sort_asc", "listed as Sort rows A -> Z"),
    ("edit_menu.sort_desc", "listed as Sort rows Z -> A"),
    ("tiles.untile", "listed as Untile tabs"),
    ("menu.recent_files", "holds the user's files, not commands"),
    ("help_menu.find_command", "is the list itself"),
];

/// Commands that run in places their menu entry is greyed in, and what they do
/// there. The other way round there is no exception: what the menu runs, the
/// list runs too.
const MORE_THAN_THE_MENU: &[(SA, &str)] = &[
    (
        SA::SaveFile,
        "saves the query while the SQL editor is in use",
    ),
    (SA::FocusSearch, "searches the query in the SQL editor"),
    (
        SA::ToggleFindReplace,
        "searches the query in the SQL editor",
    ),
    (SA::ExportWorkbook, "takes the tables of the other tabs"),
    (SA::OpenUnion, "takes the tables of the other tabs"),
    (SA::OpenJoin, "takes the tables of the other tabs"),
    (SA::OpenFuzzyJoin, "takes the tables of the other tabs"),
    (SA::OpenJoinKeys, "takes the tables of the other tabs"),
    (SA::OpenJoinDiag, "takes the tables of the other tabs"),
    (SA::OpenDataDrift, "takes files too"),
    (SA::OpenRelMap, "takes files and databases too"),
    (SA::OpenFolderCompare, "takes folders"),
    (SA::OpenNumberFormat, "opens on the first column of numbers"),
    (SA::ToggleColumnNavigator, "opens and closes a panel"),
    (SA::ToggleEditAudit, "opens and closes a panel"),
    (SA::ToggleRecipePanel, "opens and closes a panel"),
    (SA::OpenTabMemory, "opens and closes a panel"),
];

fn frame(
    app: &mut OctaApp,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> BTreeMap<String, Entry> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 1400.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.render_toolbar(ui));
    out.textures_delta.clear();
    use egui::accesskit::Role;
    let tree = out.platform_output.accesskit_update.expect("switched on");
    tree.nodes
        .iter()
        .filter(|(_, n)| matches!(n.role(), Role::Button | Role::CheckBox | Role::RadioButton))
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            let at = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
            let greyed = n.is_disabled();
            // A submenu's name ends in the arrow egui draws beside it.
            let name = n.label()?.trim_end_matches(" \u{23f5}").to_string();
            Some((name, Entry { greyed, at }))
        })
        .collect()
}

/// Click `name` and return what is there now and was not before.
fn open(
    app: &mut OctaApp,
    ctx: &egui::Context,
    before: &BTreeMap<String, Entry>,
    name: &str,
) -> BTreeMap<String, Entry> {
    let at = before
        .get(name)
        .unwrap_or_else(|| panic!("{name} not in {:?}", before.keys()))
        .at;
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(app, ctx, vec![egui::Event::PointerMoved(at)]);
    frame(app, ctx, vec![button(true)]);
    frame(app, ctx, vec![button(false)]);
    frame(app, ctx, vec![]);
    let mut now = frame(app, ctx, vec![]);
    now.retain(|k, _| !before.contains_key(k));
    now
}

/// Every entry of every menu, as `(submenu it is in, its name, the entry)`.
fn menu_entries(app: &mut OctaApp) -> Vec<(Option<String>, String, Entry)> {
    let mut out = Vec::new();
    for menu in MENUS {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut bar = BTreeMap::new();
        for _ in 0..3 {
            bar = frame(app, &ctx, vec![]);
        }
        let entries = open(app, &ctx, &bar, &t(menu));
        assert!(!entries.is_empty(), "{menu} did not open");
        let mut seen = bar.clone();
        seen.extend(entries.clone());
        let mut todo: Vec<(Option<String>, String, Entry)> = entries
            .into_iter()
            .map(|(name, e)| (None, name, e))
            .collect();
        while let Some((parent, name, e)) = todo.pop() {
            if !SUBMENUS.iter().any(|k| t(k) == name) {
                out.push((parent, name, e));
                continue;
            }
            if e.greyed {
                continue;
            }
            let inner = open(app, &ctx, &seen, &name);
            assert!(!inner.is_empty(), "{name} did not open");
            seen.extend(inner.clone());
            todo.extend(inner.into_iter().map(|(n, e)| (Some(name.clone()), n, e)));
        }
    }
    out
}

fn table() -> DataTable {
    let column = |name: &str, data_type: &str| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    };
    DataTable {
        columns: vec![column("b", "Int64"), column("a", "Utf8")],
        rows: [(3, "x"), (1, "y"), (2, "z")]
            .map(|(n, s)| vec![CellValue::Int(n), CellValue::String(s.into())])
            .into(),
        ..DataTable::empty()
    }
}

fn app_with(table: DataTable) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    app.tabs[0].filtered_rows = (0..table.row_count()).collect();
    app.tabs[0].table = table;
    app
}

/// Two tabs picked for tiling, a file behind the table, a marked cell
/// selected: every submenu opens.
fn everything_open() -> OctaApp {
    let mut app = app_with(table());
    app.new_file();
    app.active_tab = 0;
    app.tab_multi_selection = [0, 1].into_iter().collect();
    let tab = &mut app.tabs[0];
    tab.table.source_path = Some("/tmp/t.csv".into());
    tab.table.format_name = Some("CSV".into());
    tab.table_state.selected_cell = Some((1, 0));
    tab.table.set_mark(MarkKey::Cell(1, 0), MarkColor::Red);
    app
}

/// The user's rule: typing the name of a feature finds it.
#[test]
fn every_menu_entry_is_found_by_its_name() {
    let mut app = everything_open();
    let entries = menu_entries(&mut app);
    let names: Vec<String> = app.command_rows("").into_iter().map(|r| r.name).collect();
    let missing: Vec<String> = entries
        .into_iter()
        .filter(|(parent, name, _)| match parent {
            None => {
                !names.contains(name)
                    && !OTHERWISE.iter().any(|(k, _)| t(k) == *name)
                    // Zoom's own two buttons, listed as Zoom in and Zoom out.
                    && !["-", "+"].contains(&name.as_str())
            }
            // Mark has one command, with the colour chosen in Settings.
            Some(_) if MarkColor::ALL.iter().any(|c| c.label_t() == *name) => false,
            Some(parent) => app.command_rows(&format!("{parent} {name}")).is_empty(),
        })
        .map(|(parent, name, _)| match parent {
            None => name,
            Some(p) => format!("{p} > {name}"),
        })
        .collect();
    assert!(
        missing.is_empty(),
        "{} menu entries are not in Find a command: {missing:#?}",
        missing.len()
    );
}

/// Where the menu and the list disagree on whether an entry can run.
fn greyed_differently(app: &mut OctaApp) -> Vec<String> {
    menu_entries(app)
        .into_iter()
        .filter_map(|(parent, name, e)| {
            let wanted = parent.map_or(name.clone(), |p| format!("{p} {name}"));
            let rows = app.command_rows(&wanted);
            let row = rows
                .iter()
                .find(|r| r.name == name || r.name.ends_with(&format!(": {name}")))?;
            let excused = e.greyed
                && MORE_THAN_THE_MENU
                    .iter()
                    .any(|&(a, _)| row.run == Run::Command(a));
            (row.why.is_some() != e.greyed && !excused)
                .then(|| format!("{wanted}: menu greyed {}, list {:?}", e.greyed, row.why))
        })
        .collect()
}

#[test]
fn the_list_greys_what_the_menu_greys() {
    let nothing = app_with(DataTable::empty());
    let no_selection = app_with(table());
    let mut first = app_with(table());
    first.tabs[0].table_state.selected_cell = Some((0, 0));
    let mut last = everything_open();
    last.tabs[0].table_state.selected_cell = Some((2, 1));
    let mut readonly = everything_open();
    readonly.readonly_mode = true;
    // One column, one row, one step to undo and one to do again.
    let mut small = table();
    small.columns.truncate(1);
    small.rows.truncate(1);
    small.rows[0].truncate(1);
    let mut small = app_with(small);
    let tab = &mut small.tabs[0];
    tab.table_state.selected_cell = Some((0, 0));
    for n in [5, 6] {
        tab.table.set(0, 0, CellValue::Int(n));
    }
    small.do_undo();
    let mut out = Vec::new();
    for (state, mut app) in [
        ("nothing open", nothing),
        ("no selection", no_selection),
        ("first cell", first),
        ("last cell", last),
        ("read-only", readonly),
        ("one cell", small),
    ] {
        out.extend(
            greyed_differently(&mut app)
                .into_iter()
                .map(|d| format!("{state}: {d}")),
        );
    }
    assert!(out.is_empty(), "{} differ: {out:#?}", out.len());
}
