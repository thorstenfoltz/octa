//! MySQL / MariaDB connector (mysql_async + rustls). SQL goes to the server
//! verbatim (real MySQL dialect).
//!
//! TLS follows the connection's SSL mode (`super::tls`). Token auth (AWS RDS
//! IAM, Azure AD, GCP IAM) sends the token through the cleartext plugin, so
//! it never goes without TLS: `tls::effective_mode` raises it to required.

use anyhow::{Context, Result};
use mysql_async::prelude::Queryable;

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::{DbAuth, DbConnection, DbConnector, DbWriteMode, DbWriteReport, auth, runtime};

pub struct MySqlConnector {
    conn: mysql_async::Conn,
    conn_label: String,
    /// The server-side session this connector owns, used to kill its work
    /// from a second connection.
    session_id: Option<String>,
    /// A clone of the connection settings plus its secret, so the cancel
    /// closure can open a throwaway connection. Both are already in memory
    /// for the lifetime of the connector.
    reconnect: (DbConnection, Option<String>),
}

impl MySqlConnector {
    /// Run `sql` once and hand its rows to `sink` in batches of `size`, up
    /// to `cap` rows. The rows stream: each batch is read in its own
    /// `block_on` and handed on outside it, since the sink may write to
    /// another server through the same runtime. `drop_result` then drains
    /// what is left past the cap without materialising it.
    fn read(
        &mut self,
        sql: &str,
        cap: usize,
        size: usize,
        sink: super::batches::Sink<'_>,
    ) -> Result<()> {
        let label = format!("querying '{}'", self.conn_label);
        let mut result = runtime()
            .block_on(self.conn.query_iter(sql))
            .with_context(|| label.clone())?;
        let mut out = super::batches::Batches::new(cap, size, sink);
        if let Some(columns) = result.columns() {
            out.columns = columns
                .iter()
                .map(|c| ColumnInfo {
                    name: c.name_str().to_string(),
                    data_type: mysql_type_to_arrow(c).to_string(),
                })
                .collect();
        }
        let col_types: Vec<String> = out.columns.iter().map(|c| c.data_type.clone()).collect();
        loop {
            let want = out.room().min(size);
            let (rows, ended) = runtime()
                .block_on(async {
                    let mut rows: Vec<mysql_async::Row> = Vec::new();
                    while rows.len() < want {
                        match result.next().await? {
                            Some(row) => rows.push(row),
                            None => return Ok::<_, mysql_async::Error>((rows, true)),
                        }
                    }
                    Ok((rows, false))
                })
                .with_context(|| label.clone())?;
            out.rows.extend(rows.iter().map(|row| {
                (0..row.columns_ref().len())
                    .map(|i| {
                        row.as_ref(i)
                            .map(|v| mysql_value_to_cell(v, &col_types[i]))
                            .unwrap_or(CellValue::Null)
                    })
                    .collect()
            }));
            out.settle()?;
            if ended || out.done() {
                break;
            }
        }
        runtime()
            .block_on(result.drop_result())
            .with_context(|| label.clone())?;
        out.finish()
    }

    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let password = auth::resolve_password(conn, stored)?;
        let (dial_host, dial_port) = conn.dial_target();
        let mut plain = mysql_async::OptsBuilder::default()
            .ip_or_hostname(dial_host)
            .tcp_port(dial_port)
            .db_name(Some(conn.database.clone()))
            .user(Some(conn.username.clone()))
            .pass(Some(password));
        if !matches!(conn.auth, DbAuth::Password) {
            // The token goes through the cleartext plugin, which is why
            // `effective_mode` never lets it go without TLS.
            plain = plain.enable_cleartext_plugin(true);
        }
        let mode = super::tls::effective_mode(conn);
        let builder = match super::tls::mysql_ssl_opts(conn, mode) {
            Some(ssl) => {
                // mysql_async builds its rustls config from the process-wide
                // provider, which does not exist until someone installs one.
                super::tls::install_default_provider();
                plain.clone().ssl_opts(ssl)
            }
            None => plain.clone(),
        };
        let first = runtime().block_on(mysql_async::Conn::new(builder));
        // preferred, which mysql_async does not have: a server without TLS,
        // or one whose TLS rustls cannot speak (5.7 builds with yaSSL offer
        // only TLS 1.0/1.1), is read in the clear, as it always was before
        // Octa encrypted MySQL at all.
        let second = match first {
            Err(e) if mode == super::tls::TlsMode::Prefer && no_usable_tls(&e) => {
                runtime().block_on(mysql_async::Conn::new(plain))
            }
            other => other,
        };
        let mut client = second
            .with_context(|| {
                format!(
                    "connecting to {}@{}:{}/{}",
                    conn.username, conn.host, conn.port, conn.database
                )
            })
            .map_err(super::tls::certificate_hint)?;
        // Without "Allow writes" the server refuses every write, also one the
        // statement check missed (`WITH x AS (SELECT 1) DELETE ...`), DDL
        // and temporary tables included. Turning it off again takes a SET,
        // which the check refuses.
        if !conn.allow_writes {
            runtime()
                .block_on(client.query_drop("SET SESSION TRANSACTION READ ONLY"))
                .context("making the session read-only")?;
        }
        let session_id: Option<String> = runtime()
            .block_on(client.query_first::<u64, _>("SELECT CONNECTION_ID()"))
            .ok()
            .flatten()
            .map(|id| id.to_string());
        Ok(Self {
            conn: client,
            conn_label: conn.name.clone(),
            session_id,
            reconnect: (conn.clone(), stored.map(str::to_string)),
        })
    }
}

