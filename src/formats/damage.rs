//! What a reader noticed was wrong with a file it could still read. The reader
//! puts it into [`DataTable::damage`], and every surface says it: a banner on
//! the tab, a warning on the command line, a note in an MCP answer. A file that
//! cannot be read at all is an error, which [`explained`] puts into words.
//!
//! Only what the file itself gives away can be told: an end that is missing, a
//! count or a checksum that does not match. A changed number in a file without
//! checksums (CSV, dBASE, most Parquet) looks like any other number.

use std::path::Path;

use crate::data::DataTable;
use crate::i18n::t;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Damage {
    /// The file stops before its end mark, or before the size it states.
    CutShort,
    /// It states more rows than could be read.
    RowsMissing { stated: u64, read: u64 },
    /// So many messages, cards or parts could not be read.
    LeftOut(usize),
    /// A checksum in the file does not match what it covers.
    Checksum,
    /// Bytes that are no UTF-8 in a UTF-8 file, read as U+FFFD.
    BadBytes,
    /// A quote opened in this line has no end.
    OpenQuote { line: u64 },
    /// The last row of a CSV is shorter than the others and has no line break.
    ShortLastRow,
}

impl Damage {
    /// The sentence for a person, in the active language.
    pub fn text(&self) -> String {
        match self {
            Self::CutShort => t("damage.cut_short"),
            Self::RowsMissing { stated, read } => t("damage.rows_missing")
                .replace("{stated}", &stated.to_string())
                .replace("{read}", &read.to_string()),
            Self::LeftOut(n) => t("damage.left_out").replace("{n}", &n.to_string()),
            Self::Checksum => t("damage.checksum"),
            Self::BadBytes => t("damage.bad_bytes"),
            Self::OpenQuote { line } => t("damage.open_quote").replace("{line}", &line.to_string()),
            Self::ShortLastRow => t("damage.short_last_row"),
        }
    }
}

/// `stated` rows in the file, `read` of them there.
pub(crate) fn rows(stated: u64, read: usize) -> Option<Damage> {
    let read = read as u64;
    (read < stated).then_some(Damage::RowsMissing { stated, read })
}

/// A text file in its own character set, and whether bytes of it were damaged.
pub(crate) fn read_text(path: &Path) -> std::io::Result<(String, Option<Damage>)> {
    let bytes = std::fs::read(path)?;
    crate::data::encoding::refuse_utf32(&bytes)?;
    let (text, used) = crate::data::encoding::decode_with(&bytes, None);
    Ok((text, bad_bytes(&bytes, used)))
}

/// Whether `bytes`, read as `used`, hold some that are no text.
pub(crate) fn bad_bytes(bytes: &[u8], used: &encoding_rs::Encoding) -> Option<Damage> {
    let bad = used == encoding_rs::UTF_8 && std::str::from_utf8(bytes).is_err();
    bad.then_some(Damage::BadBytes)
}

/// `table` with `damage` added to what its reader noticed.
pub(crate) fn marked(
    table: anyhow::Result<DataTable>,
    damage: Option<Damage>,
) -> anyhow::Result<DataTable> {
    table.map(|mut table| {
        table
            .damage
            .extend(damage.filter(|d| !table.damage.contains(d)));
        table
    })
}

/// Everything the read of `table` noticed, `None` when its file is whole.
pub fn note(table: &DataTable) -> Option<String> {
    let all: Vec<String> = table.damage.iter().map(Damage::text).collect();
    (!all.is_empty()).then(|| all.join(" "))
}

/// [`note`] in front of what else there is to say about the table.
pub fn note_before(table: &DataTable, other: Option<String>) -> Option<String> {
    match (note(table), other) {
        (Some(damage), Some(other)) => Some(format!("{damage} {other}")),
        (damage, other) => damage.or(other),
    }
}

/// How the libraries say that a file is damaged or not all there.
const SIGNS: &[&str] = &[
    "could not find eocd",
    "failed to fill whole buffer",
    "corrupt footer",
    "corrupt deflate stream",
    "invalid checksum",
    "checksum mismatch",
    "correct footer",
    "disk image is malformed",
    "malformed bson",
    "incomplete deflate stream",
    "incomplete frame",
    "unexpected eof",
    "unexpected end of",
    "eof while parsing",
    "before end of input",
    "past the end of the",
    "out of range (max page",
    "failed to decode protobuf",
    "is cut short",
    "is damaged",
];

/// `e` with a plain sentence in front when it says, in a library's own words,
/// that the file is damaged ("Could not find EOCD").
pub fn explained(e: anyhow::Error) -> anyhow::Error {
    let said = format!("{e:#}").to_lowercase();
    let cut = |c: &(dyn std::error::Error + 'static)| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)
    };
    if SIGNS.iter().any(|sign| said.contains(sign)) || e.chain().any(cut) {
        e.context(t("damage.refused"))
    } else {
        e
    }
}

#[cfg(test)]
#[path = "damage_tests.rs"]
mod tests;
