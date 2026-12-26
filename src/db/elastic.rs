//! Elasticsearch and OpenSearch over their REST API (`ureq`, JSON). One
//! connector serves both ([`Flavour`]); they differ in their SQL endpoint and
//! in how a managed service signs in.
//!
//! An index (or an alias, or a data stream) is a table, listed under the one
//! schema `main`. Octa's own statements are read like MongoDB's
//! (`mongodb::parse_read`): `SELECT 1` asks the cluster, a count is
//! `_count`, a page of documents is a search, and a full read scrolls. Every
//! other statement is the user's own: a search or count written as in
//! Kibana's Dev Tools (`GET orders/_search` and a JSON body, see
//! [`parse_request`]), sent as written, or else SQL, which goes to the
//! cluster's SQL endpoint and is paged through its cursor up to the row cap.
//!
//! A document becomes a row of its top-level fields with `_id` first
//! (`super::documents`). Save to database writes through `_bulk`; a column
//! named `_id` becomes the document's id.

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::documents::{Document, Spool, documents_table, row_document};
use super::mongodb::{Read, parse_read};
use super::sigv4::{self, Credentials};
use super::{
    DbAuth, DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, Refusal, ServerError,
};

/// The one schema: an index has no namespace above it.
pub(crate) const SCHEMA: &str = "main";
/// The largest `from + size` a plain search may ask for (the default of
/// `index.max_result_window`); a read reaching past it scrolls.
const RESULT_WINDOW: usize = 10_000;
/// Documents per scroll page.
const SCROLL_PAGE: usize = 5_000;
/// Documents per `_bulk` request.
const BULK_ROWS: usize = 1_000;
/// Rows per page of a SQL result.
const SQL_FETCH: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavour {
    Elasticsearch,
    OpenSearch,
}

impl Flavour {
    /// The SQL endpoint: Elasticsearch's own, or the OpenSearch SQL plugin's.
    fn sql_path(self) -> &'static str {
        match self {
            Flavour::Elasticsearch => "/_sql?format=json",
            Flavour::OpenSearch => "/_plugins/_sql",
        }
    }

    fn sql_close_path(self) -> &'static str {
        match self {
            Flavour::Elasticsearch => "/_sql/close",
            Flavour::OpenSearch => "/_plugins/_sql/close",
        }
    }
}

/// How each request proves who sends it.
enum SignIn {
    /// A server without security (a local one).
    None,
    /// `user:password`, base64.
    Basic(String),
    /// An Elasticsearch API key in its encoded form.
    ApiKey(String),
    /// Amazon OpenSearch Service: every request signed (SigV4, service `es`).
    Aws { creds: Credentials, region: String },
}

pub struct ElasticConnector {
    agent: ureq::Agent,
    /// `scheme://host[:port]`, no trailing slash.
    base: String,
    sign_in: SignIn,
    flavour: Flavour,
    engine: DbEngine,
    conn_label: String,
}

/// A path segment, percent-encoded (index names may hold `+` and such).
fn seg(s: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(s, KEEP).to_string()
}

/// A query string in SigV4's canonical order (sorted by name). Octa's own
/// paths carry only plain `name=value` pairs.
fn canonical_query(q: &str) -> String {
    let mut pairs: Vec<&str> = q.split('&').filter(|p| !p.is_empty()).collect();
    pairs.sort_unstable();
    pairs.join("&")
}

/// A search or a count written as in Kibana's Dev Tools: the method and
/// path on the first line, the JSON body on the lines after it.
#[derive(Debug, PartialEq)]
pub(crate) struct Request {
    pub(crate) index: Option<String>,
    pub(crate) count: bool,
    /// The query string, encoded and in SigV4's order; empty for none.
    pub(crate) query: String,
    pub(crate) body: Option<Value>,
}

const METHODS: [&str; 6] = ["GET", "POST", "PUT", "DELETE", "HEAD", "PATCH"];

/// The method and path when the first line is a request, two words as Dev
/// Tools writes it. `DELETE FROM t` has three, so it stays SQL.
fn request_line(text: &str) -> Option<(&str, &str)> {
    let mut words = text.trim_start().lines().next()?.split_whitespace();
    let (method, path) = (words.next()?, words.next()?);
    (words.next().is_none() && METHODS.iter().any(|m| m.eq_ignore_ascii_case(method)))
        .then_some((method, path))
}

