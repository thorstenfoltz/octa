use super::*;

#[test]
fn plain_https_url() {
    assert_eq!(
        detect_url("https://example.com/path?q=1"),
        Some("https://example.com/path?q=1")
    );
}

#[test]
fn http_and_surrounding_whitespace_trimmed() {
    assert_eq!(detect_url("  http://a.b  "), Some("http://a.b"));
}

#[test]
fn scheme_is_case_insensitive() {
    assert_eq!(
        detect_url("HTTPS://Example.COM"),
        Some("HTTPS://Example.COM")
    );
}

#[test]
fn not_a_link() {
    assert_eq!(detect_url("see https://a.b for more"), None); // interior space
    assert_eq!(detect_url("ftp://a.b"), None); // wrong scheme
    assert_eq!(detect_url("example.com"), None); // no scheme
    assert_eq!(detect_url("https://"), None); // nothing after scheme
    assert_eq!(detect_url(""), None);
    assert_eq!(detect_url("hello world"), None);
}

// --- resolve_file_path --------------------------------------------------

#[cfg(unix)]
#[test]
fn an_absolute_path_is_a_file() {
    assert_eq!(
        resolve_file_path("  /data/report.pdf ", None),
        Some(PathBuf::from("/data/report.pdf"))
    );
    // A folder counts too: Open hands it to the file manager.
    assert_eq!(
        resolve_file_path("/data", None),
        Some(PathBuf::from("/data"))
    );
}

#[cfg(windows)]
#[test]
fn a_drive_path_is_a_file() {
    assert_eq!(
        resolve_file_path(r"C:\data\sales.csv", None),
        Some(PathBuf::from(r"C:\data\sales.csv"))
    );
}

#[test]
fn a_relative_name_is_found_next_to_the_opened_file() {
    let base = Path::new("data");
    assert_eq!(
        resolve_file_path("images/photo.png", Some(base)),
        Some(base.join("images/photo.png"))
    );
    assert_eq!(
        resolve_file_path("my file.png", Some(base)),
        Some(base.join("my file.png"))
    );
    // `./` or `../` say "path" even without an extension.
    assert_eq!(
        resolve_file_path("../notes", Some(base)),
        Some(base.join("../notes"))
    );
    // Without a folder to start from, a bare name means nothing.
    assert_eq!(resolve_file_path("photo.png", None), None);
}

#[cfg(unix)]
#[test]
fn a_file_address_is_decoded() {
    assert_eq!(
        resolve_file_path("file:///data/a%20b.csv", None),
        Some(PathBuf::from("/data/a b.csv"))
    );
    assert_eq!(
        resolve_file_path("FILE:///data/x.csv", None),
        Some(PathBuf::from("/data/x.csv"))
    );
    // A file on another machine is no local path.
    assert_eq!(resolve_file_path("file://server/share/x.csv", None), None);
}

#[test]
fn a_home_path_starts_in_the_home_folder() {
    assert_eq!(
        resolve_file_path("~/Downloads/x.png", None),
        Some(crate::ssh::expand_home("~/Downloads/x.png"))
    );
}

#[test]
fn ordinary_text_is_no_file() {
    let base = Some(Path::new("data"));
    for text in [
        "",
        "   ",
        "3.14",
        "1.5e3",
        "and/or",
        "version 2",
        "Mr. Smith",
        "https://example.com/photo.png",
        "ftp://example.com/x.csv",
        "two\nlines.txt",
    ] {
        assert_eq!(resolve_file_path(text, base), None, "{text:?}");
    }
}

#[test]
fn a_path_in_quotes_is_the_path_inside_them() {
    let base = Path::new("/data");
    for text in [r#""images/a b.png""#, "'images/a b.png'"] {
        assert_eq!(
            resolve_file_path(text, Some(base)),
            Some(base.join("images/a b.png")),
            "{text}"
        );
    }
    // Only a matching pair is taken off.
    assert_eq!(resolve_file_path(r#""a.png'"#, None), None);
    assert_eq!(resolve_file_path(r#""""#, Some(base)), None);
}

#[test]
fn a_table_read_from_an_address_has_no_folder_for_relative_names() {
    let table = |source: &str| crate::data::DataTable {
        columns: vec![crate::data::ColumnInfo {
            name: "file".into(),
            data_type: "Utf8".into(),
        }],
        rows: vec![vec![crate::data::CellValue::String("images/a.png".into())]],
        source_path: Some(source.into()),
        ..crate::data::DataTable::empty()
    };
    assert_eq!(
        cell_file_path(&table("/data/list.csv"), 0, 0),
        Some(Path::new("/data").join("images/a.png"))
    );
    assert_eq!(
        cell_file_path(&table("s3://bucket/dir/list.csv"), 0, 0),
        None
    );
}
