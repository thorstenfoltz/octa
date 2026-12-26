//! Best-effort text decoding for non-UTF-8 files.
//!
//! Real-world text exports (especially from non-English Windows tools) are
//! often Windows-1252 / Latin-1 or UTF-16 with a BOM rather than UTF-8. Reading
//! them with `String::from_utf8` fails outright, and `from_utf8_lossy` fills the
//! file with U+FFFD replacement characters. This module sniffs a BOM first,
//! takes the UTF-8 fast path when the bytes are already valid UTF-8, and
//! otherwise detects the encoding with `chardetng` and decodes via
//! `encoding_rs`, so such files open as readable text.

use encoding_rs::Encoding;
use std::path::Path;

/// How many leading bytes decide a file's character set.
pub const SNIFF_BYTES: usize = 1 << 20;

/// The character set of a file from its first bytes: a byte order mark
/// decides, bytes that are valid UTF-8 are UTF-8, anything else is
/// chardetng's guess. A head of exactly [`SNIFF_BYTES`] was cut off the file,
/// so one UTF-8 sequence cut at its end still counts as UTF-8; a shorter
/// head is the whole file and has to be valid to the last byte.
pub fn sniff(head: &[u8]) -> &'static Encoding {
    if let Some(enc) = marked(head) {
        return enc;
    }
    match std::str::from_utf8(head) {
        Ok(_) => encoding_rs::UTF_8,
        Err(e) if e.error_len().is_none() && head.len() == SNIFF_BYTES => encoding_rs::UTF_8,
        Err(_) => guess(head),
    }
}

/// The character set a byte order mark names, or UTF-16 without one told by
/// its NUL bytes ([`utf16_without_bom`]).
fn marked(head: &[u8]) -> Option<&'static Encoding> {
    Encoding::for_bom(head)
        .map(|(enc, _)| enc)
        .or_else(|| utf16_without_bom(head))
}

/// UTF-16 without a byte order mark, told by where its NUL bytes fall. Every
/// ASCII character (digits, spaces, delimiters, line breaks) is a NUL beside
/// its byte in UTF-16, always on the same side; UTF-8 text holds no NUL, and
/// in UTF-32 or binary data they fall on both sides. chardetng never guesses
/// UTF-16, and ASCII-only UTF-16 even passes as valid UTF-8.
///
/// ponytail: text with fewer than one ASCII character in eight (CJK prose,
/// no delimiters) is not told; Reopen as > Character set reads it.
fn utf16_without_bom(head: &[u8]) -> Option<&'static Encoding> {
    let (pairs, _) = head[..head.len().min(4096)].as_chunks::<2>();
    let n = pairs.len();
    let (mut first, mut second) = (0, 0);
    for [a, b] in pairs {
        first += usize::from(*a == 0);
        second += usize::from(*b == 0);
    }
    // A NUL on the other side is rare but real: U+0100, U+4E00 and every
    // other character ending in a zero byte.
    let side = |nul: usize, other: usize| n >= 2 && nul * 8 >= n && other * 8 <= nul;
    if side(second, first) {
        Some(encoding_rs::UTF_16LE)
    } else if side(first, second) {
        Some(encoding_rs::UTF_16BE)
    } else {
        None
    }
}

/// `Err` for UTF-32 text, by its byte order mark: `encoding_rs` has no
/// UTF-32, and the little-endian mark starts like UTF-16's, so without this
/// the file would read as UTF-16 full of NULs.
///
/// ponytail: UTF-32 without a mark reads as text full of NULs; it is
/// rarer still.
pub fn refuse_utf32(head: &[u8]) -> std::io::Result<()> {
    if head.starts_with(b"\xFF\xFE\0\0") || head.starts_with(b"\0\0\xFE\xFF") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the file is UTF-32 text, which Octa cannot read. Save it as UTF-8 or UTF-16 first",
        ));
    }
    Ok(())
}

/// [`declared_charset`] for reading: a declared UTF-16 is ignored, a real
/// one has NULs, found before this is asked.
fn declared(bytes: &[u8]) -> Option<&'static Encoding> {
    declared_charset(bytes).filter(|e| *e != encoding_rs::UTF_16LE && *e != encoding_rs::UTF_16BE)
}

/// The character set a markup file declares in its first kilobyte: an XML
/// declaration's `encoding="..."` or an HTML `charset=...`. Only for a file
/// that starts with `<`, so a CSV that mentions a charset is never taken at
/// its word.
pub fn declared_charset(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = &bytes[..bytes.len().min(1024)];
    if head.trim_ascii_start().first() != Some(&b'<') {
        return None;
    }
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let at = ["encoding=", "charset="]
        .iter()
        .find_map(|key| text.find(key).map(|i| i + key.len()))?;
    let label: String = text[at..]
        .trim_start_matches(['"', '\'', ' '])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
        .collect();
    Encoding::for_label(label.as_bytes())
}

