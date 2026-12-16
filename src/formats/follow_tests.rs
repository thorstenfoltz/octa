use std::io::Write;

use super::*;

fn file(content: &str) -> tempfile::NamedTempFile {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(content.as_bytes()).unwrap();
    f.flush().unwrap();
    f
}

fn append(f: &mut tempfile::NamedTempFile, s: &str) {
    f.as_file_mut().write_all(s.as_bytes()).unwrap();
    f.flush().unwrap();
}

#[test]
fn growth_hands_over_only_the_new_complete_lines() {
    let mut f = file("a,b\n1,2\n");
    let mut st = FollowState::start(f.path(), None).unwrap();
    assert_eq!(st.step(f.path(), 1 << 20).unwrap(), FollowStep::Unchanged);
    append(&mut f, "3,4\n5,6\n");
    assert_eq!(
        st.step(f.path(), 1 << 20).unwrap(),
        FollowStep::Appended("3,4\n5,6\n".into())
    );
    assert_eq!(st.step(f.path(), 1 << 20).unwrap(), FollowStep::Unchanged);
}

#[test]
fn a_half_written_line_waits_for_its_end() {
    let mut f = file("a\n");
    let mut st = FollowState::start(f.path(), None).unwrap();
    append(&mut f, "x");
    assert_eq!(st.step(f.path(), 1 << 20).unwrap(), FollowStep::Unchanged);
    append(&mut f, "yz\nnext");
    assert_eq!(
        st.step(f.path(), 1 << 20).unwrap(),
        FollowStep::Appended("xyz\n".into())
    );
}

#[test]
fn a_shrunk_file_reloads() {
    let f = file("a\nb\nc\n");
    let mut st = FollowState::start(f.path(), None).unwrap();
    std::fs::write(f.path(), "a\n").unwrap();
    assert_eq!(st.step(f.path(), 1 << 20).unwrap(), FollowStep::Reload);
}

#[test]
fn a_replaced_file_reloads_even_when_it_grew() {
    let f = file("a\nb\n");
    let mut st = FollowState::start(f.path(), None).unwrap();
    std::fs::write(f.path(), "x\ny\nz\n").unwrap();
    assert_eq!(st.step(f.path(), 1 << 20).unwrap(), FollowStep::Reload);
}

#[test]
fn a_big_burst_arrives_in_slices() {
    let mut f = file("h\n");
    let mut st = FollowState::start(f.path(), None).unwrap();
    append(&mut f, "1\n2\n3\n");
    assert_eq!(
        st.step(f.path(), 4).unwrap(),
        FollowStep::Appended("1\n2\n".into())
    );
    assert_eq!(
        st.step(f.path(), 4).unwrap(),
        FollowStep::Appended("3\n".into())
    );
}

#[test]
fn the_first_line_drops_a_bom_and_the_line_break() {
    let f = file("\u{feff}a;b\r\n1;2\r\n");
    assert_eq!(first_line(f.path(), encoding_rs::UTF_8).unwrap(), "a;b");
}

fn bytes_file(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(bytes).unwrap();
    f.flush().unwrap();
    f
}

fn append_bytes(f: &mut tempfile::NamedTempFile, b: &[u8]) {
    f.as_file_mut().write_all(b).unwrap();
    f.flush().unwrap();
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// New lines are read in the tab's character set, not as UTF-8.
#[test]
fn appended_lines_are_read_in_the_files_charset() {
    let mut f = bytes_file(b"name\nCaf\xe9\n");
    let mut st = FollowState::start(f.path(), Some("windows-1252")).unwrap();
    append_bytes(&mut f, b"M\xfcller\n");
    assert_eq!(
        st.step(f.path(), 1 << 20).unwrap(),
        FollowStep::Appended("M\u{fc}ller\n".into())
    );
}

/// UTF-16 is told from the file itself when the tab names no set. A unit
/// cut between two checks waits, and the 0x0A byte inside U+4E0A is no line
/// break.
#[test]
fn utf16_lines_are_found_by_character_not_by_byte() {
    let mut head = vec![0xFF, 0xFE];
    head.extend(utf16le("a,b\n"));
    let mut f = bytes_file(&head);
    let mut st = FollowState::start(f.path(), None).unwrap();
    assert_eq!(st.encoding, encoding_rs::UTF_16LE);
    assert_eq!(first_line(f.path(), st.encoding).unwrap(), "a,b");
    append_bytes(&mut f, &utf16le("\u{4E0A},\u{fc}\n"));
    assert_eq!(st.step(f.path(), 3).unwrap(), FollowStep::Unchanged);
    assert_eq!(
        st.step(f.path(), 1 << 20).unwrap(),
        FollowStep::Appended("\u{4E0A},\u{fc}\n".into())
    );
}

#[test]
fn the_first_line_is_read_in_the_files_charset() {
    let f = bytes_file(b"Gr\xf6\xdfe;Preis\n1;2\n");
    assert_eq!(
        first_line(f.path(), encoding_rs::WINDOWS_1252).unwrap(),
        "Gr\u{f6}\u{df}e;Preis"
    );
}