/// Whether `text` is a request rather than SQL.
pub fn is_rest_request(text: &str) -> bool {
    request_line(text).is_some()
}

/// A request with its body indented, the way Format leaves SQL; `None`
/// for SQL. Only whitespace between tokens changes (`json_util`).
pub fn format_request(text: &str) -> Option<String> {
    let (method, path) = request_line(text)?;
    let body = text
        .trim_start()
        .split_once('\n')
        .map_or("", |(_, b)| b.trim());
    let line = format!("{} {path}", method.to_ascii_uppercase());
    Some(if body.is_empty() {
        line
    } else {
        format!("{line}\n{}", crate::data::json_util::pretty_print(body))
    })
}

/// The request in `text`, or why Octa does not send it; `None` when `text`
/// is SQL. Only `_search` and `_count` go out, both of which read.
///
/// ponytail: one request, a JSON body without Dev Tools' comments or
/// triple-quoted strings; take more when someone pastes them.
pub(crate) fn parse_request(text: &str) -> Option<Result<Request, String>> {
    let (method, path) = request_line(text)?;
    let refused = || {
        format!(
            "Octa sends only a search or a count, which read, such as GET orders/_search with \
             the JSON body on the lines after it, and {method} {path} is neither."
        )
    };
    let path = path.trim_start_matches('/');
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    let (index, endpoint) = match parts.as_slice() {
        [e] => (None, *e),
        [i, e] => (Some(i.to_string()), *e),
        _ => return Some(Err(refused())),
    };
    let count = match endpoint {
        "_search" => false,
        "_count" => true,
        _ => return Some(Err(refused())),
    };
    if !["GET", "POST"]
        .iter()
        .any(|m| m.eq_ignore_ascii_case(method))
    {
        return Some(Err(refused()));
    }
    let decode = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8_lossy()
            .into_owned()
    };
    let pairs: Vec<String> = q
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            format!("{}={}", seg(&decode(k)), seg(&decode(v)))
        })
        .collect();
    let query = canonical_query(&pairs.join("&"));
    let trimmed = text.trim_start();
    let first_line = text[..text.len() - trimmed.len()].matches('\n').count() + 1;
    let rest = trimmed.split_once('\n').map_or("", |(_, b)| b);
    let body = if rest.trim().is_empty() {
        None
    } else {
        match serde_json::from_str::<Value>(rest) {
            Ok(v @ Value::Object(_)) => Some(v),
            Ok(_) => {
                return Some(Err(
                    "The body after the first line is one JSON object, in braces.".into(),
                ));
            }
            Err(e) => {
                let full = e.to_string();
                let what = full
                    .rsplit_once(" at line ")
                    .map_or(full.as_str(), |(m, _)| m);
                return Some(Err(format!(
                    "The body after the first line is not JSON: {what} (line {}, column {}).",
                    first_line + e.line(),
                    e.column()
                )));
            }
        }
    };
    Some(Ok(Request {
        index,
        count,
        query,
        body,
    }))
}

/// Where requests go. A host written with its scheme is used as it is. A bare
/// host is HTTPS on every port, since it carries the password; through a jump
/// host it stays plain HTTP unless on 443 or 9243, because SSH already
/// encrypts the way and a certificate cannot name the tunnel's end.
fn address(conn: &DbConnection) -> String {
    let typed = ["http://", "https://"]
        .iter()
        .any(|s| conn.host.trim().starts_with(s));
    if typed || conn.is_tunnelled() {
        return super::rest::base_url(conn);
    }
    let (host, port) = conn.dial_target();
    let host = super::rest::url_host(host.trim());
    match port {
        443 => format!("https://{host}"),
        port => format!("https://{host}:{port}"),
    }
}

/// What [`super::rest::refuse_secret_over_http`] would send: nothing for no
/// sign-in or AWS, which signs each request instead.
fn secret_of(sign_in: &SignIn) -> Option<&'static str> {
    match sign_in {
        SignIn::Basic(_) => Some("the password"),
        SignIn::ApiKey(_) => Some("the API key"),
        SignIn::None | SignIn::Aws { .. } => None,
    }
}

