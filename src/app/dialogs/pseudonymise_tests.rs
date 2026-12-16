use super::*;
use crate::app::dialogs::restore_values::RestoreValuesState;
use octa::data::transform::read_pseudo_key;
use octa::data::{CellValue, ColumnInfo};

fn app() -> OctaApp {
    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let table = &mut app.tabs[0].table;
    table.columns = [("name", "Utf8"), ("number", "Int64")]
        .map(|(n, ty)| ColumnInfo {
            name: n.into(),
            data_type: ty.into(),
        })
        .to_vec();
    table.rows = [("Ann", 7), ("Bob", 8), ("Ann", 7)]
        .map(|(n, i)| vec![CellValue::String(n.into()), CellValue::Int(i)])
        .to_vec();
    app
}

fn filled(path: PathBuf) -> PseudonymiseState {
    PseudonymiseState {
        cols: vec![0, 1],
        key_path: Some(path),
        passphrase: "pw".into(),
        repeat: "pw".into(),
        ..PseudonymiseState::default()
    }
}

#[test]
fn the_key_is_named_after_the_file() {
    assert_eq!(
        default_key_name(Some("/data/people.csv")),
        "people-key.csv.zip"
    );
    assert_eq!(default_key_name(None), "octa-key.csv.zip");
    assert_eq!(as_zip("/data/k".into()), PathBuf::from("/data/k.zip"));
    assert_eq!(as_zip("/data/k.ZIP".into()), PathBuf::from("/data/k.ZIP"));
}

#[test]
fn the_form_says_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut st = PseudonymiseState::default();
    assert_eq!(st.why_not(), Some(t("bands.apply_why")));
    st.cols = vec![0];
    assert_eq!(st.why_not(), Some(t("pseudo.why_key_path")));
    let path = dir.path().join("k.zip");
    st.key_path = Some(path.clone());
    assert_eq!(st.why_not(), Some(t("passphrase.need_entry")));
    st.passphrase = "pw".into();
    assert_eq!(st.why_not(), Some(t("password_save.save_disabled_hint")));
    st.repeat = "pw".into();
    assert_eq!(st.why_not(), None);
    // A key that is already there is never written over.
    std::fs::write(&path, "x").unwrap();
    assert_eq!(st.why_not(), Some(t("pseudo.why_key_exists")));
    st.extend = true;
    assert_eq!(st.why_not(), None);
}

#[test]
fn codes_go_in_and_the_key_brings_the_values_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("k.zip");
    let mut app = app();
    app.run_pseudonymise(&filled(path.clone())).unwrap();
    let cell = |app: &OctaApp, r, c| app.tabs[0].table.get(r, c).unwrap().to_string();
    assert!(cell(&app, 0, 0).starts_with("TDZAFJ-"));
    assert_eq!(cell(&app, 0, 0), cell(&app, 2, 0));

    let mut st = RestoreValuesState::default();
    st.key_path = Some(path);
    st.passphrase = "nope".into();
    app.open_pseudo_key(&mut st);
    assert!(st.key.is_none() && st.error.is_some());
    st.passphrase = "pw".into();
    app.open_pseudo_key(&mut st);
    assert_eq!(st.cols, vec![0, 1], "the columns with codes are ticked");
    app.run_restore_values(&st).unwrap();
    assert_eq!(cell(&app, 1, 0), "Bob");
    assert_eq!(cell(&app, 1, 1), "8");

    // One undo step each.
    app.tabs[0].table.undo();
    assert!(cell(&app, 1, 0).starts_with("TDZAFJ-"));
    app.tabs[0].table.undo();
    assert_eq!(app.tabs[0].table.get(1, 1), Some(&CellValue::Int(8)));
}

#[test]
fn a_key_that_cannot_be_written_leaves_the_table_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app();
    let st = filled(dir.path().join("no/such/folder/k.zip"));
    assert!(app.run_pseudonymise(&st).is_err());
    assert!(!app.tabs[0].table.is_modified());
}

#[test]
fn extending_keeps_the_old_codes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("k.zip");
    let mut first = app();
    let mut st = filled(path.clone());
    st.cols = vec![0];
    first.run_pseudonymise(&st).unwrap();
    let ann = first.tabs[0].table.get(0, 0).cloned();

    let mut second = app();
    second.tabs[0]
        .table
        .set(1, 0, CellValue::String("Cy".into()));
    st.extend = true;
    second.run_pseudonymise(&st).unwrap();
    assert_eq!(second.tabs[0].table.get(0, 0).cloned(), ann);
    assert_eq!(read_pseudo_key(&path, "pw").unwrap().pairs.len(), 3);
}

#[test]
fn a_read_only_tab_opens_neither_dialog() {
    let mut app = app();
    app.readonly_mode = true;
    app.open_pseudonymise();
    app.open_restore_values();
    assert!(app.pseudonymise_dialog.is_none() && app.restore_values_dialog.is_none());
}
