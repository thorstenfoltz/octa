use crate::sql::quote_ident;
use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use rusqlite::{Connection, OpenFlags, types::ValueRef};

use crate::data::{CellValue, ColumnInfo, DataTable, DbRowMeta};

use super::damage::Damage;
use super::{FormatReader, TableInfo};

pub struct SqliteReader;

impl FormatReader for SqliteReader {
    fn name(&self) -> &str {
        "SQLite"
    }

    fn extensions(&self) -> &[&str] {
        &["sqlite", "sqlite3", "db"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let tables = list_user_tables(path)?;
        let first = tables
            .first()
            .ok_or_else(|| anyhow!("No tables found in SQLite database"))?;
        self.read_table(path, &first.name)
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
            .ok_or_else(|| anyhow!("SQLite write requires a table loaded from a database"))?;
        meta.refuse_view()?;

        let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .with_context(|| format!("opening SQLite at {}", path.display()))?;

        // Detect schema changes against the LIVE DB columns (not the in-memory
        // baseline). SQLite keys diff-saves on the row number it has anyway or
        // on the primary key, so there is no synthetic id column to exclude.
        let db_cols = read_sqlite_columns(&conn, &meta.table_name)?;
        let identity = RowIdentity::of(&conn, &meta.table_name, &db_cols)?;
        let schema_changed = db_cols.len() != table.columns.len()
            || db_cols
                .iter()
                .zip(table.columns.iter())
                .any(|(a, b)| a.name != b.name || a.data_type != b.data_type);

        let table_name = quote_ident(&meta.table_name);
        let col_idents: Vec<String> = table.columns.iter().map(|c| quote_ident(&c.name)).collect();

        let tx = conn.transaction()?;

        if schema_changed {
            if !allow_schema_changes {
                bail!(
                    "Schema changes (add / remove / rename / retype columns) are turned off. \
                     Switch off \"Refuse column changes in database files\" in Settings > Databases to allow them. Save aborted."
                );
            }
            reconcile_sqlite_schema(&tx, &table_name, &db_cols, &table.columns)?;
        }

        // DELETE rows whose tag is no longer present.
        let live_tags: std::collections::HashSet<i64> = meta
            .row_tags
            .iter()
            .filter_map(|t| t.as_ref().copied())
            .collect();
        for tag in meta.original.keys() {
            if !live_tags.contains(tag) {
                let (found, values) = identity.address(*tag, meta, 1)?;
                tx.execute(
                    &format!("DELETE FROM {table_name} WHERE {found}"),
                    rusqlite::params_from_iter(values),
                )?;
            }
        }
        let mut next_tag = meta.original.keys().max().map_or(0, |t| t + 1);

        // INSERT / UPDATE per current row. `new_tags` collects the identity
        // each row has in the file once this transaction commits.
        let mut new_tags: Vec<Option<i64>> = Vec::with_capacity(meta.row_tags.len());
        for (row_idx, tag) in meta.row_tags.iter().enumerate() {
            let row_vals: Vec<CellValue> = (0..table.columns.len())
                .map(|c| table.get(row_idx, c).cloned().unwrap_or(CellValue::Null))
                .collect();
            match tag {
                None => {
                    let placeholders: Vec<String> =
                        (1..=col_idents.len()).map(|i| format!("?{i}")).collect();
                    let sql = format!(
                        "INSERT INTO {table_name} ({}) VALUES ({})",
                        col_idents.join(", "),
                        placeholders.join(", ")
                    );
                    let params = rusqlite::params_from_iter(
                        row_vals
                            .iter()
                            .map(cell_to_sqlite_value)
                            .collect::<Vec<_>>(),
                    );
                    tx.execute(&sql, params)?;
                    new_tags.push(Some(match identity {
                        RowIdentity::Number { .. } => tx.last_insert_rowid(),
                        RowIdentity::Key(_) | RowIdentity::View => next_tag,
                    }));
                    next_tag += 1;
                }
                Some(tag) => {
                    let original = meta.original.get(tag);
                    // After a schema change the added / retyped columns must be
                    // written even for rows whose cells "match" the stale
                    // baseline, so the unchanged short-circuit is gated on it.
                    let unchanged =
                        !schema_changed && original.map(|orig| orig == &row_vals).unwrap_or(false);
                    if unchanged {
                        new_tags.push(Some(*tag));
                        continue;
                    }
                    // Only the cells that differ are set. A cell can say less
                    // than the file does (`9:05` is shown as `09:05:00`), and
                    // a key SQLite gave a new row is still empty here.
                    let changed: Vec<usize> = match original {
                        Some(orig) if !schema_changed && orig.len() == row_vals.len() => (0
                            ..row_vals.len())
                            .filter(|&c| row_vals[c] != orig[c])
                            .collect(),
                        _ => (0..row_vals.len()).collect(),
                    };
                    let assignments: Vec<String> = changed
                        .iter()
                        .enumerate()
                        .map(|(i, &c)| format!("{} = ?{}", col_idents[c], i + 1))
                        .collect();
                    let (found, values) = identity.address(*tag, meta, changed.len() + 1)?;
                    let sql = format!(
                        "UPDATE {table_name} SET {} WHERE {found}",
                        assignments.join(", ")
                    );
                    let params = changed
                        .iter()
                        .map(|&c| cell_to_sqlite_value(&row_vals[c]))
                        .chain(values);
                    let rows = tx.execute(&sql, rusqlite::params_from_iter(params))?;
                    super::refuse_unless_one_row(rows, table.row_offset + row_idx)?;
                    let moved = match &identity {
                        RowIdentity::Number {
                            name,
                            key: Some(key),
                        } => changed
                            .iter()
                            .find(|&&c| table.columns[c].name == *key)
                            .map(|&c| {
                                tx.query_row(
                                    &format!(
                                        "SELECT {name} FROM {table_name} WHERE {} = ?1",
                                        quote_ident(key)
                                    ),
                                    [cell_to_sqlite_value(&row_vals[c])],
                                    |r| r.get(0),
                                )
                            })
                            .transpose()?,
                        _ => None,
                    };
                    new_tags.push(Some(moved.unwrap_or(*tag)));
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
        list_of_type(&open_to_read(path)?, "view")
    }

    fn read_table(&self, path: &Path, table: &str) -> Result<DataTable> {
        let conn = open_to_read(path)?;
        let mut t = read_table_conn(&conn, table)?;
        t.source_path = Some(path.to_string_lossy().to_string());
        if ends_early(path) {
            t.damage.push(Damage::CutShort);
        }
        Ok(t)
    }
}

/// Whether the file is shorter than the database its header describes. SQLite
/// reads the pages that are not there as empty ones, so every cell of a table
/// can come back empty without an error.
fn ends_early(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 100];
    let read = std::fs::File::open(path).and_then(|mut f| {
        f.read_exact(&mut head)?;
        f.metadata()
    });
    let Ok(meta) = read else { return false };
    // Pages waiting in the log are not in the file yet.
    let mut log = path.as_os_str().to_os_string();
    log.push("-wal");
    let waiting = std::fs::metadata(log).is_ok_and(|m| m.len() > 0);
    let number = |at: usize| u32::from_be_bytes([0, 1, 2, 3].map(|i| head[at + i]));
    let page = match u16::from_be_bytes([head[16], head[17]]) {
        1 => 65_536,
        n => u64::from(n),
    };
    // The page count only holds when the last writer kept it (SQLite 3.7 on).
    !waiting && number(24) == number(92) && meta.len() < page * u64::from(number(28))
}

/// One table out of an already-open connection. Split out of `read_table` so
/// `sql_dump_reader` can read the scratch database it replays a dump into
/// through exactly this path rather than a second copy of it. `source_path`
/// is left empty: the caller knows which file it is speaking for.
pub(crate) fn read_table_conn(conn: &Connection, table: &str) -> Result<DataTable> {
    let mut columns = read_table_columns(conn, table)?;
    if columns.is_empty() {
        bail!("Table '{table}' has no columns");
    }

    let select_cols = columns
        .iter()
        .map(|c| quote_ident(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    let identity = RowIdentity::of(conn, table, &columns)?;
    let sql = format!(
        "SELECT {} FROM {}{}",
        match &identity {
            RowIdentity::Number { name, .. } => format!("{name}, {select_cols}"),
            RowIdentity::Key(_) | RowIdentity::View => format!("0, {select_cols}"),
        },
        quote_ident(table),
        identity.order_by()
    );
    let mut stmt = conn.prepare(&sql)?;
    let col_count = columns.len();

    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    let mut row_tags: Vec<Option<i64>> = Vec::new();
    let mut original: HashMap<i64, Vec<CellValue>> = HashMap::new();

    let mut q = stmt.query([])?;
    while let Some(r) = q.next()? {
        let tag: i64 = match identity {
            RowIdentity::Number { .. } => r.get(0)?,
            RowIdentity::Key(_) | RowIdentity::View => rows.len() as i64,
        };
        let mut row: Vec<CellValue> = Vec::with_capacity(col_count);
        for (i, col) in columns.iter().enumerate() {
            let v = sqlite_value_to_cell(r.get_ref(i + 1)?);
            row.push(time_cell(&col.data_type, v));
        }
        original.insert(tag, row.clone());
        rows.push(row);
        row_tags.push(Some(tag));
    }

    let is_view = matches!(identity, RowIdentity::View);
    if is_view {
        type_expressions(&mut columns, &rows);
    }
    let original_columns: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();

    Ok(DataTable {
        columns,
        rows,
        format_name: Some("SQLite".to_string()),
        db_meta: Some(DbRowMeta {
            table_name: table.to_string(),
            schema: None,
            row_tags,
            original,
            original_columns,
            is_view,
        }),
        ..DataTable::empty()
    })
}

/// How a row of a table is found again when it is saved.
enum RowIdentity {
    /// By the number SQLite keeps for every row, under the `name` this table
    /// leaves free for it. An `INTEGER` primary key IS that number, so a row
    /// whose `key` changes has a new one.
    Number {
        name: &'static str,
        key: Option<String>,
    },
    /// By its primary key: a `WITHOUT ROWID` table has no row number. The tags
    /// then only count the rows.
    Key(Vec<String>),
    /// Not at all: a view has no rows of its own, and is not saved. The tags
    /// count its rows too.
    View,
}

impl RowIdentity {
    fn of(conn: &Connection, table: &str, columns: &[ColumnInfo]) -> Result<Self> {
        let is_view: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master \
             WHERE type = 'view' AND name = ?1 COLLATE NOCASE)",
            [table],
            |r| r.get(0),
        )?;
        if is_view {
            return Ok(Self::View);
        }
        let without_rowid: bool = conn
            .query_row(
                "SELECT wr FROM pragma_table_list WHERE schema = 'main' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap_or(false);
        let mut key = primary_key(conn, table)?;
        if without_rowid {
            return Ok(Self::Key(key.into_iter().map(|(name, _)| name).collect()));
        }
        let key = match key.pop() {
            Some((name, ty)) if key.is_empty() && ty.eq_ignore_ascii_case("INTEGER") => Some(name),
            _ => None,
        };
        // A column of the same name hides the row number, and its values say
        // nothing about which row they are in.
        ["rowid", "_rowid_", "oid"]
            .into_iter()
            .find(|id| !columns.iter().any(|c| c.name.eq_ignore_ascii_case(id)))
            .map(|name| Self::Number { name, key })
            .ok_or_else(|| {
                anyhow!(
                    "Table '{table}' has columns called rowid, _rowid_ and oid, so its rows \
                     cannot be told apart"
                )
            })
    }

    /// A view keeps the order its own query gives.
    fn order_by(&self) -> String {
        match self {
            Self::Number { name, .. } => format!(" ORDER BY {name}"),
            Self::Key(names) => {
                let names: Vec<String> = names.iter().map(|n| quote_ident(n)).collect();
                format!(" ORDER BY {}", names.join(", "))
            }
            Self::View => String::new(),
        }
    }

    /// The condition that finds the row `tag` as it was loaded, its first
    /// parameter numbered `first`, and the parameters.
    fn address(
        &self,
        tag: i64,
        meta: &DbRowMeta,
        first: usize,
    ) -> Result<(String, Vec<rusqlite::types::Value>)> {
        let names = match self {
            Self::Number { name, .. } => {
                return Ok((
                    format!("{name} = ?{first}"),
                    vec![rusqlite::types::Value::Integer(tag)],
                ));
            }
            Self::Key(names) => names,
            Self::View => bail!("a view has no rows of its own"),
        };
        let mut conditions = Vec::with_capacity(names.len());
        let mut values = Vec::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            let value = meta
                .original_columns
                .iter()
                .position(|c| c == name)
                .and_then(|c| meta.original.get(&tag)?.get(c))
                .ok_or_else(|| anyhow!("the value of the key column '{name}' is not known"))?;
            conditions.push(format!("{} = ?{}", quote_ident(name), first + i));
            values.push(cell_to_sqlite_value(value));
        }
        Ok((conditions.join(" AND "), values))
    }
}

/// The primary key columns of `table` with their declared types, in the order
/// of the key.
fn primary_key(conn: &Connection, table: &str) -> Result<Vec<(String, String)>> {
    let mut stmt =
        conn.prepare("SELECT name, type FROM pragma_table_info(?1) WHERE pk > 0 ORDER BY pk")?;
    let columns = stmt
        .query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(columns)
}

fn list_user_tables(path: &Path) -> Result<Vec<TableInfo>> {
    list_user_tables_conn(&open_to_read(path)?)
}

fn open_to_read(path: &Path) -> Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening SQLite at {}", path.display()))
}

/// The user tables of an already-open connection. Same split, same reason, as
/// [`read_table_conn`].
pub(crate) fn list_user_tables_conn(conn: &Connection) -> Result<Vec<TableInfo>> {
    list_of_type(conn, "table")
}

/// The user's entries of SQLite's `kind`, `table` or `view`. A view comes
/// without a row count: counting would run its query.
fn list_of_type(conn: &Connection, kind: &str) -> Result<Vec<TableInfo>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master \
         WHERE type = ?1 AND name NOT GLOB 'sqlite_*' ORDER BY name",
    )?;
    let names: Vec<String> = stmt
        .query_map([kind], |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let columns = read_table_columns(conn, &name).unwrap_or_default();
        let count = format!("SELECT COUNT(*) FROM {}", quote_ident(&name));
        let row_count = (kind == "table")
            .then(|| conn.query_row(&count, [], |r| r.get::<_, i64>(0)).ok())
            .flatten()
            .map(|n| n as usize);
        out.push(TableInfo {
            name,
            schema: None,
            columns,
            row_count,
        });
    }
    Ok(out)
}

