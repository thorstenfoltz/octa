//! Which libraries, and which of their tables, a query names: the dotted
//! names in its code (`sales.orders`, `shop."Odd Table"`, `lake.raw.events`)
//! whose first part is a library, and the bare names of single-table
//! libraries. Strings, comments and dollar-quoted text are skipped, quoted
//! names are read as names, so `WHERE note = 'sales.orders'` names nothing.
//!
//! Read from the text, not from DuckDB's parse tree, because it has to work
//! for every statement (an INSERT ... SELECT, a CREATE ... AS, a DESCRIBE),
//! and DuckDB only serialises SELECTs.
//!
//! ponytail: a table alias, CTE name or column that is spelt like a library
//! costs one needless lookup of that library; nothing is fetched for a table
//! the library does not have.

use std::collections::BTreeMap;

use super::Shape;
use crate::sql::LibraryUse;

/// One library a query names, with the name parts after it that its
/// [`Shape`] uses: `[]` for a bare library, `[table]` for a two-part one,
/// `[schema, table]` (or `[table]`, the default schema) for a three-part
/// one. Anything further is a column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRef {
    /// The library's name as saved, not as typed.
    pub library: String,
    pub parts: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Token {
    Ident(String),
    Dot,
    Other,
}

/// The library references in `sql`, each once, in the order they appear.
/// `libs` are the saved libraries' names with their shapes; names match
/// ignoring case, as DuckDB matches them.
pub fn find(sql: &str, libs: &[(&str, Shape)]) -> Vec<LibraryRef> {
    let tokens = tokens(sql);
    let mut out: Vec<LibraryRef> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let Token::Ident(first) = &tokens[i] else {
            i += 1;
            continue;
        };
        let mut chain = vec![first.clone()];
        let mut j = i + 1;
        while j + 1 < tokens.len() && tokens[j] == Token::Dot {
            match &tokens[j + 1] {
                Token::Ident(part) => {
                    chain.push(part.clone());
                    j += 2;
                }
                _ => break,
            }
        }
        if let Some((name, shape)) = libs.iter().find(|(n, _)| n.eq_ignore_ascii_case(&chain[0])) {
            let keep = match shape {
                Shape::Bare => 0,
                Shape::Two => 1,
                Shape::Three => 2,
            };
            let found = LibraryRef {
                library: (*name).to_string(),
                parts: chain.into_iter().skip(1).take(keep).collect(),
            };
            if !out.contains(&found) {
                out.push(found);
            }
        }
        i = j;
    }
    out
}

/// `sql` as names, dots and everything else, with strings and comments
/// gone. An unclosed string or comment ends the text, which leaves out at
/// worst a name the query could not have run with anyway.
fn tokens(sql: &str) -> Vec<Token> {
    let b = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            _ if c.is_ascii_whitespace() => i += 1,
            b'-' if b.get(i + 1) == Some(&b'-') => {
                i = memchr(b, i, b'\n').unwrap_or(b.len());
            }
            b'/' if b.get(i + 1) == Some(&b'*') => i = skip_block_comment(b, i),
            b'\'' => i = skip_string(b, i + 1, false),
            b'E' | b'e' if b.get(i + 1) == Some(&b'\'') => i = skip_string(b, i + 2, true),
            b'"' => {
                let (name, next) = quoted_name(sql, i + 1);
                out.push(Token::Ident(name));
                i = next;
            }
            b'$' => match dollar_tag(b, i) {
                Some(tag_end) => {
                    let tag = &sql[i..tag_end];
                    i = sql[tag_end..]
                        .find(tag)
                        .map_or(b.len(), |at| tag_end + at + tag.len());
                }
                None => {
                    out.push(Token::Other);
                    i += 1;
                }
            },
            b'.' => {
                out.push(Token::Dot);
                i += 1;
            }
            _ if c.is_ascii_digit() => {
                // A number, `1.5` or `1e3`, is one token, so its dot never
                // joins names.
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.' || b[i] == b'_')
                {
                    i += 1;
                }
                out.push(Token::Other);
            }
            _ if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                let start = i;
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric()
                        || b[i] == b'_'
                        || b[i] == b'$'
                        || b[i] >= 0x80)
                {
                    i += 1;
                }
                out.push(Token::Ident(sql[start..i].to_string()));
            }
            _ => {
                out.push(Token::Other);
                i += 1;
            }
        }
    }
    out
}

fn memchr(b: &[u8], from: usize, needle: u8) -> Option<usize> {
    b[from..]
        .iter()
        .position(|&x| x == needle)
        .map(|p| from + p)
}

/// After a string that opened just before `i`; `''` is a quote inside, and
/// in an `E'..'` string so is `\'`.
fn skip_string(b: &[u8], mut i: usize, backslash: bool) -> usize {
    while i < b.len() {
        match b[i] {
            b'\\' if backslash => i += 2,
            b'\'' if b.get(i + 1) == Some(&b'\'') => i += 2,
            b'\'' => return i + 1,
            _ => i += 1,
        }
    }
    b.len()
}

