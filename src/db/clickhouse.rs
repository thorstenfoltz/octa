//! ClickHouse connector over the HTTP interface (no native TCP client crate,
//! so this is a small hand-rolled `ureq` client). SQL is POSTed verbatim;
//! SELECTs ask for `FORMAT JSONCompact` and parse the `meta`/`data` envelope.
//!
//! ClickHouse has no classic multi-statement transactions, so `execute`
//! swallows `BEGIN`/`COMMIT`/`ROLLBACK` as no-ops (this lets the shared
//! `write_table_generic` drive INSERTs; writes are therefore non-atomic).

use anyhow::{Context, Result};
use serde_json::Value;

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::{DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport};

/// The in-flight statement's query id, shared between `post` and the cancel
/// closure spawned by `cancel_handle`. A local copy of the shape in
/// `rest.rs`'s `InFlight`: this connector is a hand-rolled `ureq` client, not
/// a `RestClient` user, so it does not pull in that module for one small type.
#[derive(Clone, Default)]
struct InFlight(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl InFlight {
    fn set(&self, id: &str) {
        *self.0.lock().unwrap() = Some(id.to_string());
    }

    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }

    fn get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

pub struct ClickHouseConnector {
    agent: ureq::Agent,
    base_url: String,
    user: String,
    key: String,
    database: String,
    conn_label: String,
    in_flight: InFlight,
    /// A connection without "Allow writes": every request carries
    /// `readonly=1`, so the server refuses any write. Cleared when the server
    /// says the user is read-only already (see `post`).
    read_only: std::cell::Cell<bool>,
}

/// Where requests go. A bare host is HTTPS on every port, since every request
/// carries the password; through a jump host it stays plain HTTP unless on
/// 443 or 8443, as SSH already encrypts the way (over HTTPS the certificate is
/// then checked against the tunnel's end, which is documented). A host
/// written with its scheme keeps it, and Port is added when it names none.
fn address(conn: &DbConnection) -> String {
    let host = conn.host.trim().trim_end_matches('/');
    let typed = [("https", "https://"), ("http", "http://")]
        .into_iter()
        .find_map(|(scheme, prefix)| host.strip_prefix(prefix).map(|rest| (scheme, rest)));
    match typed {
        Some((scheme, rest)) if !conn.is_tunnelled() => {
            let authority = rest.split('/').next().unwrap_or(rest);
            let has_port = authority
                .rsplit_once(':')
                .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
            if has_port {
                format!("{scheme}://{authority}/")
            } else {
                format!("{scheme}://{authority}:{}/", conn.port)
            }
        }
        _ => {
            let scheme = match typed {
                Some((scheme, _)) => scheme,
                None if conn.is_tunnelled() && !matches!(conn.port, 443 | 8443) => "http",
                None => "https",
            };
            let (dial_host, dial_port) = conn.dial_target();
            let dial_host = super::rest::url_host(dial_host.trim());
            format!("{scheme}://{dial_host}:{dial_port}/")
        }
    }
}

impl ClickHouseConnector {
    /// Build the HTTP client. `stored` is the keyring secret (password).
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let key = super::auth::resolve_password(conn, stored).unwrap_or_default();
        let base_url = address(conn);
        let secret = (!key.is_empty()).then_some("the password");
        super::rest::refuse_secret_over_http(conn, &base_url, secret)?;
        Ok(Self {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base_url,
            user: conn.username.clone(),
            key,
            database: conn.database.clone(),
            conn_label: conn.name.clone(),
            in_flight: InFlight::default(),
            read_only: std::cell::Cell::new(!conn.allow_writes),
        })
    }

    /// POST `sql` to the HTTP endpoint and return the response body text,
    /// erroring on any non-2xx (ClickHouse puts the message in the body).
    /// Tags the request with a fresh query id so `cancel_handle` can `KILL
    /// QUERY` it from another connection while this one is blocked waiting
    /// on the response.
    fn post(&self, sql: &str) -> Result<String> {
        let mut resp = self.send(sql)?;
        // ClickHouse returns the whole result set in this one response, so
        // the 10 MB `read_to_string` default would reject any table worth
        // opening. Same ceiling the other HTTP engines read under.
        let body = super::rest::read_body_capped(&mut resp)
            .context("reading ClickHouse response")
            .with_context(|| format!("posting to ClickHouse '{}'", self.conn_label));
        self.in_flight.clear();
        body
    }

    /// POST `sql` and answer the response once the server accepted it, its
    /// query id still in flight for `cancel_handle` until the caller has
    /// read the body and cleared it.
    fn send(&self, sql: &str) -> Result<ureq::http::Response<ureq::Body>> {
        let result = self.send_once(sql);
        // A user whose profile already says `readonly=2` may not be sent
        // `readonly=1`. The server holds that user read-only by itself, so
        // the request goes again without it, and so does every later one.
        if self.read_only.get()
            && let Err(e) = &result
            && format!("{e:#}").contains("Cannot modify 'readonly' setting")
        {
            self.read_only.set(false);
            return self.send_once(sql);
        }
        result
    }

    fn send_once(&self, sql: &str) -> Result<ureq::http::Response<ureq::Body>> {
        let id = new_query_id();
        self.in_flight.set(&id);
        let read_only = if self.read_only.get() {
            "&readonly=1"
        } else {
            ""
        };
        // Decimals as their digits in quotes: as a bare JSON number they
        // would pass through a float on the way in and round past ~15 digits.
        let url = format!(
            "{}?query_id={id}{read_only}&output_format_json_quote_decimals=1",
            self.base_url
        );
        let result = send_statement(
            &self.agent,
            &url,
            &self.user,
            &self.key,
            &self.database,
            sql,
        )
        .with_context(|| format!("posting to ClickHouse '{}'", self.conn_label))
        .map_err(|e| {
            let plain = self.base_url.replacen("https://", "http://", 1);
            super::rest::plain_http_hint(e, plain.trim_end_matches('/'))
        });
        if result.is_err() {
            self.in_flight.clear();
        }
        result
    }
}

