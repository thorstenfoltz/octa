use super::*;

/// A text field elsewhere in the window, like the SQL editor.
fn other_field() -> egui::Id {
    egui::Id::new("a_field_elsewhere")
}

fn pointer(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}

/// One frame in the app's own order: fire what was queued, read the shortcuts,
/// draw what lies under the box, then the box.
fn step(app: &mut OctaApp, ctx: &egui::Context, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 800.0),
        )),
        events,
        ..Default::default()
    };
    let mut text = String::new();
    let mut out = ctx.run_ui(input, |ui| {
        octa::ui::shortcuts::begin_frame();
        app.handle_shortcuts(ui.ctx());
        ui.add(egui::TextEdit::singleline(&mut text).id(other_field()));
        app.render_command_search(ui.ctx());
    });
    out.textures_delta.clear();
}

fn settle(app: &mut OctaApp, ctx: &egui::Context) {
    for _ in 0..3 {
        step(app, ctx, vec![]);
    }
}

/// Press, release, and the frame a queued command fires in.
fn click(app: &mut OctaApp, ctx: &egui::Context, at: egui::Pos2) {
    step(app, ctx, pointer(at, true));
    step(app, ctx, pointer(at, false));
    settle(app, ctx);
}

/// The box open with `query` typed and laid out.
fn opened(query: &str) -> (OctaApp, egui::Context) {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let ctx = egui::Context::default();
    app.open_command_search(&ctx);
    app.command_search.as_mut().unwrap().query = query.into();
    settle(&mut app, &ctx);
    (app, ctx)
}

fn window_rect(ctx: &egui::Context) -> egui::Rect {
    ctx.memory(|m| m.area_rect(window_id()))
        .expect("the box was drawn")
}

const OUTSIDE: egui::Pos2 = egui::pos2(950.0, 750.0);

/// Every text egui paints in a frame, with where it starts.
fn painted_texts(app: &mut OctaApp, ctx: &egui::Context) -> Vec<(String, egui::Pos2)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos)),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        app.render_command_search(ui.ctx());
    });
    output.textures_delta.clear();
    let mut texts = Vec::new();
    output
        .shapes
        .iter()
        .for_each(|c| walk(&c.shape, &mut texts));
    texts
}

/// A row now fills the width, and a centred label would read badly in a list.
#[test]
fn it_shows_its_title_and_row_text_starts_at_the_left() {
    let (mut app, ctx) = opened("new table");
    let window = window_rect(&ctx);
    let texts = painted_texts(&mut app, &ctx);

    assert!(
        texts.iter().any(|(t, _)| t == "Find a command"),
        "no title in {texts:?}"
    );
    let (_, row) = texts
        .iter()
        .find(|(t, _)| t.starts_with("New table"))
        .expect("the row's text");
    assert!(
        row.x < window.min.x + 40.0,
        "row text at {row:?} in {window:?}"
    );
}

#[test]
fn the_click_that_opens_it_from_the_help_menu_does_not_close_it() {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let ctx = egui::Context::default();
    step(&mut app, &ctx, pointer(OUTSIDE, true));
    app.open_command_search(&ctx);
    step(&mut app, &ctx, pointer(OUTSIDE, false));
    settle(&mut app, &ctx);
    assert!(app.command_search.is_some());
}

/// The box has a close button and can be minimised, so like any other dialog it
/// stays until it is closed.
#[test]
fn a_click_outside_leaves_it_open() {
    let (mut app, ctx) = opened("");
    click(&mut app, &ctx, OUTSIDE);
    assert!(app.command_search.is_some());
}

/// The user's report: rows were only as wide as their words, so a click beside
/// the words hit nothing at all.
#[test]
fn a_click_anywhere_on_a_row_runs_it() {
    let (_, ctx) = opened("new table");
    let window = window_rect(&ctx);
    let ran = (0..160).step_by(8).any(|dy| {
        let (mut app, ctx) = opened("new table");
        // Far to the right of the row's few words.
        click(
            &mut app,
            &ctx,
            egui::pos2(window.max.x - 40.0, window.min.y + dy as f32),
        );
        app.new_table_dialog.is_some()
    });
    assert!(ran);
}

