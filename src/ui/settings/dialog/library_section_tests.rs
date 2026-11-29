use super::*;
use crate::ui::settings::AppSettings;

fn folder_form(name: &str, dir: &std::path::Path) -> LibraryForm {
    LibraryForm {
        name: name.into(),
        kind: LibraryFormKind::Local,
        path: dir.display().to_string(),
        ..Default::default()
    }
}

/// A form round-trips through the library it describes, id included.
#[test]
fn a_form_shows_the_library_it_saves() {
    let dir = tempfile::tempdir().unwrap();
    let lib = folder_form("raw", dir.path()).library().unwrap();
    let back = LibraryForm::of(&lib);
    assert_eq!(back.library().unwrap(), lib);
}

/// Save refuses a clashing name and a missing source; Apply's turn keeps
/// the dialog open on such a form and saves a good one.
#[test]
fn save_checks_the_name_and_apply_saves_what_the_form_holds() {
    let dir = tempfile::tempdir().unwrap();
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    dialog.library_form = folder_form("raw", dir.path());
    assert!(dialog.save_pending_library_form());
    assert_eq!(dialog.draft.libraries.len(), 1);

    dialog.library_form = folder_form("RAW", dir.path());
    assert!(
        !dialog.save_pending_library_form(),
        "a name taken ignoring case"
    );
    dialog.library_form = folder_form("select", dir.path());
    assert!(!dialog.save_pending_library_form(), "a reserved word");
    dialog.library_form = LibraryForm {
        name: "nothing".into(),
        ..Default::default()
    };
    assert!(!dialog.save_pending_library_form(), "no source");
    assert_eq!(dialog.draft.libraries.len(), 1);
}

fn lib_list(dialog: &mut SettingsDialog, ui: &mut egui::Ui) {
    dialog.library_list(ui);
}

#[test]
fn the_arrows_move_a_library() {
    let h = crate::ui::reorder::testing::Harness::new();
    let mut dialog = SettingsDialog::default();
    dialog.draft.libraries = ["a", "b", "c"]
        .map(|n| {
            crate::sql::library::Library::new(
                n,
                crate::sql::library::LibrarySource::Db {
                    connection: "none".into(),
                    catalog: None,
                    schema: None,
                    table: None,
                },
            )
        })
        .to_vec();
    let downs = h.arrows(&mut dialog, lib_list, false);
    h.click(&mut dialog, lib_list, downs[0]);
    let order: Vec<&str> = dialog
        .draft
        .libraries
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(order, ["b", "a", "c"]);
}

/// The Subfolders choice is saved for a folder and never for anything else.
#[test]
fn only_a_folder_keeps_its_subfolders_choice() {
    let dir = tempfile::tempdir().unwrap();
    let mut form = folder_form("raw", dir.path());
    form.subfolders = Subfolders::Files;
    assert_eq!(form.library().unwrap().subfolders, Subfolders::Files);
    assert_eq!(
        LibraryForm::of(&form.library().unwrap()).subfolders,
        Subfolders::Files
    );

    let file = dir.path().join("orders.csv");
    std::fs::write(&file, "id\n1\n").unwrap();
    form.path = file.display().to_string();
    assert!(!form.is_folder());
    assert_eq!(form.library().unwrap().subfolders, Subfolders::Off);

    let cloud = LibraryForm {
        name: "lake".into(),
        kind: LibraryFormKind::Cloud,
        cloud_connection: "c".into(),
        key: "raw/".into(),
        subfolders: Subfolders::Folders,
        ..Default::default()
    };
    assert_eq!(cloud.library().unwrap().subfolders, Subfolders::Folders);
    let object = LibraryForm {
        key: "raw/orders.csv".into(),
        ..cloud
    };
    assert_eq!(object.library().unwrap().subfolders, Subfolders::Off);
}

/// The dropdown is drawn for every source, greyed where it means nothing.
#[test]
fn the_subfolders_row_is_shown_for_a_database_too() {
    let mut dialog = SettingsDialog::default();
    dialog.open(&AppSettings::default());
    dialog.library_form = LibraryForm {
        name: "sales".into(),
        kind: LibraryFormKind::Database,
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let mut painted = Vec::new();
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| dialog.library_form_ui(ui));
        out.textures_delta.clear();
        painted = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
    }
    assert!(
        painted.iter().any(|s| *s == t("library.subfolders")),
        "{painted:?}"
    );
    assert!(
        painted.iter().any(|s| *s == t("library.sub_off")),
        "{painted:?}"
    );
}
