use super::*;

#[test]
fn every_listed_charset_resolves_and_has_a_name() {
    for c in CHARSETS {
        assert!(encoding_for(c.id).is_some(), "{}", c.id);
        assert_ne!(crate::i18n::t_english(c.key), c.key, "missing {}", c.key);
    }
    assert_eq!(encoding_for("cp1252"), Some(encoding_rs::WINDOWS_1252));
    assert_eq!(encoding_for(UTF8_BOM), Some(encoding_rs::UTF_8));
    assert_eq!(encoding_for("klingon"), None);
}

#[test]
fn reopening_in_a_charset_is_for_text_formats() {
    for f in ["CSV", "TSV", "Fixed-Width", "Text"] {
        assert!(reopens_in_charset(f), "{f}");
    }
    for f in ["Parquet", "Excel", "JSON"] {
        assert!(!reopens_in_charset(f), "{f}");
    }
}

fn t1252() -> Target {
    Target::new("windows-1252", false).unwrap()
}

#[test]
fn fits_knows_each_charset() {
    assert!(t1252().fits('ü'));
    assert!(t1252().fits('€'));
    assert!(!t1252().fits('ő'));
    assert!(Target::new("windows-1250", false).unwrap().fits('ő'));
    assert!(Target::new("gb18030", false).unwrap().fits('😀'));
    assert!(Target::utf8().fits('😀'));
}

#[test]
fn closest_keeps_what_fits_and_simplifies_the_rest() {
    // ISO-8859-15 has none of the typographic punctuation (Windows-1252 has
    // curly quotes, the en dash and the ellipsis).
    let latin9 = Target::new("iso-8859-15", false).unwrap();
    assert_eq!(
        closest("Őrség \u{201C}x\u{201D} \u{2013} fine\u{2026} é", &latin9),
        "Orség \"x\" - fine... é"
    );
    let kept = "\u{201C}x\u{201D} \u{2013} fine\u{2026}";
    assert_eq!(closest(kept, &t1252()), kept);
    assert_eq!(closest("中😀", &t1252()), "??");
    assert_eq!(closest("\u{FB01}le", &t1252()), "file");
    // Letters with a stroke or a ligature have no NFKD form to fall back on.
    assert_eq!(
        closest("\u{141}\u{F3}d\u{17A} Wroc\u{142}aw", &t1252()),
        "L\u{F3}dz Wroclaw"
    );
    let cp1250 = Target::new("windows-1250", false).unwrap();
    assert_eq!(
        closest("\u{D8}re \u{C6}r\u{F8} \u{153}uvre", &cp1250),
        "Ore AEro oeuvre"
    );
    assert_eq!(closest("\u{110}akovo \u{131}", &t1252()), "Dakovo i");
    assert_eq!(
        closest("5 \u{20AC}", &Target::new("shift_jis", false).unwrap()),
        "5 EUR"
    );
}

#[test]
fn the_fitter_lists_and_counts_and_replaces_on_request() {
    let mut f = Fitter::new(t1252(), false);
    assert_eq!(f.fit("Müller", Some(1), Some("name")), "Müller");
    let _ = f.fit("Őr ő", Some(12), Some("name"));
    let err = f.finish().unwrap_err();
    assert_eq!(err.total, 2);
    assert_eq!(
        err.shown[0],
        Misfit {
            ch: 'Ő',
            row: Some(12),
            column: Some("name".into())
        }
    );
    let mut f = Fitter::new(t1252(), true);
    assert_eq!(f.fit("Őr", Some(1), None), "Or");
    assert!(f.finish().is_ok());
}

#[test]
fn the_list_is_capped_but_the_count_is_not() {
    let mut f = Fitter::new(t1252(), false);
    let many = "ő".repeat(SHOWN + 7);
    let _ = f.fit(&many, Some(1), None);
    let err = f.finish().unwrap_err();
    assert_eq!((err.total, err.shown.len()), (SHOWN + 7, SHOWN));
}

#[test]
fn the_encoding_writer_writes_the_bom_and_joins_split_characters() {
    use std::io::Write;
    let mut out = Vec::new();
    {
        let mut w = EncodingWriter::new(&mut out, t1252()).unwrap();
        for b in "aü".as_bytes() {
            w.write_all(&[*b]).unwrap();
        }
        w.flush().unwrap();
    }
    assert_eq!(out, b"a\xfc");
    let mut out = Vec::new();
    {
        let mut w = EncodingWriter::new(&mut out, Target::new(UTF16, false).unwrap()).unwrap();
        w.write_all("a".as_bytes()).unwrap();
    }
    assert_eq!(out, b"\xFF\xFEa\x00");
    let mut out = Vec::new();
    {
        let mut w = EncodingWriter::new(&mut out, Target::new(UTF8_BOM, false).unwrap()).unwrap();
        w.write_all("a".as_bytes()).unwrap();
    }
    assert_eq!(out, b"\xEF\xBB\xBFa");
}

#[test]
fn encode_text_numbers_lines() {
    let err = encode_text("ok\nő\n", t1252(), false).unwrap_err();
    assert_eq!(err.shown[0].row, Some(2));
    assert_eq!(encode_text("ok\nő\n", t1252(), true).unwrap(), b"ok\no\n");
}

#[test]
fn transcode_file_counts_data_rows_after_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let (src, dst) = (dir.path().join("a.csv"), dir.path().join("b.csv"));
    std::fs::write(&src, "name\nMüller\nŐr\n").unwrap();
    let err = transcode_file(&src, &dst, t1252(), false, true).unwrap_err();
    let Some(Refusal::Unstorable(u)) = Refusal::of(&err) else {
        panic!("{err:#}")
    };
    assert_eq!(u.shown[0].row, Some(2));
    transcode_file(&src, &dst, t1252(), true, true).unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"name\nM\xfcller\nOr\n");
}

#[test]
fn picker_entries_and_options_map_both_ways() {
    assert_eq!(choice_id("utf-8", true), UTF8_BOM);
    assert_eq!(choice_id("UTF-16LE", false), UTF16);
    assert_eq!(choice_id("windows-1252", false), "windows-1252");
    assert_eq!(choice_id("ISO-8859-2", false), "ISO-8859-2");
    assert_eq!(from_choice(UTF8_BOM), ("utf-8".to_string(), true));
    assert_eq!(from_choice(UTF16), (UTF16.to_string(), true));
    assert_eq!(from_choice("big5"), ("big5".to_string(), false));
    assert!(Target::new("klingon", false).is_err());
}

#[test]
fn a_refusal_is_found_in_an_error_chain() {
    let e: anyhow::Error = Unstorable {
        charset: "x".into(),
        total: 1,
        shown: vec![],
    }
    .into();
    let e = e.context("writing the file");
    assert!(matches!(Refusal::of(&e), Some(Refusal::Unstorable(_))));
}

#[test]
fn utf16_big_endian_is_written_big_endian() {
    let be = Target::new("utf-16be", false).unwrap();
    assert_eq!(be.bom_bytes(), b"\xFE\xFF");
    assert_eq!(be.encode("Ö"), vec![0x00, 0xD6]);
    assert!(be.is_unicode());
    let le = Target::new("utf-16", false).unwrap();
    assert_eq!(le.bom_bytes(), b"\xFF\xFE");
    assert_eq!(le.encode("Ö"), vec![0xD6, 0x00]);
}
