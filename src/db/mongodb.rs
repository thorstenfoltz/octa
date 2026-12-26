//! MongoDB connector, through the official driver (`mongodb`, pure Rust).
//!
//! MongoDB has no SQL. This connector reads the few statements Octa itself
//! writes for any engine: `SELECT 1` (Test connection), `SELECT * FROM
//! "db"."coll"` with an optional `LIMIT` (a tab, a library, an export), the
//! same wrapped by [`super::paged_sql`] (a page) and `SELECT COUNT(*) AS n
//! FROM ...` (a row count). Anything else is a query in MongoDB's own
//! language, as `mongosh` writes it ([`super::mongo_shell`]): the editor's,
//! `--db-query`'s and `query_db`'s. A database is a schema, a collection a
//! table.
//!
//! A collection becomes a table of its **top-level** fields; a nested object
//! or array is JSON text in its cell. The tab also gets the documents
//! themselves for its JSON view (`query_with_documents`). A full read
//! (`fetch_batches`: export, copy, a library) first asks the server for every
//! field the collection holds and its types, in one aggregation, so every
//! batch has the same columns.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::{ClientOptions, Credential, ServerAddress, Tls, TlsOptions};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::{
    DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, Refusal, ServerError, auth,
    runtime,
};

/// Wait for one of the driver's actions (they are `IntoFuture`, not futures).
fn wait<F: std::future::IntoFuture>(action: F) -> F::Output {
    runtime().block_on(action.into_future())
}

/// Databases MongoDB keeps for itself, left out of the listing.
const SYSTEM_DATABASES: &[&str] = &["admin", "config", "local"];

/// Documents written per `insert_many`.
const INSERT_BATCH: usize = 1_000;

pub struct MongoConnector {
    client: mongodb::Client,
    /// The connection's database; a statement naming only a collection reads it.
    database: String,
    conn_label: String,
}

/// One of the statements this connector reads.
#[derive(Debug, PartialEq)]
pub(crate) enum Read {
    Ping,
    Count {
        db: String,
        coll: String,
    },
    Docs {
        db: String,
        coll: String,
        skip: usize,
        limit: Option<usize>,
    },
}

/// `"a"` or `"a"."b"` as written by `DbEngine::quote_ident`, `""` doubled.
fn parse_name(s: &str) -> Option<(Option<String>, String)> {
    let mut parts = Vec::new();
    let mut rest = s.trim();
    loop {
        let body = rest.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = body.char_indices();
        let end = loop {
            let (i, c) = chars.next()?;
            if c == '"' {
                if body[i + 1..].starts_with('"') {
                    out.push('"');
                    chars.next();
                } else {
                    break i + 1;
                }
            } else {
                out.push(c);
            }
        };
        parts.push(out);
        rest = body[end..].trim_start();
        match rest.strip_prefix('.') {
            Some(r) => rest = r.trim_start(),
            None => break,
        }
    }
    if !rest.is_empty() {
        return None;
    }
    match parts.len() {
        1 => Some((None, parts.remove(0))),
        2 => {
            let coll = parts.remove(1);
            Some((Some(parts.remove(0)), coll))
        }
        _ => None,
    }
}

/// Which of Octa's own statements `sql` is; `None` for anything else.
pub(crate) fn parse_read(sql: &str, default_db: &str) -> Option<Read> {
    let (base, page) = match super::sql_builders::unwrap_page(sql) {
        Some((base, limit, offset)) => (base, Some((limit, offset))),
        None => (sql.trim(), None),
    };
    let upper = base.to_ascii_uppercase();
    if page.is_none() {
        let words: Vec<&str> = upper.split_whitespace().collect();
        if matches!(words.as_slice(), ["SELECT", "1"] | ["SELECT", "1", "AS", _]) {
            return Some(Read::Ping);
        }
    }
    let db = |d: Option<String>| d.unwrap_or_else(|| default_db.to_string());
    if page.is_none()
        && let Some(rest) = upper
            .strip_prefix("SELECT COUNT(*) AS N FROM ")
            .map(|_| &base["SELECT COUNT(*) AS n FROM ".len()..])
    {
        let (d, coll) = parse_name(rest)?;
        return Some(Read::Count { db: db(d), coll });
    }
    let rest = upper
        .strip_prefix("SELECT * FROM ")
        .map(|_| &base["SELECT * FROM ".len()..])?;
    // An optional trailing `LIMIT n`, from `select_sample_sql`.
    let (name, limit) = match rest.rsplit_once(" LIMIT ") {
        Some((name, n)) if n.trim().parse::<usize>().is_ok() => {
            (name, n.trim().parse::<usize>().ok())
        }
        _ => (rest, None),
    };
    let (d, coll) = parse_name(name)?;
    let (skip, limit) = match page {
        Some((page_limit, offset)) => (
            offset,
            Some(limit.map_or(page_limit, |l| l.min(page_limit))),
        ),
        None => (0, limit),
    };
    Some(Read::Docs {
        db: db(d),
        coll,
        skip,
        limit,
    })
}