impl ElasticConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let flavour = match conn.engine {
            DbEngine::OpenSearch => Flavour::OpenSearch,
            _ => Flavour::Elasticsearch,
        };
        let secret = stored.map(str::trim).filter(|s| !s.is_empty());
        let sign_in = match &conn.auth {
            DbAuth::Password if conn.username.trim().is_empty() => SignIn::None,
            DbAuth::Password => {
                use base64::Engine as _;
                SignIn::Basic(base64::engine::general_purpose::STANDARD.encode(format!(
                    "{}:{}",
                    conn.username.trim(),
                    secret.unwrap_or_default()
                )))
            }
            DbAuth::Token => {
                let key = secret.with_context(|| {
                    format!(
                        "no stored API key for connection '{}'; set one in Settings -> Databases",
                        conn.name
                    )
                })?;
                // Kibana shows the key encoded; `id:key` is encoded here.
                let key = if key.contains(':') {
                    use base64::Engine as _;
                    base64::engine::general_purpose::STANDARD.encode(key)
                } else {
                    key.to_string()
                };
                SignIn::ApiKey(key)
            }
            DbAuth::AwsIam { .. } => SignIn::Aws {
                region: super::aws::region_of(conn)
                    .with_context(|| format!("connection '{}' needs an AWS region", conn.name))?,
                creds: super::aws::credentials(conn)?,
            },
            other => bail!(
                "{} signs in with a password, an API key or AWS, not {:?}",
                conn.engine.label(),
                other.kind()
            ),
        };
        let base = address(conn);
        super::rest::refuse_secret_over_http(conn, &base, secret_of(&sign_in))?;
        Ok(Self {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base,
            sign_in,
            flavour,
            engine: conn.engine,
            conn_label: conn.name.clone(),
        })
    }

    /// One request: the status and the body text. Only a failure to reach
    /// the server is an error here.
    fn call(&self, method: &str, path: &str, body: Option<(&[u8], &str)>) -> Result<(u16, String)> {
        let url = format!("{}{path}", self.base);
        let mut req = ureq::http::Request::builder().method(method).uri(&url);
        if let Some((_, content_type)) = body {
            req = req.header("Content-Type", content_type);
        }
        match &self.sign_in {
            SignIn::None => {}
            SignIn::Basic(b) => req = req.header("Authorization", format!("Basic {b}")),
            SignIn::ApiKey(k) => req = req.header("Authorization", format!("ApiKey {k}")),
            SignIn::Aws { creds, region } => {
                let (p, q) = path.split_once('?').unwrap_or((path, ""));
                // Every service but S3 signs the path encoded twice.
                let signed_path = p.replace('%', "%25");
                let query = canonical_query(q);
                let host = self.base.split_once("://").map_or("", |(_, a)| a);
                let signed = sigv4::Request {
                    method,
                    path: &signed_path,
                    query: &query,
                    host,
                    headers: &[],
                    payload: body.map_or(&[][..], |b| b.0),
                };
                for (k, v) in sigv4::sign(creds, region, "es", &signed, &sigv4::amz_date_now()) {
                    req = req.header(k, v);
                }
            }
        }
        let sent = match body {
            Some((bytes, _)) => self.agent.run(req.body(bytes)?),
            None => self.agent.run(req.body(())?),
        };
        let mut resp = sent
            .with_context(|| format!("reaching {url}"))
            .map_err(|e| {
                let plain = self.base.replacen("https://", "http://", 1);
                super::rest::plain_http_hint(e, &plain)
            })?;
        let status = resp.status().as_u16();
        let text = super::rest::read_body_capped(&mut resp)?;
        Ok((status, text))
    }

    /// A request whose answer is JSON; any status but 2xx is the server's
    /// error, in its own words.
    fn json(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let bytes = body.map(serde_json::to_vec).transpose()?;
        let (status, text) = self.call(
            method,
            path,
            bytes.as_deref().map(|b| (b, "application/json")),
        )?;
        self.answer(status, &text)
    }

    fn answer(&self, status: u16, text: &str) -> Result<Value> {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::String(text.to_string()));
        if !(200..300).contains(&status) {
            return Err(ServerError(format!(
                "{} HTTP {status}: {}",
                self.engine.label(),
                super::rest::rest_error_message(&v)
            ))
            .into());
        }
        Ok(v)
    }

    fn exists(&self, index: &str) -> Result<bool> {
        match self.call("HEAD", &format!("/{}", seg(index)), None)?.0 {
            404 => Ok(false),
            s if (200..300).contains(&s) => Ok(true),
            s => Err(ServerError(format!(
                "{} HTTP {s} when asked whether '{index}' exists",
                self.engine.label()
            ))
            .into()),
        }
    }

    /// Up to `limit` documents of `index`, the first `skip` passed over, in
    /// index order. A plain search while that fits the result window, else a
    /// scroll, which is cleared afterwards whatever happened.
    ///
    /// ponytail: a page past the window reads the skipped documents too;
    /// a point in time with `search_after` if deep pages get common.
    fn scan(
        &self,
        index: &str,
        skip: usize,
        limit: Option<usize>,
        each: &mut dyn FnMut(Document) -> Result<()>,
    ) -> Result<()> {
        let want = limit.unwrap_or(usize::MAX);
        let path = format!("/{}/_search", seg(index));
        if skip.saturating_add(want) <= RESULT_WINDOW {
            let v = self.json(
                "POST",
                &path,
                Some(&json!({
                    "from": skip,
                    "size": want,
                    "sort": ["_doc"],
                    "track_total_hits": false
                })),
            )?;
            return hits(&v).into_iter().try_for_each(each);
        }
        let mut v = self.json(
            "POST",
            &format!("{path}?scroll=2m"),
            Some(&json!({ "size": SCROLL_PAGE, "sort": ["_doc"] })),
        )?;
        let mut scroll_id = v["_scroll_id"].as_str().map(str::to_string);
        let mut seen = 0usize;
        let mut taken = 0usize;
        let result = (|| -> Result<()> {
            loop {
                let page = hits(&v);
                let n = page.len();
                for doc in page {
                    if seen < skip {
                        seen += 1;
                        continue;
                    }
                    if taken == want {
                        return Ok(());
                    }
                    each(doc)?;
                    taken += 1;
                }
                let Some(id) = scroll_id.clone() else {
                    return Ok(());
                };
                if n == 0 || taken == want {
                    return Ok(());
                }
                v = self.json(
                    "POST",
                    "/_search/scroll",
                    Some(&json!({ "scroll": "2m", "scroll_id": id })),
                )?;
                if let Some(next) = v["_scroll_id"].as_str() {
                    scroll_id = Some(next.to_string());
                }
            }
        })();
        if let Some(id) = scroll_id {
            // Best effort: the server drops it after two minutes anyway.
            let _ = self.json(
                "DELETE",
                "/_search/scroll",
                Some(&json!({ "scroll_id": [id] })),
            );
        }
        result
    }

    /// The user's own SQL, page by page through the cursor, `cap` rows at
    /// most; a cursor still open at the end is closed.
    fn sql(
        &self,
        sql: &str,
        cap: Option<usize>,
        each: &mut dyn FnMut(Document) -> Result<()>,
    ) -> Result<()> {
        let cap = cap.unwrap_or(usize::MAX);
        let mut v = self.json(
            "POST",
            self.flavour.sql_path(),
            Some(&json!({ "query": sql, "fetch_size": SQL_FETCH })),
        )?;
        let mut columns: Vec<String> = Vec::new();
        let mut taken = 0usize;
        let result = (|| -> Result<Option<String>> {
            loop {
                let page = sql_page(&v);
                if let Some(c) = page.columns {
                    columns = c;
                }
                for row in page.rows {
                    if taken == cap {
                        return Ok(page.cursor);
                    }
                    each(columns.iter().cloned().zip(row).collect())?;
                    taken += 1;
                }
                let Some(cursor) = page.cursor else {
                    return Ok(None);
                };
                if taken == cap {
                    return Ok(Some(cursor));
                }
                v = self.json(
                    "POST",
                    self.flavour.sql_path(),
                    Some(&json!({ "cursor": cursor })),
                )?;
            }
        })();
        if let Ok(Some(cursor)) = &result {
            let _ = self.json(
                "POST",
                self.flavour.sql_close_path(),
                Some(&json!({ "cursor": cursor })),
            );
        }
        result.map(|_| ())
    }

    fn run(&self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        let cap = crate::formats::initial_load_rows();
        match parse_read(sql, SCHEMA) {
            Some(Read::Ping) => {
                self.json("GET", "/", None)?;
                Ok((one_number("1", 1), None))
            }
            Some(Read::Count { coll, .. }) => {
                let v = self.json("GET", &format!("/{}/_count", seg(&coll)), None)?;
                Ok((one_number("n", v["count"].as_i64().unwrap_or(0)), None))
            }
            Some(Read::Docs {
                coll, skip, limit, ..
            }) => {
                let mut docs = Vec::new();
                let limit = limit.unwrap_or(usize::MAX).min(cap);
                self.scan(&coll, skip, Some(limit), &mut |d| {
                    docs.push(d);
                    Ok(())
                })?;
                let table = documents_table(&docs, &["_id"]);
                let json = Value::Array(docs.into_iter().map(Value::Object).collect());
                Ok((table, Some(json)))
            }
            None => {
                if let Some(request) = parse_request(sql) {
                    let request = request.map_err(|why| {
                        Refusal(format!(
                            "Octa did not send this to '{}'. {why}",
                            self.conn_label
                        ))
                    })?;
                    return self.send(request, cap);
                }
                let mut docs = Vec::new();
                self.sql(sql, Some(cap), &mut |d| {
                    docs.push(d);
                    Ok(())
                })
                .with_context(|| format!("running SQL on '{}'", self.conn_label))?;
                Ok((documents_table(&docs, &[]), None))
            }
        }
    }
}

