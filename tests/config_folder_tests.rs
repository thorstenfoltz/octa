//! Guards around Octa's own folder (`octa::config_paths`).

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(rust_files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    out
}

fn repo(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(sub)
}

/// Every start moves old files into place, so a test that starts the program
/// without a config folder of its own rearranges the developer's real one.
#[test]
fn every_test_starts_octa_on_its_own_config_folder() {
    let mut missing = Vec::new();
    for file in rust_files(&repo("tests")) {
        let text = std::fs::read_to_string(&file).unwrap();
        for (at, _) in text.match_indices("Command::new(env!(\"CARGO_BIN_EXE_octa\"))") {
            let end = text[at..].find("\n}\n").map_or(text.len(), |n| at + n);
            if !text[at..end].contains("OCTA_CONFIG_DIR") {
                let line = text[..at].lines().count();
                missing.push(format!("{}:{line}", file.display()));
            }
        }
        let named = text.matches("CARGO_BIN_EXE_octa").count();
        let direct = text
            .matches("Command::new(env!(\"CARGO_BIN_EXE_octa\"))")
            .count();
        if named != direct && file.file_name().unwrap() != "config_folder_tests.rs" {
            missing.push(format!("{}: start it in one place", file.display()));
        }
    }
    missing.retain(|m| !m.contains("config_folder_tests.rs"));
    assert!(missing.is_empty(), "set OCTA_CONFIG_DIR: {missing:#?}");
}

/// One module knows the layout; a path put together elsewhere would miss the
/// migration and the next change to it.
#[test]
fn only_config_paths_builds_paths_in_the_folder() {
    let allowed = ["config_paths.rs", "app_settings.rs"];
    let strays: Vec<String> = rust_files(&repo("src"))
        .into_iter()
        .filter(|f| {
            let name = f.file_name().unwrap().to_string_lossy();
            !allowed.contains(&name.as_ref()) && !name.ends_with("_tests.rs")
        })
        .filter(|f| {
            std::fs::read_to_string(f)
                .unwrap()
                .contains("AppSettings::config_dir()")
        })
        .map(|f| f.display().to_string())
        .collect();
    assert!(strays.is_empty(), "use octa::config_paths: {strays:#?}");
}
