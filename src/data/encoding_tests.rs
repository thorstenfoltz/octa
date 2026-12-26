//! Unit tests for [`encoding`](encoding). Split out of the source file; included
//! back via `#[path]` so it stays an inner `tests` module with access to the
//! parent module's private items.

use super::*;

#[test]
fn plain_utf8_is_passthrough() {
    let (s, enc) = decode_bytes("héllo".as_bytes());
    assert_eq!(s, "héllo");
    assert_eq!(enc, "UTF-8");
}

#[test]
fn windows_1252_is_detected() {
    // 0xE9 is 'é' in Windows-1252 / Latin-1 but invalid lone UTF-8.
    let bytes = b"caf\xe9 r\xe9sum\xe9 na\xefve text here";
    let (s, _enc) = decode_bytes(bytes);
    assert!(s.contains("café"), "decoded: {s}");
    assert!(
        !s.contains('\u{FFFD}'),
        "should not contain replacement chars"
    );
}

#[test]
fn utf16le_bom_is_decoded() {
    // "Hi" in UTF-16LE with BOM.
    let bytes = [0xFF, 0xFE, b'H', 0x00, b'i', 0x00];
    let (s, enc) = decode_bytes(&bytes);
    assert_eq!(s, "Hi");
    assert_eq!(enc, "UTF-16LE");
}

#[test]
fn utf8_bom_is_stripped() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(b"data");
    let (s, _enc) = decode_bytes(&bytes);
    assert_eq!(s, "data");
}

#[test]
fn sniff_reads_a_bom_utf8_and_a_legacy_guess() {
    assert_eq!(sniff(b"\xFF\xFEa\x00"), encoding_rs::UTF_16LE);
    assert_eq!(sniff("Müller".as_bytes()), encoding_rs::UTF_8);
    // A full head cut inside the two bytes of ü is still UTF-8 ...
    let mut cut = vec![b'a'; SNIFF_BYTES - 1];
    cut.push("ü".as_bytes()[0]);
    assert_eq!(sniff(&cut), encoding_rs::UTF_8);
    // ... a shorter head is the whole file, so the same end is not.
    assert_ne!(sniff(&"Mü".as_bytes()[..2]), encoding_rs::UTF_8);
    let legacy = b"Name;Ort\nM\xfcller;K\xf6ln\nGr\xfc\xdfe;M\xfcnchen \x80\n";
    assert_eq!(sniff(legacy), encoding_rs::WINDOWS_1252);
}

#[test]
fn decode_with_honours_a_forced_charset_and_drops_the_bom() {
    let (text, used) = decode_with(b"M\xfcller", Some(encoding_rs::WINDOWS_1252));
    assert_eq!((text.as_str(), used), ("Müller", encoding_rs::WINDOWS_1252));
    let (text, used) = decode_with(b"\xEF\xBB\xBFabc", None);
    assert_eq!((text.as_str(), used), ("abc", encoding_rs::UTF_8));
}

#[test]
fn transcode_to_utf8_writes_utf8_without_the_bom() {
    let dir = tempfile::tempdir().unwrap();
    let (src, dst) = (dir.path().join("a.csv"), dir.path().join("b.csv"));
    std::fs::write(&src, b"a\nM\xfcller \x80\n").unwrap();
    transcode_to_utf8(&src, &dst, encoding_rs::WINDOWS_1252).unwrap();
    assert_eq!(std::fs::read_to_string(&dst).unwrap(), "a\nMüller €\n");
}

#[test]
fn read_to_string_as_honours_a_label_and_detects_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.txt");
    std::fs::write(&p, b"M\xfcller").unwrap();
    // 0xFC is ь in Windows-1251: the label decides, not detection.
    assert_eq!(
        read_to_string_as(&p, Some("windows-1251")).unwrap(),
        "Mьller"
    );
    assert_eq!(read_to_string_as(&p, None).unwrap(), "Müller");
}

const WHOLE: u64 = u64::MAX;
const HEAD: u64 = SNIFF_BYTES as u64;

