//! Oracle connector (`oracle-rs`, a pure-Rust TNS implementation over tokio).
//! SQL goes to the server verbatim (real Oracle SQL).
//!
//! No Instant Client: every other Oracle crate wraps OCI/ODPI-C, which would
//! make a separate Oracle download a prerequisite of installing Octa. The
//! price is a young driver, so the error paths here surface the driver's own
//! message rather than flattening it.
//!
//! Two Oracle-specific shapes to know about:
//!
//! - **The Database field is the service name** (`FREEPDB1`, `ORCLPDB1`),
//!   not a database in the Postgres sense. A SID-only listener is not
//!   reachable this way; the docs say so.
//! - **Oracle has no `BEGIN` statement.** A transaction starts with the first
//!   DML and ends at `COMMIT`/`ROLLBACK`, so [`OracleConnector::execute`]
//!   answers the shared write-back skeleton's `BEGIN` itself, the same way the
//!   ClickHouse and warehouse connectors do.
//!
//! Auth is password only and the socket is plain TNS: no TLS/TCPS, no
//! wallet, no Kerberos. That puts Autonomous Database on OCI out of reach
//! (it always wants TLS) and leaves the jump host as the way to encrypt the
//! hop to an on-prem server.
//!
//! **Five things `oracle-rs` 0.1.7 does not do**, all verified against an
//! Oracle Free 23ai server, all handled here rather than hidden:
//!
//! 1. It hands every `NUMBER` over as **decimal text**, whatever the column
//!    declares, so [`OracleConnector::cell`] parses it into the bucket
//!    [`arrow_type`] chose. That text carries Oracle's full precision, which
//!    is why parsing it beats waiting for the driver to decode.
//! 2. It does not decode `BINARY_FLOAT` / `BINARY_DOUBLE` at all: the raw
//!    bytes arrive as a lossy string. Those cells say so rather than show
//!    mojibake; `CAST(x AS NUMBER)` in the query is the workaround.
//! 3. **Any statement the server rejects loses the connection**, and the
//!    driver reports its own canned text instead of the `ORA-` reason (its
//!    own source says so). The connection cache reconnects on the next call,
//!    so a typo costs a round trip rather than a wedged session.
//! 4. It says "no more rows" after the first 100 of every result, and its
//!    `fetch_more` sends a request the server hangs up on. The cursor stays
//!    open, though, and `fetch_implicit_result_with_size` continues it with a
//!    well-formed one, so [`OracleConnector::read`] asks until a page comes
//!    back short.
//! 5. It reads one network packet per answer and leaves the rest of a longer
//!    one in the line. A cut row is an error; a cut between two rows is not,
//!    so [`OracleConnector::rows_left_in_line`] checks after the last page.
//!    [`page_rows`] asks for no more rows than surely fit, and a result whose
//!    first 100 rows do not is read through a REF CURSOR, which starts empty.

use anyhow::{Context, Result, bail};
use oracle_rs::{
    BindParam, Config, Connection, Error as OraError, ImplicitResult, LobValue, OracleType, Row,
    Value,
};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::batches::{Batches, Sink};
use super::{DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, auth, runtime};

/// Rows the driver asks for with the statement itself, hard-coded there.
const FIRST_ROWS: usize = 100;

/// Most rows per round trip after that.
const FETCH_ROWS: usize = 1000;

/// The packet size asked for. A server grants 64 KB at most.
const PACKET_BYTES: u32 = 65_535;

/// The driver never closes a statement's cursor, and a server allows a
/// session 300 of them by default, then hangs up. A large read and a
/// transaction start on a new session once this many are gone, which leaves
/// a transaction the most of them.
const STATEMENTS_PER_SESSION: usize = 50;

/// Largest LOB pulled into a cell. Above this the cell says what it is and
/// how big instead, because a grid of 50 MB CLOBs is a memory accident, not a
/// table anyone reads.
const MAX_LOB_BYTES: u64 = 1 << 20;