fn read_table_columns(conn: &Connection, table: &str) -> Result<Vec<ColumnInfo>> {
    let sql = format!("PRAGMA table_info({})", quote_ident(table));
    let mut stmt = conn.prepare(&sql)?;
    let cols = stmt
        .query_map([], |r| {
            let name: String = r.get(1)?;
            let ty: String = r.get(2)?;
            Ok(ColumnInfo {
                name,
                data_type: sqlite_type_to_arrow(&ty),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

/// Inverse of [`sqlite_type_to_arrow`] for `ADD COLUMN`. SQLite uses type
/// affinity, so these keywords are advisory; values are stored per cell.
fn arrow_to_sqlite_type(arrow: &str) -> &'static str {
    if arrow.starts_with("Int") || arrow.starts_with("UInt") || arrow == "Boolean" {
        "INTEGER"
    } else if arrow.starts_with("Float") {
        "REAL"
    } else if arrow == "Binary" {
        "BLOB"
    } else {
        "TEXT"
    }
}

/// Current user columns of `table` in `path`, mapped to Arrow type strings.
fn read_sqlite_columns(conn: &Connection, table: &str) -> Result<Vec<ColumnInfo>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", quote_ident(table)))?;
    let cols = stmt
        .query_map([], |r| {
            let name: String = r.get(1)?; // (cid, name, type, ...)
            let ty: String = r.get(2).unwrap_or_default();
            Ok(ColumnInfo {
                name,
                data_type: sqlite_type_to_arrow(&ty),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(cols)
}

/// A text cell of a `TIME` column as a clock time; text that does not parse
/// stays text.
pub(crate) fn time_cell(data_type: &str, cell: CellValue) -> CellValue {
    match &cell {
        CellValue::String(s) => crate::data::times::typed_cell(data_type, s).unwrap_or(cell),
        _ => cell,
    }
}

/// The type of a column SQLite declares none for, an expression's: its values
/// say what it is. SQLite stores REAL as a binary double, so that stays a
/// float here, where text files read their digits as decimals.
pub(crate) fn type_of_values<'a>(cells: impl Iterator<Item = &'a CellValue>) -> String {
    match crate::data::column_type_from_cells(cells) {
        t if crate::data::decimal::decimal_parts(&t).is_some() => "Float64".to_string(),
        t => t,
    }
}

/// [`type_of_values`] for the columns of a view that came as text and hold
/// none.
fn type_expressions(columns: &mut [ColumnInfo], rows: &[Vec<CellValue>]) {
    for (c, column) in columns.iter_mut().enumerate() {
        let cells = || rows.iter().map(|r| &r[c]);
        let texts = cells().any(|v| matches!(v, CellValue::String(_)));
        if column.data_type == "Utf8" && !texts && cells().any(|v| *v != CellValue::Null) {
            column.data_type = type_of_values(cells());
        }
    }
}

pub(crate) fn sqlite_type_to_arrow(ty: &str) -> String {
    let upper = ty.to_uppercase();
    if upper.trim() == "TIME" {
        // SQLite has no time type; a column declared TIME holds clock text.
        "Time64(µs)".into()
    } else if upper.contains("INT") {
        "Int64".into()
    } else if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
        "Float64".into()
    } else if upper.contains("BLOB") {
        "Binary".into()
    } else if upper.contains("BOOL") {
        "Boolean".into()
    } else {
        "Utf8".into()
    }
}

pub(crate) fn sqlite_value_to_cell(v: ValueRef<'_>) -> CellValue {
    match v {
        ValueRef::Null => CellValue::Null,
        ValueRef::Integer(i) => CellValue::Int(i),
        ValueRef::Real(f) => CellValue::Float(f),
        ValueRef::Text(t) => match std::str::from_utf8(t) {
            Ok(s) => CellValue::String(s.to_string()),
            Err(_) => CellValue::Binary(t.to_vec()),
        },
        ValueRef::Blob(b) => CellValue::Binary(b.to_vec()),
    }
}

fn cell_to_sqlite_value(v: &CellValue) -> rusqlite::types::Value {
    use rusqlite::types::Value;
    match v {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Integer(if *b { 1 } else { 0 }),
        CellValue::Int(n) => Value::Integer(*n),
        CellValue::Float(f) => Value::Real(*f),
        CellValue::String(s)
        | CellValue::Date(s)
        | CellValue::DateTime(s)
        | CellValue::Nested(s) => Value::Text(s.clone()),
        CellValue::Time(_) | CellValue::Duration(_) => Value::Text(v.to_string()),
        CellValue::Binary(b) => Value::Blob(b.clone()),
    }
}

/// SQLite counterpart of `reconcile_duckdb_schema`. DROP COLUMN is supported in
/// SQLite >= 3.35 (bundled); a column inside an index / PK cannot be dropped and
/// surfaces as a save error (a backup was taken first).
fn reconcile_sqlite_schema(
    tx: &rusqlite::Transaction<'_>,
    table_q: &str,
    db_cols: &[ColumnInfo],
    target: &[ColumnInfo],
) -> Result<()> {
    use std::collections::HashSet;
    let target_match: HashSet<(&str, &str)> = target
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    for c in db_cols {
        if !target_match.contains(&(c.name.as_str(), c.data_type.as_str())) {
            tx.execute(
                &format!("ALTER TABLE {table_q} DROP COLUMN {}", quote_ident(&c.name)),
                [],
            )?;
        }
    }
    let kept: HashSet<&str> = db_cols
        .iter()
        .filter(|c| target_match.contains(&(c.name.as_str(), c.data_type.as_str())))
        .map(|c| c.name.as_str())
        .collect();
    for c in target {
        if !kept.contains(c.name.as_str()) {
            tx.execute(
                &format!(
                    "ALTER TABLE {table_q} ADD COLUMN {} {}",
                    quote_ident(&c.name),
                    arrow_to_sqlite_type(&c.data_type)
                ),
                [],
            )?;
        }
    }
    Ok(())
}
