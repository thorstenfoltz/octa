//! **Update matching rows**: write a table into one that exists, changing the
//! rows whose key is already there and adding the others.
//!
//! [`plan_upsert`] looks the data's keys up on the server and compares, and
//! writes nothing: it is also what a confirmation shows. [`apply_upsert`]
//! writes a plan, one UPDATE per changed row where the engine edits single
//! rows, one MERGE per batch on the warehouses. Rows that are the same on both
//! sides are never written. `write_table` with
//! [`DbWriteMode::Update`](super::DbWriteMode::Update) is the two in a row.
//!
//! The document stores and Cassandra match on their own id instead, each in
//! its own file.

use std::collections::{HashMap, HashSet};

use anyhow::Context;

use super::sql_builders::{for_each_insert, qualified_name, sql_literal_in};
use super::write_back::same_cell;
use super::{DbConnector, DbEngine, DbWriteReport, Refusal, begin_sql, relationships, row_key};
use crate::data::{CellValue, ColumnInfo, DataTable};

/// Keys per lookup. A warehouse bills or queues every statement, so it gets
/// few large ones.
const KEY_BATCH: usize = 500;
const WAREHOUSE_KEY_BATCH: usize = 5_000;

/// oracle-rs stops every result at 100 rows.
const ORACLE_RESULT_ROWS: usize = 100;

/// Rows and bytes per MERGE: BigQuery and Trino refuse a statement over about
/// a million characters.
const MERGE_ROWS: usize = 500;
const MERGE_BYTES: usize = 900_000;

/// What an update would do, worked out without writing anything.
#[derive(Debug, Clone, PartialEq)]
pub struct UpsertPlan {
    /// The table as the server spells it.
    pub table: String,
    /// The data's columns, named as the server spells them.
    pub columns: Vec<ColumnInfo>,
    /// The type the server declares for each of them, empty when unknown.
    server_types: Vec<String>,
    /// The key columns, as positions in `columns`.
    key: Vec<usize>,
    /// Rows whose key is on the server with other values, in `columns` order.
    pub updates: Vec<Vec<CellValue>>,
    /// Rows whose key is not on the server.
    pub inserts: Vec<Vec<CellValue>>,
    /// Rows that are on the server as they are.
    pub unchanged: usize,
}

impl UpsertPlan {
    pub fn key_names(&self) -> Vec<&str> {
        let name = |&k: &usize| self.columns[k].name.as_str();
        self.key.iter().map(name).collect()
    }

    fn report(&self) -> DbWriteReport {
        DbWriteReport {
            rows_written: self.updates.len() + self.inserts.len(),
            created: false,
            updated: self.updates.len(),
            inserted: self.inserts.len(),
            unchanged: self.unchanged,
        }
    }
}

fn refuse<T>(why: String) -> anyhow::Result<T> {
    Err(Refusal(format!("Octa did not write anything, because {why}")).into())
}

