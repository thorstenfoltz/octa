//! Google Firestore (Native mode) over its REST API (`ureq`, JSON). Database
//! = the Google Cloud project; a Host sends to the emulator instead of
//! `firestore.googleapis.com`. Signs in like BigQuery (Application Default
//! Credentials or a service account key).
//!
//! A Firestore database (`(default)` unless the project has more) is a
//! schema, a top-level collection a table; subcollections are not listed.
//! Firestore has no SQL, so only Octa's own statements are read
//! (`mongodb::parse_read`): a page or a full read lists the documents in id
//! order, a count is an aggregation query.
//!
//! A document becomes a row of its fields with its id as `_id` first
//! (`super::documents`); a map, an array or a geo point is JSON text, a
//! timestamp its RFC 3339 text. Save to database commits 500 documents at a
//! time; a column `_id` is the document's id.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::documents::{Document, Spool, cell_json, documents_table, new_id};
use super::mongodb::{Read, parse_read};
use super::{
    DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, Refusal, ServerError,
};

/// The database every project has.
pub(crate) const DEFAULT_DATABASE: &str = "(default)";
/// Documents per page of a listing.
const PAGE: usize = 300;
/// Writes per commit, the service's limit.
const COMMIT_WRITES: usize = 500;
/// Tries for a request the service turned away for load (429, 503).
const TRIES: u32 = 10;

pub struct FirestoreConnector {
    agent: ureq::Agent,
    /// `scheme://host[:port]`, no trailing slash.
    base: String,
    project: String,
    bearer: String,
    conn_label: String,
}

/// A name as a URL path segment; `(default)` keeps its brackets.
fn seg(s: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~')
        .remove(b'(')
        .remove(b')');
    utf8_percent_encode(s, KEEP).to_string()
}

/// A Firestore value as plain JSON. An integer is a number (Firestore sends
/// it as text); a timestamp, bytes (base64) and a reference stay text.
pub(crate) fn value_json(v: &Value) -> Value {
    let Some((kind, x)) = v.as_object().and_then(|o| o.iter().next()) else {
        return v.clone();
    };
    match kind.as_str() {
        "nullValue" => Value::Null,
        "integerValue" => x
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .map_or_else(|| x.clone(), Value::from),
        "arrayValue" => Value::Array(
            x["values"]
                .as_array()
                .into_iter()
                .flatten()
                .map(value_json)
                .collect(),
        ),
        "mapValue" => Value::Object(fields_json(&x["fields"])),
        "booleanValue" | "doubleValue" | "timestampValue" | "stringValue" | "bytesValue"
        | "referenceValue" | "geoPointValue" => x.clone(),
        // A kind this code does not know keeps the service's own form.
        _ => v.clone(),
    }
}

fn fields_json(fields: &Value) -> Map<String, Value> {
    fields
        .as_object()
        .map(|m| m.iter().map(|(k, x)| (k.clone(), value_json(x))).collect())
        .unwrap_or_default()
}

/// A stored document as a row's document: `_id` (the last part of its name)
/// first, then its fields.
pub(crate) fn document_json(doc: &Value) -> Document {
    let mut out = Map::new();
    if let Some(name) = doc["name"].as_str() {
        let id = name.rsplit('/').next().unwrap_or(name);
        out.insert("_id".into(), Value::String(id.to_string()));
    }
    out.extend(fields_json(&doc["fields"]));
    out
}

/// Plain JSON as a Firestore value: a whole number an integer, any other
/// number a double.
fn json_value(v: &Value) -> Value {
    match v {
        Value::Null => json!({ "nullValue": null }),
        Value::Bool(b) => json!({ "booleanValue": b }),
        Value::Number(n) => match n.as_i64() {
            Some(i) => json!({ "integerValue": i.to_string() }),
            None => json!({ "doubleValue": n.as_f64() }),
        },
        Value::String(s) => json!({ "stringValue": s }),
        Value::Array(a) => {
            json!({ "arrayValue": { "values": a.iter().map(json_value).collect::<Vec<_>>() } })
        }
        Value::Object(m) => json!({
            "mapValue": { "fields": m.iter().map(|(k, x)| (k.clone(), json_value(x))).collect::<Map<_, _>>() }
        }),
    }
}

