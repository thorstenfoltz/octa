use super::*;
use crate::data::{CellValue, ColumnInfo, DataTable};

fn people() -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![
        ColumnInfo {
            name: "sender".into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "receiver".into(),
            data_type: "Utf8".into(),
        },
        ColumnInfo {
            name: "amount".into(),
            data_type: "Int64".into(),
        },
    ];
    let s = |x: &str| CellValue::String(x.into());
    t.rows = vec![
        vec![s("Ann"), s("Bob"), CellValue::Int(1)],
        vec![s("Bob"), s("Ann"), CellValue::Int(2)],
        vec![s("Cy"), CellValue::Null, CellValue::Int(3)],
    ];
    t
}

#[test]
fn one_value_gets_one_code_across_all_ticked_columns() {
    let p = pseudonymise(&people(), &[0, 1], DEFAULT_PREFIX, None, Some(7)).unwrap();
    let col = |i: usize| &p.columns.iter().find(|(c, _)| *c == i).unwrap().1;
    assert_eq!(col(0)[0], col(1)[1]); // Ann
    assert_eq!(col(0)[1], col(1)[0]); // Bob
    assert_ne!(col(0)[0], col(0)[1]);
    assert_eq!(p.key.pairs.len(), 3);
}

#[test]
fn coding_twice_with_one_key_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("k.zip");
    let mut t = people();
    let first = code_columns(&mut t, &[0, 1], DEFAULT_PREFIX, &key, "pw", false).unwrap();
    assert_eq!((first.cells, first.new_codes), (5, 3));
    let coded = t.get(0, 0).cloned();

    let again = code_columns(&mut t, &[0, 1], DEFAULT_PREFIX, &key, "pw", true).unwrap();
    assert_eq!((again.cells, again.new_codes), (0, 0));
    assert_eq!(t.get(0, 0).cloned(), coded);
    assert_eq!(read_key(&key, "pw").unwrap().pairs.len(), 3);
}

#[test]
fn a_key_file_is_never_overwritten_and_a_failure_leaves_the_table_alone() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("k.zip");
    std::fs::write(&key, b"somebody's key").unwrap();
    let mut t = people();
    let e = code_columns(&mut t, &[0], DEFAULT_PREFIX, &key, "s3cret", false).unwrap_err();
    assert!(format!("{e:#}").contains("already there"), "{e:#}");
    assert!(!format!("{e:#}").contains("s3cret"));
    assert_eq!(std::fs::read(&key).unwrap(), b"somebody's key");

    let missing = dir.path().join("none.zip");
    let e = code_columns(&mut t, &[0], DEFAULT_PREFIX, &missing, "s3cret", true).unwrap_err();
    assert!(format!("{e:#}").contains("there is no key file"), "{e:#}");

    let nowhere = dir.path().join("no/such/folder/k.zip");
    assert!(code_columns(&mut t, &[0], DEFAULT_PREFIX, &nowhere, "s3cret", false).is_err());
    assert_eq!(t.get(0, 0), Some(&CellValue::String("Ann".into())));
}

#[test]
fn codes_carry_the_prefix_and_at_least_five_digits() {
    let p = pseudonymise(&people(), &[0], "TDZAFJ", None, Some(7)).unwrap();
    for (code, _) in &p.key.pairs {
        let digits = code.strip_prefix("TDZAFJ-").expect("prefix");
        assert!(
            digits.len() >= 5 && digits.chars().all(|c| c.is_ascii_digit()),
            "{code}"
        );
    }
}

#[test]
fn empty_cells_stay_empty() {
    let p = pseudonymise(&people(), &[1], DEFAULT_PREFIX, None, Some(7)).unwrap();
    assert_eq!(p.columns[0].1[2], CellValue::Null);
}

#[test]
fn numbers_are_not_handed_out_in_row_order() {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = (0..200)
        .map(|i| vec![CellValue::String(format!("v{i}"))])
        .collect();
    let p = pseudonymise(&t, &[0], DEFAULT_PREFIX, None, Some(5)).unwrap();
    let codes: Vec<String> = p.columns[0].1.iter().map(|c| c.to_string()).collect();
    let mut sorted = codes.clone();
    sorted.sort();
    assert_ne!(codes, sorted, "codes ascend in row order");
    let rev: Vec<String> = sorted.iter().rev().cloned().collect();
    assert_ne!(codes, rev);
    assert_ne!(codes[0], sorted[0]);
}

