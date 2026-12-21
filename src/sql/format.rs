//! **Format SQL**: lay a query out one clause per line, in the style the user
//! picked under Settings -> SQL. The tokenising and line breaking are
//! `sqlformat`'s; this module maps Octa's settings onto it and adds the one
//! style it lacks, leading commas.

use serde::{Deserialize, Serialize};

use crate::db::{DbEngine, QueryLanguage};
use crate::formats::sql_dump_reader::skip_atom;

/// How keywords (`SELECT`, `from`, `Join`) come out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KeywordCase {
    #[default]
    Upper,
    Lower,
    /// Leave every keyword as it was typed.
    AsWritten,
}

/// What one indentation step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum IndentStyle {
    TwoSpaces,
    #[default]
    FourSpaces,
    Tab,
}

/// Where the comma between two list items goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CommaStyle {
    /// `a,` then `b` on the next line.
    #[default]
    Trailing,
    /// `a` then `, b` on the next line.
    Leading,
}

/// The dialect decides only what counts as one token: `[a b]` is a quoted
/// name on SQL Server and an array elsewhere, `'C:\'` a whole string on
/// Postgres and an open one on MySQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatDialect {
    #[default]
    Generic,
    /// Postgres and DuckDB (the local workspace).
    Postgres,
    /// Postgres with backslash escapes.
    Redshift,
    SqlServer,
    MySql,
    /// The warehouses whose strings take `\'` for a quote.
    Backslash,
    /// MongoDB's shell language, laid out by `db::mongo_shell::format`;
    /// sqlformat never sees it.
    MongoShell,
}

impl FormatDialect {
    /// The dialect of a query run on `engine`, or locally when `None`.
    pub fn for_target(engine: Option<DbEngine>) -> Self {
        match engine {
            None
            | Some(
                DbEngine::DuckDb
                | DbEngine::Postgres
                | DbEngine::CockroachDb
                | DbEngine::YugabyteDb,
            ) => Self::Postgres,
            Some(DbEngine::Redshift) => Self::Redshift,
            Some(DbEngine::Mssql) => Self::SqlServer,
            Some(DbEngine::MySql) => Self::MySql,
            Some(
                DbEngine::Databricks
                | DbEngine::BigQuery
                | DbEngine::Snowflake
                | DbEngine::ClickHouse,
            ) => Self::Backslash,
            Some(e) if e.query_language() == Some(QueryLanguage::MongoShell) => Self::MongoShell,
            Some(_) => Self::Generic,
        }
    }

    /// Whether `\'` is a quote inside a string. Anywhere else `'C:\'` is a
    /// whole string and must stay one.
    pub fn backslash_escapes(self) -> bool {
        matches!(self, Self::MySql | Self::Backslash | Self::Redshift)
    }
}

/// The user's formatting style, stored in `settings.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SqlFormatOptions {
    pub keyword_case: KeywordCase,
    pub indent: IndentStyle,
    pub commas: CommaStyle,
    /// `JOIN` starts a clause of its own, level with `FROM`, instead of being
    /// indented under it.
    pub joins_top_level: bool,
    /// A list shorter than this many characters stays on one line
    /// (`SELECT a, b, c`). `0` puts every item on a line of its own.
    pub inline_width: usize,
    /// Empty lines between two statements.
    pub blank_lines_between: u8,
    /// A clause whose body is shorter than this stays on its keyword's line
    /// (`GROUP BY c.name`, a short subquery in brackets). `None` follows
    /// `inline_width`, which set both before the two were separate. Applies
    /// only while `inline_width` is above 0.
    pub clause_width: Option<usize>,
    /// A bracket shorter than this stays on one line (`coalesce(a, 0)`,
    /// `IN (1, 2, 3)`); longer ones put each item on a line of its own.
    pub bracket_width: usize,
    /// The whole statement on one line: tidies spacing and keyword case and
    /// breaks nothing. The widths above do not apply.
    pub one_line: bool,
    /// End the text with `;` when the last statement has none.
    pub final_semicolon: bool,
}

impl Default for SqlFormatOptions {
    fn default() -> Self {
        Self {
            keyword_case: KeywordCase::Upper,
            indent: IndentStyle::FourSpaces,
            commas: CommaStyle::Trailing,
            joins_top_level: false,
            inline_width: 0,
            blank_lines_between: 1,
            clause_width: None,
            bracket_width: 50,
            one_line: false,
            final_semicolon: false,
        }
    }
}

