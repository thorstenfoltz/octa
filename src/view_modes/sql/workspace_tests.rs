use super::*;

fn library(name: &str, state: LibraryRowState, tree: LibraryTree) -> LibraryRow {
    LibraryRow {
        id: format!("id-{name}"),
        hidden: false,
        name: name.into(),
        kind: "folder",
        source: "/data/raw".into(),
        write_as: Some(format!("{name}.<table>")),
        state,
        tree,
    }
}

/// Every text one frame of the workspace list painted, and the action it
/// returned for `events`.
fn frame(
    tab: &mut TabState,
    libraries: &[LibraryRow],
    events: Vec<egui::Event>,
) -> (Vec<String>, SqlAction) {
    let ctx = egui::Context::default();
    let mut action = SqlAction::default();
    let mut texts = Vec::new();
    for events in [Vec::new(), events] {
        action = SqlAction::default();
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let data = WorkspaceData {
                tables: &[],
                libraries,
            };
            render_workspace_list(ui, tab, &data, None, &mut action);
        });
        out.textures_delta.clear();
        texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
    }
    (texts, action)
}

/// A library's row says what it is and whether it was used; a failure shows
/// its reason; an opened library with no known tables says when they show.
#[test]
fn library_rows_show_state_error_and_when_tables_come() {
    let mut tab = TabState::new(octa::data::SearchMode::default());
    tab.sql_workspace_tree_expanded.insert("lib:sales".into());
    let libs = [
        library("raw", LibraryRowState::NotUsed, LibraryTree::AfterQuery),
        library(
            "sales",
            LibraryRowState::Error("no route to host".into()),
            LibraryTree::AfterQuery,
        ),
    ];
    let (texts, _) = frame(&mut tab, &libs, vec![]);
    let all = texts.join("\n");
    assert!(all.contains("raw.<table>"), "{all}");
    assert!(
        all.contains(&octa::i18n::t("library.state_unused")),
        "{all}"
    );
    assert!(all.contains("no route to host"), "{all}");
    assert!(
        all.contains(&octa::i18n::t("library.tables_after_query")),
        "{all}"
    );
}

/// **+ New library...** asks for the Settings form, a fetched table's
/// Refresh names it.
#[test]
fn new_library_and_refresh_are_asked_for() {
    let mut tab = TabState::new(octa::data::SearchMode::default());
    tab.sql_workspace_tree_expanded.insert("lib:raw".into());
    let libs = [library(
        "raw",
        LibraryRowState::Ready,
        LibraryTree::Tables(vec![LibraryTableRow {
            parts: vec!["raw".into(), "orders".into()],
            fetched_secs_ago: Some(90),
        }]),
    )];
    let ctx = egui::Context::default();
    let find = |label: &str| -> egui::Pos2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut tab = TabState::new(octa::data::SearchMode::default());
        tab.sql_workspace_tree_expanded.insert("lib:raw".into());
        let mut out = ctx.run_ui(input, |ui| {
            let data = WorkspaceData {
                tables: &[],
                libraries: &libs,
            };
            render_workspace_list(ui, &mut tab, &data, None, &mut SqlAction::default());
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} not painted"))
    };
    let click = |pos: egui::Pos2| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ]
    };
    let (texts, action) = frame(
        &mut tab,
        &libs,
        click(find(&octa::i18n::t("library.new_button"))),
    );
    assert!(action.new_library, "{texts:?}");
    let (_, action) = frame(&mut tab, &libs, click(find(&octa::i18n::t("sql.refresh"))));
    assert_eq!(
        action.refresh_library_table,
        Some(("raw".to_string(), "raw.orders".to_string()))
    );
}

/// A whole database shows its schemas; clicking one asks to open it, and an
/// opened one shows its tables by name.
#[test]
fn a_database_library_shows_schemas_and_opens_one() {
    let mut tab = TabState::new(octa::data::SearchMode::default());
    tab.sql_workspace_tree_expanded.insert("lib:shop".into());
    let libs = [library(
        "shop",
        LibraryRowState::NotUsed,
        LibraryTree::Schemas(vec![
            LibrarySchemaRow {
                name: "main".into(),
                key: "lib:shop\u{1f}main".into(),
                open: true,
                tables: LibraryTree::Tables(vec![LibraryTableRow {
                    parts: vec!["shop".into(), "main".into(), "items".into()],
                    fetched_secs_ago: None,
                }]),
            },
            LibrarySchemaRow {
                name: "sales".into(),
                key: "lib:shop\u{1f}sales".into(),
                open: false,
                tables: LibraryTree::Loading,
            },
        ]),
    )];
    let (texts, _) = frame(&mut tab, &libs, vec![]);
    for want in ["main", "items", "sales"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    let pos = {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut t2 = TabState::new(octa::data::SearchMode::default());
        t2.sql_workspace_tree_expanded.insert("lib:shop".into());
        let mut out = ctx.run_ui(input, |ui| {
            let data = WorkspaceData {
                tables: &[],
                libraries: &libs,
            };
            render_workspace_list(ui, &mut t2, &data, None, &mut SqlAction::default());
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "sales" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .expect("sales painted")
    };
    let click = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        },
    ];
    let (_, action) = frame(&mut tab, &libs, click);
    assert_eq!(
        action.toggle_tree_key.as_deref(),
        Some("lib:shop\u{1f}sales")
    );
}