#[test]
fn an_existing_key_keeps_its_codes_and_never_reuses_a_number() {
    let first = pseudonymise(&people(), &[0], DEFAULT_PREFIX, None, Some(1)).unwrap();
    let mut more = people();
    more.rows.push(vec![
        CellValue::String("Dee".into()),
        CellValue::Null,
        CellValue::Int(4),
    ]);
    let second = pseudonymise(&more, &[0], DEFAULT_PREFIX, Some(&first.key), Some(2)).unwrap();
    for (code, value) in &first.key.pairs {
        assert_eq!(second.key.code_of(value), Some(code.as_str()));
    }
    assert_eq!(second.new_codes, 1);
    let codes: std::collections::HashSet<_> = second.key.pairs.iter().map(|(c, _)| c).collect();
    assert_eq!(codes.len(), second.key.pairs.len());
}

#[test]
fn an_existing_keys_prefix_wins() {
    let first = pseudonymise(&people(), &[0], "AAA", None, Some(1)).unwrap();
    let second = pseudonymise(&people(), &[0], "BBB", Some(&first.key), Some(2)).unwrap();
    assert_eq!(second.key.prefix, "AAA");
}

#[test]
fn restore_puts_every_value_back_and_counts_unknown_codes() {
    let t = people();
    let p = pseudonymise(&t, &[0, 1], DEFAULT_PREFIX, None, Some(3)).unwrap();
    let mut coded = t.clone();
    for (c, cells) in &p.columns {
        for (r, v) in cells.iter().enumerate() {
            coded.rows[r][*c] = v.clone();
        }
    }
    coded.rows[2][0] = CellValue::String("TDZAFJ-99999".into());
    let r = restore(&coded, &[0, 1], &p.key);
    assert_eq!(r.unknown, 1);
    let back = &r.columns.iter().find(|(c, _)| *c == 1).unwrap().1;
    assert_eq!(back[0], CellValue::String("Bob".into()));
}

#[test]
fn the_key_file_round_trips_with_leading_zeros() {
    let dir = tempfile::tempdir().unwrap();
    let key = PseudoKey {
        prefix: "TDZAFJ".into(),
        pairs: vec![("TDZAFJ-00001".into(), "01234".into())],
    };
    let zip = dir.path().join("key.csv.zip");
    write_key(&key, &zip, "pw").unwrap();
    assert_eq!(read_key(&zip, "pw").unwrap(), key);
}

#[test]
fn a_wrong_password_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let key = PseudoKey {
        prefix: "TDZAFJ".into(),
        pairs: vec![("TDZAFJ-00001".into(), "x".into())],
    };
    let zip = dir.path().join("key.csv.zip");
    write_key(&key, &zip, "pw").unwrap();
    let e = format!("{:#}", read_key(&zip, "nope").unwrap_err());
    assert!(e.contains("password") || e.contains("passphrase"), "{e}");
    assert!(!e.contains("nope"), "{e}");
}

#[test]
fn an_empty_password_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("key.csv.zip");
    assert!(write_key(&PseudoKey::default(), &zip, "").is_err());
}

fn key_zip(csv: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join(KEY_ENTRY);
    std::fs::write(&plain, csv).unwrap();
    let zip = dir.path().join("k.zip");
    crate::formats::encrypt::write_encrypted_zip(&zip, &[(KEY_ENTRY, &plain)], "pw").unwrap();
    (dir, zip)
}

fn read_err(csv: &str) -> String {
    let (_d, zip) = key_zip(csv);
    format!("{:#}", read_key(&zip, "pw").unwrap_err())
}

#[test]
fn a_wrong_header_is_not_an_octa_key() {
    assert!(read_err("a,b\nTDZAFJ-00001,x\n").contains("not an Octa key"));
}

#[test]
fn a_record_with_the_wrong_field_count_names_its_line() {
    let e = read_err("code,value\nTDZAFJ-00001,x\nTDZAFJ-00002\n");
    assert!(e.contains("line 3"), "{e}");
}

#[test]
fn duplicate_codes_are_refused_without_showing_values() {
    let e = read_err("code,value\nTDZAFJ-00001,secret1\nTDZAFJ-00001,secret2\n");
    assert!(e.contains("TDZAFJ-00001") && !e.contains("secret"), "{e}");
}