/// POST one SQL statement given an agent and the connection pieces a request
/// needs. A free function (not a connector method) so the cancel closure
/// spawned by `cancel_handle` can call it after cloning what it needs: the
/// running query already holds `&mut self`, so nothing in the closure can
/// borrow the connector.
fn post_statement(
    agent: &ureq::Agent,
    url: &str,
    user: &str,
    key: &str,
    database: &str,
    sql: &str,
) -> Result<String> {
    let mut resp = send_statement(agent, url, user, key, database, sql)?;
    super::rest::read_body_capped(&mut resp).context("reading ClickHouse response")
}

/// [`post_statement`] up to the answer, its body still unread: an error
/// status becomes the server's message, read from the body.
fn send_statement(
    agent: &ureq::Agent,
    url: &str,
    user: &str,
    key: &str,
    database: &str,
    sql: &str,
) -> Result<ureq::http::Response<ureq::Body>> {
    let mut resp = agent
        .post(url)
        .header("X-ClickHouse-User", user)
        .header("X-ClickHouse-Key", key)
        .header("X-ClickHouse-Database", database)
        .send(sql)
        .context("posting to ClickHouse")?;
    let status = resp.status();
    if !status.is_success() {
        let body =
            super::rest::read_body_capped(&mut resp).context("reading ClickHouse response")?;
        return Err(anyhow::Error::new(super::ServerError(format!(
            "ClickHouse HTTP {}: {}",
            status.as_u16(),
            body.trim()
        ))));
    }
    Ok(resp)
}

/// A per-statement id, sent as ClickHouse's `query_id` URL parameter so a
/// later `KILL QUERY` can target exactly this statement. Unique per
/// connection, which is all `KILL QUERY` needs; no new dependency for a
/// value nothing else ever reads.
fn new_query_id() -> String {
    format!("octa-{:x}", crate::platform::unique_nanos())
}

/// `KILL QUERY` for one query id. The id is ours (a generated timestamp)
/// rather than user input, but it is still quoted properly: a SQL string
/// built by concatenation should never depend on its input being safe.
fn kill_query_sql(query_id: &str) -> String {
    format!(
        "KILL QUERY WHERE query_id = '{}'",
        query_id.replace('\'', "''")
    )
}