pub struct OracleConnector {
    conn: Connection,
    config: Config,
    conn_label: String,
    /// Statements sent on this session, see [`STATEMENTS_PER_SESSION`].
    statements: usize,
    /// Set between the write-back skeleton's `BEGIN` and its
    /// `COMMIT`/`ROLLBACK`. Outside one, [`OracleConnector::execute`] commits
    /// each statement itself: the driver never auto-commits, so an INSERT run
    /// from the SQL panel would otherwise be discarded at disconnect.
    in_transaction: bool,
}

impl OracleConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let secret = auth::resolve_password(conn, stored)?;
        let service = conn.database.trim();
        if service.is_empty() {
            bail!(
                "Oracle needs a service name: put it in the Database field of \
                 connection '{}' (for example FREEPDB1)",
                conn.name
            );
        }
        // Behind a jump host the socket goes to the loopback forward; `host`
        // and `port` keep naming the database itself for the error text.
        let (dial_host, dial_port) = conn.dial_target();
        // A statement goes out as one packet, and the driver's default of 8 KB is less
        // than a wide table's analyses send. The server may still agree to less, so
        // the shared insert keeps its statements under the default anyway.
        let config =
            Config::new(dial_host, dial_port, service, &conn.username, secret).sdu(PACKET_BYTES);
        let client = runtime()
            .block_on(Connection::connect_with_config(config.clone()))
            .with_context(|| {
                format!(
                    "connecting to {}@{}:{}/{}",
                    conn.username, conn.host, conn.port, service
                )
            })?;
        Ok(Self {
            conn: client,
            config,
            conn_label: conn.name.clone(),
            statements: 0,
            in_transaction: false,
        })
    }

    /// Go on with a new session.
    fn reconnect(&mut self) -> Result<()> {
        let new = runtime()
            .block_on(Connection::connect_with_config(self.config.clone()))
            .with_context(|| format!("connecting to '{}' again", self.conn_label))?;
        let old = std::mem::replace(&mut self.conn, new);
        // Sign the old session off, so many of them do not pile up on the
        // server. One that no longer answers ends with its socket.
        let wait = std::time::Duration::from_secs(2);
        let _ = runtime().block_on(async { tokio::time::timeout(wait, old.close()).await });
        self.statements = 0;
        Ok(())
    }

    /// Go on with a new session when this one has few cursors left. Never
    /// inside a transaction, which would end with it.
    fn spare_cursors(&mut self) -> Result<()> {
        if self.statements >= STATEMENTS_PER_SESSION && !self.in_transaction {
            self.reconnect()?;
        }
        Ok(())
    }

    /// Run `sql` once and hand its rows on in batches, see [`Batches`].
    fn read(&mut self, sql: &str, cap: usize, size: usize, sink: Sink<'_>) -> Result<()> {
        self.statements += 1;
        let first = runtime().block_on(self.conn.query(sql, &[]));
        let (columns, cursor, mut page, mut asked) = match first {
            // Without a cursor number the answer broke off between two rows.
            Ok(r) if r.cursor_id != 0 || r.columns.is_empty() => {
                (r.columns, r.cursor_id, r.rows, FIRST_ROWS)
            }
            Ok(_) | Err(OraError::BufferUnderflow { .. }) if is_select(sql) => {
                let (columns, cursor) = self.open_cursor(sql)?;
                (columns, cursor, Vec::new(), 0)
            }
            Ok(_) => bail!("the answer of '{}' was too long to read", self.conn_label),
            Err(e) => {
                return Err(e).with_context(|| format!("querying '{}'", self.conn_label));
            }
        };
        let types: Vec<&'static str> = columns.iter().map(arrow_type).collect();
        let mut out = Batches::new(cap, size, sink);
        out.columns = columns
            .iter()
            .zip(&types)
            .map(|(c, t)| ColumnInfo {
                name: c.name.clone(),
                data_type: (*t).to_string(),
            })
            .collect();
        let rest = ImplicitResult::new(cursor, columns, Vec::new());
        let columns = &rest.columns;
        let per_page = page_rows(columns);
        let mut continued = false;
        loop {
            let got = page.len();
            page.truncate(out.room());
            let cells = runtime()
                .block_on(self.cells(&page, columns, &types))
                .with_context(|| format!("querying '{}'", self.conn_label))?;
            out.rows.extend(cells);
            out.settle()?;
            // A short page is the last one: asking again would be an error
            // that costs the session.
            if got < asked || out.done() {
                break;
            }
            page = runtime()
                .block_on(
                    self.conn
                        .fetch_implicit_result_with_size(&rest, per_page as u32),
                )
                .with_context(|| {
                    format!(
                        "reading on from '{}', whose rows may be too wide for one network packet",
                        self.conn_label
                    )
                })?
                .rows;
            asked = per_page;
            continued = true;
        }
        if continued && self.rows_left_in_line() {
            // The session is out of step, so no later statement may use it.
            self.conn.mark_closed();
            bail!(
                "the server '{}' sent more than one network packet holds, so rows would be \
                 missing. Read fewer or narrower columns.",
                self.conn_label
            );
        }
        out.finish()
    }

    /// Whether part of the last answer is still unread. The next answer would
    /// be that part, not the one to this question.
    fn rows_left_in_line(&self) -> bool {
        let answer = runtime().block_on(self.conn.query("SELECT 8675309 AS octa FROM dual", &[]));
        !answer.is_ok_and(|r| {
            matches!(&r.rows[..], [row] if row.get(0).is_some_and(|v| match v {
                Value::Integer(n) => *n == 8_675_309,
                Value::String(s) => s == "8675309",
                _ => false,
            }))
        })
    }

    /// Open `sql` as a REF CURSOR, which sends no rows yet, for a result whose
    /// first rows are too wide. On a new session, since the unread rest of the
    /// failed answer is still in the old one's line.
    fn open_cursor(&mut self, sql: &str) -> Result<(Vec<oracle_rs::ColumnInfo>, u16)> {
        if self.in_transaction {
            self.conn.mark_closed();
            bail!("the rows are too wide to read inside a transaction");
        }
        self.reconnect()?;
        let text = sql.trim().trim_end_matches(';').replace('\'', "''");
        let opened = runtime()
            .block_on(self.conn.execute_plsql(
                &format!("BEGIN OPEN :1 FOR '{text}'; END;"),
                &[BindParam::output_cursor()],
            ))
            .with_context(|| format!("querying '{}'", self.conn_label))?;
        self.statements += 2;
        let Some(Value::Cursor(cursor)) = opened.out_values.first() else {
            bail!("'{}' opened no cursor for the query", self.conn_label);
        };
        let columns = cursor.columns().to_vec();
        if let Some(c) = columns.iter().find(|c| c.is_lob()) {
            bail!(
                "the rows are too wide to read together with the CLOB or BLOB column '{}'. \
                 Leave that column or some of the others out.",
                c.name
            );
        }
        Ok((columns, cursor.cursor_id()))
    }

    async fn cells(
        &self,
        rows: &[Row],
        columns: &[oracle_rs::ColumnInfo],
        types: &[&'static str],
    ) -> Result<Vec<Vec<CellValue>>> {
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut cells = Vec::with_capacity(types.len());
            for (i, ty) in types.iter().enumerate() {
                let value = row.get(i).unwrap_or(&Value::Null);
                cells.push(self.cell(value, &columns[i], ty).await?);
            }
            out.push(cells);
        }
        Ok(out)
    }

    /// The first column of every row of `sql`, dropping empties. Used by the
    /// catalog listings, which all select one name column.
    fn string_column(&mut self, sql: &str, what: &str) -> Result<Vec<String>> {
        let table = self
            .query(sql)
            .with_context(|| format!("{what} on '{}'", self.conn_label))?;
        Ok(table
            .rows
            .iter()
            .filter_map(|r| r.first().map(CellValue::to_string))
            .filter(|s| !s.is_empty())
            .collect())
    }

    /// One cell, coerced into the bucket [`arrow_type`] chose for its column
    /// so the column's declared type and its values agree.
    async fn cell(
        &self,
        value: &Value,
        col: &oracle_rs::ColumnInfo,
        arrow: &str,
    ) -> Result<CellValue> {
        // The driver returns BINARY_FLOAT / BINARY_DOUBLE undecoded, as raw
        // bytes in a lossy string. A cell that says so is the only honest
        // rendering; showing the mojibake would look like data.
        if !value.is_null()
            && matches!(
                col.oracle_type,
                OracleType::BinaryFloat | OracleType::BinaryDouble
            )
        {
            let what = match col.oracle_type {
                OracleType::BinaryFloat => "BINARY_FLOAT",
                _ => "BINARY_DOUBLE",
            };
            return Ok(CellValue::String(format!(
                "[{what} not readable by this driver: SELECT CAST({} AS NUMBER)]",
                col.name
            )));
        }
        Ok(match value {
            Value::Null => CellValue::Null,
            Value::Boolean(b) => CellValue::Bool(*b),
            Value::Bytes(b) => CellValue::Binary(b.clone()),
            Value::Lob(lob) => self.lob_cell(lob, arrow == "Binary").await?,
            Value::Json(j) => CellValue::Nested(j.to_string()),
            Value::RowId(r) => r
                .to_string()
                .map(CellValue::String)
                .unwrap_or(CellValue::Null),
            // A NUMBER arrives as decimal text whatever it was declared as,
            // so a numeric column parses it back; a real VARCHAR2 keeps it.
            Value::String(s) => match arrow {
                crate::data::decimal::SERVER_DECIMAL => {
                    crate::data::decimal::server_decimal_cell(s)
                }
                "Int64" => s
                    .parse::<i64>()
                    .map(CellValue::Int)
                    .or_else(|_| s.parse::<f64>().map(CellValue::Float))
                    .unwrap_or_else(|_| CellValue::String(s.clone())),
                "Float64" => s
                    .parse::<f64>()
                    .map(CellValue::Float)
                    .unwrap_or_else(|_| CellValue::String(s.clone())),
                _ => CellValue::String(s.clone()),
            },
            Value::Date(d) => CellValue::DateTime(format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                d.year, d.month, d.day, d.hour, d.minute, d.second
            )),
            Value::Timestamp(t) => {
                let mut s = format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    t.year, t.month, t.day, t.hour, t.minute, t.second
                );
                if t.microsecond > 0 {
                    s.push_str(&format!(".{:06}", t.microsecond));
                }
                if t.tz_hour_offset != 0 || t.tz_minute_offset != 0 {
                    let sign = if t.tz_hour_offset < 0 { '-' } else { '+' };
                    s.push_str(&format!(
                        " {sign}{:02}:{:02}",
                        t.tz_hour_offset.abs(),
                        t.tz_minute_offset.abs()
                    ));
                }
                CellValue::DateTime(s)
            }
            // NUMBER arrives as an integer whenever it is whole and fits; the
            // rest keep Oracle's full-precision decimal text.
            Value::Integer(i) => {
                if arrow == "Float64" {
                    CellValue::Float(*i as f64)
                } else {
                    CellValue::Int(*i)
                }
            }
            Value::Float(f) => CellValue::Float(*f),
            // Oracle's own decimal text, every digit kept.
            Value::Number(n) => match arrow {
                "Int64" => n
                    .to_i64()
                    .map(CellValue::Int)
                    .unwrap_or_else(|_| crate::data::decimal::server_decimal_cell(n.as_str())),
                _ => crate::data::decimal::server_decimal_cell(n.as_str()),
            },
            // VECTOR (23ai), REF CURSOR and object collections have no flat
            // rendering. The debug form at least shows what is in the cell.
            other => CellValue::Nested(format!("{other:?}")),
        })
    }

    /// A LOB cell. Oracle prefetches small LOBs inline; the rest arrive as a
    /// locator that costs one round trip to read.
    ///
    /// ponytail: one round trip per locator cell, so a page of large CLOBs is
    /// slow. Batch them only if someone reads such a table often.
    async fn lob_cell(&self, lob: &LobValue, binary: bool) -> Result<CellValue> {
        Ok(match lob {
            LobValue::Null => CellValue::Null,
            LobValue::Empty => {
                if binary {
                    CellValue::Binary(Vec::new())
                } else {
                    CellValue::String(String::new())
                }
            }
            LobValue::Inline(data) => {
                if binary {
                    CellValue::Binary(data.to_vec())
                } else {
                    CellValue::String(String::from_utf8_lossy(data).into_owned())
                }
            }
            LobValue::Locator(loc) => {
                let size = lob.size().unwrap_or(0);
                if size > MAX_LOB_BYTES {
                    // Deliberately a text marker even in a Binary column: an
                    // empty blob would claim the value is empty, which is the
                    // one thing it is not.
                    // Oracle reports a CLOB's size in characters and a BLOB's
                    // in bytes, so the marker names the unit it is quoting.
                    let (what, unit) = if binary {
                        ("BLOB", "bytes")
                    } else {
                        ("CLOB", "characters")
                    };
                    return Ok(CellValue::String(format!(
                        "[{what} of {size} {unit}, too large to read]"
                    )));
                }
                if binary {
                    CellValue::Binary(self.conn.read_blob(loc).await?.to_vec())
                } else {
                    CellValue::String(self.conn.read_clob(loc).await?)
                }
            }
        })
    }
}