#[test]
fn legacy_charset_finds_one_late_byte_past_the_head_and_many_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("late.csv");
    let mut bytes = vec![b'a'; 3 << 20];
    bytes.extend(b"\xe9\n");
    std::fs::write(&p, bytes).unwrap();
    // ASCII before the bad byte: chardetng decides.
    assert_eq!(
        legacy_charset(&p, WHOLE).unwrap(),
        Some(encoding_rs::WINDOWS_1252)
    );
    // A headless read checks only the head, which is clean.
    assert_eq!(legacy_charset(&p, HEAD).unwrap(), None);
}

#[test]
fn legacy_charset_carries_a_character_across_a_chunk_edge() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("edges.csv");
    let mut bytes = vec![b'a'; (1 << 20) + (3 << 16)];
    // `é` split across every edge a chunked check could have.
    for edge in [
        1 << 16,
        1 << 20,
        (1 << 20) + (1 << 16),
        (1 << 20) + (2 << 16),
    ] {
        bytes[edge - 1..edge + 1].copy_from_slice("é".as_bytes());
    }
    std::fs::write(&p, &bytes).unwrap();
    assert_eq!(legacy_charset(&p, WHOLE).unwrap(), None);
    // Cut at the limit is only cut, not damage.
    assert_eq!(legacy_charset(&p, HEAD).unwrap(), None);
    // A file ending inside a sequence is damaged UTF-8: real UTF-8 came first.
    bytes.push("é".as_bytes()[0]);
    std::fs::write(&p, &bytes).unwrap();
    assert_eq!(legacy_charset(&p, WHOLE).unwrap(), Some(encoding_rs::UTF_8));
}

#[test]
fn legacy_charset_calls_damaged_utf8_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("mixed.csv");
    std::fs::write(&p, b"a;M\xc3\xbcller\nb;M\xfcnchen\n").unwrap();
    assert_eq!(legacy_charset(&p, WHOLE).unwrap(), Some(encoding_rs::UTF_8));
    std::fs::write(&p, b"a;Miller\nb;M\xfcnchen\n").unwrap();
    assert_eq!(
        legacy_charset(&p, WHOLE).unwrap(),
        Some(encoding_rs::WINDOWS_1252)
    );
}

/// A double-byte file passes a pair or two as UTF-8 by chance (`状态` in GBK
/// is `d7 b4 cc ac`, two valid UTF-8 sequences): still GBK, not damage.
#[test]
fn legacy_charset_keeps_a_double_byte_file_in_its_charset() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("gbk.csv");
    let (bytes, _, _) = encoding_rs::GBK.encode("状态,数量\n完成,5\n");
    std::fs::write(&p, &bytes).unwrap();
    assert_eq!(legacy_charset(&p, WHOLE).unwrap(), Some(encoding_rs::GBK));
    assert_eq!(legacy_charset(&p, HEAD).unwrap(), Some(encoding_rs::GBK));
}

/// A long run of real UTF-8 before one stray byte is damaged UTF-8, whatever
/// chardetng makes of the bytes.
#[test]
fn legacy_charset_calls_a_long_utf8_text_with_a_stray_byte_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("cjk.csv");
    // 20 CJK characters, then one byte that is never UTF-8.
    let mut bytes = "名称,状态\n".repeat(5).into_bytes();
    bytes.extend_from_slice(b"x,\xff\n");
    std::fs::write(&p, &bytes).unwrap();
    assert_eq!(legacy_charset(&p, WHOLE).unwrap(), Some(encoding_rs::UTF_8));
}

#[test]
fn legacy_charset_reads_byte_order_marks() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("bom.csv");
    std::fs::write(&p, b"\xEF\xBB\xBFa\n\xc3\xa9\n").unwrap();
    assert_eq!(legacy_charset(&p, WHOLE).unwrap(), None);
    std::fs::write(&p, b"\xFF\xFEa\x00").unwrap();
    assert_eq!(
        legacy_charset(&p, WHOLE).unwrap(),
        Some(encoding_rs::UTF_16LE)
    );
}