/// A cell as a Firestore value: bytes as bytes, a date and time as a
/// timestamp (read as UTC, which is how Octa shows a server's), a float that
/// is not finite as Firestore spells it.
pub(crate) fn cell_value(cell: &CellValue, column: &ColumnInfo) -> Value {
    use base64::Engine as _;
    // A zoned column's cells are clocks in its zone, a date here is UTC.
    let utc = crate::data::date_infer::utc_cell(cell, &column.data_type);
    let cell = utc.as_ref().unwrap_or(cell);
    match cell {
        CellValue::Binary(b) => {
            json!({ "bytesValue": base64::engine::general_purpose::STANDARD.encode(b) })
        }
        CellValue::DateTime(s) => {
            let t = s.trim().replacen(' ', "T", 1);
            let zoned = t.ends_with('Z')
                || t.rsplit('T')
                    .next()
                    .is_some_and(|tm| tm.contains(['+', '-']));
            json!({ "timestampValue": if zoned { t } else { format!("{t}Z") } })
        }
        CellValue::Float(f) if !f.is_finite() => json!({
            "doubleValue": if f.is_nan() { "NaN" } else if *f > 0.0 { "Infinity" } else { "-Infinity" }
        }),
        _ => json_value(&cell_json(cell, column)),
    }
}

