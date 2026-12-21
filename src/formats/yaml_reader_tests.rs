use super::*;
use crate::data::ColumnInfo;

/// A text a YAML 1.1 reader (PyYAML) would read as another type was written
/// plain: Norway's `NO` came back false and `12:30` as 750.
#[test]
fn text_a_yaml_1_1_reader_would_retype_is_quoted() {
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "on".into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "day".into(),
            data_type: "Date32".into(),
        },
        ColumnInfo {
            name: "ok".into(),
            data_type: "Boolean".into(),
        },
    ];
    let row = |s: &str| {
        vec![
            CellValue::String(s.into()),
            CellValue::Date("2024-01-02".into()),
            CellValue::Bool(true),
        ]
    };
    t.rows = ["NO", "12:30", "2024-01-02", "1_000", "y", "Berlin", "it's"]
        .into_iter()
        .map(row)
        .collect();
    let out = to_yaml(&t).unwrap();
    for quoted in [
        "'on': 'NO'",
        "'on': '12:30'",
        "'on': '2024-01-02'",
        "'on': '1_000'",
        "'on': 'y'",
        "'on': Berlin",
        "'on': it's",
        "day: 2024-01-02",
        "ok: true",
    ] {
        assert!(out.contains(quoted), "{quoted} missing in\n{out}");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.yaml");
    std::fs::write(&path, &out).unwrap();
    let back = YamlReader.read_file(&path).unwrap();
    assert_eq!(back.columns[0].name, "on");
    assert_eq!(back.rows[0][0], CellValue::String("NO".into()));
    assert_eq!(back.rows[1][0], CellValue::String("12:30".into()));
}

/// A cell holding the placeholder's own letters must not be taken for one.
#[test]
fn a_cell_like_the_placeholder_stays_itself() {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = vec![
        vec![CellValue::String("octaq0z".into())],
        vec![CellValue::String("no".into())],
    ];
    let out = to_yaml(&t).unwrap();
    assert_eq!(out, "- v: octaq0z\n- v: 'no'\n");
}

/// A tree edit writes the whole document again, and serde_yaml_ng keeps no
/// quotes: Norway's `'NO'` came back bare (false to PyYAML) and `'22:22'` as
/// 1342. Quoting every such word would have turned Ansible's bare
/// `become: yes` into text, so each keeps what the file had; a text an edit
/// newly makes such a word is quoted.
#[test]
fn a_tree_edit_keeps_each_text_quoted_or_bare_as_the_file_had_it() {
    use serde_json::json;
    let before = "\
on: push
country: 'NO'
port: '22:22'
become: yes
gather: no
debug: on
city: Berlin
responses:
  200:
    ok: x
base: &b
  flag: off
use:
  <<: *b
  c: 2
list:
- 'y'
- n
";
    let read: serde_yaml_ng::Value = serde_yaml_ng::from_str(before).unwrap();
    let mut doc = yaml_to_json(&read);
    doc["gather"] = json!("yes");
    doc["city"] = json!("NO");
    doc["debug"] = json!("true");
    let out = tree_to_yaml(&doc, before, None).unwrap();
    for line in [
        "on: push",
        "country: 'NO'",
        "port: '22:22'",
        "become: yes",
        "gather: yes",
        "debug: 'true'",
        "city: 'NO'",
        "200:",
        "flag: off",
        "<<:",
        "- 'y'",
        "- n",
    ] {
        assert!(
            out.lines().any(|l| l.trim_start() == line),
            "{line} missing in\n{out}"
        );
    }
    assert!(!out.contains("'off'"), "{out}");
    // Whatever the spelling, a YAML 1.2 reader reads the document edited.
    let back: serde_yaml_ng::Value = serde_yaml_ng::from_str(&out).unwrap();
    assert_eq!(yaml_to_json(&back), doc);
}

/// A renamed key takes what stood bare under it along; a text the file never
/// had, or a file that does not read, is quoted.
#[test]
fn a_renamed_key_keeps_the_spelling_below_it() {
    let before = "base:\n  flag: off\nmode: 'on'\n";
    let read: serde_yaml_ng::Value = serde_yaml_ng::from_str(before).unwrap();
    let mut doc = yaml_to_json(&read);
    crate::data::json_util::rename_object_key_at_path(&mut doc, "", "base", "basis").unwrap();
    let out = tree_to_yaml(&doc, before, Some(("base", "basis"))).unwrap();
    assert_eq!(out, "basis:\n  flag: off\nmode: 'on'\n");
    let unread = tree_to_yaml(&doc, "", None).unwrap();
    assert_eq!(unread, "basis:\n  flag: 'off'\nmode: 'on'\n");
}