/// Look the rows of `data` up by `key` and sort them into changed, new and
/// unchanged. An empty `key` takes the table's own: its primary key, else a
/// unique constraint that allows no empty value.
pub fn plan_upsert(
    conn: &mut dyn DbConnector,
    catalog: Option<&str>,
    schema: &str,
    table: &str,
    data: &DataTable,
    key: &[String],
) -> anyhow::Result<UpsertPlan> {
    let engine = conn.engine();
    if !engine.supports_upsert() {
        return refuse(format!("{} has no way to update rows.", engine.label()));
    }
    // Best effort, as for Append: a catalogue the user cannot read keeps the
    // data's names, and the server then says what is wrong.
    let listing = relationships::scan_typed(conn, catalog, &[schema.to_string()], Some(table))
        .unwrap_or_default();
    let rows: Vec<_> = listing.iter().map(|(row, _)| row.clone()).collect();
    let found = relationships::table_columns(&rows, table);
    let table = found.as_ref().map_or(table, |(real, _)| real).to_string();

    let data_names: Vec<String> = data.columns.iter().map(|c| c.name.clone()).collect();
    let mut columns = Vec::with_capacity(data_names.len());
    let mut server_types = Vec::with_capacity(data_names.len());
    for c in &data.columns {
        let name = match &found {
            None => c.name.as_str(),
            Some((_, names)) => match relationships::server_name(names, &c.name) {
                Some(name) => name,
                None => return refuse(format!("the table has no column '{}'.", c.name)),
            },
        };
        let declared = listing
            .iter()
            .find(|((_, t, n), _)| *t == table && n == name);
        server_types.push(declared.map(|(_, ty)| ty.clone()).unwrap_or_default());
        columns.push(ColumnInfo {
            name: name.to_string(),
            // `fit` below moves a zoned clock to UTC.
            data_type: match crate::data::timestamp_timezone(&c.data_type) {
                Some(_) => crate::data::date_infer::datetime_type(Some("UTC")),
                None => c.data_type.clone(),
            },
        });
    }

    let own_key;
    let key = if key.is_empty() {
        own_key = row_key(conn, catalog, schema, &table);
        if own_key.is_empty() {
            return refuse("the table has no primary key. Name the columns to match on.".into());
        }
        &own_key
    } else {
        key
    };
    let server_names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let position = |k: &String| {
        [&data_names, &server_names].into_iter().find_map(|names| {
            let name = relationships::server_name(names, k)?;
            names.iter().position(|n| n == name)
        })
    };
    let mut key_at: Vec<usize> = Vec::with_capacity(key.len());
    for k in key {
        match position(k) {
            Some(at) if key_at.contains(&at) => {}
            Some(at) => key_at.push(at),
            None => return refuse(format!("the data has no key column '{k}'.")),
        }
    }

    let text: Vec<bool> = server_types
        .iter()
        .zip(&data.columns)
        .map(|(declared, c)| match declared.as_str() {
            "" => super::pushdown::view::is_text_type(&c.data_type),
            declared => is_text(declared),
        })
        .collect();
    let rows: Vec<Vec<CellValue>> = (0..data.row_count())
        .map(|r| {
            let cell = |c: usize| data.get(r, c).unwrap_or(&CellValue::Null);
            (0..columns.len())
                .map(|c| fit(cell(c), &data.columns[c].data_type, text[c]))
                .collect()
        })
        .collect();

    let keys = Keys {
        columns: &columns,
        at: &key_at,
        text: &text,
    };
    keys.check(&rows)?;
    let mut lookup = Lookup::new(engine, catalog, schema, &table, keys);
    let all: Vec<usize> = (0..rows.len()).collect();
    for batch in all.chunks(lookup.batch) {
        lookup.read(conn, &rows, batch)?;
    }
    lookup.check_matches(&rows)?;
    let found = lookup.found;

    let mut plan = UpsertPlan {
        table,
        server_types,
        key: key_at,
        updates: Vec::new(),
        inserts: Vec::new(),
        unchanged: 0,
        columns,
    };
    for (i, row) in rows.into_iter().enumerate() {
        match found.get(&i) {
            None => plan.inserts.push(row),
            Some(theirs) => {
                let same = |c: usize| {
                    let theirs = theirs.get(c).unwrap_or(&CellValue::Null);
                    plan.key.contains(&c) || same_value(engine, theirs, &row[c])
                };
                if (0..row.len()).all(same) {
                    plan.unchanged += 1;
                } else {
                    plan.updates.push(row);
                }
            }
        }
    }
    Ok(plan)
}

/// The key columns of rows that are to be updated.
struct Keys<'a> {
    columns: &'a [ColumnInfo],
    /// Which of them are the key.
    at: &'a [usize],
    /// Whether each column holds text.
    text: &'a [bool],
}