/// A field's name as a path to it, quoted unless it is a plain word: a dot
/// would lead into the field.
fn field_path(name: &str) -> String {
    let plain = |(i, c): (usize, char)| {
        c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
    };
    if !name.is_empty() && name.chars().enumerate().all(plain) {
        return name.to_string();
    }
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

/// The commit writes for rows `rows` of `data` into collection `coll`
/// (`root` = `projects/p/databases/d/documents`). A column `_id` names the
/// document and is no field; a row without one gets a new id. An id that
/// comes twice keeps its last row, since a commit may name a document once.
/// With `update`, a document that is there keeps the fields the row does not
/// have.
pub(crate) fn writes(
    root: &str,
    coll: &str,
    data: &DataTable,
    rows: std::ops::Range<usize>,
    update: bool,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in rows {
        let mut fields = Map::new();
        let mut id = None;
        for (c, col) in data.columns.iter().enumerate() {
            let cell = data.get(r, c).unwrap_or(&CellValue::Null);
            if col.name == "_id" {
                id = match cell {
                    CellValue::Null => None,
                    other => Some(other.to_string()).filter(|s| !s.is_empty()),
                };
            } else {
                fields.insert(col.name.clone(), cell_value(cell, col));
            }
        }
        let id = id.unwrap_or_else(new_id);
        let mask: Vec<String> = fields.keys().map(|k| field_path(k)).collect();
        let mut write =
            json!({ "update": { "name": format!("{root}/{coll}/{id}"), "fields": fields } });
        if update {
            write["updateMask"] = json!({ "fieldPaths": mask });
        }
        match at.get(&id) {
            Some(&i) => out[i] = write,
            None => {
                at.insert(id, out.len());
                out.push(write);
            }
        }
    }
    out
}

impl FirestoreConnector {
    pub fn connect(conn: &DbConnection, _stored: Option<&str>) -> Result<Self> {
        let project = conn.database.trim().to_string();
        if project.is_empty() {
            bail!(
                "connection '{}' needs the Google Cloud project as its Database",
                conn.name
            );
        }
        let custom_host = !conn.host.trim().is_empty();
        let bearer = match super::bigquery::resolve_bearer(conn) {
            Ok(t) => t,
            // The emulator takes any token; "owner" also passes its rules.
            Err(_) if custom_host => "owner".to_string(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base: if custom_host {
                super::rest::base_url(conn)
            } else {
                "https://firestore.googleapis.com".to_string()
            },
            project,
            bearer,
            conn_label: conn.name.clone(),
        })
    }

    /// `projects/p/databases/d/documents`, as a document name starts.
    fn root(&self, db: &str) -> String {
        format!("projects/{}/databases/{db}/documents", self.project)
    }

    /// The same as a URL path.
    fn root_path(&self, db: &str) -> String {
        format!(
            "/v1/projects/{}/databases/{}/documents",
            seg(&self.project),
            seg(db)
        )
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let payload = body.map(serde_json::to_vec).transpose()?;
        let mut pause = Duration::from_millis(200);
        for attempt in 1..=TRIES {
            let mut req = ureq::http::Request::builder()
                .method(method)
                .uri(format!("{}{path}", self.base))
                .header("Authorization", format!("Bearer {}", self.bearer));
            if body.is_some() {
                req = req.header("Content-Type", "application/json");
            }
            let sent = match &payload {
                Some(p) => self.agent.run(req.body(&p[..])?),
                None => self.agent.run(req.body(())?),
            };
            let mut resp = sent.with_context(|| format!("reaching {}", self.base))?;
            let status = resp.status().as_u16();
            let text = super::rest::read_body_capped(&mut resp)?;
            if matches!(status, 429 | 503) && attempt < TRIES {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(10));
                continue;
            }
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
            if !(200..300).contains(&status) {
                return Err(ServerError(format!(
                    "Google Firestore HTTP {status}: {}",
                    super::rest::rest_error_message(&v)
                ))
                .into());
            }
            return Ok(v);
        }
        unreachable!("the last try returns")
    }

    /// The raw documents of a collection in id order, page by page, until
    /// `each` has had `cap`.
    fn list(
        &self,
        db: &str,
        coll: &str,
        cap: usize,
        each: &mut dyn FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        let mut taken = 0usize;
        let mut token: Option<String> = None;
        loop {
            let mut path = format!(
                "{}/{}?pageSize={}",
                self.root_path(db),
                seg(coll),
                PAGE.min(cap - taken)
            );
            if let Some(t) = token.take() {
                path.push_str(&format!("&pageToken={}", seg(&t)));
            }
            let v = self.call("GET", &path, None)?;
            for doc in v["documents"].as_array().into_iter().flatten() {
                if taken == cap {
                    return Ok(());
                }
                each(doc)?;
                taken += 1;
            }
            match v["nextPageToken"].as_str() {
                Some(t) if taken < cap && !t.is_empty() => token = Some(t.to_string()),
                _ => return Ok(()),
            }
        }
    }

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
        self.list(db, coll, cap, &mut |d| {
            if seen < skip {
                seen += 1;
                return Ok(());
            }
            each(document_json(d))
        })
    }

    fn count(&self, db: &str, coll: &str) -> Result<i64> {
        let v = self.call(
            "POST",
            &format!("{}:runAggregationQuery", self.root_path(db)),
            Some(&json!({
                "structuredAggregationQuery": {
                    "structuredQuery": { "from": [{ "collectionId": coll }] },
                    "aggregations": [{ "alias": "n", "count": {} }]
                }
            })),
        )?;
        let n = v
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|r| r.pointer("/result/aggregateFields/n/integerValue"))
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        Ok(n)
    }

    fn no_sql(&self) -> anyhow::Error {
        Refusal(format!(
            "Octa did not send this to '{}', because Google Firestore has no SQL. Octa reads \
             whole collections from it. Open one from the Databases sidebar, or name it in a \
             local query through a library.",
            self.conn_label
        ))
        .into()
    }

    fn run(&self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        let cap = crate::formats::initial_load_rows();
        match parse_read(sql, DEFAULT_DATABASE) {
            Some(Read::Ping) => {
                self.call(
                    "POST",
                    &format!("{}:listCollectionIds", self.root_path(DEFAULT_DATABASE)),
                    Some(&json!({ "pageSize": 1 })),
                )?;
                Ok((one_number("1", 1), None))
            }
            Some(Read::Count { db, coll }) => Ok((one_number("n", self.count(&db, &coll)?), None)),
            Some(Read::Docs {
                db,
                coll,
                skip,
                limit,
            }) => {
                let mut docs = Vec::new();
                let limit = limit.unwrap_or(usize::MAX).min(cap);
                self.scan(&db, &coll, skip, Some(limit), &mut |d| {
                    docs.push(d);
                    Ok(())
                })?;
                let table = documents_table(&docs, &["_id"]);
                let json = Value::Array(docs.into_iter().map(Value::Object).collect());
                Ok((table, Some(json)))
            }
            None => Err(self.no_sql()),
        }
    }

    fn commit(&self, db: &str, writes: Vec<Value>) -> Result<()> {
        self.call(
            "POST",
            &format!("{}:commit", self.root_path(db)),
            Some(&json!({ "writes": writes })),
        )?;
        Ok(())
    }
}

