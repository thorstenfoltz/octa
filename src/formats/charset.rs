//! Character sets for the text formats: the list the pickers offer and
//! everything a write needs. Detection on read lives in `data::encoding`.

use encoding_rs::Encoding;
use std::borrow::Cow;
use std::io::{self, Write};
use std::path::Path;

/// One character set in a picker: its id (stored in settings, accepted by
/// `--encoding`) and its i18n key under `[charset]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharsetChoice {
    pub id: &'static str,
    pub key: &'static str,
}

/// UTF-8 with a byte order mark: how Excel knows a CSV is UTF-8.
pub const UTF8_BOM: &str = "utf-8-bom";
/// UTF-16 little-endian with a byte order mark, Excel's "Unicode text".
pub const UTF16: &str = "utf-16le";

const fn choice(id: &'static str, key: &'static str) -> CharsetChoice {
    CharsetChoice { id, key }
}

/// The pickers' list, in order. Names, never codes, on screen.
pub const CHARSETS: &[CharsetChoice] = &[
    choice("utf-8", "charset.utf8"),
    choice(UTF8_BOM, "charset.utf8_bom"),
    choice(UTF16, "charset.utf16"),
    choice("windows-1252", "charset.windows_1252"),
    choice("iso-8859-15", "charset.iso_8859_15"),
    choice("windows-1250", "charset.windows_1250"),
    choice("windows-1251", "charset.windows_1251"),
    choice("windows-1253", "charset.windows_1253"),
    choice("windows-1254", "charset.windows_1254"),
    choice("windows-1257", "charset.windows_1257"),
    choice("shift_jis", "charset.shift_jis"),
    choice("gb18030", "charset.gb18030"),
    choice("big5", "charset.big5"),
    choice("euc-kr", "charset.euc_kr"),
];

/// The `encoding_rs` encoding for an id or any WHATWG label (`cp1252`,
/// `latin1`, `sjis`). `utf-8-bom` is UTF-8.
pub fn encoding_for(id: &str) -> Option<&'static Encoding> {
    let id = id.trim();
    if id.eq_ignore_ascii_case(UTF8_BOM) {
        return Some(encoding_rs::UTF_8);
    }
    Encoding::for_label(id.as_bytes())
}

/// Whether View > Reopen as > Character set applies to a tab of this format.
pub fn reopens_in_charset(format_name: &str) -> bool {
    matches!(format_name, "CSV" | "TSV" | "Fixed-Width" | "Text")
}

/// The character set a markup text (XML, HTML) declares, other than UTF-8,
/// to write it in: a save of the text as UTF-8 would make the declaration
/// lie, and every other program read its letters wrong. `None` for UTF-8,
/// no declaration, or text that is not markup.
pub fn declared_target(text: &str) -> Option<Target> {
    let text = text.trim_start_matches('\u{FEFF}');
    crate::data::encoding::declared_charset(text.as_bytes())
        .filter(|e| *e != encoding_rs::UTF_8)
        .and_then(|e| Target::new(e.name(), false).ok())
}

/// The picker entry for a setting or a file: `encoding` a WHATWG name or
/// label or an id, `bom` what `CsvOptions.bom` says (UTF-8 only). A
/// character set outside the list keeps its own name.
pub fn choice_id(encoding: &str, bom: bool) -> &'static str {
    match encoding_for(encoding) {
        Some(e) if e == encoding_rs::UTF_8 => {
            if bom || encoding.trim().eq_ignore_ascii_case(UTF8_BOM) {
                UTF8_BOM
            } else {
                "utf-8"
            }
        }
        Some(e) if e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE => UTF16,
        Some(e) => CHARSETS
            .iter()
            .find(|c| encoding_for(c.id) == Some(e))
            .map_or(e.name(), |c| c.id),
        None => "utf-8",
    }
}

/// The two `CsvOptions` fields (`encoding`, `bom`) for a picker entry.
pub fn from_choice(id: &str) -> (String, bool) {
    match id {
        UTF8_BOM => ("utf-8".to_string(), true),
        UTF16 => (UTF16.to_string(), true),
        other => (other.to_string(), false),
    }
}

/// What text becomes when it is written: the encoding and whether a byte
/// order mark leads (UTF-16 always has one, in its own byte order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    encoding: &'static Encoding,
    bom: bool,
}

impl Target {
    pub fn utf8() -> Self {
        Self {
            encoding: encoding_rs::UTF_8,
            bom: false,
        }
    }

    /// `encoding` is an id or WHATWG label, `bom` asks for a byte order mark.
    pub fn new(encoding: &str, bom: bool) -> anyhow::Result<Self> {
        let enc = encoding_for(encoding)
            .ok_or_else(|| anyhow::anyhow!("unknown character set \"{encoding}\""))?;
        let utf16 = enc == encoding_rs::UTF_16LE || enc == encoding_rs::UTF_16BE;
        Ok(Self {
            encoding: enc,
            bom: bom || utf16 || encoding.trim().eq_ignore_ascii_case(UTF8_BOM),
        })
    }

    fn utf16(&self) -> bool {
        self.encoding == encoding_rs::UTF_16LE || self.encoding == encoding_rs::UTF_16BE
    }

