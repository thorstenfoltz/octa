//! Character sets end to end: files in other character sets read through
//! the real readers, and (Task 7) written back.

use octa::data::CellValue;
use octa::formats::FormatRegistry;
use std::path::PathBuf;

fn read(path: &std::path::Path) -> octa::data::DataTable {
    let reg = FormatRegistry::new();
    reg.reader_for_path(path).unwrap().read_file(path).unwrap()
}

fn cell(t: &octa::data::DataTable, r: usize, c: usize) -> String {
    t.get(r, c).map(|v| v.to_string()).unwrap_or_default()
}

#[test]
fn a_windows_1252_csv_opens_as_a_table() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("w.csv");
    std::fs::write(
        &p,
        b"Name;Ort\nM\xfcller;K\xf6ln \x80\nGr\xfc\xdfe;M\xfcnchen\n",
    )
    .unwrap();
    let t = read(&p);
    assert_eq!(t.columns[0].name, "Name");
    assert_eq!(cell(&t, 0, 0), "Müller");
    assert_eq!(cell(&t, 0, 1), "Köln €");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

#[test]
fn a_utf16_tsv_with_a_bom_opens_as_a_table() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("u.tsv");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend("a\tb\nÖl\t2\n".encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&p, bytes).unwrap();
    let t = read(&p);
    assert_eq!(cell(&t, 0, 0), "Öl");
    assert_eq!(t.source_charset, Some("UTF-16LE"));
}

#[test]
fn a_utf16_csv_finds_its_delimiter() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("u.csv");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend("a;b\n1;2\n".encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&p, bytes).unwrap();
    let t = read(&p);
    assert_eq!(t.col_count(), 2);
}

#[test]
fn legacy_bytes_after_a_long_ascii_head_still_read() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("late.csv");
    let mut bytes = b"id,name\n".to_vec();
    // 60,000 rows of about 23 bytes: past the 1 MiB head that is sniffed.
    for i in 0..60_000 {
        bytes.extend(format!("{i},plain ascii text\n").as_bytes());
    }
    bytes.extend(b"60000,M\xfcller\n");
    assert!(bytes.len() > octa::data::encoding::SNIFF_BYTES);
    std::fs::write(&p, bytes).unwrap();
    let t = read(&p);
    assert_eq!(cell(&t, 60_000, 1), "Müller");
}

#[test]
fn a_utf8_file_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("u.csv");
    std::fs::write(&p, "a\nMüller\n").unwrap();
    let t = read(&p);
    assert_eq!(cell(&t, 0, 0), "Müller");
    assert_eq!(t.source_charset, None);
}

/// UTF-8 keeps the streaming path: the first load stops at the row cap and
/// says more rows wait, so the background chunks pick up the rest.
#[test]
fn a_utf8_csv_still_streams_under_the_row_cap() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("u.csv");
    std::fs::write(&p, "a\nMüller\nb\nc\n").unwrap();
    let bom = dir.path().join("bom.csv");
    std::fs::write(&bom, "\u{FEFF}a\nMüller\nb\nc\n").unwrap();
    let _cap = octa::formats::ThreadRowCap::new(2);
    let t = read(&p);
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.total_rows, Some(usize::MAX));
    assert_eq!(t.source_charset, None);
    // A UTF-8 byte order mark is UTF-8 too: same streaming path, mark dropped.
    let t = read(&bom);
    assert_eq!(
        (
            t.columns[0].name.as_str(),
            t.row_count(),
            t.total_rows,
            t.source_charset
        ),
        ("a", 2, Some(usize::MAX), None)
    );
}

#[test]
fn a_fixed_width_file_in_windows_1252_reads() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("w.fwf");
    std::fs::write(&p, b"name    city\nM\xfcller  K\xf6ln\n").unwrap();
    let t = read(&p);
    assert_eq!(cell(&t, 0, 0), "Müller");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