/// With the SQL editor or the search box focused, focus went back to it and
/// `text_edit_focused` then swallowed every command opening a dialog.
#[test]
fn a_picked_command_runs_though_a_text_field_had_focus() {
    let (mut app, ctx) = opened("");
    app.command_search = None;
    step(&mut app, &ctx, vec![]);
    ctx.memory_mut(|m| m.request_focus(other_field()));
    step(&mut app, &ctx, vec![]);

    app.open_command_search(&ctx);
    app.command_search.as_mut().unwrap().query = "open url".into();
    settle(&mut app, &ctx);
    step(&mut app, &ctx, key(egui::Key::Enter));
    settle(&mut app, &ctx);

    assert!(app.command_search.is_none());
    assert!(app.open_url_dialog.is_some());
    assert!(
        ctx.memory(|m| m.has_focus(other_field())),
        "typing can go on where it was"
    );
}

#[test]
fn escape_gives_focus_back_to_the_field_it_came_from() {
    let (mut app, ctx) = opened("");
    app.command_search = None;
    step(&mut app, &ctx, vec![]);
    ctx.memory_mut(|m| m.request_focus(other_field()));
    step(&mut app, &ctx, vec![]);

    app.open_command_search(&ctx);
    settle(&mut app, &ctx);
    assert!(ctx.memory(|m| m.has_focus(field_id())));
    step(&mut app, &ctx, key(egui::Key::Escape));
    settle(&mut app, &ctx);

    assert!(app.command_search.is_none());
    assert!(ctx.memory(|m| m.has_focus(other_field())));
}

#[test]
fn its_title_bar_closes_minimises_and_maximises() {
    let (_, ctx) = opened("");
    let normal = window_rect(&ctx);
    let (mut closed, mut minimised, mut maximised) = (false, false, false);
    // Along the title bar, from the top right corner where the buttons sit.
    for dx in (8..130).step_by(8) {
        let (mut app, ctx) = opened("");
        let at = egui::pos2(normal.max.x - dx as f32, normal.min.y + 27.0);
        click(&mut app, &ctx, at);
        if app.command_search.is_none() {
            closed = true;
        } else {
            let rect = window_rect(&ctx);
            minimised |= rect.height() < normal.height() * 0.5;
            maximised |= rect.width() > normal.width() + 100.0;
        }
    }
    assert!(closed, "no close button");
    assert!(minimised, "no minimise button");
    assert!(maximised, "no maximise button");
}

