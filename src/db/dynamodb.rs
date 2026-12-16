//! Amazon DynamoDB over its JSON API (`DynamoDB_20120810.*`, SigV4 service
//! `dynamodb`). Database = the AWS region; a Host sends to DynamoDB Local or
//! another endpoint instead of the region's own.
//!
//! A table is listed under the one schema `main`. Octa's own statements are
//! read like MongoDB's (`mongodb::parse_read`): a page or a full read is a
//! `Scan`, a count a `Scan` that only counts. Every other statement is the
//! user's own PartiQL (`ExecuteStatement`), paged through `NextToken`.
//!
//! An item becomes a row of its top-level attributes, the table's key first
//! (`super::documents`); a number keeps its digits, a set or a list is JSON
//! text. Save to database writes through `BatchWriteItem`; a new table is
//! keyed on the column `id`, else the first column, and billed on demand.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::documents::{Document, Spool, cell_json, documents_table, exact_number};
use super::mongodb::{Read, parse_read};
use super::sigv4::{self, Credentials};
use super::{
    DbAuth, DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport, Refusal, ServerError,
};

/// The one schema: a table has no namespace above it.
pub(crate) const SCHEMA: &str = "main";
/// Items per `BatchWriteItem`, the service's limit.
const BATCH_ITEMS: usize = 25;
/// Keys one `BatchGetItem` takes.
const BATCH_KEYS: usize = 100;
/// Tries for a throttled request or items the service did not take.
const TRIES: u32 = 10;
/// How long to wait for a table to be created or deleted (half seconds).
const TABLE_WAIT_POLLS: usize = 600;

pub struct DynamoConnector {
    agent: ureq::Agent,
    /// `scheme://host[:port]`, no trailing slash.
    base: String,
    region: String,
    creds: Credentials,
    conn_label: String,
}

/// A key attribute: its name, its type (`S`, `N` or `B`) and its role
/// (`HASH` or `RANGE`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeyPart {
    pub name: String,
    pub kind: String,
    pub role: String,
}

/// An error the service answered with: the part of `__type` after `#`
/// (`ResourceNotFoundException`) and its message.
struct Answered {
    kind: String,
    message: String,
    status: u16,
}

impl Answered {
    fn error(self) -> anyhow::Error {
        ServerError(format!(
            "Amazon DynamoDB HTTP {}: {} {}",
            self.status, self.kind, self.message
        ))
        .into()
    }
}

/// An attribute value as plain JSON: a string, number, boolean or null as
/// itself, a map as an object, a list or a set as an array, binary as its
/// base64 text. A number keeps its digits when a double would round them.
pub(crate) fn attribute_json(av: &Value) -> Value {
    let number = |n: &str| exact_number(n).unwrap_or_else(|| Value::String(n.to_string()));
    let Some((kind, v)) = av.as_object().and_then(|o| o.iter().next()) else {
        return av.clone();
    };
    match (kind.as_str(), v) {
        ("N", Value::String(n)) => number(n),
        ("NULL", _) => Value::Null,
        ("M", Value::Object(m)) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), attribute_json(x)))
                .collect(),
        ),
        ("L", Value::Array(a)) => Value::Array(a.iter().map(attribute_json).collect()),
        ("NS", Value::Array(a)) => Value::Array(
            a.iter()
                .map(|n| n.as_str().map_or_else(|| n.clone(), number))
                .collect(),
        ),
        ("S" | "B" | "BOOL" | "SS" | "BS", _) => v.clone(),
        // A type this code does not know keeps the service's own form.
        _ => av.clone(),
    }
}

/// An item as a document.
pub(crate) fn item_document(item: &Value) -> Document {
    item.as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), attribute_json(v)))
                .collect()
        })
        .unwrap_or_default()
}