#[test]
fn forcing_a_charset_rereads_the_file_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let p: PathBuf = dir.path().join("w.csv");
    std::fs::write(&p, b"a\nM\xfcller\n").unwrap();
    // Forced UTF-8 on these bytes: the bad one is replaced, not refused.
    let as_utf8 =
        octa::formats::csv_reader::read_delimited_auto(&p, None, "CSV", Some(encoding_rs::UTF_8))
            .unwrap();
    assert_eq!(cell(&as_utf8, 0, 0), "M\u{FFFD}ller");
    assert_eq!(as_utf8.source_charset, Some("UTF-8"));
    let as_1250 = octa::formats::csv_reader::read_delimited_auto(
        &p,
        None,
        "CSV",
        Some(encoding_rs::WINDOWS_1250),
    )
    .unwrap();
    assert_eq!(cell(&as_1250, 0, 0), "Müller");
    assert_eq!(as_1250.source_charset, Some("windows-1250"));
}

#[test]
fn a_windows_1252_text_file_records_its_charset() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("w.txt");
    std::fs::write(&p, b"M\xfcller\nK\xf6ln \x80\n").unwrap();
    let t = read(&p);
    assert_eq!(cell(&t, 1, 0), "Köln €");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

/// A forced character set wins over detection: these files sniff as UTF-8.
#[test]
fn forcing_a_charset_rereads_fixed_width_and_text_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let w1252 = Some(encoding_rs::WINDOWS_1252);
    let fwf = dir.path().join("u.fwf");
    std::fs::write(&fwf, "name      city\nMüller    Köln\n").unwrap();
    let t = octa::formats::fwf_reader::read_file_as(&fwf, w1252).unwrap();
    assert_eq!(cell(&t, 0, 0), "MÃ¼ller");
    assert_eq!(t.source_charset, Some("windows-1252"));
    let txt = dir.path().join("u.txt");
    std::fs::write(&txt, "Müller\n").unwrap();
    let t = octa::formats::text_reader::read_file_as(&txt, w1252).unwrap();
    assert_eq!(cell(&t, 0, 0), "MÃ¼ller");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

/// `id;name` rows 1..=n in Windows-1252, an `é` in every name.
fn write_1252_rows(p: &std::path::Path, n: usize) {
    let mut bytes = b"id;name\n".to_vec();
    for i in 1..=n {
        bytes.extend(format!("{i};Caf").as_bytes());
        bytes.extend(format!("\u{e9} {i}\n").chars().map(|c| c as u8));
    }
    std::fs::write(p, bytes).unwrap();
}

/// A legacy file streams like a UTF-8 one: it stops at the row cap with the
/// same "more rows wait" sentinel, read from a UTF-8 copy.
#[test]
fn a_windows_1252_csv_stops_at_the_row_cap_like_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("w.csv");
    write_1252_rows(&p, 300);
    let utf8 = dir.path().join("u.csv");
    let text = std::fs::read(&p).unwrap();
    std::fs::write(&utf8, encoding_rs::WINDOWS_1252.decode(&text).0.as_bytes()).unwrap();
    // Thread-local, so the other tests in this binary keep their cap.
    let _cap = octa::formats::ThreadRowCap::new(100);
    let t = read(&p);
    let u = read(&utf8);
    assert_eq!(t.row_count(), 100);
    assert_eq!(t.total_rows, u.total_rows);
    assert!(t.total_rows.is_some());
    assert_eq!(t.source_charset, Some("windows-1252"));
    assert_eq!(t.source_path.as_deref(), Some(p.to_string_lossy().as_ref()));
    assert_eq!(cell(&t, 99, 1), "Café 100");
}

/// One background chunk of `p`: rows `skip_rows + 1 ..`, at most `max_rows`.
fn chunk(
    p: &std::path::Path,
    skip_rows: usize,
    max_rows: usize,
    num_cols: usize,
    charset: Option<&'static str>,
    resume: &octa::formats::csv_reader::ChunkResume,
) -> anyhow::Result<Vec<Vec<CellValue>>> {
    use octa::formats::csv_reader::{ChunkSink, ChunkSpec, load_csv_rows_chunk};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    let buffer = Arc::new(Mutex::new(Vec::new()));
    load_csv_rows_chunk(
        p,
        b';',
        ChunkSpec {
            skip_rows,
            max_rows,
            num_cols,
            charset,
            as_written: Vec::new(),
        },
        ChunkSink {
            buffer: buffer.clone(),
            done: Arc::new(AtomicBool::new(false)),
            exhausted: Arc::new(AtomicBool::new(false)),
            resume: resume.clone(),
        },
    )?;
    Ok(std::mem::take(&mut *buffer.lock().unwrap()))
}