    /// Every character fits.
    pub fn is_unicode(&self) -> bool {
        self.encoding == encoding_rs::UTF_8 || self.utf16()
    }

    /// UTF-8 without a byte order mark: bytes pass through untouched.
    pub fn is_plain_utf8(&self) -> bool {
        self.encoding == encoding_rs::UTF_8 && !self.bom
    }

    pub fn bom_bytes(&self) -> &'static [u8] {
        if !self.bom {
            b""
        } else if self.encoding == encoding_rs::UTF_16BE {
            b"\xFE\xFF"
        } else if self.utf16() {
            b"\xFF\xFE"
        } else if self.encoding == encoding_rs::UTF_8 {
            b"\xEF\xBB\xBF"
        } else {
            b""
        }
    }

    /// The name people know it by, in the UI language.
    pub fn display_name(&self) -> String {
        let id = choice_id(self.encoding.name(), self.bom);
        CHARSETS.iter().find(|c| c.id == id).map_or_else(
            || self.encoding.name().to_string(),
            |c| crate::i18n::t(c.key),
        )
    }

    /// Whether `c` can be stored. ASCII fits every listed character set.
    pub fn fits(&self, c: char) -> bool {
        if c.is_ascii() || self.is_unicode() {
            return true;
        }
        let mut buf = [0u8; 4];
        !self.encoding.encode(c.encode_utf8(&mut buf)).2
    }

    /// `text` in this character set. What does not fit becomes its closest
    /// plain letter: writers run values through a [`Fitter`] first, so this is
    /// only the last guard (`encoding_rs` would write `&#337;` otherwise).
    pub fn encode(&self, text: &str) -> Vec<u8> {
        if self.encoding == encoding_rs::UTF_16BE {
            return text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        }
        if self.utf16() {
            return text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        }
        if self.encoding == encoding_rs::UTF_8 {
            return text.as_bytes().to_vec();
        }
        let (bytes, _, bad) = self.encoding.encode(text);
        if bad {
            self.encoding.encode(&closest(text, self)).0.into_owned()
        } else {
            bytes.into_owned()
        }
    }
}

/// `text` with every character `target` cannot store replaced: typographic
/// punctuation and the letters NFKD cannot take apart (stroke, ligature) by
/// their plain form, a letter with marks by the letter (Unicode NFKD with the
/// marks dropped), anything else by `?`.
pub fn closest(text: &str, target: &Target) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if target.fits(c) {
            out.push(c);
        } else if let Some(plain) = plain_form(c) {
            out.push_str(plain);
        } else {
            let base: String = std::iter::once(c)
                .nfkd()
                .filter(|&d| !is_combining_mark(d) && target.fits(d))
                .collect();
            if base.is_empty() {
                out.push('?');
            } else {
                out.push_str(&base);
            }
        }
    }
    out
}

fn plain_form(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{00AB}' | '\u{00BB}' => "\"",
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2039}' | '\u{203A}' => "'",
        '\u{2013}' | '\u{2014}' | '\u{2212}' => "-",
        '\u{2026}' => "...",
        '\u{00A0}' | '\u{202F}' | '\u{2009}' => " ",
        '\u{20AC}' => "EUR",
        '\u{141}' => "L",
        '\u{142}' => "l",
        '\u{110}' | '\u{D0}' => "D",
        '\u{111}' | '\u{F0}' => "d",
        '\u{D8}' => "O",
        '\u{F8}' => "o",
        '\u{C6}' => "AE",
        '\u{E6}' => "ae",
        '\u{152}' => "OE",
        '\u{153}' => "oe",
        '\u{DF}' => "ss",
        '\u{DE}' => "Th",
        '\u{FE}' => "th",
        '\u{126}' => "H",
        '\u{127}' => "h",
        '\u{131}' => "i",
        '\u{166}' => "T",
        '\u{167}' => "t",
        _ => return None,
    })
}

/// One character a write could not store: in which written row (1 = the
/// first data row; `None` = the column names, or a text file's lines, where
/// `row` is the line) and in which column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misfit {
    pub ch: char,
    pub row: Option<usize>,
    pub column: Option<String>,
}

/// How many misfits a refusal lists; `total` counts them all.
pub const SHOWN: usize = 50;

/// The characters a write found that its character set cannot store. The
/// write stopped before replacing its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unstorable {
    pub charset: String,
    pub total: usize,
    pub shown: Vec<Misfit>,
}

impl std::fmt::Display for Unstorable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} character(s) cannot be stored in {}:",
            self.total, self.charset
        )?;
        for m in self.shown.iter().take(10) {
            write!(f, " '{}'", m.ch)?;
            if let Some(r) = m.row {
                write!(f, " in row {r}")?;
            }
            if let Some(c) = &m.column {
                write!(f, ", column {c}")?;
            }
            write!(f, ";")?;
        }
        write!(
            f,
            " nothing was written (--replace-unstorable or replace_unstorable writes the closest plain letter)"
        )
    }
}

impl std::error::Error for Unstorable {}

