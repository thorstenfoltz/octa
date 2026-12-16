//! MongoDB's own query language, written as in `mongosh`:
//! `db.orders.find({ status: "A" }).sort({ total: -1 }).limit(10)`,
//! `db.orders.aggregate([...])`, `countDocuments`, `estimatedDocumentCount`,
//! `distinct`. The text is read here into the driver's calls, never run as
//! JavaScript; the values are the shell's: unquoted keys, either quote,
//! trailing commas, comments, `ObjectId(..)`, `ISODate(..)`, `new Date(..)`,
//! `NumberLong(..)`, `NumberDecimal(..)`, `UUID(..)`, `/regex/i`.
//!
//! Reads only. A write method, or a pipeline with `$out` or `$merge`, is
//! refused before anything is sent.

use mongodb::bson::{Bson, Document, doc};

/// One query, read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShellQuery {
    /// `db.getSiblingDB("x")`; `None` is the connection's database.
    pub db: Option<String>,
    pub coll: String,
    pub op: Op,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    Find {
        filter: Document,
        projection: Option<Document>,
        sort: Option<Document>,
        skip: u64,
        /// `None` (or the shell's `limit(0)`) for no limit.
        limit: Option<u64>,
    },
    Aggregate {
        pipeline: Vec<Document>,
        allow_disk_use: Option<bool>,
    },
    Count {
        filter: Document,
    },
    EstimatedCount,
    Distinct {
        field: String,
        filter: Document,
    },
}

/// Why the text is not a query Octa reads, and where.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShellError {
    /// Byte offset in the text.
    pub at: usize,
    pub message: String,
}

