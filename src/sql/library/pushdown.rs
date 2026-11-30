//! What a query needs of each table a library has to fetch, read off DuckDB's
//! own parse tree (`json_serialize_sql`), so only that travels from the
//! server: the columns the query uses, the WHERE conditions that touch only
//! that table, and a LIMIT for a plain read. Every SELECT of the statement
//! counts: the main one, CTEs, subqueries, UNION branches.
//!
//! Everything here may only ever make a fetch fetch *more* than the query
//! needs, never less, because DuckDB runs the whole query again over the
//! copy: the columns are every name the statement mentions (intersected with
//! the table's real columns by the caller), and a condition is sent only
//! when the server cannot answer it differently from DuckDB.
//!
//! A SELECT that only groups and counts one such table runs on its server
//! instead ([`super::aggregate`]); what is read here is what is left.
//!
//! ponytail: a date literal (`DATE '..'`, a CAST) is not sent, so neither is
//! an aggregate filtered by one.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::db::DbEngine;

/// A statement's parse tree, or nothing to work with.
#[derive(Clone)]
pub struct Tree(Value);

impl Tree {
    /// `None` for anything but one SELECT (a write, several statements, a
    /// parse error): such a statement fetches whole tables.
    pub fn parse(conn: &duckdb::Connection, sql: &str) -> Option<Tree> {
        let v = serialize(conn, sql)?;
        if v["error"].as_bool() != Some(false) {
            return None;
        }
        let statements = v["statements"].as_array()?;
        (statements.len() == 1).then_some(Tree(v))
    }

    fn root(&self) -> &Value {
        &self.0["statements"][0]["node"]
    }

    pub(super) fn value(&self) -> &Value {
        &self.0
    }

    pub(super) fn value_mut(&mut self) -> &mut Value {
        &mut self.0
    }

    /// The statement as SQL again (`json_deserialize_sql`).
    pub fn to_sql(&self, conn: &duckdb::Connection) -> Option<String> {
        deserialize(conn, &self.0)
    }
}

/// `json_serialize_sql` of `sql`, whatever it holds.
pub(super) fn serialize(conn: &duckdb::Connection, sql: &str) -> Option<Value> {
    let json: String = conn
        .query_row("SELECT json_serialize_sql(?)", [sql], |r| r.get(0))
        .ok()?;
    serde_json::from_str(&json).ok()
}

/// SQL text of a whole serialised statement list.
pub(super) fn deserialize(conn: &duckdb::Connection, v: &Value) -> Option<String> {
    conn.query_row(
        "SELECT json_deserialize_sql(?::JSON)",
        [v.to_string()],
        |r| r.get(0),
    )
    .ok()
}

/// What the query needs of one table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Need {
    /// Every column name the statement mentions, lower case; `None` when it
    /// needs them all (`*`, the row as a value, a NATURAL join).
    pub columns: Option<BTreeSet<String>>,
    /// Conditions every row the query reads of the table meets.
    pub conditions: Vec<Cond>,
    /// At most this many rows are read (a plain single-table read).
    pub limit: Option<u64>,
    /// The statement reads the table at all (it may not, once every SELECT
    /// that did ran on the server).
    pub reads: bool,
}

/// One WHERE condition on one column.
#[derive(Debug, Clone, PartialEq)]
pub enum Cond {
    /// `column <op> number`; `op` is `=`, `<>`, `<`, `<=`, `>` or `>=`.
    Num {
        column: String,
        op: &'static str,
        value: String,
    },
    Between {
        column: String,
        low: String,
        high: String,
    },
    /// `column = 'text'`.
    TextEq {
        column: String,
        value: String,
    },
    InNum {
        column: String,
        values: Vec<String>,
    },
    InText {
        column: String,
        values: Vec<String>,
    },
    Like {
        column: String,
        pattern: String,
    },
    IsNull {
        column: String,
        negated: bool,
    },
}

impl Cond {
    pub fn column(&self) -> &str {
        match self {
            Cond::Num { column, .. }
            | Cond::Between { column, .. }
            | Cond::TextEq { column, .. }
            | Cond::InNum { column, .. }
            | Cond::InText { column, .. }
            | Cond::Like { column, .. }
            | Cond::IsNull { column, .. } => column,
        }
    }

