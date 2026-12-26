//! Shared REST substrate for the cloud-warehouse connectors (Snowflake,
//! Databricks, BigQuery). A thin `ureq` JSON client with bearer auth, a
//! uniform error-message extractor, and a bounded [`poll`] loop for the async
//! statement APIs.

use std::time::Duration;

use anyhow::{Result, anyhow};
use serde_json::Value;

use crate::data::CellValue;

#[derive(Clone)]
pub struct RestClient {
    agent: ureq::Agent,
    base_url: String,
    /// Headers sent on every request (e.g. a vendor auth-token-type marker).
    default_headers: Vec<(String, String)>,
}

impl RestClient {
    /// A client rooted at `base_url` (trailing slash trimmed).
    pub fn new(base_url: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Self {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base_url,
            default_headers: Vec::new(),
        }
    }

    /// Add a header sent on every request from this client (builder-style).
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.default_headers.push((name.into(), value.into()));
        self
    }

    fn url(&self, path: &str) -> String {
        if path.starts_with("http") {
            path.to_string()
        } else {
            format!("{}/{}", self.base_url, path.trim_start_matches('/'))
        }
    }

    /// POST a JSON body with a bearer token; parse the JSON response, mapping a
    /// non-2xx to an error carrying the server's message.
    pub fn post_json(&self, path: &str, bearer: &str, body: &Value) -> Result<Value> {
        let mut req = self
            .agent
            .post(self.url(path))
            .header("Authorization", &format!("Bearer {bearer}"))
            .header("Content-Type", "application/json");
        for (k, v) in &self.default_headers {
            req = req.header(k, v);
        }
        let mut resp = req.send_json(body)?;
        read_json_checked(&mut resp)
    }

    /// GET a JSON response with a bearer token.
    pub fn get_json(&self, path: &str, bearer: &str) -> Result<Value> {
        let mut req = self
            .agent
            .get(self.url(path))
            .header("Authorization", &format!("Bearer {bearer}"));
        for (k, v) in &self.default_headers {
            req = req.header(k, v);
        }
        let mut resp = req.call()?;
        read_json_checked(&mut resp)
    }

    /// DELETE a resource with a bearer token; parse the JSON response.
    pub fn delete_json(&self, path: &str, bearer: &str) -> Result<Value> {
        let mut req = self
            .agent
            .delete(self.url(path))
            .header("Authorization", &format!("Bearer {bearer}"));
        for (k, v) in &self.default_headers {
            req = req.header(k, v);
        }
        let mut resp = req.call()?;
        read_json_checked(&mut resp)
    }
    /// POST a body with caller-supplied headers, no bearer of its own.
    ///
    /// The two engines that need this do not fit `post_json`: Trino's
    /// statement endpoint takes the SQL as a plain-text body with
    /// `X-Trino-*` headers, and Athena's takes a JSON body whose signature
    /// covers the exact bytes, so neither can have headers added for it.
    pub fn post_raw(
        &self,
        path: &str,
        body: &[u8],
        content_type: &str,
        headers: &[(String, String)],
    ) -> Result<Value> {
        let mut req = self
            .agent
            .post(self.url(path))
            .header("Content-Type", content_type);
        for (k, v) in self.default_headers.iter().chain(headers) {
            req = req.header(k, v);
        }
        let mut resp = req.send(body)?;
        read_json_checked(&mut resp)
    }

    /// GET with caller-supplied headers. `path` may be an absolute URL, which
    /// is how Trino hands out the next page of a result.
    pub fn get_with(&self, path: &str, headers: &[(String, String)]) -> Result<Value> {
        let mut req = self.agent.get(self.url(path));
        for (k, v) in self.default_headers.iter().chain(headers) {
            req = req.header(k, v);
        }
        let mut resp = req.call()?;
        read_json_checked(&mut resp)
    }

    /// DELETE with caller-supplied headers, ignoring the body. Trino cancels
    /// a running statement this way.
    pub fn delete_with(&self, path: &str, headers: &[(String, String)]) -> Result<()> {
        let mut req = self.agent.delete(self.url(path));
        for (k, v) in self.default_headers.iter().chain(headers) {
            req = req.header(k, v);
        }
        req.call()?;
        Ok(())
    }
}

/// How long [`poll`] waits between attempts. Shared so `poll_tries` and its
/// callers cannot drift apart on the arithmetic.
pub const POLL_DELAY: Duration = Duration::from_millis(500);