/// The background chunks after a capped legacy read come from a UTF-8 copy
/// the chunk loader makes once and keeps in the resume state.
#[test]
fn background_chunks_of_a_windows_1252_csv_read_a_utf8_copy() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("w.csv");
    write_1252_rows(&p, 300);
    let first = {
        let _cap = octa::formats::ThreadRowCap::new(100);
        octa::formats::csv_reader::read_delimited_auto(&p, None, "CSV", None).unwrap()
    };
    assert_eq!(first.row_count(), 100);

    let resume: octa::formats::csv_reader::ChunkResume = Default::default();
    let names = |rows: &[Vec<CellValue>]| rows.iter().map(|r| r[1].to_string()).collect::<Vec<_>>();
    let expected = |from: usize| {
        (from..from + 100)
            .map(|i| format!("Caf\u{e9} {i}"))
            .collect::<Vec<_>>()
    };
    let state = |resume: &octa::formats::csv_reader::ChunkResume| {
        let s = resume.lock().unwrap();
        let copy = s.utf8_copy.as_deref().map(std::path::Path::to_path_buf);
        (copy, s.at.as_ref().map(|(n, _)| *n))
    };

    let rows = chunk(&p, 100, 100, 2, first.source_charset, &resume).unwrap();
    assert_eq!(names(&rows), expected(101));
    let (copy, at) = state(&resume);
    assert!(copy.is_some(), "the copy is kept for the next chunk");
    assert_eq!(at, Some(200));
    let rows = chunk(&p, 200, 100, 2, first.source_charset, &resume).unwrap();
    assert_eq!(names(&rows), expected(201));
    // The same copy, and the position read on to the end of it.
    assert_eq!(state(&resume), (copy, Some(300)));
    // A chunk follows the copy it started on, whatever charset it is given:
    // the original's 0xE9 would be refused as UTF-8.
    let rows = chunk(&p, 100, 100, 2, None, &resume).unwrap();
    assert_eq!(names(&rows), expected(101));
}

/// Forced UTF-8 on a file with a few bad bytes is no dead end: only those
/// bytes become U+FFFD, read through a copy, in the first read and in the
/// chunks after it. A valid file forced to UTF-8 stays on the plain path.
#[test]
fn forcing_utf8_replaces_only_the_damaged_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("d.csv");
    let mut bytes = "id;city;place\n".as_bytes().to_vec();
    for i in 1..=300 {
        bytes.extend(format!("{i};K\u{f6}ln;M").as_bytes());
        bytes.extend(b"\xfcnchen\n");
    }
    std::fs::write(&p, bytes).unwrap();
    let utf8 = Some(encoding_rs::UTF_8);
    let first = {
        let _cap = octa::formats::ThreadRowCap::new(100);
        octa::formats::csv_reader::read_delimited_auto(&p, None, "CSV", utf8).unwrap()
    };
    assert_eq!(first.row_count(), 100);
    assert_eq!(cell(&first, 0, 1), "K\u{f6}ln");
    assert_eq!(cell(&first, 0, 2), "M\u{FFFD}nchen");
    assert_eq!(first.source_charset, Some("UTF-8"));

    let resume: octa::formats::csv_reader::ChunkResume = Default::default();
    let rows = chunk(&p, 100, 100, 3, first.source_charset, &resume).unwrap();
    assert_eq!(rows[0][0].to_string(), "101");
    assert_eq!(rows[0][2].to_string(), "M\u{FFFD}nchen");

    let valid = dir.path().join("v.csv");
    std::fs::write(&valid, "a\nK\u{f6}ln\n").unwrap();
    let t = octa::formats::csv_reader::read_delimited_auto(&valid, None, "CSV", utf8).unwrap();
    assert_eq!(
        (cell(&t, 0, 0).as_str(), t.source_charset),
        ("K\u{f6}ln", None)
    );
}

