use std::io::Write;
use std::path::PathBuf;

use super::*;
use crate::formats::{partial_reads, read_table_auto};

/// A file named `name` holding `bytes`, in a folder that lives as long as the
/// first half of the answer.
fn file(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn read(name: &str, bytes: &[u8]) -> anyhow::Result<DataTable> {
    let (_dir, path) = file(name, bytes);
    read_table_auto(&path, None, u64::MAX)
}

/// What the read of these bytes says is wrong with them.
fn damage(name: &str, bytes: &[u8]) -> Vec<Damage> {
    read(name, bytes).unwrap().damage
}

fn root(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// A sample file, `None` where Git LFS left only a pointer to it.
fn sample(path: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(root(path)).unwrap();
    (!bytes.starts_with(b"version https://git-lfs")).then_some(bytes)
}

/// A dump is text until its reader is asked for by name.
fn dump(text: &str) -> Vec<Damage> {
    use crate::formats::FormatReader;
    let (_dir, path) = file("a.sql", text.as_bytes());
    let reader = crate::formats::sql_dump_reader::SqlDumpReader;
    reader.read_file(&path).unwrap().damage
}

/// The file whole says nothing, cut to `keep` bytes it says it is cut.
fn cut(name: &str, text: &str, keep: usize) {
    assert_eq!(damage(name, text.as_bytes()), [], "{name} whole");
    assert_eq!(
        damage(name, &text.as_bytes()[..keep]),
        [Damage::CutShort],
        "{name} cut"
    );
}

#[test]
fn a_csv_that_stops_inside_a_row() {
    for nl in ["\n", "\r\n"] {
        let text = |s: &str| s.replace('\n', nl);
        let end = |s: &str| damage("a.csv", text(s).as_bytes());
        assert_eq!(end("a,b,c\n1,2,3\n4,5,6\n"), []);
        // Many writers leave the last line break out.
        assert_eq!(end("a,b,c\n1,2,3\n4,5,6"), []);
        assert_eq!(end("a,b,c\n1,2,3\n4,5"), [Damage::ShortLastRow]);
        // Rows of this file are short everywhere, or it ends properly.
        assert_eq!(end("a,b,c\n1,2\n4,5"), []);
        assert_eq!(end("a,b,c\n1,2,3\n4,5\n"), []);
        // The end mark of old DOS files is no row.
        assert_eq!(end("a,b,c\n1,2,3\n4,5,6\n\u{1a}"), []);
        assert_eq!(end("a,b\n1,\"x\"\n2,\"it\"\"s"), [Damage::CutShort]);
        assert_eq!(end("a,b\n1,\"x\"\"\"\n2,\"it\"\"s\"\n"), []);
        assert_eq!(
            end("a,b\n1,x\n2,\"open\n3,z\n4,w\n"),
            [Damage::OpenQuote { line: 3 }]
        );
        // A break inside a closed quote is part of the value.
        assert_eq!(end("a,b\n1,\"two\nlines\"\n"), []);
    }
}

#[test]
fn a_quote_that_opens_after_a_value_of_two_lines() {
    let text = "a,b\n\"one\ntwo\",\"open\nrest\n";
    assert_eq!(
        damage("a.csv", text.as_bytes()),
        [Damage::OpenQuote { line: 3 }]
    );
}

#[test]
fn bytes_that_are_no_text() {
    let bad = |name: &str, before: &str, after: &str| {
        // Enough good UTF-8 that the file is UTF-8 with a fault, not Latin-1.
        let mut bytes = before.replace('#', &"äöü€".repeat(40)).into_bytes();
        bytes.extend([0xff, 0xfe, 0xff]);
        bytes.extend(after.as_bytes());
        damage(name, &bytes)
    };
    for (name, before, after) in [
        ("a.csv", "a,b\n1,#\n2,x", "\n"),
        ("a.json", "[{\"a\":\"#\"},{\"a\":\"x", "\"}]"),
        ("a.jsonl", "{\"a\":\"#\"}\n{\"a\":\"x", "\"}\n"),
        ("a.xml", "<r><i><a>#</a></i><i><a>x", "</a></i></r>"),
        ("a.yaml", "- a: '#'\n- a: 'x", "'\n"),
        ("a.toml", "[[i]]\na = '#'\n[[i]]\na = 'x", "'\n"),
        (
            "a.html",
            "<table><tr><td>#</td></tr><tr><td>x",
            "</td></tr></table>",
        ),
    ] {
        assert_eq!(bad(name, before, after), [Damage::BadBytes], "{name}");
    }
}

#[test]
fn text_files_that_stop_early() {
    let xml = "<list><item><a>1</a></item><item><a>2</a></item></list>";
    cut("a.xml", xml, xml.len() - 12);
    // Between two tags too.
    cut("a.xml", xml, xml.find("</list>").unwrap());
    // What is there is shown.
    let (rows, _) = xml.split_at(xml.len() - 12);
    assert_eq!(read("a.xml", rows.as_bytes()).unwrap().row_count(), 2);

    let html = "<html><body><table><tr><th>a</th></tr><tr><td>1</td></tr><tr><td>2</td></tr></table></body></html>";
    cut("a.html", html, html.find("</table").unwrap());
    // A forgotten end tag in a page that goes on is no damage.
    assert_eq!(
        damage("a.html", html.replace("</table>", "").as_bytes()),
        []
    );

    let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nEND:VCARD\r\n";
    cut("a.vcf", &card.repeat(2), card.len() + 38);
    let lost = card.replace("END:VCARD\r\n", "") + card;
    assert_eq!(damage("a.vcf", lost.as_bytes()), [Damage::LeftOut(1)]);

    let event = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:x\r\nDTSTART:20240102T030405Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    cut("a.ics", event, event.find("END:VCAL").unwrap());

    let mail = "From: a@example.com\r\nTo: b@example.com\r\nSubject: x\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nHello\r\n--b1--\r\n";
    cut("a.eml", mail, mail.find("--b1--").unwrap());
    let mbox = format!("From a@example.com Mon Jan  1 00:00:00 2024\r\n{mail}\r\n");
    cut("a.mbox", &mbox, mbox.find("--b1--").unwrap());
}

#[test]
fn sql_dumps_that_stop_early() {
    let cut = |text: &str, keep: usize| {
        assert_eq!(dump(text), [], "{text}");
        assert_eq!(dump(&text[..keep]), [Damage::CutShort], "{text} at {keep}");
    };
    let sql = "CREATE TABLE t (a INTEGER, b TEXT);\nINSERT INTO t VALUES (1,'x');\nINSERT INTO t VALUES (2,'y');\n";
    cut(sql, sql.len() - 6);
    let mysql = format!("-- MySQL dump 10.13\n\n{sql}\n-- Dump completed on 2024-01-02\n");
    cut(&mysql, mysql.find("-- Dump").unwrap());
    let pg = "--\n-- PostgreSQL database dump\n--\n\nCREATE TABLE t (a integer, b text);\n\nCOPY t (a, b) FROM stdin;\n1\tx\n2\ty\n\\.\n\n--\n-- PostgreSQL database dump complete\n--\n";
    cut(pg, pg.find("2\ty").unwrap());
    cut(
        pg,
        pg.find("\n--\n-- PostgreSQL database dump complete")
            .unwrap(),
    );
}

#[test]
fn a_database_shorter_than_it_says() {
    let (_dir, path) = file("a.sqlite", b"");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE t (a TEXT)").unwrap();
    for _ in 0..200 {
        conn.execute("INSERT INTO t VALUES (hex(randomblob(100)))", [])
            .unwrap();
    }
    drop(conn);
    let whole = std::fs::read(&path).unwrap();
    assert_eq!(damage("a.sqlite", &whole), []);
    let said = read("a.sqlite", &whole[..whole.len() - 4096]);
    // SQLite refuses some cuts itself, in its own words.
    match said {
        Ok(table) => assert_eq!(table.damage, [Damage::CutShort]),
        Err(e) => assert!(format!("{e:#}").starts_with(&t("damage.refused")), "{e:#}"),
    }
}

/// One bit of a workbook's parts is wrong. Its text used to come out wrong, or
/// its rows not at all, without a word.
#[test]
fn a_workbook_whose_checksums_do_not_match() {
    let (_dir, path) = file("a.xlsx", b"");
    let mut book = rust_xlsxwriter::Workbook::new();
    let sheet = book.add_worksheet();
    for row in 0..500 {
        sheet.write(row, 0, format!("text {row}")).unwrap();
        sheet.write(row, 1, row * 7919 % 1000).unwrap();
    }
    book.save(&path).unwrap();
    let whole = std::fs::read(&path).unwrap();
    assert_eq!(damage("a.xlsx", &whole), []);

    for part in ["xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"] {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&whole)).unwrap();
        let entry = zip.by_name(part).unwrap();
        let start = entry.data_start().unwrap() as usize;
        let len = entry.compressed_size() as usize;
        drop(entry);
        let mut told = 0;
        for at in (start + len / 4..start + len).step_by(len / 23) {
            let mut bytes = whole.clone();
            bytes[at] ^= 0x10;
            match read("a.xlsx", &bytes) {
                Ok(table) => {
                    assert_eq!(table.damage, [Damage::Checksum], "{part} at {at}");
                    told += 1;
                }
                Err(e) => assert!(!format!("{e:#}").is_empty()),
            }
        }
        assert!(told > 0, "{part}: no damaged copy opened");
    }

    // The list of sheets cannot be found: this was an empty table.
    let name = b"xl/workbook.xml";
    let at = whole.windows(name.len()).rposition(|w| w == name).unwrap();
    let mut bytes = whole;
    bytes[at + 5] ^= 0x01;
    let said = format!("{:#}", read("a.xlsx", &bytes).unwrap_err());
    assert!(said.starts_with(&t("damage.refused")), "{said}");
}