#[test]
fn it_can_be_resized_by_dragging_its_corner() {
    let (mut app, ctx) = opened("");
    let before = window_rect(&ctx);
    let corner = before.max - egui::vec2(2.0, 2.0);
    let moved = corner + egui::vec2(120.0, 90.0);

    step(&mut app, &ctx, vec![egui::Event::PointerMoved(corner)]);
    step(&mut app, &ctx, pointer(corner, true));
    for t in 1..=6 {
        let at = corner + (moved - corner) * (t as f32 / 6.0);
        step(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    }
    step(&mut app, &ctx, pointer(moved, false));
    settle(&mut app, &ctx);

    let after = window_rect(&ctx);
    assert!(
        after.width() > before.width() + 60.0,
        "{before:?} {after:?}"
    );
    assert!(
        after.height() > before.height() + 40.0,
        "{before:?} {after:?}"
    );
}

#[test]
fn the_keyboard_drives_the_box_while_its_field_has_focus() {
    let (mut app, ctx) = opened("");
    step(&mut app, &ctx, key(egui::Key::ArrowDown));
    assert_eq!(app.command_search.as_ref().unwrap().selected, 1);
    step(&mut app, &ctx, key(egui::Key::ArrowUp));
    assert_eq!(app.command_search.as_ref().unwrap().selected, 0);
    step(&mut app, &ctx, key(egui::Key::Escape));
    assert!(app.command_search.is_none());
}

/// It can stay open now, so it must not eat the table's arrow keys meanwhile.
#[test]
fn keys_stay_with_the_app_once_the_box_lost_focus() {
    let (mut app, ctx) = opened("");
    click(&mut app, &ctx, OUTSIDE);
    assert!(!ctx.memory(|m| m.has_focus(field_id())));

    step(&mut app, &ctx, key(egui::Key::ArrowDown));
    assert_eq!(app.command_search.as_ref().unwrap().selected, 0);
    step(&mut app, &ctx, key(egui::Key::Enter));
    assert!(app.command_search.is_some(), "Enter ran a command");
    step(&mut app, &ctx, key(egui::Key::Escape));
    assert!(app.command_search.is_some(), "Escape closed it");
}

#[test]
fn opening_it_again_brings_it_back_with_what_was_typed() {
    let (mut app, ctx) = opened("new");
    ctx.data_mut(|d| d.insert_temp(size_key(), DialogSize::Minimized));
    click(&mut app, &ctx, OUTSIDE);
    assert!(!ctx.memory(|m| m.has_focus(field_id())));

    app.open_command_search(&ctx);
    settle(&mut app, &ctx);

    assert_eq!(app.command_search.as_ref().unwrap().query, "new");
    assert!(ctx.memory(|m| m.has_focus(field_id())));
    assert!(matches!(
        ctx.data(|d| d.get_temp::<DialogSize>(size_key())),
        Some(DialogSize::Normal)
    ));
}

/// A feature inside a dialog is found by its own name, in the active language
/// and in English, and says which command opens it.
#[test]
fn a_feature_inside_a_dialog_is_listed_under_its_own_name() {
    let (app, _) = opened("");
    for (query, action) in [
        ("seasonality", SA::OpenChart),
        ("chosen places", SA::MultiSearch),
        ("pareto", SA::OpenChart),
        ("working days", SA::OpenTimeCalc),
        ("word pairs", SA::ColumnValueFrequency),
        ("neighbours", SA::OpenOutliers),
        ("abc class", SA::OpenCalculatedColumn),
        ("visit number", SA::OpenCalculatedColumn),
        ("previous row", SA::OpenCalculatedColumn),
        ("currency", SA::OpenReferenceData),
        ("inflation", SA::OpenReferenceData),
        ("postcode", SA::OpenReferenceData),
        ("NUTS", SA::OpenReferenceData),
        ("Kreisschlüssel", SA::OpenReferenceData),
        ("ticked tables", SA::OpenFile),
        ("before the assistant uses", SA::OpenSettings),
        ("change the order", SA::OpenSettings),
        ("copy hidden columns", SA::OpenSettings),
        ("matching rows", SA::SaveTableToDb),
        ("test connection", SA::OpenSettings),
        ("subfolders", SA::Libraries),
        ("objects listed in a cloud folder", SA::OpenSettings),
        ("one source", SA::OpenSettings),
        ("keep a fetched table", SA::OpenSettings),
        ("size limit for fetched tables", SA::OpenSettings),
        ("folder for fetched tables", SA::OpenSettings),
        ("keep fetched tables when octa closes", SA::OpenSettings),
        ("example values", SA::OpenSettings),
        ("questions ask remembers", SA::OpenSettings),
        ("hmac", SA::OpenSettings),
        ("mark problems", SA::OpenSettings),
        ("open as table", SA::CompareSelectedTabs),
        ("excel pivot", SA::OpenPivot),
        ("hugging face", SA::OpenSettings),
        ("text recognition", SA::OpenSettings),
        ("ocr", SA::OpenSettings),
        ("xrechnung", SA::OpenFile),
        ("zugferd", SA::OpenFile),
        ("e-invoice", SA::OpenFile),
        ("custom order", SA::OpenMultiSort),
        ("add as library", SA::Libraries),
        ("several tables", SA::OpenFile),
        ("merged cells", SA::OpenFile),
        ("run on", SA::ToggleSqlPanel),
        ("nosql", SA::ToggleSqlPanel),
        ("mongodb", SA::ToggleSqlPanel),
        ("hide", SA::ToggleDbBrowser),
        ("hide", SA::ToggleCloudBrowser),
        ("hide", SA::ToggleSqlPanel),
        ("also show projects", SA::OpenSettings),
        ("password over plain http", SA::OpenSettings),
        ("view", SA::ToggleDbBrowser),
    ] {
        let rows = app.command_rows(query);
        let row = rows
            .iter()
            .find(|r| r.run == Run::Command(action))
            .unwrap_or_else(|| panic!("{query} finds nothing"));
        assert_eq!(row.place, action.display_name(), "{query}");
    }
}

/// Every database engine is found by its name, as Settings, where its
/// connection is made (the five added 2026-11-30 and the five of 0.23.0
/// among them).
#[test]
fn every_database_engine_is_found_by_name() {
    let (app, _) = opened("");
    for engine in octa::db::DbEngine::ALL {
        let rows = app.command_rows(engine.label());
        let row = rows
            .iter()
            .find(|r| r.run == Run::Command(SA::OpenSettings) && r.name == engine.label())
            .unwrap_or_else(|| panic!("{} finds nothing", engine.label()));
        assert_eq!(row.place, SA::OpenSettings.display_name());
    }
    for query in [
        "cockroach",
        "yugabyte",
        "hana",
        "mongodb",
        "cassandra",
        "elasticsearch",
        "opensearch",
        "dynamodb",
        "cosmos",
        "firestore",
    ] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::OpenSettings)),
            "{query} finds nothing"
        );
    }
}

