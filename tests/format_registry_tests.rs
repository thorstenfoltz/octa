use octa::formats::FormatRegistry;
use std::path::PathBuf;

#[test]
fn test_registry_has_readers() {
    let reg = FormatRegistry::new();
    let exts = reg.all_extensions();
    assert!(!exts.is_empty());
}

#[test]
fn test_reader_for_csv() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.csv"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "CSV");
}

#[test]
fn test_reader_for_json() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.json"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "JSON");
}

#[test]
fn test_reader_for_jsonl() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.jsonl"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "JSON Lines");
}

#[test]
fn test_reader_for_parquet() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.parquet"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "Parquet");
}

#[test]
fn test_reader_for_tsv() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.tsv"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "TSV");
}

#[test]
fn test_reader_for_xlsx() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.xlsx"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "Excel");
}

#[test]
fn test_reader_for_toml() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("config.toml"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "TOML");
}

#[test]
fn test_reader_for_yaml() {
    let reg = FormatRegistry::new();
    for ext in &["data.yaml", "data.yml"] {
        let reader = reg.reader_for_path(&PathBuf::from(ext));
        assert!(reader.is_some(), "No reader for {}", ext);
        assert_eq!(reader.unwrap().name(), "YAML");
    }
}

#[test]
fn test_reader_for_xml() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.xml"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "XML");
}

#[test]
fn test_reader_for_avro() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.avro"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "Avro");
}

#[test]
fn test_reader_case_insensitive() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("DATA.CSV"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "CSV");
}

#[test]
fn test_reader_unknown_extension_falls_back_to_text() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.xyz"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "Text");
}

#[test]
fn test_reader_no_extension_falls_back_to_text() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("noext"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "Text");
}

#[test]
fn test_all_extensions() {
    let reg = FormatRegistry::new();
    let exts = reg.all_extensions();
    assert!(exts.contains(&"csv".to_string()));
    assert!(exts.contains(&"json".to_string()));
    assert!(exts.contains(&"parquet".to_string()));
    assert!(exts.contains(&"xlsx".to_string()));
}

#[test]
fn test_format_descriptions() {
    let reg = FormatRegistry::new();
    let descs = reg.format_descriptions();
    assert!(!descs.is_empty());
    let labels: Vec<&str> = descs.iter().map(|(n, _)| n.as_str()).collect();
    assert!(labels.iter().any(|l| l.contains(".csv")));
    assert!(labels.iter().any(|l| l.contains(".parquet")));
}

#[test]
fn test_reader_for_markdown() {
    let reg = FormatRegistry::new();
    for ext in &["doc.md", "doc.markdown", "doc.mdown", "doc.mkd"] {
        let reader = reg.reader_for_path(&PathBuf::from(ext));
        assert!(reader.is_some(), "No reader for {}", ext);
        assert_eq!(reader.unwrap().name(), "Markdown");
    }
}

#[test]
fn test_reader_for_text() {
    let reg = FormatRegistry::new();
    for ext in &["file.txt", "file.cfg", "file.ini", "file.conf"] {
        let reader = reg.reader_for_path(&PathBuf::from(ext));
        assert!(reader.is_some(), "No reader for {}", ext);
        assert_eq!(reader.unwrap().name(), "Text");
    }
}

/// `.log` goes to the log reader, which itself falls back to plain text when
/// no log format fits.
#[test]
fn test_reader_for_log() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("file.log"));
    assert_eq!(reader.map(|r| r.name()), Some("Log"));
}

#[test]
fn test_reader_for_arrow_ipc() {
    let reg = FormatRegistry::new();
    for ext in &["data.arrow", "data.ipc", "data.feather"] {
        let reader = reg.reader_for_path(&PathBuf::from(ext));
        assert!(reader.is_some(), "No reader for {}", ext);
        assert_eq!(reader.unwrap().name(), "Arrow IPC");
    }
}

#[test]
fn test_all_extensions_includes_new_formats() {
    let reg = FormatRegistry::new();
    let exts = reg.all_extensions();
    assert!(exts.contains(&"txt".to_string()));
    assert!(exts.contains(&"md".to_string()));
    assert!(exts.contains(&"log".to_string()));
}