impl Keys<'_> {
    /// A key as text that is the same for the same key.
    fn text_of(&self, row: &[CellValue]) -> String {
        let part = |&k: &usize| canonical(row.get(k).unwrap_or(&CellValue::Null), self.text[k]);
        self.at.iter().map(part).collect::<Vec<_>>().join("\u{1f}")
    }

    /// `id = 5, day = 2024-01-01`, for a refusal's example.
    fn example(&self, row: &[CellValue]) -> String {
        let part = |&k: &usize| format!("{} = {}", self.columns[k].name, row[k]);
        self.at.iter().map(part).collect::<Vec<_>>().join(", ")
    }

    /// Refuse rows no key tells apart.
    fn check(&self, rows: &[Vec<CellValue>]) -> anyhow::Result<()> {
        let empty = |row: &&Vec<CellValue>| {
            let is_empty = |&k: &usize| row[k].to_string().trim().is_empty();
            self.at.iter().any(is_empty)
        };
        match rows.iter().filter(empty).count() {
            0 => {}
            1 => return refuse("the key is empty in one row.".into()),
            n => return refuse(format!("the key is empty in {n} rows.")),
        }
        let keys: Vec<String> = rows.iter().map(|row| self.text_of(row)).collect();
        let mut times: HashMap<&str, usize> = HashMap::new();
        for k in &keys {
            *times.entry(k).or_default() += 1;
        }
        match keys.iter().position(|k| times[k.as_str()] > 1) {
            None => Ok(()),
            Some(i) => {
                let n = times.values().filter(|n| **n > 1).count();
                self.refuse_repeats(n, &rows[i])
            }
        }
    }

    fn refuse_repeats(&self, n: usize, row: &[CellValue]) -> anyhow::Result<()> {
        let keys = match n {
            1 => "one key is".to_string(),
            n => format!("{n} keys are"),
        };
        refuse(format!(
            "{keys} in the data more than once, for example {}.",
            self.example(row)
        ))
    }
}

/// What an update of a table can match on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetKeys {
    /// The columns the table itself tells its rows apart by, empty when it has
    /// none.
    pub own: Vec<String>,
    /// The table's columns, empty when the server does not list them and where
    /// `own` is all it takes.
    pub columns: Vec<String>,
}

/// The key columns to offer for an update of `table`.
pub fn target_keys(
    conn: &mut dyn DbConnector,
    schema: &str,
    table: &str,
) -> anyhow::Result<TargetKeys> {
    if conn.engine().updates_by_own_key() {
        return Ok(TargetKeys {
            own: conn.own_key(schema, table)?,
            columns: Vec::new(),
        });
    }
    let rows: Vec<_> = relationships::scan_typed(conn, None, &[schema.to_string()], Some(table))?
        .into_iter()
        .map(|(row, _)| row)
        .collect();
    let Some((real, columns)) = relationships::table_columns(&rows, table) else {
        return refuse(format!("there is no table '{table}' in '{schema}'."));
    };
    Ok(TargetKeys {
        own: row_key(conn, None, schema, &real),
        columns,
    })
}

/// What an update would do, for the question asked before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpsertCounts {
    pub updated: usize,
    pub inserted: usize,
    /// `None` where rows are not compared, on a document store and Cassandra.
    pub unchanged: Option<usize>,
}

impl UpsertCounts {
    /// What a finished update of a table on `engine` reports.
    pub fn done(engine: DbEngine, updated: usize, inserted: usize, unchanged: usize) -> Self {
        Self {
            updated,
            inserted,
            unchanged: (!engine.updates_by_own_key()).then_some(unchanged),
        }
    }
}

/// `updated 3, added 5, unchanged 100`, for the command line.
impl std::fmt::Display for UpsertCounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "updated {}, added {}", self.updated, self.inserted)?;
        match self.unchanged {
            Some(n) => write!(f, ", unchanged {n}"),
            None => Ok(()),
        }
    }
}