/// Whether `sql` can be opened as a cursor.
fn is_select(sql: &str) -> bool {
    let word: String = sql
        .trim_start_matches(|c: char| c.is_whitespace() || c == '(')
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    word.eq_ignore_ascii_case("SELECT") || word.eq_ignore_ascii_case("WITH")
}

/// How many rows surely fit one packet, by the widest each column can be.
///
/// ponytail: a `VARCHAR2(4000)` that holds ten letters still counts as 16 KB,
/// so such a table takes a round trip per four rows. Measure the rows as they
/// come if that is ever too slow.
fn page_rows(columns: &[oracle_rs::ColumnInfo]) -> usize {
    let widest: usize = columns
        .iter()
        .map(|c| match c.oracle_type {
            // The size counts characters, of up to four bytes each.
            OracleType::Varchar | OracleType::Char => 4 * c.data_size as usize + 8,
            OracleType::Raw => c.data_size as usize + 8,
            OracleType::Number | OracleType::BinaryInteger => 24,
            // A LOB comes as an address, read cell by cell.
            _ if c.is_lob() => 200,
            // No size is given, as for LONG.
            OracleType::Long | OracleType::LongRaw | OracleType::Json => PACKET_BYTES as usize,
            _ => 64,
        })
        .sum();
    // The headers of the answer and of each row.
    ((PACKET_BYTES as usize - 1024) / (widest + 16)).clamp(1, FETCH_ROWS)
}