#[test]
fn the_whole_file_check_is_off_unless_switched_on() {
    assert!(!check_whole_file());
    {
        let _on = ThreadWholeFileCheck::new(true);
        assert!(check_whole_file());
    }
    assert!(!check_whole_file());
}

fn utf16(text: &str, big_endian: bool) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|u| {
            if big_endian {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            }
        })
        .collect()
}

#[test]
fn utf16_without_a_bom_is_told_by_its_nuls() {
    for text in [
        "name,city\nJose,Zurich\n",
        "name,city\nИван,Москва\n",
        "name,city\n张伟,北京市\n",
    ] {
        let (s, enc) = decode_bytes(&utf16(text, false));
        assert_eq!((s.as_str(), enc), (text, "UTF-16LE"));
        let (s, enc) = decode_bytes(&utf16(text, true));
        assert_eq!((s.as_str(), enc), (text, "UTF-16BE"));
        assert_eq!(sniff(&utf16(text, true)), encoding_rs::UTF_16BE);
    }
}

#[test]
fn nuls_on_both_sides_are_not_utf16() {
    // UTF-8 padded with NULs, and UTF-32: NULs fall on both sides.
    let (_, enc) = decode_bytes(b"a,b\n1,2\n\0\0\0\0\0\0\0\0");
    assert_eq!(enc, "UTF-8");
    let utf32: Vec<u8> = "a,b\n1,2\n"
        .chars()
        .flat_map(|c| (c as u32).to_le_bytes())
        .collect();
    assert_ne!(sniff(&utf32), encoding_rs::UTF_16LE);
    // A lone NUL in UTF-8 text is not a pattern.
    assert_eq!(decode_bytes(b"Name;Ort\nM\0ller;Koeln\n").1, "UTF-8");
}

#[test]
fn utf32_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bom) in [("le", &b"\xFF\xFE\0\0"[..]), ("be", &b"\0\0\xFE\xFF"[..])] {
        let p = dir.path().join(name);
        let mut bytes = bom.to_vec();
        bytes.extend_from_slice(b"a\0\0\0");
        std::fs::write(&p, &bytes).unwrap();
        let e = read_to_string_detected(&p).unwrap_err();
        assert!(e.to_string().contains("UTF-32"), "{e}");
        assert!(legacy_charset(&p, u64::MAX).is_err());
    }
    // A UTF-16 mark alone is still UTF-16.
    assert!(refuse_utf32(b"\xFF\xFEa\0").is_ok());
}

#[test]
fn a_markup_file_is_read_in_the_charset_it_declares() {
    // Latin-9: 0xA4 is the euro sign, which a guess reads as Latin-1's currency sign.
    let xml = b"<?xml version=\"1.0\" encoding=\"ISO-8859-15\"?>\n<p>12 \xa4</p>";
    assert!(decode_bytes(xml).0.contains("12 \u{20ac}"));
    let html = b"<html><head><meta charset='iso-8859-15'></head><td>\xa4</td></html>";
    assert!(decode_bytes(html).0.contains("<td>\u{20ac}</td>"));
    // Valid UTF-8 beats a wrong declaration ...
    let mislabelled = "<?xml version=\"1.0\" encoding=\"windows-1252\"?><p>Müller</p>";
    assert!(decode_bytes(mislabelled.as_bytes()).0.contains("Müller"));
    // ... and a file that is not markup is never taken at its word.
    let csv = b"note,charset=utf-8\nM\xfcller \x80,K\xf6ln\n";
    assert_eq!(decode_bytes(csv).1, "windows-1252");
}

/// One bad byte in a UTF-8 file turned every umlaut of it into two letters.
#[test]
fn damaged_utf8_is_decoded_as_utf8() {
    let (text, charset) = decode_bytes(b"M\xc3\xbcller\nM\xfcnchen\n");
    assert_eq!(
        (text.as_str(), charset),
        ("Müller\nM\u{fffd}nchen\n", "UTF-8")
    );
    let (text, charset) = decode_bytes(b"Miller\nM\xfcnchen\n");
    assert_eq!(
        (text.as_str(), charset),
        ("Miller\nMünchen\n", "windows-1252")
    );
}
