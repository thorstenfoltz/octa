//! SAP HANA connector (`hdbconnect`, a pure Rust driver, synchronous), so
//! nothing from SAP has to be installed beside Octa. SQL goes to the server
//! verbatim (HANA SQL).
//!
//! The Database field names the tenant database (`HXE`, or empty for HANA
//! Cloud and a single-tenant server); the default schema is the user's own,
//! as on Oracle. HANA folds unquoted names to upper case.
//!
//! Transactions: the driver commits each statement unless told otherwise, so
//! `BEGIN` switches that off and `COMMIT` / `ROLLBACK` end the transaction and
//! switch it back on (Oracle's connector answers `BEGIN` the same way). DDL
//! commits on HANA, which `write_back::rechecks_after_alter` knows.

use anyhow::{Context, Result};
use hdbconnect::{Connection, HdbError, HdbValue, ServerCerts, TypeId};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::{DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, ServerError, auth};

pub struct HanaConnector {
    conn: Connection,
    conn_label: String,
    /// The server-side connection id, for a cancel from a second connection.
    session_id: Option<String>,
    /// The connection settings plus their secret, so the cancel can open a
    /// throwaway connection (both are in memory for the connector's life).
    reconnect: (DbConnection, Option<String>),
}

impl HanaConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let password = auth::resolve_password(conn, stored)?;
        // The driver builds its rustls config with the process-wide provider.
        super::tls::install_default_provider();
        let mode = super::tls::effective_mode(conn);
        let first = open(conn, &password, mode);
        let hdb = match first {
            // prefer: a server without TLS is read in the clear.
            Err(_) if mode == super::tls::TlsMode::Prefer => {
                open(conn, &password, super::tls::TlsMode::Disable)
            }
            other => other,
        }
        .with_context(|| format!("connecting to {}", conn.target_text()))
        .map_err(super::tls::certificate_hint)?;
        let session_id = hdb.id().ok().map(|id| id.to_string());
        Ok(Self {
            conn: hdb,
            conn_label: conn.name.clone(),
            session_id,
            reconnect: (conn.clone(), stored.map(str::to_string)),
        })
    }
}

fn open(conn: &DbConnection, password: &str, mode: super::tls::TlsMode) -> Result<Connection> {
    use super::tls::TlsMode;
    let (host, port) = conn.dial_target();
    let mut params = hdbconnect::ConnectParamsBuilder::new();
    params
        .hostname(host)
        .port(port)
        .dbuser(conn.username.trim())
        .password(password);
    let tenant = conn.database.trim();
    if !tenant.is_empty() {
        params.dbname(tenant);
    }
    match mode {
        TlsMode::Disable => {}
        TlsMode::Prefer | TlsMode::Require => {
            params.tls_without_server_verification();
        }
        // The driver checks a certificate's name whenever it checks the
        // certificate, so verify-ca is not offered (`TlsMode::offered`).
        TlsMode::VerifyCa | TlsMode::VerifyFull => match conn.tls.ca_path() {
            Some(file) => {
                let pem = std::fs::read_to_string(&file)
                    .with_context(|| format!("reading the CA file {}", file.display()))?;
                params.tls_with(ServerCerts::Direct(pem));
            }
            None => {
                params.tls_with(ServerCerts::RootCertificates);
            }
        },
    }
    let params = params.build().map_err(hdb_error)?;
    let hdb = Connection::new(params).map_err(hdb_error)?;
    hdb.set_application("Octa").ok();
    Ok(hdb)
}

/// A server's own error named as the server's.
fn hdb_error(e: HdbError) -> anyhow::Error {
    match e.server_error() {
        Some(s) => ServerError(s.to_string()).into(),
        None => anyhow::anyhow!(e),
    }
}