impl DbConnector for ClickHouseConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::ClickHouse
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        let t = self.query("SELECT name FROM system.databases ORDER BY name")?;
        Ok(t.rows
            .iter()
            .filter_map(|r| r.first())
            .map(cell_text)
            .collect())
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        Ok(super::overview::names_only(
            self.list_tables_with_kind(catalog, schema)?,
        ))
    }

    /// `engine` is `View`, `MaterializedView`, ... for a view.
    fn list_tables_with_kind(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<Vec<(String, super::overview::TableKind)>> {
        let esc = schema.replace('\'', "''");
        let t = self.query(&format!(
            "SELECT name, engine FROM system.tables WHERE database = '{esc}' ORDER BY name"
        ))?;
        Ok(super::overview::named_kinds(&t))
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        // Cap the result at the initial-load row limit by wrapping the query;
        // FORMAT must be the very last clause. An unlimited cap gets no
        // wrapper: `usize::MAX` printed as a LIMIT is what makes an engine
        // refuse the statement (see `db::select_sample_sql`).
        let cap = crate::formats::initial_load_rows();
        let inner = sql.trim().trim_end_matches(';');
        let wrapped = if cap == usize::MAX {
            format!("{inner}\nFORMAT JSONCompact")
        } else {
            format!("SELECT * FROM ({inner}) AS _octa_q LIMIT {cap}\nFORMAT JSONCompact")
        };
        let body = self.post(&wrapped)?;
        parse_jsoncompact(&body)
    }

    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        // One request, read as the rows arrive, one row per line. A page
        // per request read the table again each time, and since ClickHouse
        // reads in parallel, no two runs of an unordered query return their
        // rows in the same order: pages skipped and repeated rows.
        let inner = sql.trim().trim_end_matches(';');
        let resp = self.send(&format!(
            "{inner}\nFORMAT JSONCompactEachRowWithNamesAndTypes"
        ))?;
        let read = super::batches::every_batch(batch_rows, sink, |_, size, sink| {
            read_each_row(resp.into_body().into_reader(), size, sink)
        })
        .with_context(|| format!("reading from ClickHouse '{}'", self.conn_label));
        self.in_flight.clear();
        read
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        // ClickHouse HTTP has no real transactions and does not report rows
        // affected; swallow transaction control and return 0.
        if super::is_transaction_control(sql) {
            return Ok(0);
        }
        self.post(sql)?;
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
        // ponytail: reuses the literal-INSERT writer. Append works; Create /
        // Replace emit generic DDL without a ClickHouse ENGINE clause and will
        // error server-side until a ClickHouse DDL dialect lands.
        super::reject_catalog(self.engine(), catalog)?;
        super::write_table_generic(self, DbEngine::ClickHouse, None, schema, table, mode, data)
    }

    fn cancel_handle(&self) -> Option<Box<dyn Fn() + Send>> {
        let in_flight = self.in_flight.clone();
        let agent = self.agent.clone();
        let base_url = self.base_url.clone();
        let user = self.user.clone();
        let key = self.key.clone();
        let database = self.database.clone();
        Some(Box::new(move || {
            let Some(id) = in_flight.get() else {
                return;
            };
            // Best effort on a fresh request: the connector itself is
            // mutably borrowed by the running query.
            let _ = post_statement(
                &agent,
                &base_url,
                &user,
                &key,
                &database,
                &kill_query_sql(&id),
            );
        }))
    }
}

