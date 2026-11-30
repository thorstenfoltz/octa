//! Aggregate units: a SELECT that reads one fetched table and only groups and
//! counts it (count, sum, avg, min and max under GROUP BY, with HAVING, ORDER
//! BY and LIMIT around them) runs on that table's server, so only its result
//! rows travel. The server's answer becomes a table of the workspace and the
//! SELECT, in the parse tree, reads that table instead: its HAVING becomes
//! the WHERE, and ORDER BY, LIMIT, DISTINCT, window functions and QUALIFY run
//! over it locally as they would have over the groups.
//!
//! Only what a server cannot answer differently from DuckDB goes along (the
//! user's choice, 2026-11-27: exact, else local):
//! - text is grouped, counted and filtered by `=`, IN and LIKE, never on SQL
//!   Server, whose `=` ignores trailing spaces under every collation;
//! - nothing is sorted by text or takes MIN/MAX of it (each server's own
//!   collation order), so a LIMIT goes along only when the order is on
//!   numbers, dates or the aggregates;
//! - a fixed-width CHAR is grouped but never filtered (blank padding);
//! - anything else, any other function around the aggregates included, keeps
//!   the SELECT local: the table is fetched and DuckDB groups it.

use std::collections::HashSet;

use duckdb::Connection;
use serde_json::{Value, json};

use super::pushdown::{Cond, Tree, condition, conjuncts, deserialize, serialize};
use crate::db::DbEngine;
use crate::db::pushdown::dialect::as_float;

/// What a server column holds, read off the type its catalog declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Int,
    Decimal,
    Float,
    Temporal,
    Bool,
    Text,
    /// Fixed width, blank padded: grouped, never compared.
    Char,
    Other,
}

impl Class {
    fn numeric(self) -> bool {
        matches!(self, Class::Int | Class::Decimal | Class::Float)
    }

    /// Ordered the same way by every server and DuckDB.
    ///
    /// ponytail: a float NaN is placed differently by some servers, so a
    /// MIN/MAX or a top N over a column holding NaN may differ; a NaN check
    /// before pushing would close it.
    fn ordered(self) -> bool {
        self.numeric() || self == Class::Temporal
    }

    fn text(self) -> bool {
        matches!(self, Class::Text | Class::Char)
    }
}

/// The class of a declared type as any of the fetched engines' catalogs
/// spells it (`varchar(20)`, `NUMBER`, `Nullable(Int64)`, `TIMESTAMP_NTZ`).
pub fn class_of(declared: &str) -> Class {
    let mut t = declared.trim().to_ascii_lowercase();
    // ClickHouse wraps the type it holds.
    while let Some(inner) = ["nullable(", "lowcardinality("]
        .iter()
        .find_map(|w| t.strip_prefix(w))
    {
        t = inner.strip_suffix(')').unwrap_or(inner).to_string();
    }
    if t.starts_with("character varying") {
        return Class::Text;
    }
    let base: String = t
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    match base.as_str() {
        "int" | "integer" | "bigint" | "smallint" | "tinyint" | "mediumint" | "byteint"
        | "int2" | "int4" | "int8" | "int16" | "int32" | "int64" | "int128" | "int256"
        | "uint8" | "uint16" | "uint32" | "uint64" | "uint128" | "uint256" => Class::Int,
        "decimal" | "numeric" | "number" | "dec" | "bignumeric" | "bigdecimal" | "money"
        | "smallmoney" | "decimal32" | "decimal64" | "decimal128" | "decimal256" => Class::Decimal,
        "float" | "float4" | "float8" | "float32" | "float64" | "double" | "real"
        | "binary_double" | "binary_float" => Class::Float,
        "date" | "date32" | "time" | "timetz" | "timestamp" | "timestamptz" | "timestamp_ntz"
        | "timestamp_ltz" | "timestamp_tz" | "datetime" | "datetime2" | "datetime64"
        | "smalldatetime" | "datetimeoffset" => Class::Temporal,
        "bool" | "boolean" => Class::Bool,
        "varchar" | "varchar2" | "nvarchar" | "nvarchar2" | "text" | "tinytext" | "mediumtext"
        | "longtext" | "string" | "clob" | "nclob" => Class::Text,
        "char" | "character" | "nchar" | "bpchar" | "fixedstring" => Class::Char,
        _ => Class::Other,
    }
}