impl ShellError {
    /// The message with its line and column, for an error shown apart from
    /// the text.
    pub fn located(&self, text: &str) -> String {
        let before = &text[..self.at.min(text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        format!("{} (line {line}, column {column})", self.message)
    }
}

/// Methods that change data. Named so the refusal says so, not "unknown".
const WRITE_METHODS: &[&str] = &[
    "insert",
    "insertOne",
    "insertMany",
    "update",
    "updateOne",
    "updateMany",
    "replaceOne",
    "remove",
    "deleteOne",
    "deleteMany",
    "findOneAndUpdate",
    "findOneAndReplace",
    "findOneAndDelete",
    "findAndModify",
    "bulkWrite",
    "save",
    "drop",
    "renameCollection",
    "createIndex",
    "createIndexes",
    "dropIndex",
    "dropIndexes",
];

/// The methods Octa reads, as the refusals list them.
pub(crate) const READ_METHODS: &str =
    "find, findOne, aggregate, countDocuments, estimatedDocumentCount and distinct";

/// Why `text` is not a query Octa can run, with its line and column; the
/// Ask box's check, so a query Octa would refuse goes back to the model.
pub fn check(text: &str) -> Result<(), String> {
    parse(text).map(|_| ()).map_err(|e| e.located(text))
}

/// Where `text` stops being queries Octa can run (a byte offset) and why;
/// the editor's problem mark, as DuckDB's parser marks local SQL. Each query
/// of the editor is read on its own: Run takes the marked one.
pub fn first_problem(text: &str) -> Option<(usize, String)> {
    let mut p = Parser { s: text, i: 0 };
    while p.peek().is_some() {
        let start = p.i;
        if let Err(e) = p.statement() {
            // A query that does not start with `db` is marked where it starts.
            return Some((e.at.clamp(start, text.len()), e.message));
        }
        p.eat(b';');
    }
    None
}

/// How a query names `collection` of `database`, as mongosh writes it:
/// `db.orders` on the connection's own database, `db.getSiblingDB("shop")`
/// on another, and `getCollection("..")` for a name a dot cannot carry.
pub fn collection_ref(database: &str, collection: &str, connection_database: &str) -> String {
    let db = if connection_database.trim() == database {
        "db".to_string()
    } else {
        format!("db.getSiblingDB({})", js_string(database))
    };
    let plain = collection
        .bytes()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && collection
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_');
    if plain {
        format!("{db}.{collection}")
    } else {
        format!("{db}.getCollection({})", js_string(collection))
    }
}

/// `s` in double quotes, `"` and `\` escaped.
fn js_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl ShellQuery {
    /// The server's `explain` command for this query, at the verbosity that
    /// plans and runs nothing (`queryPlanner`). `countDocuments` is planned
    /// as the `count` command, the same match over the same index.
    pub(crate) fn explain_command(&self) -> Document {
        let coll = self.coll.as_str();
        let inner = match &self.op {
            Op::Find {
                filter,
                projection,
                sort,
                skip,
                limit,
            } => {
                let mut d = doc! { "find": coll, "filter": filter.clone() };
                if let Some(p) = projection {
                    d.insert("projection", p.clone());
                }
                if let Some(s) = sort {
                    d.insert("sort", s.clone());
                }
                if *skip > 0 {
                    d.insert("skip", i64::try_from(*skip).unwrap_or(i64::MAX));
                }
                if let Some(l) = limit {
                    d.insert("limit", i64::try_from(*l).unwrap_or(i64::MAX));
                }
                d
            }
            Op::Aggregate {
                pipeline,
                allow_disk_use,
            } => {
                let mut d = doc! { "aggregate": coll, "pipeline": pipeline.clone(), "cursor": {} };
                if let Some(a) = allow_disk_use {
                    d.insert("allowDiskUse", *a);
                }
                d
            }
            Op::Count { filter } => doc! { "count": coll, "query": filter.clone() },
            Op::EstimatedCount => doc! { "count": coll },
            Op::Distinct { field, filter } => {
                doc! { "distinct": coll, "key": field.as_str(), "query": filter.clone() }
            }
        };
        doc! { "explain": inner, "verbosity": "queryPlanner" }
    }
}

/// Reads `text` as one MongoDB query.
pub(crate) fn parse(text: &str) -> Result<ShellQuery, ShellError> {
    let mut p = Parser { s: text, i: 0 };
    let query = p.statement()?;
    p.eat(b';');
    if p.peek().is_some() {
        return Err(p.error("Octa runs one query at a time, and more text follows this one"));
    }
    Ok(query)
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

type Res<T> = Result<T, ShellError>;

fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn ident_char(c: u8) -> bool {
    ident_start(c) || c.is_ascii_digit()
}

impl<'a> Parser<'a> {
    fn error(&self, message: impl Into<String>) -> ShellError {
        ShellError {
            at: self.i.min(self.s.len()),
            message: message.into(),
        }
    }

    /// Skips white space and `//` and `/* */` comments.
    fn ws(&mut self) {
        let b = self.s.as_bytes();
        loop {
            while self.i < b.len() && b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.s[self.i..].starts_with("//") {
                self.i = self.s[self.i..].find('\n').map_or(b.len(), |n| self.i + n);
            } else if self.s[self.i..].starts_with("/*") {
                self.i = self.s[self.i + 2..]
                    .find("*/")
                    .map_or(b.len(), |n| self.i + 2 + n + 2);
            } else {
                return;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.as_bytes().get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: u8, what: &str) -> Res<()> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(self.error(format!("Expected {what}")))
        }
    }

    fn ident(&mut self) -> Option<&'a str> {
        let b = self.s.as_bytes();
        if !self.peek().is_some_and(ident_start) {
            return None;
        }
        let start = self.i;
        while self.i < b.len() && ident_char(b[self.i]) {
            self.i += 1;
        }
        Some(&self.s[start..self.i])
    }

    /// `db`, the database and collection, the method and its cursor methods.
    fn statement(&mut self) -> Res<ShellQuery> {
        if self.ident() != Some("db") {
            return Err(ShellError {
                at: 0,
                message: format!(
                    "Octa reads MongoDB queries written as in mongosh, such as \
                     db.orders.find({{ status: \"A\" }}). It runs {READ_METHODS}"
                ),
            });
        }
        let mut db = None;
        let mut coll: Vec<String> = Vec::new();
        let (method, at) = loop {
            if self.eat(b'[') {
                coll.push(self.string()?);
                self.expect(b']', "a closing ]")?;
                continue;
            }
            self.expect(b'.', "a dot and a collection, as in db.orders.find()")?;
            let at = self.i;
            let name = self
                .ident()
                .ok_or_else(|| self.error("Expected a collection name"))?;
            if self.peek() != Some(b'(') {
                coll.push(name.to_string());
                continue;
            }
            if !coll.is_empty() {
                break (name, at);
            }
            let args = self.args()?;
            match name {
                "getSiblingDB" if db.is_none() => db = Some(one_string(&args, name, at)?),
                "getCollection" => coll.push(one_string(&args, name, at)?),
                _ => {
                    return Err(ShellError {
                        at,
                        message: format!(
                            "Name a collection before {name}(), as in db.orders.find()"
                        ),
                    });
                }
            }
        };
        let coll = coll.join(".");
        if WRITE_METHODS.contains(&method) {
            return Err(ShellError {
                at,
                message: format!(
                    "{method} changes data, and Octa only reads from MongoDB. It runs \
                     {READ_METHODS}"
                ),
            });
        }
        let args = self.args()?;
        let mut op = match method {
            "find" | "findOne" => Op::Find {
                filter: doc_arg(&args, 0, method, at)?.unwrap_or_default(),
                projection: doc_arg(&args, 1, method, at)?,
                sort: None,
                skip: 0,
                limit: (method == "findOne").then_some(1),
            },
            "aggregate" => {
                let (pipeline, options) = match args.first() {
                    Some(Bson::Array(stages)) => (stages.clone(), doc_arg(&args, 1, method, at)?),
                    _ => (args.clone(), None),
                };
                let pipeline = pipeline
                    .into_iter()
                    .map(|s| match s {
                        Bson::Document(d) => Ok(d),
                        _ => Err(ShellError {
                            at,
                            message: "Every stage of a pipeline is an object, as in \
                                      { $match: { status: \"A\" } }"
                                .into(),
                        }),
                    })
                    .collect::<Res<Vec<_>>>()?;
                if let Some(stage) = pipeline
                    .iter()
                    .find_map(|d| d.keys().find(|k| *k == "$out" || *k == "$merge"))
                {
                    return Err(ShellError {
                        at,
                        message: format!(
                            "A pipeline with {stage} writes a collection, and Octa only reads \
                             from MongoDB"
                        ),
                    });
                }
                let allow_disk_use = options.and_then(|o| o.get_bool("allowDiskUse").ok());
                Op::Aggregate {
                    pipeline,
                    allow_disk_use,
                }
            }
            "countDocuments" | "count" => Op::Count {
                filter: doc_arg(&args, 0, method, at)?.unwrap_or_default(),
            },
            "estimatedDocumentCount" => Op::EstimatedCount,
            "distinct" => Op::Distinct {
                field: match args.first() {
                    Some(Bson::String(f)) => f.clone(),
                    _ => {
                        return Err(ShellError {
                            at,
                            message: "distinct takes the field's name first, as in \
                                      distinct(\"status\")"
                                .into(),
                        });
                    }
                },
                filter: doc_arg(&args, 1, method, at)?.unwrap_or_default(),
            },
            _ => {
                return Err(ShellError {
                    at,
                    message: format!(
                        "Octa does not know the method {method}. It runs {READ_METHODS}"
                    ),
                });
            }
        };
        // Cursor methods: on a find, and the harmless ones on anything.
        while self.eat(b'.') {
            let at = self.i;
            let name = self
                .ident()
                .ok_or_else(|| self.error("Expected a method name"))?;
            let args = self.args()?;
            match (&mut op, name) {
                (_, "toArray" | "pretty" | "batchSize" | "maxTimeMS" | "comment") => {}
                (Op::Find { sort, .. }, "sort") => *sort = doc_arg(&args, 0, name, at)?,
                (Op::Find { projection, .. }, "projection" | "project") => {
                    *projection = doc_arg(&args, 0, name, at)?;
                }
                (Op::Find { limit, .. }, "limit") => {
                    let n = whole_arg(&args, name, at)?;
                    *limit = (n != 0).then_some(n.unsigned_abs());
                }
                (Op::Find { skip, .. }, "skip") => {
                    *skip = whole_arg(&args, name, at)?.unsigned_abs()
                }
                (Op::Find { filter, .. }, "count") => {
                    op = Op::Count {
                        filter: std::mem::take(filter),
                    };
                }
                (Op::Aggregate { allow_disk_use, .. }, "allowDiskUse") => {
                    *allow_disk_use = Some(!matches!(args.first(), Some(Bson::Boolean(false))));
                }
                _ => {
                    return Err(ShellError {
                        at,
                        message: format!("Octa cannot add {name}() to {method}()"),
                    });
                }
            }
        }
        Ok(ShellQuery { db, coll, op })
    }

    /// `( value, value, ... )`, the opening bracket next.
    fn args(&mut self) -> Res<Vec<Bson>> {
        self.expect(b'(', "an opening (")?;
        let mut out = Vec::new();
        loop {
            if self.eat(b')') {
                return Ok(out);
            }
            out.push(self.value()?);
            if !self.eat(b',') {
                self.expect(b')', "a comma or a closing )")?;
                return Ok(out);
            }
        }
    }

    fn value(&mut self) -> Res<Bson> {
        let Some(c) = self.peek() else {
            return Err(self.error("The query ends where a value should follow"));
        };
        match c {
            b'{' => Ok(Bson::Document(self.object()?)),
            b'[' => Ok(Bson::Array(self.array()?)),
            b'"' | b'\'' | b'`' => Ok(Bson::String(self.string()?)),
            b'/' => self.regex(),
            b'-' | b'+' | b'.' | b'0'..=b'9' => self.number(),
            _ => {
                let at = self.i;
                let word = self.ident().ok_or_else(|| self.error("Expected a value"))?;
                match word {
                    "true" => Ok(Bson::Boolean(true)),
                    "false" => Ok(Bson::Boolean(false)),
                    "null" => Ok(Bson::Null),
                    "undefined" => Ok(Bson::Undefined),
                    "NaN" => Ok(Bson::Double(f64::NAN)),
                    "Infinity" => Ok(Bson::Double(f64::INFINITY)),
                    "new" => {
                        let at = self.i;
                        let name = self
                            .ident()
                            .ok_or_else(|| self.error("Expected a name after new"))?;
                        self.helper(name, at)
                    }
                    _ => self.helper(word, at),
                }
            }
        }
    }

    fn object(&mut self) -> Res<Document> {
        self.expect(b'{', "an opening {")?;
        let mut d = Document::new();
        loop {
            if self.eat(b'}') {
                return Ok(d);
            }
            let key = match self.peek() {
                Some(b'"' | b'\'' | b'`') => self.string()?,
                Some(c) if c.is_ascii_digit() => {
                    let start = self.i;
                    while self
                        .s
                        .as_bytes()
                        .get(self.i)
                        .is_some_and(u8::is_ascii_digit)
                    {
                        self.i += 1;
                    }
                    self.s[start..self.i].to_string()
                }
                _ => self
                    .ident()
                    .ok_or_else(|| self.error("Expected a field name"))?
                    .to_string(),
            };
            self.expect(b':', "a colon after the field name")?;
            let v = self.value()?;
            d.insert(key, v);
            if !self.eat(b',') {
                self.expect(b'}', "a comma or a closing }")?;
                return Ok(d);
            }
        }
    }

    fn array(&mut self) -> Res<Vec<Bson>> {
        self.expect(b'[', "an opening [")?;
        let mut out = Vec::new();
        loop {
            if self.eat(b']') {
                return Ok(out);
            }
            out.push(self.value()?);
            if !self.eat(b',') {
                self.expect(b']', "a comma or a closing ]")?;
                return Ok(out);
            }
        }
    }

    /// A quoted string in any of JavaScript's three quotes, escapes read.
    fn string(&mut self) -> Res<String> {
        let start = self.i;
        let q = match self.peek() {
            Some(q @ (b'"' | b'\'' | b'`')) => q as char,
            _ => return Err(self.error("Expected a quoted string")),
        };
        self.i += 1;
        let mut out = String::new();
        let mut chars = self.s[self.i..].char_indices();
        while let Some((n, c)) = chars.next() {
            if c == q {
                self.i += n + 1;
                return Ok(out);
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let Some((_, e)) = chars.next() else { break };
            match e {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'v' => out.push('\u{b}'),
                '0' => out.push('\0'),
                '\n' => {}
                'u' | 'x' => {
                    let len = if e == 'x' { 2 } else { 4 };
                    let hex: String = chars.clone().take(len).map(|(_, c)| c).collect();
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) if hex.len() == len => {
                            out.push(ch);
                            for _ in 0..len {
                                chars.next();
                            }
                        }
                        _ => {
                            self.i += n;
                            return Err(self.error(format!("\\{e} needs {len} hex digits")));
                        }
                    }
                }
                other => out.push(other),
            }
        }
        self.i = start;
        Err(self.error("This string has no closing quote"))
    }

    fn number(&mut self) -> Res<Bson> {
        let start = self.i;
        let b = self.s.as_bytes();
        if matches!(b.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
            // `-Infinity`
            if self.s[self.i..].starts_with("Infinity") {
                self.i += "Infinity".len();
                let sign = if b[start] == b'-' { -1.0 } else { 1.0 };
                return Ok(Bson::Double(sign * f64::INFINITY));
            }
        }
        while self.i < b.len()
            && (b[self.i].is_ascii_digit()
                || b[self.i] == b'.'
                || b[self.i] == b'e'
                || b[self.i] == b'E'
                || ((b[self.i] == b'-' || b[self.i] == b'+')
                    && matches!(b[self.i - 1], b'e' | b'E')))
        {
            self.i += 1;
        }
        let text = self.s[start..self.i].trim_start_matches('+');
        if !text.contains(['.', 'e', 'E'])
            && let Ok(n) = text.parse::<i64>()
        {
            // As mongosh sends them: a whole number that fits is a 32-bit one.
            return Ok(i32::try_from(n).map_or(Bson::Int64(n), Bson::Int32));
        }
        text.parse::<f64>()
            .map(Bson::Double)
            .map_err(|_| ShellError {
                at: start,
                message: format!("{} is not a number", &self.s[start..self.i]),
            })
    }

    /// `/pattern/flags`, a slash inside `[...]` or after `\` belonging to it.
    fn regex(&mut self) -> Res<Bson> {
        let start = self.i;
        self.i += 1;
        let b = self.s.as_bytes();
        let mut class = false;
        let body_start = self.i;
        loop {
            match b.get(self.i) {
                None | Some(b'\n') => {
                    self.i = start;
                    return Err(self.error("This regular expression has no closing /"));
                }
                Some(b'\\') => self.i += 2,
                Some(b'[') => {
                    class = true;
                    self.i += 1;
                }
                Some(b']') => {
                    class = false;
                    self.i += 1;
                }
                Some(b'/') if !class => break,
                Some(_) => self.i += 1,
            }
        }
        let pattern = self.s[body_start..self.i].to_string();
        self.i += 1;
        let flags_start = self.i;
        while b.get(self.i).is_some_and(u8::is_ascii_alphabetic) {
            self.i += 1;
        }
        let flags = self.s[flags_start..self.i].to_string();
        regex(pattern, &flags).map_err(|m| ShellError {
            at: start,
            message: m,
        })
    }

    /// `ObjectId("..")`, `ISODate("..")` and the shell's other value makers.
    fn helper(&mut self, name: &str, at: usize) -> Res<Bson> {
        if self.peek() != Some(b'(') {
            return Err(ShellError {
                at,
                message: format!("{name} is not a value Octa knows. Text goes in quotes"),
            });
        }
        let args = self.args()?;
        let fail = |message: String| ShellError { at, message };
        let text = |i: usize| match args.get(i) {
            Some(Bson::String(s)) => Some(s.clone()),
            Some(Bson::Int32(n)) => Some(n.to_string()),
            Some(Bson::Int64(n)) => Some(n.to_string()),
            Some(Bson::Double(f)) => Some(f.to_string()),
            _ => None,
        };
        use mongodb::bson::oid::ObjectId;
        match name {
            "ObjectId" | "ObjectID" => match text(0) {
                None => Ok(Bson::ObjectId(ObjectId::new())),
                Some(hex) => ObjectId::parse_str(&hex)
                    .map(Bson::ObjectId)
                    .map_err(|_| fail(format!("{hex} is not an ObjectId of 24 hex digits"))),
            },
            "ISODate" | "Date" => match args.first() {
                None => Ok(Bson::DateTime(mongodb::bson::DateTime::now())),
                Some(Bson::String(s)) => date(s).map(Bson::DateTime).ok_or_else(|| {
                    fail(format!(
                        "{s} is not a date Octa reads, such as 2026-01-31 or 2026-01-31T10:00:00Z"
                    ))
                }),
                Some(v) => v
                    .as_i64()
                    .or_else(|| v.as_i32().map(i64::from))
                    .or_else(|| v.as_f64().map(|f| f as i64))
                    .map(|ms| Bson::DateTime(mongodb::bson::DateTime::from_millis(ms)))
                    .ok_or_else(|| fail(format!("{name} takes a date in quotes or milliseconds"))),
            },
            "NumberInt" | "Int32" => text(0)
                .and_then(|t| t.trim().parse::<i32>().ok())
                .map(Bson::Int32)
                .ok_or_else(|| fail(format!("{name} takes a whole number"))),
            "NumberLong" | "Long" => text(0)
                .and_then(|t| t.trim().parse::<i64>().ok())
                .map(Bson::Int64)
                .ok_or_else(|| fail(format!("{name} takes a whole number"))),
            "NumberDecimal" | "Decimal128" => text(0)
                .and_then(|t| t.trim().parse::<mongodb::bson::Decimal128>().ok())
                .map(Bson::Decimal128)
                .ok_or_else(|| fail(format!("{name} takes a number in quotes"))),
            "Double" => text(0)
                .and_then(|t| t.trim().parse::<f64>().ok())
                .map(Bson::Double)
                .ok_or_else(|| fail(format!("{name} takes a number"))),
            "UUID" => text(0)
                .and_then(|t| mongodb::bson::Uuid::parse_str(t.trim()).ok())
                .map(Bson::from)
                .ok_or_else(|| fail(format!("{name} takes a UUID in quotes"))),
            "RegExp" => match (args.first(), text(1)) {
                (Some(Bson::String(p)), flags) => {
                    regex(p.clone(), &flags.unwrap_or_default()).map_err(fail)
                }
                (Some(Bson::RegularExpression(r)), _) => Ok(Bson::RegularExpression(r.clone())),
                _ => Err(fail("RegExp takes a pattern in quotes".into())),
            },
            "MinKey" => Ok(Bson::MinKey),
            "MaxKey" => Ok(Bson::MaxKey),
            _ => Err(fail(format!("Octa does not know {name}()"))),
        }
    }
}

fn regex(pattern: String, flags: &str) -> Result<Bson, String> {
    let mut options: Vec<char> = flags.chars().collect();
    options.sort_unstable();
    options.dedup();
    if let Some(bad) = options.iter().find(|c| !"ilmsux".contains(**c)) {
        return Err(format!("MongoDB knows no regular expression flag {bad}"));
    }
    let options: String = options.into_iter().collect();
    Ok(Bson::RegularExpression(mongodb::bson::Regex {
        pattern: pattern
            .try_into()
            .map_err(|_| "A regular expression cannot hold a zero byte".to_string())?,
        options: options
            .try_into()
            .map_err(|_| "A regular expression cannot hold a zero byte".to_string())?,
    }))
}

/// A date as `ISODate` reads it. A time without a zone is UTC.
fn date(s: &str) -> Option<mongodb::bson::DateTime> {
    let s = s.trim();
    let millis = chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.timestamp_millis())
        .ok()
        .or_else(|| {
            [
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%d %H:%M:%S%.f",
                "%Y-%m-%dT%H:%M",
                "%Y-%m-%d %H:%M",
            ]
            .iter()
            .find_map(|f| chrono::NaiveDateTime::parse_from_str(s, f).ok())
            .or_else(|| {
                chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .ok()
                    .and_then(|d| d.and_hms_opt(0, 0, 0))
            })
            .map(|d| d.and_utc().timestamp_millis())
        })?;
    Some(mongodb::bson::DateTime::from_millis(millis))
}