    /// The condition in `engine`'s SQL, on the server's spelling of the
    /// column (`server_column`, quoted here).
    pub fn sql(&self, engine: DbEngine, server_column: &str) -> String {
        let c = engine.quote_ident(server_column);
        let s = |v: &str| crate::db::pushdown::dialect::str_lit(engine, v);
        match self {
            Cond::Num { op, value, .. } => format!("{c} {op} {value}"),
            Cond::Between { low, high, .. } => format!("{c} BETWEEN {low} AND {high}"),
            Cond::TextEq { value, .. } => format!("{c} = {}", s(value)),
            Cond::InNum { values, .. } => format!("{c} IN ({})", values.join(", ")),
            Cond::InText { values, .. } => format!(
                "{c} IN ({})",
                values.iter().map(|v| s(v)).collect::<Vec<_>>().join(", ")
            ),
            Cond::Like { pattern, .. } => format!("{c} LIKE {}", s(pattern)),
            Cond::IsNull { negated: false, .. } => format!("{c} IS NULL"),
            Cond::IsNull { negated: true, .. } => format!("{c} IS NOT NULL"),
        }
    }
}

/// What `tree` needs of the table a query writes as `written` (its parts,
/// compared ignoring case).
pub fn need(tree: &Tree, written: &[String]) -> Need {
    let mut w = Walk {
        target: written.iter().map(|p| p.to_ascii_lowercase()).collect(),
        refs: 0,
        all_columns: false,
        names: BTreeSet::new(),
        conditions: Vec::new(),
        limit: None,
    };
    collect_names(&tree.0, &mut w.names);
    w.node(tree.root(), true);
    Need {
        columns: (!w.all_columns).then_some(w.names),
        // A table read twice is read under different conditions each time.
        conditions: if w.refs == 1 {
            w.conditions
        } else {
            Vec::new()
        },
        limit: if w.refs == 1 { w.limit } else { None },
        reads: w.refs > 0,
    }
}

struct Walk {
    target: Vec<String>,
    /// How many times the statement reads the table.
    refs: usize,
    all_columns: bool,
    names: BTreeSet<String>,
    conditions: Vec<Cond>,
    limit: Option<u64>,
}

/// One table in a FROM clause.
struct FromTable {
    alias: String,
    is_target: bool,
    /// On the side of an outer join that is filled with NULLs.
    null_supplying: bool,
}

impl Walk {
    /// A query node: a SELECT, a set operation, or a CTE holder.
    fn node(&mut self, node: &Value, root: bool) {
        // CTE bodies are nodes of their own.
        for cte in node["cte_map"]["map"].as_array().into_iter().flatten() {
            self.node(&cte["value"]["query_node"], false);
        }
        match node["type"].as_str() {
            Some("SELECT_NODE") => self.select(node, root),
            Some("SET_OPERATION_NODE") => {
                for side in ["left", "right"] {
                    self.node(&node[side], false);
                }
                for child in node["children"].as_array().into_iter().flatten() {
                    self.node(child, false);
                }
            }
            Some("RECURSIVE_CTE_NODE") => {
                self.node(&node["left"], false);
                self.node(&node["right"], false);
            }
            // Anything else (a node type this does not know) may read the
            // table in a way not seen here: take it whole.
            Some(_) if self.mentions_target(node) => self.all_columns = true,
            _ => {}
        }
        self.subqueries(node);
    }

    fn select(&mut self, node: &Value, root: bool) {
        let mut from = Vec::new();
        self.from(&node["from_table"], false, &mut from);
        let targets: Vec<&FromTable> = from.iter().filter(|t| t.is_target).collect();
        if targets.is_empty() {
            return;
        }
        // `*` or `t.*` over the table, or the table's row as a value.
        if has_star_over(node, &from) || row_as_value(node, &from) {
            self.all_columns = true;
        }
        let only_table = from.len() == 1;
        for t in &targets {
            for conjunct in conjuncts(&node["where_clause"]) {
                if let Some(cond) = condition(conjunct, &t.alias, only_table)
                    && !(t.null_supplying && matches!(cond, Cond::IsNull { negated: false, .. }))
                {
                    self.conditions.push(cond);
                }
            }
        }
        if root && only_table && plain_read(node, &targets[0].alias) {
            self.limit = limit_of(node);
        }
    }