/// Map an Oracle column to the Arrow-name strings Octa uses.
///
/// NUMBER is Oracle's only numeric type, and a decimal: `NUMBER(p, 0)` that
/// fits an i64 is a whole number, everything else (a scale, a precision past
/// 18, or none at all as for a literal or a computed column) is an exact
/// decimal that `settle_server_decimals` sizes from the values, and turns into
/// `Int64` when every value is whole, so `SELECT 1 FROM dual` stays an integer.
fn arrow_type(c: &oracle_rs::ColumnInfo) -> &'static str {
    match c.oracle_type {
        OracleType::Number | OracleType::BinaryInteger => {
            // (An unconstrained scale reads as 129, the -127 byte the driver
            // never sign-extends, so it lands in the decimal arm.)
            if (1..=18).contains(&c.precision) && c.scale == 0 {
                "Int64"
            } else {
                crate::data::decimal::SERVER_DECIMAL
            }
        }
        // Not "Float64": the driver never decodes these, so the cell carries
        // a marker and the column type has to agree with the cell.
        OracleType::BinaryFloat | OracleType::BinaryDouble => "Utf8",
        // Oracle had no native boolean before 23c, so pre-23c schemas spell it
        // NUMBER(1) or CHAR(1) and land in those buckets instead.
        OracleType::Boolean => "Boolean",
        // An Oracle DATE always carries a time, so it is a timestamp here.
        OracleType::Date
        | OracleType::Timestamp
        | OracleType::TimestampTz
        | OracleType::TimestampLtz => "Timestamp(Microsecond, None)",
        OracleType::Raw | OracleType::LongRaw | OracleType::Blob | OracleType::Bfile => "Binary",
        _ => "Utf8",
    }
}