#[test]
fn samples_cut_or_changed() {
    if let Some(tar) = sample("samples/archives/menu.tar") {
        // The two blocks of zeros at the end and the padding behind them.
        let end = tar.iter().rposition(|&b| b != 0).unwrap() / 512 * 512 + 512;
        assert_eq!(damage("a.tar", &tar[..end]), [Damage::CutShort]);
    }
    if let Some(xpt) = sample("samples/tables/products.xpt") {
        assert_eq!(damage("a.xpt", &xpt[..xpt.len() - 100]), [Damage::CutShort]);
    }
    if let Some(olm) = sample("samples/mail/sample.olm") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&olm)).unwrap();
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut text = Vec::new();
            std::io::copy(&mut entry, &mut text).unwrap();
            if name.contains("message") {
                text.truncate(text.len() / 2);
            }
            out.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(&text).unwrap();
        }
        let bytes = out.finish().unwrap().into_inner();
        let said = damage("a.olm", &bytes);
        assert!(matches!(said[..], [Damage::LeftOut(_)]), "{said:?}");
    }
}

#[test]
fn a_page_checksum_of_a_parquet_file() {
    // Written by pyarrow, as Spark and Databricks do it: the Rust writer has
    // no page checksums.
    let whole = std::fs::read(root("tests/fixtures/page_checksums.parquet")).unwrap();
    assert_eq!(damage("a.parquet", &whole), []);
    let mut changed = whole;
    changed[100] ^= 0x01;
    assert_eq!(damage("a.parquet", &changed), [Damage::Checksum]);
}

