use super::*;
use octa::data::recipe::RecipeStep;

/// The dialog must not offer Apply on a table whose preview says nothing
/// converts: that is a user error worth stopping, not a silent no-op.
#[test]
fn apply_is_offered_only_when_something_converts() {
    assert!(!apply_enabled(0, false), "nothing converts");
    assert!(apply_enabled(3, false), "some convert");
    assert!(!apply_enabled(3, true), "read-only mode always refuses");
}

/// Every target must have a locale key, or a chooser entry renders as its
/// own key name. `TargetType::ALL` is the chooser's source of truth, so
/// walking it is what catches a variant added without a label.
#[test]
fn every_target_has_a_label_key() {
    for &target in TargetType::ALL {
        let key = target.i18n_key();
        assert!(
            key.starts_with("retype.type_"),
            "{target:?} has no label key"
        );
    }
}

use octa::data::retype::ZonelessAs;
use octa::data::{CellValue, ColumnInfo, DataTable};

fn app_with(columns: &[(&str, &[&str])]) -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let rows = columns[0].1.len();
    app.tabs[app.active_tab].table = DataTable {
        columns: columns
            .iter()
            .map(|(name, _)| ColumnInfo {
                name: (*name).into(),
                data_type: "Utf8".into(),
            })
            .collect(),
        rows: (0..rows)
            .map(|r| {
                columns
                    .iter()
                    .map(|(_, v)| CellValue::String(v[r].into()))
                    .collect()
            })
            .collect(),
        ..DataTable::empty()
    };
    app
}

fn taxi() -> OctaApp {
    app_with(&[
        (
            "pickup",
            &["2020-07-01 07:35:48 UTC", "2020-07-02 08:59:31 UTC"],
        ),
        (
            "dropoff",
            &["2020-07-01 07:55:37 UTC", "2020-07-02 08:59:46 UTC"],
        ),
        ("flag", &["N", "Y"]),
    ])
}

/// Every column these tests convert carries UTC, or mixes zones and becomes UTC.
const DATETIME: &str = r#"Timestamp(Microsecond, Some("UTC"))"#;

/// The user's report: several columns selected, Change type, and only the
/// last one changed. Every column converts, as one undo step.
#[test]
fn several_columns_convert_together_and_undo_together() {
    let mut app = taxi();
    app.retype_or_prompt(vec![0, 1], TargetType::DateTime);
    assert!(
        app.retype_dialog.is_none(),
        "everything converts, no dialog"
    );
    let types = |app: &OctaApp| -> Vec<String> {
        app.tabs[app.active_tab]
            .table
            .columns
            .iter()
            .map(|c| c.data_type.clone())
            .collect()
    };
    assert_eq!(types(&app), [DATETIME, DATETIME, "Utf8"]);
    assert_eq!(app.tabs[app.active_tab].recipe.len(), 2);

    app.do_undo();
    assert_eq!(
        types(&app),
        ["Utf8", "Utf8", "Utf8"],
        "one Ctrl+Z, both back"
    );
    assert!(app.tabs[app.active_tab].recipe.is_empty());
    app.do_redo();
    assert_eq!(types(&app), [DATETIME, DATETIME, "Utf8"]);
    assert_eq!(
        app.tabs[app.active_tab].recipe.len(),
        2,
        "a redo brings back every step of the fold"
    );
}

/// A column that will not convert raises the dialog on all of them, and
/// converting leaves that column alone and says so.
#[test]
fn a_column_that_will_not_convert_is_named_and_left_alone() {
    let mut app = taxi();
    app.retype_or_prompt(vec![0, 2], TargetType::DateTime);
    let st = app.retype_dialog.as_ref().expect("the flag column fails");
    assert_eq!(st.cols, [0, 2]);

    let left = app.run_retype_with(&[0, 2], TargetType::DateTime, true, ZoneOptions::default());
    assert_eq!(left, [(2, LeftAlone::NothingConverts)]);
    let table = &app.tabs[app.active_tab].table;
    assert_eq!(table.columns[0].data_type, DATETIME);
    assert_eq!(table.columns[2].data_type, "Utf8", "untouched");
    assert_eq!(table.rows[0][2], CellValue::String("N".into()));

    let names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
    let message = left_alone_message(&names, &left);
    assert!(message.contains("flag"), "{message}");
}