impl SqlFormatOptions {
    /// The clause width in effect: its own, or the list width's.
    pub fn effective_clause_width(&self) -> usize {
        self.clause_width.unwrap_or(self.inline_width)
    }
}

impl KeywordCase {
    pub const ALL: &[Self] = &[Self::Upper, Self::Lower, Self::AsWritten];
    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Upper => "enum.sqlfmt_upper",
            Self::Lower => "enum.sqlfmt_lower",
            Self::AsWritten => "enum.sqlfmt_as_written",
        })
    }
}

impl IndentStyle {
    pub const ALL: &[Self] = &[Self::TwoSpaces, Self::FourSpaces, Self::Tab];
    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::TwoSpaces => "enum.sqlfmt_two_spaces",
            Self::FourSpaces => "enum.sqlfmt_four_spaces",
            Self::Tab => "enum.sqlfmt_tab",
        })
    }
}

impl CommaStyle {
    pub const ALL: &[Self] = &[Self::Trailing, Self::Leading];
    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Trailing => "enum.sqlfmt_trailing",
            Self::Leading => "enum.sqlfmt_leading",
        })
    }
}

/// Format `sql` in the given style. Comments are kept; only whitespace,
/// keyword case and comma placement change, so the statement means the same.
pub fn format_sql(sql: &str, opts: &SqlFormatOptions, dialect: FormatDialect) -> String {
    if dialect == FormatDialect::MongoShell {
        let indent = match opts.indent {
            IndentStyle::TwoSpaces => "  ",
            IndentStyle::FourSpaces => "    ",
            IndentStyle::Tab => "\t",
        };
        return crate::db::mongo_shell::format(sql, indent).unwrap_or_else(|| sql.to_string());
    }
    let options = sqlformat::FormatOptions {
        indent: match opts.indent {
            IndentStyle::TwoSpaces => sqlformat::Indent::Spaces(2),
            IndentStyle::FourSpaces => sqlformat::Indent::Spaces(4),
            IndentStyle::Tab => sqlformat::Indent::Tabs,
        },
        uppercase: match opts.keyword_case {
            KeywordCase::Upper => Some(true),
            KeywordCase::Lower => Some(false),
            KeywordCase::AsWritten => None,
        },
        // sqlformat counts line breaks, the setting counts empty lines.
        lines_between_queries: opts.blank_lines_between.saturating_add(1),
        max_inline_arguments: (opts.inline_width > 0).then_some(opts.inline_width),
        // Only with a list width: alone, sqlformat leaves a clause's items
        // unindented at column 0 (`SELECT a,\nb,\nc`).
        max_inline_top_level: {
            let w = opts.effective_clause_width();
            (w > 0 && opts.inline_width > 0).then_some(w)
        },
        max_inline_block: opts.bracket_width,
        inline: opts.one_line,
        joins_as_top_level: opts.joins_top_level,
        dialect: match dialect {
            FormatDialect::Generic
            | FormatDialect::MySql
            | FormatDialect::Backslash
            | FormatDialect::MongoShell => sqlformat::Dialect::Generic,
            FormatDialect::Postgres | FormatDialect::Redshift => sqlformat::Dialect::PostgreSql,
            FormatDialect::SqlServer => sqlformat::Dialect::SQLServer,
        },
        ..Default::default()
    };
    let Some(shielded) = Shielded::new(sql, dialect, opts.one_line) else {
        return sql.to_string();
    };
    let out = sqlformat::format(&shielded.sql, &sqlformat::QueryParams::None, &options);
    let out = shielded.restore(&out);
    let out = match opts.commas {
        // One line has no line starts to move commas to.
        CommaStyle::Leading if !opts.one_line => move_commas_to_line_start(&out, dialect),
        _ => out,
    };
    if opts.final_semicolon {
        add_final_semicolon(&out)
    } else {
        out
    }
}