/// A typo in `INSIDE` would list the raw key as a command name: `t` hands
/// back the key itself when no catalogue has it. (Not "contains a dot": a
/// name like "Open as table..." has dots of its own.)
#[test]
fn every_inside_name_is_a_real_key() {
    for &(key, _) in INSIDE {
        assert_ne!(t(key), key, "{key} does not resolve");
    }
}

/// Typing the name of a feature added on 2026-11-18 finds its command.
#[test]
fn fit_columns_and_tab_colour_are_found_by_name() {
    let (app, _) = opened("");
    for (query, action) in [
        ("fit columns", SA::FitSqlResultColumns),
        ("tab colour", SA::NextTabColour),
        ("clear recent files", SA::ClearRecentFiles),
        ("kev", SA::OpenSettings),
        ("laya", SA::OpenSettings),
    ] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(action)),
            "{query} finds nothing"
        );
    }
}

/// The cell menu's File entries (2026-11-26), found by what they do.
#[test]
fn the_cell_file_entries_are_found_by_name() {
    let (app, _) = opened("");
    for (query, action) in [
        ("open file", SA::OpenCellFile),
        ("file manager", SA::RevealCellFile),
        ("file in new tab", SA::OpenCellFileInTab),
        ("file path", SA::CopyCellFilePath),
    ] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(action)),
            "{query} finds nothing"
        );
    }
}

/// Libraries (2026-11-27), found by its name and by what it is for.
#[test]
fn libraries_are_found_by_name() {
    let (app, _) = opened("");
    for query in ["libraries", "library"] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::Libraries)),
            "{query} finds nothing"
        );
    }
}

/// The SQL panel's Libraries button (2026-11-27) is found by its name.
#[test]
fn the_libraries_button_is_found_by_name() {
    let (app, _) = opened("");
    assert!(
        app.command_rows("libraries")
            .iter()
            .any(|r| r.run == Run::Command(SA::ToggleSqlLibraries)),
        "libraries finds nothing"
    );
}

/// Earlier versions, which on a cloud tab lists the versions its bucket keeps
/// (2026-12-02), is found by its name.
#[test]
fn earlier_versions_are_found_by_name() {
    let (app, _) = opened("");
    for query in ["earlier versions", "versions"] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::OpenFileVersions)),
            "{query} finds nothing"
        );
    }
}

/// Convert units (2026-12-03) is found by its name and by what it converts.
#[test]
fn convert_units_is_found_by_name() {
    let (app, _) = opened("");
    for query in ["convert units", "units"] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::OpenConvertUnits)),
            "{query} finds nothing"
        );
    }
}