/// A JSON value as an attribute value. A null inside a list or a map is
/// `NULL`; at the top level a row leaves the attribute out instead.
fn json_attribute(v: &Value) -> Value {
    match v {
        Value::Null => json!({ "NULL": true }),
        Value::Bool(b) => json!({ "BOOL": b }),
        Value::Number(n) => json!({ "N": n.to_string() }),
        Value::String(s) => json!({ "S": s }),
        Value::Array(a) => json!({ "L": a.iter().map(json_attribute).collect::<Vec<_>>() }),
        Value::Object(m) => json!({
            "M": m.iter().map(|(k, x)| (k.clone(), json_attribute(x))).collect::<Map<_, _>>()
        }),
    }
}

/// A cell as an attribute value; `None` for an empty cell. Bytes go as
/// binary, a decimal as a number with all its digits.
pub(crate) fn cell_attribute(cell: &CellValue, column: &ColumnInfo) -> Option<Value> {
    use base64::Engine as _;
    match cell {
        CellValue::Null => None,
        CellValue::Binary(b) => Some(json!({
            "B": base64::engine::general_purpose::STANDARD.encode(b)
        })),
        _ => Some(match cell_json(cell, column) {
            // A decimal a double cannot hold comes back as its text.
            Value::String(s)
                if crate::data::decimal::decimal_parts(&column.data_type).is_some()
                    && s.trim().parse::<f64>().is_ok_and(f64::is_finite) =>
            {
                json!({ "N": s.trim() })
            }
            v => json_attribute(&v),
        }),
    }
}

/// The key of a new table: the column `id`, else the first column, typed
/// by the column (numbers `N`, bytes `B`, anything else `S`).
pub(crate) fn key_for(data: &DataTable) -> Option<KeyPart> {
    let col = data
        .columns
        .iter()
        .find(|c| c.name == "id")
        .or(data.columns.first())?;
    let ty = col.data_type.as_str();
    let number = ["Int", "UInt", "Float"].iter().any(|p| ty.starts_with(p))
        || crate::data::decimal::decimal_parts(ty).is_some();
    let kind = if number {
        "N"
    } else if ty.contains("Binary") {
        "B"
    } else {
        "S"
    };
    Some(KeyPart {
        name: col.name.clone(),
        kind: kind.into(),
        role: "HASH".into(),
    })
}