/// Words `sqlformat` takes for keywords that are column names far more often.
/// In capitals they renamed the result's column, and ClickHouse, whose names
/// care about case, no longer found them.
const NAMES: &[&str] = &[
    "ACTION",
    "CHANGED",
    "CHECKSUM",
    "COLUMNS",
    "COMMENT",
    "DAY",
    "DYNAMIC",
    "ENGINE",
    "EVENTS",
    "FIELDS",
    "FILE",
    "FIXED",
    "GLOBAL",
    "HOSTS",
    "HOUR",
    "KEY",
    "KEYS",
    "LANGUAGE",
    "LEVEL",
    "LINES",
    "LOCAL",
    "LOGS",
    "MASTER",
    "MEDIUM",
    "MINUTE",
    "MODE",
    "MONTH",
    "NAMES",
    "OPEN",
    "PAGE",
    "PARTIAL",
    "PARTITIONS",
    "PASSWORD",
    "PRIVILEGES",
    "PROCESS",
    "RULE",
    "SECOND",
    "SECURITY",
    "SESSION",
    "SHARE",
    "START",
    "STATUS",
    "STOP",
    "STORAGE",
    "STRING",
    "SUPER",
    "TYPE",
    "TYPES",
    "USAGE",
    "VARIABLES",
    "WORK",
];

/// Like [`skip_atom`], with the rules of `dialect`.
fn skip_quoted(sql: &str, i: usize, dialect: FormatDialect) -> Option<usize> {
    let b = sql.as_bytes();
    let escapes = dialect.backslash_escapes();
    // `E'it\'s'` is Postgres' and DuckDB's own spelling of an escape.
    let e_string =
        b[i] == b'\'' && i > 0 && matches!(b[i - 1], b'E' | b'e') && (i == 1 || !is_word(b[i - 2]));
    match b[i] {
        b'\'' | b'"' if escapes || e_string => {
            let mut j = i + 1;
            while j < b.len() {
                match b[j] {
                    b'\\' => j += 2,
                    c if c == b[i] && b.get(j + 1) == Some(&c) => j += 2,
                    c if c == b[i] => return Some(j + 1),
                    _ => j += 1,
                }
            }
            Some(b.len())
        }
        b'#' if matches!(dialect, FormatDialect::MySql | FormatDialect::Backslash) => {
            Some(sql[i..].find('\n').map_or(b.len(), |n| i + n + 1))
        }
        b'#' => None,
        // On MySQL `5--1` is minus minus one.
        b'-' if dialect == FormatDialect::MySql
            && b.get(i + 2).is_some_and(|c| !c.is_ascii_whitespace()) =>
        {
            None
        }
        b'[' if dialect == FormatDialect::SqlServer => {
            Some(sql[i..].find(']').map_or(b.len(), |n| i + n + 1))
        }
        _ => skip_atom(b, i),
    }
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || !c.is_ascii()
}

/// Where the number starting at `i` ends: `1_000`, `0x1F`, `.5`, `1.5E+3`.
fn number_end(b: &[u8], i: usize) -> usize {
    let hex = b[i] == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X'));
    let mut j = i;
    while j < b.len() {
        let exponent_sign =
            !hex && matches!(b[j], b'+' | b'-') && j > i && matches!(b[j - 1], b'e' | b'E');
        if !(is_word(b[j]) || b[j] == b'.' || exponent_sign) {
            break;
        }
        j += 1;
    }
    j
}

/// What `sqlformat` would read wrongly, each piece behind a made-up word as
/// long as itself, so it lays the query out as if the piece stood there. It
/// took `\'` for a quote everywhere, cut `1_000` into `1 _000` (one, named
/// `_000`) and gave names like `status` the case of a keyword.
struct Shielded {
    sql: String,
    marker: char,
    pieces: Vec<String>,
}