impl MongoConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let password = if conn.username.trim().is_empty() {
            None
        } else {
            Some(auth::resolve_password(conn, stored)?)
        };
        let options = runtime()
            .block_on(options(conn, password))
            .with_context(|| format!("reading the address of '{}'", conn.name))?;
        // The client starts its monitors on the runtime it is created in.
        let client = {
            let _inside = runtime().enter();
            mongodb::Client::with_options(options).context("starting the client")?
        };
        let me = Self {
            client,
            database: conn.database.trim().to_string(),
            conn_label: conn.name.clone(),
        };
        // The driver connects lazily; ping so a wrong password or address
        // fails here and not at the first click.
        wait(me.client.database("admin").run_command(doc! { "ping": 1 }))
            .map_err(mongo_error)
            .with_context(|| format!("connecting to {}", conn.target_text()))?;
        Ok(me)
    }

    /// The database a save means: the named one, else the connection's.
    fn database_for<'a>(&'a self, schema: &'a str) -> Result<&'a str> {
        let db = match schema.trim() {
            "" => self.database.as_str(),
            _ => schema,
        };
        if db.is_empty() {
            bail!("say which MongoDB database to write into");
        }
        Ok(db)
    }

    fn collection(&self, db: &str, coll: &str) -> mongodb::Collection<Document> {
        self.client.database(db).collection(coll)
    }

    /// Up to `limit` documents of `db.coll` after `skip`, in `_id` order so
    /// pages neither repeat nor skip one.
    fn documents(&self, db: &str, coll: &str, skip: usize, limit: usize) -> Result<Vec<Document>> {
        runtime()
            .block_on(async {
                let collection = self.collection(db, coll);
                let mut find = collection.find(doc! {}).sort(doc! { "_id": 1 });
                if skip > 0 {
                    find = find.skip(skip as u64);
                }
                if limit < i64::MAX as usize {
                    find = find.limit(limit as i64);
                }
                let cursor = find.await?;
                cursor.try_collect::<Vec<Document>>().await
            })
            .map_err(mongo_error)
            .with_context(|| format!("reading '{db}.{coll}' on '{}'", self.conn_label))
    }

    /// Every top-level field `db.coll` holds, with the BSON types it holds
    /// there and in how many documents, read by the server in one pass.
    fn fields(&self, db: &str, coll: &str) -> Result<Vec<(String, Vec<String>, i64)>> {
        let pipeline = vec![
            doc! { "$project": { "k": { "$objectToArray": "$$ROOT" } } },
            doc! { "$unwind": "$k" },
            doc! { "$group": {
                "_id": "$k.k",
                "types": { "$addToSet": { "$type": "$k.v" } },
                "documents": { "$sum": 1 },
            } },
            doc! { "$sort": { "_id": 1 } },
        ];
        let rows: Vec<Document> = runtime()
            .block_on(async {
                let cursor = self
                    .collection(db, coll)
                    .aggregate(pipeline)
                    .allow_disk_use(true)
                    .await?;
                cursor.try_collect().await
            })
            .map_err(mongo_error)
            .with_context(|| format!("listing the fields of '{db}.{coll}'"))?;
        Ok(rows
            .into_iter()
            .filter_map(|d| {
                let name = d.get_str("_id").ok()?.to_string();
                let types = d
                    .get_array("types")
                    .map(|a| {
                        a.iter()
                            .filter_map(|t| t.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let n = d
                    .get("documents")
                    .and_then(|v| v.as_i64().or_else(|| v.as_i32().map(i64::from)))
                    .unwrap_or(0);
                Some((name, types, n))
            })
            .collect())
    }

    /// One of Octa's own statements, or a query in MongoDB's language.
    fn run(&self, sql: &str) -> Result<(DataTable, Option<serde_json::Value>)> {
        let Some(read) = parse_read(sql, &self.database) else {
            return self.run_shell(sql);
        };
        match read {
            Read::Ping => {
                wait(
                    self.client
                        .database("admin")
                        .run_command(doc! { "ping": 1 }),
                )
                .map_err(mongo_error)?;
                let mut t = DataTable::empty();
                t.columns = vec![ColumnInfo {
                    name: "1".into(),
                    data_type: "Int64".into(),
                }];
                t.rows = vec![vec![CellValue::Int(1)]];
                Ok((t, None))
            }
            Read::Count { db, coll } => {
                let n = wait(self.collection(&db, &coll).count_documents(doc! {}))
                    .map_err(mongo_error)?;
                let mut t = DataTable::empty();
                t.columns = vec![ColumnInfo {
                    name: "n".into(),
                    data_type: "Int64".into(),
                }];
                t.rows = vec![vec![CellValue::Int(i64::try_from(n).unwrap_or(i64::MAX))]];
                Ok((t, None))
            }
            Read::Docs {
                db,
                coll,
                skip,
                limit,
            } => {
                let cap = limit
                    .unwrap_or(usize::MAX)
                    .min(crate::formats::initial_load_rows());
                let docs = self.documents(&db, &coll, skip, cap)?;
                let table = documents_table(&docs, None);
                let json = serde_json::Value::Array(
                    docs.into_iter()
                        .map(|d| Bson::Document(d).into_relaxed_extjson())
                        .collect(),
                );
                Ok((table, Some(json)))
            }
        }
    }
}

impl MongoConnector {
    /// A query as `mongosh` writes it, refused in words when Octa cannot read
    /// it or it would write.
    /// `text` read as a query, with the database it runs on; a text Octa
    /// cannot read, or one naming no database, is refused unsent.
    fn shell_query(&self, text: &str) -> Result<(super::mongo_shell::ShellQuery, String)> {
        let q = super::mongo_shell::parse(text).map_err(|e| {
            Refusal(format!(
                "Octa did not send this to '{}', because it could not read it as a MongoDB \
                 query. {}.",
                self.conn_label,
                e.located(text)
            ))
        })?;
        let db = match q.db.as_deref().or(Some(self.database.as_str())) {
            Some(d) if !d.is_empty() => d.to_string(),
            _ => {
                return Err(Refusal(format!(
                    "Octa did not send this to '{}', because the connection names no database. \
                     Name one in the query, as in db.getSiblingDB(\"shop\").{}.find().",
                    self.conn_label, q.coll
                ))
                .into());
            }
        };
        Ok((q, db))
    }

    /// The server's plan for a query in the shell's language: the `explain`
    /// command at `queryPlanner`, which plans and runs nothing.
    fn explain_shell(&self, text: &str) -> Result<serde_json::Value> {
        let (q, db) = self.shell_query(text)?;
        let answer = wait(self.client.database(&db).run_command(q.explain_command()))
            .map_err(mongo_error)
            .with_context(|| format!("planning the query on '{db}.{}'", q.coll))?;
        Ok(Bson::Document(answer).into_relaxed_extjson())
    }

    fn run_shell(&self, text: &str) -> Result<(DataTable, Option<serde_json::Value>)> {
        use super::mongo_shell::Op;
        let (q, db) = self.shell_query(text)?;
        let coll = self.collection(&db, &q.coll);
        let cap = crate::formats::initial_load_rows();
        let read = |what: &str| format!("running {what} on '{db}.{}'", q.coll);
        let docs = match q.op {
            Op::Count { filter } => {
                let n = wait(coll.count_documents(filter))
                    .map_err(mongo_error)
                    .with_context(|| read("countDocuments"))?;
                return Ok((count_table(n), None));
            }
            Op::EstimatedCount => {
                let n = wait(coll.estimated_document_count())
                    .map_err(mongo_error)
                    .with_context(|| read("estimatedDocumentCount"))?;
                return Ok((count_table(n), None));
            }
            Op::Distinct { field, filter } => {
                let mut values = wait(coll.distinct(&field, filter))
                    .map_err(mongo_error)
                    .with_context(|| read("distinct"))?;
                values.truncate(cap);
                let kinds = values.iter().filter_map(kind_of).collect();
                let column = ColumnInfo {
                    name: field,
                    data_type: column_type(&kinds).to_string(),
                };
                let mut t = DataTable::empty();
                t.rows = values
                    .into_iter()
                    .map(|v| vec![fit(bson_cell(v), &column.data_type)])
                    .collect();
                t.columns = vec![column];
                return Ok((t, None));
            }
            Op::Find {
                filter,
                projection,
                sort,
                skip,
                limit,
            } => runtime()
                .block_on(async {
                    let mut find = coll.find(filter);
                    if let Some(p) = projection {
                        find = find.projection(p);
                    }
                    if let Some(s) = sort {
                        find = find.sort(s);
                    }
                    if skip > 0 {
                        find = find.skip(skip);
                    }
                    let take = limit.map_or(cap, |l| usize::try_from(l).unwrap_or(cap).min(cap));
                    find = find.limit(i64::try_from(take).unwrap_or(i64::MAX));
                    first_documents(find.await?, take).await
                })
                .map_err(mongo_error)
                .with_context(|| read("find"))?,
            Op::Aggregate {
                pipeline,
                allow_disk_use,
            } => runtime()
                .block_on(async {
                    let mut aggregate = coll.aggregate(pipeline);
                    if let Some(a) = allow_disk_use {
                        aggregate = aggregate.allow_disk_use(a);
                    }
                    first_documents(aggregate.await?, cap).await
                })
                .map_err(mongo_error)
                .with_context(|| read("aggregate"))?,
        };
        let table = documents_table(&docs, None);
        let json = serde_json::Value::Array(
            docs.into_iter()
                .map(|d| Bson::Document(d).into_relaxed_extjson())
                .collect(),
        );
        Ok((table, Some(json)))
    }
}

/// Up to `cap` documents from a cursor: the rows-loaded-on-open setting is
/// the editor's cap for every engine.
async fn first_documents(
    mut cursor: mongodb::Cursor<Document>,
    cap: usize,
) -> mongodb::error::Result<Vec<Document>> {
    let mut docs = Vec::new();
    while docs.len() < cap
        && let Some(d) = cursor.try_next().await?
    {
        docs.push(d);
    }
    Ok(docs)
}

/// A count as a one-cell table, `count` as `mongosh` names it.
fn count_table(n: u64) -> DataTable {
    let mut t = DataTable::empty();
    t.columns = vec![ColumnInfo {
        name: "count".into(),
        data_type: "Int64".into(),
    }];
    t.rows = vec![vec![CellValue::Int(i64::try_from(n).unwrap_or(i64::MAX))]];
    t
}

/// The client options: hosts (or the SRV record), credentials, TLS.
async fn options(conn: &DbConnection, password: Option<String>) -> Result<ClientOptions> {
    let through = conn.is_tunnelled()
        || conn
            .tls
            .connect_via
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty());
    let mut options = if conn.srv && !through {
        // The seed list's TXT record may add options (replica set, auth
        // source); the parse reads them.
        ClientOptions::parse(format!("mongodb+srv://{}", conn.host.trim())).await?
    } else {
        let hosts: Vec<ServerAddress> = if through {
            let (host, port) = conn.dial_target();
            vec![ServerAddress::Tcp {
                host,
                port: Some(port),
            }]
        } else {
            conn.host
                .split(',')
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(|h| match h.rsplit_once(':') {
                    Some((host, port)) if port.parse::<u16>().is_ok() && !host.contains(':') => {
                        ServerAddress::Tcp {
                            host: host.to_string(),
                            port: port.parse().ok(),
                        }
                    }
                    _ => ServerAddress::Tcp {
                        host: h.to_string(),
                        port: Some(conn.port),
                    },
                })
                .collect()
        };
        let mut o = ClientOptions::default();
        // One address: talk to that server only, as `mongosh` does, so a
        // replica set member behind a jump host or a mapped port is reached
        // and not the names it announces. Reads may then come from a
        // secondary.
        if hosts.len() == 1 {
            o.direct_connection = Some(true);
            o.selection_criteria = Some(mongodb::options::SelectionCriteria::ReadPreference(
                mongodb::options::ReadPreference::PrimaryPreferred { options: None },
            ));
        }
        o.hosts = hosts;
        o
    };
    if let Some(password) = password {
        options.credential = Some(
            Credential::builder()
                .username(conn.username.trim().to_string())
                .password(password)
                .source(
                    conn.auth_database
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("admin")
                        .to_string(),
                )
                .build(),
        );
    }
    options.tls = tls(conn);
    options.server_selection_timeout = Some(std::time::Duration::from_secs(15));
    options.connect_timeout = Some(std::time::Duration::from_secs(10));
    options.app_name = Some("Octa".to_string());
    // Azure Cosmos DB for MongoDB (RU) and Amazon DocumentDB refuse a write
    // that asks to be retried, and a connection string cannot be given here
    // to switch it off. MongoDB itself loses only the one automatic retry
    // of a write cut off by a failover.
    options.retry_writes = Some(false);
    Ok(options)
}

/// The SSL mode as the driver's TLS options. MongoDB cannot fall back from
/// TLS to plain text on one connection, so `prefer` means TLS for a DNS seed
/// list (Atlas requires it) and plain text otherwise, as `mongosh` does. The
/// driver checks a certificate's name whenever it checks the certificate, so
/// there is no verify-ca (`TlsMode::offered`); a saved one checks both.
fn tls(conn: &DbConnection) -> Option<Tls> {
    use super::tls::TlsMode;
    let mode = super::tls::effective_mode(conn);
    let options = |check: bool| {
        let mut t = TlsOptions::default();
        t.allow_invalid_certificates = Some(!check);
        t.ca_file_path = conn.tls.ca_path();
        Some(Tls::Enabled(t))
    };
    match mode {
        TlsMode::Disable => Some(Tls::Disabled),
        TlsMode::Prefer if !conn.srv => Some(Tls::Disabled),
        TlsMode::Prefer | TlsMode::Require => options(false),
        TlsMode::VerifyCa | TlsMode::VerifyFull => options(true),
    }
}

/// A server's refusal named as the server's.
fn mongo_error(e: mongodb::error::Error) -> anyhow::Error {
    use mongodb::error::ErrorKind;
    match e.kind.as_ref() {
        ErrorKind::Command(_)
        | ErrorKind::Write(_)
        | ErrorKind::InsertMany(_)
        | ErrorKind::BulkWrite(_)
        | ErrorKind::Authentication { .. } => ServerError(e.to_string()).into(),
        _ => anyhow::anyhow!(e),
    }
}

/// What a BSON value is, for typing its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Int,
    Float,
    Decimal,
    Bool,
    Date,
    Binary,
    Text,
}