fn one_string(args: &[Bson], name: &str, at: usize) -> Res<String> {
    match args {
        [Bson::String(s)] => Ok(s.clone()),
        _ => Err(ShellError {
            at,
            message: format!("{name} takes one name in quotes"),
        }),
    }
}

/// Argument `i` as an object; `None` when it is not given.
fn doc_arg(args: &[Bson], i: usize, name: &str, at: usize) -> Res<Option<Document>> {
    match args.get(i) {
        None | Some(Bson::Null | Bson::Undefined) => Ok(None),
        Some(Bson::Document(d)) => Ok(Some(d.clone())),
        Some(_) => Err(ShellError {
            at,
            message: format!("{name} takes an object here, as in {{ status: \"A\" }}"),
        }),
    }
}

fn whole_arg(args: &[Bson], name: &str, at: usize) -> Res<i64> {
    match args.first() {
        Some(Bson::Int32(n)) => Ok(i64::from(*n)),
        Some(Bson::Int64(n)) => Ok(*n),
        Some(Bson::Double(f)) if f.fract() == 0.0 => Ok(*f as i64),
        _ => Err(ShellError {
            at,
            message: format!("{name} takes a whole number"),
        }),
    }
}

/// Widest a bracket may be and still stay on one line.
const INLINE: usize = 60;

