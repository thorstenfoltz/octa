//! SQL Server connector (tiberius + rustls over tokio). SQL goes to the
//! server verbatim (real T-SQL).
//!
//! TLS: `Required` for Azure AD auth (Azure SQL only speaks TLS); the
//! driver default otherwise so local/dev servers keep working.
//! ponytail: no per-connection TLS toggle yet; add one to `DbConnection` if
//! a password-auth server requires TLS.

use anyhow::{Context, Result};
use tiberius::{AuthMethod, Config};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::{
    CancelFlag, DbAuth, DbConnection, DbConnector, DbWriteMode, DbWriteReport, auth, runtime,
};

pub struct MssqlConnector {
    client: tiberius::Client<Compat<tokio::net::TcpStream>>,
    conn_label: String,
    /// The server-side session this connector owns, used to kill its work
    /// from a second connection.
    session_id: Option<String>,
    /// A clone of the connection settings plus its secret, so the cancel
    /// closure can open a throwaway connection. Both are already in memory
    /// for the lifetime of the connector.
    reconnect: (DbConnection, Option<String>),
    /// Set when this connector's session has been killed. MSSQL `KILL` ends
    /// the session rather than the statement, so every later call on this
    /// connector must fail and let the cache reconnect.
    killed: CancelFlag,
}

impl MssqlConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let secret = auth::resolve_password(conn, stored)?;
        let mut config = Config::new();
        config.host(&conn.host);
        config.port(conn.port);
        config.database(&conn.database);
        // tiberius 0.13 fails any round trip that stalls 30 s; an analytic
        // query sorting a big table easily does, and the user can cancel.
        config.command_timeout(None);
        match conn.auth {
            DbAuth::AzureAd => {
                config.authentication(AuthMethod::aad_token(secret));
                config.encryption(tiberius::EncryptionLevel::Required);
            }
            _ => {
                config.authentication(AuthMethod::sql_server(&conn.username, &secret));
                // On-prem SQL Server almost always runs a self-signed
                // certificate; every mainstream client (sqlcmd -C, SSMS's
                // "Trust server certificate") accepts it by default, so
                // strict validation here would just fail to connect. The
                // TLS channel still encrypts; Azure AD connections above
                // keep full validation (Azure serves real certificates).
                config.trust_cert();
            }
        }
        let mut client = runtime()
            .block_on(async {
                // `config.get_addr()` would be the database's own address;
                // behind a jump host the socket goes to the loopback forward
                // instead, while `config.host` stays the name tiberius
                // validates the certificate against.
                let (dial_host, dial_port) = conn.dial_target();
                let tcp = if conn.is_tunnelled() {
                    tokio::net::TcpStream::connect((dial_host.as_str(), dial_port)).await?
                } else {
                    tokio::net::TcpStream::connect(config.get_addr()).await?
                };
                tcp.set_nodelay(true)?;
                tiberius::Client::connect(config, tcp.compat_write())
                    .await
                    .map_err(anyhow::Error::from)
            })
            .with_context(|| {
                format!(
                    "connecting to {}@{}:{}/{}",
                    conn.username, conn.host, conn.port, conn.database
                )
            })?;
        // `@@SPID` is a smallint; failing to read it just means no cancel
        // handle, which is the pre-existing behaviour.
        let session_id = runtime()
            .block_on(async {
                let stream = client.simple_query("SELECT @@SPID").await?;
                stream.into_first_result().await
            })
            .ok()
            .and_then(|rows| {
                rows.first()
                    .and_then(|r| r.try_get::<i16, _>(0).ok().flatten())
            })
            .map(|id| id.to_string());
        Ok(Self {
            client,
            conn_label: conn.name.clone(),
            session_id,
            reconnect: (conn.clone(), stored.map(str::to_string)),
            killed: CancelFlag::new(),
        })
    }

    /// Refuse to use a connector whose session a cancel has killed; the
    /// connection cache drops it on the error and reconnects.
    fn ensure_alive(&self) -> Result<()> {
        if self.killed.is_cancelled() {
            anyhow::bail!("this SQL Server session was ended by a cancel; reconnecting");
        }
        Ok(())
    }

    /// Run `sql` once and hand the rows of its first result set to `sink`
    /// in batches of `size`, up to `cap` rows. A TDS stream must be read to
    /// its end before the connection takes another statement, so past the
    /// cap the rest is read without being kept. SQL Server has no read-only
    /// session, and a batch needs no semicolon between statements, so
    /// `SELECT 1 DELETE FROM t` is two. Without "Allow writes" the batch runs
    /// in a transaction that is always rolled back; `db::write_risk` refuses
    /// the words that could end it early.
    fn read(
        &mut self,
        sql: &str,
        cap: usize,
        size: usize,
        sink: super::batches::Sink<'_>,
    ) -> Result<()> {
        self.ensure_alive()?;
        let read_only = !self.reconnect.0.allow_writes;
        let label = format!("querying '{}'", self.conn_label);
        if read_only {
            let client = &mut self.client;
            runtime()
                .block_on(async {
                    client
                        .simple_query("BEGIN TRANSACTION")
                        .await?
                        .into_results()
                        .await
                })
                .with_context(|| label.clone())?;
        }
        let mut out = super::batches::Batches::new(cap, size, sink);
        let offset_as_timestamp = self.reconnect.0.datetimeoffset_as_timestamp;
        match stream_rows(&mut self.client, sql, &mut out, size, offset_as_timestamp) {
            Err(Stop::Sink(e)) => {
                // The stream is left unread, so this session takes no other
                // statement: end it (the connection cache reconnects, and a
                // read-only batch's transaction ends with it) instead of
                // reading the rest of a result nobody wants.
                self.killed.cancel();
                return Err(e);
            }
            read => {
                if read_only {
                    // After a failed batch too: nothing it did may stay.
                    let client = &mut self.client;
                    let rolled_back = runtime().block_on(async {
                        client
                            .simple_query("IF @@TRANCOUNT > 0 ROLLBACK")
                            .await?
                            .into_results()
                            .await
                    });
                    read.map_err(Stop::error).with_context(|| label.clone())?;
                    rolled_back.with_context(|| label.clone())?;
                } else {
                    read.map_err(Stop::error).with_context(|| label.clone())?;
                }
            }
        }
        out.finish()
    }

    fn string_column_query(&mut self, sql: &str, what: &str) -> Result<Vec<String>> {
        let rows = runtime()
            .block_on(async {
                let stream = self.client.simple_query(sql).await?;
                stream.into_first_result().await
            })
            .with_context(|| format!("{what} on '{}'", self.conn_label))?;
        Ok(rows
            .iter()
            .filter_map(|r| r.get::<&str, _>(0).map(|s| s.to_string()))
            .collect())
    }
}