/// Count what updating `table` with `data` would do. Writes nothing.
pub fn count_upsert(
    conn: &mut dyn DbConnector,
    catalog: Option<&str>,
    schema: &str,
    table: &str,
    data: &DataTable,
    key: &[String],
) -> anyhow::Result<UpsertCounts> {
    if conn.engine().updates_by_own_key() {
        let present = present_rows(conn, schema, table, data, key)?;
        return Ok(UpsertCounts {
            updated: present.len(),
            inserted: data.row_count() - present.len(),
            unchanged: None,
        });
    }
    let plan = plan_upsert(conn, catalog, schema, table, data, key)?;
    Ok(UpsertCounts {
        updated: plan.updates.len(),
        inserted: plan.inserts.len(),
        unchanged: Some(plan.unchanged),
    })
}

/// The rows of `data` a document store or Cassandra already has, found by its
/// own key, see [`check_own_key`].
pub(crate) fn present_rows(
    conn: &mut dyn DbConnector,
    schema: &str,
    table: &str,
    data: &DataTable,
    key: &[String],
) -> anyhow::Result<HashSet<usize>> {
    check_own_key(conn, schema, table, data, key)?;
    conn.present(schema, table, data)
}

/// Refuse data a document store or Cassandra cannot tell apart by its own key,
/// and a `key` that is another: it takes no other.
pub(crate) fn check_own_key(
    conn: &mut dyn DbConnector,
    schema: &str,
    table: &str,
    data: &DataTable,
    key: &[String],
) -> anyhow::Result<()> {
    let own = conn.own_key(schema, table)?;
    let label = conn.engine().label();
    if !key.is_empty() && (key.len() != own.len() || !key.iter().all(|k| own.contains(k))) {
        return refuse(format!(
            "{label} finds what to update by {} alone.",
            own.join(" and ")
        ));
    }
    let mut from = Vec::with_capacity(own.len());
    for k in &own {
        match data.columns.iter().position(|c| c.name == *k) {
            Some(c) => from.push(c),
            None => {
                return refuse(format!(
                    "the data has no column '{k}', by which {label} finds what to update."
                ));
            }
        }
    }
    let columns: Vec<ColumnInfo> = from.iter().map(|&c| data.columns[c].clone()).collect();
    let text: Vec<bool> = columns
        .iter()
        .map(|c| super::pushdown::view::is_text_type(&c.data_type))
        .collect();
    let cell = |r, &c: &usize| data.get(r, c).cloned().unwrap_or(CellValue::Null);
    let rows: Vec<Vec<CellValue>> = (0..data.row_count())
        .map(|r| from.iter().map(|c| cell(r, c)).collect())
        .collect();
    let at: Vec<usize> = (0..columns.len()).collect();
    let keys = Keys {
        columns: &columns,
        at: &at,
        text: &text,
    };
    keys.check(&rows)
}

/// What a store wrote: every row, updated where it was `present`.
pub(crate) fn own_key_report(rows: usize, present: &HashSet<usize>) -> DbWriteReport {
    DbWriteReport {
        rows_written: rows,
        updated: present.len(),
        inserted: rows - present.len(),
        ..Default::default()
    }
}

/// The rows on the server whose key is in the data.
struct Lookup<'a> {
    engine: DbEngine,
    /// `SELECT .. FROM .. WHERE `
    select: String,
    keys: Keys<'a>,
    /// Rows per SELECT the connector gives at most. An answer this long may
    /// have been cut.
    limit: usize,
    batch: usize,
    /// Row of the data -> its row on the server.
    found: HashMap<usize, Vec<CellValue>>,
    /// Rows of the data whose key matches more than one row there.
    several: HashSet<usize>,
    /// Server keys already taken, and the rows of the data that came second:
    /// the server calls two of the data's keys the same.
    taken: HashMap<String, usize>,
    twice: HashSet<usize>,
}