/// The key of a described table, partition key first.
pub(crate) fn key_parts(table: &Value) -> Vec<KeyPart> {
    let kinds: HashMap<&str, &str> = table["AttributeDefinitions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|d| Some((d["AttributeName"].as_str()?, d["AttributeType"].as_str()?)))
                .collect()
        })
        .unwrap_or_default();
    let mut parts: Vec<KeyPart> = table["KeySchema"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|k| {
                    let name = k["AttributeName"].as_str()?;
                    Some(KeyPart {
                        name: name.into(),
                        kind: kinds.get(name).copied().unwrap_or("S").into(),
                        role: k["KeyType"].as_str().unwrap_or("HASH").into(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    parts.sort_by_key(|p| p.role != "HASH");
    parts
}

/// The `BatchWriteItem` requests for rows `rows` of `data`. A key that comes
/// twice keeps its last row, since the service refuses a batch that names an
/// item twice and a later write would replace the earlier one anyway.
pub(crate) fn put_requests(
    data: &DataTable,
    rows: std::ops::Range<usize>,
    keys: &[KeyPart],
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in rows {
        let item: Map<String, Value> = data
            .columns
            .iter()
            .enumerate()
            .filter_map(|(c, col)| {
                let cell = data.get(r, c)?;
                Some((col.name.clone(), cell_attribute(cell, col)?))
            })
            .collect();
        let key = keys
            .iter()
            .map(|k| item.get(&k.name).map(Value::to_string).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\u{1f}");
        let request = json!({ "PutRequest": { "Item": item } });
        match at.get(&key) {
            Some(&i) => out[i] = request,
            None => {
                at.insert(key, out.len());
                out.push(request);
            }
        }
    }
    out
}

/// Row `r`'s cells as attributes by name, an empty cell as `None`.
fn attributes(data: &DataTable, r: usize) -> impl Iterator<Item = (&str, Option<Value>)> {
    let columns = data.columns.iter().enumerate();
    columns.map(move |(c, col)| {
        let value = data.get(r, c).and_then(|cell| cell_attribute(cell, col));
        (col.name.as_str(), value)
    })
}

/// The `UpdateItem` request for row `r`: its attributes set, those it has no
/// value for removed, any other attribute of the item left as it is. An item
/// that is not there is made.
pub(crate) fn update_request(table: &str, data: &DataTable, r: usize, keys: &[String]) -> Value {
    let mut key = Map::new();
    let (mut names, mut values) = (Map::new(), Map::new());
    let (mut set, mut remove) = (Vec::new(), Vec::new());
    for (i, (name, value)) in attributes(data, r).enumerate() {
        if keys.iter().any(|k| k == name) {
            key.insert(name.into(), value.unwrap_or_default());
            continue;
        }
        names.insert(format!("#a{i}"), json!(name));
        match value {
            Some(v) => {
                values.insert(format!(":v{i}"), v);
                set.push(format!("#a{i} = :v{i}"));
            }
            None => remove.push(format!("#a{i}")),
        }
    }
    let parts = [("SET", set), ("REMOVE", remove)];
    let parts = parts.iter().filter(|(_, list)| !list.is_empty());
    let expression: Vec<String> = parts
        .map(|(word, list)| format!("{word} {}", list.join(", ")))
        .collect();
    let mut request = json!({ "TableName": table, "Key": key });
    // The service refuses any of these three when empty.
    if !expression.is_empty() {
        request["UpdateExpression"] = json!(expression.join(" "));
        request["ExpressionAttributeNames"] = Value::Object(names);
    }
    if !values.is_empty() {
        request["ExpressionAttributeValues"] = Value::Object(values);
    }
    request
}

/// An item's key as text that is the same for the same key: the service gives
/// `5.0` back as `5`.
fn key_text(item: &Value, keys: &[String]) -> String {
    let part = |k: &String| match item[k]["N"].as_str() {
        Some(n) => super::upsert::canonical(&CellValue::String(n.into()), false),
        None => item[k].to_string(),
    };
    keys.iter().map(part).collect::<Vec<_>>().join("\u{1f}")
}

/// The first row (1-based) lacking a value in one of the key columns, and
/// that column. The service refuses such an item and the whole batch with it.
pub(crate) fn row_without_key(data: &DataTable, keys: &[KeyPart]) -> Option<(usize, String)> {
    for k in keys {
        let Some(c) = data.columns.iter().position(|col| col.name == k.name) else {
            return Some((1, k.name.clone()));
        };
        if let Some(r) =
            (0..data.row_count()).find(|&r| matches!(data.get(r, c), None | Some(CellValue::Null)))
        {
            return Some((r + 1, k.name.clone()));
        }
    }
    None
}

impl DynamoConnector {
    pub fn connect(conn: &DbConnection, stored: Option<&str>) -> Result<Self> {
        let custom_host = !conn.host.trim().is_empty();
        let region = Some(conn.database.trim())
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .or_else(|| super::aws::region_of(conn))
            // DynamoDB Local takes any region; one is needed to sign.
            .or_else(|| custom_host.then(|| "us-east-1".to_string()))
            .with_context(|| format!("connection '{}' needs an AWS region", conn.name))?;
        let base = if custom_host {
            super::rest::base_url(conn)
        } else {
            format!("https://dynamodb.{region}.amazonaws.com")
        };
        let creds = match &conn.auth {
            DbAuth::AwsIam { .. } => super::aws::credentials(conn)?,
            // An access key typed in; DynamoDB Local takes any.
            DbAuth::Password => Credentials {
                access_key_id: Some(conn.username.trim())
                    .filter(|u| !u.is_empty())
                    .unwrap_or("local")
                    .to_string(),
                secret_access_key: stored.map(str::trim).unwrap_or("local").to_string(),
                session_token: String::new(),
            },
            other => bail!(
                "Amazon DynamoDB signs in with AWS or an access key, not {:?}",
                other.kind()
            ),
        };
        Ok(Self {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base,
            region,
            creds,
            conn_label: conn.name.clone(),
        })
    }

    /// One signed call; a throttled one is tried again after a growing
    /// pause. `Err` inside is the service's own answer.
    fn try_call(&self, action: &str, body: &Value) -> Result<std::result::Result<Value, Answered>> {
        let payload = serde_json::to_vec(body)?;
        let target = format!("DynamoDB_20120810.{action}");
        let host = self.base.split_once("://").map_or("", |(_, a)| a);
        let mut pause = Duration::from_millis(100);
        for attempt in 1..=TRIES {
            let extra = [("x-amz-target", target.clone())];
            let req = sigv4::Request {
                method: "POST",
                path: "/",
                query: "",
                host,
                headers: &extra,
                payload: &payload,
            };
            let mut http = ureq::http::Request::post(format!("{}/", self.base))
                .header("Content-Type", "application/x-amz-json-1.0")
                .header("X-Amz-Target", &target);
            for (k, v) in sigv4::sign(
                &self.creds,
                &self.region,
                "dynamodb",
                &req,
                &sigv4::amz_date_now(),
            ) {
                http = http.header(k, v);
            }
            let mut resp = self
                .agent
                .run(http.body(&payload[..])?)
                .with_context(|| format!("reaching {}", self.base))?;
            let status = resp.status().as_u16();
            let text = super::rest::read_body_capped(&mut resp)?;
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
            if (200..300).contains(&status) {
                return Ok(Ok(v));
            }
            let kind = v["__type"]
                .as_str()
                .map(|t| t.rsplit('#').next().unwrap_or(t).to_string())
                .unwrap_or_default();
            let throttled = matches!(
                kind.as_str(),
                "ProvisionedThroughputExceededException"
                    | "ThrottlingException"
                    | "RequestLimitExceeded"
            );
            if throttled && attempt < TRIES {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(5));
                continue;
            }
            return Ok(Err(Answered {
                kind,
                message: super::rest::rest_error_message(&v),
                status,
            }));
        }
        unreachable!("the last try returns")
    }

    fn call(&self, action: &str, body: &Value) -> Result<Value> {
        self.try_call(action, body)?.map_err(Answered::error)
    }

    /// The table's description, `None` when it does not exist.
    fn describe(&self, table: &str) -> Result<Option<Value>> {
        match self.try_call("DescribeTable", &json!({ "TableName": table }))? {
            Ok(v) => Ok(Some(v["Table"].clone())),
            Err(a) if a.kind == "ResourceNotFoundException" => Ok(None),
            Err(a) => Err(a.error()),
        }
    }

    fn key_names(&self, table: &str) -> Result<Vec<String>> {
        let t = self
            .describe(table)?
            .with_context(|| format!("there is no table '{table}' on '{}'", self.conn_label))?;
        Ok(key_parts(&t).into_iter().map(|k| k.name).collect())
    }

    /// Up to `limit` items of `table`, the first `skip` passed over, page by
    /// page in the order a scan gives them.
    fn scan(
        &self,
        table: &str,
        skip: usize,
        limit: Option<usize>,
        each: &mut dyn FnMut(Document) -> Result<()>,
    ) -> Result<()> {
        let want = limit.unwrap_or(usize::MAX);
        let mut seen = 0usize;
        let mut taken = 0usize;
        let mut start: Option<Value> = None;
        while taken < want {
            let mut body = json!({ "TableName": table });
            // Read no more than is wanted: a scan is billed by what it reads.
            if let Some(n) = skip.checked_add(want).map(|end| end - seen - taken) {
                body["Limit"] = json!(n.clamp(1, 1_000_000));
            }
            if let Some(key) = start.take() {
                body["ExclusiveStartKey"] = key;
            }
            let v = self.call("Scan", &body)?;
            for item in v["Items"].as_array().into_iter().flatten() {
                if seen < skip {
                    seen += 1;
                    continue;
                }
                if taken == want {
                    break;
                }
                each(item_document(item))?;
                taken += 1;
            }
            match v.get("LastEvaluatedKey") {
                Some(k) if !k.is_null() => start = Some(k.clone()),
                _ => break,
            }
        }
        Ok(())
    }

    fn count(&self, table: &str) -> Result<i64> {
        let mut n = 0i64;
        let mut start: Option<Value> = None;
        loop {
            let mut body = json!({ "TableName": table, "Select": "COUNT" });
            if let Some(key) = start.take() {
                body["ExclusiveStartKey"] = key;
            }
            let v = self.call("Scan", &body)?;
            n += v["Count"].as_i64().unwrap_or(0);
            match v.get("LastEvaluatedKey") {
                Some(k) if !k.is_null() => start = Some(k.clone()),
                _ => return Ok(n),
            }
        }
    }

    /// The user's PartiQL, page by page, `cap` items at most.
    fn partiql(
        &self,
        sql: &str,
        cap: Option<usize>,
        each: &mut dyn FnMut(Document) -> Result<()>,
    ) -> Result<()> {
        let cap = cap.unwrap_or(usize::MAX);
        let mut taken = 0usize;
        let mut token: Option<String> = None;
        loop {
            let mut body = json!({ "Statement": sql });
            if let Some(t) = token.take() {
                body["NextToken"] = json!(t);
            }
            let v = self.call("ExecuteStatement", &body)?;
            for item in v["Items"].as_array().into_iter().flatten() {
                if taken == cap {
                    return Ok(());
                }
                each(item_document(item))?;
                taken += 1;
            }
            match v["NextToken"].as_str() {
                Some(t) if taken < cap => token = Some(t.to_string()),
                _ => return Ok(()),
            }
        }
    }

    fn run(&self, sql: &str) -> Result<(DataTable, Option<Value>)> {
        let cap = crate::formats::initial_load_rows();
        match parse_read(sql, SCHEMA) {
            Some(Read::Ping) => {
                self.call("ListTables", &json!({ "Limit": 1 }))?;
                Ok((one_number("1", 1), None))
            }
            Some(Read::Count { coll, .. }) => Ok((one_number("n", self.count(&coll)?), None)),
            Some(Read::Docs {
                coll, skip, limit, ..
            }) => {
                let keys = self.key_names(&coll)?;
                let mut docs = Vec::new();
                let limit = limit.unwrap_or(usize::MAX).min(cap);
                self.scan(&coll, skip, Some(limit), &mut |d| {
                    docs.push(d);
                    Ok(())
                })?;
                let first: Vec<&str> = keys.iter().map(String::as_str).collect();
                let table = documents_table(&docs, &first);
                let json = Value::Array(docs.into_iter().map(Value::Object).collect());
                Ok((table, Some(json)))
            }
            None => {
                let mut docs = Vec::new();
                self.partiql(sql, Some(cap), &mut |d| {
                    docs.push(d);
                    Ok(())
                })
                .with_context(|| format!("running PartiQL on '{}'", self.conn_label))?;
                let json = Value::Array(docs.iter().cloned().map(Value::Object).collect());
                Ok((documents_table(&docs, &[]), Some(json)))
            }
        }
    }

    /// Wait until `table` is ACTIVE (`gone` false) or no longer exists.
    fn wait_for(&self, table: &str, gone: bool) -> Result<()> {
        for _ in 0..TABLE_WAIT_POLLS {
            match self.describe(table)? {
                None if gone => return Ok(()),
                Some(t) if !gone && t["TableStatus"] == "ACTIVE" => return Ok(()),
                _ => std::thread::sleep(super::rest::POLL_DELAY),
            }
        }
        bail!(
            "'{table}' was still {} after five minutes",
            if gone {
                "being deleted"
            } else {
                "being created"
            }
        )
    }

    fn create(&self, table: &str, keys: &[KeyPart]) -> Result<()> {
        self.call(
            "CreateTable",
            &json!({
                "TableName": table,
                "BillingMode": "PAY_PER_REQUEST",
                "AttributeDefinitions": keys.iter().map(|k| json!({
                    "AttributeName": k.name, "AttributeType": k.kind
                })).collect::<Vec<_>>(),
                "KeySchema": keys.iter().map(|k| json!({
                    "AttributeName": k.name, "KeyType": k.role
                })).collect::<Vec<_>>(),
            }),
        )
        .context("creating the table")?;
        self.wait_for(table, false)
    }

    /// One batch, with the items the service put back sent again.
    /// Of `wanted` items, given by their keys, the keys of those there are.
    fn batch_get(
        &self,
        table: &str,
        wanted: Vec<Value>,
        keys: &[String],
        each: &mut dyn FnMut(&Value),
    ) -> Result<()> {
        let names: Map<String, Value> = keys
            .iter()
            .enumerate()
            .map(|(i, k)| (format!("#k{i}"), json!(k)))
            .collect();
        let shown: Vec<&str> = names.keys().map(String::as_str).collect();
        let mut pending = json!({ table: {
            "Keys": wanted,
            "ProjectionExpression": shown.join(", "),
            "ExpressionAttributeNames": names,
        } });
        let mut pause = Duration::from_millis(100);
        for _ in 0..TRIES {
            let v = self.call("BatchGetItem", &json!({ "RequestItems": pending }))?;
            v["Responses"][table]
                .as_array()
                .into_iter()
                .flatten()
                .for_each(&mut *each);
            let left = &v["UnprocessedKeys"];
            if left.as_object().is_none_or(|m| m.is_empty()) {
                return Ok(());
            }
            pending = left.clone();
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(5));
        }
        Err(ServerError(format!(
            "Amazon DynamoDB did not answer for every key after {TRIES} tries; the table is \
             throttled. Try again later."
        ))
        .into())
    }

    fn batch_write(&self, table: &str, requests: Vec<Value>) -> Result<()> {
        let mut pending = json!({ table: requests });
        let mut pause = Duration::from_millis(100);
        for _ in 0..TRIES {
            let v = self.call("BatchWriteItem", &json!({ "RequestItems": pending }))?;
            let left = &v["UnprocessedItems"];
            if left.as_object().is_none_or(|m| m.is_empty()) {
                return Ok(());
            }
            pending = left.clone();
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(5));
        }
        let n = pending[table].as_array().map_or(0, Vec::len);
        Err(ServerError(format!(
            "Amazon DynamoDB did not take {n} items after {TRIES} tries; the table is \
             throttled. Try again later."
        ))
        .into())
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

/// `ItemCount` and `TableSizeBytes` out of a `DescribeTable` answer's
/// `Table`. AWS refreshes both about every six hours.
pub(crate) fn table_figures(t: &serde_json::Value) -> (Option<u64>, Option<u64>) {
    (t["ItemCount"].as_u64(), t["TableSizeBytes"].as_u64())
}

impl DbConnector for DynamoConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::DynamoDb
    }

    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        Ok(vec![SCHEMA.to_string()])
    }

    fn list_tables(&mut self, _catalog: Option<&str>, _schema: &str) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut start: Option<String> = None;
        loop {
            let mut body = json!({});
            if let Some(s) = start.take() {
                body["ExclusiveStartTableName"] = json!(s);
            }
            let v = self.call("ListTables", &body)?;
            names.extend(
                v["TableNames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| n.as_str().map(str::to_string)),
            );
            match v["LastEvaluatedTableName"].as_str() {
                Some(s) => start = Some(s.to_string()),
                None => return Ok(names),
            }
        }
    }

    /// One `DescribeTable` per table: a control-plane call, not billed as a read.
    fn table_facts(
        &mut self,
        _catalog: Option<&str>,
        schema: &str,
    ) -> Result<crate::db::overview::SchemaFacts> {
        use crate::db::overview::{SchemaFacts, TableFacts};
        let mut tables = Vec::new();
        for name in self.list_tables(None, schema)? {
            let (rows, size_bytes) = self
                .describe(&name)?
                .as_ref()
                .map(table_figures)
                .unwrap_or((None, None));
            tables.push(TableFacts {
                rows,
                size_bytes,
                ..TableFacts::named(schema, name)
            });
        }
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

    /// The table's key and the other attributes its indexes name.
    fn describe_table(
        &mut self,
        _catalog: Option<&str>,
        _schema: &str,
        table: &str,
    ) -> Result<DataTable> {
        let t = self
            .describe(table)?
            .with_context(|| format!("there is no table '{table}' on '{}'", self.conn_label))?;
        let keys = key_parts(&t);
        let type_name = |k: &str| match k {
            "N" => "number",
            "B" => "binary",
            _ => "string",
        };
        let mut out = DataTable::empty();
        out.columns = ["column_name", "type", "key"]
            .iter()
            .map(|n| ColumnInfo {
                name: (*n).into(),
                data_type: "Utf8".into(),
            })
            .collect();
        out.rows = t["AttributeDefinitions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let name = d["AttributeName"].as_str()?;
                let role = match keys.iter().find(|k| k.name == name) {
                    Some(k) if k.role == "HASH" => "partition key",
                    Some(_) => "sort key",
                    None => "",
                };
                Some(vec![
                    CellValue::String(name.into()),
                    CellValue::String(type_name(d["AttributeType"].as_str().unwrap_or("S")).into()),
                    CellValue::String(role.into()),
                ])
            })
            .collect();
        Ok(out)
    }

    /// A whole table (or the user's PartiQL) kept on disk until its columns
    /// are known, then handed out in batches with the same columns: the
    /// table is read, and billed, once.
    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        let mut spool = Spool::new()?;
        let keys = match parse_read(sql, SCHEMA) {
            Some(Read::Docs {
                coll, skip, limit, ..
            }) => {
                let keys = self.key_names(&coll)?;
                self.scan(&coll, skip, limit, &mut |d| spool.push(&d))
                    .with_context(|| format!("reading '{coll}' on '{}'", self.conn_label))?;
                keys
            }
            Some(_) => {
                let t = self.query(sql)?;
                if t.row_count() > 0 {
                    sink(t)?;
                }
                return Ok(());
            }
            None => {
                self.partiql(sql, None, &mut |d| spool.push(&d))
                    .with_context(|| format!("running PartiQL on '{}'", self.conn_label))?;
                Vec::new()
            }
        };
        let first: Vec<&str> = keys.iter().map(String::as_str).collect();
        spool.replay(&first, batch_rows, sink)
    }

    /// The user's PartiQL that writes (INSERT, UPDATE, DELETE), past
    /// `ensure_write_allowed`.
    fn own_key(&mut self, _schema: &str, table: &str) -> Result<Vec<String>> {
        self.key_names(table.trim())
    }

    fn present(&mut self, _schema: &str, table: &str, data: &DataTable) -> Result<HashSet<usize>> {
        let table = table.trim();
        let keys = self.key_names(table)?;
        let key_of = |r: usize| {
            let parts = attributes(data, r).filter(|(n, _)| keys.iter().any(|k| k == n));
            let parts = parts.map(|(n, v)| (n.to_string(), v.unwrap_or_default()));
            Value::Object(parts.collect())
        };
        let wanted: Vec<Value> = (0..data.row_count()).map(key_of).collect();
        let row_of: HashMap<String, usize> = wanted
            .iter()
            .enumerate()
            .map(|(r, k)| (key_text(k, &keys), r))
            .collect();
        let mut present = HashSet::new();
        for batch in wanted.chunks(BATCH_KEYS) {
            self.batch_get(table, batch.to_vec(), &keys, &mut |item| {
                present.extend(row_of.get(&key_text(item, &keys)));
            })
            .context("looking the keys up")?;
        }
        Ok(present)
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        self.call("ExecuteStatement", &json!({ "Statement": sql }))
            .with_context(|| format!("executing on '{}'", self.conn_label))?;
        // PartiQL reports no count of items written.
        Ok(0)
    }

    fn write_table(
        &mut self,
        catalog: Option<&str>,
        _schema: &str,
        table: &str,
        mode: DbWriteMode,
        data: &DataTable,
    ) -> Result<DbWriteReport> {
        super::reject_catalog(DbEngine::DynamoDb, catalog)?;
        let table = table.trim();
        if let DbWriteMode::Update(key) = &mode {
            let present = super::upsert::present_rows(self, _schema, table, data, key)?;
            let keys = self.key_names(table)?;
            // ponytail: a request per item, since no batch changes parts of one.
            for r in 0..data.row_count() {
                self.call("UpdateItem", &update_request(table, data, r, &keys))
                    .with_context(|| format!("updating row {}", r + 1))?;
            }
            return Ok(super::upsert::own_key_report(data.row_count(), &present));
        }
        let existing = self.describe(table)?;
        if mode == DbWriteMode::Create && existing.is_some() {
            bail!("'{table}' already exists. Choose Append or Replace to write into it.");
        }
        let old_keys = existing.as_ref().map(key_parts).unwrap_or_default();
        let has = |k: &KeyPart| data.columns.iter().any(|c| c.name == k.name);
        // Replace keeps the table's key when the data has its columns.
        let keys = match (&mode, &existing) {
            (DbWriteMode::Append, Some(_)) => old_keys,
            (DbWriteMode::Replace, Some(_)) if !old_keys.is_empty() && old_keys.iter().all(has) => {
                old_keys
            }
            (DbWriteMode::Create | DbWriteMode::Append | DbWriteMode::Replace, _) => {
                key_for(data).into_iter().collect()
            }
            (DbWriteMode::Update(_), _) => unreachable!("updated above"),
        };
        if keys.is_empty() {
            bail!("there are no columns to write");
        }
        // Checked before anything changes on the server.
        if let Some((row, col)) = row_without_key(data, &keys) {
            return Err(Refusal(format!(
                "Octa did not send this to '{}', because row {row} has no value in '{col}', \
                 which is part of the table's key.",
                self.conn_label
            ))
            .into());
        }
        let created = match (mode, existing.is_some()) {
            (DbWriteMode::Append, true) => false,
            (DbWriteMode::Replace, true) => {
                self.call("DeleteTable", &json!({ "TableName": table }))
                    .context("deleting the old table")?;
                self.wait_for(table, true)?;
                self.create(table, &keys)?;
                true
            }
            (DbWriteMode::Create | DbWriteMode::Append | DbWriteMode::Replace, _) => {
                self.create(table, &keys)?;
                true
            }
            (DbWriteMode::Update(_), _) => unreachable!("updated above"),
        };
        let rows = data.row_count();
        let mut start = 0;
        while start < rows {
            let end = (start + BATCH_ITEMS).min(rows);
            self.batch_write(table, put_requests(data, start..end, &keys))
                .with_context(|| format!("writing rows {} to {end}", start + 1))?;
            start = end;
        }
        Ok(DbWriteReport {
            rows_written: rows,
            created,
            ..Default::default()
        })
    }
}

#[cfg(test)]
#[path = "dynamodb_tests.rs"]
mod tests;