/// The Arrow-name type Octa gives a HANA column.
fn arrow_type(t: TypeId) -> &'static str {
    match t {
        TypeId::TINYINT | TypeId::SMALLINT | TypeId::INT | TypeId::BIGINT => "Int64",
        TypeId::DECIMAL | TypeId::FIXED8 | TypeId::FIXED12 | TypeId::FIXED16 => {
            crate::data::decimal::SERVER_DECIMAL
        }
        TypeId::REAL | TypeId::DOUBLE => "Float64",
        TypeId::BOOLEAN => "Boolean",
        TypeId::DAYDATE => "Date32",
        TypeId::LONGDATE | TypeId::SECONDDATE => "Timestamp(Microsecond, None)",
        TypeId::SECONDTIME => "Time64(Microsecond)",
        TypeId::BINARY
        | TypeId::VARBINARY
        | TypeId::BLOB
        | TypeId::BLOCATOR
        | TypeId::BSTRING
        | TypeId::GEOMETRY
        | TypeId::POINT => "Binary",
        _ => "Utf8",
    }
}

/// One HANA value as a cell. Exhaustive, so a variant a newer driver adds
/// fails to compile here rather than reading as NULL.
fn cell(v: HdbValue<'static>) -> Result<CellValue> {
    Ok(match v {
        HdbValue::NULL => CellValue::Null,
        HdbValue::TINYINT(i) => CellValue::Int(i.into()),
        HdbValue::SMALLINT(i) => CellValue::Int(i.into()),
        HdbValue::INT(i) => CellValue::Int(i.into()),
        HdbValue::BIGINT(i) => CellValue::Int(i),
        HdbValue::DECIMAL(d) => crate::data::decimal::server_decimal_cell(&d.to_string()),
        HdbValue::REAL(f) => CellValue::Float(crate::data::f32_number(f)),
        HdbValue::DOUBLE(f) => CellValue::Float(f),
        HdbValue::BOOLEAN(b) => CellValue::Bool(b),
        HdbValue::STRING(s) => CellValue::String(s),
        HdbValue::STR(s) => CellValue::String(s.to_string()),
        HdbValue::DBSTRING(b) => CellValue::String(String::from_utf8_lossy(&b).into_owned()),
        HdbValue::BINARY(b) | HdbValue::GEOMETRY(b) | HdbValue::POINT(b) => CellValue::Binary(b),
        HdbValue::SYNC_CLOB(c) => CellValue::String(c.into_string().map_err(hdb_error)?),
        HdbValue::SYNC_NCLOB(c) => CellValue::String(c.into_string().map_err(hdb_error)?),
        HdbValue::SYNC_BLOB(b) => CellValue::Binary(b.into_bytes().map_err(hdb_error)?),
        // Only ever sent to the server, never read from it.
        HdbValue::SYNC_LOBSTREAM(_) => CellValue::Null,
        // An ARRAY column: its elements as text in HANA's own brackets.
        HdbValue::ARRAY(items) => CellValue::Nested(format!(
            "[{}]",
            items
                .into_iter()
                .map(|v| cell(v).map(|c| c.to_string()))
                .collect::<Result<Vec<_>>>()?
                .join(", ")
        )),
        // `2024-01-02T03:04:05.1234567`: seven fraction digits, 100 ns.
        HdbValue::LONGDATE(d) => datetime_cell(&d.to_string()),
        HdbValue::SECONDDATE(d) => datetime_cell(&d.to_string()),
        HdbValue::DAYDATE(d) => CellValue::Date(d.to_string()),
        HdbValue::SECONDTIME(t) => {
            let text = t.to_string();
            crate::data::times::typed_cell("Time64(Microsecond)", &text)
                .unwrap_or(CellValue::String(text))
        }
    })
}

fn datetime_cell(text: &str) -> CellValue {
    chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
        .map(|d| CellValue::DateTime(super::datetime_text(&d)))
        .unwrap_or_else(|_| CellValue::String(text.to_string()))
}

/// HANA wants a FROM: a bare `SELECT 1` (Test connection) reads DUMMY.
fn with_from(sql: &str) -> std::borrow::Cow<'_, str> {
    let upper = sql.trim().to_ascii_uppercase();
    if upper.starts_with("SELECT ") && !upper.split_whitespace().any(|w| w == "FROM") {
        format!("{} FROM DUMMY", sql.trim().trim_end_matches(';')).into()
    } else {
        sql.into()
    }
}

