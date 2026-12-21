use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::data::date_infer::{datetime_type, is_datetime_type, on_one_clock};
use crate::data::decimal::duckdb_type;
use crate::data::union::widen;
use crate::data::{ColumnInfo, DataTable, timestamp_timezone};
use crate::sql::{SqlWorkspace, TableOrigin, quote_ident};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JoinType {
    Inner,
    Left,
    Right,
    Full,
    /// Left rows that have a partner, left columns only.
    Semi,
    /// Left rows that have no partner, left columns only.
    Anti,
    /// Each left row gets the nearest right row under exactly one inequality
    /// (`>=` nearest earlier, `<=` nearest later) after the equality
    /// conditions; unmatched left rows are kept.
    AsOf,
}

impl JoinType {
    pub const ALL: [JoinType; 7] = [
        JoinType::Inner,
        JoinType::Left,
        JoinType::Right,
        JoinType::Full,
        JoinType::Semi,
        JoinType::Anti,
        JoinType::AsOf,
    ];

    /// The CLI / MCP spelling.
    pub fn id(self) -> &'static str {
        match self {
            JoinType::Inner => "inner",
            JoinType::Left => "left",
            JoinType::Right => "right",
            JoinType::Full => "full",
            JoinType::Semi => "semi",
            JoinType::Anti => "anti",
            JoinType::AsOf => "asof",
        }
    }

    /// Parse the CLI / MCP spelling, case-insensitively.
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        let s = s.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|t| t.id() == s || (s == "as-of" && *t == JoinType::AsOf))
            .ok_or_else(|| {
                let all: Vec<&str> = Self::ALL.iter().map(|t| t.id()).collect();
                anyhow::anyhow!(
                    "unknown join type \"{s}\"; expected one of: {}",
                    all.join(", ")
                )
            })
    }
}

/// Comparison operator for a join condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinOp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

impl JoinOp {
    fn sql(self) -> &'static str {
        match self {
            JoinOp::Eq => "=",
            JoinOp::Lt => "<",
            JoinOp::Le => "<=",
            JoinOp::Gt => ">",
            JoinOp::Ge => ">=",
        }
    }
}

/// One join condition: `left.left_col <op> right.right_col`. Column names need
/// not match and the column types need not agree; both sides are cast to a
/// common type before comparing (numeric when both columns are numeric, else
/// text).
#[derive(Debug, Clone, PartialEq)]
pub struct JoinCond {
    pub left_col: String,
    pub op: JoinOp,
    pub right_col: String,
}

fn keyword(how: JoinType) -> &'static str {
    match how {
        JoinType::Inner => "JOIN",
        JoinType::Left => "LEFT JOIN",
        JoinType::Right => "RIGHT JOIN",
        JoinType::Full => "FULL JOIN",
        JoinType::Semi => "SEMI JOIN",
        JoinType::Anti => "ANTI JOIN",
        JoinType::AsOf => "ASOF LEFT JOIN",
    }
}

fn is_numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t.contains("int")
        || t.contains("float")
        || t.contains("double")
        || t.contains("decimal")
        || t.contains("real")
}

/// Dates and datetimes compare as `TIMESTAMP`, so `2024-09-01` sorts before
/// `2024-10-01` whatever text form either side came in. Matters for as-of,
/// where the nearest row is found by ordering.
fn is_temporal_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t.contains("date") || t.contains("timestamp")
}

fn col_type<'a>(table: &'a DataTable, name: &str) -> Option<&'a str> {
    table
        .columns
        .iter()
        .find(|c| c.name == name)
        .map(|c| c.data_type.as_str())
}

/// The SQL type two number columns compare in: the one that holds both exactly, so two
/// 19-digit ids a float would round to one number stay two.
fn number_cast(left: &str, right: &str) -> String {
    match widen(left, right).as_str() {
        "Int64" => "HUGEINT".to_string(),
        wider => duckdb_type(wider).unwrap_or_else(|| "DOUBLE".to_string()),
    }
}

/// Give the joined columns back the zone of the column each came from: SQL sees a zoned
/// column's clock and answers with a type that names none.
fn keep_zones<'a>(joined: &mut DataTable, sources: impl Iterator<Item = &'a ColumnInfo>) {
    let sources: Vec<&ColumnInfo> = sources.collect();
    if sources.len() != joined.columns.len() {
        return;
    }
    for (column, source) in joined.columns.iter_mut().zip(sources) {
        if timestamp_timezone(&source.data_type).is_some() && is_datetime_type(&column.data_type) {
            column.data_type = source.data_type.clone();
        }
    }
}