/// A copy that cannot be made says which file and which step.
#[test]
fn a_failed_copy_names_the_file_and_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("gone.csv");
    let resume: octa::formats::csv_reader::ChunkResume = Default::default();
    let err = chunk(&p, 0, 10, 1, Some("windows-1252"), &resume).unwrap_err();
    let text = format!("{err:#}");
    assert!(
        text.contains("gone.csv") && text.contains("UTF-8 copy"),
        "{text}"
    );
}

/// The user's rule: a file that held real UTF-8 before its first bad byte is
/// damaged UTF-8, read as UTF-8 with only the bad bytes replaced.
#[test]
fn damaged_utf8_opens_as_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("mixed.csv");
    std::fs::write(&p, b"name;city\nAnna;M\xc3\xbcller\nBob;M\xfcnchen\n").unwrap();
    let t = read(&p);
    assert_eq!(cell(&t, 0, 1), "Müller");
    assert_eq!(cell(&t, 1, 1), "M\u{FFFD}nchen");
    assert_eq!(t.source_charset, Some("UTF-8"));

    let cut = dir.path().join("cut.csv");
    std::fs::write(&cut, b"name;city\nAnna;K\xc3\xb6ln\nx;Caf\xc3").unwrap();
    let t = read(&cut);
    assert_eq!(cell(&t, 1, 1), "Caf\u{FFFD}");
    assert_eq!(t.source_charset, Some("UTF-8"));

    let legacy = dir.path().join("legacy.csv");
    std::fs::write(&legacy, b"name;city\nBob;M\xfcnchen\n").unwrap();
    let t = read(&legacy);
    assert_eq!(cell(&t, 0, 1), "München");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

/// A GBK file whose first characters pass as UTF-8 by chance opens in GBK,
/// never as UTF-8 full of replacement characters.
#[test]
fn a_gbk_csv_opens_in_gbk() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("gbk.csv");
    let (bytes, _, _) = encoding_rs::GBK.encode("状态,数量\n完成,5\n");
    std::fs::write(&p, &bytes).unwrap();
    let t = read(&p);
    assert_eq!(t.columns[0].name, "状态");
    assert_eq!(cell(&t, 0, 0), "完成");
    assert_eq!(t.source_charset, Some("GBK"));
}

/// Long valid UTF-8 Chinese with one stray byte keeps its Chinese: only the
/// stray byte becomes U+FFFD.
#[test]
fn utf8_chinese_with_a_stray_byte_keeps_its_chinese() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("cjk.csv");
    let mut bytes = "名称,状态\n".to_string();
    bytes.push_str(&"中文数据,完成\n".repeat(4));
    let mut bytes = bytes.into_bytes();
    bytes.extend_from_slice(b"x,\xff\n");
    std::fs::write(&p, &bytes).unwrap();
    let t = read(&p);
    assert_eq!(t.columns[1].name, "状态");
    assert_eq!(cell(&t, 0, 0), "中文数据");
    assert_eq!(cell(&t, 4, 1), "\u{FFFD}");
    assert_eq!(t.source_charset, Some("UTF-8"));
}