/// One column of the table, as its server spells it.
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub class: Class,
}

/// How DuckDB orders when the query does not say: `default_order` and
/// `default_null_order`, read once per statement.
#[derive(Debug, Clone)]
pub struct Defaults {
    pub descending: bool,
    pub null_order: String,
}

impl Defaults {
    pub fn read(conn: &Connection) -> Defaults {
        let setting = |name: &str, or: &str| -> String {
            conn.query_row(&format!("SELECT current_setting('{name}')"), [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap_or_else(|_| or.to_string())
            .to_ascii_uppercase()
        };
        Defaults {
            descending: setting("default_order", "ASC").starts_with("DESC"),
            null_order: setting("default_null_order", "NULLS_LAST"),
        }
    }

    fn nulls_first(&self, descending: bool) -> bool {
        match self.null_order.as_str() {
            "NULLS_FIRST" => true,
            "NULLS_FIRST_ON_ASC_LAST_ON_DESC" => !descending,
            "NULLS_LAST_ON_ASC_FIRST_ON_DESC" => descending,
            _ => false,
        }
    }
}

/// The names a SELECT may call besides the aggregates: DuckDB's scalar
/// functions and built-in macros, minus every name that is also an aggregate
/// or the user's own. Anything else (an aggregate other than ours, a macro
/// that may hide one) keeps the SELECT local.
pub fn scalar_functions(conn: &Connection) -> HashSet<String> {
    let names = |sql: &str| -> HashSet<String> {
        conn.prepare(sql)
            .and_then(|mut s| {
                s.query_map([], |r| r.get::<_, String>(0))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default()
    };
    let ok = names(
        "SELECT DISTINCT lower(function_name) FROM duckdb_functions() \
         WHERE function_type = 'scalar' OR (function_type = 'macro' AND internal)",
    );
    let not = names(
        "SELECT DISTINCT lower(function_name) FROM duckdb_functions() \
         WHERE function_type NOT IN ('scalar', 'macro') OR NOT internal",
    );
    ok.difference(&not).cloned().collect()
}

const AGGS: &[&str] = &["count_star", "count", "sum", "avg", "min", "max"];

/// One aggregate the server computes, by its function and its column (an
/// index into the unit's columns).
#[derive(Debug, Clone, PartialEq)]
struct Agg {
    func: String,
    distinct: bool,
    column: Option<usize>,
}

/// A SELECT of the statement that runs on the table's server.
#[derive(Debug, Clone)]
pub struct Unit {
    /// Where the SELECT is in the tree (a JSON pointer).
    pub pointer: String,
    /// What the server runs: the group keys, then the aggregates.
    pub sql: String,
    alias: String,
    columns: Vec<Column>,
    keys: Vec<usize>,
    aggs: Vec<Agg>,
}

impl Unit {
    /// Columns of the server's answer.
    pub fn width(&self) -> usize {
        self.keys.len() + self.aggs.len()
    }

    /// The names the answer is kept under in the workspace, in its order.
    pub fn local_names(&self) -> Vec<String> {
        (0..self.keys.len())
            .map(key_name)
            .chain((0..self.aggs.len()).map(agg_name))
            .collect()
    }

    /// The SELECT as it reads `table` (the server's answer) instead: group
    /// keys and aggregates become its columns, HAVING its WHERE, and every
    /// output column keeps the name it had. `None` when that cannot be
    /// built; nothing is changed then.
    pub fn rewritten(&self, conn: &Connection, tree: &Tree, table: &str) -> Option<Value> {
        let mut node = tree.value().pointer(&self.pointer)?.clone();
        let reader = Reader {
            alias: &self.alias,
            columns: &self.columns,
        };
        // DuckDB names an output column by its alias, else a column by the
        // table's own spelling of it, else by the expression's text.
        let mut names = Vec::new();
        for item in node["select_list"].as_array()? {
            names.push(if !item["alias"].as_str().unwrap_or_default().is_empty() {
                None
            } else if let Some(i) = reader.own(item) {
                Some(self.columns[i].name.clone())
            } else {
                Some(expr_text(conn, item)?)
            });
        }
        let template = serialize(
            conn,
            &format!(
                "SELECT \"x\" FROM {}",
                crate::sql::engine::quote_ident(table)
            ),
        )?;
        let template = &template["statements"][0]["node"];
        let colref = &template["select_list"][0];
        let swap = Swap {
            reader: &reader,
            keys: &self.keys,
            aggs: &self.aggs,
            colref,
        };
        for field in ["select_list", "having", "qualify", "modifiers"] {
            swap.expr(&mut node[field]);
        }
        for (item, name) in node["select_list"].as_array_mut()?.iter_mut().zip(names) {
            if let Some(name) = name {
                item["alias"] = json!(name);
            }
        }
        node["from_table"] = template["from_table"].clone();
        node["where_clause"] = node["having"].take();
        node["group_expressions"] = json!([]);
        node["group_sets"] = json!([]);
        Some(node)
    }
}

fn key_name(i: usize) -> String {
    format!("__octa_k{i}")
}

fn agg_name(i: usize) -> String {
    format!("__octa_a{i}")
}

/// Every SELECT of `tree` that runs on the server of the table a query
/// writes as `target` (lower case), with `qualified` its name in the
/// server's SQL and `columns` its columns.
pub fn units(
    tree: &Tree,
    target: &[String],
    engine: DbEngine,
    qualified: &str,
    columns: &[Column],
    scalars: &HashSet<String>,
    defaults: &Defaults,
) -> Vec<Unit> {
    let mut at = Vec::new();
    candidates(tree.value(), target, &mut String::new(), &mut at);
    at.into_iter()
        .filter_map(|pointer| {
            let node = tree.value().pointer(&pointer)?;
            let mut unit = plan(node, engine, qualified, columns, scalars, defaults)?;
            unit.pointer = pointer;
            Some(unit)
        })
        .collect()
}

/// Whether some SELECT of `tree` reads the table straight from its FROM:
/// the only ones that can be units, so the column types are asked only then.
pub fn any_candidate(tree: &Tree, target: &[String]) -> bool {
    let mut at = Vec::new();
    candidates(tree.value(), target, &mut String::new(), &mut at);
    !at.is_empty()
}

fn candidates(v: &Value, target: &[String], at: &mut String, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if m.get("type").and_then(Value::as_str) == Some("SELECT_NODE")
                && reads_table(&v["from_table"], target)
            {
                out.push(at.clone());
            }
            for (k, child) in m {
                let len = at.len();
                at.push('/');
                at.push_str(&k.replace('~', "~0").replace('/', "~1"));
                candidates(child, target, at, out);
                at.truncate(len);
            }
        }
        Value::Array(a) => {
            for (i, child) in a.iter().enumerate() {
                let len = at.len();
                at.push_str(&format!("/{i}"));
                candidates(child, target, at, out);
                at.truncate(len);
            }
        }
        _ => {}
    }
}

fn reads_table(from: &Value, target: &[String]) -> bool {
    from["type"].as_str() == Some("BASE_TABLE")
        && from["qualified_name"]["path"].as_array().is_some_and(|p| {
            p.iter()
                .map(|s| s.as_str().unwrap_or_default().to_ascii_lowercase())
                .eq(target.iter().cloned())
        })
}

/// Column references and aggregates of one SELECT over the table.
struct Reader<'a> {
    alias: &'a str,
    columns: &'a [Column],
}

impl Reader<'_> {
    /// The table column `name` is, when exactly one matches in any case.
    fn column(&self, name: &str) -> Option<usize> {
        let mut found = self
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name.eq_ignore_ascii_case(name));
        match (found.next(), found.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    }

