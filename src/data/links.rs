//! Detect web links in cell text so the table view can render them as
//! hyperlinks and open them on Ctrl+click.
//!
//! Deliberately strict: a cell counts as a link only when its whole (trimmed)
//! text is a single `http://` or `https://` URL with no interior whitespace.
//! This keeps false positives out of ordinary prose cells that merely mention a
//! URL, and keeps the check cheap on the hot render path.
//!
//! [`resolve_file_path`] does the same for local files: the cell menu's
//! **File** entries act on the path a cell's whole text names.

use std::path::{Path, PathBuf};

/// Return the URL when `text` is, after trimming, a single `http`/`https` link;
/// otherwise `None`.
pub fn detect_url(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.len() < "http://".len() {
        return None;
    }
    let lower_ok = trimmed
        .get(..8)
        .map(|p| {
            let p = p.to_ascii_lowercase();
            p.starts_with("http://") || p.starts_with("https://")
        })
        .unwrap_or(false);
    if !lower_ok {
        return None;
    }
    // A single token: no ASCII whitespace anywhere.
    if trimmed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    // Require at least one char after the scheme separator.
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or("");
    if after_scheme.is_empty() {
        return None;
    }
    Some(trimmed)
}

/// The local file or folder a cell's whole (trimmed) text names: a `file://`
/// address, an absolute path, a `~/` home path or, given `base` (the folder of
/// the file the table was read from), a relative one such as
/// `images/photo.png`, each also inside one pair of quotes. Syntax only:
/// whether the file exists is asked when the user acts on it, never while
/// drawing.
pub fn resolve_file_path(text: &str, base: Option<&Path>) -> Option<PathBuf> {
    let text = text.trim();
    // Windows' "Copy as path" puts double quotes round the path, and a file
    // dragged into a terminal often arrives in single ones.
    let text = ['"', '\'']
        .iter()
        .find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q))
        .unwrap_or(text);
    if text.is_empty() || text.len() > 4096 || text.chars().any(char::is_control) {
        return None;
    }
    if text
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("file://"))
    {
        // `url` decodes `%20` and knows `file:///C:/x` from `file://host/x`,
        // which is on another machine and so no local path.
        return url::Url::parse(text).ok()?.to_file_path().ok();
    }
    // Any other address is a link, not a file.
    if text.contains("://") {
        return None;
    }
    if text.starts_with("~/") {
        return Some(crate::ssh::expand_home(text));
    }
    let path = Path::new(text);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    // A relative name has to look like one: `./` or `../` in front, or an
    // extension holding a letter and nothing but letters and digits, which
    // keeps "3.14", "and/or" and "Mr. Smith" out.
    let explicit = ["./", "../", ".\\", "..\\"]
        .iter()
        .any(|p| text.starts_with(p));
    let named = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.chars().all(char::is_alphanumeric) && e.chars().any(char::is_alphabetic)
    }) && text.parse::<f64>().is_err();
    if !(explicit || named) {
        return None;
    }
    base.map(|dir| dir.join(text))
}

/// [`resolve_file_path`] for one cell: a text cell, read against the folder
/// of the file the table came from. A table read from an address
/// (`s3://...`, `https://...`) has no folder here, so a relative name in it
/// names no file.
pub fn cell_file_path(table: &super::DataTable, row: usize, col: usize) -> Option<PathBuf> {
    let Some(super::CellValue::String(text)) = table.get(row, col) else {
        return None;
    };
    let base = table
        .source_path
        .as_deref()
        .filter(|p| !p.contains("://"))
        .and_then(|p| Path::new(p).parent());
    resolve_file_path(text, base)
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