impl ElasticConnector {
    /// A request as written: the hits of a search, `cap` at most, or its
    /// buckets when it asked for aggregations and no hits; a count's number.
    /// POST for both, which they take, since a GET body is not sent everywhere.
    fn send(&self, r: Request, cap: usize) -> Result<(DataTable, Option<Value>)> {
        let mut path = r
            .index
            .as_deref()
            .map(|i| format!("/{}", seg(i)))
            .unwrap_or_default();
        path.push_str(if r.count { "/_count" } else { "/_search" });
        if !r.query.is_empty() {
            path = format!("{path}?{}", r.query);
        }
        let v = self.json("POST", &path, r.body.as_ref())?;
        if r.count {
            return Ok((one_number("count", v["count"].as_i64().unwrap_or(0)), None));
        }
        let mut docs = hits(&v);
        if docs.is_empty()
            && let Some(aggs) = v.get("aggregations").and_then(Value::as_object)
        {
            docs = aggregation_rows(aggs);
        }
        docs.truncate(cap);
        let table = documents_table(&docs, &["_id"]);
        Ok((
            table,
            Some(Value::Array(docs.into_iter().map(Value::Object).collect())),
        ))
    }
}

/// The rows of a search's aggregations: the buckets of the first bucket
/// aggregation, its key first under its name, or else one row of every
/// metric's value. A stats answer or a nested bucket list stays JSON.
pub(crate) fn aggregation_rows(aggs: &Map<String, Value>) -> Vec<Document> {
    let value = |v: &Value| match v.as_object() {
        Some(o) if o.contains_key("value") => o
            .get("value_as_string")
            .or_else(|| o.get("value"))
            .cloned()
            .unwrap_or(Value::Null),
        _ => v.clone(),
    };
    let Some((name, buckets)) = aggs.iter().find_map(|(n, a)| Some((n, a.get("buckets")?))) else {
        return vec![aggs.iter().map(|(n, a)| (n.clone(), value(a))).collect()];
    };
    let keyed: Vec<(Value, &Map<String, Value>)> = match buckets {
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_object)
            .map(|b| {
                let key = b.get("key_as_string").or_else(|| b.get("key"));
                (key.cloned().unwrap_or(Value::Null), b)
            })
            .collect(),
        // `filters` and `keyed: true` answer an object of named buckets.
        Value::Object(named) => named
            .iter()
            .filter_map(|(k, b)| Some((Value::String(k.clone()), b.as_object()?)))
            .collect(),
        _ => Vec::new(),
    };
    keyed
        .into_iter()
        .map(|(key, b)| {
            let mut row = Map::new();
            row.insert(name.clone(), key);
            for (k, v) in b {
                if k != "key" && k != "key_as_string" {
                    row.insert(k.clone(), value(v));
                }
            }
            row
        })
        .collect()
}