    /// A reference to one of the table's columns, bare or by its alias.
    fn own(&self, e: &Value) -> Option<usize> {
        if e["class"].as_str() != Some("COLUMN_REF") {
            return None;
        }
        let parts: Vec<&str> = e["column_names"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        match parts.as_slice() {
            [c] => self.column(c),
            [t, c] if t.eq_ignore_ascii_case(self.alias) => self.column(c),
            _ => None,
        }
    }

    /// One of our aggregates over one of the table's columns, written so
    /// that the server can compute it. `None` for anything else.
    fn agg(&self, e: &Value, engine: DbEngine) -> Option<Agg> {
        if e["class"].as_str() != Some("FUNCTION")
            || !e["filter"].is_null()
            || e["export_state"].as_bool() == Some(true)
            || e["order_bys"]["orders"]
                .as_array()
                .is_some_and(|o| !o.is_empty())
        {
            return None;
        }
        let func = e["function_name"].as_str()?.to_ascii_lowercase();
        let distinct = e["distinct"].as_bool() == Some(true);
        let args = e["arguments"].as_array()?;
        if func == "count_star" {
            return (args.is_empty() && !distinct).then_some(Agg {
                func,
                distinct,
                column: None,
            });
        }
        let [arg] = args.as_slice() else {
            return None;
        };
        let column = self.own(&arg["expression"])?;
        let class = self.columns[column].class;
        let fits = match func.as_str() {
            "count" if !distinct => true,
            "count" => class != Class::Other && !(class.text() && engine == DbEngine::Mssql),
            "sum" | "avg" => !distinct && class.numeric(),
            "min" | "max" => !distinct && class.ordered(),
            _ => false,
        };
        fits.then_some(Agg {
            func,
            distinct,
            column: Some(column),
        })
    }
}

/// Checks the expressions of a SELECT and collects its aggregates.
struct Scan<'a> {
    reader: &'a Reader<'a>,
    engine: DbEngine,
    keys: &'a [usize],
    aliases: &'a HashSet<String>,
    scalars: &'a HashSet<String>,
    aggs: Vec<Agg>,
    ok: bool,
}

