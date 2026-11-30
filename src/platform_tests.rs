use super::*;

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
