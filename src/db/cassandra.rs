//! Apache Cassandra connector, through the ScyllaDB driver (`scylla`, pure
//! Rust, CQL protocol v4), so ScyllaDB, Amazon Keyspaces and YugabyteDB's
//! YCQL answer too. CQL goes to the server verbatim.
//!
//! CQL reads like SQL but is not: no joins, no subquery, no OFFSET, and a
//! filter or a grouping only on a table's key columns. So the analyses stay
//! on the loaded rows (`DbEngine::pushes_down`), a tab is not edited
//! (`DbEngine::edits_rows`), and the few statements Octa writes for any
//! engine are read here: a page from [`super::paged_sql`] is read by skipping
//! rows, and a full read pages through the driver.
//!
//! Writing appends rows only: CQL cannot create a table without a primary key
//! Octa has no way to choose, and an INSERT of an existing key replaces that
//! row, which the docs say.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use futures_util::TryStreamExt;
use scylla::client::session::Session;
use scylla::client::session_builder::SessionBuilder;
use scylla::cluster::metadata::{ColumnType, NativeType};
use scylla::errors::{
    ExecutionError, NextPageError, NextRowError, PagerExecutionError, PrepareError,
    RequestAttemptError, RequestError,
};
use scylla::statement::unprepared::Statement;
use scylla::value::{CqlValue, Row};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::overview::{TableKind, names_only};
use super::{
    DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, Refusal, ServerError, auth,
    runtime,
};

/// Rows per page the driver asks for.
const PAGE_ROWS: i32 = 5_000;

/// Keyspaces Cassandra keeps for itself, left out of the listing.
const SYSTEM_KEYSPACES: &[&str] = &[
    "system",
    "system_auth",
    "system_distributed",
    "system_schema",
    "system_traces",
    "system_views",
    "system_virtual_schema",
];

pub struct CassandraConnector {
    session: Session,
    conn_label: String,
}

impl CassandraConnector {
    /// Connect to the contact points in `conn.host` (comma-separated), each
    /// on `conn.port`, encrypted as the SSL mode says. `prefer` tries TLS and
    /// falls back to plain text when the node does not speak it.
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let password = if conn.username.trim().is_empty() {
            None
        } else {
            Some(auth::resolve_password(conn, stored)?)
        };
        let mode = super::tls::effective_mode(conn);
        let tls = match mode {
            super::tls::TlsMode::Disable => None,
            _ => Some(Arc::new(super::tls::client_config(&conn.tls, mode)?)),
        };
        let first = open(conn, password.as_deref(), tls.clone());
        let session = match first {
            Err(_) if mode == super::tls::TlsMode::Prefer => open(conn, password.as_deref(), None),
            other => other,
        }
        .with_context(|| format!("connecting to {}", conn.target_text()))
        .map_err(super::tls::certificate_hint)?;
        Ok(Self {
            session,
            conn_label: conn.name.clone(),
        })
    }

    /// Every row of `cql`, page by page, each page handed to `each`; stops
    /// when `each` says so.
    fn stream(
        &self,
        cql: &str,
        mut each: impl FnMut(&[ColumnInfo], Vec<CellValue>) -> Result<bool>,
    ) -> Result<Vec<ColumnInfo>> {
        runtime()
            .block_on(async {
                let statement = Statement::new(cql).with_page_size(PAGE_ROWS);
                let pager = self
                    .session
                    .query_iter(statement, &[])
                    .await
                    .map_err(pager_error)?;
                let types: Vec<ColumnType<'static>> = pager
                    .column_specs()
                    .iter()
                    .map(|s| s.typ().clone().into_owned())
                    .collect();
                let columns: Vec<ColumnInfo> = pager
                    .column_specs()
                    .iter()
                    .zip(&types)
                    .map(|(s, t)| ColumnInfo {
                        name: s.name().to_string(),
                        data_type: arrow_type(t).to_string(),
                    })
                    .collect();
                let mut rows = pager.rows_stream::<Row>().map_err(|e| anyhow::anyhow!(e))?;
                while let Some(row) = rows.try_next().await.map_err(next_row_error)? {
                    let cells = row
                        .columns
                        .into_iter()
                        .map(|v| v.map_or(CellValue::Null, cell))
                        .collect();
                    if !each(&columns, cells)? {
                        break;
                    }
                }
                Ok::<_, anyhow::Error>(columns)
            })
            .with_context(|| format!("querying '{}'", self.conn_label))
    }

    /// The first `limit` rows of `cql` after `skip`, up to the load cap.
    fn read(&self, cql: &str, skip: usize, limit: usize) -> Result<DataTable> {
        let cap = limit.min(crate::formats::initial_load_rows());
        let mut table = DataTable::empty();
        let mut seen = 0usize;
        table.columns = self.stream(cql, |_, row| {
            seen += 1;
            if seen > skip {
                table.rows.push(row);
            }
            Ok(table.rows.len() < cap)
        })?;
        crate::data::times::settle_interval_columns(&mut table);
        Ok(table)
    }

    /// The CQL type of every column of `keyspace.table`, by name, from the
    /// prepared INSERT the append writes with.
    fn insert_statement(
        &self,
        keyspace: &str,
        table: &str,
        columns: &[String],
    ) -> Result<(
        scylla::statement::prepared::PreparedStatement,
        Vec<ColumnType<'static>>,
    )> {
        let q = |s: &str| DbEngine::Cassandra.quote_ident(s);
        let cql = format!(
            "INSERT INTO {}.{} ({}) VALUES ({})",
            q(keyspace),
            q(table),
            columns.iter().map(|c| q(c)).collect::<Vec<_>>().join(", "),
            vec!["?"; columns.len()].join(", ")
        );
        let prepared = runtime()
            .block_on(self.session.prepare(cql))
            .map_err(prepare_error)
            .context("preparing the insert")?;
        let types = prepared
            .get_variable_col_specs()
            .iter()
            .map(|s| s.typ().clone().into_owned())
            .collect();
        Ok((prepared, types))
    }
}