/// A host as a web address or `host:port` needs it: an IPv6 address typed bare
/// goes in brackets, or its last group would read as the port.
pub(crate) fn url_host(host: &str) -> std::borrow::Cow<'_, str> {
    match host.parse::<std::net::Ipv6Addr>() {
        Ok(_) => format!("[{host}]").into(),
        Err(_) => host.into(),
    }
}

/// The address an engine that speaks HTTP (a search engine, an emulator)
/// sends to. A Host typed with `http://` or `https://` is taken as it is; a
/// bare host name speaks HTTPS on 443 and 9243 (Elastic Cloud's), plain HTTP
/// on any other port, and goes through the jump host
/// when there is one. A scheme's own port is left out, so the `Host` header
/// is the authority a signature covers.
pub(crate) fn base_url(conn: &super::DbConnection) -> String {
    let host = conn.host.trim().trim_end_matches('/');
    for scheme in ["https://", "http://"] {
        if let Some(rest) = host.strip_prefix(scheme) {
            let authority = rest.split('/').next().unwrap_or(rest);
            return format!("{scheme}{authority}");
        }
    }
    let scheme = if matches!(conn.port, 443 | 9243) {
        "https"
    } else {
        "http"
    };
    let (dial_host, dial_port) = conn.dial_target();
    let dial_host = url_host(dial_host.trim());
    match (scheme, dial_port) {
        ("https", 443) | ("http", 80) => format!("{scheme}://{dial_host}"),
        _ => format!("{scheme}://{dial_host}:{dial_port}"),
    }
}