/// A warning on a file that is all there would be worse than none.
#[test]
fn no_whole_file_is_called_damaged() {
    let mut folders = vec![root("samples"), root("tests/fixtures")];
    let mut read = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(table) = read_table_auto(&path, None, u64::MAX) {
                assert_eq!(table.damage, [], "{}", path.display());
                read += 1;
            }
        }
    }
    assert!(read > 50, "only {read} files read");
}

#[test]
fn a_refusal_says_in_plain_words_that_the_file_is_damaged() {
    let plain = t("damage.refused");
    for (name, bytes) in [
        ("a.xlsx", &b"PK\x03\x04 and then nothing"[..]),
        ("a.parquet", b"PAR1 and then nothing"),
        ("a.json", b"[{\"a\": 1}, {\"a\":"),
    ] {
        let said = format!("{:#}", read(name, bytes).unwrap_err());
        assert!(said.starts_with(&plain), "{name}: {said}");
    }
    // Every other error stays as it is.
    let other = explained(anyhow::anyhow!("no such table"));
    assert_eq!(format!("{other:#}"), "no such table");
}

#[test]
fn the_note_names_the_file_for_the_command_line() {
    let (_dir, path) = file("short.csv", b"a,b,c\n1,2,3\n4,5");
    partial_reads::take_damage();
    let table = read_table_auto(&path, None, u64::MAX).unwrap();
    let notes = partial_reads::take_damage();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("short.csv"), "{notes:?}");
    assert!(notes[0].contains(&note(&table).unwrap()), "{notes:?}");
    assert_eq!(partial_reads::take_damage(), Vec::<String>::new());
    assert_eq!(
        note_before(&table, Some("Other.".into())).unwrap(),
        format!("{} Other.", t("damage.short_last_row"))
    );
}