/// Every node the driver learns of, reached through the one address that is
/// known to work. The driver connects to the addresses the nodes announce,
/// which through a jump host, a Connect via address or a mapped container
/// port are not reachable (a refused connection after a good first one).
struct OneAddress(std::net::SocketAddr);

#[async_trait::async_trait]
impl scylla::policies::address_translator::AddressTranslator for OneAddress {
    async fn translate_address(
        &self,
        _peer: &scylla::policies::address_translator::UntranslatedPeer,
    ) -> Result<std::net::SocketAddr, scylla::errors::TranslationError> {
        Ok(self.0)
    }
}

/// The contact points: the dial target alone through a tunnel or Connect via,
/// else each comma-separated host on `conn.port` unless it names its own.
fn contact_points(conn: &DbConnection) -> Vec<String> {
    if conn.is_tunnelled()
        || conn
            .tls
            .connect_via
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
    {
        let (host, port) = conn.dial_target();
        return vec![format!("{}:{port}", super::rest::url_host(host.trim()))];
    }
    conn.host
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(|h| {
            if h.contains(':') && !h.starts_with('[') && h.matches(':').count() == 1 {
                h.to_string()
            } else {
                format!("{}:{}", super::rest::url_host(h), conn.port)
            }
        })
        .collect()
}

fn open(
    conn: &DbConnection,
    password: Option<&str>,
    tls: Option<Arc<rustls::ClientConfig>>,
) -> Result<Session> {
    let nodes = contact_points(conn);
    let mut builder = SessionBuilder::new()
        .known_nodes(&nodes)
        .connection_timeout(std::time::Duration::from_secs(10));
    // One address given: every node is reached through it, so a cluster
    // behind a jump host or a mapped port works (all requests then go to
    // that node, which forwards them). Two or more: the driver reaches each
    // node at the address it announces, as it is built to.
    if let [only] = nodes.as_slice() {
        use std::net::ToSocketAddrs;
        let addr = only
            .to_socket_addrs()
            .with_context(|| format!("looking up {only}"))?
            .next()
            .with_context(|| format!("{only} has no address"))?;
        builder = builder.address_translator(Arc::new(OneAddress(addr)));
    }
    if let Some(password) = password {
        builder = builder.user(conn.username.trim(), password);
    }
    if let Some(tls) = tls {
        builder = builder.tls_context(Some(tls));
    }
    let keyspace = conn.database.trim();
    if !keyspace.is_empty() {
        // Case-sensitive: the name as the server lists it.
        builder = builder.use_keyspace(keyspace, true);
    }
    runtime()
        .block_on(builder.build())
        .map_err(|e| anyhow::anyhow!(e))
}