impl<'a> Lookup<'a> {
    fn new(
        engine: DbEngine,
        catalog: Option<&str>,
        schema: &str,
        table: &str,
        keys: Keys<'a>,
    ) -> Self {
        let cap = crate::formats::initial_load_rows();
        let limit = match engine {
            DbEngine::Oracle => ORACLE_RESULT_ROWS.min(cap),
            _ => cap,
        };
        // A long chain of ANDs and ORs is what a parser gives up on.
        let batch = match engine.supports_row_update() || keys.at.len() > 1 {
            true => KEY_BATCH,
            false => WAREHOUSE_KEY_BATCH,
        };
        let columns = keys.columns.iter();
        let names: Vec<String> = columns.map(|c| engine.quote_ident(&c.name)).collect();
        Self {
            engine,
            select: format!(
                "SELECT {} FROM {} WHERE ",
                names.join(", "),
                qualified_name(engine, catalog, schema, table)
            ),
            keys,
            limit,
            batch: batch.min(limit.saturating_sub(1)).max(1),
            found: HashMap::new(),
            several: HashSet::new(),
            taken: HashMap::new(),
            twice: HashSet::new(),
        }
    }

    fn check_matches(&self, rows: &[Vec<CellValue>]) -> anyhow::Result<()> {
        if let Some(&i) = self.twice.iter().min() {
            return self.keys.refuse_repeats(self.twice.len(), &rows[i]);
        }
        let Some(&i) = self.several.iter().min() else {
            return Ok(());
        };
        let keys = match self.several.len() {
            1 => "one key matches".to_string(),
            n => format!("{n} keys match"),
        };
        refuse(format!(
            "{keys} more than one row of the table, for example {}. Match on columns that \
             name a single row.",
            self.keys.example(&rows[i])
        ))
    }

    fn condition(&self, rows: &[Vec<CellValue>], batch: &[usize]) -> String {
        let name = |k: usize| self.engine.quote_ident(&self.keys.columns[k].name);
        let value = |r: usize, k: usize| {
            sql_literal_in(self.engine, &rows[r][k], &self.keys.columns[k].data_type)
        };
        if let [k] = self.keys.at {
            let values: Vec<String> = batch.iter().map(|&r| value(r, *k)).collect();
            return format!("{} IN ({})", name(*k), values.join(", "));
        }
        let one = |&r: &usize| {
            let parts = self.keys.at.iter();
            let parts = parts.map(|&k| format!("{} = {}", name(k), value(r, k)));
            format!("({})", parts.collect::<Vec<_>>().join(" AND "))
        };
        batch.iter().map(one).collect::<Vec<_>>().join(" OR ")
    }

    /// Read the rows with the keys of `batch`. Which key a row belongs to is
    /// told by its text, and where that does not settle it (a collation that
    /// ignores accents), or the answer may have been cut, the batch is asked
    /// for in halves, down to one key, to which every row it gives belongs.
    fn read(
        &mut self,
        conn: &mut dyn DbConnector,
        rows: &[Vec<CellValue>],
        batch: &[usize],
    ) -> anyhow::Result<()> {
        let sql = format!("{}{}", self.select, self.condition(rows, batch));
        let got = conn
            .query(&sql)
            .context("looking the keys up on the server")?
            .rows;
        if let [one] = batch {
            if got.len() == 1 && self.limit == 1 {
                return refuse(
                    "only one row at a time may be read. Raise the limit of rows to load.".into(),
                );
            }
            if got.len() > 1 {
                self.several.insert(*one);
            } else if let Some(row) = got.into_iter().next() {
                self.take(*one, row);
            }
            return Ok(());
        }
        // Text a server may call equal although it differs: in case (MySQL and
        // SQL Server by default), in trailing spaces (a CHAR column). Two such
        // keys of the data in one batch are asked for apart.
        let loose = |key: &str| {
            let parts = key.split('\u{1f}').map(str::trim_end);
            parts.collect::<Vec<_>>().join("\u{1f}").to_lowercase()
        };
        let mut asked: HashMap<String, Option<usize>> = HashMap::new();
        for &r in batch {
            asked
                .entry(loose(&self.keys.text_of(&rows[r])))
                .and_modify(|only| *only = None)
                .or_insert(Some(r));
        }
        let owner = |row: &Vec<CellValue>| *asked.get(&loose(&self.keys.text_of(row)))?;
        let owners: Option<Vec<usize>> = got.iter().map(owner).collect();
        match owners {
            Some(owners) if got.len() < self.limit => {
                for (r, row) in owners.into_iter().zip(got) {
                    self.take(r, row);
                }
            }
            _ => {
                let (a, b) = batch.split_at(batch.len() / 2);
                self.read(conn, rows, a)?;
                self.read(conn, rows, b)?;
            }
        }
        Ok(())
    }

