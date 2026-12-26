//! Azure Cosmos DB for NoSQL over its REST API (`ureq`, JSON). Host = the
//! account endpoint (`myaccount.documents.azure.com`) or an emulator's
//! address; Database = the database to show, empty for all of them.
//!
//! A database is a schema, a container a table. Octa's own statements are
//! read like MongoDB's (`mongodb::parse_read`): a page or a full read is
//! `SELECT * FROM c` across partitions, a count is counted per partition
//! key range (the gateway serves no aggregate across partitions). Every
//! other statement is the user's own SQL, run on the container named after
//! its FROM (Cosmos reads that word as an alias, so any name works there).
//!
//! A document becomes a row of its top-level fields, `id` first, without the
//! system fields `_rid`, `_self`, `_etag` and `_attachments` (`_ts` stays).
//! Save to database upserts one document per row; a new container is
//! partitioned on `/id`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::documents::{Document, Spool, documents_table, row_document};
use super::mongodb::{Read, parse_read};
use super::{
    DbAuth, DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, Refusal, ServerError,
};

/// The REST API version every request names.
const API_VERSION: &str = "2018-12-31";
/// Documents per page of a query.
const PAGE: usize = 1_000;
/// Ids asked for in one query.
const ID_BATCH: usize = 100;
/// Tries for a request the service throttled (HTTP 429).
const TRIES: u32 = 10;
/// System fields a document carries that say nothing about the data.
const SYSTEM_FIELDS: [&str; 4] = ["_rid", "_self", "_etag", "_attachments"];

enum SignIn {
    /// The account key, decoded: every request carries an HMAC of itself.
    Key(Vec<u8>),
    /// A Microsoft Entra token for `https://cosmos.azure.com`.
    Entra(String),
}

pub struct CosmosConnector {
    agent: ureq::Agent,
    /// `scheme://host[:port]`, no trailing slash.
    base: String,
    sign_in: SignIn,
    /// The database the connection names, empty for all.
    database: String,
    conn_label: String,
}

/// One answer: status, continuation token, body.
struct Answer {
    status: u16,
    continuation: Option<String>,
    body: Value,
}

/// The `authorization` header for a request signed with the account key:
/// the verb, resource type, resource link and date, HMAC-SHA256 under the
/// key, as Cosmos documents it.
pub(crate) fn key_signature(
    key: &[u8],
    verb: &str,
    resource_type: &str,
    resource_link: &str,
    date: &str,
) -> String {
    use base64::Engine as _;
    use hmac::{Hmac, KeyInit, Mac};
    let text = format!(
        "{}\n{}\n{resource_link}\n{}\n\n",
        verb.to_lowercase(),
        resource_type.to_lowercase(),
        date.to_lowercase()
    );
    let mut mac =
        Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(text.as_bytes());
    let sig = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    encode(&format!("type=master&ver=1.0&sig={sig}"))
}

fn encode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// A name as a URL path segment.
fn seg(s: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(s, KEEP).to_string()
}

/// The word right after the first FROM of a query of the user's, outside
/// its strings (Cosmos quotes them with `'` or `"`, `\` escaping).
pub(crate) fn from_word(sql: &str) -> Option<String> {
    let chars: Vec<char> = sql.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(_) if c == '\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '\'' || c == '"' => quote = Some(c),
            None if (i == 0 || !word(chars[i - 1]))
                && chars.len() >= i + 4
                && chars[i..i + 4]
                    .iter()
                    .collect::<String>()
                    .eq_ignore_ascii_case("from")
                && chars.get(i + 4).is_none_or(|n| !word(*n)) =>
            {
                let name: String = chars[i + 4..]
                    .iter()
                    .skip_while(|c| c.is_whitespace())
                    .take_while(|c| word(**c))
                    .collect();
                return Some(name).filter(|n| !n.is_empty());
            }
            None => {}
        }
        i += 1;
    }
    None
}