/// Why [`stream_rows`] stopped early.
enum Stop {
    Server(tiberius::error::Error),
    Sink(anyhow::Error),
}

impl Stop {
    fn error(self) -> anyhow::Error {
        match self {
            Stop::Server(e) => e.into(),
            Stop::Sink(e) => e,
        }
    }
}

/// Read the first result set of `sql` into `out`, each batch in its own
/// `block_on` and handed on outside it, since the sink may write to another
/// server through the same runtime.
fn stream_rows(
    client: &mut tiberius::Client<Compat<tokio::net::TcpStream>>,
    sql: &str,
    out: &mut super::batches::Batches<'_>,
    size: usize,
    offset_as_timestamp: bool,
) -> std::result::Result<(), Stop> {
    use futures_util::TryStreamExt;
    let mut stream = runtime()
        .block_on(client.simple_query(sql))
        .map_err(Stop::Server)?;
    loop {
        let want = out.room().min(size);
        let columns = &mut out.columns;
        let (rows, ended) = runtime()
            .block_on(async {
                let mut rows: Vec<Vec<CellValue>> = Vec::new();
                while rows.len() < want {
                    match stream.try_next().await? {
                        None => return Ok((rows, true)),
                        Some(tiberius::QueryItem::Metadata(meta)) if meta.result_index() == 0 => {
                            *columns = meta
                                .columns()
                                .iter()
                                .map(|c| ColumnInfo {
                                    name: c.name().to_string(),
                                    data_type: tds_type_to_arrow(
                                        c.column_type(),
                                        offset_as_timestamp,
                                    )
                                    .to_string(),
                                })
                                .collect();
                        }
                        Some(tiberius::QueryItem::Row(row)) if row.result_index() == 0 => rows
                            .push(
                                row.cells()
                                    .map(|(_, data)| tds_cell(data, offset_as_timestamp))
                                    .collect(),
                            ),
                        Some(_) => {}
                    }
                }
                Ok::<_, tiberius::error::Error>((rows, false))
            })
            .map_err(Stop::Server)?;
        out.rows.extend(rows);
        out.settle().map_err(Stop::Sink)?;
        if ended {
            return Ok(());
        }
        if out.done() {
            return runtime()
                .block_on(async {
                    while stream.try_next().await?.is_some() {}
                    Ok(())
                })
                .map_err(Stop::Server);
        }
    }
}