/// Runs every value a writer writes past its character set: records what
/// does not fit, or with `replace` hands back the closest plain letter.
pub struct Fitter {
    target: Target,
    replace: bool,
    total: usize,
    shown: Vec<Misfit>,
}

impl Fitter {
    pub fn new(target: Target, replace: bool) -> Self {
        Self {
            target,
            replace,
            total: 0,
            shown: Vec::new(),
        }
    }

    /// `text` as it may be written.
    pub fn fit<'a>(
        &mut self,
        text: &'a str,
        row: Option<usize>,
        column: Option<&str>,
    ) -> Cow<'a, str> {
        if text.is_ascii() || self.target.is_unicode() || text.chars().all(|c| self.target.fits(c))
        {
            return Cow::Borrowed(text);
        }
        if self.replace {
            return Cow::Owned(closest(text, &self.target));
        }
        for ch in text.chars().filter(|&c| !self.target.fits(c)) {
            self.total += 1;
            if self.shown.len() < SHOWN {
                self.shown.push(Misfit {
                    ch,
                    row,
                    column: column.map(str::to_string),
                });
            }
        }
        Cow::Borrowed(text)
    }

    /// `Err` when anything did not fit and replacement was off.
    pub fn finish(self) -> Result<(), Unstorable> {
        if self.total == 0 {
            Ok(())
        } else {
            Err(Unstorable {
                charset: self.target.display_name(),
                total: self.total,
                shown: self.shown,
            })
        }
    }
}

/// A `Write` that takes UTF-8 and writes `target`'s bytes, its byte order
/// mark first. A character cut between two writes waits for its rest.
pub struct EncodingWriter<W: Write> {
    inner: W,
    target: Target,
    pending: Vec<u8>,
}

impl<W: Write> EncodingWriter<W> {
    pub fn new(mut inner: W, target: Target) -> io::Result<Self> {
        inner.write_all(target.bom_bytes())?;
        Ok(Self {
            inner,
            target,
            pending: Vec::new(),
        })
    }
}

impl<W: Write> Write for EncodingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.target.encoding == encoding_rs::UTF_8 {
            self.inner.write_all(buf)?;
            return Ok(buf.len());
        }
        self.pending.extend_from_slice(buf);
        let valid = match std::str::from_utf8(&self.pending) {
            Ok(s) => s.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "text to encode is not UTF-8",
                ));
            }
        };
        let text = std::str::from_utf8(&self.pending[..valid]).map_err(io::Error::other)?;
        let bytes = self.target.encode(text);
        self.inner.write_all(&bytes)?;
        self.pending.drain(..valid);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "text ends inside a character",
            ));
        }
        self.inner.flush()
    }
}

/// A whole text in `target`, line by line through a [`Fitter`] (a misfit's
/// `row` is its line number). For raw text saves.
pub fn encode_text(text: &str, target: Target, replace: bool) -> Result<Vec<u8>, Unstorable> {
    let mut fitter = Fitter::new(target, replace);
    let mut out = target.bom_bytes().to_vec();
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let fitted = fitter.fit(line, Some(i + 1), None);
        out.extend(target.encode(&fitted));
    }
    fitter.finish().map(|()| out)
}

/// Copy the UTF-8 file `src` into `dst` in `target`, line by line through a
/// [`Fitter`]. With `header` the first line is the column names (row
/// `None`) and data rows count from 1. For the large-file export, whose
/// DuckDB `COPY` writes UTF-8 only.
///
/// ponytail: a quoted value holding a line break shifts the row numbers a
/// refusal names by one per such break; the count stays right.
pub fn transcode_file(
    src: &Path,
    dst: &Path,
    target: Target,
    replace: bool,
    header: bool,
) -> anyhow::Result<()> {
    use std::io::BufRead;
    let mut input = io::BufReader::new(std::fs::File::open(src)?);
    let mut out = EncodingWriter::new(io::BufWriter::new(std::fs::File::create(dst)?), target)?;
    let mut fitter = Fitter::new(target, replace);
    let mut line = String::new();
    let mut n = 0usize;
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        n += 1;
        let row = if header {
            n.checked_sub(1).filter(|r| *r > 0)
        } else {
            Some(n)
        };
        let fitted = fitter.fit(&line, row, None);
        out.write_all(fitted.as_bytes())?;
    }
    out.flush()?;
    fitter.finish()?;
    Ok(())
}

/// A write that stopped before replacing its target because the data does
/// not fit the chosen form. The GUI turns it into a window offering the fix;
/// CLI and MCP print it.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    Unstorable(Unstorable),
    /// Fixed-width values longer than their column.
    TooLong(crate::formats::fwf_writer::TooLong),
}

impl Refusal {
    /// The refusal anywhere in `e`'s chain.
    pub fn of(e: &anyhow::Error) -> Option<Refusal> {
        e.chain().find_map(|c| {
            c.downcast_ref::<Unstorable>()
                .cloned()
                .map(Refusal::Unstorable)
                .or_else(|| {
                    c.downcast_ref::<crate::formats::fwf_writer::TooLong>()
                        .cloned()
                        .map(Refusal::TooLong)
                })
        })
    }
}

#[cfg(test)]
#[path = "charset_tests.rs"]
mod tests;