impl Shielded {
    /// `None` when the text already holds every marker there is.
    fn new(sql: &str, dialect: FormatDialect, one_line: bool) -> Option<Self> {
        // Letters of two bytes each, so they count as part of a word.
        let marker = ('\u{180}'..='\u{1bf}').find(|c| !sql.contains(*c))?;
        let b = sql.as_bytes();
        let mut out = Self {
            sql: String::with_capacity(sql.len()),
            marker,
            pieces: Vec::new(),
        };
        // The last piece that is no space or comment, in capitals.
        let mut before = String::new();
        let mut i = 0usize;
        while i < b.len() {
            if let Some(next) = skip_quoted(sql, i, dialect) {
                let piece = &sql[i..next];
                let line_comment = matches!(b[i], b'-' | b'#');
                if line_comment && one_line {
                    // Nothing else ends it on one line: the rest of the query
                    // became part of the comment. Comments nest in Postgres
                    // and DuckDB, so neither mark may stay inside.
                    let note = piece.trim_start_matches(['-', '#']).trim();
                    let note = note.replace("*/", "* /").replace("/*", "/ *");
                    out.sql.push_str(&format!("/* {note} */ "));
                } else if matches!(b[i], b'\'' | b'"') && piece.contains('\\') {
                    out.hide(piece);
                } else {
                    out.sql.push_str(piece);
                }
                if !line_comment && b[i] != b'/' {
                    before = "'".to_string();
                }
                i = next;
                continue;
            }
            let next_is_digit = b.get(i + 1).is_some_and(u8::is_ascii_digit);
            let starts_number = b[i].is_ascii_digit()
                || (b[i] == b'.' && next_is_digit && (i == 0 || !is_word(b[i - 1])));
            if starts_number {
                let end = number_end(b, i);
                let piece = &sql[i..end];
                let plain = b[i] != b'.' && piece.bytes().all(|c| c.is_ascii_digit() || c == b'.');
                if plain {
                    out.sql.push_str(piece);
                } else {
                    out.hide(piece);
                }
                before = "1".to_string();
                i = end;
                continue;
            }
            if is_word(b[i]) {
                let end = i + b[i..].iter().take_while(|c| is_word(**c)).count();
                let piece = &sql[i..end];
                let word = piece.to_uppercase();
                let keyword = match (before.as_str(), word.as_str()) {
                    ("PRIMARY" | "FOREIGN" | "UNIQUE" | "DUPLICATE", "KEY") => true,
                    // `interval 1 day`
                    ("1" | "'", "DAY" | "HOUR" | "MINUTE" | "MONTH" | "SECOND") => true,
                    // `$name`, `:name`, `@name`
                    ("$" | ":" | "@", _) => true,
                    (".", _) => false,
                    _ => !NAMES.contains(&word.as_str()),
                };
                if keyword {
                    out.sql.push_str(piece);
                } else {
                    out.hide(piece);
                }
                before = word;
                i = end;
                continue;
            }
            out.sql.push(char::from(b[i]));
            if !b[i].is_ascii_whitespace() {
                before = char::from(b[i]).to_string();
            }
            i += 1;
        }
        Some(out)
    }

    fn hide(&mut self, piece: &str) {
        self.sql.push(self.marker);
        self.sql.push_str(&"x".repeat(Self::padding(piece)));
        self.pieces.push(piece.to_string());
    }

    fn padding(piece: &str) -> usize {
        piece.len().saturating_sub(2)
    }

    /// `formatted` with every piece back in its place.
    fn restore(&self, formatted: &str) -> String {
        let mut parts = formatted.split(self.marker);
        let mut out = parts.next().unwrap_or_default().to_string();
        for (part, piece) in parts.zip(&self.pieces) {
            out.push_str(piece);
            out.push_str(&part[Self::padding(piece)..]);
        }
        out
    }
}

/// Append `;` unless the text already ends with one. After a trailing `--`
/// comment it goes on a line of its own, or the comment would swallow it.
fn add_final_semicolon(sql: &str) -> String {
    let body = sql.trim_end();
    if body.is_empty() || body.ends_with(';') {
        return sql.to_string();
    }
    let last_line = body.lines().last().unwrap_or("");
    let sep = if last_line.contains("--") { "\n" } else { "" };
    format!("{body}{sep};{}", &sql[body.len()..])
}

/// Turn `a,\n    b` into `a\n    , b`. Only a comma that ends a line moves,
/// and not one inside a comment or a string written across lines.
fn move_commas_to_line_start(sql: &str, dialect: FormatDialect) -> String {
    let b = sql.as_bytes();
    // Whether each line ends inside a string or a comment.
    let mut inside = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let next = skip_quoted(sql, i, dialect).unwrap_or(i + 1);
        let atom = next > i + 1;
        inside.extend(b[i..next].iter().filter(|c| **c == b'\n').map(|_| atom));
        i = next;
    }
    let lines: Vec<&str> = sql.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut carry = false;
    for (i, line) in lines.iter().enumerate() {
        let mut line = (*line).to_string();
        if carry {
            let body = line.trim_start();
            let indent = &line[..line.len() - body.len()];
            line = format!("{indent}, {body}");
            carry = false;
        }
        let has_next = lines.get(i + 1).is_some_and(|n| !n.trim().is_empty());
        if has_next && inside.get(i) == Some(&false) && line.trim_end().ends_with(',') {
            let trimmed = line.trim_end();
            line = trimmed[..trimmed.len() - 1].to_string();
            carry = true;
        }
        out.push(line);
    }
    let mut joined = out.join("\n");
    if sql.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