fn kind_of(v: &Bson) -> Option<Kind> {
    Some(match v {
        Bson::Null | Bson::Undefined => return None,
        Bson::Int32(_) | Bson::Int64(_) => Kind::Int,
        Bson::Double(_) => Kind::Float,
        Bson::Decimal128(_) => Kind::Decimal,
        Bson::Boolean(_) => Kind::Bool,
        Bson::DateTime(_) => Kind::Date,
        Bson::Binary(b) if b.subtype == mongodb::bson::spec::BinarySubtype::Generic => Kind::Binary,
        _ => Kind::Text,
    })
}

/// The same for a `$type` name, as the field listing reports it.
fn kind_of_name(t: &str) -> Option<Kind> {
    Some(match t {
        "null" | "undefined" | "missing" => return None,
        "int" | "long" => Kind::Int,
        "double" => Kind::Float,
        "decimal" => Kind::Decimal,
        "bool" => Kind::Bool,
        "date" => Kind::Date,
        // A generic binary; other subtypes read as text, but the listing
        // cannot tell them apart, so a mixed column ends up text anyway.
        "binData" => Kind::Binary,
        _ => Kind::Text,
    })
}

/// The column type for the kinds a field holds: one kind keeps its type,
/// whole and fractional numbers make a double (a decimal among them a
/// decimal), anything else mixed is text.
fn column_type(kinds: &std::collections::HashSet<Kind>) -> &'static str {
    use Kind::*;
    let numbers = kinds.iter().all(|k| matches!(k, Int | Float | Decimal));
    match () {
        _ if kinds.is_empty() => "Utf8",
        _ if numbers && kinds.contains(&Decimal) => crate::data::decimal::SERVER_DECIMAL,
        _ if numbers && kinds.contains(&Float) => "Float64",
        _ if numbers => "Int64",
        _ if kinds.len() > 1 => "Utf8",
        _ => match kinds.iter().next().copied().unwrap_or(Text) {
            Bool => "Boolean",
            Date => "Timestamp(Microsecond, None)",
            Binary => "Binary",
            _ => "Utf8",
        },
    }
}