/// Settings > SQL > Joins compare dates and times by the moment. Process-wide,
/// like `times::detect_on_open`.
static BY_MOMENT: AtomicBool = AtomicBool::new(true);

pub fn set_by_moment(on: bool) {
    BY_MOMENT.store(on, Ordering::Relaxed);
}

/// `tables` as a join compares the columns of each group: on one clock, so two
/// clocks in two zones match by the moment, or as they are, so they match by
/// the clock shown.
pub(crate) fn compared<'a>(
    tables: &[&'a DataTable],
    groups: &[Vec<(usize, usize)>],
) -> Vec<Cow<'a, DataTable>> {
    if BY_MOMENT.load(Ordering::Relaxed) {
        on_one_clock(tables, groups)
    } else {
        tables.iter().map(|t| Cow::Borrowed(*t)).collect()
    }
}

/// Join exactly two named in-memory tables on one or more conditions, casting
/// each condition's columns to a common type so mismatched types still compare.
/// Output keeps every column of both tables (`SELECT *`), a name both carry
/// numbered (`id`, `id_2`). Reuses DuckDB via [`SqlWorkspace`].
pub fn join_two(
    left: (&str, &DataTable),
    right: (&str, &DataTable),
    conds: &[JoinCond],
    how: JoinType,
) -> anyhow::Result<DataTable> {
    if conds.is_empty() {
        anyhow::bail!("join needs at least one condition");
    }
    if how == JoinType::AsOf {
        let inequalities = conds.iter().filter(|c| c.op != JoinOp::Eq).count();
        if inequalities != 1 {
            anyhow::bail!(
                "an as-of join needs exactly one condition with >=, >, <= or < (the column \
                 to find the nearest row by) and any number of = conditions; this one has {inequalities}"
            );
        }
    }
    let (lname, lt) = left;
    let (rname, rt) = right;
    let column = |t: &DataTable, name: &str| t.columns.iter().position(|c| c.name == name);
    let pairs: Vec<_> = conds
        .iter()
        .filter_map(|c| {
            Some(vec![
                (0, column(lt, &c.left_col)?),
                (1, column(rt, &c.right_col)?),
            ])
        })
        .collect();
    let on_one = compared(&[lt, rt], &pairs);
    let (lt, rt) = (&*on_one[0], &*on_one[1]);

    let mut ws = SqlWorkspace::new()?;
    ws.add_table(lname, lt, TableOrigin::ActiveTab)?;
    ws.add_table(rname, rt, TableOrigin::ActiveTab)?;
    let (l, r) = (quote_ident(lname), quote_ident(rname));

    let mut on_parts = Vec::with_capacity(conds.len());
    for c in conds {
        let l_ty = col_type(lt, &c.left_col)
            .ok_or_else(|| anyhow::anyhow!("left table has no column \"{}\"", c.left_col))?;
        let r_ty = col_type(rt, &c.right_col)
            .ok_or_else(|| anyhow::anyhow!("right table has no column \"{}\"", c.right_col))?;
        let cast = if is_numeric_type(l_ty) && is_numeric_type(r_ty) {
            number_cast(l_ty, r_ty)
        } else if is_temporal_type(l_ty) && is_temporal_type(r_ty) {
            "TIMESTAMP".to_string()
        } else {
            "VARCHAR".to_string()
        };
        on_parts.push(format!(
            "TRY_CAST({l}.{} AS {cast}) {} TRY_CAST({r}.{} AS {cast})",
            quote_ident(&c.left_col),
            c.op.sql(),
            quote_ident(&c.right_col),
        ));
    }

    let sql = format!(
        "SELECT * FROM {l} {} {r} ON {}",
        keyword(how),
        on_parts.join(" AND "),
    );
    let mut joined = ws.execute(&sql)?.table;
    let right = if matches!(how, JoinType::Semi | JoinType::Anti) {
        &[]
    } else {
        rt.columns.as_slice()
    };
    keep_zones(&mut joined, lt.columns.iter().chain(right));
    Ok(unique_column_names(joined))
}

/// The joined table with every column name once. `SELECT *` over a join repeats
/// a name both sides carry (`join_two`'s keys, any shared column), and nothing
/// after it, a file, a grid or more SQL, can tell two `city` columns apart.
/// Repeats become `city_2`, ... in column order, so the left one keeps its
/// name; case is folded as DuckDB folds it.
fn unique_column_names(mut table: DataTable) -> DataTable {
    let names: Vec<String> = table.columns.iter().map(|c| c.name.clone()).collect();
    for (index, _, new) in crate::data::rename_map::plan_dedupe(&names, true) {
        table.columns[index].name = new;
    }
    table
}

