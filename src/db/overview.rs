//! The Database overview: what the catalogue says about every table of a
//! schema (kind, rows, size, last change) and every column, read without
//! touching table data, and never with a `COUNT(*)`. Most engines answer in
//! one statement per schema; a figure an engine cannot give cheaply stays
//! empty. Document stores override [`DbConnector::table_facts`] with their
//! own calls.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use crate::data::sources::{
    CancelSlot, Outcome, PlannedDb, PlannedSchema, RunPlan, each_schema, stop_on,
};
use crate::data::{CellValue, ColumnInfo, DataTable};
use crate::db::relationships::{catalog_prefix, cell_text, col_index, lit, scan_described};
use crate::db::{DbConnection, DbConnector, DbEngine};
use crate::i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Table,
    View,
}

impl TableKind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
        }
    }

    fn from_text(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("view") {
            Self::View
        } else {
            Self::Table
        }
    }

    /// The kind a catalogue's own type word says: `VIEW`, `MATERIALIZED
    /// VIEW`, ClickHouse's `MaterializedView`, Athena's `VIRTUAL_VIEW` are
    /// views, anything else (`BASE TABLE`, `FOREIGN`, `EXTERNAL_TABLE`) a
    /// table.
    pub(crate) fn of_type(s: &str) -> Self {
        if s.to_ascii_uppercase().contains("VIEW") {
            Self::View
        } else {
            Self::Table
        }
    }
}

/// A listing's name and type columns (the first two) as names with kinds.
pub(crate) fn named_kinds(t: &crate::data::DataTable) -> Vec<(String, TableKind)> {
    t.rows
        .iter()
        .filter_map(|r| {
            let name = r.first()?.to_string();
            let kind = r
                .get(1)
                .map_or(TableKind::Table, |c| TableKind::of_type(&c.to_string()));
            (!name.is_empty()).then_some((name, kind))
        })
        .collect()
}