#[test]
fn strict_refuses_a_partly_convertible_column_and_says_how_to_go_on() {
    let mut app = app_with(&[("amount", &["12", "n/a", "7"]), ("count", &["1", "2", "3"])]);
    let left = app.run_retype_with(&[0, 1], TargetType::Integer, true, ZoneOptions::default());
    assert_eq!(left, [(0, LeftAlone::Refused(1))]);
    assert_eq!(app.tabs[app.active_tab].table.columns[1].data_type, "Int64");

    let message = left_alone_message(&["amount".into(), "count".into()], &left);
    assert_eq!(message.lines().count(), 2, "{message}");
    assert!(
        message.contains("amount") && message.contains('1'),
        "{message}"
    );
}

#[test]
fn left_alone_follows_the_preview() {
    let p = |convertible, failed| RetypePreview {
        total: convertible + failed,
        convertible,
        failed,
        failures: Vec::new(),
        ..Default::default()
    };
    assert_eq!(left_alone(&p(3, 0), true), None);
    assert_eq!(
        left_alone(&p(0, 0), true),
        None,
        "blanks only, nothing to refuse"
    );
    assert_eq!(
        left_alone(&p(0, 2), false),
        Some(LeftAlone::NothingConverts)
    );
    assert_eq!(left_alone(&p(3, 2), true), Some(LeftAlone::Refused(2)));
    assert_eq!(
        left_alone(&p(3, 2), false),
        None,
        "mixed keeps the rest as text"
    );
}

/// One frame drawn by `draw`; every text it painted, with its rect.
fn painted(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    draw: impl FnMut(&mut egui::Ui),
) -> Vec<(String, egui::Rect)> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 700.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, draw);
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

/// One frame of the central panel.
fn frame(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    painted(ctx, events, |ui| app.render_central_panel(ui))
}

/// One frame of the Change type dialog.
fn dialog(
    ctx: &egui::Context,
    app: &mut OctaApp,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    painted(ctx, events, |ui| render_retype_dialog(app, ui.ctx()))
}

/// A left click at `pos` in the dialog, then a frame for it to settle.
fn click_dialog(
    ctx: &egui::Context,
    app: &mut OctaApp,
    pos: egui::Pos2,
) -> Vec<(String, egui::Rect)> {
    let left = egui::PointerButton::Primary;
    dialog(ctx, app, vec![egui::Event::PointerMoved(pos)]);
    dialog(ctx, app, vec![press(left, pos, true)]);
    dialog(ctx, app, vec![press(left, pos, false)]);
    dialog(ctx, app, vec![])
}

fn at(texts: &[(String, egui::Rect)], text: &str) -> egui::Pos2 {
    texts
        .iter()
        .find(|(s, _)| s == text)
        .unwrap_or_else(|| panic!("{text} not painted: {texts:?}"))
        .1
        .center()
}

fn press(button: egui::PointerButton, pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Default::default(),
    }
}

/// The report itself, through the real header menu: two columns selected,
/// right-click one of their headers, Change type, Date and time. Both
/// columns change, not just the one under the pointer.
#[test]
fn the_header_menu_changes_every_selected_column() {
    let ctx = egui::Context::default();
    let mut app = taxi();
    let texts = frame(&ctx, &mut app, vec![]);
    app.tabs[app.active_tab].table_state.selected_cols = [0, 1].into_iter().collect();
    let header = at(&texts, "dropoff");
    let right = egui::PointerButton::Secondary;
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(header)]);
    frame(&ctx, &mut app, vec![press(right, header, true)]);
    frame(&ctx, &mut app, vec![press(right, header, false)]);
    let texts = frame(&ctx, &mut app, vec![]);

    let change = at(&texts, &octa::i18n::t("retype.menu"));
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(change)]);
    let texts = frame(&ctx, &mut app, vec![]);
    let datetime = at(&texts, &octa::i18n::t("retype.type_datetime"));
    let left = egui::PointerButton::Primary;
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(datetime)]);
    frame(&ctx, &mut app, vec![press(left, datetime, true)]);
    frame(&ctx, &mut app, vec![press(left, datetime, false)]);
    frame(&ctx, &mut app, vec![]);

    let table = &app.tabs[app.active_tab].table;
    assert_eq!(table.columns[0].data_type, DATETIME, "pickup");
    assert_eq!(table.columns[1].data_type, DATETIME, "dropoff");
    assert_eq!(table.columns[2].data_type, "Utf8", "flag was not selected");
}