/// One BSON value as a cell. Objects, arrays and the rarer types are their
/// relaxed Extended JSON, the form `mongosh` and Compass show.
fn bson_cell(v: Bson) -> CellValue {
    match v {
        Bson::Null | Bson::Undefined => CellValue::Null,
        Bson::Int32(i) => CellValue::Int(i.into()),
        Bson::Int64(i) => CellValue::Int(i),
        Bson::Double(f) => CellValue::Float(f),
        Bson::Decimal128(d) => crate::data::decimal::server_decimal_cell(&d.to_string()),
        Bson::Boolean(b) => CellValue::Bool(b),
        Bson::String(s) | Bson::Symbol(s) => CellValue::String(s),
        Bson::ObjectId(o) => CellValue::String(o.to_hex()),
        Bson::DateTime(d) => chrono::DateTime::from_timestamp_millis(d.timestamp_millis())
            .map_or_else(
                || CellValue::String(d.timestamp_millis().to_string()),
                |t| CellValue::DateTime(super::datetime_text(&t.naive_utc())),
            ),
        Bson::Binary(b) if b.subtype == mongodb::bson::spec::BinarySubtype::Generic => {
            CellValue::Binary(b.bytes)
        }
        other => CellValue::Nested(other.into_relaxed_extjson().to_string()),
    }
}