    /// The tables in a FROM tree; subqueries there are nodes of their own.
    fn from(&mut self, f: &Value, null_supplying: bool, out: &mut Vec<FromTable>) {
        match f["type"].as_str() {
            Some("BASE_TABLE") => {
                let path: Vec<String> = f["qualified_name"]["path"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str())
                    .map(|p| p.to_ascii_lowercase())
                    .collect();
                let is_target = path == self.target;
                if is_target {
                    self.refs += 1;
                }
                let alias = f["alias"]
                    .as_str()
                    .filter(|a| !a.is_empty())
                    .or_else(|| f["table_name"].as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                out.push(FromTable {
                    alias,
                    is_target,
                    null_supplying,
                });
            }
            Some("JOIN") => {
                let kind = f["join_type"].as_str().unwrap_or_default();
                let (left_null, right_null) = match kind {
                    "LEFT" => (false, true),
                    "RIGHT" => (true, false),
                    "OUTER" | "FULL" => (true, true),
                    _ => (false, false),
                };
                if f["ref_type"].as_str() == Some("NATURAL") && self.mentions_target(f) {
                    self.all_columns = true;
                }
                for c in f["using_columns"].as_array().into_iter().flatten() {
                    if let Some(c) = c.as_str() {
                        self.names.insert(c.to_ascii_lowercase());
                    }
                }
                self.from(&f["left"], null_supplying || left_null, out);
                self.from(&f["right"], null_supplying || right_null, out);
                // `ON x IN (SELECT ..)`: a node of its own.
                self.subqueries(&f["condition"]);
            }
            Some("SUBQUERY") => {
                self.node(&f["subquery"]["node"], false);
                out.push(FromTable {
                    alias: f["alias"].as_str().unwrap_or_default().to_ascii_lowercase(),
                    is_target: false,
                    null_supplying,
                });
            }
            Some(_) => {
                if self.mentions_target(f) {
                    self.all_columns = true;
                }
                out.push(FromTable {
                    alias: f["alias"].as_str().unwrap_or_default().to_ascii_lowercase(),
                    is_target: false,
                    null_supplying,
                });
            }
            None => {}
        }
    }

    /// Subqueries in expressions (`IN (SELECT ..)`, scalar, EXISTS): nodes
    /// of their own. FROM subqueries and CTEs are walked where they stand.
    fn subqueries(&mut self, v: &Value) {
        match v {
            Value::Object(m) => {
                if m.get("class").and_then(Value::as_str) == Some("SUBQUERY") {
                    self.node(&v["subquery"]["node"], false);
                    return;
                }
                for (k, child) in m {
                    if k == "cte_map" || k == "from_table" {
                        continue;
                    }
                    // A set operation's or CTE's own nodes are walked by `node`.
                    if matches!(k.as_str(), "left" | "right" | "children")
                        && matches!(
                            m.get("type").and_then(Value::as_str),
                            Some("SET_OPERATION_NODE" | "RECURSIVE_CTE_NODE")
                        )
                    {
                        continue;
                    }
                    self.subqueries(child);
                }
            }
            Value::Array(a) => a.iter().for_each(|c| self.subqueries(c)),
            _ => {}
        }
    }

    /// Whether anything under `v` names the table.
    fn mentions_target(&self, v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                let path: Option<Vec<String>> = m
                    .get("qualified_name")
                    .and_then(|q| q["path"].as_array())
                    .map(|p| {
                        p.iter()
                            .filter_map(|s| s.as_str())
                            .map(|s| s.to_ascii_lowercase())
                            .collect()
                    });
                path.as_ref() == Some(&self.target) || m.values().any(|c| self.mentions_target(c))
            }
            Value::Array(a) => a.iter().any(|c| self.mentions_target(c)),
            _ => false,
        }
    }
}

/// Every part of every column reference and every alias-free name in the
/// statement, lower case: a superset of the columns it reads.
fn collect_names(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            if m.get("class").and_then(Value::as_str) == Some("COLUMN_REF") {
                for p in m["column_names"].as_array().into_iter().flatten() {
                    if let Some(p) = p.as_str() {
                        out.insert(p.to_ascii_lowercase());
                    }
                }
            }
            m.values().for_each(|c| collect_names(c, out));
        }
        Value::Array(a) => a.iter().for_each(|c| collect_names(c, out)),
        _ => {}
    }
}