/// A column that names a zone is a date and time already: the header's
/// Change type submenu ticks Date and time on it, as on a zone-less one.
#[test]
fn the_header_menu_ticks_date_and_time_on_a_zoned_column() {
    let ctx = egui::Context::default();
    let mut app = taxi();
    app.retype_or_prompt(vec![0], TargetType::DateTime);
    assert_eq!(
        app.tabs[app.active_tab].table.columns[0].data_type,
        DATETIME
    );
    let texts = frame(&ctx, &mut app, vec![]);
    let header = at(&texts, "pickup");
    let right = egui::PointerButton::Secondary;
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(header)]);
    frame(&ctx, &mut app, vec![press(right, header, true)]);
    frame(&ctx, &mut app, vec![press(right, header, false)]);
    let texts = frame(&ctx, &mut app, vec![]);
    let change = at(&texts, &octa::i18n::t("retype.menu"));
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(change)]);
    let texts = frame(&ctx, &mut app, vec![]);
    at(
        &texts,
        &format!(
            "{} {}",
            octa::i18n::t("retype.type_datetime"),
            octa::i18n::t("retype.current_marker")
        ),
    );
}

/// The header route converts on the spot only when no column mixes zones:
/// a mixed one opens the dialog with the type already chosen.
#[test]
fn a_column_mixing_zones_opens_the_dialog_instead_of_converting() {
    let mut app = app_with(&[(
        "t",
        &["2020-07-01 07:35:48 UTC", "2020-07-01 09:35:48 +02:00"],
    )]);
    app.retype_or_prompt(vec![0], TargetType::DateTime);
    assert_eq!(app.tabs[app.active_tab].table.columns[0].data_type, "Utf8");
    let st = app.retype_dialog.as_ref().expect("the dialog opens");
    assert_eq!(
        (st.cols.clone(), st.target()),
        (vec![0], TargetType::DateTime)
    );

    let mut app = taxi();
    app.retype_or_prompt(vec![0], TargetType::DateTime);
    assert!(app.retype_dialog.is_none(), "one zone converts on the spot");
    assert_eq!(
        app.tabs[app.active_tab].table.columns[0].data_type,
        DATETIME
    );
}

/// Through real clicks: the dialog names the zones, Read as UTC changes the
/// counts before anything converts, and the ticked zone column appears.
#[test]
fn reading_zoneless_values_as_utc_and_keeping_zones_converts_everything() {
    let ctx = egui::Context::default();
    let mut app = app_with(&[(
        "t",
        &[
            "2020-07-01 07:35:48 UTC",
            "2020-07-01 09:35:48",
            "2020-07-01 09:35:48 +02:00",
        ],
    )]);
    app.retype_or_prompt(vec![0], TargetType::DateTime);
    dialog(&ctx, &mut app, vec![]);
    let texts = dialog(&ctx, &mut app, vec![]);
    let summary = |ok: &str, bad: &str| {
        t("retype.summary")
            .replace("{ok}", ok)
            .replace("{total}", "3")
            .replace("{bad}", bad)
    };
    at(&texts, &summary("2", "1"));
    at(
        &texts,
        &t("retype.zones_mixed").replace(
            "{zones}",
            &format!("+02:00 1, UTC 1, {} 1", t("retype.no_zone")),
        ),
    );

    let texts = click_dialog(&ctx, &mut app, at(&texts, &t("retype.zoneless_text")));
    let texts = click_dialog(&ctx, &mut app, at(&texts, &t("retype.zoneless_utc")));
    at(&texts, &summary("3", "0"));
    let texts = click_dialog(&ctx, &mut app, at(&texts, &t("retype.keep_zone")));
    click_dialog(&ctx, &mut app, at(&texts, &t("retype.apply")));

    assert!(
        app.retype_dialog.is_none(),
        "everything converted, the dialog closed"
    );
    let table = &app.tabs[app.active_tab].table;
    assert_eq!(table.columns[0].data_type, DATETIME);
    assert_eq!(table.columns[1].name, "t_zone");
}

/// The dialog names the type each column will get, zone included, and it
/// follows the choice for values without a zone.
#[test]
fn the_dialog_names_the_zone_the_column_will_get() {
    let ctx = egui::Context::default();
    let mut app = app_with(&[("t", &["2020-07-01 09:35:48 +02:00", "2020-07-01 09:35:48"])]);
    app.retype_or_prompt(vec![0], TargetType::DateTime);
    dialog(&ctx, &mut app, vec![]);
    let texts = dialog(&ctx, &mut app, vec![]);
    at(&texts, "Utf8 -> Timestamp(+02:00)");

    let texts = click_dialog(&ctx, &mut app, at(&texts, &t("retype.zoneless_text")));
    let texts = click_dialog(&ctx, &mut app, at(&texts, &t("retype.zoneless_utc")));
    at(&texts, "Utf8 -> Timestamp(UTC)");
}