/// Whether `base` names this computer, where plain HTTP never leaves it (a
/// jump host's end is one too).
fn is_this_computer(base: &str) -> bool {
    match url::Url::parse(base)
        .ok()
        .and_then(|u| u.host().map(|h| h.to_owned()))
    {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(d)) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// A password or API key (`what`, None when nothing secret goes out) over
/// plain HTTP to another computer could be read by anyone on the way, so it
/// is not sent unless the connection says the network is trusted
/// (`DbTls::password_over_http`). For the engines
/// [`super::tls::guards_secret_over_http`] names.
pub(crate) fn refuse_secret_over_http(
    conn: &super::DbConnection,
    base: &str,
    what: Option<&str>,
) -> anyhow::Result<()> {
    let Some(what) = what else {
        return Ok(());
    };
    if !base.starts_with("http://") || conn.tls.password_over_http || is_this_computer(base) {
        return Ok(());
    }
    Err(super::Refusal(format!(
        "Octa did not send this to '{}', because {base} is plain HTTP and {what} would cross \
         the network unencrypted. Write the host with https:// in front, reach the server \
         through a jump host, or tick Send the password over plain HTTP for this connection \
         in Settings > Databases if you trust the network.",
        conn.name
    ))
    .into())
}

/// A bare host is reached over HTTPS where it carries a password (Trino,
/// Elasticsearch, OpenSearch). A server without TLS, such as a local one,
/// answers the handshake in plain HTTP, which rustls reports as a corrupt
/// message that names neither: say what to type instead. `example` is what
/// Host could say, since Trino adds Port to a typed address and the search
/// engines do not.
pub(crate) fn plain_http_hint(e: anyhow::Error, example: &str) -> anyhow::Error {
    if format!("{e:#}").contains("InvalidContentType") {
        e.context(format!(
            "the server answered in plain HTTP, and Octa spoke HTTPS. For a server \
             without TLS, write the host with http:// in front, such as {example}"
        ))
    } else {
        e
    }
}

/// Poll attempts that fit a `timeout_secs` budget, after subtracting the
/// `server_wait_secs` the server already spent holding the submit request
/// open before it answered.
///
/// The connection's timeout is wall-clock seconds, which is the thing a user
/// can reason about; [`poll`] counts attempts, so this is the conversion.
/// Never returns zero: a poll that never asks would report "did not finish"
/// about a statement it had not looked at.
pub fn poll_tries(timeout_secs: u32, server_wait_secs: u32) -> usize {
    let remaining = u64::from(timeout_secs.saturating_sub(server_wait_secs));
    ((remaining * 1000) / POLL_DELAY.as_millis() as u64).max(1) as usize
}

/// Snowflake SQL API statement cancel.
pub fn snowflake_cancel_path(handle: &str) -> String {
    format!("api/v2/statements/{handle}/cancel")
}

/// Databricks Statement Execution API cancel (an HTTP DELETE on the
/// statement resource).
pub fn databricks_cancel_path(statement_id: &str) -> String {
    format!("api/2.0/sql/statements/{statement_id}")
}

/// BigQuery jobs.cancel.
pub fn bigquery_cancel_path(project: &str, job_id: &str) -> String {
    format!("bigquery/v2/projects/{project}/jobs/{job_id}/cancel")
}

/// The in-flight statement's identity, shared between a connector's `query`
/// and its `cancel_handle` closure. The closure runs on another thread while
/// `query` holds `&mut self`, so it cannot reach a plain field through the
/// connector.
#[derive(Clone, Default)]
pub struct InFlight(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl InFlight {
    pub fn set(&self, id: &str) {
        *self.0.lock().unwrap() = Some(id.to_string());
    }

    pub fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }

    pub fn get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

/// Largest response body accepted from a warehouse.
///
/// `ureq::Body::read_to_string` defaults to **10 MB**, which is a sensible
/// ceiling for an API that returns settings and far too small for one that
/// returns rows: a Databricks result chunk, a Snowflake partition, a BigQuery
/// page, a Trino page and a whole ClickHouse result set all carry bulk data
/// and sail past it, failing with
/// "the response body is larger than request limit: 10485760" once a table is
/// big enough to be worth paging.
///
/// 256 MB is an order of magnitude past anything these vendors actually send
/// in one response - they chunk results themselves, and Databricks caps an
/// inline result at 25 MiB - so it never rejects a real answer, while still
/// stopping a runaway or hostile response from quietly exhausting memory.
///
/// Deliberately a constant and not a setting. The only engine whose response
/// size a user controls is ClickHouse, which returns the whole result set in
/// one body, and the number that controls it is already exposed: Settings ->
/// Performance -> Live database page size. A byte cap would be a second knob
/// for the same thing and the more dangerous one - raising it past what the
/// machine can hold turns a clean error into an out-of-memory kill, because a
/// JSON body of this size parses into a `Value` tree several times larger.
pub(crate) const MAX_RESPONSE_BYTES: u64 = 256 * 1024 * 1024;

/// Read a response body under [`MAX_RESPONSE_BYTES`].
///
/// `lossy_utf8` is set explicitly because `with_config()` drops what plain
/// `read_to_string()` applies implicitly, so only the ceiling changes.
pub(crate) fn read_body_capped(resp: &mut ureq::http::Response<ureq::Body>) -> Result<String> {
    resp.body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(body_read_error)
}

/// ureq's own words for an over-sized body are a byte count and nothing to do
/// about it. Every engine reads through one place, so one arm here replaces
/// that with the setting that actually governs it.
fn body_read_error(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::BodyExceedsLimit(_) => anyhow!(
            "the server sent more than {} MB in a single response. Lower \
             Settings -> Performance -> Live database page size and open the \
             table again.",
            MAX_RESPONSE_BYTES / (1024 * 1024)
        ),
        other => anyhow::Error::new(other),
    }
}

/// Read a response body as JSON, turning a non-2xx status into an error whose
/// message is extracted from the (still-JSON, usually) error body.
fn read_json_checked(resp: &mut ureq::http::Response<ureq::Body>) -> Result<Value> {
    let status = resp.status();
    let text = read_body_capped(resp)?;
    // A match, not `unwrap_or(Value::String(text.clone()))`: `unwrap_or` takes
    // its fallback eagerly, so that spelling cloned the whole body on every
    // response including the ones that parsed. Harmless at 10 MB, wasteful at
    // the ceiling above. The fallback keeps the raw text because a non-JSON
    // body is exactly the case worth showing: cloud storage answers a refused
    // download in XML, a proxy answers in HTML.
    let json: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => Value::String(text),
    };
    if status.is_success() {
        Ok(json)
    } else {
        Err(anyhow::Error::new(super::ServerError(format!(
            "HTTP {}: {}",
            status.as_u16(),
            rest_error_message(&json)
        ))))
    }
}

/// Convert one cell of a Snowflake or Databricks result by its Arrow type.
/// Both send every value as a JSON string (or null), so the text is parsed
/// here; a value that does not parse stays text rather than becoming null.
pub fn string_cell(v: &Value, arrow_type: &str) -> CellValue {
    if v.is_null() {
        return CellValue::Null;
    }
    let s = v.as_str().unwrap_or("").to_string();
    match arrow_type {
        "Int64" => s
            .parse::<i64>()
            .map(CellValue::Int)
            .unwrap_or(CellValue::String(s)),
        "Float64" => s
            .parse::<f64>()
            .map(CellValue::Float)
            .unwrap_or(CellValue::String(s)),
        crate::data::decimal::SERVER_DECIMAL => decimal_cell(v),
        "Boolean" => CellValue::Bool(matches!(s.as_str(), "true" | "1" | "TRUE")),
        "Date32" => CellValue::Date(s),
        "Timestamp(Microsecond, None)" => CellValue::DateTime(crate::data::canonical_datetime(&s)),
        _ if crate::data::times::TimeKind::of_type(arrow_type).is_some() => {
            crate::data::times::typed_cell(arrow_type, &s).unwrap_or(CellValue::String(s))
        }
        _ => CellValue::String(s),
    }
}