/// A `*` of this node that covers a table it reads: a bare `*`, or `t.*`
/// for one of them. (`*` in a node over a subquery covers that subquery's
/// own select list, which its own node already counted.)
fn has_star_over(node: &Value, from: &[FromTable]) -> bool {
    let mut stars = Vec::new();
    find_class(&node["select_list"], "STAR", &mut stars);
    find_class(&node["group_expressions"], "STAR", &mut stars);
    stars.iter().any(|s| {
        let rel = s["relation_name"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        rel.is_empty() || from.iter().any(|t| t.is_target && t.alias == rel)
    })
}

/// A one-part column reference that is the table's alias: the whole row as
/// a value (`SELECT t FROM t`).
fn row_as_value(node: &Value, from: &[FromTable]) -> bool {
    let mut refs = Vec::new();
    find_class(node, "COLUMN_REF", &mut refs);
    refs.iter().any(|r| {
        let parts = r["column_names"].as_array();
        parts.is_some_and(|p| p.len() == 1)
            && parts.and_then(|p| p[0].as_str()).is_some_and(|n| {
                from.iter()
                    .any(|t| t.is_target && t.alias.eq_ignore_ascii_case(n))
            })
    })
}

pub(super) fn find_class<'v>(v: &'v Value, class: &str, out: &mut Vec<&'v Value>) {
    match v {
        Value::Object(m) => {
            if m.get("class").and_then(Value::as_str) == Some(class) {
                out.push(v);
            }
            // A subquery's stars and names are its own.
            if m.get("class").and_then(Value::as_str) == Some("SUBQUERY") {
                return;
            }
            m.values().for_each(|c| find_class(c, class, out));
        }
        Value::Array(a) => a.iter().for_each(|c| find_class(c, class, out)),
        _ => {}
    }
}