/// Documents and primary-shard bytes per index, out of `_cat/indices` asked
/// with `format=json` and `bytes=b`, which answers every figure as text.
/// Replicas are left out of the size: they hold the same data again.
pub(crate) fn index_figures(
    v: &serde_json::Value,
) -> std::collections::HashMap<String, (Option<u64>, Option<u64>)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let num = |k: &str| row[k].as_str().and_then(|s| s.parse::<u64>().ok());
            Some((
                row["index"].as_str()?.to_string(),
                (num("docs.count"), num("pri.store.size")),
            ))
        })
        .collect()
}

/// The documents of a search answer: `_id` first, then `_source`.
fn hits(v: &Value) -> Vec<Document> {
    v.pointer("/hits/hits")
        .and_then(Value::as_array)
        .map(|hits| {
            hits.iter()
                .map(|h| {
                    let mut doc = Map::new();
                    if let Some(id) = h.get("_id") {
                        doc.insert("_id".into(), id.clone());
                    }
                    if let Some(Value::Object(source)) = h.get("_source") {
                        doc.extend(source.clone());
                    }
                    doc
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One page of a SQL answer, in either server's shape: Elasticsearch's
/// `columns`/`rows`, OpenSearch's `schema`/`datarows`. A page after the first
/// carries no columns.
#[derive(Debug, PartialEq)]
pub(crate) struct SqlPage {
    columns: Option<Vec<String>>,
    rows: Vec<Vec<Value>>,
    cursor: Option<String>,
}

pub(crate) fn sql_page(v: &Value) -> SqlPage {
    let columns = v
        .get("columns")
        .or_else(|| v.get("schema"))
        .and_then(Value::as_array)
        .map(|cols| {
            cols.iter()
                .map(|c| {
                    c.get("alias")
                        .or_else(|| c.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                })
                .collect()
        });
    let rows = v
        .get("rows")
        .or_else(|| v.get("datarows"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| r.as_array().cloned().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    let cursor = v
        .get("cursor")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    SqlPage {
        columns,
        rows,
        cursor,
    }
}

/// The fields of an index's mapping, dotted for objects (`a.b`), each with
/// the types it has across the indices answered (an alias spans several).
pub(crate) fn mapping_fields(v: &Value) -> Vec<(String, Vec<String>)> {
    fn walk(props: &Map<String, Value>, prefix: &str, out: &mut Vec<(String, Vec<String>)>) {
        for (name, def) in props {
            let full = format!("{prefix}{name}");
            let nested = def.get("properties").and_then(Value::as_object);
            let ty = def
                .get("type")
                .and_then(Value::as_str)
                .or(nested.map(|_| "object"));
            if let Some(ty) = ty {
                match out.iter_mut().find(|(n, _)| *n == full) {
                    Some((_, types)) if !types.iter().any(|t| t == ty) => types.push(ty.into()),
                    Some(_) => {}
                    None => out.push((full.clone(), vec![ty.into()])),
                }
            }
            if let Some(p) = nested {
                walk(p, &format!("{full}."), out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(indices) = v.as_object() {
        for index in indices.values() {
            if let Some(props) = index
                .pointer("/mappings/properties")
                .and_then(Value::as_object)
            {
                walk(props, "", &mut out);
            }
        }
    }
    out
}

/// A document id as the server keeps it, always text. `None` for a blank.
fn id_text(v: Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The `_bulk` body for rows `rows` of `data` into `index`: an action line
/// and the document per row. A column `_id` is the document's id, not a
/// field (the server refuses `_id` inside a document); a blank one lets the
/// server choose. With `update`, a document that is there keeps the fields the
/// row does not have.
pub(crate) fn bulk_body(
    index: &str,
    data: &DataTable,
    rows: std::ops::Range<usize>,
    update: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    for r in rows {
        let mut doc = row_document(data, r);
        let mut action = json!({ "_index": index });
        if let Some(id) = doc.shift_remove("_id").and_then(id_text) {
            action["_id"] = Value::String(id);
        }
        let (action, doc) = match update {
            true => (
                json!({ "update": action }),
                json!({ "doc": doc, "doc_as_upsert": true }),
            ),
            false => (json!({ "index": action }), Value::Object(doc)),
        };
        // Writing to a Vec cannot fail.
        let _ = serde_json::to_writer(&mut out, &action);
        out.push(b'\n');
        let _ = serde_json::to_writer(&mut out, &doc);
        out.push(b'\n');
    }
    out
}

/// The `_mget` body asking for the ids of `rows`.
pub(crate) fn ids_body(data: &DataTable, rows: &[usize]) -> Value {
    let id = |r: &usize| id_text(row_document(data, *r).shift_remove("_id")?);
    let ids: Vec<String> = rows.iter().map(|r| id(r).unwrap_or_default()).collect();
    json!({ "ids": ids })
}

/// The first document a `_bulk` answer refused: its place in the request
/// and the server's reason.
pub(crate) fn bulk_refusal(v: &Value) -> Option<(usize, String)> {
    if v["errors"].as_bool() != Some(true) {
        return None;
    }
    v["items"]
        .as_array()?
        .iter()
        .enumerate()
        .find_map(|(i, item)| {
            let action = item.as_object()?.values().next()?;
            let err = action.get("error")?;
            let reason = err["reason"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| err.to_string());
            Some((i, reason))
        })
}

fn one_number(name: &str, n: i64) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: name.into(),
        data_type: "Int64".into(),
    }];
    t.rows = vec![vec![CellValue::Int(n)]];
    t
}

impl DbConnector for ElasticConnector {
    fn engine(&self) -> DbEngine {
        self.engine
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        Ok(vec![SCHEMA.to_string()])
    }

    /// Indices, aliases and data streams; the hidden ones (a leading `.`,
    /// which includes a data stream's backing indices) are left out.
    fn list_tables(&mut self, _catalog: Option<&str>, _schema: &str) -> Result<Vec<String>> {
        let field = |v: Value, key: &str| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x[key].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut names = field(
            self.json("GET", "/_cat/indices?format=json&h=index", None)
                .context("listing the indices")?,
            "index",
        );
        names.extend(field(
            self.json("GET", "/_cat/aliases?format=json&h=alias", None)
                .context("listing the aliases")?,
            "alias",
        ));
        // Data streams need a newer server and a privilege a reader may lack.
        if let Ok(v) = self.json("GET", "/_data_stream", None) {
            names.extend(field(v["data_streams"].clone(), "name"));
        }
        names.retain(|n| !n.starts_with('.'));
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// The names `list_tables` gives (indices, aliases, data streams), with
    /// the figures `_cat/indices` has for the indices among them, in one
    /// request.
    fn table_facts(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<crate::db::overview::SchemaFacts> {
        use crate::db::overview::{SchemaFacts, TableFacts};
        let names = self.list_tables(None, schema)?;
        let figures = index_figures(&self.json(
            "GET",
            // The commas encoded: SigV4 signs the query string as written here.
            "/_cat/indices?format=json&h=index%2Cdocs.count%2Cpri.store.size&bytes=b",
            None,
        )?);
        let tables = names
            .into_iter()
            .map(|name| {
                let (rows, size_bytes) = figures.get(&name).copied().unwrap_or((None, None));
                TableFacts {
                    rows,
                    size_bytes,
                    ..TableFacts::named(schema, name)
                }
            })
            .collect();
        Ok(SchemaFacts {
            tables,
            ..Default::default()
        })
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        Ok(self.run(sql)?.0)
    }

    fn query_with_documents(&mut self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        self.run(sql)
    }

    /// The index's mapping: each field and its type.
    fn describe_table(
        &mut self,
        _catalog: Option<&str>,
        _schema: &str,
        table: &str,
    ) -> Result<DataTable> {
        let v = self.json("GET", &format!("/{}/_mapping", seg(table)), None)?;
        let mut t = DataTable::empty();
        t.columns = ["column_name", "type"]
            .iter()
            .map(|n| ColumnInfo {
                name: (*n).into(),
                data_type: "Utf8".into(),
            })
            .collect();
        t.rows = mapping_fields(&v)
            .into_iter()
            .map(|(name, types)| vec![CellValue::String(name), CellValue::String(types.join(", "))])
            .collect();
        Ok(t)
    }

    /// A whole index (or the user's SQL) kept on disk until its columns are
    /// known, then handed out in batches with the same columns.
    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let read = parse_read(sql, SCHEMA);
        // Octa's own count, or the user's request: one answer.
        if is_rest_request(sql) || matches!(read, Some(Read::Ping | Read::Count { .. })) {
            let t = self.query(sql)?;
            if t.row_count() > 0 {
                sink(t)?;
            }
            return Ok(());
        }
        let mut spool = Spool::new()?;
        let first: &[&str] = match read {
            Some(Read::Docs {
                coll, skip, limit, ..
            }) => {
                self.scan(&coll, skip, limit, &mut |d| spool.push(&d))
                    .with_context(|| format!("reading '{coll}' on '{}'", self.conn_label))?;
                &["_id"]
            }
            _ => {
                self.sql(sql, None, &mut |d| spool.push(&d))
                    .with_context(|| format!("running SQL on '{}'", self.conn_label))?;
                &[]
            }
        };
        spool.replay(first, batch_rows, sink)
    }

    fn own_key(&mut self, _schema: &str, table: &str) -> Result<Vec<String>> {
        if !self.exists(table.trim())? {
            bail!(
                "there is no index '{}' on '{}'",
                table.trim(),
                self.conn_label
            );
        }
        Ok(vec!["_id".into()])
    }

    fn present(&mut self, _schema: &str, table: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let path = format!("/{}/_mget?_source=false", seg(table.trim()));
        let mut present = HashSet::new();
        let rows: Vec<usize> = (0..data.row_count()).collect();
        for batch in rows.chunks(BULK_ROWS) {
            let v = self
                .json("POST", &path, Some(&ids_body(data, batch)))
                .context("looking the ids up")?;
            // Answered in the order asked.
            let docs = v["docs"].as_array().into_iter().flatten();
            let found = batch.iter().zip(docs);
            present.extend(
                found
                    .filter(|(_, d)| d["found"].as_bool() == Some(true))
                    .map(|(r, _)| *r),
            );
        }
        Ok(present)
    }

    fn execute(&mut self, _sql: &str) -> Result<u64> {
        Err(Refusal(format!(
            "Octa did not send this to '{}', because the SQL of {} only reads. Save to \
             database writes to it.",
            self.conn_label,
            self.engine.label()
        ))
        .into())
    }

    fn write_table(
        &mut self,
        catalog: Option<&str>,
        _schema: &str,
        table: &str,
        mode: DbWriteMode,
        data: &DataTable,
    ) -> Result<DbWriteReport> {
        super::reject_catalog(self.engine, catalog)?;
        let index = table.trim();
        let update = match &mode {
            DbWriteMode::Update(key) => Some(super::upsert::present_rows(
                self, _schema, index, data, key,
            )?),
            _ => None,
        };
        let exists = self.exists(index)?;
        let created = match mode {
            DbWriteMode::Create if exists => {
                bail!("'{index}' already exists. Choose Append or Replace to write into it.")
            }
            DbWriteMode::Create => true,
            DbWriteMode::Replace => {
                if exists {
                    self.json("DELETE", &format!("/{}", seg(index)), None)
                        .context("deleting the old index")?;
                }
                true
            }
            DbWriteMode::Append => !exists,
            DbWriteMode::Update(_) => false,
        };
        if created {
            self.json("PUT", &format!("/{}", seg(index)), None)
                .context("creating the index")?;
        }
        let rows = data.row_count();
        let mut start = 0;
        while start < rows {
            let end = (start + BULK_ROWS).min(rows);
            // The last request waits until the documents are searchable, so
            // a read straight after the save finds them.
            let path = if end == rows {
                "/_bulk?refresh=wait_for"
            } else {
                "/_bulk"
            };
            let body = bulk_body(index, data, start..end, update.is_some());
            let (status, text) = self
                .call("POST", path, Some((&body, "application/x-ndjson")))
                .with_context(|| format!("writing documents {} to {end}", start + 1))?;
            let v = self
                .answer(status, &text)
                .with_context(|| format!("writing documents {} to {end}", start + 1))?;
            if let Some((i, reason)) = bulk_refusal(&v) {
                return Err(ServerError(format!(
                    "{} refused document {}: {reason}",
                    self.engine.label(),
                    start + i + 1
                ))
                .into());
            }
            start = end;
        }
        if let Some(present) = update {
            return Ok(super::upsert::own_key_report(rows, &present));
        }
        Ok(DbWriteReport {
            rows_written: rows,
            created,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "elastic_tests.rs"]
mod tests;