/// The names of a [`DbConnector::list_tables_with_kind`] answer.
pub(crate) fn names_only(listed: Vec<(String, TableKind)>) -> Vec<String> {
    listed.into_iter().map(|(n, _)| n).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableFacts {
    pub schema: String,
    pub table: String,
    pub kind: TableKind,
    pub rows: Option<u64>,
    pub size_bytes: Option<u64>,
    /// As the catalogue gives it; what it measures differs per engine (the
    /// docs list it).
    pub last_changed: Option<String>,
}

impl TableFacts {
    /// A table known by name only.
    pub fn named(schema: &str, table: String) -> Self {
        Self {
            schema: schema.to_string(),
            table,
            kind: TableKind::Table,
            rows: None,
            size_bytes: None,
            last_changed: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchemaFacts {
    pub tables: Vec<TableFacts>,
    /// The catalogue query failed, so some or all figures are missing: why.
    pub names_only: Option<String>,
    /// An answer stopped at the rows-loaded-at-first limit.
    pub cut: bool,
}

/// The statements that describe every table of `schema`. Empty where the
/// engine has no catalogue to ask (the names then come from `list_tables`)
/// or answers through its own calls.
pub fn facts_sql(engine: DbEngine, catalog: Option<&str>, schema: &str) -> Vec<String> {
    let s = lit(schema);
    let p = catalog_prefix(engine, catalog);
    match engine {
        DbEngine::Postgres | DbEngine::YugabyteDb => {
            // YugabyteDB keeps its rows in DocDB, which the size functions
            // do not measure.
            let size = if engine == DbEngine::Postgres {
                "CASE WHEN c.relkind IN ('r', 'p', 'm') THEN pg_total_relation_size(c.oid) END"
            } else {
                "CAST(NULL AS BIGINT)"
            };
            vec![format!(
                "SELECT n.nspname AS table_schema, c.relname AS table_name, \
                 CASE WHEN c.relkind IN ('v', 'm') THEN 'view' ELSE 'table' END AS table_kind, \
                 CASE WHEN c.relkind IN ('r', 'p') AND c.reltuples >= 0 \
                 THEN CAST(c.reltuples AS BIGINT) END AS row_count, \
                 {size} AS size_bytes \
                 FROM pg_catalog.pg_class c \
                 JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = {s} AND c.relkind IN ('r', 'p', 'v', 'm', 'f') \
                 ORDER BY c.relname"
            )]
        }
        // svv_table_info reads the compute nodes and information_schema the
        // leader, which Redshift refuses to join: two statements.
        DbEngine::Redshift => vec![
            format!(
                "SELECT table_schema, table_name, \
                 CASE WHEN table_type = 'VIEW' THEN 'view' ELSE 'table' END AS table_kind \
                 FROM information_schema.tables WHERE table_schema = {s} ORDER BY table_name"
            ),
            format!(
                "SELECT \"schema\" AS table_schema, \"table\" AS table_name, \
                 tbl_rows AS row_count, size * 1048576 AS size_bytes \
                 FROM svv_table_info WHERE \"schema\" = {s}"
            ),
        ],
        DbEngine::MySql => vec![format!(
            "SELECT TABLE_SCHEMA AS table_schema, TABLE_NAME AS table_name, \
             CASE WHEN TABLE_TYPE = 'VIEW' THEN 'view' ELSE 'table' END AS table_kind, \
             TABLE_ROWS AS row_count, DATA_LENGTH + INDEX_LENGTH AS size_bytes, \
             CAST(UPDATE_TIME AS CHAR) AS last_changed \
             FROM information_schema.TABLES WHERE TABLE_SCHEMA = {s} ORDER BY TABLE_NAME"
        )],
        DbEngine::Mssql => vec![format!(
            "SELECT s.name AS table_schema, o.name AS table_name, \
             CASE WHEN o.type = 'V' THEN 'view' ELSE 'table' END AS table_kind, \
             (SELECT SUM(p.rows) FROM sys.partitions p \
              WHERE p.object_id = o.object_id AND p.index_id IN (0, 1)) AS row_count, \
             (SELECT SUM(a.total_pages) * 8192 FROM sys.partitions p \
              JOIN sys.allocation_units a ON a.container_id = p.partition_id \
              WHERE p.object_id = o.object_id) AS size_bytes, \
             CONVERT(VARCHAR(33), o.modify_date, 126) AS last_changed \
             FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
             WHERE o.type IN ('U', 'V') AND s.name = {s} ORDER BY o.name"
        )],
        DbEngine::Oracle => vec![format!(
            "SELECT o.owner AS table_schema, o.object_name AS table_name, \
             CASE WHEN o.object_type = 'VIEW' THEN 'view' ELSE 'table' END AS table_kind, \
             t.num_rows AS row_count, \
             TO_CHAR(o.last_ddl_time, 'YYYY-MM-DD HH24:MI:SS') AS last_changed \
             FROM all_objects o LEFT JOIN all_tables t \
             ON t.owner = o.owner AND t.table_name = o.object_name \
             WHERE o.owner = {s} AND o.object_type IN ('TABLE', 'VIEW') \
             AND o.object_name NOT LIKE 'BIN$%' ORDER BY o.object_name"
        )],
        DbEngine::Snowflake => vec![format!(
            "SELECT TABLE_SCHEMA, TABLE_NAME, \
             CASE WHEN TABLE_TYPE LIKE '%VIEW' THEN 'view' ELSE 'table' END AS TABLE_KIND, \
             ROW_COUNT, BYTES AS SIZE_BYTES, TO_VARCHAR(LAST_ALTERED) AS LAST_CHANGED \
             FROM {p}INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = {s} ORDER BY TABLE_NAME"
        )],
        DbEngine::BigQuery => {
            let cat = catalog
                .filter(|c| !c.is_empty())
                .map(|c| format!("{}.", engine.quote_ident(c)))
                .unwrap_or_default();
            vec![format!(
                "SELECT dataset_id AS table_schema, table_id AS table_name, \
                 CASE WHEN type = 2 THEN 'view' ELSE 'table' END AS table_kind, \
                 CASE WHEN type = 2 THEN NULL ELSE row_count END AS row_count, \
                 CASE WHEN type = 2 THEN NULL ELSE size_bytes END AS size_bytes, \
                 CAST(TIMESTAMP_MILLIS(last_modified_time) AS STRING) AS last_changed \
                 FROM {cat}{}.__TABLES__ ORDER BY table_id",
                engine.quote_ident(schema)
            )]
        }
        DbEngine::ClickHouse => vec![format!(
            "SELECT database AS table_schema, name AS table_name, \
             if(engine IN ('View', 'MaterializedView', 'LiveView', 'WindowView'), \
             'view', 'table') AS table_kind, \
             total_rows AS row_count, total_bytes AS size_bytes, \
             toString(metadata_modification_time) AS last_changed \
             FROM system.tables WHERE database = {s} AND NOT is_temporary ORDER BY name"
        )],
        DbEngine::Exasol => vec![
            format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, 'table' AS TABLE_KIND, \
                 TABLE_ROW_COUNT AS ROW_COUNT FROM SYS.EXA_ALL_TABLES WHERE TABLE_SCHEMA = {s}"
            ),
            format!(
                "SELECT VIEW_SCHEMA AS TABLE_SCHEMA, VIEW_NAME AS TABLE_NAME, \
                 'view' AS TABLE_KIND FROM SYS.EXA_ALL_VIEWS WHERE VIEW_SCHEMA = {s}"
            ),
            format!(
                "SELECT ROOT_NAME AS TABLE_SCHEMA, OBJECT_NAME AS TABLE_NAME, \
                 RAW_OBJECT_SIZE AS SIZE_BYTES FROM SYS.EXA_ALL_OBJECT_SIZES \
                 WHERE ROOT_NAME = {s} AND OBJECT_TYPE = 'TABLE'"
            ),
            format!(
                "SELECT ROOT_NAME AS TABLE_SCHEMA, OBJECT_NAME AS TABLE_NAME, \
                 TO_CHAR(LAST_COMMIT, 'YYYY-MM-DD HH24:MI:SS') AS LAST_CHANGED \
                 FROM SYS.EXA_ALL_OBJECTS \
                 WHERE ROOT_NAME = {s} AND OBJECT_TYPE IN ('TABLE', 'VIEW')"
            ),
        ],
        DbEngine::Hana => vec![
            format!(
                "SELECT SCHEMA_NAME AS TABLE_SCHEMA, TABLE_NAME, 'table' AS TABLE_KIND \
                 FROM SYS.TABLES WHERE SCHEMA_NAME = {s}"
            ),
            format!(
                "SELECT SCHEMA_NAME AS TABLE_SCHEMA, TABLE_NAME, RECORD_COUNT AS ROW_COUNT, \
                 TABLE_SIZE AS SIZE_BYTES FROM SYS.M_TABLES WHERE SCHEMA_NAME = {s}"
            ),
            format!(
                "SELECT SCHEMA_NAME AS TABLE_SCHEMA, VIEW_NAME AS TABLE_NAME, \
                 'view' AS TABLE_KIND FROM SYS.VIEWS WHERE SCHEMA_NAME = {s}"
            ),
        ],
        DbEngine::DuckDb => vec![
            format!(
                "SELECT schema_name AS table_schema, table_name, 'table' AS table_kind, \
                 estimated_size AS row_count FROM duckdb_tables() \
                 WHERE database_name = current_database() AND schema_name = {s} \
                 AND NOT internal ORDER BY table_name"
            ),
            format!(
                "SELECT schema_name AS table_schema, view_name AS table_name, \
                 'view' AS table_kind FROM duckdb_views() \
                 WHERE database_name = current_database() AND schema_name = {s} \
                 AND NOT internal ORDER BY view_name"
            ),
        ],
        DbEngine::Sqlite => vec![format!(
            "SELECT {s} AS table_schema, name AS table_name, \
             CASE WHEN type = 'view' THEN 'view' ELSE 'table' END AS table_kind \
             FROM {}.sqlite_master WHERE type IN ('table', 'view') \
             AND name NOT GLOB 'sqlite_*' ORDER BY name",
            engine.quote_ident(schema)
        )],
        // Names and kinds only: their figures need a statement per table
        // (Trino's SHOW STATS, Databricks' DESCRIBE DETAIL), which the
        // overview leaves out. CockroachDB keeps no figure an ordinary
        // session may read.
        DbEngine::Trino | DbEngine::Databricks | DbEngine::Athena | DbEngine::CockroachDb => {
            vec![format!(
                "SELECT table_schema, table_name, \
                 CASE WHEN table_type LIKE '%VIEW' THEN 'view' ELSE 'table' END AS table_kind \
                 FROM {p}information_schema.tables WHERE table_schema = {s} \
                 ORDER BY table_name"
            )]
        }
        DbEngine::Cassandra
        | DbEngine::MongoDb
        | DbEngine::Elasticsearch
        | DbEngine::OpenSearch
        | DbEngine::DynamoDb
        | DbEngine::CosmosDb
        | DbEngine::Firestore => Vec::new(),
    }
}

/// One row of an answer before it is merged: any figure, the kind included,
/// may be missing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FactRow {
    pub(crate) schema: String,
    pub(crate) table: String,
    pub(crate) kind: Option<TableKind>,
    pub(crate) rows: Option<u64>,
    pub(crate) size_bytes: Option<u64>,
    pub(crate) last_changed: Option<String>,
}

fn text(t: &DataTable, r: usize, c: usize) -> Option<String> {
    match t.get(r, c) {
        None | Some(CellValue::Null) => None,
        Some(_) => Some(cell_text(t, r, c)).filter(|s| !s.is_empty()),
    }
}

/// A count or a size: negative (Postgres' "never analysed" -1) reads as none.
fn count(t: &DataTable, r: usize, c: usize) -> Option<u64> {
    text(t, r, c)?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n.round() as u64)
}

pub(crate) fn read_rows(t: &DataTable, schema: &str) -> anyhow::Result<Vec<FactRow>> {
    // Exasol names no columns when there are no rows (a schema without views).
    if t.row_count() == 0 {
        return Ok(Vec::new());
    }
    let Some(name) = col_index(t, "table_name") else {
        anyhow::bail!("the catalogue answer has no table_name column");
    };
    let sc = col_index(t, "table_schema");
    let kind = col_index(t, "table_kind");
    let rows = col_index(t, "row_count");
    let size = col_index(t, "size_bytes");
    let last = col_index(t, "last_changed");
    Ok((0..t.row_count())
        .map(|r| FactRow {
            schema: sc
                .and_then(|i| text(t, r, i))
                .unwrap_or_else(|| schema.to_string()),
            table: cell_text(t, r, name),
            kind: kind
                .and_then(|i| text(t, r, i))
                .map(|s| TableKind::from_text(&s)),
            rows: rows.and_then(|i| count(t, r, i)),
            size_bytes: size.and_then(|i| count(t, r, i)),
            last_changed: last.and_then(|i| text(t, r, i)),
        })
        .collect())
}

/// Add `rows` to `into`; a table already there keeps its figures and takes
/// the ones it lacked.
pub(crate) fn merge(into: &mut Vec<TableFacts>, rows: Vec<FactRow>) {
    let mut at: HashMap<String, usize> = into
        .iter()
        .enumerate()
        .map(|(i, t)| (t.table.clone(), i))
        .collect();
    for f in rows {
        match at.get(&f.table) {
            Some(&i) => {
                let t = &mut into[i];
                if let Some(k) = f.kind {
                    t.kind = k;
                }
                t.rows = t.rows.or(f.rows);
                t.size_bytes = t.size_bytes.or(f.size_bytes);
                t.last_changed = t.last_changed.take().or(f.last_changed);
            }
            None => {
                at.insert(f.table.clone(), into.len());
                into.push(TableFacts {
                    schema: f.schema,
                    table: f.table,
                    kind: f.kind.unwrap_or(TableKind::Table),
                    rows: f.rows,
                    size_bytes: f.size_bytes,
                    last_changed: f.last_changed,
                });
            }
        }
    }
}

/// The default [`DbConnector::table_facts`]: the statements of
/// [`facts_sql`], merged. A statement that fails keeps what the earlier ones
/// gave and names the error; if nothing was read, the names come from
/// `list_tables`. An engine with no statement gives names only, which is no
/// failure.
pub fn sql_table_facts<C: DbConnector + ?Sized>(
    c: &mut C,
    catalog: Option<&str>,
    schema: &str,
) -> anyhow::Result<SchemaFacts> {
    let stmts = facts_sql(c.engine(), catalog, schema);
    let cap = crate::formats::initial_load_rows();
    let mut out = SchemaFacts::default();
    let mut error = None;
    for sql in &stmts {
        let read = c.query(sql).and_then(|t| {
            out.cut |= t.row_count() >= cap;
            read_rows(&t, schema)
        });
        match read {
            Ok(rows) => merge(&mut out.tables, rows),
            Err(e) => {
                error = Some(format!("{e:#}"));
                break;
            }
        }
    }
    if stmts.is_empty() || (out.tables.is_empty() && error.is_some()) {
        out.tables = c
            .list_tables(catalog, schema)?
            .into_iter()
            .map(|t| TableFacts::named(schema, t))
            .collect();
    }
    out.names_only = error;
    Ok(out)
}

/// The Tables tab's columns, in order.
pub const TABLE_COLUMNS: [(&str, &str); 10] = [
    ("connection", "Utf8"),
    ("catalog", "Utf8"),
    ("schema", "Utf8"),
    ("table", "Utf8"),
    ("kind", "Utf8"),
    ("rows", "Int64"),
    ("rows_exact", "Boolean"),
    ("size_bytes", "Int64"),
    ("columns", "Int64"),
    ("last_changed", "Utf8"),
];

/// The Columns tab's columns, in order.
pub const COLUMN_COLUMNS: [(&str, &str); 8] = [
    ("connection", "Utf8"),
    ("catalog", "Utf8"),
    ("schema", "Utf8"),
    ("table", "Utf8"),
    ("column", "Utf8"),
    ("position", "Int64"),
    ("type", "Utf8"),
    ("nullable", "Boolean"),
];

/// A finished Database overview: the two result tables, what happened at
/// each place, and whether some answer stopped at the row cap.
pub struct Overview {
    pub tables: DataTable,
    pub columns: DataTable,
    pub outcomes: Vec<Outcome>,
    pub cut: bool,
}

impl Overview {
    /// Every place not read in full, then the cap note when an answer was cut.
    pub fn problems(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.outcomes.iter().filter_map(Outcome::line).collect();
        if self.cut {
            lines.push(t("db_overview.cut"));
        }
        lines
    }
}

pub(crate) fn text_cell(s: &str) -> CellValue {
    CellValue::String(s.to_string())
}

fn count_cell(n: Option<u64>) -> CellValue {
    n.map_or(CellValue::Null, |n| {
        CellValue::Int(i64::try_from(n).unwrap_or(i64::MAX))
    })
}

pub(crate) fn table_of(columns: &[(&str, &str)], rows: Vec<Vec<CellValue>>) -> DataTable {
    DataTable {
        columns: columns
            .iter()
            .map(|(name, ty)| ColumnInfo {
                name: name.to_string(),
                data_type: ty.to_string(),
            })
            .collect(),
        rows,
        ..DataTable::empty()
    }
}

/// Read every planned schema: [`DbConnector::table_facts`] and the column
/// listing, two catalogue reads, no table data. A schema whose figures or
/// columns could not be read is `Partly`, with the reason.
pub fn run(
    plan: &RunPlan,
    connect: &dyn Fn(&DbConnection) -> anyhow::Result<Box<dyn DbConnector>>,
    progress: &dyn Fn(usize, usize, &str),
    cancel: &AtomicBool,
    slot: &CancelSlot,
) -> Overview {
    let cap = crate::formats::initial_load_rows();
    let mut tables: Vec<Vec<CellValue>> = Vec::new();
    let mut columns: Vec<Vec<CellValue>> = Vec::new();
    let mut cut = false;
    let outcomes = each_schema(
        plan,
        connect,
        progress,
        &stop_on(cancel),
        slot,
        &mut |c: &mut dyn DbConnector, db: &PlannedDb, s: &PlannedSchema| {
            let catalog = s.catalog.as_deref();
            let facts = c.table_facts(catalog, &s.schema)?;
            let mut notes = Vec::new();
            if let Some(e) = &facts.names_only {
                notes.push(t("db_overview.names_only").replace("{error}", e));
            }
            let described = match scan_described(c, catalog, std::slice::from_ref(&s.schema), None)
            {
                Ok(cols) => cols,
                Err(e) => {
                    notes.push(t("db_overview.no_columns").replace("{error}", &format!("{e:#}")));
                    Vec::new()
                }
            };
            // ponytail: a column listing is one or two statements, so its
            // total stands in for "an answer reached the cap".
            cut |= facts.cut || described.len() >= cap;
            let exact = crate::db::pushdown::row_estimate::exact_metadata(db.conn.engine);
            let place = |rest: Vec<CellValue>| {
                let mut row = vec![
                    text_cell(&db.conn.name),
                    catalog.map_or(CellValue::Null, text_cell),
                ];
                row.extend(rest);
                row
            };
            let mut per_table: HashMap<&str, i64> = HashMap::new();
            for col in &described {
                *per_table.entry(col.table.as_str()).or_default() += 1;
            }
            for f in &facts.tables {
                tables.push(place(vec![
                    text_cell(&f.schema),
                    text_cell(&f.table),
                    text_cell(f.kind.word()),
                    count_cell(f.rows),
                    f.rows.map_or(CellValue::Null, |_| CellValue::Bool(exact)),
                    count_cell(f.size_bytes),
                    per_table
                        .get(f.table.as_str())
                        .map_or(CellValue::Null, |n| CellValue::Int(*n)),
                    f.last_changed
                        .clone()
                        .map_or(CellValue::Null, CellValue::String),
                ]));
            }
            let mut position: HashMap<&str, i64> = HashMap::new();
            for col in &described {
                let p = position.entry(col.table.as_str()).or_default();
                *p += 1;
                columns.push(place(vec![
                    text_cell(&col.schema),
                    text_cell(&col.table),
                    text_cell(&col.column),
                    CellValue::Int(*p),
                    text_cell(&col.type_name),
                    col.nullable.map_or(CellValue::Null, CellValue::Bool),
                ]));
            }
            Ok((!notes.is_empty()).then(|| notes.join(" ")))
        },
    );
    Overview {
        tables: table_of(&TABLE_COLUMNS, tables),
        columns: table_of(&COLUMN_COLUMNS, columns),
        outcomes,
        cut,
    }
}

#[cfg(test)]
#[path = "overview_tests.rs"]
mod tests;