/// Headless, a bad byte past the head but inside the row cap shows up while
/// reading: the re-read through the copy stops at the cap like a UTF-8 twin.
#[test]
fn a_headless_reread_stops_at_the_row_cap_like_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, munich: &[u8]| {
        let p = dir.path().join(name);
        let mut bytes = b"id;name\n".to_vec();
        let mut rows = 0;
        while bytes.len() < 3 << 19 {
            rows += 1;
            bytes.extend(format!("{rows};plain ascii text\n").as_bytes());
        }
        bytes.extend(format!("{};M", rows + 1).as_bytes());
        bytes.extend(munich);
        for i in 0..100 {
            bytes.extend(format!("{};after\n", rows + 2 + i).as_bytes());
        }
        std::fs::write(&p, bytes).unwrap();
        (p, rows)
    };
    let (legacy, rows) = write("w.csv", b"\xfcnchen\n");
    let (utf8, _) = write("u.csv", "ünchen\n".as_bytes());
    let _off = octa::data::encoding::ThreadWholeFileCheck::new(false);
    let _cap = octa::formats::ThreadRowCap::new(rows + 10);
    let t = read(&legacy);
    let u = read(&utf8);
    assert_eq!((t.row_count(), t.total_rows), (rows + 10, Some(usize::MAX)));
    assert_eq!((u.row_count(), u.total_rows), (t.row_count(), t.total_rows));
    assert_eq!(cell(&t, rows, 1), "München");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

/// 2 MiB of ASCII rows, then one Windows-1252 row.
fn write_late_1252(p: &std::path::Path) -> usize {
    let mut bytes = b"id;name\n".to_vec();
    let mut rows = 0;
    while bytes.len() < 2 << 20 {
        rows += 1;
        bytes.extend(format!("{rows};plain ascii text\n").as_bytes());
    }
    bytes.extend(format!("{};M", rows + 1).as_bytes());
    bytes.extend(b"\xfcnchen\n");
    std::fs::write(p, bytes).unwrap();
    rows
}

/// Headless reads (CLI, MCP) check the head and what they read: a capped
/// read that stops before the bad byte is plain UTF-8, a full read finds it.
#[test]
fn headless_reads_check_only_what_they_read() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("late.csv");
    let ascii_rows = write_late_1252(&p);
    let _off = octa::data::encoding::ThreadWholeFileCheck::new(false);
    {
        let _cap = octa::formats::ThreadRowCap::new(100);
        let t = read(&p);
        assert_eq!((t.row_count(), t.source_charset), (100, None));
    }
    let t = read(&p);
    assert_eq!(cell(&t, ascii_rows, 1), "München");
    assert_eq!(t.source_charset, Some("windows-1252"));
}

/// The app checks the whole file first, so even a capped read knows.
#[test]
fn the_app_checks_the_whole_file_first() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("late.csv");
    write_late_1252(&p);
    let _on = octa::data::encoding::ThreadWholeFileCheck::new(true);
    let _cap = octa::formats::ThreadRowCap::new(100);
    let t = read(&p);
    assert_eq!(
        (t.row_count(), t.source_charset),
        (100, Some("windows-1252"))
    );
}

mod writing {
    use octa::formats::FormatRegistry;
    use octa::formats::charset::{CHARSETS, encoding_for};
    use octa::formats::write_options::CsvOptions;

    fn table_of(text: &str) -> octa::data::DataTable {
        octa::data::DataTable {
            columns: vec![octa::data::ColumnInfo {
                name: "name".into(),
                data_type: "Utf8".into(),
            }],
            rows: vec![vec![octa::data::CellValue::String(text.into())]],
            ..octa::data::DataTable::empty()
        }
    }