impl Scan<'_> {
    fn expr(&mut self, e: &Value) {
        if !self.ok {
            return;
        }
        match e {
            Value::Array(a) => a.iter().for_each(|c| self.expr(c)),
            Value::Object(m) => match m.get("class").and_then(Value::as_str) {
                Some("FUNCTION") => {
                    let name = m["function_name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let qualified = [&m["schema"], &m["catalog"]]
                        .iter()
                        .any(|p| !p.as_str().unwrap_or_default().is_empty());
                    if qualified {
                        self.ok = false;
                    } else if AGGS.contains(&name.as_str()) {
                        match self.reader.agg(e, self.engine) {
                            Some(a) if !self.aggs.contains(&a) => self.aggs.push(a),
                            Some(_) => {}
                            None => self.ok = false,
                        }
                    } else if self.scalars.contains(&name) {
                        m.values().for_each(|c| self.expr(c));
                    } else {
                        self.ok = false;
                    }
                }
                Some("COLUMN_REF") => match self.reader.own(e) {
                    Some(i) => self.ok &= self.keys.contains(&i),
                    // Otherwise only an output column's alias, which DuckDB
                    // reads in HAVING and ORDER BY.
                    None => {
                        let parts = e["column_names"].as_array();
                        self.ok &= parts.is_some_and(|p| {
                            p.len() == 1
                                && p[0]
                                    .as_str()
                                    .is_some_and(|n| self.aliases.contains(&n.to_ascii_lowercase()))
                        });
                    }
                },
                Some("SUBQUERY" | "STAR" | "LAMBDA" | "PARAMETER") => self.ok = false,
                _ => m.values().for_each(|c| self.expr(c)),
            },
            _ => {}
        }
    }
}