#[test]
fn test_format_descriptions_includes_all() {
    let reg = FormatRegistry::new();
    let descs = reg.format_descriptions();
    let labels: Vec<&str> = descs.iter().map(|(n, _)| n.as_str()).collect();
    assert!(labels.iter().any(|l| l.contains(".txt")));
    assert!(labels.iter().any(|l| l.contains(".md")));
    assert!(labels.iter().any(|l| l.contains(".parquet")));
    assert!(labels.iter().any(|l| l.contains(".csv")));
    assert!(labels.iter().any(|l| l.contains(".json")));
    assert!(labels.iter().any(|l| l.contains(".xlsx")));
}

#[test]
fn test_reader_for_orc() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("data.orc"));
    assert!(reader.is_some());
    assert_eq!(reader.unwrap().name(), "ORC");
}

#[test]
fn test_reader_for_mat() {
    let reg = FormatRegistry::new();
    let reader = reg.reader_for_path(&PathBuf::from("results.mat"));
    assert_eq!(reader.map(|r| r.name()), Some("MATLAB"));
}

#[test]
fn test_reader_for_hdf5() {
    let reg = FormatRegistry::new();
    for ext in &["data.h5", "data.hdf5", "data.hdf"] {
        let reader = reg.reader_for_path(&PathBuf::from(ext));
        assert!(reader.is_some(), "No reader for {}", ext);
        assert_eq!(reader.unwrap().name(), "HDF5");
    }
}

#[test]
fn test_fallback_various_unknown_extensions() {
    let reg = FormatRegistry::new();
    for ext in &["data.xyz", "file.zzz", "test.banana", "doc.rs"] {
        let reader = reg.reader_for_path(&PathBuf::from(ext));
        assert!(reader.is_some(), "No fallback reader for {}", ext);
        assert_eq!(reader.unwrap().name(), "Text", "Wrong fallback for {}", ext);
    }
}

use octa::formats::{SaveChoice, label_with};

#[test]
fn every_writable_format_has_a_name_and_an_explanation() {
    let reg = FormatRegistry::new();
    let choices = reg.save_choices();
    for ext in reg.all_extensions() {
        let path = PathBuf::from(format!("x.{ext}"));
        let Some(r) = reg.reader_for_path(&path) else {
            continue;
        };
        if !r.supports_write() {
            continue;
        }
        let c = choices
            .iter()
            .find(|c| c.reader == r.name())
            .unwrap_or_else(|| panic!("{} writes but is not in SAVE_ORDER", r.name()));
        for key in [
            format!("fmtname.{}", c.stem),
            format!("fmtname.{}_hint", c.stem),
        ] {
            assert_ne!(
                octa::i18n::t_english(&key),
                key,
                "missing English key {key}"
            );
        }
    }
}

#[test]
fn the_save_list_has_one_entry_per_writable_format_in_order() {
    let choices = FormatRegistry::new().save_choices();
    let mut names: Vec<&str> = choices.iter().map(|c| c.reader).collect();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before, "a format is listed twice");
    assert_eq!(choices[0].reader, "Excel");
    assert_eq!(choices[1].reader, "CSV");
    assert_eq!(choices.last().unwrap().reader, "DBF");
}

#[test]
fn excel_offers_only_xlsx_and_text_is_one_entry() {
    let choices = FormatRegistry::new().save_choices();
    let excel = choices.iter().find(|c| c.reader == "Excel").unwrap();
    assert_eq!(excel.exts, vec!["xlsx".to_string()]);
    let text: Vec<&SaveChoice> = choices.iter().filter(|c| c.reader == "Text").collect();
    assert_eq!(text.len(), 1);
    assert!(text[0].exts.iter().any(|e| e == "txt"));
    assert!(text[0].exts.iter().any(|e| e == "py"));
}

#[test]
fn a_label_shows_at_most_three_endings() {
    let exts = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        label_with("Excel workbook", &exts(&["xlsx"])),
        "Excel workbook (.xlsx)"
    );
    assert_eq!(
        label_with("Text file", &exts(&["txt", "text", "cfg", "py"])),
        "Text file (.txt, .text, .cfg, ...)"
    );
}

#[test]
fn pictures_go_to_the_picture_reader_which_writes_nothing() {
    let registry = octa::formats::FormatRegistry::new();
    for name in ["a.png", "b.JPG", "c.jpeg", "d.webp", "e.tif", "f.TIFF"] {
        let r = registry
            .reader_for_path(std::path::Path::new(name))
            .unwrap_or_else(|| panic!("no reader for {name}"));
        assert_eq!(r.name(), "Picture", "{name}");
        assert!(!r.supports_write(), "{name}");
    }
}