#[test]
fn duplicate_values_are_refused_without_showing_values() {
    let e = read_err("code,value\nTDZAFJ-00001,secret\nTDZAFJ-00002,secret\n");
    assert!(e.contains("TDZAFJ-00002") && !e.contains("secret"), "{e}");
}

#[test]
fn codes_with_mixed_prefixes_or_non_digits_are_refused() {
    assert!(read_err("code,value\nAAA-00001,x\nBBB-00002,y\n").contains("corrupt"));
    assert!(read_err("code,value\nAAA-00001,x\nAAA-0000z,y\n").contains("corrupt"));
}

#[test]
fn a_corrupt_existing_key_is_refused() {
    let bad = PseudoKey {
        prefix: "AAA".into(),
        pairs: vec![("BBB-00001".into(), "x".into())],
    };
    assert!(pseudonymise(&people(), &[0], "AAA", Some(&bad), Some(1)).is_err());
}

#[test]
fn duplicate_column_indices_count_once() {
    let p = pseudonymise(&people(), &[0, 0], DEFAULT_PREFIX, None, Some(7)).unwrap();
    assert_eq!(p.columns.len(), 1);
}

#[test]
fn int_and_string_of_the_same_text_share_a_code() {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = vec![
        vec![CellValue::Int(17)],
        vec![CellValue::String("17".into())],
    ];
    let p = pseudonymise(&t, &[0], DEFAULT_PREFIX, None, Some(1)).unwrap();
    assert_eq!(p.columns[0].1[0], p.columns[0].1[1]);
    assert_eq!(p.key.pairs.len(), 1);
}

#[test]
fn extending_a_key_past_five_digits_widens_new_codes_only() {
    let old = PseudoKey {
        prefix: "TDZAFJ".into(),
        pairs: vec![("TDZAFJ-99999".into(), "old".into())],
    };
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "v".into(),
        data_type: "Utf8".into(),
    }];
    t.rows = (0..20_000)
        .map(|i| vec![CellValue::String(format!("n{i}"))])
        .collect();
    let p = pseudonymise(&t, &[0], DEFAULT_PREFIX, Some(&old), Some(4)).unwrap();
    assert_eq!(p.key.code_of("old"), Some("TDZAFJ-99999"));
    for (c, v) in p.key.pairs.iter().filter(|(_, v)| v != "old") {
        assert_eq!(c.strip_prefix("TDZAFJ-").unwrap().len(), 6, "{c} {v}");
    }
}

#[test]
fn unsaved_edits_are_coded_and_put_back() {
    let mut t = people();
    t.set(0, 0, CellValue::String("Zoe".into()));
    let p = pseudonymise(&t, &[0], DEFAULT_PREFIX, None, Some(7)).unwrap();
    assert!(p.key.code_of("Zoe").is_some());
    assert!(p.key.code_of("Ann").is_none());
    // Applied the way the app applies it: through `set`, so the codes sit in the edit overlay.
    for (c, cells) in &p.columns {
        for (r, v) in cells.iter().enumerate() {
            t.set(r, *c, v.clone());
        }
    }
    let back = restore(&t, &[0], &p.key);
    assert_eq!(back.unknown, 0);
    assert_eq!(back.columns[0].1[0], CellValue::String("Zoe".into()));
}

#[test]
fn applying_turns_a_number_column_into_text_in_one_undo_step() {
    let mut t = people();
    let before = t.clone();
    let p = pseudonymise(&t, &[1, 2], DEFAULT_PREFIX, None, Some(7)).unwrap();
    // Two receivers and three amounts; the empty receiver is not a change.
    assert_eq!(apply_columns(&mut t, p.columns), 5);
    assert_eq!(t.columns[2].data_type, "Utf8");
    assert_eq!(columns_holding_codes(&t, &p.key), vec![1, 2]);

    let back = restore(&t, &[1, 2], &p.key);
    assert_eq!(apply_columns(&mut t, back.columns), 5);
    assert_eq!(t.get(0, 2), Some(&CellValue::String("1".into())));
    assert!(columns_holding_codes(&t, &p.key).is_empty());

    t.undo();
    t.undo();
    assert_eq!(t.columns[2].data_type, "Int64");
    assert_eq!(t.get(0, 2), before.get(0, 2));
    assert_eq!(t.get(0, 1), before.get(0, 1));
}