/// The database a save means, the project's default one when none is named.
fn database_for(schema: &str) -> &str {
    match schema.trim() {
        "" => DEFAULT_DATABASE,
        db => db,
    }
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

impl DbConnector for FirestoreConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::Firestore
    }

    /// The project's databases; `(default)` alone where they cannot be
    /// listed (the emulator, or a sign-in without the admin right).
    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        let listed = self
            .call(
                "GET",
                &format!("/v1/projects/{}/databases", seg(&self.project)),
                None,
            )
            .ok()
            .and_then(|v| {
                let mut names: Vec<String> = v["databases"]
                    .as_array()?
                    .iter()
                    .filter_map(|d| d["name"].as_str()?.rsplit('/').next().map(str::to_string))
                    .collect();
                names.sort();
                Some(names).filter(|n| !n.is_empty())
            });
        Ok(listed.unwrap_or_else(|| vec![DEFAULT_DATABASE.to_string()]))
    }

    /// The top-level collections.
    fn list_tables(&mut self, _catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut body = json!({ "pageSize": PAGE });
            if let Some(t) = token.take() {
                body["pageToken"] = json!(t);
            }
            let v = self.call(
                "POST",
                &format!("{}:listCollectionIds", self.root_path(schema)),
                Some(&body),
            )?;
            names.extend(
                v["collectionIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| n.as_str().map(str::to_string)),
            );
            match v["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() => token = Some(t.to_string()),
                _ => return Ok(names),
            }
        }
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        Ok(self.run(sql)?.0)
    }

    fn query_with_documents(&mut self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        self.run(sql)
    }

    /// The fields of the first 100 documents and the kinds of value they
    /// hold: Firestore keeps no list of fields.
    fn describe_table(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
        table: &str,
    ) -> Result<DataTable> {
        let mut seen: Vec<(String, Vec<String>)> = Vec::new();
        self.list(schema, table, 100, &mut |d| {
            for (name, v) in d["fields"].as_object().into_iter().flatten() {
                let kind = v
                    .as_object()
                    .and_then(|o| o.keys().next())
                    .map_or("", |k| k.trim_end_matches("Value"))
                    .to_string();
                match seen.iter_mut().find(|(n, _)| n == name) {
                    Some((_, kinds)) if !kinds.contains(&kind) => kinds.push(kind),
                    Some(_) => {}
                    None => seen.push((name.clone(), vec![kind])),
                }
            }
            Ok(())
        })?;
        let mut out = DataTable::empty();
        out.columns = ["field", "type"]
            .iter()
            .map(|n| ColumnInfo {
                name: (*n).into(),
                data_type: "Utf8".into(),
            })
            .collect();
        out.rows = seen
            .into_iter()
            .map(|(n, k)| vec![CellValue::String(n), CellValue::String(k.join(", "))])
            .collect();
        Ok(out)
    }

    /// A whole collection kept on disk until its columns are known, then
    /// handed out in batches with the same columns: it is read, and billed,
    /// once.
    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        match parse_read(sql, DEFAULT_DATABASE) {
            Some(Read::Docs {
                db,
                coll,
                skip,
                limit,
            }) => {
                let mut spool = Spool::new()?;
                self.scan(&db, &coll, skip, limit, &mut |d| spool.push(&d))
                    .with_context(|| format!("reading '{coll}' on '{}'", self.conn_label))?;
                spool.replay(&["_id"], batch_rows, sink)
            }
            Some(_) => {
                let t = self.query(sql)?;
                if t.row_count() > 0 {
                    sink(t)?;
                }
                Ok(())
            }
            None => Err(self.no_sql()),
        }
    }

    fn own_key(&mut self, schema: &str, table: &str) -> Result<Vec<String>> {
        let coll = table.trim();
        let mut any = false;
        self.list(database_for(schema), coll, 1, &mut |_| {
            any = true;
            Ok(())
        })?;
        // A collection is there as long as a document is in it.
        if !any {
            bail!("there is no collection '{coll}' on '{}'", self.conn_label);
        }
        Ok(vec!["_id".into()])
    }

    fn present(&mut self, schema: &str, table: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let db = database_for(schema);
        let root = self.root(db);
        let id = data.columns.iter().position(|c| c.name == "_id");
        let name = |r: usize| {
            let id = id.and_then(|c| data.get(r, c)).unwrap_or(&CellValue::Null);
            format!("{root}/{}/{id}", table.trim())
        };
        let names: Vec<String> = (0..data.row_count()).map(name).collect();
        let row_of: HashMap<&str, usize> = names
            .iter()
            .enumerate()
            .map(|(r, n)| (n.as_str(), r))
            .collect();
        let mut present = HashSet::new();
        for batch in names.chunks(COMMIT_WRITES) {
            let body = json!({ "documents": batch, "mask": { "fieldPaths": [] } });
            let v = self
                .call(
                    "POST",
                    &format!("{}:batchGet", self.root_path(db)),
                    Some(&body),
                )
                .context("looking the ids up")?;
            let found = v.as_array().into_iter().flatten();
            let found = found.filter_map(|d| d["found"]["name"].as_str());
            present.extend(found.filter_map(|n| row_of.get(n).copied()));
        }
        Ok(present)
    }

    fn execute(&mut self, _sql: &str) -> Result<u64> {
        Err(Refusal(format!(
            "Octa did not send this to '{}', because Google Firestore has no SQL to run.",
            self.conn_label
        ))
        .into())
    }

    /// A collection exists while it holds a document, so Create asks that
    /// it holds none and Replace deletes its documents first (their
    /// subcollections stay, as Firestore keeps them apart).
    fn write_table(
        &mut self,
        catalog: Option<&str>,
        schema: &str,
        table: &str,
        mode: DbWriteMode,
        data: &DataTable,
    ) -> Result<DbWriteReport> {
        super::reject_catalog(DbEngine::Firestore, catalog)?;
        let db = database_for(schema);
        let coll = table.trim();
        let update = match &mode {
            DbWriteMode::Update(key) => {
                Some(super::upsert::present_rows(self, schema, table, data, key)?)
            }
            _ => None,
        };
        let mut names = Vec::new();
        let cap = if mode == DbWriteMode::Replace {
            usize::MAX
        } else {
            1
        };
        self.list(db, coll, cap, &mut |d| {
            if let Some(n) = d["name"].as_str() {
                names.push(n.to_string());
            }
            Ok(())
        })?;
        let exists = !names.is_empty();
        if mode == DbWriteMode::Create && exists {
            bail!("'{coll}' already exists. Choose Append or Replace to write into it.");
        }
        if mode == DbWriteMode::Replace {
            for chunk in names.chunks(COMMIT_WRITES) {
                let deletes = chunk.iter().map(|n| json!({ "delete": n })).collect();
                self.commit(db, deletes)
                    .context("deleting the old documents")?;
            }
        }
        let root = self.root(db);
        let rows = data.row_count();
        let mut start = 0;
        while start < rows {
            let end = (start + COMMIT_WRITES).min(rows);
            self.commit(db, writes(&root, coll, data, start..end, update.is_some()))
                .with_context(|| format!("writing rows {} to {end}", start + 1))?;
            start = end;
        }
        if let Some(present) = update {
            return Ok(super::upsert::own_key_report(rows, &present));
        }
        Ok(DbWriteReport {
            rows_written: rows,
            created: mode == DbWriteMode::Replace || !exists,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "firestore_tests.rs"]
mod tests;