/// A cell put into the column type its field settled on, so every batch of a
/// full read carries the types its first did.
fn fit(cell: CellValue, data_type: &str) -> CellValue {
    match (cell, data_type) {
        (CellValue::Null, _) => CellValue::Null,
        (CellValue::Int(i), "Float64") => CellValue::Float(i as f64),
        (c @ (CellValue::String(_) | CellValue::Nested(_)), "Utf8") => c,
        (c, "Utf8") => CellValue::String(c.to_string()),
        (c, _) => c,
    }
}

/// Documents as a table: `_id` first, then the fields in the order they first
/// appear, or the given `columns` (a full read's settled list).
fn documents_table(docs: &[Document], columns: Option<&[ColumnInfo]>) -> DataTable {
    let columns: Vec<ColumnInfo> = match columns {
        Some(c) => c.to_vec(),
        None => {
            let mut names: Vec<String> = Vec::new();
            let mut kinds: std::collections::HashMap<String, std::collections::HashSet<Kind>> =
                Default::default();
            for d in docs {
                for (k, v) in d {
                    if !names.contains(k) {
                        names.push(k.clone());
                    }
                    if let Some(kind) = kind_of(v) {
                        kinds.entry(k.clone()).or_default().insert(kind);
                    }
                }
            }
            if let Some(i) = names.iter().position(|n| n == "_id") {
                let id = names.remove(i);
                names.insert(0, id);
            }
            names
                .into_iter()
                .map(|n| ColumnInfo {
                    data_type: column_type(&kinds.get(&n).cloned().unwrap_or_default()).to_string(),
                    name: n,
                })
                .collect()
        }
    };
    let mut table = DataTable::empty();
    table.rows = docs
        .iter()
        .map(|d| {
            columns
                .iter()
                .map(|c| {
                    d.get(&c.name)
                        .cloned()
                        .map_or(CellValue::Null, |v| fit(bson_cell(v), &c.data_type))
                })
                .collect()
        })
        .collect();
    table.columns = columns;
    table
}