impl HanaConnector {
    /// Run `sql` once and hand its rows to `sink` in batches of `size`, up
    /// to `cap` rows; the driver fetches the result set as it is read.
    fn read(
        &mut self,
        sql: &str,
        cap: usize,
        size: usize,
        sink: super::batches::Sink<'_>,
    ) -> Result<()> {
        let sql = with_from(sql);
        let mut response = self
            .conn
            .statement(sql.as_ref())
            .map_err(hdb_error)
            .with_context(|| format!("querying '{}'", self.conn_label))?;
        let mut out = super::batches::Batches::new(cap, size, sink);
        // A statement without a result set (DML from the SQL panel) answers
        // with an empty table, as the other engines do.
        let Ok(mut rs) = response.get_result_set() else {
            return out.finish();
        };
        out.columns = rs
            .metadata()
            .iter()
            .map(|f| ColumnInfo {
                name: f.displayname().to_string(),
                data_type: arrow_type(f.type_id()).to_string(),
            })
            .collect();
        while !out.done()
            && let Some(row) = rs.next_row().map_err(hdb_error)?
        {
            out.rows.push(row.map(cell).collect::<Result<Vec<_>>>()?);
            out.settle()?;
        }
        out.finish()
    }
}

impl DbConnector for HanaConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::Hana
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        let t = self.query(
            "SELECT SCHEMA_NAME FROM SYS.SCHEMAS WHERE HAS_PRIVILEGES = 'TRUE' \
             AND SCHEMA_NAME NOT LIKE '\\_SYS%' ESCAPE '\\' ORDER BY SCHEMA_NAME",
        )?;
        Ok(t.rows
            .iter()
            .filter_map(|r| r.first().map(|c| c.to_string()))
            .collect())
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
        let s = schema.replace('\'', "''");
        let t = self.query(&format!(
            "SELECT TABLE_NAME AS NAME, 'TABLE' AS KIND FROM SYS.TABLES WHERE SCHEMA_NAME = '{s}' \
             UNION ALL SELECT VIEW_NAME, 'VIEW' FROM SYS.VIEWS WHERE SCHEMA_NAME = '{s}' ORDER BY 1"
        ))?;
        Ok(super::overview::named_kinds(&t))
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
        let word = sql.trim().trim_end_matches(';').to_ascii_uppercase();
        match word.as_str() {
            // HANA has no BEGIN: a transaction is the driver not committing.
            "BEGIN" | "BEGIN TRANSACTION" | "START TRANSACTION" => {
                self.conn.set_auto_commit(false).map_err(hdb_error)?;
                return Ok(0);
            }
            "COMMIT" => {
                let r = self.conn.commit().map_err(hdb_error);
                self.conn.set_auto_commit(true).map_err(hdb_error)?;
                r.context("committing")?;
                return Ok(0);
            }
            "ROLLBACK" => {
                let r = self.conn.rollback().map_err(hdb_error);
                self.conn.set_auto_commit(true).map_err(hdb_error)?;
                r.context("rolling back")?;
                return Ok(0);
            }
            _ => {}
        }
        let mut response = self
            .conn
            .statement(sql)
            .map_err(hdb_error)
            .with_context(|| format!("executing on '{}'", self.conn_label))?;
        Ok(response
            .get_affected_rows()
            .map(|n| n.iter().sum::<usize>() as u64)
            .unwrap_or(0))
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
        super::write_table_generic(self, DbEngine::Hana, None, schema, table, mode, data)
    }

    fn cancel_handle(&self) -> Option<Box<dyn Fn() + Send>> {
        let session = self.session_id.clone()?;
        let (conn, secret) = self.reconnect.clone();
        Some(Box::new(move || {
            let (conn, secret, session) = (conn.clone(), secret.clone(), session.clone());
            std::thread::spawn(move || {
                super::kill_via_new_connection(conn, secret, None, session);
            });
        }))
    }
}

#[cfg(test)]
#[path = "hana_tests.rs"]
mod tests;