/// The container a query of the user's runs on: the one its FROM names
/// (exactly, else the one match ignoring case), else the database's only
/// container, since Cosmos reads that word as an alias (`FROM c`).
pub(crate) fn pick_container(word: Option<&str>, containers: &[String]) -> Option<String> {
    if let Some(w) = word {
        if let Some(c) = containers.iter().find(|c| *c == w) {
            return Some(c.clone());
        }
        let folded: Vec<&String> = containers
            .iter()
            .filter(|c| c.eq_ignore_ascii_case(w))
            .collect();
        if let [one] = folded.as_slice() {
            return Some((*one).clone());
        }
    }
    match containers {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// A stored document without the system fields.
fn clean(mut doc: Document) -> Document {
    for f in SYSTEM_FIELDS {
        doc.shift_remove(f);
    }
    doc
}

/// The value at a partition key path (`/a/b`) of a document, as the
/// partition key header carries it: `[value]`, or `[{}]` when it has none.
pub(crate) fn partition_header(doc: &Document, path: &str) -> String {
    let mut parts = path.trim_start_matches('/').split('/');
    let first = parts.next().and_then(|p| doc.get(p));
    let value = parts.try_fold(first, |v, p| Some(v?.get(p)));
    match value.flatten() {
        Some(v) if !v.is_null() => json!([v]).to_string(),
        _ => "[{}]".to_string(),
    }
}

fn id_of(doc: &Document) -> String {
    doc["id"].as_str().unwrap_or_default().to_string()
}

/// The partition key path of a container's settings.
fn partition_path(container: &Value) -> Option<String> {
    let path = container["partitionKey"]["paths"][0].as_str()?;
    Some(path.to_string())
}

/// The field of a document a partition key path (`/a/b`) starts in.
fn top_field(path: &str) -> &str {
    let path = path.trim_start_matches('/');
    path.split('/').next().unwrap_or_default()
}

/// Every document with one of these ids. An id is told apart within its
/// partition only, so one may name several.
pub(crate) fn ids_sql(ids: &[String]) -> String {
    // A text in the query language is spelled as in JSON.
    let ids: Vec<String> = ids.iter().map(|i| json!(i).to_string()).collect();
    format!("SELECT * FROM c WHERE c.id IN ({})", ids.join(", "))
}

/// A row as the document to store: its cells, with `id` as text (Cosmos
/// keeps no other kind of id) or a new one when the row has none.
pub(crate) fn row_to_store(data: &DataTable, r: usize) -> Document {
    let mut doc = row_document(data, r);
    let id = match doc.get("id") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => super::documents::new_id(),
    };
    doc.insert("id".into(), Value::String(id));
    doc
}

impl CosmosConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        if conn.host.trim().is_empty() {
            bail!(
                "connection '{}' needs the account's address as Host, such as \
                 myaccount.documents.azure.com",
                conn.name
            );
        }
        let sign_in = match &conn.auth {
            DbAuth::Password => {
                use base64::Engine as _;
                let key = super::auth::resolve_password(conn, stored)?;
                SignIn::Key(
                    base64::engine::general_purpose::STANDARD
                        .decode(key.trim())
                        .context("the account key is not the base64 text Azure shows")?,
                )
            }
            DbAuth::AzureAd => SignIn::Entra(super::auth::resolve_password(conn, stored)?),
            other => bail!(
                "Azure Cosmos DB signs in with an account key or Microsoft Entra, not {:?}",
                other.kind()
            ),
        };
        Ok(Self {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base: super::rest::base_url(conn),
            sign_in,
            database: conn.database.trim().to_string(),
            conn_label: conn.name.clone(),
        })
    }

    /// One request on the resource `link` (`dbs/a/colls/b`) of type `kind`;
    /// `path` is the URL path below the account. A throttled request waits
    /// as long as the service asks and goes again.
    fn call(
        &self,
        verb: &str,
        path: &str,
        kind: &str,
        link: &str,
        body: Option<&Value>,
        headers: &[(&str, String)],
    ) -> Result<Answer> {
        let payload = body.map(serde_json::to_vec).transpose()?;
        for attempt in 1..=TRIES {
            let date = chrono::Utc::now()
                .format("%a, %d %b %Y %H:%M:%S GMT")
                .to_string();
            let auth = match &self.sign_in {
                SignIn::Key(key) => key_signature(key, verb, kind, link, &date),
                SignIn::Entra(token) => encode(&format!("type=aad&ver=1.0&sig={token}")),
            };
            let mut req = ureq::http::Request::builder()
                .method(verb)
                .uri(format!("{}{path}", self.base))
                .header("authorization", auth)
                .header("x-ms-date", &date)
                .header("x-ms-version", API_VERSION);
            if body.is_some()
                && !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            {
                req = req.header("Content-Type", "application/json");
            }
            for (k, v) in headers {
                req = req.header(*k, v);
            }
            let sent = match &payload {
                Some(p) => self.agent.run(req.body(&p[..])?),
                None => self.agent.run(req.body(())?),
            };
            let mut resp = sent.with_context(|| format!("reaching {}", self.base))?;
            let status = resp.status().as_u16();
            let header = |name: &str| {
                resp.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string)
            };
            let continuation = header("x-ms-continuation").filter(|c| !c.is_empty());
            let retry_ms = header("x-ms-retry-after-ms").and_then(|v| v.parse::<u64>().ok());
            let text = super::rest::read_body_capped(&mut resp)?;
            if status == 429 && attempt < TRIES {
                std::thread::sleep(Duration::from_millis(retry_ms.unwrap_or(500).min(10_000)));
                continue;
            }
            let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
            return Ok(Answer {
                status,
                continuation,
                body,
            });
        }
        unreachable!("the last try returns")
    }

    /// A request whose answer must be a success; anything else is the
    /// service's error in its own words.
    fn ok(
        &self,
        verb: &str,
        path: &str,
        kind: &str,
        link: &str,
        body: Option<&Value>,
        headers: &[(&str, String)],
    ) -> Result<Answer> {
        let a = self.call(verb, path, kind, link, body, headers)?;
        if !(200..300).contains(&a.status) {
            return Err(ServerError(format!(
                "Azure Cosmos DB HTTP {}: {}",
                a.status,
                super::rest::rest_error_message(&a.body)
            ))
            .into());
        }
        Ok(a)
    }

    /// The database a statement or a save means: its own, else the
    /// connection's, else the account's only one.
    fn database_for(&self, named: &str) -> Result<String> {
        if !named.is_empty() {
            return Ok(named.to_string());
        }
        if !self.database.is_empty() {
            return Ok(self.database.clone());
        }
        match self.databases()?.as_slice() {
            [one] => Ok(one.clone()),
            _ => bail!(
                "connection '{}' has several databases: name one as its Database in \
                 Settings -> Databases",
                self.conn_label
            ),
        }
    }

    fn containers(&self, db: &str) -> Result<Vec<String>> {
        self.listing(
            &format!("/dbs/{}/colls", seg(db)),
            "colls",
            &format!("dbs/{db}"),
            "DocumentCollections",
        )
    }

    fn databases(&self) -> Result<Vec<String>> {
        self.listing("/dbs", "dbs", "", "Databases")
    }

    /// The ids of a listing, every page of it: the service answers a page at
    /// a time and says where to go on in `x-ms-continuation`.
    fn listing(&self, path: &str, kind: &str, link: &str, array: &str) -> Result<Vec<String>> {
        let mut all = super::rest::every_page(|token| {
            let headers: Vec<(&str, String)> = token
                .map(|t| ("x-ms-continuation", t.to_string()))
                .into_iter()
                .collect();
            let a = self.ok("GET", path, kind, link, None, &headers)?;
            Ok((ids(&a.body[array]), a.continuation))
        })?;
        all.sort();
        Ok(all)
    }

    /// A query on a container, page by page, `each` until it says stop or
    /// `cap` documents came.
    fn query_docs(
        &self,
        db: &str,
        coll: &str,
        sql: &str,
        range: Option<&str>,
        cap: usize,
        each: &mut dyn FnMut(Value) -> Result<()>,
    ) -> Result<()> {
        let link = format!("dbs/{db}/colls/{coll}");
        let path = format!("/dbs/{}/colls/{}/docs", seg(db), seg(coll));
        let body = json!({ "query": sql, "parameters": [] });
        let mut taken = 0usize;
        let mut continuation: Option<String> = None;
        loop {
            let mut headers = vec![
                ("x-ms-documentdb-isquery", "True".to_string()),
                ("Content-Type", "application/query+json".to_string()),
                (
                    "x-ms-documentdb-query-enablecrosspartition",
                    "True".to_string(),
                ),
                ("x-ms-max-item-count", PAGE.min(cap - taken).to_string()),
            ];
            if let Some(r) = range {
                headers.push(("x-ms-documentdb-partitionkeyrangeid", r.to_string()));
            }
            if let Some(c) = continuation.take() {
                headers.push(("x-ms-continuation", c));
            }
            let a = self.ok("POST", &path, "docs", &link, Some(&body), &headers)?;
            for doc in a.body["Documents"].as_array().into_iter().flatten() {
                if taken == cap {
                    return Ok(());
                }
                each(doc.clone())?;
                taken += 1;
            }
            match a.continuation {
                Some(c) if taken < cap => continuation = Some(c),
                _ => return Ok(()),
            }
        }
    }

    /// Up to `limit` documents of a container, the first `skip` passed over.
    fn scan(
        &self,
        db: &str,
        coll: &str,
        skip: usize,
        limit: Option<usize>,
        each: &mut dyn FnMut(Document) -> Result<()>,
    ) -> Result<()> {
        let mut seen = 0usize;
        let cap = limit.map_or(usize::MAX, |l| l.saturating_add(skip));
        self.query_docs(db, coll, "SELECT * FROM c", None, cap, &mut |v| {
            if seen < skip {
                seen += 1;
                return Ok(());
            }
            each(clean(v.as_object().cloned().unwrap_or_default()))
        })
    }

    /// Counted per partition key range, since the gateway serves an
    /// aggregate on one range only.
    fn count(&self, db: &str, coll: &str) -> Result<i64> {
        let link = format!("dbs/{db}/colls/{coll}");
        let path = format!("/dbs/{}/colls/{}/pkranges", seg(db), seg(coll));
        let a = self.ok("GET", &path, "pkranges", &link, None, &[])?;
        let mut n = 0i64;
        for range in ids(&a.body["PartitionKeyRanges"]) {
            self.query_docs(
                db,
                coll,
                "SELECT VALUE COUNT(1) FROM c",
                Some(&range),
                usize::MAX,
                &mut |v| {
                    n += v.as_i64().unwrap_or(0);
                    Ok(())
                },
            )?;
        }
        Ok(n)
    }

    fn container(&self, db: &str, coll: &str) -> Result<Option<Value>> {
        let link = format!("dbs/{db}/colls/{coll}");
        let path = format!("/dbs/{}/colls/{}", seg(db), seg(coll));
        let a = self.call("GET", &path, "colls", &link, None, &[])?;
        match a.status {
            404 => Ok(None),
            s if (200..300).contains(&s) => Ok(Some(a.body)),
            s => Err(ServerError(format!(
                "Azure Cosmos DB HTTP {s}: {}",
                super::rest::rest_error_message(&a.body)
            ))
            .into()),
        }
    }

    fn create_container(&self, db: &str, coll: &str, partition_path: &str) -> Result<()> {
        let body = json!({
            "id": coll,
            "partitionKey": { "paths": [partition_path], "kind": "Hash" }
        });
        let path = format!("/dbs/{}/colls", seg(db));
        let link = format!("dbs/{db}");
        let a = self.call("POST", &path, "colls", &link, Some(&body), &[])?;
        if a.status == 404 {
            // A database that is not there yet is made, as MongoDB does.
            self.ok("POST", "/dbs", "dbs", "", Some(&json!({ "id": db })), &[])
                .context("creating the database")?;
            self.ok("POST", &path, "colls", &link, Some(&body), &[])?;
        } else if !(200..300).contains(&a.status) {
            return Err(ServerError(format!(
                "Azure Cosmos DB HTTP {}: {}",
                a.status,
                super::rest::rest_error_message(&a.body)
            ))
            .into());
        }
        Ok(())
    }

    /// The path of a container's partition key, and with it what names one of
    /// its documents.
    fn partition_of(&self, db: &str, coll: &str) -> Result<String> {
        let c = self
            .container(db, coll)?
            .with_context(|| format!("there is no container '{coll}' in '{db}'"))?;
        Ok(partition_path(&c).unwrap_or_else(|| "/id".into()))
    }

    /// The rows `rows` of `data` as documents, each with the one the container
    /// has for it.
    fn with_stored(
        &self,
        db: &str,
        coll: &str,
        partition: &str,
        data: &DataTable,
        rows: &[usize],
    ) -> Result<Vec<(Document, Option<Document>)>> {
        let docs: Vec<Document> = rows.iter().map(|&r| row_to_store(data, r)).collect();
        let name = |d: &Document| (id_of(d), partition_header(d, partition));
        let ids: Vec<String> = docs.iter().map(id_of).collect();
        let mut stored = HashMap::new();
        self.query_docs(db, coll, &ids_sql(&ids), None, usize::MAX, &mut |v| {
            if let Value::Object(d) = v {
                stored.insert(name(&d), d);
            }
            Ok(())
        })
        .context("looking the ids up")?;
        Ok(docs
            .into_iter()
            .map(|d| {
                let old = stored.remove(&name(&d));
                (d, old)
            })
            .collect())
    }

    /// Write every row, into the document it names where there is one, which
    /// keeps its other fields. The service changes a document only as a whole
    /// (a patch takes ten fields), so it is refused when someone else changed
    /// it in between. Returns the rows it had.
    fn update_rows(&self, db: &str, coll: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let partition = self.partition_of(db, coll)?;
        let link = format!("dbs/{db}/colls/{coll}");
        let path = format!("/dbs/{}/colls/{}/docs", seg(db), seg(coll));
        let rows: Vec<usize> = (0..data.row_count()).collect();
        let mut present = HashSet::new();
        for batch in rows.chunks(ID_BATCH) {
            let docs = self.with_stored(db, coll, &partition, data, batch)?;
            for (r, (new, old)) in batch.iter().zip(docs) {
                let mut headers = vec![(
                    "x-ms-documentdb-partitionkey",
                    partition_header(&new, &partition),
                )];
                let sent = match old {
                    None => self.ok(
                        "POST",
                        &path,
                        "docs",
                        &link,
                        Some(&Value::Object(new)),
                        &headers,
                    ),
                    Some(old) => {
                        present.insert(*r);
                        let id = id_of(&new);
                        headers.extend(
                            old["_etag"]
                                .as_str()
                                .map(|tag| ("If-Match", tag.to_string())),
                        );
                        let mut doc = clean(old);
                        doc.extend(new);
                        self.ok(
                            "PUT",
                            &format!("{path}/{}", seg(&id)),
                            "docs",
                            &format!("{link}/docs/{id}"),
                            Some(&Value::Object(doc)),
                            &headers,
                        )
                    }
                };
                sent.with_context(|| format!("writing row {}", r + 1))?;
            }
        }
        Ok(present)
    }

    /// The user's SQL on the container its FROM names (see
    /// [`pick_container`]).
    fn user_sql(
        &self,
        sql: &str,
        cap: usize,
        each: &mut dyn FnMut(Document) -> Result<()>,
    ) -> Result<()> {
        let db = self.database_for("")?;
        let containers = self.containers(&db)?;
        let coll = pick_container(from_word(sql).as_deref(), &containers).with_context(|| {
            format!(
                "Name the container after FROM, such as SELECT * FROM orders o. The \
                 containers in '{db}' are {}.",
                containers.join(", ")
            )
        })?;
        self.query_docs(&db, &coll, sql, None, cap, &mut |v| {
            each(match v {
                Value::Object(m) => clean(m),
                // SELECT VALUE gives bare values: one column.
                other => [("value".to_string(), other)].into_iter().collect(),
            })
        })
    }

    fn run(&self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        let cap = crate::formats::initial_load_rows();
        match parse_read(sql, &self.database) {
            Some(Read::Ping) => {
                self.ok("GET", "/dbs", "dbs", "", None, &[])?;
                Ok((one_number("1", 1), None))
            }
            Some(Read::Count { db, coll }) => {
                let db = self.database_for(&db)?;
                Ok((one_number("n", self.count(&db, &coll)?), None))
            }
            Some(Read::Docs {
                db,
                coll,
                skip,
                limit,
            }) => {
                let db = self.database_for(&db)?;
                let mut docs = Vec::new();
                let limit = limit.unwrap_or(usize::MAX).min(cap);
                self.scan(&db, &coll, skip, Some(limit), &mut |d| {
                    docs.push(d);
                    Ok(())
                })?;
                let table = documents_table(&docs, &["id"]);
                let json = Value::Array(docs.into_iter().map(Value::Object).collect());
                Ok((table, Some(json)))
            }
            None => {
                let mut docs = Vec::new();
                self.user_sql(sql, cap, &mut |d| {
                    docs.push(d);
                    Ok(())
                })?;
                let json = Value::Array(docs.iter().cloned().map(Value::Object).collect());
                Ok((documents_table(&docs, &["id"]), Some(json)))
            }
        }
    }
}