    fn take(&mut self, r: usize, row: Vec<CellValue>) {
        let key = self.keys.text_of(&row);
        if *self.taken.entry(key).or_insert(r) != r {
            self.twice.insert(r);
        } else if self.found.insert(r, row).is_some() {
            self.several.insert(r);
        }
    }
}

/// Whether a column the server declares as `declared` holds text.
fn is_text(declared: &str) -> bool {
    let t = declared.to_ascii_lowercase();
    ["char", "text", "string", "clob"]
        .iter()
        .any(|w| t.contains(w))
}

/// A cell as the server column takes it: a zoned clock in UTC, and for a text
/// column its text, since a server that types strictly refuses a number there
/// and would not find `5` under `'5'`.
fn fit(cell: &CellValue, data_type: &str, text: bool) -> CellValue {
    let utc = crate::data::date_infer::utc_cell(cell, data_type);
    let cell = utc.unwrap_or_else(|| cell.clone());
    match cell {
        CellValue::Int(_)
        | CellValue::Float(_)
        | CellValue::Bool(_)
        | CellValue::Date(_)
        | CellValue::DateTime(_)
            if text =>
        {
            CellValue::String(cell.to_string())
        }
        cell => cell,
    }
}

/// The same text for the same value: `5`, `5.0` and `5.00` in a number column,
/// a date and its midnight in a date column. Text is only ever itself.
pub(crate) fn canonical(v: &CellValue, text: bool) -> String {
    if text {
        return v.to_string();
    }
    crate::data::decimal::value_key(v)
        .or_else(|| moment(v).map(|m| m.to_string()))
        .unwrap_or_else(|| v.to_string())
}

/// A cell that reads as a date, or as a date and time.
fn moment(v: &CellValue) -> Option<chrono::NaiveDateTime> {
    let (CellValue::Date(s) | CellValue::DateTime(s) | CellValue::String(s)) = v else {
        return None;
    };
    let s = s.trim();
    let clock = |f| chrono::NaiveDateTime::parse_from_str(s, f).ok();
    clock("%Y-%m-%d %H:%M:%S%.f")
        .or_else(|| clock("%Y-%m-%dT%H:%M:%S%.f"))
        .or_else(|| {
            let day = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
            day.and_hms_opt(0, 0, 0)
        })
}

/// Whether writing `mine` over `theirs` would change nothing. A difference
/// only in how the two sides spell a value is none.
fn same_value(engine: DbEngine, theirs: &CellValue, mine: &CellValue) -> bool {
    use CellValue as V;
    // Oracle stores an empty text as no value.
    let none = |v: &V| match v {
        V::Null => true,
        V::String(s) => engine == DbEngine::Oracle && s.is_empty(),
        _ => false,
    };
    if none(theirs) || none(mine) {
        return none(theirs) && none(mine);
    }
    same_content(theirs, mine)
}