/// Puts the answer's columns in place of the keys and aggregates.
struct Swap<'a> {
    reader: &'a Reader<'a>,
    keys: &'a [usize],
    aggs: &'a [Agg],
    colref: &'a Value,
}

impl Swap<'_> {
    fn expr(&self, e: &mut Value) {
        let name = match e["class"].as_str() {
            Some("FUNCTION") => self
                // The engine only decides whether an aggregate may go; the
                // ones that went are all in `aggs` already.
                .reader
                .agg(e, DbEngine::DuckDb)
                .and_then(|a| self.aggs.iter().position(|x| *x == a))
                .map(agg_name),
            Some("COLUMN_REF") => self
                .reader
                .own(e)
                .and_then(|i| self.keys.iter().position(|k| *k == i))
                .map(key_name),
            _ => None,
        };
        if let Some(name) = name {
            let mut col = self.colref.clone();
            col["column_names"] = json!([name]);
            col["alias"] = e["alias"].clone();
            *e = col;
            return;
        }
        match e {
            Value::Object(m) => m.values_mut().for_each(|c| self.expr(c)),
            Value::Array(a) => a.iter_mut().for_each(|c| self.expr(c)),
            _ => {}
        }
    }
}

/// The SQL text DuckDB names an unaliased output column by.
fn expr_text(conn: &Connection, e: &Value) -> Option<String> {
    let mut stmt = serialize(conn, "SELECT 1")?;
    let mut e = e.clone();
    e["alias"] = json!("");
    stmt["statements"][0]["node"]["select_list"] = json!([e]);
    deserialize(conn, &stmt)?
        .strip_prefix("SELECT ")
        .map(str::to_string)
}