/// A server's refusal said so, so the label names the server.
fn attempt(e: &RequestAttemptError) -> Option<String> {
    matches!(e, RequestAttemptError::DbError(..)).then(|| e.to_string())
}

fn execution_error(e: ExecutionError) -> anyhow::Error {
    let said = match &e {
        ExecutionError::LastAttemptError(a) => attempt(a),
        ExecutionError::PrepareError(PrepareError::AllAttemptsFailed { first_attempt }) => {
            attempt(first_attempt)
        }
        _ => None,
    };
    said.map_or_else(|| anyhow::anyhow!(e), |s| ServerError(s).into())
}

fn prepare_error(e: PrepareError) -> anyhow::Error {
    let said = match &e {
        PrepareError::AllAttemptsFailed { first_attempt } => attempt(first_attempt),
        _ => None,
    };
    said.map_or_else(|| anyhow::anyhow!(e), |s| ServerError(s).into())
}

fn next_page_said(e: &NextPageError) -> Option<String> {
    match e {
        NextPageError::RequestFailure(RequestError::LastAttemptError(a)) => attempt(a),
        _ => None,
    }
}

fn pager_error(e: PagerExecutionError) -> anyhow::Error {
    let said = match &e {
        PagerExecutionError::PrepareError(PrepareError::AllAttemptsFailed { first_attempt }) => {
            attempt(first_attempt)
        }
        PagerExecutionError::NextPageError(p) => next_page_said(p),
        _ => None,
    };
    said.map_or_else(|| anyhow::anyhow!(e), |s| ServerError(s).into())
}

fn next_row_error(e: NextRowError) -> anyhow::Error {
    let said = match &e {
        NextRowError::NextPageError(p) => next_page_said(p),
        _ => None,
    };
    said.map_or_else(|| anyhow::anyhow!(e), |s| ServerError(s).into())
}