/// [`same_value`] for two cells that both hold something. Two texts are the
/// same only when every character is: `0007` is not `7`.
pub(super) fn same_content(theirs: &CellValue, mine: &CellValue) -> bool {
    use CellValue as V;
    let dated = |v: &V| matches!(v, V::Date(_) | V::DateTime(_));
    same_cell(theirs, mine)
        || match (theirs, mine) {
            (V::Int(i), V::Bool(b)) | (V::Bool(b), V::Int(i)) => *i == i64::from(*b),
            _ => theirs.to_string() == mine.to_string(),
        }
        || ((dated(theirs) || dated(mine))
            && moment(theirs).is_some_and(|m| moment(mine) == Some(m)))
}

/// Write `plan`: in one transaction where the engine has them, else batch by
/// batch. Writing the same data again after a failure is safe, since what is
/// already there counts as unchanged.
pub fn apply_upsert(
    conn: &mut dyn DbConnector,
    catalog: Option<&str>,
    schema: &str,
    plan: &UpsertPlan,
) -> anyhow::Result<DbWriteReport> {
    if plan.updates.is_empty() && plan.inserts.is_empty() {
        return Ok(plan.report());
    }
    let engine = conn.engine();
    let target = qualified_name(engine, catalog, schema, &plan.table);
    conn.execute(begin_sql(engine))
        .context("starting transaction")?;
    let written = if engine.supports_row_update() {
        write_rows(conn, &target, plan)
    } else {
        merge_rows(conn, &target, plan)
    };
    match written {
        Ok(()) => {
            conn.execute("COMMIT").context("committing")?;
            Ok(plan.report())
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK");
            Err(e)
        }
    }
}

fn literals(engine: DbEngine, plan: &UpsertPlan, row: &[CellValue]) -> Vec<String> {
    let cells = row.iter().zip(&plan.columns);
    cells
        .map(|(v, c)| sql_literal_in(engine, v, &c.data_type))
        .collect()
}

/// One UPDATE per changed row, then the new rows in multi-row INSERTs.
/// ponytail: a round trip per changed row; a join against a temporary table
/// per engine if updating many thousands of rows is ever too slow.
fn write_rows(conn: &mut dyn DbConnector, target: &str, plan: &UpsertPlan) -> anyhow::Result<()> {
    let engine = conn.engine();
    let names: Vec<String> = plan
        .columns
        .iter()
        .map(|c| engine.quote_ident(&c.name))
        .collect();
    for row in &plan.updates {
        let values = literals(engine, plan, row);
        let pairs = |key: bool, between: &str| {
            let at = (0..row.len()).filter(|c| plan.key.contains(c) == key);
            let at = at.map(|c| format!("{} = {}", names[c], values[c]));
            at.collect::<Vec<_>>().join(between)
        };
        let n = conn
            .execute(&format!(
                "UPDATE {target} SET {} WHERE {}",
                pairs(false, ", "),
                pairs(true, " AND ")
            ))
            .context("updating a row")?;
        // MySQL counts the rows it changed, not those it found.
        if n == 0 && engine != DbEngine::MySql {
            return refuse(
                "a row was deleted or given another key on the server meanwhile. Try again.".into(),
            );
        }
    }
    let rows = plan.inserts.iter();
    let rows = rows.map(|row| format!("({})", literals(engine, plan, row).join(", ")));
    for_each_insert(engine, target, &names.join(", "), rows, |statement| {
        conn.execute(statement)
            .map(|_| ())
            .context("inserting rows")
    })
}

fn merge_rows(conn: &mut dyn DbConnector, target: &str, plan: &UpsertPlan) -> anyhow::Result<()> {
    let engine = conn.engine();
    let mut batch: Vec<Vec<String>> = Vec::new();
    let mut bytes = 0;
    let mut send = |batch: &mut Vec<Vec<String>>| {
        let sql = merge_sql(engine, target, plan, batch);
        batch.clear();
        conn.execute(&sql).map(|_| ()).context("merging rows")
    };
    for row in plan.updates.iter().chain(&plan.inserts) {
        let values = merge_values(engine, plan, row);
        let size: usize = values.iter().map(|v| v.len() + 2).sum();
        if batch.len() == MERGE_ROWS || (!batch.is_empty() && bytes + size > MERGE_BYTES) {
            send(&mut batch)?;
            bytes = 0;
        }
        bytes += size;
        batch.push(values);
    }
    send(&mut batch)
}