/// Lays a query out as mongosh users write one: a bracket that fits in
/// [`INLINE`] characters stays on one line (`{ status: "A" }`), a longer one
/// puts each item on its own line, `indent` deeper, and a call on one object
/// or array keeps it beside its parentheses (`aggregate([`). Strings, regex
/// literals and comments are kept as written; a line break between two
/// queries stays. `None` when the brackets or quotes do not pair up, so a
/// half-typed query is left alone.
pub fn format(text: &str, indent: &str) -> Option<String> {
    let tokens = tokens(text)?;
    let mut items = tree(&mut tokens.iter(), None)?;
    let mut out = String::new();
    Layout {
        indent,
        out: &mut out,
    }
    .seq(&items.pop()?, Some(0))?;
    let mut out = out.trim_end().to_string();
    if text.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Tok<'a> {
    Open(u8),
    Close(u8),
    Comma,
    Colon,
    Dot,
    Semi,
    /// A name, number, string, regex literal or block comment: kept as written.
    Word(&'a str),
    /// The comment, and whether it starts its own line.
    LineComment(&'a str, bool),
    /// Line breaks between two queries (1, or 2 for a blank line).
    Break(usize),
}

fn tokens(s: &str) -> Option<Vec<Tok<'_>>> {
    const PUNCT: &[u8] = b"{}[](),:;.\"'`";
    let b = s.as_bytes();
    let mut out: Vec<Tok> = Vec::new();
    let (mut i, mut depth, mut breaks) = (0, 0usize, 0);
    while let Some(&c) = b.get(i) {
        if c.is_ascii_whitespace() {
            breaks += usize::from(c == b'\n');
            i += 1;
            continue;
        }
        // A line that starts with `.` goes on with the chain above it.
        if depth == 0
            && breaks > 0
            && c != b'.'
            && !matches!(out.last(), None | Some(Tok::Dot | Tok::Break(_)))
        {
            out.push(Tok::Break(breaks.min(2)));
        }
        let own_line = breaks > 0 || out.is_empty();
        breaks = 0;
        let start = i;
        let next = b.get(i + 1).copied();
        let tok = match c {
            b'{' | b'[' | b'(' => {
                depth += 1;
                i += 1;
                Tok::Open(c)
            }
            b'}' | b']' | b')' => {
                depth = depth.checked_sub(1)?;
                i += 1;
                Tok::Close(c)
            }
            b',' | b':' | b'.' | b';' => {
                i += 1;
                match c {
                    b',' => Tok::Comma,
                    b':' => Tok::Colon,
                    b'.' => Tok::Dot,
                    _ => Tok::Semi,
                }
            }
            b'/' if next == Some(b'/') => {
                i = s[i..].find('\n').map_or(b.len(), |n| i + n);
                Tok::LineComment(&s[start..i], own_line)
            }
            b'/' if next == Some(b'*') => {
                i = s[i + 2..].find("*/").map(|n| i + 2 + n + 2)?;
                Tok::Word(&s[start..i])
            }
            // After an operator a slash starts a regex literal, after a value
            // it divides.
            b'/' if matches!(
                out.last(),
                None | Some(Tok::Open(_) | Tok::Comma | Tok::Colon | Tok::Semi | Tok::Break(_))
            ) =>
            {
                i = regex_end(b, i)?;
                Tok::Word(&s[start..i])
            }
            b'"' | b'\'' | b'`' => {
                i += 1;
                loop {
                    match *b.get(i)? {
                        b'\\' => i += 2,
                        q if q == c => break,
                        _ => i += 1,
                    }
                }
                i += 1;
                Tok::Word(&s[start..i])
            }
            _ => {
                i += 1;
                while let Some(&w) = b.get(i) {
                    let comment = w == b'/' && matches!(b.get(i + 1), Some(b'/' | b'*'));
                    if w.is_ascii_whitespace() || PUNCT.contains(&w) || comment {
                        break;
                    }
                    i += 1;
                }
                Tok::Word(&s[start..i])
            }
        };
        out.push(tok);
    }
    (depth == 0).then_some(out)
}

/// Where the regex literal starting at `i` ends, flags included.
fn regex_end(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    let mut class = false;
    loop {
        match *b.get(i)? {
            b'\\' => i += 1,
            b'\n' => return None,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => break,
            _ => {}
        }
        i += 1;
    }
    i += 1;
    while b.get(i).is_some_and(u8::is_ascii_alphabetic) {
        i += 1;
    }
    Some(i)
}

enum Node<'a> {
    Tok(Tok<'a>),
    /// A bracket and its items, split at its commas.
    Group(u8, Vec<Vec<Node<'a>>>),
}

fn closer(open: u8) -> u8 {
    match open {
        b'{' => b'}',
        b'[' => b']',
        _ => b')',
    }
}

/// The items up to `close`, or to the end of the text when `None`.
fn tree<'a>(
    toks: &mut std::slice::Iter<'_, Tok<'a>>,
    close: Option<u8>,
) -> Option<Vec<Vec<Node<'a>>>> {
    let mut items = vec![Vec::new()];
    while let Some(&t) = toks.next() {
        match t {
            Tok::Open(o) => {
                let inner = tree(toks, Some(closer(o)))?;
                items.last_mut()?.push(Node::Group(o, inner));
            }
            Tok::Close(c) => {
                // A trailing comma leaves an empty last item.
                if items.len() > 1 && items.last().is_some_and(Vec::is_empty) {
                    items.pop();
                }
                return (Some(c) == close).then_some(items);
            }
            Tok::Comma if close.is_some() => {
                // A comment after the comma, on its line, belongs to the item
                // before it.
                if let Some(&c @ Tok::LineComment(_, false)) = toks.as_slice().first() {
                    toks.next();
                    items.last_mut()?.push(Node::Tok(c));
                }
                items.push(Vec::new());
            }
            t => items.last_mut()?.push(Node::Tok(t)),
        }
    }
    close.is_none().then_some(items)
}