/// Whether a connect failed because TLS could not be had at all: the server
/// offers none, or the handshake broke down. A broken handshake comes back
/// from tokio-rustls as an `io::Error` carrying the rustls error; a plain
/// network error (refused, timed out) is not retried, so an unreachable host
/// does not cost the connect timeout twice.
fn no_usable_tls(e: &mysql_async::Error) -> bool {
    use mysql_async::{DriverError, Error, IoError};
    match e {
        Error::Driver(DriverError::NoClientSslFlagFromServer) => true,
        Error::Io(IoError::Tls(_)) => true,
        Error::Io(IoError::Io(io)) => io
            .get_ref()
            .is_some_and(|inner| inner.downcast_ref::<rustls::Error>().is_some()),
        _ => false,
    }
}

/// Map a MySQL column to the Arrow-name strings Octa uses.
///
/// A string, BLOB or BIT type in the `binary` character set holds bytes, not
/// text. It used to go through the text path, where every byte that is not
/// valid UTF-8 became U+FFFD, and since a database tab writes back whole
/// rows, a save then wrote those replacement characters over the bytes.
/// (Numbers and dates carry the binary character set too, hence the type
/// list.) Only a column read straight from a table counts: Octa's own server
/// analyses compare text exactly through `CAST(.. AS BINARY)`, and such an
/// expression has no source table and stays text, as before.
fn mysql_type_to_arrow(column: &mysql_async::Column) -> &'static str {
    use mysql_async::consts::ColumnType::*;
    const BINARY_CHARSET: u16 = 63;
    match column.column_type() {
        MYSQL_TYPE_TINY_BLOB
        | MYSQL_TYPE_MEDIUM_BLOB
        | MYSQL_TYPE_LONG_BLOB
        | MYSQL_TYPE_BLOB
        | MYSQL_TYPE_VAR_STRING
        | MYSQL_TYPE_STRING
        | MYSQL_TYPE_VARCHAR
        | MYSQL_TYPE_BIT
        | MYSQL_TYPE_GEOMETRY
            if column.character_set() == BINARY_CHARSET && !column.org_table_ref().is_empty() =>
        {
            "Binary"
        }
        MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_LONG | MYSQL_TYPE_LONGLONG
        | MYSQL_TYPE_INT24 | MYSQL_TYPE_YEAR => "Int64",
        MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => "Float64",
        // An exact decimal, sized from the values by `settle_server_decimals`.
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => crate::data::decimal::SERVER_DECIMAL,
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => "Date32",
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => "Duration(µs)",
        MYSQL_TYPE_DATETIME
        | MYSQL_TYPE_TIMESTAMP
        | MYSQL_TYPE_DATETIME2
        | MYSQL_TYPE_TIMESTAMP2 => "Timestamp(Microsecond, None)",
        _ => "Utf8",
    }
}

/// Convert one wire value. Plain `query()` uses MySQL's *text* protocol,
/// where every non-NULL value arrives as `Bytes` - so `Bytes` is re-typed
/// from the column's declared type instead of landing as text wholesale.
fn mysql_value_to_cell(v: &mysql_async::Value, col_type: &str) -> CellValue {
    use mysql_async::Value::*;
    match v {
        NULL => CellValue::Null,
        Int(i) => CellValue::Int(*i),
        UInt(u) => i64::try_from(*u)
            .map(CellValue::Int)
            .unwrap_or_else(|_| CellValue::String(u.to_string())),
        Float(f) => CellValue::Float(*f as f64),
        Double(d) => CellValue::Float(*d),
        Bytes(b) if col_type == "Binary" => CellValue::Binary(b.clone()),
        Bytes(b) => {
            let s = String::from_utf8_lossy(b).to_string();
            match col_type {
                "Int64" => s
                    .parse::<i64>()
                    .map(CellValue::Int)
                    .unwrap_or(CellValue::String(s)),
                "Float64" => s
                    .parse::<f64>()
                    .map(CellValue::Float)
                    .unwrap_or(CellValue::String(s)),
                crate::data::decimal::SERVER_DECIMAL => {
                    crate::data::decimal::server_decimal_cell(&s)
                }
                "Date32" => CellValue::Date(s),
                t if t.starts_with("Timestamp") => CellValue::DateTime(s),
                t if t.starts_with("Duration") => {
                    crate::data::times::typed_cell(t, &s).unwrap_or(CellValue::String(s))
                }
                _ => CellValue::String(s),
            }
        }
        Date(y, m, d, hh, mm, ss, _us) => {
            if *hh == 0 && *mm == 0 && *ss == 0 {
                CellValue::Date(format!("{y:04}-{m:02}-{d:02}"))
            } else {
                CellValue::DateTime(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}"))
            }
        }
        Time(neg, days, hh, mm, ss, us) if col_type.starts_with("Duration") => {
            let secs = ((i64::from(*days) * 24 + i64::from(*hh)) * 60 + i64::from(*mm)) * 60
                + i64::from(*ss);
            let ns = secs * crate::data::times::NANOS_PER_SEC + i64::from(*us) * 1_000;
            CellValue::Duration(if *neg { -ns } else { ns })
        }
        Time(neg, days, hh, mm, ss, _us) => {
            let sign = if *neg { "-" } else { "" };
            let hours = u32::from(*hh) + *days * 24;
            CellValue::String(format!("{sign}{hours:02}:{mm:02}:{ss:02}"))
        }
    }
}