    /// A text every listed character set can hold, per id.
    fn sample(id: &str) -> &'static str {
        match id {
            "utf-8" | "utf-8-bom" | "utf-16le" => "Müller 中 😀",
            "windows-1252" | "iso-8859-15" => "Müller €",
            "windows-1250" => "Łódź Őrség",
            "windows-1251" => "Москва",
            "windows-1253" => "Αθήνα",
            "windows-1254" => "İstanbul ğ",
            "windows-1257" => "Rīga Šiauliai",
            "shift_jis" => "東京",
            "gb18030" => "北京 😀",
            "big5" => "臺北",
            "euc-kr" => "서울",
            other => panic!("no sample for {other}"),
        }
    }

    #[test]
    fn every_charset_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        for c in CHARSETS {
            let p = dir.path().join(format!("{}.csv", c.id));
            let (encoding, bom) = octa::formats::charset::from_choice(c.id);
            let opts = CsvOptions {
                encoding,
                bom,
                ..CsvOptions::default()
            };
            octa::formats::csv_reader::write_delimited_with(
                &p,
                &table_of(sample(c.id)),
                &opts,
                b',',
            )
            .unwrap();
            let back = octa::formats::csv_reader::read_delimited_auto(
                &p,
                Some(b','),
                "CSV",
                Some(encoding_for(c.id).unwrap()),
            )
            .unwrap();
            assert_eq!(
                back.get(0, 0).unwrap().to_string(),
                sample(c.id),
                "{}",
                c.id
            );
            // And found without being told.
            let found = octa::formats::csv_reader::read_delimited_auto(&p, Some(b','), "CSV", None);
            if matches!(c.id, "utf-8" | "utf-8-bom" | "utf-16le") {
                assert_eq!(found.unwrap().get(0, 0).unwrap().to_string(), sample(c.id));
            }
        }
    }

    #[test]
    fn a_write_that_does_not_fit_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.csv");
        std::fs::write(&p, "before").unwrap();
        let opts = CsvOptions {
            encoding: "windows-1252".into(),
            ..CsvOptions::default()
        };
        let err = octa::formats::csv_reader::write_delimited_with(&p, &table_of("Őr"), &opts, b',')
            .unwrap_err();
        assert!(
            octa::formats::charset::Refusal::of(&err).is_some(),
            "{err:#}"
        );
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "before");
        let opts = CsvOptions {
            replace_unstorable: true,
            ..opts
        };
        octa::formats::csv_reader::write_delimited_with(&p, &table_of("Őr"), &opts, b',').unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"name\nOr\n");
    }

    #[test]
    fn a_text_file_is_written_in_its_charset() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.txt");
        let mut opts = octa::formats::write_options::WriteOptions::default();
        opts.csv.encoding = "windows-1252".into();
        let reg = FormatRegistry::new();
        reg.reader_for_path(&p)
            .unwrap()
            .write_file_with_options(&p, &table_of("Müller"), &opts)
            .unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"M\xfcller");
    }

    #[test]
    fn a_fixed_width_file_is_written_in_its_charset() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.fwf");
        let mut opts = octa::formats::write_options::WriteOptions::default();
        opts.csv.encoding = "windows-1252".into();
        FormatRegistry::new()
            .reader_for_path(&p)
            .unwrap()
            .write_file_with_options(&p, &table_of("M\u{fc}ller"), &opts)
            .unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert!(bytes.contains(&0xFC) && !bytes.contains(&0xC3), "{bytes:?}");
    }
}

/// `text` in each form a text file arrives in from other programs.
fn each_charset(text: &str) -> Vec<(&'static str, Vec<u8>)> {
    let utf16 = |be: bool| -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|u| if be { u.to_be_bytes() } else { u.to_le_bytes() })
            .collect()
    };
    let bom = |mark: &[u8], body: Vec<u8>| [mark.to_vec(), body].concat();
    vec![
        ("UTF-8", text.as_bytes().to_vec()),
        (
            "UTF-8 with a BOM",
            bom(b"\xEF\xBB\xBF", text.as_bytes().to_vec()),
        ),
        ("UTF-16 LE with a BOM", bom(b"\xFF\xFE", utf16(false))),
        ("UTF-16 BE with a BOM", bom(b"\xFE\xFF", utf16(true))),
        ("UTF-16 LE without a BOM", utf16(false)),
        ("UTF-16 BE without a BOM", utf16(true)),
        (
            "Windows-1252",
            encoding_rs::WINDOWS_1252.encode(text).0.into_owned(),
        ),
    ]
}