/// Pseudonymise and its way back (2026-12-15) are found by their names.
#[test]
fn pseudonymise_and_its_way_back_are_found_by_name() {
    let (app, _) = opened("");
    for (query, action) in [
        ("pseudonymise", SA::OpenPseudonymise),
        ("real values", SA::OpenRestoreValues),
    ] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(action)),
            "{query} finds nothing"
        );
    }
}

/// Show rows behind this number (2026-12-15) is found by its name, and greyed
/// on a table that is no analysis.
#[test]
fn rows_behind_a_number_is_found_by_name() {
    let (app, _) = opened("");
    for query in ["rows behind", "behind this number"] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::ShowRowsBehind)),
            "{query} finds nothing"
        );
    }
    assert!(app.command_unavailable(SA::ShowRowsBehind).is_some());
}

/// The SEPA transfer file (2026-12-03) is found by its name and by what it is.
#[test]
fn sepa_transfer_file_is_found_by_name() {
    let (app, _) = opened("");
    for query in ["sepa", "transfer file"] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::OpenSepa)),
            "{query} finds nothing"
        );
    }
}

/// The 2026-12-04 batch: features inside dialogs, found by their names.
#[test]
fn the_save_formats_batch_is_found_by_name() {
    let (app, _) = opened("");
    for (query, action) in [
        ("merge duplicate", SA::FindDuplicates),
        ("merge each group", SA::OpenFuzzyDuplicates),
        ("character set", SA::SaveFileAs),
        ("fixed width", SA::SaveFileAs),
        ("sheet per value", SA::OpenPartition),
        ("word tables", SA::OpenFile),
        ("writer tables", SA::OpenSettings),
    ] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(action)),
            "{query} finds nothing"
        );
    }
}

/// Database overview is found by its name, and greyed with its reason when
/// no database connection is saved.
#[test]
fn database_overview_is_found_and_greyed_without_a_connection() {
    let (mut app, _) = opened("");
    let rows = app.command_rows("database overview");
    assert!(
        rows.iter()
            .any(|r| r.run == Run::Command(SA::OpenDbOverview)),
        "not found"
    );
    assert_eq!(
        app.command_unavailable(SA::OpenDbOverview),
        Some(t("greyed.need_db_connection"))
    );
    app.settings
        .db_connections
        .push(octa::db::DbConnection::file(
            "a".into(),
            "a",
            octa::db::DbEngine::DuckDb,
            "/nowhere",
            false,
        ));
    assert_eq!(app.command_unavailable(SA::OpenDbOverview), None);
}

#[test]
fn the_personal_data_map_is_found_by_name() {
    let (app, _) = opened("");
    assert!(
        app.command_rows("personal data map")
            .iter()
            .any(|r| r.run == Run::Command(SA::OpenPiiMap)),
        "not listed"
    );
}

/// Typing "time zone" finds Change type, where mixed zones are settled.
#[test]
fn time_zones_find_change_type_and_the_saving_setting() {
    let (app, _) = opened("");
    for action in [SA::OpenRetypeColumn, SA::OpenSettings] {
        assert!(
            app.command_rows("time zone")
                .iter()
                .any(|r| r.run == Run::Command(action)),
            "time zone does not find {action:?}"
        );
    }
}

/// The two switches for dates in two time zones, under Settings > SQL.
#[test]
fn comparing_dates_by_the_moment_is_found_by_name() {
    let (app, _) = opened("");
    for query in ["sql moment", "joins moment"] {
        assert!(
            app.command_rows(query)
                .iter()
                .any(|r| r.run == Run::Command(SA::OpenSettings)),
            "{query}"
        );
    }
}

#[test]
fn the_json_graph_is_found_and_greyed_without_a_document() {
    let (mut app, _) = opened("");
    for query in ["graph", "json graph", "yaml"] {
        let rows = app.command_rows(query);
        assert!(
            rows.iter()
                .any(|r| r.run == Run::Command(SA::OpenJsonGraph)),
            "{query} does not find it"
        );
    }
    assert_eq!(
        app.command_unavailable(SA::OpenJsonGraph),
        Some(t("greyed.view_graph"))
    );
    app.tabs[0].show_documents(serde_json::json!({"a": 1}));
    assert_eq!(app.command_unavailable(SA::OpenJsonGraph), None);
}