/// MySQL's TIME range. A value outside it is clipped silently by the server,
/// so Octa refuses to send it.
pub(crate) fn mysql_duration_in_range(ns: i64) -> bool {
    const LIMIT: i64 =
        (838 * 3_600 + 59 * 60 + 59) * crate::data::times::NANOS_PER_SEC + 999_999_999;
    (-LIMIT..=LIMIT).contains(&ns)
}

/// The refusal for the first Duration in `rows` that MySQL's TIME cannot hold.
/// `conn_name` is the saved connection's name (database error convention:
/// "Octa did not send this to ...").
pub(crate) fn refuse_unwritable_durations(
    conn_name: &str,
    columns: &[ColumnInfo],
    rows: &[&[CellValue]],
) -> Result<()> {
    for row in rows {
        for (cell, col) in row.iter().zip(columns) {
            if let CellValue::Duration(ns) = cell
                && !mysql_duration_in_range(*ns)
            {
                anyhow::bail!(
                    "Octa did not send this to '{}', because the duration {} in column '{}' is outside MySQL's TIME range (-838:59:59 to 838:59:59) and MySQL would cut it short without a word.",
                    conn_name,
                    crate::data::times::format_duration(
                        *ns,
                        crate::data::times::DurationStyle::Clock
                    ),
                    col.name
                );
            }
        }
    }
    Ok(())
}

impl DbConnector for MySqlConnector {
    fn engine(&self) -> super::DbEngine {
        super::DbEngine::MySql
    }

    fn check_rows_writable(&self, columns: &[ColumnInfo], rows: &[&[CellValue]]) -> Result<()> {
        refuse_unwritable_durations(&self.conn_label, columns, rows)
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        let rows: Vec<String> = runtime()
            .block_on(self.conn.query(
                "SELECT schema_name FROM information_schema.schemata \
                 WHERE schema_name NOT IN \
                 ('mysql', 'information_schema', 'performance_schema', 'sys') \
                 ORDER BY schema_name",
            ))
            .context("listing schemas")?;
        Ok(rows)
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
        let rows: Vec<(String, String)> = runtime()
            .block_on(self.conn.exec(
                "SELECT table_name, table_type FROM information_schema.tables \
                 WHERE table_schema = ? ORDER BY table_name",
                (schema,),
            ))
            .with_context(|| format!("listing tables of schema {schema}"))?;
        Ok(rows
            .into_iter()
            .map(|(name, kind)| (name, super::overview::TableKind::of_type(&kind)))
            .collect())
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        let cap = crate::formats::initial_load_rows();
        super::batches::one_table(cap, |cap, size, sink| self.read(sql, cap, size, sink))
    }

    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        // The server gives up on a client that reads nothing for
        // `net_write_timeout` (60 s by default), and a copy's sink may write
        // a batch to a slow server for longer than that.
        self.execute("SET SESSION net_write_timeout = 3600")?;
        super::batches::every_batch(batch_rows, sink, |cap, size, sink| {
            self.read(sql, cap, size, sink)
        })
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        runtime()
            .block_on(async {
                let result = self.conn.query_iter(sql).await?;
                let affected = result.affected_rows();
                result.drop_result().await?;
                Ok::<u64, mysql_async::Error>(affected)
            })
            .with_context(|| format!("executing on '{}'", self.conn_label))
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
        super::write_table_generic(
            self,
            super::DbEngine::MySql,
            None,
            schema,
            table,
            mode,
            data,
        )
    }

    fn cancel_handle(&self) -> Option<Box<dyn Fn() + Send>> {
        let session_id = self.session_id.clone()?;
        let (conn, secret) = self.reconnect.clone();
        Some(Box::new(move || {
            // No SSH credential needed: `conn` is the copy `db::connect` built,
            // so it already carries the open tunnel's port and reuses it.
            super::kill_via_new_connection(conn.clone(), secret.clone(), None, session_id.clone());
        }))
    }
}

#[cfg(test)]
#[path = "mysql_tests.rs"]
mod tests;