struct Layout<'o> {
    indent: &'o str,
    out: &'o mut String,
}

impl Layout<'_> {
    fn newline(&mut self, depth: usize) {
        self.trim();
        self.out.push('\n');
        self.out.push_str(&self.indent.repeat(depth));
    }

    fn trim(&mut self) {
        let kept = self.out.trim_end_matches([' ', '\t']).len();
        self.out.truncate(kept);
    }

    /// `nodes` with the shell's spacing. `depth` `None` writes one line and
    /// fails on a line comment, which would swallow what follows it.
    fn seq(&mut self, nodes: &[Node], depth: Option<usize>) -> Option<()> {
        for (k, node) in nodes.iter().enumerate() {
            if k > 0 && spaced(&nodes[k - 1], node) {
                self.out.push(' ');
            }
            match node {
                Node::Group(open, items) => match depth {
                    None => {
                        let flat = flat(*open, items)?;
                        self.out.push_str(&flat);
                    }
                    Some(d) => self.group(*open, items, d)?,
                },
                Node::Tok(Tok::LineComment(c, _)) => {
                    self.out.push_str(c);
                    self.newline(depth?);
                }
                Node::Tok(Tok::Break(n)) => {
                    let kept = self.out.trim_end().len();
                    self.out.truncate(kept);
                    self.out.push_str(&"\n".repeat(*n));
                }
                Node::Tok(t) => self.out.push_str(match t {
                    Tok::Comma => ",",
                    Tok::Colon => ":",
                    Tok::Dot => ".",
                    Tok::Semi => ";",
                    Tok::Word(w) => w,
                    _ => "",
                }),
            }
        }
        Some(())
    }

    fn group(&mut self, open: u8, items: &[Vec<Node>], depth: usize) -> Option<()> {
        if let Some(flat) = flat(open, items).filter(|f| f.chars().count() <= INLINE) {
            self.out.push_str(&flat);
            return Some(());
        }
        // A call on one object or array keeps it beside its parentheses.
        if open == b'('
            && let [item] = items
            && let [Node::Group(inner @ (b'{' | b'['), inner_items)] = item.as_slice()
        {
            self.out.push('(');
            self.group(*inner, inner_items, depth)?;
            self.out.push(')');
            return Some(());
        }
        self.out.push(open as char);
        for (n, item) in items.iter().enumerate() {
            // A comment closing an item stays on its line, after the comma.
            let trailing = item
                .iter()
                .rev()
                .take_while(|n| matches!(n, Node::Tok(Tok::LineComment(..))))
                .count();
            let (body, comments) = item.split_at(item.len() - trailing);
            self.newline(depth + 1);
            self.seq(body, Some(depth + 1))?;
            if n + 1 < items.len() {
                self.out.push(',');
            }
            for c in comments {
                if let Node::Tok(Tok::LineComment(c, _)) = c {
                    self.out.push(' ');
                    self.out.push_str(c);
                }
            }
        }
        self.newline(depth);
        self.out.push(closer(open) as char);
        Some(())
    }
}

