//! Problems in a SQL text, found while it is written (Settings > SQL > Editor
//! > Mark problems), so a stray comma shows before Run does.
//!
//! Two finders, picked by where the query will run:
//!
//! - **Local DuckDB** asks DuckDB's own parser through `json_serialize_sql`,
//!   on a private in-memory connection that only parses: no data, no
//!   add-ons, no network. Exact for the engine that runs the query, and DuckDB
//!   stops at its first problem.
//! - **A server** gets [`simple_problems`], a few checks that hold in every
//!   SQL dialect. DuckDB's grammar would flag valid Databricks, MySQL or T-SQL,
//!   so it is never asked about a server's SQL.

use std::ops::Range;
use std::sync::{LazyLock, Mutex};

use crate::db::DbEngine;
use crate::i18n::t;

/// One problem: where it is and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// Byte range in the checked text, on char boundaries, never empty.
    pub at: Range<usize>,
    pub message: String,
}

impl Problem {
    /// The 1-based line the problem starts on.
    pub fn line(&self, text: &str) -> usize {
        text[..self.at.start.min(text.len())].matches('\n').count() + 1
    }
}

/// Which finder a query gets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Finder {
    /// DuckDB's own parser: the local workspace, or a DuckDB file connection.
    DuckDb,
    /// The dialect-free checks, for every other server.
    Simple { backslash_escapes: bool },
    /// Octa's own reader of MongoDB's shell language, the one Run uses.
    MongoShell,
}

impl Finder {
    /// The finder for a query run on `engine`, or locally when `None`.
    pub fn for_target(engine: Option<DbEngine>) -> Self {
        match engine {
            None | Some(DbEngine::DuckDb) => Finder::DuckDb,
            Some(DbEngine::MongoDb) => Finder::MongoShell,
            Some(e) => Finder::Simple {
                // Engines whose strings take `\'` for a quote. Anywhere else
                // `'C:\'` is a whole string and must stay one.
                backslash_escapes: matches!(
                    e,
                    DbEngine::MySql
                        | DbEngine::Databricks
                        | DbEngine::BigQuery
                        | DbEngine::Snowflake
                        | DbEngine::ClickHouse
                ),
            },
        }
    }

    pub fn find(self, sql: &str) -> Vec<Problem> {
        match self {
            Finder::DuckDb => duckdb_problem(sql).into_iter().collect(),
            Finder::Simple { backslash_escapes } => simple_problems(sql, backslash_escapes),
            Finder::MongoShell => crate::db::mongo_shell::first_problem(sql)
                .map(|(at, message)| Problem {
                    at: span(sql, at, 1),
                    message,
                })
                .into_iter()
                .collect(),
        }
    }
}

/// DuckDB's parser's first problem with `sql`, if it has one. Only parser
/// errors count: a statement `json_serialize_sql` cannot serialise (anything
/// but SELECT) parsed fine and answers "not implemented".
pub fn duckdb_problem(sql: &str) -> Option<Problem> {
    // One for the process, opened on first use and never closed. Not one per
    // thread: that closed while its thread ended, after DuckDB's own per-thread
    // state was gone, and crashed the process. Parsing touches no data and
    // needs no add-on, so one thread and no autoloading.
    static PARSER: LazyLock<Option<Mutex<duckdb::Connection>>> = LazyLock::new(|| {
        duckdb::Config::default()
            .threads(1)
            .and_then(|c| c.enable_autoload_extension(false))
            .and_then(duckdb::Connection::open_in_memory_with_flags)
            .ok()
            .map(Mutex::new)
    });
    let answer: String = PARSER
        .as_ref()?
        .lock()
        .ok()?
        .query_row("SELECT json_serialize_sql(?)", [sql], |r| r.get(0))
        .ok()?;
    let v: serde_json::Value = serde_json::from_str(&answer).ok()?;
    if v["error_type"] != "parser" {
        return None;
    }
    let message = v["error_message"].as_str()?.to_string();
    // `location` is "[byte offset,length]"; `position` alone on older builds.
    let (start, len) = v["location"]
        .as_str()
        .and_then(|l| {
            let (p, n) = l.trim_matches(['[', ']']).split_once(',')?;
            Some((p.trim().parse().ok()?, n.trim().parse().ok()?))
        })
        .or_else(|| Some((v["position"].as_str()?.parse().ok()?, 0)))?;
    Some(Problem {
        at: span(sql, start, len),
        message,
    })
}