/// chardetng's guess. chardetng 1.0 replaced the implicit/bool guessing
/// parameters with typed enums. `Allow` on both preserves the 0.1 behaviour:
/// ISO-2022-JP was always a candidate there, and UTF-8 was permitted via
/// `guess(None, true)`. Both are right for a local file viewer, the `Deny`
/// variants exist for web browsers, which must not let page content depend
/// on sniffing.
pub(crate) fn guess(bytes: &[u8]) -> &'static Encoding {
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
    detector.feed(bytes, true);
    detector.guess(None, chardetng::Utf8Detection::Allow)
}

/// [`sniff`] over the first [`SNIFF_BYTES`] of `path`.
pub fn sniff_file(path: &Path) -> std::io::Result<&'static Encoding> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)?;
    Ok(sniff(&head))
}

/// Whether [`legacy_charset`] is asked about the whole file before a CSV/TSV
/// read. The app turns it on: it loads the rest later and saves all of it
/// back. Off for the CLI and MCP, which check only what they read.
/// `OctaApp::new` sets it for the whole process and nothing resets it, so in
/// the bin test process it may be on: a test that cares uses
/// [`ThreadWholeFileCheck`].
static CHECK_WHOLE_FILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// See [`ThreadWholeFileCheck`].
    static THREAD_WHOLE_FILE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Switch the whole-file check on or off for the process.
pub fn set_check_whole_file(on: bool) {
    CHECK_WHOLE_FILE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether reads check the whole file first: this thread's override, else
/// the process switch.
pub fn check_whole_file() -> bool {
    THREAD_WHOLE_FILE
        .with(std::cell::Cell::get)
        .unwrap_or_else(|| CHECK_WHOLE_FILE.load(std::sync::atomic::Ordering::Relaxed))
}

/// Overrides the whole-file check on this thread for as long as it lives,
/// as `formats::ThreadRowCap` does for the row cap.
pub struct ThreadWholeFileCheck(());

impl ThreadWholeFileCheck {
    pub fn new(on: bool) -> Self {
        THREAD_WHOLE_FILE.with(|c| c.set(Some(on)));
        Self(())
    }
}

impl Drop for ThreadWholeFileCheck {
    fn drop(&mut self) {
        THREAD_WHOLE_FILE.with(|c| c.set(None));
    }
}

/// Valid multi-byte UTF-8 characters before the first bad byte that make a
/// file damaged UTF-8 whatever chardetng says: a double-byte legacy file
/// (GBK, Shift_JIS) passes a pair or two as UTF-8 by chance, never sixteen.
const DAMAGED_UTF8_RUN: usize = 16;

/// Lead bytes: one per valid multi-byte character.
fn leads(valid: &[u8]) -> usize {
    valid.iter().filter(|&&b| b >= 0xC0).count()
}

/// The character set of bytes that are not UTF-8 after `multibyte` characters
/// that were.
fn damaged(multibyte: usize, window: &[u8]) -> &'static Encoding {
    if multibyte >= DAMAGED_UTF8_RUN {
        return encoding_rs::UTF_8;
    }
    let g = guess(window);
    if multibyte > 0 && g.is_single_byte() {
        encoding_rs::UTF_8
    } else {
        g
    }
}