/// A DECIMAL / NUMERIC value from a JSON result, exact. The warehouses send
/// decimals as strings to keep their digits; a bare JSON number (some do for a
/// small one) has been through a float already and is taken by its shortest
/// text, which is what it says.
pub fn decimal_cell(v: &Value) -> CellValue {
    match v {
        Value::Null => CellValue::Null,
        Value::String(s) => crate::data::decimal::server_decimal_cell(s),
        other => crate::data::decimal::server_decimal_cell(&other.to_string()),
    }
}

/// Best-effort human message out of a warehouse error body: `.message` (or
/// DynamoDB's `.Message`), `.error.message`, `.status.error.message`,
/// Elasticsearch's and OpenSearch's `.error.reason`, `.error`, else the value
/// stringified.
///
/// The `status.error.message` arm exists because a Databricks statement that
/// FAILS answers 200 with the failure nested under `status`, so none of the
/// other arms matched and the whole response was stringified into the status
/// bar. `poll` reports a failed state through this function, so every
/// Databricks failure read as a JSON blob, not just the one that was reported.
pub fn rest_error_message(v: &Value) -> String {
    if let Some(s) = v
        .get("message")
        .or_else(|| v.get("Message"))
        .and_then(Value::as_str)
    {
        return s.to_string();
    }
    if let Some(s) = v.pointer("/error/message").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(s) = v.pointer("/status/error/message").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(s) = v.pointer("/error/reason").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(err) = v.get("error") {
        if let Some(s) = err.as_str() {
            return s.to_string();
        }
        return err.to_string();
    }
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string())
}

/// Poll `fetch` until `is_done` (return the value), `is_error` (fail with the
/// body's message), `is_aborted` (fail as cancelled), or `max_tries` is
/// exhausted. Sleeps `delay` between tries.
pub fn poll<F, D, E, A>(
    mut fetch: F,
    is_done: D,
    is_error: E,
    is_aborted: A,
    max_tries: usize,
    delay: Duration,
) -> Result<Value>
where
    F: FnMut() -> Result<Value>,
    D: Fn(&Value) -> bool,
    E: Fn(&Value) -> bool,
    A: Fn() -> bool,
{
    for attempt in 0..max_tries {
        if is_aborted() {
            return Err(anyhow!("statement cancelled"));
        }
        let v = fetch()?;
        if is_error(&v) {
            return Err(anyhow::Error::new(super::ServerError(rest_error_message(
                &v,
            ))));
        }
        if is_done(&v) {
            return Ok(v);
        }
        if attempt + 1 < max_tries && !delay.is_zero() {
            std::thread::sleep(delay);
            if is_aborted() {
                return Err(anyhow!("statement cancelled"));
            }
        }
    }
    // Reported in seconds, not attempts: seconds are what the connection's
    // query timeout is set in, so the message names the number to raise.
    let budget = max_tries as f64 * delay.as_secs_f64();
    Err(anyhow!(
        "statement did not finish within {budget:.0}s; raise the connection's \
         query timeout in Settings -> Databases if it needs longer"
    ))
}

/// Every item of a listing the service hands out a page at a time:
/// `page(token)` asks for one page (`None` = the first) and answers its items
/// and the token of the next, `None` or empty at the end. Athena lists 50
/// tables a page and Cosmos DB pages its containers too, so reading one page
/// left the rest of a bigger schema out of the tree. Bounded, so a service that keeps
/// handing out tokens cannot hold the worker for ever.
pub(crate) fn every_page<T>(
    mut page: impl FnMut(Option<&str>) -> Result<(Vec<T>, Option<String>)>,
) -> Result<Vec<T>> {
    const MAX_PAGES: usize = 10_000;
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let (items, next) = page(token.as_deref())?;
        out.extend(items);
        match next.filter(|t| !t.is_empty()) {
            Some(t) => token = Some(t),
            None => return Ok(out),
        }
    }
    Err(anyhow!(
        "the listing had not ended after {MAX_PAGES} pages, so Octa stopped reading it"
    ))
}

#[cfg(test)]
#[path = "rest_tests.rs"]
mod tests;