/// `len` bytes from `start`, widened to char boundaries and to at least one
/// char. Past the end (DuckDB's "end of input") it is the last non-blank char.
fn span(sql: &str, start: usize, len: usize) -> Range<usize> {
    let mut start = start.min(sql.len());
    if start == sql.len() {
        start = sql.trim_end().len().saturating_sub(1);
    }
    while start > 0 && !sql.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + len.max(1)).min(sql.len());
    while end < sql.len() && !sql.is_char_boundary(end) {
        end += 1;
    }
    if end == start {
        // Empty text: nothing to point at.
        end = sql.len();
    }
    start..end
}

/// The checks that hold in every SQL dialect: two commas with nothing but
/// blanks or comments between, a `)` without its `(`, and a `(`, quote or
/// block comment never closed. Quotes, `[..]` names and `$tag$..$tag$`
/// bodies are skipped, so nothing inside them is judged.
///
/// ponytail: MySQL's `#` comments are read as text, so a quote or bracket in
/// one can be flagged; skip them per engine if that ever bites.
pub fn simple_problems(sql: &str, backslash_escapes: bool) -> Vec<Problem> {
    let b = sql.as_bytes();
    let mut out = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut comma: Option<usize> = None;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'-' if b.get(i + 1) == Some(&b'-') => {
                i = sql[i..].find('\n').map_or(b.len(), |n| i + n);
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => match sql[i + 2..].find("*/") {
                Some(n) => i += 2 + n + 2,
                None => {
                    out.push(problem(i..i + 2, "sql.problem_unclosed_comment"));
                    break;
                }
            },
            q @ (b'\'' | b'"' | b'`') => match closing_quote(b, i, q, backslash_escapes) {
                Some(end) => {
                    comma = None;
                    i = end + 1;
                }
                None => {
                    out.push(problem(i..i + 1, "sql.problem_unclosed_quote"));
                    break;
                }
            },
            b'[' => {
                comma = None;
                i = sql[i..].find(']').map_or(i + 1, |n| i + n + 1);
            }
            b'$' => {
                comma = None;
                i = dollar_body_end(sql, i).unwrap_or(i + 1);
            }
            b'(' => {
                comma = None;
                open.push(i);
                i += 1;
            }
            b')' => {
                comma = None;
                if open.pop().is_none() {
                    out.push(problem(i..i + 1, "sql.problem_extra_bracket"));
                }
                i += 1;
            }
            b',' => {
                if comma.is_some() {
                    out.push(problem(i..i + 1, "sql.problem_double_comma"));
                }
                comma = Some(i);
                i += 1;
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                comma = None;
                i += 1;
            }
        }
    }
    out.extend(
        open.into_iter()
            .map(|p| problem(p..p + 1, "sql.problem_unclosed_bracket")),
    );
    out.sort_by_key(|p| p.at.start);
    out
}

fn problem(at: Range<usize>, key: &str) -> Problem {
    Problem {
        at,
        message: t(key),
    }
}

/// Where the quote opened at `start` closes. A doubled quote is one quote
/// inside the text; with `backslash` a `\` escapes the byte after it.
fn closing_quote(b: &[u8], start: usize, q: u8, backslash: bool) -> Option<usize> {
    let mut i = start + 1;
    while i < b.len() {
        match b[i] {
            b'\\' if backslash => i += 2,
            c if c == q && b.get(i + 1) == Some(&q) => i += 2,
            c if c == q => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// Past the end of a Postgres `$tag$ .. $tag$` body opened at `start`, or
/// `None` when `$` does not open one there (`$1`, a lone `$`, no closing tag).
fn dollar_body_end(sql: &str, start: usize) -> Option<usize> {
    let rest = &sql[start + 1..];
    let tag_len = rest.find('$')?;
    let tag = &rest[..tag_len];
    let valid = tag
        .chars()
        .enumerate()
        .all(|(k, c)| c == '_' || c.is_ascii_alphabetic() || (k > 0 && c.is_ascii_digit()));
    if !valid {
        return None;
    }
    let delim = &sql[start..start + tag_len + 2];
    let body = start + delim.len();
    sql[body..].find(delim).map(|n| body + n + delim.len())
}

#[cfg(test)]
#[path = "problems_tests.rs"]
mod tests;