/// A row's literals as a MERGE source gives them. A source is a query of its
/// own, whose columns take the type of what is in them, so on the engines that
/// convert nothing between types each value is told the column's.
fn merge_values(engine: DbEngine, plan: &UpsertPlan, row: &[CellValue]) -> Vec<String> {
    let values = literals(engine, plan, row).into_iter().enumerate();
    values
        .map(|(c, literal)| {
            let declared = plan.server_types[c].as_str();
            let cast = |value: &str, declared: &str| format!("CAST({value} AS {declared})");
            match engine {
                _ if declared.is_empty() => literal,
                DbEngine::Trino | DbEngine::Athena => cast(&literal, declared),
                // A type with a length is for columns only. A number goes as
                // text, or a decimal would pass through a float.
                DbEngine::BigQuery => {
                    let declared = declared.split('(').next().unwrap_or(declared).trim();
                    match &row[c] {
                        CellValue::Int(_) | CellValue::Float(_) => {
                            cast(&format!("'{literal}'"), declared)
                        }
                        CellValue::String(s) if !is_text(declared) => {
                            cast(&super::pushdown::dialect::str_lit(engine, s), declared)
                        }
                        _ => cast(&literal, declared),
                    }
                }
                _ => literal,
            }
        })
        .collect()
}

fn merge_sql(engine: DbEngine, target: &str, plan: &UpsertPlan, rows: &[Vec<String>]) -> String {
    let names: Vec<String> = plan
        .columns
        .iter()
        .map(|c| engine.quote_ident(&c.name))
        .collect();
    let list = names.join(", ");
    let source = match engine {
        DbEngine::Snowflake | DbEngine::BigQuery => {
            let select = |row: &Vec<String>| {
                let cells = row.iter().zip(&names);
                let cells = cells.map(|(v, n)| format!("{v} AS {n}"));
                format!("SELECT {}", cells.collect::<Vec<_>>().join(", "))
            };
            let rows: Vec<String> = rows.iter().map(select).collect();
            format!("({}) AS s", rows.join(" UNION ALL "))
        }
        _ => {
            let rows = rows.iter().map(|row| format!("({})", row.join(", ")));
            let rows = rows.collect::<Vec<_>>().join(", ");
            match engine {
                // Spark names an inline table's columns on the table itself.
                DbEngine::Databricks => format!("(SELECT * FROM VALUES {rows} AS v ({list})) AS s"),
                _ => format!("(VALUES {rows}) AS s ({list})"),
            }
        }
    };
    let pairs = |key: bool, left: &str, between: &str| {
        let at = (0..names.len()).filter(|c| plan.key.contains(c) == key);
        let at = at.map(|c| format!("{left}{n} = s.{n}", n = names[c]));
        at.collect::<Vec<_>>().join(between)
    };
    // Nothing but a key has nothing to update.
    let update = match pairs(false, "", ", ") {
        set if set.is_empty() => String::new(),
        set => format!(" WHEN MATCHED THEN UPDATE SET {set}"),
    };
    let values: Vec<String> = names.iter().map(|n| format!("s.{n}")).collect();
    format!(
        "MERGE INTO {target} AS t USING {source} ON {}{update} WHEN NOT MATCHED THEN \
         INSERT ({list}) VALUES ({})",
        pairs(true, "t.", " AND "),
        values.join(", ")
    )
}

#[cfg(test)]
#[path = "upsert_tests.rs"]
mod tests;