/// The unit `node` is, or `None` when it must stay local.
fn plan(
    node: &Value,
    engine: DbEngine,
    qualified: &str,
    columns: &[Column],
    scalars: &HashSet<String>,
    defaults: &Defaults,
) -> Option<Unit> {
    let from = &node["from_table"];
    let alias = from["alias"]
        .as_str()
        .filter(|a| !a.is_empty())
        .or_else(|| from["table_name"].as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !node["sample"].is_null()
        || !from["sample"].is_null()
        || node["aggregate_handling"].as_str() != Some("STANDARD_HANDLING")
    {
        return None;
    }
    let reader = Reader {
        alias: &alias,
        columns,
    };
    let select = node["select_list"].as_array()?;
    let aliases: HashSet<String> = select
        .iter()
        .filter_map(|i| i["alias"].as_str())
        .filter(|a| !a.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    // An alias that is another column's name reads one way in HAVING and
    // ORDER BY and would read the other once the column is gone.
    let clash = select.iter().any(|i| {
        let a = i["alias"].as_str().unwrap_or_default();
        !a.is_empty() && reader.column(a).is_some_and(|c| reader.own(i) != Some(c))
    });
    if clash {
        return None;
    }

    let mut keys = Vec::new();
    for g in node["group_expressions"].as_array()? {
        let i = reader.own(g)?;
        let class = columns[i].class;
        if class == Class::Other || (class.text() && engine == DbEngine::Mssql) {
            return None;
        }
        if !keys.contains(&i) {
            keys.push(i);
        }
    }
    let n = node["group_expressions"].as_array()?.len();
    let one_set = node["group_sets"].as_array()?;
    let plain_sets = if n == 0 {
        one_set.is_empty()
    } else {
        one_set.len() == 1
            && one_set[0]
                .as_array()
                .is_some_and(|s| s.iter().filter_map(Value::as_u64).eq(0..n as u64))
    };
    if !plain_sets {
        return None;
    }

    let mut scan = Scan {
        reader: &reader,
        engine,
        keys: &keys,
        aliases: &aliases,
        scalars,
        aggs: Vec::new(),
        ok: true,
    };
    for field in ["select_list", "having", "qualify", "modifiers"] {
        scan.expr(&node[field]);
    }
    if !scan.ok || (keys.is_empty() && scan.aggs.is_empty()) {
        return None;
    }
    let aggs = scan.aggs;

    let q = |i: usize| engine.quote_ident(&columns[i].name);
    let mut wheres = Vec::new();
    for c in conjuncts(&node["where_clause"]) {
        let cond = condition(c, &alias, true)?;
        let i = reader.column(cond.column())?;
        let class = columns[i].class;
        let fits = match &cond {
            Cond::Num { .. } | Cond::Between { .. } | Cond::InNum { .. } => class.numeric(),
            Cond::TextEq { .. } | Cond::InText { .. } | Cond::Like { .. } => {
                class == Class::Text && engine != DbEngine::Mssql
            }
            Cond::IsNull { .. } => true,
        };
        if !fits {
            return None;
        }
        wheres.push(cond.sql(engine, &columns[i].name));
    }

    let key_sql: Vec<String> = keys.iter().map(|&i| q(i)).collect();
    let agg_sql: Vec<String> = aggs
        .iter()
        .map(|a| server_agg(engine, a, columns))
        .collect();
    let (order, limit) =
        pushed_order(node, &reader, &keys, &aggs, &key_sql, &agg_sql, defaults).unwrap_or_default();

    let items: Vec<String> = key_sql
        .iter()
        .enumerate()
        .map(|(i, k)| format!("{k} AS octa_k{i}"))
        .chain(
            agg_sql
                .iter()
                .enumerate()
                .map(|(i, a)| format!("{a} AS octa_a{i}")),
        )
        .collect();
    let top = match (engine, limit) {
        (DbEngine::Mssql, Some(n)) => format!("TOP {n} "),
        _ => String::new(),
    };
    let mut sql = format!("SELECT {top}{} FROM {qualified}", items.join(", "));
    if !wheres.is_empty() {
        sql.push_str(&format!(" WHERE {}", wheres.join(" AND ")));
    }
    if !key_sql.is_empty() {
        sql.push_str(&format!(" GROUP BY {}", key_sql.join(", ")));
    }
    if !order.is_empty() {
        sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
    }
    match (engine, limit) {
        (DbEngine::Mssql, _) | (_, None) => {}
        (DbEngine::Oracle, Some(n)) => sql.push_str(&format!(" FETCH FIRST {n} ROWS ONLY")),
        (_, Some(n)) => sql.push_str(&format!(" LIMIT {n}")),
    }
    Some(Unit {
        pointer: String::new(),
        sql,
        alias,
        columns: columns.to_vec(),
        keys,
        aggs,
    })
}

/// The aggregate in the server's SQL, typed so it answers what DuckDB would:
/// SQL Server's COUNT and SUM of an int overflow at 2^31, averages are
/// doubles as DuckDB's, and ClickHouse answers an empty group with 0 or nan
/// unless asked for NULL.
fn server_agg(engine: DbEngine, a: &Agg, columns: &[Column]) -> String {
    let col = a.column.map(|i| engine.quote_ident(&columns[i].name));
    let col = col.as_deref().unwrap_or("*");
    let ch = engine == DbEngine::ClickHouse;
    let count = if engine == DbEngine::Mssql {
        "COUNT_BIG"
    } else {
        "COUNT"
    };
    match a.func.as_str() {
        "count_star" => format!("{count}(*)"),
        "count" if a.distinct => format!("{count}(DISTINCT {col})"),
        "count" => format!("{count}({col})"),
        "sum" if ch => format!("sumOrNull({col})"),
        "sum"
            if engine == DbEngine::Mssql
                && a.column.is_some_and(|i| columns[i].class == Class::Int) =>
        {
            format!("SUM(CAST({col} AS BIGINT))")
        }
        "sum" => format!("SUM({col})"),
        "avg" if ch => format!("avgOrNull({})", as_float(engine, col)),
        "avg" => format!("AVG({})", as_float(engine, col)),
        "min" if ch => format!("minOrNull({col})"),
        "max" if ch => format!("maxOrNull({col})"),
        f => format!("{}({col})", f.to_ascii_uppercase()),
    }
}

/// ORDER BY and LIMIT for the server, when the SELECT's own ORDER BY and
/// LIMIT can run there: nothing between grouping and limiting (HAVING,
/// QUALIFY, DISTINCT, a window function), a constant limit, and every order
/// key an aggregate or a number or date key. NULLs are placed explicitly, as
/// DuckDB places them. The local SELECT keeps its own ORDER BY and LIMIT.
fn pushed_order(
    node: &Value,
    reader: &Reader,
    keys: &[usize],
    aggs: &[Agg],
    key_sql: &[String],
    agg_sql: &[String],
    defaults: &Defaults,
) -> Option<(Vec<String>, Option<u64>)> {
    if !node["having"].is_null() || !node["qualify"].is_null() {
        return None;
    }
    let mut windows = Vec::new();
    super::pushdown::find_class(&node["select_list"], "WINDOW", &mut windows);
    if !windows.is_empty() {
        return None;
    }
    let mut orders = None;
    let mut limit = None;
    for m in node["modifiers"].as_array()? {
        match m["type"].as_str()? {
            "ORDER_MODIFIER" if limit.is_none() && orders.is_none() => orders = Some(m),
            "LIMIT_MODIFIER" if limit.is_none() => limit = Some(m),
            _ => return None,
        }
    }
    let limit = limit?;
    let num = |v: &Value| -> Option<u64> {
        if v.is_null() {
            return Some(0);
        }
        (v["class"].as_str() == Some("CONSTANT"))
            .then(|| v["literal"]["text"].as_str()?.parse().ok())
            .flatten()
    };
    let n = if limit["limit"].is_null() {
        return None;
    } else {
        num(&limit["limit"])?.checked_add(num(&limit["offset"])?)?
    };
    let select = node["select_list"].as_array()?;
    let mut parts = Vec::new();
    for o in orders
        .and_then(|o| o["orders"].as_array())
        .into_iter()
        .flatten()
    {
        let mut e = &o["expression"];
        // `ORDER BY 2` and `ORDER BY alias` mean an output column.
        if e["class"].as_str() == Some("CONSTANT") {
            let k: usize = e["literal"]["text"].as_str()?.parse().ok()?;
            e = select.get(k.checked_sub(1)?)?;
        } else if let Some([name]) = e["column_names"].as_array().map(Vec::as_slice)
            && reader.own(e).is_none()
        {
            let name = name.as_str()?;
            e = select.iter().find(|i| {
                i["alias"]
                    .as_str()
                    .is_some_and(|a| a.eq_ignore_ascii_case(name))
            })?;
        }
        let x = if let Some(a) = reader.agg(e, DbEngine::DuckDb) {
            &agg_sql[aggs.iter().position(|x| *x == a)?]
        } else {
            let i = reader.own(e)?;
            if !reader.columns[i].class.ordered() {
                return None;
            }
            &key_sql[keys.iter().position(|k| *k == i)?]
        };
        let descending = match o["type"].as_str()? {
            "DESCENDING" => true,
            "ASCENDING" => false,
            _ => defaults.descending,
        };
        let nulls_first = match o["null_order"].as_str()?.replace(' ', "_").as_str() {
            "NULLS_FIRST" => true,
            "NULLS_LAST" => false,
            _ => defaults.nulls_first(descending),
        };
        let (null_rank, other) = if nulls_first { (0, 1) } else { (1, 0) };
        parts.push(format!(
            "CASE WHEN {x} IS NULL THEN {null_rank} ELSE {other} END, {x} {}",
            if descending { "DESC" } else { "ASC" }
        ));
    }
    Some((parts, Some(n)))
}

#[cfg(test)]
#[path = "aggregate_tests.rs"]
mod tests;
