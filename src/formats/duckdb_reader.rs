use crate::sql::quote_ident;
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use duckdb::{Connection, types::ValueRef};

use crate::data::{CellValue, ColumnInfo, DataTable, DbRowMeta, is_variant_type};

use super::{FormatReader, TableInfo};

pub struct DuckDbReader;

const ROW_ID_COL: &str = "__octa_row_id";

/// The name a table's column goes by while DuckDB's own `rowid` is needed: a
/// column called that hides it, and its values say nothing about which row
/// they are in.
fn beside_rowid(name: &str) -> &str {
    if name.eq_ignore_ascii_case("rowid") {
        "__octa_user_rowid"
    } else {
        name
    }
}

fn hides_rowid(column: &ColumnInfo) -> bool {
    beside_rowid(&column.name) != column.name
}

impl FormatReader for DuckDbReader {
    fn name(&self) -> &str {
        "DuckDB"
    }

    fn extensions(&self) -> &[&str] {
        &["duckdb", "ddb"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let tables = list_user_tables(path)?;
        let first = tables
            .first()
            .ok_or_else(|| anyhow!("No tables found in DuckDB database"))?;
        self.read_table(path, &first.qualified_name())
    }

    fn keeps_time_zones(&self) -> bool {
        true
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        self.write_file_schema_aware(path, table, false, &Default::default())
    }

    fn write_file_schema_aware(
        &self,
        path: &Path,
        table: &DataTable,
        allow_schema_changes: bool,
        opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<()> {
        self.write_file_retagged(path, table, allow_schema_changes, opts)
            .map(|_| ())
    }

    fn writes_in_place(&self) -> bool {
        true
    }

    fn write_file_retagged(
        &self,
        path: &Path,
        table: &DataTable,
        allow_schema_changes: bool,
        _opts: &crate::formats::write_options::WriteOptions,
    ) -> Result<Option<Vec<Option<i64>>>> {
        let meta = table
            .db_meta
            .as_ref()
            .ok_or_else(|| anyhow!("DuckDB write requires a table loaded from a database"))?;
        meta.refuse_view()?;
        table.refuse_variant_changes(&[])?;

        let mut conn = Connection::open(path)
            .with_context(|| format!("opening DuckDB at {}", path.display()))?;
        let schema = meta.schema.as_deref().unwrap_or("main");
        ensure_row_id_column(&mut conn, schema, &meta.table_name)?;

        // Detect schema changes against the LIVE DB columns (not the in-memory
        // baseline), excluding the synthetic id column.
        let db_cols: Vec<ColumnInfo> = read_table_columns(&conn, schema, &meta.table_name)?
            .into_iter()
            .filter(|c| c.name != ROW_ID_COL)
            .collect();
        let schema_changed = db_cols.len() != table.columns.len()
            || db_cols
                .iter()
                .zip(table.columns.iter())
                .any(|(a, b)| a.name != b.name || !same_column_type(&a.data_type, &b.data_type));

        let table_name = qualified_quote(schema, &meta.table_name);
        let col_idents: Vec<String> = table.columns.iter().map(|c| quote_ident(&c.name)).collect();
        // Every column but the `VARIANT` ones, whose values stay as they are.
        let written: Vec<usize> = (0..table.columns.len())
            .filter(|&c| !table.column_is_locked(c))
            .collect();

        let tx = conn.transaction()?;

        if schema_changed {
            if !allow_schema_changes {
                bail!(
                    "Schema changes (add / remove / rename / retype columns) are turned off. \
                     Switch off \"Refuse column changes in database files\" in Settings > Databases to allow them. Save aborted."
                );
            }
            reconcile_duckdb_schema(&tx, &table_name, &db_cols, &table.columns)?;
        }

        // DELETE rows whose tag is no longer present.
        let live_tags: std::collections::HashSet<i64> = meta
            .row_tags
            .iter()
            .filter_map(|t| t.as_ref().copied())
            .collect();
        for tag in meta.original.keys() {
            if !live_tags.contains(tag) {
                tx.execute(
                    &format!("DELETE FROM {table_name} WHERE {ROW_ID_COL} = ?"),
                    [tag],
                )?;
            }
        }

        // INSERT / UPDATE per current row. The cells of a zoned column hold
        // the session's wall clock (that is what the reader wrote), so the
        // writer has to hand the instant back rather than the clock reading.
        let write_zones = column_zones(&table.columns);
        let next_id: i64 = tx
            .query_row(
                &format!("SELECT COALESCE(MAX({ROW_ID_COL}), 0) + 1 FROM {table_name}"),
                [],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let mut next_id = next_id;

        // `new_tags` collects the identity each row has in the file once this
        // transaction commits, so the caller can re-tag `db_meta` and a second
        // save does not INSERT this session's new rows all over again.
        let mut new_tags: Vec<Option<i64>> = Vec::with_capacity(meta.row_tags.len());
        for (row_idx, tag) in meta.row_tags.iter().enumerate() {
            let row_vals: Vec<CellValue> = (0..table.columns.len())
                .map(|c| table.get(row_idx, c).cloned().unwrap_or(CellValue::Null))
                .collect();
            match tag {
                None => {
                    let names: Vec<&str> = written
                        .iter()
                        .map(|&c| col_idents[c].as_str())
                        .chain([ROW_ID_COL])
                        .collect();
                    let sql = format!(
                        "INSERT INTO {table_name} ({}) VALUES ({})",
                        names.join(", "),
                        vec!["?"; names.len()].join(", ")
                    );
                    let mut params: Vec<duckdb::types::Value> = written
                        .iter()
                        .map(|&c| cell_to_duckdb_value_tz(&row_vals[c], write_zones[c].as_deref()))
                        .collect();
                    params.push(duckdb::types::Value::BigInt(next_id));
                    new_tags.push(Some(next_id));
                    next_id += 1;
                    tx.execute(&sql, duckdb::params_from_iter(params))?;
                }
                Some(tag) => {
                    new_tags.push(Some(*tag));
                    let original = meta.original.get(tag);
                    // After a schema change the added / retyped columns must be
                    // written even for rows whose cells "match" the stale
                    // baseline, so the unchanged short-circuit is gated on it.
                    let unchanged =
                        !schema_changed && original.map(|orig| orig == &row_vals).unwrap_or(false);
                    if unchanged {
                        continue;
                    }
                    // Only the cells that differ from the baseline are set, so
                    // an untouched cell is never re-encoded (a `1 day` interval
                    // read as 24 h would come back as `24:00:00`). After a
                    // schema change the whole row is written: the added /
                    // retyped columns must be filled even where the cells
                    // "match" the stale baseline.
                    let changed: Vec<usize> = match original {
                        Some(orig) if !schema_changed && orig.len() == row_vals.len() => written
                            .iter()
                            .copied()
                            .filter(|&c| row_vals[c] != orig[c])
                            .collect(),
                        _ => written.clone(),
                    };
                    if changed.is_empty() {
                        continue;
                    }
                    let assignments: Vec<String> = changed
                        .iter()
                        .map(|&c| format!("{} = ?", col_idents[c]))
                        .collect();
                    let sql = format!(
                        "UPDATE {table_name} SET {} WHERE {ROW_ID_COL} = ?",
                        assignments.join(", ")
                    );
                    let mut params: Vec<duckdb::types::Value> = changed
                        .iter()
                        .map(|&c| cell_to_duckdb_value_tz(&row_vals[c], write_zones[c].as_deref()))
                        .collect();
                    params.push(duckdb::types::Value::BigInt(*tag));
                    let rows = tx.execute(&sql, duckdb::params_from_iter(params))?;
                    super::refuse_unless_one_row(rows, table.row_offset + row_idx)?;
                }
            }
        }

        tx.commit()?;
        Ok(Some(new_tags))
    }

    fn list_tables(&self, path: &Path) -> Result<Option<Vec<TableInfo>>> {
        Ok(Some(list_user_tables(path)?))
    }

    fn list_views(&self, path: &Path) -> Result<Vec<TableInfo>> {
        let conn = open_existing(path)?;
        let mut stmt = conn.prepare(&format!(
            "SELECT schema_name, view_name FROM {USER_VIEWS} \
             ORDER BY (schema_name = 'main') DESC, schema_name, view_name"
        ))?;
        let names: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(names
            .into_iter()
            .map(|(schema, name)| TableInfo {
                columns: read_table_columns(&conn, &schema, &name).unwrap_or_default(),
                name,
                schema: Some(schema),
                // Counting would run the view's query.
                row_count: None,
            })
            .collect())
    }

    fn read_table(&self, path: &Path, table: &str) -> Result<DataTable> {
        // Accept either a bare table name (defaults to `main`) or the
        // `schema.table` of `TableInfo::qualified_name`. Either part may hold
        // a dot itself (`main."sales.2026"`, `"eu.west".orders`), so the text
        // alone cannot say where to split: the catalog can. The whole name in
        // `main` wins, else the schema/table pair the text spells; a name the
        // catalog does not know splits on the first `.` and fails below with
        // DuckDB's own message.
        let conn = open_existing(path)?;
        let found = table
            .contains('.')
            .then(|| {
                conn.query_row(
                    "SELECT table_schema, table_name FROM information_schema.tables \
                     WHERE (table_schema = 'main' AND table_name = $1) \
                        OR table_schema || '.' || table_name = $1 \
                     ORDER BY table_schema = 'main' AND table_name = $1 DESC LIMIT 1",
                    [table],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .ok()
            })
            .flatten();
        let (schema_str, table_name) = match (found, table.split_once('.')) {
            (Some((s, t)), _) => (s, t),
            (None, Some((s, t))) => (s.to_string(), t.to_string()),
            (None, None) => ("main".to_string(), table.to_string()),
        };
        let schema_owned = (schema_str != "main").then(|| schema_str.clone());
        let schema_str = schema_str.as_str();

        // Reading must NEVER mutate the file: the synthetic id column is only
        // materialised on save (`ensure_row_id_column` in the write path).
        // Until then DuckDB's implicit `rowid` provides the row tags; the
        // save-time backfill assigns `__octa_row_id = rowid`, so tags
        // collected here still address the same rows (under the same
        // file-unchanged-between-load-and-save assumption diff-saves already
        // make). Files that were saved before keep using their id column.
        let has_row_id = has_row_id_column(&conn, schema_str, &table_name)?;
        let is_view: bool = conn.query_row(
            &format!("SELECT count(*) > 0 FROM {USER_VIEWS} AND schema_name = ? AND view_name = ?"),
            [schema_str, &table_name],
            |r| r.get(0),
        )?;

        let mut columns = read_table_columns(&conn, schema_str, &table_name)?;
        let table_q = qualified_quote(schema_str, &table_name);
        let from = if columns.iter().any(hides_rowid) {
            let names: Vec<String> = columns
                .iter()
                .map(|c| quote_ident(beside_rowid(&c.name)))
                .collect();
            format!("{table_q} AS octa_table({})", names.join(", "))
        } else {
            table_q.clone()
        };
        columns.retain(|c| c.name != ROW_ID_COL);
        if columns.is_empty() {
            bail!("Table '{table}' has no columns");
        }

        let types = raw_types(&conn, schema_str, &table_name)?;
        let select_cols = columns
            .iter()
            .map(|c| {
                let ty = types.get(&c.name).map_or("", String::as_str);
                select_item(beside_rowid(&c.name), ty)
            })
            .collect::<Vec<_>>()
            .join(", ");
        // A view has no rows of its own: its tags count them, in the order its
        // query gives.
        let order = if is_view { "" } else { " ORDER BY 1" };
        let tag_col = if is_view {
            "0".to_string()
        } else if has_row_id {
            format!(
                "COALESCE({ROW_ID_COL}, {})",
                missing_id_sql(&conn, &table_q)?
            )
        } else {
            "rowid".to_string()
        };
        let sql = format!("SELECT {tag_col}, {select_cols} FROM {from}{order}");
        let mut stmt = conn.prepare(&sql)?;
        let col_count = columns.len();

        let mut rows: Vec<Vec<CellValue>> = Vec::new();
        let mut row_tags: Vec<Option<i64>> = Vec::new();
        let mut original: HashMap<i64, Vec<CellValue>> = HashMap::new();

        let zones = column_zones(&columns);
        let mut q = stmt.query([])?;
        while let Some(r) = q.next()? {
            let tag: i64 = if is_view {
                rows.len() as i64
            } else {
                r.get(0)?
            };
            let mut row: Vec<CellValue> = Vec::with_capacity(col_count);
            for (i, tz) in zones.iter().enumerate() {
                let v = duckdb_value_to_cell_tz(r.get_ref(i + 1)?, tz.as_deref());
                row.push(v);
            }
            rows.push(row);
            row_tags.push(Some(tag));
        }

        // A month interval is text, so its column turns to text as a whole;
        // `original` is taken afterwards so the diff save sees the same cells.
        let mut settled = DataTable {
            columns,
            rows,
            ..DataTable::empty()
        };
        crate::data::times::settle_interval_columns(&mut settled);
        let DataTable { columns, rows, .. } = settled;
        for (tag, row) in row_tags.iter().flatten().zip(&rows) {
            original.insert(*tag, row.clone());
        }

        let original_columns: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();

        Ok(DataTable {
            columns,
            rows,
            source_path: Some(path.to_string_lossy().to_string()),
            format_name: Some("DuckDB".to_string()),
            db_meta: Some(DbRowMeta {
                table_name: table_name.clone(),
                schema: schema_owned,
                row_tags,
                original,
                original_columns,
                is_view,
            }),
            ..DataTable::empty()
        })
    }
}

/// The views the user made, as the start of a query on them.
const USER_VIEWS: &str = "duckdb_views() WHERE NOT internal AND database_name = current_database()";

/// The database at `path`, which must exist: `Connection::open` creates a
/// missing file, so a read of a mistyped name left an empty database behind.
fn open_existing(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        bail!("{} does not exist", path.display());
    }
    Connection::open(path).with_context(|| format!("opening DuckDB at {}", path.display()))
}

fn list_user_tables(path: &Path) -> Result<Vec<TableInfo>> {
    let conn = open_existing(path)?;
    // Enumerate every user schema, not just `main`. System schemas
    // (`information_schema`, `pg_catalog`) are excluded explicitly; the
    // bundled DuckDB build also ships a `temp` schema for the connection's
    // session-scoped tables which we hide for the same reason.
    let mut stmt = conn.prepare(
        "SELECT table_schema, table_name FROM information_schema.tables \
         WHERE table_type = 'BASE TABLE' \
           AND table_schema NOT IN ('information_schema', 'pg_catalog', 'temp') \
         ORDER BY (table_schema = 'main') DESC, table_schema, table_name",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (schema, name) in rows {
        let columns = read_table_columns(&conn, &schema, &name)
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.name != ROW_ID_COL)
            .collect();
        let row_count: Option<usize> = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {}", qualified_quote(&schema, &name)),
                [],
                |r| r.get::<_, i64>(0),
            )
            .ok()
            .map(|n| n as usize);
        out.push(TableInfo {
            name,
            schema: Some(schema),
            columns,
            row_count,
        });
    }
    Ok(out)
}

/// DuckDB's own type name of each of the table's columns.
fn raw_types(conn: &Connection, schema: &str, table: &str) -> Result<HashMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT column_name, data_type FROM information_schema.columns \
         WHERE table_schema = ? AND table_name = ?",
    )?;
    let types = stmt
        .query_map([schema, table], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(types)
}

/// Whether the driver cannot hand over a value of DuckDB's type `ty` as what it is:
/// it panics on a nanosecond time, refuses a `VARIANT`, drops the offset of a
/// `TIMETZ` and gives the stored bytes of a `BIT` or a `BIGNUM`, also inside a list
/// or struct. All are read as DuckDB's own text.
pub(crate) fn reads_as_text(ty: &str) -> bool {
    ty.eq_ignore_ascii_case("TIME_NS")
        || is_variant_type(ty)
        || ["BIT", "BIGNUM", "TIME WITH TIME ZONE"]
            .iter()
            .any(|name| crate::data::names_duckdb_type(ty, name))
}

/// Column `name` of DuckDB's type `ty` as a `SELECT` lists it, see [`reads_as_text`].
pub(crate) fn select_item(name: &str, ty: &str) -> String {
    let name = quote_ident(name);
    if reads_as_text(ty) {
        format!("CAST({name} AS VARCHAR) AS {name}")
    } else {
        name
    }
}

/// Whether the file's column type and the in-memory one count as the same.
/// One exception: a file `INTERVAL` (read as `Duration`) held in memory as
/// text is the reader's own `settle_interval_columns` (a month interval
/// cannot be a Duration), not a retype by the user. Without this every save
/// of such a table dropped the column and re-added it as VARCHAR, or was
/// refused under write protection.
fn same_column_type(live: &str, memory: &str) -> bool {
    live == memory
        || (crate::data::times::TimeKind::of_type(live)
            == Some(crate::data::times::TimeKind::Duration)
            && matches!(memory, "Utf8" | "LargeUtf8" | "String"))
}

fn read_table_columns(conn: &Connection, schema: &str, table: &str) -> Result<Vec<ColumnInfo>> {
    let session_tz = duckdb_session_timezone(conn);
    let mut stmt = conn.prepare(
        "SELECT column_name, data_type FROM information_schema.columns \
         WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position",
    )?;
    let cols = stmt
        .query_map([schema, table], |r| {
            let name: String = r.get(0)?;
            let ty: String = r.get(1)?;
            Ok(ColumnInfo {
                name,
                data_type: duckdb_type_to_arrow(&ty, session_tz.as_deref()),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

/// Whether the table already carries the synthetic id column (i.e. it was
/// diff-saved by Octa before).
fn has_row_id_column(conn: &Connection, schema: &str, table: &str) -> Result<bool> {
    let exists: Option<String> = conn
        .query_row(
            "SELECT column_name FROM information_schema.columns \
             WHERE table_schema = ? AND table_name = ? AND column_name = ?",
            [schema, table, ROW_ID_COL],
            |r| r.get(0),
        )
        .ok();
    Ok(exists.is_some())
}

/// Add a stable per-row id column if missing (SAVE time only - reading never
/// mutates the file). Existing rows are backfilled with their current
/// `rowid`, which is exactly what the read path used as row tags, so the
/// in-memory diff still addresses the right rows. Subsequent INSERTs assign
/// `MAX+1`. This sidesteps the fact that DuckDB's rowid is not stable across
/// deletes. When the column exists, rows without an id get
/// [`missing_id_sql`]'s.
fn ensure_row_id_column(conn: &mut Connection, schema: &str, table: &str) -> Result<()> {
    let table_q = qualified_quote(schema, table);
    let has_ids = has_row_id_column(conn, schema, table)?;
    if has_ids
        && !conn.query_row(
            &format!("SELECT COUNT(*) > 0 FROM {table_q} WHERE {ROW_ID_COL} IS NULL"),
            [],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(());
    }
    // An UPDATE cannot name its columns anew, so a column that hides `rowid`
    // gives up its name for as long as this takes.
    let hides = read_table_columns(conn, schema, table)?
        .into_iter()
        .find(hides_rowid);
    let tx = conn.transaction()?;
    let rename = |from: &str, to: &str| {
        tx.execute(
            &format!(
                "ALTER TABLE {table_q} RENAME COLUMN {} TO {}",
                quote_ident(from),
                quote_ident(to)
            ),
            [],
        )
        .with_context(|| format!("setting the column '{from}' of '{table}' aside"))
    };
    if let Some(c) = &hides {
        rename(&c.name, beside_rowid(&c.name))?;
    }
    let ids = if has_ids {
        missing_id_sql(&tx, &table_q)?
    } else {
        tx.execute(
            &format!("ALTER TABLE {table_q} ADD COLUMN {ROW_ID_COL} BIGINT"),
            [],
        )?;
        // The current rowid: it must match the tags the read path collected
        // for this load, not an arbitrary row-number sequence.
        "rowid".to_string()
    };
    tx.execute(
        &format!("UPDATE {table_q} SET {ROW_ID_COL} = {ids} WHERE {ROW_ID_COL} IS NULL"),
        [],
    )?;
    if let Some(c) = &hides {
        rename(beside_rowid(&c.name), &c.name)?;
    }
    tx.commit()?;
    Ok(())
}

/// The id of a row that has none: rows another program appended after an
/// Octa save (it does not know the hidden column). A number past every id in
/// the table plus the row's `rowid`; the read tags such a row with it and the
/// save backfills exactly it, so the tags still address the same rows. Rows
/// appended between read and save do not move `MAX`, so it holds then too.
fn missing_id_sql(conn: &Connection, table_q: &str) -> Result<String> {
    let base: i64 = conn.query_row(
        &format!("SELECT COALESCE(MAX({ROW_ID_COL}), 0) + 1 FROM {table_q}"),
        [],
        |r| r.get(0),
    )?;
    Ok(format!("{base} + rowid"))
}

/// Inverse of [`duckdb_type_to_arrow`] for `ADD COLUMN`. Lossy but round-trips
/// the types our reader produces, so an unchanged column never looks "retyped".
fn arrow_to_duckdb_type(arrow: &str) -> String {
    if let Some(decimal) = crate::data::decimal::duckdb_type(arrow) {
        return decimal;
    }
    match crate::data::times::TimeKind::of_type(arrow) {
        Some(crate::data::times::TimeKind::Time) => return "TIME".to_string(),
        Some(crate::data::times::TimeKind::Duration) => return "INTERVAL".to_string(),
        None => {}
    }
    if arrow == "UInt64" {
        "UBIGINT"
    } else if arrow.starts_with("Int") || arrow.starts_with("UInt") {
        "BIGINT"
    } else if arrow.starts_with("Float") {
        "DOUBLE"
    } else if arrow == "Boolean" {
        "BOOLEAN"
    } else if arrow == "Binary" {
        "BLOB"
    } else if arrow == "Date32" || arrow == "Date64" {
        "DATE"
    } else if crate::data::timestamp_timezone(arrow).is_some() {
        // Written with its offset (`cell_to_duckdb_value_tz`), so the moment is
        // exact; DuckDB shows it on the clock of whoever opens the file.
        "TIMESTAMP WITH TIME ZONE"
    } else if crate::data::counts_nanoseconds(arrow) {
        "TIMESTAMP_NS"
    } else if arrow.starts_with("Timestamp") {
        "TIMESTAMP"
    } else {
        "VARCHAR"
    }
    .to_string()
}

/// The session timezone a DuckDB connection renders `TIMESTAMPTZ` in.
///
/// DuckDB stores a `TIMESTAMPTZ` as a UTC instant and picks the wall clock to
/// show it on from this setting, which defaults to the machine's zone. Octa
/// reads the raw instant, so it has to ask for the setting explicitly to show
/// the same clock the DuckDB CLI would. Asking is also the only reliable way:
/// the ICU extension applies the zone lazily, so DuckDB's *own* rendering of
/// the very first statement on a fresh connection can still come out in UTC.
///
/// `None` when the setting cannot be read, which leaves the column naive
/// rather than inventing a zone for it.
pub(crate) fn duckdb_session_timezone(conn: &Connection) -> Option<String> {
    conn.query_row("SELECT current_setting('TimeZone')", [], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .filter(|tz| !tz.trim().is_empty())
}

/// Make DuckDB apply its session timezone before anything reads a column type.
///
/// The ICU extension installs the zone lazily: on a connection nothing has
/// asked yet, the first statement reports a `TIMESTAMPTZ` column as
/// `Timestamp(us, "UTC")` and renders it in UTC, and every statement after
/// that reports the real zone. Reading the setting is what triggers it, so a
/// connection that will hand out column types asks once up front and the
/// answer stops depending on statement order.
pub(crate) fn warm_session_timezone(conn: &Connection) {
    let _ = duckdb_session_timezone(conn);
}

/// The timezone of each column, by index, read back out of the type strings.
/// `None` for every column that is not a zoned timestamp.
pub(crate) fn column_zones(columns: &[ColumnInfo]) -> Vec<Option<String>> {
    columns
        .iter()
        .map(|c| {
            crate::formats::parquet_reader::timestamp_tz_from_type_name(&c.data_type)
                .map(str::to_string)
        })
        .collect()
}

/// Whether DuckDB type `ty` holds more than one value.
pub(crate) fn is_nested(ty: &str) -> bool {
    let upper = ty.to_uppercase();
    upper.ends_with(']')
        || ["STRUCT(", "MAP(", "UNION("]
            .iter()
            .any(|start| upper.starts_with(start))
}

/// Map a DuckDB type name onto Octa's column-type vocabulary.
///
/// `session_tz` names the zone a `TIMESTAMP WITH TIME ZONE` column is shown
/// in; it goes into the type string so the header says which clock the values
/// are on, and so the reader and writer can both find it again.
pub(crate) fn duckdb_type_to_arrow(ty: &str, session_tz: Option<&str>) -> String {
    let upper = ty.to_uppercase();
    // Before the integer test: `INTERVAL` starts with `INT`. `TIME_NS` is text
    // on purpose: the driver cannot hand a nanosecond time over (it panics),
    // so `read_table` selects it as `CAST(.. AS VARCHAR)` and the writer binds
    // that text back, which DuckDB casts to the column's own precision.
    //
    // A nested type first of all: the word search below reads `INTEGER[]` as
    // `Int64` and `FLOAT[2]` as `Float64`, and every writer then drops the text
    // cells of a column it believes is a number, leaving NULL. It keeps DuckDB's
    // spelling, so a cell edit can cast back. An enum's labels are not its type.
    // A `VARIANT` keeps its name, by which `DataTable::column_is_locked` knows it.
    if is_nested(&upper) || upper == "VARIANT" {
        ty.to_string()
    } else if upper.starts_with("ENUM(") {
        "Utf8".into()
    } else if let Some(decimal) = crate::data::decimal::from_duckdb_type(&upper) {
        // Not `Float64`, which writers store as a double, losing every digit past
        // about 15. The cells already hold the exact text.
        decimal
    } else if upper == "TIME" {
        "Time64(µs)".into()
    } else if upper == "INTERVAL" {
        "Duration(µs)".into()
    } else if upper == "UBIGINT" {
        "UInt64".into()
    } else if upper.contains("HUGEINT") {
        // Not `Int64`: a value past it would be left out of a Parquet copy.
        "Decimal128(38, 0)".into()
    } else if upper.contains("BIGINT")
        || upper.contains("INTEGER")
        || upper.starts_with("INT")
        || upper.contains("SMALLINT")
        || upper.contains("TINYINT")
    {
        "Int64".into()
    } else if upper.contains("DOUBLE")
        || upper.contains("REAL")
        || upper.contains("FLOAT")
        || upper.contains("DECIMAL")
        || upper.contains("NUMERIC")
    {
        "Float64".into()
    } else if upper.contains("BOOL") {
        "Boolean".into()
    } else if upper.contains("BLOB") || upper.contains("BYTEA") {
        "Binary".into()
    } else if upper.contains("DATE") && !upper.contains("TIME") {
        "Date32".into()
    } else if upper.contains("TIMESTAMP") || upper.contains("DATETIME") {
        match session_tz.filter(|_| upper.contains("WITH TIME ZONE")) {
            Some(tz) => format!("Timestamp(Microsecond, Some({tz:?}))"),
            None if upper == "TIMESTAMP_NS" => "Timestamp(Nanosecond, None)".into(),
            None => "Timestamp(Microsecond, None)".into(),
        }
    } else {
        "Utf8".into()
    }
}

/// A whole number wider than an `Int` cell: the number while it fits, its digits as
/// text past that, as a Parquet `UInt64` is read.
fn whole_number<T: Copy + ToString + TryInto<i64>>(value: T) -> CellValue {
    value
        .try_into()
        .map_or_else(|_| CellValue::String(value.to_string()), CellValue::Int)
}

/// As [`duckdb_value_to_cell`], reading a timestamp on `tz`'s wall clock.
pub(crate) fn duckdb_value_to_cell_tz(v: ValueRef<'_>, tz: Option<&str>) -> CellValue {
    use duckdb::types::ValueRef as V;
    match v {
        V::Null => CellValue::Null,
        V::Boolean(b) => CellValue::Bool(b),
        V::TinyInt(i) => CellValue::Int(i as i64),
        V::SmallInt(i) => CellValue::Int(i as i64),
        V::Int(i) => CellValue::Int(i as i64),
        V::BigInt(i) => CellValue::Int(i),
        V::HugeInt(i) => whole_number(i),
        V::UHugeInt(i) => whole_number(i),
        V::UTinyInt(i) => CellValue::Int(i as i64),
        V::USmallInt(i) => CellValue::Int(i as i64),
        V::UInt(i) => CellValue::Int(i as i64),
        V::UBigInt(i) => whole_number(i),
        V::Float(f) => CellValue::Float(crate::data::f32_number(f)),
        V::Double(f) => CellValue::Float(f),
        // A number, read as a server's decimal is: `700` is the whole number,
        // `120.50` the float 120.5, only digits a float would round stay text.
        V::Decimal(d) => crate::data::decimal::server_decimal_cell(&d.to_string()),
        V::Timestamp(unit, ts) => duckdb_timestamp_to_cell_tz(unit, ts, tz),
        V::Text(t) => match std::str::from_utf8(t) {
            Ok(s) => CellValue::String(s.to_string()),
            Err(_) => CellValue::Binary(t.to_vec()),
        },
        V::Blob(b) => CellValue::Binary(b.to_vec()),
        V::Date32(d) => duckdb_date32_to_cell(d),
        V::Time64(unit, t) => duckdb_time_to_cell(unit, t),
        V::Interval {
            months,
            days,
            nanos,
        } => interval_to_cell(months, days, nanos),
        // The driver's enum is `non_exhaustive`, so a catch-all has to stay. Only
        // a variant it adds in future can still reach the debug text.
        other => CellValue::String(
            super::duckdb_nested::nested_text(&other).unwrap_or_else(|| format!("{other:?}")),
        ),
    }
}

/// Split a DuckDB temporal count expressed in `unit` into whole seconds plus
/// sub-second nanoseconds. Euclidean div/rem keep pre-1970 (negative) values
/// on the correct second.
fn duckdb_unit_to_secs_nanos(unit: duckdb::types::TimeUnit, value: i64) -> (i64, u32) {
    use duckdb::types::TimeUnit;
    let (secs, nanos) = match unit {
        TimeUnit::Second => (value, 0),
        TimeUnit::Millisecond => (value.div_euclid(1_000), value.rem_euclid(1_000) * 1_000_000),
        TimeUnit::Microsecond => (
            value.div_euclid(1_000_000),
            value.rem_euclid(1_000_000) * 1_000,
        ),
        TimeUnit::Nanosecond => (
            value.div_euclid(1_000_000_000),
            value.rem_euclid(1_000_000_000),
        ),
    };
    (secs, nanos as u32)
}

/// Format a DuckDB `DATE` (days since the Unix epoch) as `YYYY-MM-DD`.
pub(crate) fn duckdb_date32_to_cell(d: i32) -> CellValue {
    match chrono::DateTime::from_timestamp(d as i64 * 86_400, 0) {
        Some(dt) => CellValue::Date(dt.naive_utc().format("%Y-%m-%d").to_string()),
        None => CellValue::String(d.to_string()),
    }
}

/// Format a DuckDB `TIMESTAMP` (a count since the Unix epoch in `unit`) as a
/// canonical datetime string, matching the Parquet / Avro / ORC readers, read on
/// `tz`'s wall clock. Falls back to the raw number on out-of-range values.
///
/// A `TIMESTAMPTZ` is a UTC instant; showing it in UTC while the connection
/// renders it in `Europe/Berlin` puts Octa two hours away from what every
/// other DuckDB client shows for the same row. `None` keeps the value exactly
/// as stored, which is right for a plain `TIMESTAMP`.
pub(crate) fn duckdb_timestamp_to_cell_tz(
    unit: duckdb::types::TimeUnit,
    ts: i64,
    tz: Option<&str>,
) -> CellValue {
    let (secs, nanos) = duckdb_unit_to_secs_nanos(unit, ts);
    match crate::formats::parquet_reader::arrow_instant_to_local(
        secs,
        nanos,
        tz,
        "%Y-%m-%d %H:%M:%S%.f",
    ) {
        Some(s) => CellValue::DateTime(s),
        None => CellValue::String(ts.to_string()),
    }
}

/// A DuckDB `TIME` (a count since midnight in `unit`) as a `Time` cell.
pub(crate) fn duckdb_time_to_cell(unit: duckdb::types::TimeUnit, t: i64) -> CellValue {
    let (secs, nanos) = duckdb_unit_to_secs_nanos(unit, t);
    match secs
        .checked_mul(crate::data::times::NANOS_PER_SEC)
        .and_then(|s| s.checked_add(i64::from(nanos)))
        .filter(|ns| (0..crate::data::times::NANOS_PER_DAY).contains(ns))
    {
        Some(ns) => CellValue::Time(ns),
        None => CellValue::String(t.to_string()),
    }
}

/// A DuckDB `INTERVAL`. A month part is a calendar amount (decision 7), so
/// that value keeps DuckDB's own text; the caller settles the column.
pub(crate) fn interval_to_cell(months: i32, days: i32, nanos: i64) -> CellValue {
    let ns = (months == 0)
        .then(|| i64::from(days).checked_mul(crate::data::times::NANOS_PER_DAY))
        .flatten()
        .and_then(|d| d.checked_add(nanos));
    match ns {
        Some(ns) => CellValue::Duration(ns),
        None => CellValue::String(interval_text(months, days, nanos)),
    }
}

/// The text DuckDB prints for an interval (`1 year 2 months 3 days 04:00:00`),
/// which it also reads back: years are months / 12, a unit is singular only
/// for 1 or -1, and the clock part appears only when non-zero.
fn interval_text(months: i32, days: i32, nanos: i64) -> String {
    let unit = |n: i64, one: &str| format!("{n} {one}{}", if n.abs() == 1 { "" } else { "s" });
    let mut parts = Vec::new();
    if months / 12 != 0 {
        parts.push(unit(i64::from(months / 12), "year"));
    }
    if months % 12 != 0 {
        parts.push(unit(i64::from(months % 12), "month"));
    }
    if days != 0 {
        parts.push(unit(i64::from(days), "day"));
    }
    if nanos != 0 {
        parts.push(crate::data::times::format_duration(
            nanos,
            crate::data::times::DurationStyle::Clock,
        ));
    }
    parts.join(" ")
}

/// Bind one cell, spelling a zoned datetime so its instant cannot move.
///
/// The reader shows a `TIMESTAMPTZ` on the session's clock, so the writer has
/// to convert back out of that zone. It then writes the offset explicitly
/// (`...+00:00`) rather than handing DuckDB a bare wall clock: a bare string
/// is parsed against the session timezone, and the ICU extension applies that
/// setting lazily, so the same edit could land on a different instant
/// depending on whether anything had warmed the connection up first.
fn cell_to_duckdb_value_tz(v: &CellValue, tz: Option<&str>) -> duckdb::types::Value {
    use duckdb::types::Value;
    match v {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Boolean(*b),
        CellValue::Int(n) => Value::BigInt(*n),
        CellValue::Float(f) => Value::Double(*f),
        CellValue::DateTime(s) => match instant_text(s, tz) {
            Some(utc) => Value::Text(utc),
            None => Value::Text(s.clone()),
        },
        CellValue::String(s) | CellValue::Date(s) | CellValue::Nested(s) => Value::Text(s.clone()),
        // The driver binds microseconds only; digits below that go as text,
        // which DuckDB casts to the column's own precision.
        CellValue::Time(ns) if ns % 1_000 != 0 => Value::Text(crate::data::times::format_time(*ns)),
        CellValue::Time(ns) => Value::Time64(duckdb::types::TimeUnit::Microsecond, ns / 1_000),
        CellValue::Duration(ns) => Value::Interval {
            months: 0,
            days: 0,
            nanos: *ns,
        },
        CellValue::Binary(b) => Value::Blob(b.clone()),
    }
}

/// Read a displayed datetime on `tz`'s clock, or by the offset it names
/// itself, and spell it back as UTC with an explicit offset. `None` when
/// neither says which moment it is, which leaves the original string for
/// DuckDB to interpret as it always did.
fn instant_text(s: &str, tz: Option<&str>) -> Option<String> {
    use crate::data::date_infer::{format_moment, utc_text, zoned_moment};
    let utc = match zoned_moment(s) {
        Some((utc, _)) => format_moment(utc),
        None => utc_text(s, tz?)?,
    };
    Some(format!("{utc}+00:00"))
}

/// Make the DB table's user columns match `target` by dropping columns that are
/// absent or whose type changed, then adding the ones that are missing. The row
/// diff-save that follows repopulates added / retyped columns from memory, so a
/// rename (drop old + add new) and a retype (drop + re-add) are both
/// data-preserving. The synthetic id column is never touched.
fn reconcile_duckdb_schema(
    tx: &duckdb::Transaction<'_>,
    table_q: &str,
    db_cols: &[ColumnInfo],
    target: &[ColumnInfo],
) -> Result<()> {
    use std::collections::HashSet;
    let target_match: HashSet<(&str, &str)> = target
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    // Drop DB columns absent from target, or present-but-retyped.
    for c in db_cols {
        if !target_match.contains(&(c.name.as_str(), c.data_type.as_str())) {
            tx.execute(
                &format!("ALTER TABLE {table_q} DROP COLUMN {}", quote_ident(&c.name)),
                [],
            )?;
        }
    }
    // What remains after the drops.
    let kept: HashSet<&str> = db_cols
        .iter()
        .filter(|c| target_match.contains(&(c.name.as_str(), c.data_type.as_str())))
        .map(|c| c.name.as_str())
        .collect();
    // Add target columns not currently present.
    for c in target {
        if !kept.contains(c.name.as_str()) {
            tx.execute(
                &format!(
                    "ALTER TABLE {table_q} ADD COLUMN {} {}",
                    quote_ident(&c.name),
                    arrow_to_duckdb_type(&c.data_type)
                ),
                [],
            )?;
        }
    }
    Ok(())
}

/// Quote a `schema.table` pair so each half is safe as an identifier. Quoting
/// both halves independently is critical: emitting `"schema.table"` as a
/// single quoted token would address a table named literally `schema.table`
/// inside the default schema, not the table `table` inside `schema`.
fn qualified_quote(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(table))
}

#[cfg(test)]
#[path = "duckdb_reader_tests.rs"]
mod tests;