/// One cell from the value the driver decoded, by its actual variant.
///
/// The old code picked a Rust type from the declared column type and read
/// everything unlisted as text, which failed for DECIMAL, MONEY,
/// uniqueidentifier, varbinary, time and xml and turned them into NULL. A
/// database tab writes back whole rows, so a save then wrote that NULL over
/// the real value. The match has no catch-all on purpose: a variant a future
/// driver adds fails to compile instead of reading as NULL.
fn tds_cell(data: &tiberius::ColumnData<'static>, offset_as_timestamp: bool) -> CellValue {
    use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Timelike};
    use tiberius::{ColumnData as D, FromSql};
    let cell = match data {
        D::U8(v) => v.map(|x| CellValue::Int(x.into())),
        D::I16(v) => v.map(|x| CellValue::Int(x.into())),
        D::I32(v) => v.map(|x| CellValue::Int(x.into())),
        D::I64(v) => v.map(CellValue::Int),
        D::F32(v) => v.map(|x| CellValue::Float(crate::data::f32_number(x))),
        // FLOAT, and MONEY / SMALLMONEY, which the driver decodes as f64.
        D::F64(v) => v.map(CellValue::Float),
        D::Bit(v) => v.map(CellValue::Bool),
        D::String(v) => v.as_ref().map(|s| CellValue::String(s.to_string())),
        // SQL Server prints a GUID in capitals.
        D::Guid(v) => v.map(|g| CellValue::String(g.to_string().to_uppercase())),
        D::Binary(v) => v.as_ref().map(|b| CellValue::Binary(b.to_vec())),
        // Every digit: a DECIMAL has no f64 representation.
        D::Numeric(v) => v.map(|n| crate::data::decimal::server_decimal_cell(&numeric_text(n))),
        D::Xml(v) => v.as_ref().map(|x| CellValue::String(x.to_string())),
        D::Date(_) => NaiveDate::from_sql(data)
            .ok()
            .flatten()
            .map(|d| CellValue::Date(d.format("%Y-%m-%d").to_string())),
        // Increments of 10^-scale seconds; scale is 0..=7.
        D::Time(v) => {
            v.map(|t| CellValue::Time(t.increments() as i64 * 10i64.pow(9 - u32::from(t.scale()))))
        }
        D::DateTime2(_) | D::SmallDateTime(_) => NaiveDateTime::from_sql(data)
            .ok()
            .flatten()
            .map(|d| CellValue::DateTime(super::datetime_text(&d))),
        // DATETIME counts in 1/300 s. SQL Server prints it to the millisecond
        // and refuses a DATETIME literal with more digits, so a save of the
        // exact 3.333 ms would fail.
        D::DateTime(_) => NaiveDateTime::from_sql(data).ok().flatten().map(|d| {
            let ms = (d.nanosecond() + 500_000) / 1_000_000;
            let whole = d.with_nanosecond(0).unwrap_or(d);
            let d = whole + chrono::Duration::milliseconds(ms.into());
            CellValue::DateTime(super::datetime_text(&d))
        }),
        // Text with its own offset by default: the column stores the offset,
        // so a save writes it back. As a timestamp (the connection's choice,
        // `DbConnection::datetimeoffset_as_timestamp`) it is the moment in
        // UTC, which SQL Server reads back as +00:00: the same moment.
        D::DateTimeOffset(_) => DateTime::<FixedOffset>::from_sql(data)
            .ok()
            .flatten()
            .map(|d| {
                if offset_as_timestamp {
                    CellValue::DateTime(super::datetime_text(&d.naive_utc()))
                } else {
                    CellValue::String(format!(
                        "{} {}",
                        super::datetime_text(&d.naive_local()),
                        d.format("%:z")
                    ))
                }
            }),
    };
    cell.unwrap_or(CellValue::Null)
}

/// A DECIMAL as SQL Server prints it: `99.50`, `-0.000123`, and `123` with
/// no point when the scale is 0 (the driver's own Display writes `123.0`).
fn numeric_text(n: tiberius::numeric::Numeric) -> String {
    if n.scale() == 0 {
        n.int_part().to_string()
    } else {
        n.to_string()
    }
}