/// Read one cell as plain text (for the single-column catalogue queries).
fn cell_text(c: &CellValue) -> String {
    match c {
        CellValue::String(s)
        | CellValue::Date(s)
        | CellValue::DateTime(s)
        | CellValue::Nested(s) => s.clone(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Float(f) => f.to_string(),
        CellValue::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Map a ClickHouse column type to the Arrow type-name strings the rest of
/// Octa uses. `Nullable(...)`/`LowCardinality(...)` wrappers are stripped.
pub(crate) fn ch_type_to_arrow(ty: &str) -> &'static str {
    let mut t = ty.trim();
    while let Some(inner) = t
        .strip_prefix("Nullable(")
        .or_else(|| t.strip_prefix("LowCardinality("))
    {
        t = inner.trim_end_matches(')').trim();
    }
    if t.starts_with("UInt") || t.starts_with("Int") {
        "Int64"
    } else if t.starts_with("Float") {
        "Float64"
    } else if t.starts_with("Decimal") {
        // Exact, sized from the values by `settle_server_decimals`.
        crate::data::decimal::SERVER_DECIMAL
    } else if t == "Bool" {
        "Boolean"
    } else if t.starts_with("Time64") {
        "Time64(ns)"
    } else if t == "Time" {
        "Time64(µs)"
    } else if t.starts_with("DateTime") {
        "Timestamp(Microsecond, None)"
    } else if t.starts_with("Date") {
        "Date32"
    } else {
        "Utf8"
    }
}

/// Parse a ClickHouse `FORMAT JSONCompact` envelope (`meta` + `data`) into a
/// [`DataTable`].
pub(crate) fn parse_jsoncompact(body: &str) -> Result<DataTable> {
    let v: Value = serde_json::from_str(body).context("parsing ClickHouse JSONCompact")?;
    let meta = v["meta"]
        .as_array()
        .context("ClickHouse response missing `meta`")?;
    let columns: Vec<ColumnInfo> = meta
        .iter()
        .map(|m| ColumnInfo {
            name: m["name"].as_str().unwrap_or("").to_string(),
            data_type: ch_type_to_arrow(m["type"].as_str().unwrap_or("")).to_string(),
        })
        .collect();
    let mut table = DataTable::empty();
    table.rows = v["data"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    columns
                        .iter()
                        .enumerate()
                        .map(|(i, col)| {
                            json_to_cell(row.get(i).unwrap_or(&Value::Null), &col.data_type)
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    table.columns = columns;
    Ok(table)
}

/// Read `FORMAT JSONCompactEachRowWithNamesAndTypes`: a line of column
/// names, a line of types, then one JSON array per row. An error after the
/// rows started arrives in the body, as a line that is no row.
pub(crate) fn read_each_row(
    body: impl std::io::Read,
    size: usize,
    sink: super::batches::Sink<'_>,
) -> Result<()> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(body).lines();
    let mut out = super::batches::Batches::new(usize::MAX, size, sink);
    let mut next = || -> Result<Option<Vec<Value>>> {
        let Some(line) = lines.next() else {
            return Ok(None);
        };
        let line = line.context("reading the ClickHouse response")?;
        match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(row)) => Ok(Some(row)),
            Ok(v) if v["exception"].is_string() => Err(anyhow::Error::new(super::ServerError(
                v["exception"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
            ))),
            _ => Err(anyhow::Error::new(super::ServerError(
                line.trim().to_string(),
            ))),
        }
    };
    let (Some(names), Some(types)) = (next()?, next()?) else {
        return out.finish();
    };
    out.columns = names
        .iter()
        .zip(&types)
        .map(|(name, ty)| ColumnInfo {
            name: name.as_str().unwrap_or("").to_string(),
            data_type: ch_type_to_arrow(ty.as_str().unwrap_or("")).to_string(),
        })
        .collect();
    while let Some(row) = next()? {
        let cells = out
            .columns
            .iter()
            .enumerate()
            .map(|(i, col)| json_to_cell(row.get(i).unwrap_or(&Value::Null), &col.data_type))
            .collect();
        out.rows.push(cells);
        out.settle()?;
    }
    out.finish()
}

/// Convert one JSON value to a [`CellValue`] guided by the column's Arrow type.
/// ClickHouse emits 64-bit integers as JSON strings (JS precision), so both
/// number and string forms are accepted.
fn json_to_cell(v: &Value, arrow_type: &str) -> CellValue {
    if v.is_null() {
        return CellValue::Null;
    }
    match arrow_type {
        "Int64" => v
            .as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            .map(CellValue::Int)
            .unwrap_or_else(|| CellValue::String(value_text(v))),
        "Float64" => v
            .as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            .map(CellValue::Float)
            .unwrap_or_else(|| CellValue::String(value_text(v))),
        crate::data::decimal::SERVER_DECIMAL => {
            crate::data::decimal::server_decimal_cell(&value_text(v))
        }
        "Boolean" => match v.as_bool() {
            Some(b) => CellValue::Bool(b),
            None => CellValue::String(value_text(v)),
        },
        "Date32" => CellValue::Date(value_text(v)),
        "Timestamp(Microsecond, None)" => CellValue::DateTime(value_text(v)),
        t => crate::data::times::typed_cell(t, &value_text(v))
            .unwrap_or_else(|| CellValue::String(value_text(v))),
    }
}

/// Text form of a JSON scalar (bare string for strings, JSON for the rest).
fn value_text(v: &Value) -> String {
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string())
}

#[cfg(test)]
#[path = "clickhouse_tests.rs"]
mod tests;