/// The character set of the first `limit` bytes of a file when they are not
/// UTF-8, `None` when they are. A UTF-8 BOM is UTF-8; a UTF-16 BOM is legacy.
/// Otherwise the bytes are checked for UTF-8 in chunks (a sequence cut at a
/// chunk edge is carried into the next chunk, one cut at `limit` is only
/// cut; UTF-16 without a mark is told by its NULs, UTF-32 is an error). Not
/// UTF-8 is damaged UTF-8, `Some(UTF_8)` (the user's rule,
/// 2026-12-04), when [`DAMAGED_UTF8_RUN`] valid multi-byte characters came
/// before the first bad byte, or at least one did and chardetng guesses a
/// single-byte set (which never forms them); else chardetng's guess. It
/// guesses over the bytes that held the first bad one: the first
/// [`SNIFF_BYTES`] when it is there, else the carried bytes plus the 64 KiB
/// chunk read next (an all-ASCII head would only say "UTF-8"). A file ending
/// inside a sequence is not UTF-8 either.
pub fn legacy_charset(path: &Path, limit: u64) -> std::io::Result<Option<&'static Encoding>> {
    use std::io::Read;
    let mut input = std::fs::File::open(path)?.take(limit);
    let mut window = Vec::new();
    (&mut input)
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut window)?;
    refuse_utf32(&window)?;
    if let Some(enc) = marked(&window) {
        // ponytail: a UTF-8 BOM ends the check here, so damage past the row
        // cap in such a file is not seen up front (the chunks stop at it);
        // check on past the mark if that ever matters.
        return Ok((enc != encoding_rs::UTF_8).then_some(enc));
    }
    let mut read = window.len() as u64;
    let mut multibyte = 0;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        // Valid but for an incomplete last sequence: carry it over.
        let valid = match std::str::from_utf8(&window) {
            Ok(_) => window.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(e) => {
                let before = multibyte + leads(&window[..e.valid_up_to()]);
                return Ok(Some(damaged(before, &window)));
            }
        };
        multibyte += leads(&window[..valid]);
        let n = input.read(&mut buf)?;
        if n == 0 {
            let cut_at_the_end = valid < window.len() && read < limit;
            return Ok(cut_at_the_end.then(|| damaged(multibyte, &window)));
        }
        read += n as u64;
        window.drain(..valid);
        window.extend_from_slice(&buf[..n]);
    }
}

/// `bytes` as text, in `forced` or else in the character set all of them are
/// in (byte order mark or UTF-16's NULs, then UTF-8, then a markup file's
/// declared set, then chardetng over everything, damaged UTF-8 staying UTF-8
/// as in [`legacy_charset`]). The byte order mark is
/// dropped. Returns the character set used: a byte order mark overrides
/// `forced`, as `encoding_rs` does. Files go through [`refuse_utf32`] first.
pub fn decode_with(bytes: &[u8], forced: Option<&'static Encoding>) -> (String, &'static Encoding) {
    let enc = forced.unwrap_or_else(|| {
        if let Some(enc) = marked(bytes) {
            enc
        } else if std::str::from_utf8(bytes).is_ok() {
            encoding_rs::UTF_8
        } else {
            let good = std::str::from_utf8(bytes).map_or_else(|e| e.valid_up_to(), str::len);
            declared(bytes).unwrap_or_else(|| damaged(leads(&bytes[..good]), bytes))
        }
    });
    let (text, used, _) = enc.decode(bytes);
    (text.into_owned(), used)
}

/// Decode `bytes` into a `String`, auto-detecting the encoding. Returns the
/// decoded text plus the name of the encoding used (e.g. `"UTF-8"`,
/// `"windows-1252"`, `"UTF-16LE"`). Valid UTF-8 is the fast path and skips
/// detection entirely.
pub fn decode_bytes(bytes: &[u8]) -> (String, &'static str) {
    let (text, enc) = decode_with(bytes, None);
    (text, enc.name())
}

/// The whole of `path` as text, in the character set named `charset`
/// (a WHATWG name, as `DataTable.source_charset` holds), else detected.
pub fn read_to_string_as(path: &Path, charset: Option<&str>) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    refuse_utf32(&bytes)?;
    let forced = charset.and_then(|n| Encoding::for_label(n.as_bytes()));
    Ok(decode_with(&bytes, forced).0)
}

/// Copy `src`, written in `enc`, into `dst` as UTF-8 without a byte order
/// mark, a megabyte at a time. For DuckDB, which scans UTF-8 only.
pub fn transcode_to_utf8(src: &Path, dst: &Path, enc: &'static Encoding) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut input = std::io::BufReader::new(std::fs::File::open(src)?);
    let mut out = std::io::BufWriter::new(std::fs::File::create(dst)?);
    let mut decoder = enc.new_decoder_with_bom_removal();
    let mut buf = vec![0u8; 1 << 20];
    let mut text = String::new();
    loop {
        let n = input.read(&mut buf)?;
        let last = n == 0;
        text.clear();
        text.reserve(decoder.max_utf8_buffer_length(n).unwrap_or(n * 3 + 16));
        let (result, _, _) = decoder.decode_to_string(&buf[..n], &mut text, last);
        // The reserve above is the worst case, so every chunk fits.
        debug_assert!(matches!(result, encoding_rs::CoderResult::InputEmpty));
        out.write_all(text.as_bytes())?;
        if last {
            break;
        }
    }
    out.flush()
}

/// Read a file and decode it to text, auto-detecting the encoding. Thin wrapper
/// over [`decode_bytes`] for readers that previously called
/// `std::fs::read_to_string`.
pub fn read_to_string_detected(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    refuse_utf32(&bytes)?;
    Ok(decode_bytes(&bytes).0)
}

#[cfg(test)]
#[path = "encoding_tests.rs"]
mod tests;