/// What the graph does inside its own view is found by the name it shows.
#[test]
fn the_graphs_own_tools_are_found_by_their_names() {
    let (app, _) = opened("");
    for query in [
        "only this branch",
        "hide this branch",
        "zoom to area",
        "reset layout",
    ] {
        let rows = app.command_rows(query);
        assert!(
            rows.iter()
                .any(|r| r.run == Run::Command(SA::OpenJsonGraph)),
            "{query} does not find the graph"
        );
    }
}

/// The My IP address window is found by its name, under Help.
#[test]
fn my_ip_address_is_found_by_name() {
    let (app, _) = opened("");
    for query in ["my ip address", "ip address"] {
        let rows = app.command_rows(query);
        assert!(
            rows.iter()
                .any(|r| r.run == Run::Command(SA::OpenMyAddress)),
            "{query} finds nothing"
        );
    }
}

/// Load into database is found by its name, and says why it cannot run
/// without a cloud file in front or a database that takes writes.
#[test]
fn load_into_database_is_found_and_greyed_with_its_reasons() {
    let (mut app, _) = opened("");
    assert!(
        app.command_rows("load into database")
            .iter()
            .any(|r| r.run == Run::Command(SA::LoadIntoDatabase)),
        "not found"
    );
    assert_eq!(
        app.command_unavailable(SA::LoadIntoDatabase),
        Some(t("dialog.dbl_need_file"))
    );
    app.tabs[0].cloud_origin = Some(crate::app::state::CloudOrigin {
        conn_id: "c".into(),
        key: "a.csv".into(),
    });
    assert_eq!(
        app.command_unavailable(SA::LoadIntoDatabase),
        Some(t("greyed.need_writable_db"))
    );
    app.settings
        .db_connections
        .push(octa::db::DbConnection::file(
            "a".into(),
            "a",
            octa::db::DbEngine::DuckDb,
            "/nowhere",
            true,
        ));
    assert_eq!(app.command_unavailable(SA::LoadIntoDatabase), None);
    assert!(
        app.command_rows("where")
            .iter()
            .any(|r| r.run == Run::Command(SA::OpenDbExport)),
        "the export's Where is not found"
    );
}

/// Type `query` and press Enter, as a person does.
fn run_first(app: &mut OctaApp, ctx: &egui::Context, query: &str) {
    app.command_search = None;
    app.open_command_search(ctx);
    app.command_search.as_mut().unwrap().query = query.into();
    settle(app, ctx);
    step(app, ctx, key(egui::Key::Enter));
    assert!(app.command_search.is_none(), "{query} did not run");
    settle(app, ctx);
}

/// Two columns `b` and `a`, three rows, the cursor on row 2 of `a`.
fn with_table() -> (OctaApp, egui::Context) {
    use octa::data::{CellValue, ColumnInfo, DataTable};
    let (mut app, ctx) = opened("");
    let column = |name: &str, data_type: &str| ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
    };
    let tab = &mut app.tabs[0];
    tab.table = DataTable {
        columns: vec![column("b", "Int64"), column("a", "Utf8")],
        rows: [(3, "y"), (1, "x"), (2, "z")]
            .map(|(n, s)| vec![CellValue::Int(n), CellValue::String(s.into())])
            .into(),
        ..DataTable::empty()
    };
    tab.filtered_rows = vec![0, 1, 2];
    tab.table_state.selected_cell = Some((1, 1));
    (app, ctx)
}

fn column_names(app: &OctaApp) -> Vec<&str> {
    let columns = &app.tabs[0].table.columns;
    columns.iter().map(|c| c.name.as_str()).collect()
}

fn first_column(app: &OctaApp) -> Vec<String> {
    let table = &app.tabs[0].table;
    (0..table.row_count())
        .map(|r| table.get(r, 0).unwrap().to_string())
        .collect()
}

