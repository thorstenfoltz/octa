use super::*;

/// A settled git conflict is saved over the working file, which then has to
/// look the way it did. Nothing can be read off that file: it holds markers.
#[test]
fn a_settled_conflict_keeps_how_the_file_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let working = dir.path().join("de.csv");
    let version = |two: &str| {
        std::fs::write(
            &working,
            format!("\u{feff}id;preis\n1;1,5\n2;{two}\n3;3,75\n"),
        )
        .unwrap();
        octa::formats::read_table_auto(
            &working,
            None,
            octa::formats::compression::max_decompressed(),
        )
        .unwrap()
    };
    let (ours, theirs) = (version("2,25"), version("9,99"));
    std::fs::write(&working, "<<<<<<< HEAD\n").unwrap();
    let mut merged = merge_versions(None, &[&ours, &theirs], &["id".to_string()]).unwrap();
    merged.prefer_all(1);
    let (table, status) = merged.finish_with_status().unwrap();

    let mut app = OctaApp::new(
        vec![],
        octa::ui::settings::AppSettings::default(),
        octa::ui::settings::IconVariant::Rose,
    );
    let git = GitConflict {
        root: dir.path().to_path_buf(),
        relpath: "de.csv".into(),
        working,
    };
    app.open_merge_result_tab(table, &status, Some(&git));
    let (csv, delimiter) =
        app.tabs[app.active_tab].delimited_options(&Default::default(), None, b',');
    assert_eq!((delimiter, csv.decimal_comma, csv.bom), (b';', true, true));
}