#[test]
fn every_text_format_reads_every_charset() {
    let files = [
        (
            "json",
            r#"[{"name": "José", "city": "Zürich"}, {"name": "Renée", "city": "Köln"}]"#,
        ),
        ("jsonl", "{\"name\": \"Renée\", \"city\": \"Zürich\"}\n"),
        ("yaml", "- name: Renée\n  city: Zürich\n"),
        ("toml", "[[rows]]\nname = \"Renée\"\ncity = \"Zürich\"\n"),
        (
            "xml",
            "<rows><row><name>Renée</name><city>Zürich</city></row></rows>",
        ),
        (
            "html",
            "<table><tr><th>name</th><th>city</th></tr><tr><td>Renée</td><td>Zürich</td></tr></table>",
        ),
        ("md", "| name | city |\n|---|---|\n| Renée | Zürich |\n"),
        ("csv", "name,city\nRenée,Zürich\n"),
        ("fwf", "name   city\nRenée  Zürich\n"),
        (
            "geojson",
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"Renée"},"geometry":{"type":"Point","coordinates":[8.5,47.4]}}]}"#,
        ),
        (
            "ipynb",
            r#"{"cells":[{"cell_type":"markdown","metadata":{},"source":["Renée"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (ext, text) in files {
        for (charset, bytes) in each_charset(text) {
            let p = dir.path().join(format!("t.{ext}"));
            std::fs::write(&p, bytes).unwrap();
            let reg = FormatRegistry::new();
            let t = reg
                .reader_for_path(&p)
                .unwrap()
                .read_file(&p)
                .unwrap_or_else(|e| panic!(".{ext} in {charset}: {e:#}"));
            let all: Vec<String> = (0..t.row_count())
                .flat_map(|r| (0..t.col_count()).map(move |c| (r, c)))
                .map(|(r, c)| cell(&t, r, c))
                .collect();
            assert!(
                all.iter().any(|v| v.contains("Renée")),
                ".{ext} in {charset}: {all:?}"
            );
        }
    }
}

#[test]
fn utf32_is_refused_by_name_on_every_text_format() {
    let dir = tempfile::tempdir().unwrap();
    for ext in ["csv", "json", "xml", "yaml", "txt", "fwf", "html"] {
        let p = dir.path().join(format!("t.{ext}"));
        let mut bytes = b"\xFF\xFE\0\0".to_vec();
        bytes.extend("a,b\n".chars().flat_map(|c| (c as u32).to_le_bytes()));
        std::fs::write(&p, bytes).unwrap();
        let reg = FormatRegistry::new();
        let e = reg.reader_for_path(&p).unwrap().read_file(&p).unwrap_err();
        assert!(format!("{e:#}").contains("UTF-32"), ".{ext}: {e:#}");
    }
}

#[test]
fn utf16_json_without_an_extension_is_sniffed_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("piped");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(
        "[{\"a\": \"Öl\"}]"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    std::fs::write(&p, bytes).unwrap();
    assert_eq!(octa::formats::sniff::sniff_format(&p), Some("JSON"));
}

/// What every in-place scan below holds: DuckDB reads UTF-8 only, so each
/// of these had read a Windows-1252 or UTF-16 file as damaged or not at all.
const NAMES: [&str; 3] = [
    "M\u{fc}ller",
    "Gr\u{fc}\u{df}e aus K\u{f6}ln",
    "Caf\u{e9} cr\u{e8}me",
];

fn in_charset(text: &str, how: &str) -> Vec<u8> {
    match how {
        "windows-1252" => encoding_rs::WINDOWS_1252.encode(text).0.into_owned(),
        "utf-16le" => {
            let mut out = vec![0xFF, 0xFE];
            out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            out
        }
        _ => unreachable!(),
    }
}

fn holds_every_name(t: &octa::data::DataTable, how: &str) {
    let cells: Vec<String> = (0..t.row_count())
        .flat_map(|r| (0..t.col_count()).map(move |c| (r, c)))
        .map(|(r, c)| cell(t, r, c))
        .collect();
    for name in NAMES {
        assert!(
            cells.iter().any(|c| c == name),
            "{how}: {name} missing in {cells:?}"
        );
    }
}