/// `open` and its items on one line, or `None` when one holds a line comment
/// or a line break.
fn flat(open: u8, items: &[Vec<Node>]) -> Option<String> {
    let mut parts = Vec::new();
    for item in items {
        let mut part = String::new();
        Layout {
            indent: "",
            out: &mut part,
        }
        .seq(item, None)?;
        if part.contains('\n') {
            return None;
        }
        parts.push(part);
    }
    let body = parts.join(", ");
    Some(if open == b'{' && !body.is_empty() {
        format!("{{ {body} }}")
    } else {
        format!("{}{body}{}", open as char, closer(open) as char)
    })
}

/// Whether a space goes between `prev` and `node`: after a colon or comma,
/// between two words, never around a dot, nor before a call's or an index's
/// bracket.
fn spaced(prev: &Node, node: &Node) -> bool {
    use Tok::*;
    match (prev, node) {
        (_, Node::Tok(Comma | Colon | Dot | Semi)) => false,
        (Node::Tok(Dot | LineComment(..) | Break(_)), _) => false,
        (_, Node::Tok(Break(_))) => false,
        (Node::Tok(Colon | Comma | Semi), _) => true,
        (_, Node::Group(b'(' | b'[', _)) => false,
        _ => true,
    }
}

#[cfg(test)]
#[path = "mongo_shell_tests.rs"]
mod tests;