/// The Arrow-name type Octa gives a CQL column.
fn arrow_type(t: &ColumnType<'_>) -> &'static str {
    match t {
        ColumnType::Native(n) => match n {
            NativeType::Ascii
            | NativeType::Text
            | NativeType::Inet
            | NativeType::Uuid
            | NativeType::Timeuuid => "Utf8",
            NativeType::Boolean => "Boolean",
            NativeType::Blob => "Binary",
            NativeType::Counter
            | NativeType::Int
            | NativeType::BigInt
            | NativeType::SmallInt
            | NativeType::TinyInt => "Int64",
            // Whole numbers of any size: an exact decimal sized from the values.
            NativeType::Varint | NativeType::Decimal => crate::data::decimal::SERVER_DECIMAL,
            NativeType::Double | NativeType::Float => "Float64",
            NativeType::Date => "Date32",
            NativeType::Timestamp => "Timestamp(Microsecond, None)",
            NativeType::Time => "Time64(Nanosecond)",
            NativeType::Duration => "Duration(Nanosecond)",
            // A type a newer driver adds is shown as text, never NULL.
            _ => "Utf8",
        },
        // Collections, tuples, vectors and user types are shown as their CQL
        // literal text.
        _ => "Utf8",
    }
}

/// One CQL value as a cell.
fn cell(v: CqlValue) -> CellValue {
    use chrono::{DateTime, Duration, NaiveDate};
    match v {
        CqlValue::Ascii(s) | CqlValue::Text(s) => CellValue::String(s),
        CqlValue::Boolean(b) => CellValue::Bool(b),
        CqlValue::Blob(b) => CellValue::Binary(b),
        CqlValue::Counter(c) => CellValue::Int(c.0),
        CqlValue::Int(i) => CellValue::Int(i.into()),
        CqlValue::BigInt(i) => CellValue::Int(i),
        CqlValue::SmallInt(i) => CellValue::Int(i.into()),
        CqlValue::TinyInt(i) => CellValue::Int(i.into()),
        CqlValue::Double(f) => CellValue::Float(f),
        CqlValue::Float(f) => CellValue::Float(crate::data::f32_number(f)),
        CqlValue::Decimal(d) => {
            let (bytes, scale) = d.as_signed_be_bytes_slice_and_exponent();
            crate::data::decimal::server_decimal_cell(&scaled_text(bytes, scale))
        }
        CqlValue::Varint(v) => {
            crate::data::decimal::server_decimal_cell(&scaled_text(v.as_signed_bytes_be_slice(), 0))
        }
        // Days counted from 2^31 days before 1970-01-01.
        CqlValue::Date(d) => {
            let days = i64::from(d.0) - (1i64 << 31);
            NaiveDate::from_ymd_opt(1970, 1, 1)
                .and_then(|e| e.checked_add_signed(Duration::days(days)))
                .map_or_else(
                    || CellValue::String(format!("{days} days from 1970-01-01")),
                    |d| CellValue::Date(d.format("%Y-%m-%d").to_string()),
                )
        }
        CqlValue::Timestamp(ms) => DateTime::from_timestamp_millis(ms.0).map_or_else(
            || CellValue::String(ms.0.to_string()),
            |d| CellValue::DateTime(super::datetime_text(&d.naive_utc())),
        ),
        CqlValue::Time(t) => CellValue::Time(t.0),
        CqlValue::Duration(d) => {
            let ns = i64::from(d.days)
                .checked_mul(crate::data::times::NANOS_PER_DAY)
                .and_then(|n| n.checked_add(d.nanoseconds));
            match ns {
                // Months have no fixed length: those stay CQL's text.
                Some(ns) if d.months == 0 => CellValue::Duration(ns),
                _ => CellValue::String(duration_text(d.months, d.days, d.nanoseconds)),
            }
        }
        CqlValue::Inet(ip) => CellValue::String(ip.to_string()),
        CqlValue::Uuid(u) => CellValue::String(u.to_string()),
        CqlValue::Timeuuid(u) => CellValue::String(u.to_string()),
        CqlValue::Empty => CellValue::Null,
        other => CellValue::Nested(literal(&other)),
    }
}

/// A CQL duration in CQL's own spelling (`1mo2d3ns`), which it reads back.
fn duration_text(months: i32, days: i32, nanos: i64) -> String {
    let mut s = String::new();
    if months != 0 {
        s.push_str(&format!("{months}mo"));
    }
    if days != 0 {
        s.push_str(&format!("{days}d"));
    }
    if nanos != 0 || s.is_empty() {
        s.push_str(&format!("{nanos}ns"));
    }
    s
}

/// A value as CQL writes it in a literal: lists `[..]`, sets `{..}`, maps
/// `{k: v}`, tuples `(..)`, user types `{field: v}`, text in single quotes.
fn literal(v: &CqlValue) -> String {
    let join = |items: &[CqlValue]| items.iter().map(literal).collect::<Vec<_>>().join(", ");
    match v {
        CqlValue::List(items) | CqlValue::Vector(items) => format!("[{}]", join(items)),
        CqlValue::Set(items) => format!("{{{}}}", join(items)),
        CqlValue::Map(pairs) => format!(
            "{{{}}}",
            pairs
                .iter()
                .map(|(k, v)| format!("{}: {}", literal(k), literal(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        CqlValue::Tuple(items) => format!(
            "({})",
            items
                .iter()
                .map(|i| i.as_ref().map_or("null".to_string(), literal))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        CqlValue::UserDefinedType { fields, .. } => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(name, v)| format!(
                    "{name}: {}",
                    v.as_ref().map_or("null".to_string(), literal)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        CqlValue::Ascii(s) | CqlValue::Text(s) => format!("'{}'", s.replace('\'', "''")),
        CqlValue::Blob(b) => format!(
            "0x{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        ),
        CqlValue::Date(_) | CqlValue::Timestamp(_) | CqlValue::Time(_) | CqlValue::Inet(_) => {
            format!("'{}'", cell(v.clone()))
        }
        other => cell(other.clone()).to_string(),
    }
}

/// The decimal text of a big-endian two's-complement integer divided by
/// 10^`scale`, of any length (CQL's varint and decimal).
pub(super) fn scaled_text(bytes: &[u8], scale: i32) -> String {
    let negative = bytes.first().is_some_and(|b| b & 0x80 != 0);
    // The magnitude, big-endian.
    let mut mag: Vec<u8> = if negative {
        let mut inv: Vec<u8> = bytes.iter().map(|b| !b).collect();
        for b in inv.iter_mut().rev() {
            let (n, carry) = b.overflowing_add(1);
            *b = n;
            if !carry {
                break;
            }
        }
        inv
    } else {
        bytes.to_vec()
    };
    // Repeated division by ten over the base-256 digits.
    let mut digits = Vec::new();
    while mag.iter().any(|&b| b != 0) {
        let mut rem = 0u32;
        for b in mag.iter_mut() {
            let cur = (rem << 8) | u32::from(*b);
            *b = (cur / 10) as u8;
            rem = cur % 10;
        }
        digits.push(b'0' + rem as u8);
    }
    if digits.is_empty() {
        digits.push(b'0');
    }
    digits.reverse();
    let mut text = String::from_utf8(digits).unwrap_or_default();
    if scale > 0 {
        let scale = scale as usize;
        if text.len() <= scale {
            text = format!("{}{text}", "0".repeat(scale - text.len() + 1));
        }
        text.insert(text.len() - scale, '.');
    } else if scale < 0 && text != "0" {
        text.push_str(&"0".repeat(scale.unsigned_abs() as usize));
    }
    if negative && text.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        text.insert(0, '-');
    }
    text
}

/// The primary key out of `column_name, kind, position` rows.
fn key_columns(t: &DataTable) -> Vec<String> {
    let mut key: Vec<(bool, i64, String)> = (0..t.row_count())
        .filter_map(|r| {
            let cell = |c| t.get(r, c).map(ToString::to_string);
            let kind = cell(1)?;
            let part = ["partition_key", "clustering"].contains(&kind.as_str());
            part.then_some((kind == "clustering", cell(2)?.parse().ok()?, cell(0)?))
        })
        .collect();
    key.sort();
    key.into_iter().map(|(.., name)| name).collect()
}

/// A cell as the CQL value a column of type `t` takes, for the append.
fn to_cql(c: &CellValue, t: &ColumnType<'_>) -> Result<Option<CqlValue>> {
    use scylla::value::{Counter, CqlDate, CqlDecimal, CqlTime, CqlTimestamp, CqlVarint};
    if matches!(c, CellValue::Null) {
        return Ok(None);
    }
    let text = c.to_string();
    let ColumnType::Native(n) = t else {
        bail!("Octa cannot write a value into a {t:?} column yet");
    };
    let int = || -> Result<i64> {
        match c {
            CellValue::Int(i) => Ok(*i),
            CellValue::Bool(b) => Ok(i64::from(*b)),
            _ => text
                .trim()
                .parse()
                .with_context(|| format!("'{text}' is no whole number")),
        }
    };
    let float = || -> Result<f64> {
        match c {
            CellValue::Float(f) => Ok(*f),
            CellValue::Int(i) => Ok(*i as f64),
            _ => text
                .trim()
                .parse()
                .with_context(|| format!("'{text}' is no number")),
        }
    };
    let timestamp_ms = || -> Result<i64> {
        let t = text.trim();
        let parsed = chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f")
            .or_else(|_| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.f"))
            .or_else(|_| {
                chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d")
                    .map(|d| d.and_hms_opt(0, 0, 0).unwrap_or_default())
            })
            .with_context(|| format!("'{t}' is no date and time"))?;
        Ok(parsed.and_utc().timestamp_millis())
    };
    Ok(Some(match n {
        NativeType::Ascii => CqlValue::Ascii(text),
        NativeType::Text => CqlValue::Text(text),
        NativeType::Boolean => CqlValue::Boolean(match c {
            CellValue::Bool(b) => *b,
            _ => matches!(
                text.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            ),
        }),
        NativeType::Blob => CqlValue::Blob(match c {
            CellValue::Binary(b) => b.clone(),
            _ => text.into_bytes(),
        }),
        NativeType::Counter => CqlValue::Counter(Counter(int()?)),
        NativeType::Int => CqlValue::Int(int()?.try_into().context("out of range for int")?),
        NativeType::BigInt => CqlValue::BigInt(int()?),
        NativeType::SmallInt => {
            CqlValue::SmallInt(int()?.try_into().context("out of range for smallint")?)
        }
        NativeType::TinyInt => {
            CqlValue::TinyInt(int()?.try_into().context("out of range for tinyint")?)
        }
        NativeType::Varint => CqlValue::Varint(CqlVarint::from_signed_bytes_be(
            int()?.to_be_bytes().to_vec(),
        )),
        NativeType::Decimal => {
            let exact = crate::data::decimal::Exact::parse(text.trim())
                .with_context(|| format!("'{text}' is no number"))?;
            let digits = exact.text();
            let (whole, frac) = digits.split_once('.').unwrap_or((&digits, ""));
            let unscaled: i128 = format!("{whole}{frac}")
                .parse()
                .with_context(|| format!("'{text}' has more digits than Octa writes"))?;
            CqlValue::Decimal(CqlDecimal::from_signed_be_bytes_and_exponent(
                unscaled.to_be_bytes().to_vec(),
                frac.len() as i32,
            ))
        }
        NativeType::Double => CqlValue::Double(float()?),
        NativeType::Float => CqlValue::Float(float()? as f32),
        NativeType::Date => {
            let d =
                chrono::NaiveDate::parse_from_str(text.trim().get(..10).unwrap_or(""), "%Y-%m-%d")
                    .with_context(|| format!("'{text}' is no date"))?;
            let days = (d - chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default())
                .num_days()
                + (1i64 << 31);
            CqlValue::Date(CqlDate(u32::try_from(days).context("date out of range")?))
        }
        NativeType::Timestamp => CqlValue::Timestamp(CqlTimestamp(timestamp_ms()?)),
        NativeType::Time => CqlValue::Time(CqlTime(match c {
            CellValue::Time(ns) => *ns,
            _ => crate::data::times::parse_time(text.trim())
                .with_context(|| format!("'{text}' is no time of day"))?,
        })),
        NativeType::Uuid => CqlValue::Uuid(text.trim().parse().context("not a UUID")?),
        NativeType::Inet => CqlValue::Inet(text.trim().parse().context("not an IP address")?),
        other => bail!("Octa cannot write a value into a {other:?} column yet"),
    }))
}

impl DbConnector for CassandraConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::Cassandra
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        let t = self.read(
            "SELECT keyspace_name FROM system_schema.keyspaces",
            0,
            usize::MAX,
        )?;
        let mut names: Vec<String> = t
            .rows
            .iter()
            .filter_map(|r| r.first().map(|c| c.to_string()))
            .filter(|n| !SYSTEM_KEYSPACES.contains(&n.as_str()))
            .collect();
        names.sort();
        Ok(names)
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        Ok(names_only(self.list_tables_with_kind(catalog, schema)?))
    }

    fn list_tables_with_kind(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<Vec<(String, TableKind)>> {
        let ks = schema.replace('\'', "''");
        let mut listed = Vec::new();
        for (kind, name, place) in [
            (TableKind::Table, "table_name", "tables"),
            (TableKind::View, "view_name", "views"),
        ] {
            let cql =
                format!("SELECT {name} FROM system_schema.{place} WHERE keyspace_name = '{ks}'");
            let t = self.read(&cql, 0, usize::MAX)?;
            let names = t.rows.iter().filter_map(|r| r.first());
            listed.extend(names.map(|c| (c.to_string(), kind)));
        }
        listed.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(listed)
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        // Test connection's `SELECT 1` is no CQL: a SELECT needs a FROM, and
        // a bare literal has no type there. Read the row every node has.
        if matches!(
            super::mongodb::parse_read(sql, ""),
            Some(super::mongodb::Read::Ping)
        ) {
            return self.read("SELECT release_version FROM system.local", 0, usize::MAX);
        }
        // A page Octa asked for: CQL has no OFFSET, so skip to it.
        match super::sql_builders::unwrap_page(sql) {
            Some((base, limit, offset)) => self.read(base, offset, limit),
            None => self.read(sql, 0, usize::MAX),
        }
    }

    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let mut batch: Vec<Vec<CellValue>> = Vec::new();
        let mut columns: Vec<ColumnInfo> = Vec::new();
        let flush = |columns: &[ColumnInfo],
                     rows: Vec<Vec<CellValue>>,
                     sink: &mut dyn FnMut(DataTable) -> Result<()>| {
            let mut t = DataTable::empty();
            t.columns = columns.to_vec();
            t.rows = rows;
            crate::data::times::settle_interval_columns(&mut t);
            sink(t)
        };
        let mut failed: Option<anyhow::Error> = None;
        let streamed = self.stream(sql, |cols, row| {
            if columns.is_empty() {
                columns = cols.to_vec();
            }
            batch.push(row);
            if batch.len() >= batch_rows
                && let Err(e) = flush(&columns, std::mem::take(&mut batch), sink)
            {
                failed = Some(e);
                return Ok(false);
            }
            Ok(true)
        })?;
        if let Some(e) = failed {
            return Err(e);
        }
        if !batch.is_empty() {
            flush(&streamed, batch, sink)?;
        }
        Ok(())
    }

    /// The primary key: partition columns first, then the clustering ones.
    fn own_key(&mut self, schema: &str, table: &str) -> Result<Vec<String>> {
        let lit = |s: &str| format!("'{}'", s.replace('\'', "''"));
        let t = self.query(&format!(
            "SELECT column_name, kind, position FROM system_schema.columns \
             WHERE keyspace_name = {} AND table_name = {}",
            lit(schema),
            lit(table)
        ))?;
        if t.row_count() == 0 {
            bail!("there is no table '{table}' in '{schema}'");
        }
        Ok(key_columns(&t))
    }

    fn present(&mut self, schema: &str, table: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let q = |s: &str| DbEngine::Cassandra.quote_ident(s);
        let key = self.own_key(schema, table)?;
        let at: Vec<usize> = key
            .iter()
            .filter_map(|k| data.columns.iter().position(|c| c.name == *k))
            .collect();
        let conditions: Vec<String> = key.iter().map(|k| format!("{} = ?", q(k))).collect();
        let cql = format!(
            "SELECT {} FROM {}.{} WHERE {}",
            q(&key[0]),
            q(schema),
            q(table),
            conditions.join(" AND ")
        );
        let prepared = runtime()
            .block_on(self.session.prepare(cql))
            .map_err(prepare_error)
            .context("preparing the lookup")?;
        let types: Vec<ColumnType<'static>> = prepared
            .get_variable_col_specs()
            .iter()
            .map(|s| s.typ().clone().into_owned())
            .collect();
        // ponytail: one lookup per row, like the writes after it.
        let mut present = HashSet::new();
        for r in 0..data.row_count() {
            let values: Vec<Option<CqlValue>> = at
                .iter()
                .zip(&types)
                .map(|(&c, t)| {
                    to_cql(data.get(r, c).unwrap_or(&CellValue::Null), t).with_context(|| {
                        format!("row {}, column '{}'", r + 1, data.columns[c].name)
                    })
                })
                .collect::<Result<_>>()?;
            let found = runtime()
                .block_on(self.session.execute_unpaged(&prepared, values))
                .map_err(execution_error)
                .with_context(|| format!("looking row {} up", r + 1))?;
            if found
                .into_rows_result()
                .is_ok_and(|rows| rows.rows_num() > 0)
            {
                present.insert(r);
            }
        }
        Ok(present)
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        runtime()
            .block_on(self.session.query_unpaged(sql, &[]))
            .map_err(execution_error)
            .with_context(|| format!("executing on '{}'", self.conn_label))?;
        // CQL reports no count of rows written.
        Ok(0)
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
        let update = match &mode {
            DbWriteMode::Update(key) => {
                Some(super::upsert::present_rows(self, schema, table, data, key)?)
            }
            _ => None,
        };
        if matches!(mode, DbWriteMode::Create | DbWriteMode::Replace) {
            return Err(Refusal(format!(
                "Octa did not send this to '{}', because Cassandra creates a table only with \
                 a primary key Octa cannot choose for you. Create the table first, then \
                 append to it.",
                self.conn_label
            ))
            .into());
        }
        let names: Vec<String> = data.columns.iter().map(|c| c.name.clone()).collect();
        let (prepared, types) = self.insert_statement(schema, table, &names)?;
        let mut written = 0usize;
        for r in 0..data.row_count() {
            let values: Vec<Option<CqlValue>> = (0..names.len())
                .map(|c| {
                    let value = data.get(r, c).unwrap_or(&CellValue::Null);
                    to_cql(value, &types[c])
                        .with_context(|| format!("row {}, column '{}'", r + 1, names[c]))
                })
                .collect::<Result<_>>()?;
            runtime()
                .block_on(self.session.execute_unpaged(&prepared, values))
                .map_err(execution_error)
                .with_context(|| format!("inserting row {}", r + 1))?;
            written += 1;
        }
        // An INSERT changes the row that has the key, in the given columns.
        if let Some(present) = update {
            return Ok(super::upsert::own_key_report(written, &present));
        }
        Ok(DbWriteReport {
            rows_written: written,
            created: false,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "cassandra_tests.rs"]
mod tests;