/// The menu entries that became commands of their own do what their menu
/// entry does.
#[test]
fn a_menu_entry_run_by_name_changes_the_table() {
    let (mut app, ctx) = with_table();
    run_first(&mut app, &ctx, "move row up");
    assert_eq!(first_column(&app), ["1", "3", "2"]);
    run_first(&mut app, &ctx, "move row down");
    assert_eq!(first_column(&app), ["3", "1", "2"]);
    run_first(&mut app, &ctx, "sort rows a -> z");
    assert_eq!(first_column(&app), ["1", "3", "2"], "by column a");
    run_first(&mut app, &ctx, "sort rows z -> a");
    assert_eq!(first_column(&app), ["2", "3", "1"]);
    run_first(&mut app, &ctx, "move column left");
    assert_eq!(column_names(&app), ["a", "b"]);
    run_first(&mut app, &ctx, "move column right");
    assert_eq!(column_names(&app), ["b", "a"]);
    run_first(&mut app, &ctx, "sort columns a -> z");
    assert_eq!(column_names(&app), ["a", "b"]);
    run_first(&mut app, &ctx, "sort columns z -> a");
    assert_eq!(column_names(&app), ["b", "a"]);
    // A tick box: off, the names become a row, and on again.
    run_first(&mut app, &ctx, "first row is header");
    assert_eq!(first_column(&app), ["b", "2", "3", "1"]);
    // The central panel's work, which this frame does not draw.
    app.tabs[0].filtered_rows = (0..4).collect();
    run_first(&mut app, &ctx, "first row is header");
    assert_eq!(column_names(&app), ["b", "a"]);
    assert_eq!(app.tabs[0].table.row_count(), 3);
}

#[test]
fn a_menu_entry_run_by_name_clears_marks_hidden_columns_and_edits() {
    use octa::data::{CellValue, MarkColor, MarkKey};
    let (mut app, ctx) = with_table();
    for cell in [(0, 0), (1, 1), (2, 0)] {
        let key = MarkKey::Cell(cell.0, cell.1);
        app.tabs[0].table.set_mark(key, MarkColor::Red);
    }
    run_first(&mut app, &ctx, "clear mark");
    assert_eq!(app.tabs[0].table.marks.len(), 2, "the selected cell's mark");
    run_first(&mut app, &ctx, "clear all marks");
    assert!(app.tabs[0].table.marks.is_empty());

    app.tabs[0].hidden_columns.insert(0);
    run_first(&mut app, &ctx, "show hidden columns");
    assert!(app.tabs[0].hidden_columns.is_empty());

    app.tabs[0].table.set(0, 0, CellValue::Int(99));
    run_first(&mut app, &ctx, "discard all edits");
    assert_eq!(first_column(&app), ["3", "1", "2"]);
}

#[test]
fn a_menu_entry_run_by_name_opens_its_window() {
    use octa::ui::toolbar::ParseScope;
    let (mut app, ctx) = with_table();
    run_first(&mut app, &ctx, "insert column");
    assert!(app.tabs[0].show_add_column_dialog);
    run_first(&mut app, &ctx, "delete columns");
    assert!(app.tabs[0].show_delete_columns_dialog);
    run_first(&mut app, &ctx, "fix duplicate names");
    assert!(app.rename_columns_state.as_ref().unwrap().fix_duplicates);
    run_first(&mut app, &ctx, "about");
    assert!(app.show_about_dialog);
    for (query, scope) in [
        ("parse in new tab cell", ParseScope::Cell { row: 1, col: 1 }),
        ("parse in new tab row", ParseScope::Row { row: 1 }),
        ("parse in new tab column", ParseScope::Column { col: 1 }),
        ("parse in new tab whole table", ParseScope::Table),
    ] {
        run_first(&mut app, &ctx, query);
        let modal = app.pending_parse_modal.take().expect(query);
        assert_eq!(modal.scope, scope, "{query}");
    }
}