/// The top-level AND parts of a WHERE clause.
pub(super) fn conjuncts(w: &Value) -> Vec<&Value> {
    if w.is_null() {
        return Vec::new();
    }
    if w["type"].as_str() == Some("CONJUNCTION_AND") {
        return w["children"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(conjuncts)
            .collect();
    }
    vec![w]
}

/// The column a reference names, when it is the table's: `alias.col`, or a
/// bare `col` in a node that reads this table alone.
fn own_column(e: &Value, alias: &str, only_table: bool) -> Option<String> {
    if e["class"].as_str() != Some("COLUMN_REF") {
        return None;
    }
    let parts: Vec<&str> = e["column_names"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    match parts.as_slice() {
        [col] if only_table => Some(col.to_string()),
        [t, col] if t.eq_ignore_ascii_case(alias) => Some(col.to_string()),
        _ => None,
    }
}

enum Lit {
    Num(String),
    Text(String),
}

fn literal(e: &Value) -> Option<Lit> {
    if e["class"].as_str() != Some("CONSTANT") {
        return None;
    }
    let text = e["literal"]["text"].as_str()?.to_string();
    match e["literal"]["kind"].as_str()? {
        "INTEGER" | "BIGINT" | "HUGEINT" | "DECIMAL" | "DOUBLE" | "UBIGINT" | "SMALLINT"
        | "TINYINT" | "UINTEGER" | "USMALLINT" | "UTINYINT" | "FLOAT" => {
            // A number as DuckDB printed it; anything else is not sent.
            let plain = !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+'));
            plain.then_some(Lit::Num(text))
        }
        "STRING" | "VARCHAR" => Some(Lit::Text(text)),
        _ => None,
    }
}

/// One conjunct as a condition the server cannot answer differently from
/// DuckDB, or `None`. Text is compared only for equality, IN and LIKE: a
/// case-insensitive server collation then answers more rows, never fewer,
/// while `<`, `>` and `<>` on text could answer fewer.
pub(super) fn condition(e: &Value, alias: &str, only_table: bool) -> Option<Cond> {
    let col = |x: &Value| own_column(x, alias, only_table);
    let ty = e["type"].as_str()?;
    match e["class"].as_str()? {
        "COMPARISON" => {
            let op = match ty {
                "COMPARE_EQUAL" => "=",
                "COMPARE_NOTEQUAL" => "<>",
                "COMPARE_LESSTHAN" => "<",
                "COMPARE_LESSTHANOREQUALTO" => "<=",
                "COMPARE_GREATERTHAN" => ">",
                "COMPARE_GREATERTHANOREQUALTO" => ">=",
                _ => return None,
            };
            let flipped = |op: &'static str| match op {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                ">=" => "<=",
                o => o,
            };
            let (column, lit, op) = match (col(&e["left"]), col(&e["right"])) {
                (Some(c), None) => (c, literal(&e["right"])?, op),
                (None, Some(c)) => (c, literal(&e["left"])?, flipped(op)),
                _ => return None,
            };
            match (lit, op) {
                (Lit::Num(value), op) => Some(Cond::Num { column, op, value }),
                (Lit::Text(value), "=") => Some(Cond::TextEq { column, value }),
                _ => None,
            }
        }
        "BETWEEN" => {
            let column = col(&e["input"])?;
            match (literal(&e["lower"])?, literal(&e["upper"])?) {
                (Lit::Num(low), Lit::Num(high)) => Some(Cond::Between { column, low, high }),
                _ => None,
            }
        }
        "OPERATOR" => {
            let children: Vec<&Value> = e["children"].as_array()?.iter().collect();
            match ty {
                "OPERATOR_IS_NULL" | "OPERATOR_IS_NOT_NULL" => Some(Cond::IsNull {
                    column: col(children.first()?)?,
                    negated: ty == "OPERATOR_IS_NOT_NULL",
                }),
                "COMPARE_IN" => {
                    let column = col(children.first()?)?;
                    let lits: Option<Vec<Lit>> = children[1..].iter().map(|c| literal(c)).collect();
                    let lits = lits?;
                    if lits.is_empty() {
                        return None;
                    }
                    if lits.iter().all(|l| matches!(l, Lit::Num(_))) {
                        Some(Cond::InNum {
                            column,
                            values: lits
                                .into_iter()
                                .map(|l| match l {
                                    Lit::Num(n) | Lit::Text(n) => n,
                                })
                                .collect(),
                        })
                    } else if lits.iter().all(|l| matches!(l, Lit::Text(_))) {
                        Some(Cond::InText {
                            column,
                            values: lits
                                .into_iter()
                                .map(|l| match l {
                                    Lit::Num(n) | Lit::Text(n) => n,
                                })
                                .collect(),
                        })
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        // LIKE parses as the function `~~`. A backslash is an escape on some
        // servers and not in DuckDB, so such a pattern is not sent.
        "FUNCTION" if e["function_name"].as_str() == Some("~~") => {
            // DuckDB 2.0 wraps each argument as `{name, expression}`.
            let args = e["arguments"].as_array()?;
            let column = col(&args.first()?["expression"])?;
            match literal(&args.get(1)?["expression"])? {
                Lit::Text(pattern) if !pattern.contains('\\') => {
                    Some(Cond::Like { column, pattern })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// A read that takes rows as they come: plain columns, no grouping, no
/// ordering, no DISTINCT, and every WHERE part sent along, so the first N
/// rows the server sends are as good an answer as any N.
fn plain_read(node: &Value, alias: &str) -> bool {
    let items = node["select_list"].as_array();
    let plain_items = items.is_some_and(|items| {
        items
            .iter()
            .all(|i| matches!(i["class"].as_str(), Some("COLUMN_REF" | "STAR")))
    });
    let no_extra = node["group_expressions"]
        .as_array()
        .is_none_or(Vec::is_empty)
        && node["having"].is_null()
        && node["qualify"].is_null()
        && node["sample"].is_null();
    let modifiers_ok = node["modifiers"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|m| matches!(m["type"].as_str(), Some("LIMIT_MODIFIER")));
    let where_all_sent = conjuncts(&node["where_clause"])
        .iter()
        .all(|c| condition(c, alias, true).is_some());
    plain_items && no_extra && modifiers_ok && where_all_sent
}

/// LIMIT plus OFFSET of a plain read, when both are numbers.
fn limit_of(node: &Value) -> Option<u64> {
    let m = node["modifiers"]
        .as_array()?
        .iter()
        .find(|m| m["type"].as_str() == Some("LIMIT_MODIFIER"))?;
    let num = |v: &Value| -> Option<u64> {
        (v["class"].as_str() == Some("CONSTANT"))
            .then(|| v["literal"]["text"].as_str()?.parse().ok())
            .flatten()
    };
    let limit = num(&m["limit"])?;
    let offset = if m["offset"].is_null() {
        0
    } else {
        num(&m["offset"])?
    };
    limit.checked_add(offset)
}

/// The statement a fetch sends: the columns (server spelling, `None` for
/// all), the conditions already in the server's SQL, and the limit.
pub fn select_sql(
    engine: DbEngine,
    qualified: &str,
    columns: Option<&[String]>,
    conditions: &[String],
    limit: Option<u64>,
) -> String {
    let cols = match columns {
        Some(c) if !c.is_empty() => c
            .iter()
            .map(|c| engine.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", "),
        _ => "*".to_string(),
    };
    let top = match (engine, limit) {
        (DbEngine::Mssql, Some(n)) => format!("TOP {n} "),
        _ => String::new(),
    };
    let mut sql = format!("SELECT {top}{cols} FROM {qualified}");
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    match (engine, limit) {
        (DbEngine::Mssql, _) | (_, None) => {}
        (DbEngine::Oracle, Some(n)) => sql.push_str(&format!(" FETCH FIRST {n} ROWS ONLY")),
        (_, Some(n)) => sql.push_str(&format!(" LIMIT {n}")),
    }
    sql
}

#[cfg(test)]
#[path = "pushdown_tests.rs"]
mod tests;