/// The `id`s of a listing, sorted.
fn ids(list: &Value) -> Vec<String> {
    let mut out: Vec<String> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["id"].as_str().map(str::to_string))
        .collect();
    out.sort();
    out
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

impl DbConnector for CosmosConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::CosmosDb
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        if self.database.is_empty() {
            self.databases()
        } else {
            Ok(vec![self.database.clone()])
        }
    }

    fn list_tables(&mut self, _catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        let db = self.database_for(schema)?;
        self.containers(&db)
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        Ok(self.run(sql)?.0)
    }

    fn query_with_documents(&mut self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        self.run(sql)
    }

    /// The container's settings: partition key, time to live, indexing.
    fn describe_table(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
        table: &str,
    ) -> Result<DataTable> {
        let db = self.database_for(schema)?;
        let c = self
            .container(&db, table)?
            .with_context(|| format!("there is no container '{table}' in '{db}'"))?;
        let text = |v: &Value| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let rows = [
            ("partition key", text(&c["partitionKey"]["paths"])),
            ("partition kind", text(&c["partitionKey"]["kind"])),
            ("default time to live", text(&c["defaultTtl"])),
            ("indexing mode", text(&c["indexingPolicy"]["indexingMode"])),
            ("unique keys", text(&c["uniqueKeyPolicy"]["uniqueKeys"])),
        ];
        let mut out = DataTable::empty();
        out.columns = ["property", "value"]
            .iter()
            .map(|n| ColumnInfo {
                name: (*n).into(),
                data_type: "Utf8".into(),
            })
            .collect();
        out.rows = rows
            .into_iter()
            .map(|(k, v)| vec![CellValue::String(k.into()), CellValue::String(v)])
            .collect();
        Ok(out)
    }

    /// A whole container (or the user's SQL) kept on disk until its columns
    /// are known, then handed out in batches with the same columns: it is
    /// read, and billed, once.
    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let mut spool = Spool::new()?;
        match parse_read(sql, &self.database) {
            Some(Read::Docs {
                db,
                coll,
                skip,
                limit,
            }) => {
                let db = self.database_for(&db)?;
                self.scan(&db, &coll, skip, limit, &mut |d| spool.push(&d))
                    .with_context(|| format!("reading '{coll}' on '{}'", self.conn_label))?;
            }
            Some(_) => {
                let t = self.query(sql)?;
                if t.row_count() > 0 {
                    sink(t)?;
                }
                return Ok(());
            }
            None => self.user_sql(sql, usize::MAX, &mut |d| spool.push(&d))?,
        }
        spool.replay(&["id"], batch_rows, sink)
    }

    fn own_key(&mut self, schema: &str, table: &str) -> Result<Vec<String>> {
        let db = self.database_for(schema.trim())?;
        let partition = self.partition_of(&db, table.trim())?;
        let mut key = vec!["id".to_string()];
        key.extend(Some(top_field(&partition).to_string()).filter(|f| f != "id"));
        Ok(key)
    }

    fn present(&mut self, schema: &str, table: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let db = self.database_for(schema.trim())?;
        let coll = table.trim();
        let partition = self.partition_of(&db, coll)?;
        let rows: Vec<usize> = (0..data.row_count()).collect();
        let mut present = HashSet::new();
        for batch in rows.chunks(ID_BATCH) {
            let docs = self.with_stored(&db, coll, &partition, data, batch)?;
            let there = batch.iter().zip(docs).filter(|(_, (_, old))| old.is_some());
            present.extend(there.map(|(r, _)| *r));
        }
        Ok(present)
    }

    fn execute(&mut self, _sql: &str) -> Result<u64> {
        Err(Refusal(format!(
            "Octa did not send this to '{}', because the SQL of Azure Cosmos DB only reads. \
             Save to database writes to it.",
            self.conn_label
        ))
        .into())
    }

    fn write_table(
        &mut self,
        catalog: Option<&str>,
        schema: &str,
        table: &str,
        mode: DbWriteMode,
        data: &DataTable,
    ) -> Result<DbWriteReport> {
        super::reject_catalog(DbEngine::CosmosDb, catalog)?;
        let db = self.database_for(schema.trim())?;
        let coll = table.trim();
        if let DbWriteMode::Update(key) = &mode {
            super::upsert::check_own_key(self, schema, table, data, key)?;
            let present = self.update_rows(&db, coll, data)?;
            return Ok(super::upsert::own_key_report(data.row_count(), &present));
        }
        let existing = self.container(&db, coll)?;
        if mode == DbWriteMode::Create && existing.is_some() {
            bail!("'{coll}' already exists. Choose Append or Replace to write into it.");
        }
        let old_path = existing.as_ref().and_then(partition_path);
        // Replace keeps the partition key when the data has its field.
        let keeps = |p: &str| {
            let top = top_field(p);
            top == "id" || data.columns.iter().any(|c| c.name == top)
        };
        let partition = match (&mode, old_path) {
            (DbWriteMode::Append, Some(p)) => p,
            (DbWriteMode::Replace, Some(p)) if keeps(&p) => p,
            (DbWriteMode::Create | DbWriteMode::Append | DbWriteMode::Replace, _) => {
                "/id".to_string()
            }
            (DbWriteMode::Update(_), _) => unreachable!("updated above"),
        };
        let link = format!("dbs/{db}/colls/{coll}");
        let created = match (mode, existing.is_some()) {
            (DbWriteMode::Append, true) => false,
            (DbWriteMode::Replace, true) => {
                self.ok(
                    "DELETE",
                    &format!("/dbs/{}/colls/{}", seg(&db), seg(coll)),
                    "colls",
                    &link,
                    None,
                    &[],
                )
                .context("deleting the old container")?;
                self.create_container(&db, coll, &partition)?;
                true
            }
            (DbWriteMode::Create | DbWriteMode::Append | DbWriteMode::Replace, _) => {
                self.create_container(&db, coll, &partition)
                    .context("creating the container")?;
                true
            }
            (DbWriteMode::Update(_), _) => unreachable!("updated above"),
        };
        // ponytail: one request per row; a transactional batch per
        // partition key if large saves get common.
        let path = format!("/dbs/{}/colls/{}/docs", seg(&db), seg(coll));
        for r in 0..data.row_count() {
            let doc = Value::Object(row_to_store(data, r));
            let headers = [
                (
                    "x-ms-documentdb-partitionkey",
                    partition_header(doc.as_object().expect("an object"), &partition),
                ),
                ("x-ms-documentdb-is-upsert", "True".to_string()),
            ];
            self.ok("POST", &path, "docs", &link, Some(&doc), &headers)
                .with_context(|| format!("writing row {}", r + 1))?;
        }
        Ok(DbWriteReport {
            rows_written: data.row_count(),
            created,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "cosmosdb_tests.rs"]
mod tests;