/// Every view by its name, on a tab that has them all.
#[test]
fn every_view_opens_by_its_name() {
    let (mut app, ctx) = with_table();
    let tab = &mut app.tabs[0];
    tab.raw_content = Some("text".into());
    tab.json_value = Some(serde_json::json!({"a": 1}));
    tab.yaml_value = tab.json_value.clone();
    tab.epub_chapters_md = vec!["chapter".into()];
    tab.table.columns[0].data_type = "Date".into();
    for (query, format, mode) in [
        ("record view", "CSV", ViewMode::Record),
        ("table view", "CSV", ViewMode::Table),
        ("raw text", "CSV", ViewMode::Raw),
        ("epub reader", "CSV", ViewMode::EpubReader),
        ("timeline", "CSV", ViewMode::Timeline),
        ("json tree", "CSV", ViewMode::JsonTree),
        ("yaml tree", "CSV", ViewMode::YamlTree),
        ("map view", "GeoJSON", ViewMode::Map),
        ("markdown view", "Markdown", ViewMode::Markdown),
        ("notebook view", "Jupyter Notebook", ViewMode::Notebook),
    ] {
        app.tabs[0].table.format_name = Some(format.into());
        run_first(&mut app, &ctx, query);
        assert_eq!(app.tabs[0].view_mode, mode, "{query}");
    }
}

/// A chart tab is its chart, and nothing in the View menu leads back to it.
#[test]
fn a_chart_tab_stays_a_chart() {
    let (mut app, _) = with_table();
    app.tabs[0].is_chart_tab = true;
    app.tabs[0].view_mode = ViewMode::Chart;
    assert_eq!(
        app.command_unavailable(SA::ViewTable),
        Some(t("greyed.view_table_chart"))
    );
}

/// Open as, Reopen as and its character sets list every choice of their own.
#[test]
fn a_choice_of_a_submenu_is_found_and_run_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lies.csv");
    std::fs::write(&path, b"{\"name\": \"M\xfcller\"}\n").unwrap();
    let (mut app, ctx) = with_table();
    let row = |app: &OctaApp, query: &str| {
        let row = app.command_rows(query).remove(0);
        (row.run, row.name, row.place, row.why)
    };
    assert_eq!(
        row(&app, "open as csv"),
        (
            Run::OpenAs("CSV"),
            "Open as: CSV".into(),
            "File".into(),
            None
        )
    );
    assert_eq!(
        row(&app, "reopen as text").3,
        Some(t("greyed.need_file")),
        "nothing to read again"
    );
    app.tabs[0].table.source_path = Some(path.to_string_lossy().into_owned());
    app.tabs[0].table.format_name = Some("CSV".into());
    run_first(&mut app, &ctx, "reopen as plain text");
    assert_eq!(app.tabs[0].table.format_name.as_deref(), Some("Text"));
    run_first(&mut app, &ctx, "character set windows 1257");
    assert_eq!(app.tabs[0].table.source_charset, Some("windows-1257"));
}

/// A key bound to such a command works like any other: not while text is
/// being typed, and not where the menu greys the entry.
#[test]
fn a_key_bound_to_a_menu_entry_keeps_to_the_menus_rules() {
    use octa::ui::shortcuts::KeyCombo;
    let (mut app, ctx) = with_table();
    app.command_search = None;
    let f7 = KeyCombo::plain(egui::Key::F7);
    app.settings.shortcuts.set(SA::MoveColumnLeft, f7);
    settle(&mut app, &ctx);

    ctx.memory_mut(|m| m.request_focus(other_field()));
    settle(&mut app, &ctx);
    step(&mut app, &ctx, key(egui::Key::F7));
    assert_eq!(column_names(&app), ["b", "a"], "a text field had the focus");

    ctx.memory_mut(|m| m.surrender_focus(other_field()));
    settle(&mut app, &ctx);
    app.readonly_mode = true;
    step(&mut app, &ctx, key(egui::Key::F7));
    assert_eq!(column_names(&app), ["b", "a"], "read-only");

    app.readonly_mode = false;
    step(&mut app, &ctx, key(egui::Key::F7));
    assert_eq!(column_names(&app), ["a", "b"]);
}