impl DbConnector for MssqlConnector {
    fn engine(&self) -> super::DbEngine {
        super::DbEngine::Mssql
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        self.string_column_query(
            "SELECT name FROM sys.schemas \
             WHERE name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest', \
             'db_owner', 'db_accessadmin', 'db_securityadmin', 'db_ddladmin', \
             'db_backupoperator', 'db_datareader', 'db_datawriter', \
             'db_denydatareader', 'db_denydatawriter') \
             ORDER BY name",
            "listing schemas",
        )
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        Ok(super::overview::names_only(
            self.list_tables_with_kind(catalog, schema)?,
        ))
    }

    /// Tables and views: `sys.tables` alone left every view out of the tree.
    fn list_tables_with_kind(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<Vec<(String, super::overview::TableKind)>> {
        let quoted = schema.replace('\'', "''");
        let rows = runtime()
            .block_on(async {
                let stream = self
                    .client
                    .simple_query(format!(
                        "SELECT o.name, CASE WHEN o.type = 'V' THEN 'VIEW' ELSE 'TABLE' END \
                         FROM sys.objects o JOIN sys.schemas s ON o.schema_id = s.schema_id \
                         WHERE s.name = '{quoted}' AND o.type IN ('U', 'V') ORDER BY o.name"
                    ))
                    .await?;
                stream.into_first_result().await
            })
            .with_context(|| format!("listing tables on '{}'", self.conn_label))?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let name = r.get::<&str, _>(0)?.to_string();
                let kind = r.get::<&str, _>(1).unwrap_or("");
                Some((name, super::overview::TableKind::of_type(kind)))
            })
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
        super::batches::every_batch(batch_rows, sink, |cap, size, sink| {
            self.read(sql, cap, size, sink)
        })
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        self.ensure_alive()?;
        // tiberius' `execute` goes through sp_executesql, which requires
        // BEGIN/COMMIT to balance *within one call* - so transaction control
        // must run as a plain batch instead.
        let first = sql
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        if matches!(first.as_str(), "BEGIN" | "COMMIT" | "ROLLBACK") {
            runtime()
                .block_on(async {
                    let stream = self.client.simple_query(sql).await?;
                    stream.into_results().await
                })
                .with_context(|| format!("executing on '{}'", self.conn_label))?;
            return Ok(0);
        }
        let result = runtime()
            .block_on(self.client.execute(sql, &[]))
            .with_context(|| format!("executing on '{}'", self.conn_label))?;
        Ok(result.total())
    }

    fn write_table(
        &mut self,
        catalog: Option<&str>,
        schema: &str,
        table: &str,
        mode: DbWriteMode,
        data: &DataTable,
    ) -> Result<DbWriteReport> {
        self.ensure_alive()?;
        super::reject_catalog(self.engine(), catalog)?;
        super::write_table_generic(
            self,
            super::DbEngine::Mssql,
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
        let killed = self.killed.clone();
        Some(Box::new(move || {
            killed.cancel();
            // No SSH credential needed: `conn` is the copy `db::connect` built,
            // so it already carries the open tunnel's port and reuses it.
            super::kill_via_new_connection(conn.clone(), secret.clone(), None, session_id.clone());
        }))
    }
}

/// Map a TDS column type to the Arrow-name strings Octa uses.
fn tds_type_to_arrow(t: tiberius::ColumnType, offset_as_timestamp: bool) -> &'static str {
    use tiberius::ColumnType::*;
    match t {
        Int1 | Int2 | Int4 | Int8 | Intn => "Int64",
        Float4 | Float8 | Floatn => "Float64",
        // Exact decimals, sized from the values by `settle_server_decimals`.
        // MONEY reaches Octa as the driver's f64, exact to about 15 digits;
        // typed a decimal, it sums by the digits shown.
        Decimaln | Numericn | Money | Money4 => crate::data::decimal::SERVER_DECIMAL,
        Bit | Bitn => "Boolean",
        Daten => "Date32",
        Timen => "Time64(ns)",
        Datetime | Datetime2 | Datetime4 | Datetimen => "Timestamp(Microsecond, None)",
        DatetimeOffsetn if offset_as_timestamp => "Timestamp(Microsecond, None)",
        BigVarBin | BigBinary | Image => "Binary",
        // By default DATETIMEOFFSET as text with its offset (see `tds_cell`),
        // with the strings, GUIDs, times and xml.
        _ => "Utf8",
    }
}

#[cfg(test)]
#[path = "mssql_tests.rs"]
mod tests;