/// A cell as the BSON value a document stores. A JSON-text cell (a nested
/// value as Octa read it) goes back as the object or array it was; an `_id`
/// of 24 hex digits goes back as the ObjectId it came from.
pub(crate) fn cell_bson(c: &CellValue, column: &ColumnInfo) -> Bson {
    use mongodb::bson::oid::ObjectId;
    // A zoned column's cells are clocks in its zone, a date here is UTC.
    let utc = crate::data::date_infer::utc_cell(c, &column.data_type);
    let c = utc.as_ref().unwrap_or(c);
    match c {
        CellValue::Null => Bson::Null,
        CellValue::Int(i) => Bson::Int64(*i),
        CellValue::Float(f) => Bson::Double(*f),
        CellValue::Bool(b) => Bson::Boolean(*b),
        CellValue::String(s) => {
            if column.name == "_id"
                && let Ok(o) = ObjectId::parse_str(s)
            {
                return Bson::ObjectId(o);
            }
            if crate::data::decimal::decimal_parts(&column.data_type).is_some()
                && let Ok(d) = s.trim().parse::<mongodb::bson::Decimal128>()
            {
                return Bson::Decimal128(d);
            }
            Bson::String(s.clone())
        }
        CellValue::Nested(s) => serde_json::from_str::<serde_json::Value>(s)
            .ok()
            .and_then(|v| Bson::try_from(v).ok())
            .unwrap_or_else(|| Bson::String(s.clone())),
        CellValue::Date(s) | CellValue::DateTime(s) => {
            let t = s.trim();
            chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f")
                .or_else(|_| {
                    chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d")
                        .map(|d| d.and_hms_opt(0, 0, 0).unwrap_or_default())
                })
                .map(|d| {
                    Bson::DateTime(mongodb::bson::DateTime::from_millis(
                        d.and_utc().timestamp_millis(),
                    ))
                })
                .unwrap_or_else(|_| Bson::String(s.clone()))
        }
        CellValue::Binary(b) => Bson::Binary(mongodb::bson::Binary {
            subtype: mongodb::bson::spec::BinarySubtype::Generic,
            bytes: b.clone(),
        }),
        CellValue::Time(_) | CellValue::Duration(_) => Bson::String(c.to_string()),
    }
}

/// Row `r` as a document.
pub(crate) fn row_bson(data: &DataTable, r: usize) -> Document {
    let columns = data.columns.iter().enumerate();
    columns
        .map(|(c, col)| {
            let cell = data.get(r, c).unwrap_or(&CellValue::Null);
            (col.name.clone(), cell_bson(cell, col))
        })
        .collect()
}

fn insert_rows(
    collection: &mongodb::Collection<Document>,
    data: &DataTable,
    rows: &[usize],
) -> Result<()> {
    for batch in rows.chunks(INSERT_BATCH) {
        let docs: Vec<Document> = batch.iter().map(|&r| row_bson(data, r)).collect();
        wait(collection.insert_many(docs))
            .map_err(mongo_error)
            .with_context(|| {
                let (first, last) = (batch[0] + 1, batch[batch.len() - 1] + 1);
                format!("inserting documents {first} to {last}")
            })?;
    }
    Ok(())
}

/// Set the fields of the `present` rows in their documents, which keep their
/// other fields, and insert the rest.
/// ponytail: a request per updated document; `bulk_write` needs MongoDB 8.
fn update_rows(
    collection: &mongodb::Collection<Document>,
    data: &DataTable,
    present: &HashSet<usize>,
) -> Result<()> {
    let (old, new): (Vec<usize>, Vec<usize>) =
        (0..data.row_count()).partition(|r| present.contains(r));
    for r in old {
        let mut fields = row_bson(data, r);
        let id = fields.remove("_id");
        if fields.is_empty() {
            continue;
        }
        wait(collection.update_one(doc! { "_id": id }, doc! { "$set": fields }))
            .map_err(mongo_error)
            .with_context(|| format!("updating document {}", r + 1))?;
    }
    insert_rows(collection, data, &new)
}

/// A count out of a `$collStats` answer: Int32, Int64 or Double depending on
/// its size. Negative reads as none.
pub(crate) fn bson_count(b: Option<&Bson>) -> Option<u64> {
    match b? {
        Bson::Int32(n) => u64::try_from(*n).ok(),
        Bson::Int64(n) => u64::try_from(*n).ok(),
        Bson::Double(f) if f.is_finite() && *f >= 0.0 => Some(f.round() as u64),
        _ => None,
    }
}