#[test]
fn a_large_file_scan_reads_a_legacy_or_utf16_csv_and_json_lines() {
    let dir = tempfile::tempdir().unwrap();
    for how in ["windows-1252", "utf-16le"] {
        let csv = dir.path().join(format!("{how}.csv"));
        let text = NAMES.iter().fold("name\n".to_string(), |s, n| s + n + "\n");
        std::fs::write(&csv, in_charset(&text, how)).unwrap();
        let jsonl = dir.path().join(format!("{how}.jsonl"));
        let text: String = NAMES
            .iter()
            .map(|n| format!("{{\"name\":\"{n}\"}}\n"))
            .collect();
        std::fs::write(&jsonl, in_charset(&text, how)).unwrap();
        for path in [&csv, &jsonl] {
            let large = octa::formats::large::open(path).unwrap();
            assert_eq!(large.row_count(), 3, "{}", path.display());
            holds_every_name(&large.page(0, 10, None, None).unwrap(), how);
        }
    }
}

#[test]
fn a_dataset_folder_of_legacy_or_utf16_parts_reads() {
    use octa::formats::lakehouse_reader::{detect, read_dir};
    let dir = tempfile::tempdir().unwrap();
    for how in ["windows-1252", "utf-16le"] {
        let csv = dir.path().join(format!("csv-{how}"));
        std::fs::create_dir(&csv).unwrap();
        let jsonl = dir.path().join(format!("jsonl-{how}"));
        std::fs::create_dir(&jsonl).unwrap();
        for (i, part) in [&NAMES[..1], &NAMES[1..]].iter().enumerate() {
            let text = part.iter().fold("name\n".to_string(), |s, n| s + n + "\n");
            std::fs::write(csv.join(format!("part-{i}.csv")), in_charset(&text, how)).unwrap();
            let text: String = part
                .iter()
                .map(|n| format!("{{\"name\":\"{n}\"}}\n"))
                .collect();
            std::fs::write(
                jsonl.join(format!("part-{i}.jsonl")),
                in_charset(&text, how),
            )
            .unwrap();
        }
        for folder in [&csv, &jsonl] {
            let t = read_dir(folder, detect(folder).unwrap()).unwrap();
            assert_eq!(t.row_count(), 3, "{}", folder.display());
            holds_every_name(&t, how);
        }
    }
}

#[test]
fn a_legacy_or_utf16_vcard_and_calendar_read() {
    let dir = tempfile::tempdir().unwrap();
    let vcf: String = NAMES
        .iter()
        .map(|n| format!("BEGIN:VCARD\r\nVERSION:2.1\r\nN:{n};;;\r\nFN:{n}\r\nEND:VCARD\r\n"))
        .collect();
    let ics = NAMES.iter().enumerate().fold(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n".to_string(),
        |s, (i, n)| {
            s + &format!(
                "BEGIN:VEVENT\r\nUID:{i}\r\nDTSTART:20260101T100000Z\r\nSUMMARY:{n}\r\nEND:VEVENT\r\n"
            )
        },
    ) + "END:VCALENDAR\r\n";
    for how in ["windows-1252", "utf-16le"] {
        for (ext, text) in [("vcf", &vcf), ("ics", &ics)] {
            let p = dir.path().join(format!("{how}.{ext}"));
            std::fs::write(&p, in_charset(text, how)).unwrap();
            holds_every_name(&read(&p), how);
        }
    }
}

/// `--sql --stream` and the MCP tools on a large file query a view over the
/// file itself, read through a UTF-8 copy the view keeps.
#[test]
fn a_sql_view_over_a_legacy_or_utf16_file_reads_every_row() {
    let dir = tempfile::tempdir().unwrap();
    for how in ["windows-1252", "utf-16le"] {
        let csv = dir.path().join(format!("{how}.csv"));
        let text = NAMES.iter().fold("name\n".to_string(), |s, n| s + n + "\n");
        std::fs::write(&csv, in_charset(&text, how)).unwrap();
        let mut ws = octa::sql::SqlWorkspace::new().unwrap();
        let scanned = ws.add_view_from_scan("data", &csv).unwrap();
        assert_ne!(scanned, csv, "{how} is scanned through a copy");
        ws.seal(Some(&scanned)).unwrap();
        let out = ws
            .execute("SELECT name FROM data ORDER BY name")
            .unwrap()
            .table;
        holds_every_name(&out, how);
    }
}