impl DbConnector for OracleConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::Oracle
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        // `oracle_maintained` (12.1+, which the driver requires anyway) is what
        // keeps the ~30 shipped schemas out of the sidebar for a DBA account.
        self.string_column(
            "SELECT username FROM all_users WHERE oracle_maintained = 'N' ORDER BY username",
            "listing schemas",
        )
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        Ok(super::overview::names_only(
            self.list_tables_with_kind(catalog, schema)?,
        ))
    }

    fn list_tables_with_kind(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<Vec<(String, super::overview::TableKind)>> {
        let owner = schema.replace('\'', "''");
        let sql = format!(
            "SELECT table_name, 'TABLE' FROM all_tables WHERE owner = '{owner}' \
             UNION SELECT view_name, 'VIEW' FROM all_views WHERE owner = '{owner}' \
             ORDER BY 1"
        );
        let table = self
            .query(&sql)
            .with_context(|| format!("listing tables on '{}'", self.conn_label))?;
        Ok(super::overview::named_kinds(&table))
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        // Stops at the initial-load row cap so an unbounded SELECT cannot
        // exhaust memory; the server-side cursor is left for Oracle to close.
        let cap = crate::formats::initial_load_rows();
        super::batches::one_table(cap, |cap, size, sink| self.read(sql, cap, size, sink))
    }

    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        self.spare_cursors()?;
        super::batches::every_batch(batch_rows, sink, |cap, size, sink| {
            self.read(sql, cap, size, sink)
        })
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        // Exact matches only: `BEGIN` also opens a PL/SQL block, and a user
        // running one from the SQL panel must not have it swallowed.
        let stmt = sql.trim().trim_end_matches(';').trim();
        if stmt.eq_ignore_ascii_case("BEGIN") {
            self.spare_cursors()?;
            self.in_transaction = true;
            return Ok(0);
        }
        if stmt.eq_ignore_ascii_case("COMMIT") {
            self.in_transaction = false;
            runtime()
                .block_on(self.conn.commit())
                .with_context(|| format!("committing on '{}'", self.conn_label))?;
            return Ok(0);
        }
        if stmt.eq_ignore_ascii_case("ROLLBACK") {
            self.in_transaction = false;
            runtime()
                .block_on(self.conn.rollback())
                .with_context(|| format!("rolling back on '{}'", self.conn_label))?;
            return Ok(0);
        }
        // The statement, and outside a transaction its COMMIT.
        self.statements += 2;
        let in_transaction = self.in_transaction;
        let label = self.conn_label.clone();
        runtime()
            .block_on(async {
                let result = self.conn.execute(sql, &[]).await?;
                if !in_transaction {
                    self.conn.commit().await?;
                }
                Ok::<_, oracle_rs::Error>(result.rows_affected)
            })
            .with_context(|| format!("executing on '{label}'"))
    }

    fn write_table(
        &mut self,
        catalog: Option<&str>,
        schema: &str,
        table: &str,
        mode: DbWriteMode,
        data: &DataTable,
    ) -> Result<DbWriteReport> {
        super::reject_catalog(self.engine(), catalog)?;
        let write = |me: &mut Self, mode: DbWriteMode, data: &DataTable| {
            super::write_table_generic(me, DbEngine::Oracle, None, schema, table, mode, data)
        };
        if !matches!(mode, DbWriteMode::Create | DbWriteMode::Replace) {
            return write(self, mode, data);
        }
        // In parts, so a large table does not run out of cursors. Nothing is
        // lost by it: CREATE TABLE commits on Oracle, so this was never one
        // transaction. An append is, and stays one.
        let mut parts = super::copy::write_parts(DbEngine::Oracle, data.clone()).into_iter();
        let first = parts.next().context("a table is at least one part")?;
        let mut report = write(self, mode, &first)?;
        for part in parts {
            report.rows_written += write(self, DbWriteMode::Append, &part)?.rows_written;
        }
        Ok(report)
    }
}

#[cfg(test)]
#[path = "oracle_tests.rs"]
mod tests;
