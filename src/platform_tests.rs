use super::*;

#[test]
fn stamps_minted_back_to_back_never_repeat() {
    let stamps: Vec<u64> = (0..10_000).map(|_| unique_nanos()).collect();
    assert!(stamps.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn detects_windowsapps_install() {
    assert!(path_is_packaged(Path::new(
        r"C:\Program Files\WindowsApps\Octa_1.2.3.0_x64__abc123\octa.exe"
    )));
}

#[test]
fn ignores_non_store_paths() {
    assert!(!path_is_packaged(Path::new(
        r"C:\Program Files\Octa\octa.exe"
    )));
    assert!(!path_is_packaged(Path::new(
        r"C:\Users\me\Downloads\octa.exe"
    )));
    assert!(!path_is_packaged(Path::new("/usr/local/bin/octa")));
}

#[test]
fn matching_is_case_insensitive() {
    assert!(path_is_packaged(Path::new(
        r"C:\Program Files\windowsapps\Octa\octa.exe"
    )));
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[test]
fn a_comma_in_a_name_does_not_split_the_list_dbus_send_reads() {
    assert_eq!(
        show_items_arg(Path::new("/data/a, b.csv")).as_deref(),
        Some("array:string:file:///data/a%2C%20b.csv")
    );
    assert_eq!(show_items_arg(Path::new("relative.csv")), None);
}

#[test]
fn a_tool_installed_as_cmd_is_started_by_that_name() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    for (folder, file) in [(&a, "az.cmd"), (&a, "both.cmd"), (&b, "both.exe")] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(file), "").unwrap();
    }
    let dirs = [a, b];
    assert_eq!(windows_tool_name("az", &dirs), "az.cmd");
    assert_eq!(windows_tool_name("both", &dirs), "both");
    // Not there at all: the bare name, so the error is "not found".
    assert_eq!(windows_tool_name("gcloud", &dirs), "gcloud");
}