/// With nothing mixed the choices are greyed: a click changes nothing.
#[test]
fn the_zone_choices_are_greyed_while_no_column_mixes_zones() {
    let ctx = egui::Context::default();
    let mut app = taxi();
    app.retype_dialog = Some(RetypeState::new(vec![0], TargetType::DateTime));
    dialog(&ctx, &mut app, vec![]);
    let texts = dialog(&ctx, &mut app, vec![]);
    click_dialog(&ctx, &mut app, at(&texts, &t("retype.keep_zone")));
    assert!(!app.retype_dialog.as_ref().unwrap().zones.keep_zone);
}

/// Zone columns land right after each converted column, the later column's
/// index shifting with the first insert, and one Ctrl+Z takes it all back.
#[test]
fn zone_columns_land_beside_each_column_and_undo_together() {
    let both = ["2020-07-01 07:35:48 UTC", "2020-07-01 09:35:48 +02:00"];
    let mut app = app_with(&[("a", &both), ("b", &both)]);
    let left = app.run_retype_with(
        &[0, 1],
        TargetType::DateTime,
        true,
        ZoneOptions {
            zoneless: ZonelessAs::Text,
            keep_zone: true,
        },
    );
    assert!(left.is_empty(), "{left:?}");
    let names: Vec<String> = app.tabs[app.active_tab]
        .table
        .columns
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, ["a", "a_zone", "b", "b_zone"]);
    app.do_undo();
    assert_eq!(app.tabs[app.active_tab].table.col_count(), 2);
}

/// Columns ticked out of order still convert the ones that were ticked: the
/// zone column of the later pick must not shift the earlier one.
#[test]
fn columns_ticked_out_of_order_convert_the_right_ones() {
    let both = ["2020-07-01 07:35:48 UTC", "2020-07-01 09:35:48 +02:00"];
    let mut app = app_with(&[("a", &both), ("b", &both)]);
    let left = app.run_retype_with(
        &[1, 0],
        TargetType::DateTime,
        true,
        ZoneOptions {
            zoneless: ZonelessAs::Text,
            keep_zone: true,
        },
    );
    assert!(left.is_empty(), "{left:?}");
    let cols = &app.tabs[app.active_tab].table.columns;
    let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "a_zone", "b", "b_zone"]);
    assert_eq!(cols[0].data_type, DATETIME);
    assert_eq!(cols[2].data_type, DATETIME);
}

/// The banner's Change type... opens the dialog on exactly the named
/// columns with Date and time chosen, and its line goes.
#[test]
fn the_banner_opens_change_type_on_the_mixed_columns() {
    let ctx = egui::Context::default();
    let mut app = taxi();
    let mix = octa::data::date_infer::zone_mix(
        ["2020-07-01 07:55:37 UTC", "2020-07-01 07:55:37"],
        octa::data::date_infer::DateTimeLayout::YmdDashSpace,
    );
    app.pending_date_parse_warning = Some(crate::app::state::DateParseWarning {
        tab_idx: app.active_tab,
        entries: Vec::new(),
        zones: vec![crate::app::state::ZoneColumn {
            col: 1,
            column_name: "dropoff".into(),
            mix,
        }],
    });
    let texts = frame(&ctx, &mut app, vec![]);
    let button = at(&texts, &t("retype.menu_entry"));
    let left = egui::PointerButton::Primary;
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(button)]);
    frame(&ctx, &mut app, vec![press(left, button, true)]);
    frame(&ctx, &mut app, vec![press(left, button, false)]);
    let st = app.retype_dialog.as_ref().expect("the dialog opens");
    assert_eq!(
        (st.cols.clone(), st.target()),
        (vec![1], TargetType::DateTime)
    );
    assert!(app.pending_date_parse_warning.is_none());
}

/// Zone options left over in the dialog are recorded only for a column that
/// mixes zones; a plain one gets a plain step.
#[test]
fn a_recipe_step_keeps_zone_options_only_for_a_mixed_column() {
    let mut app = taxi();
    let opts = ZoneOptions {
        zoneless: ZonelessAs::Utc,
        keep_zone: true,
    };
    app.run_retype_with(&[0], TargetType::DateTime, false, opts);
    let RecipeStep::ChangeType(step) = &app.tabs[app.active_tab].recipe[0].step else {
        panic!("expected a change type step");
    };
    assert!(step.zoneless.is_none() && !step.keep_zone, "{step:?}");
}