/// Whether the server refused because the name is a view, which has no stats.
fn is_view_refusal(e: &mongodb::error::Error) -> bool {
    // CommandNotSupportedOnView
    matches!(e.kind.as_ref(), mongodb::error::ErrorKind::Command(c) if c.code == 166)
}

impl DbConnector for MongoConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::MongoDb
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        // A user allowed one database often may not list the others.
        if !self.database.is_empty() {
            return Ok(vec![self.database.clone()]);
        }
        let mut names = wait(self.client.list_database_names())
            .map_err(mongo_error)
            .context("listing databases")?;
        names.retain(|n| !SYSTEM_DATABASES.contains(&n.as_str()));
        names.sort();
        Ok(names)
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        Ok(crate::db::overview::names_only(
            self.list_tables_with_kind(catalog, schema)?,
        ))
    }

    /// Collections and views (`collection_type`), system collections left
    /// out.
    fn list_tables_with_kind(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<Vec<(String, crate::db::overview::TableKind)>> {
        use crate::db::overview::TableKind;
        let db = self.client.database(schema);
        let specs: Vec<mongodb::results::CollectionSpecification> =
            wait(async { db.list_collections().await?.try_collect().await })
                .map_err(mongo_error)
                .with_context(|| format!("listing the collections of {schema}"))?;
        let mut out: Vec<(String, TableKind)> = specs
            .into_iter()
            .filter(|s| !s.name.starts_with("system."))
            .map(|s| {
                let kind = match s.collection_type {
                    mongodb::results::CollectionType::View => TableKind::View,
                    _ => TableKind::Table,
                };
                (s.name, kind)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    /// `$collStats` per collection: documents and bytes on disk. A view has
    /// no stats; a collection the server refuses them for keeps its name with
    /// no figures, and the first refusal says why.
    fn table_facts(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<crate::db::overview::SchemaFacts> {
        use crate::db::overview::{SchemaFacts, TableFacts, TableKind};
        let mut out = SchemaFacts::default();
        for name in self.list_tables(None, schema)? {
            let stats = runtime().block_on(async {
                let mut cursor = self
                    .collection(schema, &name)
                    .aggregate(vec![doc! { "$collStats": { "storageStats": {} } }])
                    .await?;
                cursor.try_next().await
            });
            let mut facts = TableFacts::named(schema, name);
            match stats {
                Ok(d) => {
                    let storage = d.as_ref().and_then(|d| d.get_document("storageStats").ok());
                    facts.rows = bson_count(storage.and_then(|s| s.get("count")));
                    facts.size_bytes = bson_count(storage.and_then(|s| s.get("storageSize")));
                }
                Err(e) if is_view_refusal(&e) => facts.kind = TableKind::View,
                Err(e) => {
                    out.names_only
                        .get_or_insert_with(|| format!("{:#}", mongo_error(e)));
                }
            }
            out.tables.push(facts);
        }
        Ok(out)
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        Ok(self.run(sql)?.0)
    }

    fn explain_json(&mut self, query: &str) -> Result<serde_json::Value> {
        self.explain_shell(query)
    }

    fn query_with_documents(
        &mut self,
        sql: &str,
    ) -> Result<(DataTable, Option<serde_json::Value>)> {
        self.run(sql)
    }

    fn describe_table(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
        table: &str,
    ) -> Result<DataTable> {
        let fields = self.fields(schema, table)?;
        let mut t = DataTable::empty();
        t.columns = vec![
            ColumnInfo {
                name: "column_name".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "types".into(),
                data_type: "Utf8".into(),
            },
            ColumnInfo {
                name: "documents".into(),
                data_type: "Int64".into(),
            },
        ];
        t.rows = fields
            .into_iter()
            .map(|(name, types, n)| {
                vec![
                    CellValue::String(name),
                    CellValue::String(types.join(", ")),
                    CellValue::Int(n),
                ]
            })
            .collect();
        Ok(t)
    }

    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let Some(Read::Docs {
            db,
            coll,
            skip,
            limit,
        }) = parse_read(sql, &self.database)
        else {
            // A ping or a count is one small answer.
            let t = self.query(sql)?;
            if t.row_count() > 0 {
                sink(t)?;
            }
            return Ok(());
        };
        // Every field and its types, for the whole collection, before the
        // first row: a later document may hold a field the first did not.
        let fields = self.fields(&db, &coll)?;
        let mut names: Vec<String> = fields.iter().map(|(n, _, _)| n.clone()).collect();
        if let Some(i) = names.iter().position(|n| n == "_id") {
            let id = names.remove(i);
            names.insert(0, id);
        }
        let columns: Vec<ColumnInfo> = names
            .iter()
            .map(|n| {
                let kinds = fields
                    .iter()
                    .find(|(f, _, _)| f == n)
                    .map(|(_, t, _)| t.iter().filter_map(|t| kind_of_name(t)).collect())
                    .unwrap_or_default();
                ColumnInfo {
                    name: n.clone(),
                    data_type: column_type(&kinds).to_string(),
                }
            })
            .collect();
        let batch_rows = batch_rows.max(1);
        let result = runtime().block_on(async {
            let collection = self.collection(&db, &coll);
            let mut find = collection.find(doc! {}).sort(doc! { "_id": 1 });
            if skip > 0 {
                find = find.skip(skip as u64);
            }
            if let Some(l) = limit {
                find = find.limit(i64::try_from(l).unwrap_or(i64::MAX));
            }
            let mut cursor = find
                .batch_size(u32::try_from(batch_rows.min(10_000)).unwrap_or(10_000))
                .await
                .map_err(mongo_error)?;
            let mut batch: Vec<Document> = Vec::with_capacity(batch_rows.min(10_000));
            while let Some(d) = cursor.try_next().await.map_err(mongo_error)? {
                batch.push(d);
                if batch.len() >= batch_rows {
                    sink(documents_table(&std::mem::take(&mut batch), Some(&columns)))?;
                }
            }
            if !batch.is_empty() {
                sink(documents_table(&batch, Some(&columns)))?;
            }
            Ok::<_, anyhow::Error>(())
        });
        result.with_context(|| format!("reading '{db}.{coll}' on '{}'", self.conn_label))
    }

    fn own_key(&mut self, schema: &str, table: &str) -> Result<Vec<String>> {
        let database = self.client.database(self.database_for(schema)?);
        let names = wait(database.list_collection_names()).map_err(mongo_error)?;
        if !names.iter().any(|c| c == table) {
            bail!("there is no collection '{table}' in '{}'", database.name());
        }
        Ok(vec!["_id".into()])
    }

    fn present(&mut self, schema: &str, table: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let collection = self.collection(self.database_for(schema)?, table);
        let Some(id) = data.columns.iter().position(|c| c.name == "_id") else {
            return Ok(HashSet::new());
        };
        let column = &data.columns[id];
        // Told apart by value: the server finds a whole Double by its Int64.
        let key = |b: Bson| {
            let text = matches!(b, Bson::String(_) | Bson::ObjectId(_));
            super::upsert::canonical(&bson_cell(b), text)
        };
        let mut row_of: HashMap<String, usize> = HashMap::new();
        let mut ids = Vec::with_capacity(data.row_count());
        for r in 0..data.row_count() {
            let b = cell_bson(data.get(r, id).unwrap_or(&CellValue::Null), column);
            row_of.insert(key(b.clone()), r);
            ids.push(b);
        }
        let mut present = HashSet::new();
        for batch in ids.chunks(INSERT_BATCH) {
            let find = collection
                .find(doc! { "_id": { "$in": batch.to_vec() } })
                .projection(doc! { "_id": 1 });
            let found: Vec<Document> = wait(async { find.await?.try_collect().await })
                .map_err(mongo_error)
                .context("looking the ids up")?;
            let rows = found.into_iter().filter_map(|mut d| d.remove("_id"));
            present.extend(rows.filter_map(|b| row_of.get(&key(b)).copied()));
        }
        Ok(present)
    }

    fn execute(&mut self, _sql: &str) -> Result<u64> {
        Err(Refusal(format!(
            "Octa did not send this to '{}', because Octa only reads from MongoDB. Write a \
             query as in mongosh, such as db.orders.find({{ status: \"A\" }}).",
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
        super::reject_catalog(self.engine(), catalog)?;
        let db = self.database_for(schema)?;
        let database = self.client.database(db);
        if let DbWriteMode::Update(key) = &mode {
            let database = database.clone();
            let present = super::upsert::present_rows(self, schema, table, data, key)?;
            update_rows(&database.collection(table), data, &present)?;
            return Ok(super::upsert::own_key_report(data.row_count(), &present));
        }
        let existing = wait(database.list_collection_names()).map_err(mongo_error)?;
        let exists = existing.iter().any(|c| c == table);
        let created = match mode {
            DbWriteMode::Create if exists => {
                bail!("'{db}.{table}' already exists. Choose Append or Replace to write into it.")
            }
            DbWriteMode::Create => true,
            DbWriteMode::Replace => {
                if exists {
                    wait(database.collection::<Document>(table).drop())
                        .map_err(mongo_error)
                        .context("dropping the old collection")?;
                }
                true
            }
            DbWriteMode::Append | DbWriteMode::Update(_) => !exists,
        };
        if created {
            wait(database.create_collection(table))
                .map_err(mongo_error)
                .context("creating the collection")?;
        }
        let rows: Vec<usize> = (0..data.row_count()).collect();
        insert_rows(&database.collection(table), data, &rows)?;
        Ok(DbWriteReport {
            rows_written: rows.len(),
            created,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "mongodb_tests.rs"]
mod tests;