/// The name inside `"..."` that opened just before `i` (`""` is a quote in
/// it), and where the text goes on.
fn quoted_name(sql: &str, mut i: usize) -> (String, usize) {
    let b = sql.as_bytes();
    let mut name = String::new();
    let mut start = i;
    while i < b.len() {
        if b[i] == b'"' {
            name.push_str(&sql[start..i]);
            if b.get(i + 1) == Some(&b'"') {
                name.push('"');
                i += 2;
                start = i;
                continue;
            }
            return (name, i + 1);
        }
        i += 1;
    }
    name.push_str(&sql[start..]);
    (name, b.len())
}

/// DuckDB nests block comments, as PostgreSQL does.
fn skip_block_comment(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0usize;
    while i < b.len() {
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            depth += 1;
            i += 2;
        } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    b.len()
}

/// The end of a `$tag$` (or `$$`) opening at `i`, or `None` for a `$1`
/// parameter or a lone dollar.
fn dollar_tag(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    if b.get(j).is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
        j += 1;
    }
    (b.get(j) == Some(&b'$')).then_some(j + 1)
}

/// The table DuckDB says it cannot find: `Table with name titanic does not
/// exist!`, or for a dotted name `Table with name "sale.orders" does not
/// exist because ...`.
fn missing_table(error: &str) -> Option<&str> {
    let rest = error.split_once("Table with name ")?.1;
    match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => rest.split(|c: char| c.is_whitespace() || c == '!').next(),
    }
}

/// A query that names a library of tables as if it were one table (`FROM
/// sales` for `sales.orders`): DuckDB's own answer suggests some table of
/// its own, so the line it is on gives way to one that names the library
/// and a table of it to write instead. `None` for any other error.
fn not_a_table(
    error: &str,
    libraries: &[super::Library],
    used: &BTreeMap<String, LibraryUse>,
    t: fn(&str) -> String,
) -> Option<String> {
    let typed = missing_table(error).filter(|n| !n.contains('.'))?;
    let lib = libraries
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(typed))?;
    let usage = used.get(&lib.name)?;
    let shape = usage.shape.filter(|s| *s != Shape::Bare)?;
    if usage.state != super::LibraryState::Ready {
        return None;
    }
    let first = usage.members.as_ref().and_then(|m| m.first());
    let example = match first {
        Some(m) => lib.example(
            shape,
            &as_written(m.schema.as_deref().unwrap_or("main")),
            &as_written(&m.name),
        ),
        None => lib.example(shape, "<schema>", "<table>"),
    };
    let at = error.find("Table with name ")?;
    let line = error[..at].rfind('\n').map_or(0, |i| i + 1);
    Some(format!(
        "{}{}",
        &error[..line],
        t("library.not_a_table")
            .replace("{name}", &lib.name)
            .replace("{example}", &example)
    ))
}

/// `name` as a query writes it: in quotes unless it is a plain name.
fn as_written(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain {
        name.to_string()
    } else {
        crate::sql::engine::quote_ident(name)
    }
}

/// The library a failed query probably meant: DuckDB found no table under a
/// name one or two typing slips from a library's (`titanic` typed, the
/// library saved as `titantic`). `(typed, library)`; `None` when the name
/// typed is a library (then its table is what is missing) or none is close.
pub fn meant_library<'a>(error: &str, names: &[&'a str]) -> Option<(String, &'a str)> {
    let typed = missing_table(error)?.split('.').next()?.to_string();
    if typed.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(&typed)) {
        return None;
    }
    let chars = |s: &str| s.to_lowercase().chars().collect::<Vec<char>>();
    let lower = chars(&typed);
    // One slip in a short name, two in a longer one.
    let most = if lower.len() <= 4 { 1 } else { 2 };
    names
        .iter()
        .map(|n| {
            (
                crate::data::fuzzy_duplicates::levenshtein(&lower, &chars(n)),
                *n,
            )
        })
        .filter(|(d, _)| *d <= most)
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| (typed, n))
}

/// `error` told in words a library user follows, in the language of `t`:
/// a library of tables named as one table says to name one of them
/// ([`not_a_table`]; `used` is the workspace's [`crate::sql::SqlWorkspace::libraries`]),
/// a name close to a library's is led by that library ([`meant_library`]).
/// Unchanged otherwise.
pub fn with_library_hint(
    error: String,
    libraries: &[super::Library],
    used: &BTreeMap<String, LibraryUse>,
    t: fn(&str) -> String,
) -> String {
    if let Some(told) = not_a_table(&error, libraries, used, t) {
        return told;
    }
    let (usable, _) = super::usable(libraries);
    let names: Vec<&str> = usable.iter().map(|l| l.name.as_str()).collect();
    match meant_library(&error, &names) {
        Some((typed, library)) => format!(
            "{}\n{error}",
            t("library.did_you_mean")
                .replace("{name}", &typed)
                .replace("{library}", library)
        ),
        None => error,
    }
}

/// [`with_library_hint`] for the CLI and MCP errors, handed back as it was
/// when no library is close, so its chain stays whole.
pub fn with_library_hint_err(
    e: anyhow::Error,
    libraries: &[super::Library],
    used: &BTreeMap<String, LibraryUse>,
    t: fn(&str) -> String,
) -> anyhow::Error {
    let text = format!("{e:#}");
    let hinted = with_library_hint(text.clone(), libraries, used, t);
    if hinted == text {
        e
    } else {
        anyhow::anyhow!(hinted)
    }
}

#[cfg(test)]
#[path = "refs_tests.rs"]
mod tests;