/// Two columns may share a name: the banner opens the one it found mixed,
/// not the first of that name.
#[test]
fn the_banner_opens_the_mixed_column_when_two_share_its_name() {
    let mut app = taxi();
    app.tabs[app.active_tab].table.columns[0].name = "dropoff".into();
    app.open_retype_on_zone_columns(&[(1, "dropoff".into())]);
    assert_eq!(app.retype_dialog.as_ref().expect("opens").cols, vec![1]);
    // A column moved since: found by name, each column once.
    app.open_retype_on_zone_columns(&[(7, "dropoff".into()), (8, "dropoff".into())]);
    assert_eq!(app.retype_dialog.as_ref().expect("opens").cols, vec![0, 1]);
}

/// The status line says column for one added zone column, columns for more.
#[test]
fn the_status_line_counts_the_zone_columns() {
    let opts = ZoneOptions {
        zoneless: ZonelessAs::Text,
        keep_zone: true,
    };
    let mut one = mixed_pair();
    one.run_retype_with(&[0], TargetType::DateTime, true, opts);
    let said = one
        .status_message
        .as_ref()
        .expect("a status line")
        .0
        .clone();
    let singular = t("retype.zone_column_added").replace("{column}", "a_zone");
    assert!(said.ends_with(&singular), "{said}");
    let mut two = mixed_pair();
    two.run_retype_with(&[0, 1], TargetType::DateTime, true, opts);
    let said = two
        .status_message
        .as_ref()
        .expect("a status line")
        .0
        .clone();
    let plural = t("retype.zone_columns_added").replace("{columns}", "a_zone, b_zone");
    assert!(said.ends_with(&plural), "{said}");
}

fn mixed_pair() -> OctaApp {
    let both = ["2020-07-01 07:35:48 UTC", "2020-07-01 09:35:48 +02:00"];
    app_with(&[("a", &both), ("b", &both)])
}

/// The user's rule: a text column becomes a number column on the spot, but a
/// value with a leading zero is an error, said at once and before anything
/// is converted, while the other columns still go through.
#[test]
fn a_leading_zero_is_an_error_and_the_column_stays_text() {
    let ctx = egui::Context::default();
    let mut app = app_with(&[("amount", &["12", "7"]), ("zip", &["10115", "01067"])]);
    let types = |app: &OctaApp| -> Vec<String> {
        let table = &app.tabs[app.active_tab].table;
        table.columns.iter().map(|c| c.data_type.clone()).collect()
    };
    app.retype_or_prompt(vec![0], TargetType::Integer);
    assert!(app.retype_dialog.is_none(), "every value converts");
    assert_eq!(types(&app), ["Int64", "Utf8"]);
    app.do_undo();

    app.retype_or_prompt(vec![1], TargetType::Integer);
    let why = octa::i18n::t("retype.leading_zero_column")
        .replace("{column}", "zip")
        .replace("{value}", "01067")
        .replace("{row}", "2");
    dialog(&ctx, &mut app, vec![]);
    let texts = dialog(&ctx, &mut app, vec![]);
    at(&texts, &why);
    let convert = at(&texts, &octa::i18n::t("retype.apply"));
    click_dialog(&ctx, &mut app, convert);
    assert_eq!(types(&app), ["Utf8", "Utf8"]);

    // With a column that converts beside it, that one goes through and the
    // dialog stays on the other, still saying why.
    app.retype_dialog = Some(RetypeState::new(vec![0, 1], TargetType::Integer));
    dialog(&ctx, &mut app, vec![]);
    let texts = dialog(&ctx, &mut app, vec![]);
    at(&texts, &why);
    let convert = at(&texts, &octa::i18n::t("retype.apply"));
    let texts = click_dialog(&ctx, &mut app, convert);
    assert_eq!(types(&app), ["Int64", "Utf8"]);
    assert_eq!(app.retype_dialog.as_ref().expect("stays open").cols, [1]);
    at(&texts, &why);

    // Another type settles it, and the message goes with the problem.
    let text = TargetType::ALL.iter().position(|&t| t == TargetType::Text);
    app.retype_dialog.as_mut().unwrap().target_idx = text.unwrap();
    let texts = dialog(&ctx, &mut app, vec![]);
    assert!(!texts.iter().any(|(s, _)| *s == why), "{texts:?}");
}