/// Whether the tables type `key` so differently that only text compares them:
/// neither all numbers nor all dates, and not one shared type. `false` when a
/// table lacks the column, which DuckDB then reports in its own words.
fn key_needs_text(tables: &[(&str, &DataTable)], key: &str) -> bool {
    let Some(types) = tables
        .iter()
        .map(|(_, t)| col_type(t, key))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let all = |test: fn(&str) -> bool| types.iter().all(|t| test(t));
    let same = types.windows(2).all(|w| w[0] == w[1]);
    !(same || all(is_numeric_type) || all(is_temporal_type))
}

/// Join N named in-memory tables left-to-right on shared key columns, reusing
/// DuckDB via `SqlWorkspace`. `USING (keys)` collapses the key columns; any
/// other name the tables share is numbered (`city`, `city_2`). Returns the
/// result table.
pub fn join_tables(
    tables: &[(&str, &DataTable)],
    keys: &[String],
    how: JoinType,
) -> anyhow::Result<DataTable> {
    if tables.len() < 2 {
        anyhow::bail!("join needs at least two tables");
    }
    if keys.is_empty() {
        anyhow::bail!("join needs at least one key column");
    }
    let is_key = |name: &str| keys.iter().any(|k| k.eq_ignore_ascii_case(name));
    let plain: Vec<&DataTable> = tables.iter().map(|(_, t)| *t).collect();
    // A key is found whatever its capitals, as DuckDB's USING finds it.
    let shared: Vec<Vec<(usize, usize)>> = keys
        .iter()
        .map(|key| {
            let at = |t: &DataTable| {
                let mut names = t.columns.iter().map(|c| &c.name);
                names.position(|name| name.eq_ignore_ascii_case(key))
            };
            let tables = plain.iter().enumerate();
            tables.filter_map(|(i, t)| Some((i, at(t)?))).collect()
        })
        .collect();
    let on_one = compared(&plain, &shared);
    let tables: Vec<(&str, &DataTable)> = tables
        .iter()
        .zip(&on_one)
        .map(|((name, _), t)| (*name, &**t))
        .collect();
    let tables = tables.as_slice();
    let mut ws = SqlWorkspace::new()?;
    for (name, t) in tables {
        ws.add_table(name, t, TableOrigin::ActiveTab)?;
    }
    let using = keys
        .iter()
        .map(|k| quote_ident(k))
        .collect::<Vec<_>>()
        .join(", ");
    // Keys DuckDB cannot compare as they are (a number against text, a date
    // against text) are compared as text, like `join_two`. Left alone, it casts
    // the text to the number and one `abc` fails the whole join.
    let as_text: Vec<&String> = keys.iter().filter(|k| key_needs_text(tables, k)).collect();
    let source = |name: &str| {
        let table = quote_ident(name);
        if as_text.is_empty() {
            return table;
        }
        let casts = as_text
            .iter()
            .map(|k| format!("CAST({0} AS VARCHAR) AS {0}", quote_ident(k)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("(SELECT * REPLACE ({casts}) FROM {table}) AS {table}")
    };
    let mut sql = format!("SELECT * FROM {}", source(tables[0].0));
    for (name, _) in &tables[1..] {
        sql.push_str(&format!(
            " {} {} USING ({})",
            keyword(how),
            source(name),
            using
        ));
    }
    let mut joined = ws.execute(&sql)?.table;
    let others = if matches!(how, JoinType::Semi | JoinType::Anti) {
        &[]
    } else {
        &tables[1..]
    };
    let rest = others
        .iter()
        .flat_map(|(_, t)| t.columns.iter().filter(|c| !is_key(&c.name)));
    keep_zones(&mut joined, tables[0].1.columns.iter().chain(rest));
    // Joined by the clock, a key column can stand for clocks in two zones.
    for group in shared.iter().filter(|_| !others.is_empty()) {
        let zone = |&(t, c): &(usize, usize)| timestamp_timezone(&tables[t].1.columns[c].data_type);
        if group.iter().any(|at| zone(at) != zone(&group[0]))
            && let Some(column) = joined.columns.get_mut(group[0].1)
            && is_datetime_type(&column.data_type)
        {
            column.data_type = datetime_type(None);
        }
    }
    Ok(unique_column_names(joined))
}

#[cfg(test)]
#[path = "join_tests.rs"]
mod tests;
