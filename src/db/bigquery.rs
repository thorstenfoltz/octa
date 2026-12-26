//! BigQuery connector over the REST API (`jobs.query` +
//! datasets/tables listing). A small REST client submits a query, polls via
//! `getQueryResults` when the job is not immediately complete, and maps the
//! response into a [`DataTable`]. Bearer auth is a Google access token from
//! Application Default Credentials or a service-account key.
//!
//! The connection's `database` field carries the user's own **GCP project
//! id**: every query job runs in it and is billed to it, and its datasets are
//! this connector's "schemas". `also_show` names further projects for the
//! tree, such as `bigquery-public-data`, where anyone may read and nobody but
//! Google may run a job; a query on them still runs in the Database project.
//! BigQuery has no enforced primary keys, so its tabs open read-only.
//!
//! Live-only: the parser ([`parse_bq_result`]) is unit-tested; the HTTP flow is
//! covered by the env-gated live test.

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::data::{CellValue, ColumnInfo, DataTable};

use super::rest::{InFlight, POLL_DELAY, RestClient, bigquery_cancel_path, poll, poll_tries};
use super::{CancelFlag, DbAuth, DbConnection, DbConnector, DbEngine, DbWriteMode, DbWriteReport};

// cloud-platform (not the narrower .../auth/bigquery) so the service-account
// token can also call cloudresourcemanager projects.list for list_catalogs.
const BQ_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// Ceiling on `getQueryResults` page follows, so a misbehaving server cannot
/// spin the loader thread. See [`BigQueryConnector::read_pages`].
const MAX_RESULT_PAGES: usize = 100_000;

/// How long `jobs.query` blocks before answering with an incomplete job.
const BQ_WAIT_SECS: u32 = 30;

pub struct BigQueryConnector {
    client: RestClient,
    bearer: String,
    /// The Database field: where every query job runs and is billed, and
    /// what the sidebar browses by default.
    project: String,
    /// More projects for the tree (`DbConnection.also_show`).
    also_show: Vec<String>,
    conn_label: String,
    /// Seconds to keep asking BigQuery whether the job is done.
    timeout_secs: u32,
    cancel: CancelFlag,
    in_flight: InFlight,
}

impl BigQueryConnector {
    pub fn connect(conn: &DbConnection, _secret: Option<&str>) -> Result<Self> {
        let project = conn.database.trim().to_string();
        if project.is_empty() {
            bail!(
                "BigQuery needs your GCP project id, the one queries run in; put it in the \
                 connection's Database field"
            );
        }
        let bearer = resolve_bearer(conn)?;
        Ok(Self {
            client: RestClient::new("https://bigquery.googleapis.com")
                .with_header("Accept", "application/json"),
            bearer,
            project,
            also_show: conn.also_show.clone(),
            conn_label: conn.name.clone(),
            timeout_secs: conn.query_timeout_secs,
            cancel: CancelFlag::new(),
            in_flight: InFlight::default(),
        })
    }

    /// Run a query and return the completed response JSON, polling
    /// `getQueryResults` while the job is not done.
    fn run_query(&self, sql: &str, max_results: usize) -> Result<Value> {
        self.in_flight.clear();
        let body = serde_json::json!({
            "query": sql,
            "useLegacySql": false,
            // A uint32 page size, and the caller may pass the "Unlimited"
            // sentinel (`usize::MAX`); anything past u32 the API refuses.
            // Paging is handled by `read_pages`, so clamping only bounds the
            // first page.
            "maxResults": max_results.min(u32::MAX as usize),
            "timeoutMs": BQ_WAIT_SECS * 1000,
        });
        let first = self
            .client
            .post_json(
                &format!("bigquery/v2/projects/{}/queries", self.project),
                &self.bearer,
                &body,
            )
            .map_err(jobs_create_hint)
            .with_context(|| format!("querying '{}'", self.conn_label))?;
        if first["jobComplete"].as_bool().unwrap_or(false) {
            return Ok(first);
        }
        let job_id = first["jobReference"]["jobId"]
            .as_str()
            .context("BigQuery did not return a job id")?
            .to_string();
        self.in_flight.set(&job_id);
        let wait_ms = BQ_WAIT_SECS * 1000;
        let path = format!(
            "bigquery/v2/projects/{}/queries/{job_id}?maxResults={max_results}&timeoutMs={wait_ms}",
            self.project
        );
        let cancel = self.cancel.clone();
        let result = poll(
            || self.client.get_json(&path, &self.bearer),
            |v| v["jobComplete"].as_bool().unwrap_or(false),
            |_| false, // a real error surfaces as a non-2xx from get_json
            move || cancel.is_cancelled(),
            // `timeoutMs` already spent BQ_WAIT_SECS of the budget waiting.
            poll_tries(self.timeout_secs, BQ_WAIT_SECS),
            POLL_DELAY,
        );
        // Clear on every exit path (success and error alike), so a stale job
        // id is never cancelled later.
        self.in_flight.clear();
        result
    }

    /// Append the result pages after the first, stopping at `cap` rows.
    ///
    /// BigQuery caps one response at roughly 10 MB whatever `maxResults` asks
    /// for, and hands back a `pageToken` for the rest. Without following it a
    /// large table arrived short with nothing said about the missing rows.
    fn read_pages(
        &self,
        first: &Value,
        table: &mut super::batches::Batches<'_>,
        page: usize,
    ) -> Result<()> {
        let Some(job_id) = first.pointer("/jobReference/jobId").and_then(Value::as_str) else {
            return Ok(());
        };
        let columns = table.columns.clone();
        // Bounded rather than `while there is a token`: a server that handed
        // back a token it already used, or empty pages with fresh tokens,
        // would otherwise spin this worker forever. The bound is far past any
        // result the row cap allows, so it never cuts a real page walk short.
        let mut token = bq_page_token(first);
        for _ in 0..MAX_RESULT_PAGES {
            let Some(t) = token else {
                return Ok(());
            };
            if table.done() {
                return Ok(());
            }
            if self.cancel.is_cancelled() {
                bail!("query cancelled");
            }
            let v = self
                .client
                .get_json(&bq_page_path(&self.project, job_id, page, &t), &self.bearer)
                .with_context(|| {
                    format!("fetching the next result page on '{}'", self.conn_label)
                })?;
            append_bq_rows(&v["rows"], &columns, &mut table.rows);
            table.settle()?;
            token = bq_page_token(&v);
        }
        Ok(())
    }

    /// Run `sql` as one job and hand its rows to `sink` in batches of `size`,
    /// up to `cap` rows, page by page. BigQuery bills every job by the bytes
    /// it scans, so a job per page billed the whole table once per page.
    fn read(
        &self,
        sql: &str,
        cap: usize,
        size: usize,
        sink: super::batches::Sink<'_>,
    ) -> Result<()> {
        // A uint32 on the wire, and both may be "no limit" (`usize::MAX`).
        let page = cap.min(size).min(u32::MAX as usize);
        let v = self.run_query(sql, page)?;
        let first = parse_bq_result(&v)?;
        let mut sink = |mut batch: DataTable| {
            crate::data::times::settle_interval_columns(&mut batch);
            sink(batch)
        };
        let mut out = super::batches::Batches::new(cap, size, &mut sink);
        out.columns = first.columns;
        out.rows = first.rows;
        out.settle()?;
        self.read_pages(&v, &mut out, page)?;
        out.finish()
    }

    /// GET a listing endpoint, every page of it, and pull a nested id string
    /// from each element of the named array.
    fn list_ids(&self, path: &str, array: &str, id_ptr: &str) -> Result<Vec<String>> {
        list_all(&self.client, &self.bearer, path, array, id_ptr)
    }
}

/// Every page of a Google listing on `client` (BigQuery's datasets and
/// tables, Resource Manager's projects).
fn list_all(
    client: &RestClient,
    bearer: &str,
    path: &str,
    array: &str,
    id_ptr: &str,
) -> Result<Vec<String>> {
    collect_pages(
        |token| match token {
            None => client.get_json(path, bearer),
            Some(t) => client.get_json(&with_page_token(path, t), bearer),
        },
        array,
        id_ptr,
    )
}

/// Walk a paged listing: `fetch(None)` is the first page, `fetch(Some(t))`
/// the page `nextPageToken` `t` names. Google answers `datasets.list` 50 at a
/// time, so reading one page left most of `bigquery-public-data` out.
/// Bounded like [`BigQueryConnector::read_pages`], so a server repeating a
/// token cannot spin the worker.
pub(crate) fn collect_pages(
    fetch: impl FnMut(Option<&str>) -> Result<Value>,
    array: &str,
    id_ptr: &str,
) -> Result<Vec<String>> {
    Ok(collect_items(fetch, array)?
        .iter()
        .filter_map(|it| it.pointer(id_ptr).and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

/// Every item of every page of a paged listing, whole.
fn collect_items(
    mut fetch: impl FnMut(Option<&str>) -> Result<Value>,
    array: &str,
) -> Result<Vec<Value>> {
    let mut ids = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_RESULT_PAGES {
        let v = fetch(token.as_deref())?;
        if let Some(items) = v[array].as_array() {
            ids.extend(items.iter().cloned());
        }
        token = v["nextPageToken"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        if token.is_none() {
            break;
        }
    }
    Ok(ids)
}

/// The name and kind of every `tables.list` item.
pub(crate) fn table_kinds(items: &[Value]) -> Vec<(String, super::overview::TableKind)> {
    items
        .iter()
        .filter_map(|it| {
            let id = it.pointer("/tableReference/tableId")?.as_str()?.to_string();
            let kind = it["type"].as_str().unwrap_or("");
            Some((id, super::overview::TableKind::of_type(kind)))
        })
        .collect()
}

/// `path` asking for the page `token` names.
fn with_page_token(path: &str, token: &str) -> String {
    let join = if path.contains('?') { '&' } else { '?' };
    format!("{path}{join}pageToken={}", query_escape(token))
}

/// The catalog list with the given projects in it. Resource Manager lists
/// only projects the account belongs to, so a public project named under
/// Also show would otherwise be missing from the sidebar.
pub(crate) fn with_projects<'a>(
    mut ids: Vec<String>,
    projects: impl IntoIterator<Item = &'a String>,
) -> Vec<String> {
    for project in projects {
        let project = project.trim();
        if !project.is_empty() && !ids.iter().any(|p| p == project) {
            ids.push(project.to_string());
        }
    }
    ids.sort();
    ids
}

/// Project ids typed into one field: split at commas, semicolons and spaces.
/// The CLI spec already splits at commas, so there several go with `;`.
pub fn split_projects(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in text.split([',', ';', ' ', '\t', '\n']) {
        let id = id.trim();
        if !id.is_empty() && !out.iter().any(|p| p == id) {
            out.push(id.to_string());
        }
    }
    out
}

/// A connection written before 0.23.2 kept the project it browsed in
/// Database and the one paying in `billing_project`. Today Database is the
/// paying one and the browsed one goes under Also show: returns the new
/// Database and Also show. An empty billing project, or the same as
/// Database, changes nothing.
pub fn settle_billing_project(
    database: &str,
    billing: &str,
    also_show: &[String],
) -> (String, Vec<String>) {
    let (database, billing) = (database.trim(), billing.trim());
    if billing.is_empty() || billing == database {
        return (database.to_string(), also_show.to_vec());
    }
    let mut shown = vec![database.to_string()];
    shown.extend(also_show.iter().cloned());
    let shown = split_projects(&shown.join(" "))
        .into_iter()
        .filter(|p| p != billing)
        .collect();
    (billing.to_string(), shown)
}

/// Say what to do when Google refuses to start the job: the message names
/// a permission, not the field that decides the project.
pub(crate) fn jobs_create_hint(e: anyhow::Error) -> anyhow::Error {
    if format!("{e:#}").contains("bigquery.jobs.create") {
        e.context(
            "BigQuery runs every query, a SELECT too, as a job in the Database project, \
             which pays for it. Put a project of your own in Database (Settings -> \
             Databases; database= in --add-connection) and a project you only read, such \
             as bigquery-public-data, under Also show projects (also_show=)",
        )
    } else {
        e
    }
}

impl DbConnector for BigQueryConnector {
    fn engine(&self) -> DbEngine {
        DbEngine::BigQuery
    }

    fn list_catalogs(&mut self) -> Result<Vec<String>> {
        // Projects live on the Cloud Resource Manager host; RestClient joins
        // paths onto one base, so use a throwaway client for that host.
        let rm = RestClient::new("https://cloudresourcemanager.googleapis.com")
            .with_header("Accept", "application/json");
        let ids = list_all(&rm, &self.bearer, "v1/projects", "projects", "/projectId")?;
        Ok(with_projects(
            ids,
            std::iter::once(&self.project).chain(&self.also_show),
        ))
    }

    fn list_schemas(&mut self, catalog: Option<&str>) -> Result<Vec<String>> {
        let project = catalog.unwrap_or(&self.project);
        self.list_ids(
            &format!("bigquery/v2/projects/{project}/datasets"),
            "datasets",
            "/datasetReference/datasetId",
        )
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        Ok(super::overview::names_only(
            self.list_tables_with_kind(catalog, schema)?,
        ))
    }

    /// `tables.list` says each table's `type` (`TABLE`, `VIEW`,
    /// `MATERIALIZED_VIEW`, `EXTERNAL`, `SNAPSHOT`) for free.
    fn list_tables_with_kind(
        &mut self,
        catalog: Option<&str>,
        schema: &str,
    ) -> Result<Vec<(String, super::overview::TableKind)>> {
        let project = catalog.unwrap_or(&self.project);
        let path = format!("bigquery/v2/projects/{project}/datasets/{schema}/tables");
        let (client, bearer) = (&self.client, &self.bearer);
        let items = collect_items(
            |token| match token {
                None => client.get_json(&path, bearer),
                Some(t) => client.get_json(&with_page_token(&path, t), bearer),
            },
            "tables",
        )?;
        Ok(table_kinds(&items))
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        self.cancel.reset();
        let cap = crate::formats::initial_load_rows();
        super::batches::one_table(cap, |cap, size, sink| self.read(sql, cap, size, sink))
    }

    fn fetch_batches(
        &mut self,
        sql: &str,
        batch_rows: usize,
        sink: &mut dyn FnMut(DataTable) -> Result<()>,
    ) -> Result<()> {
        self.cancel.reset();
        super::batches::every_batch(batch_rows, sink, |cap, size, sink| {
            self.read(sql, cap, size, sink)
        })
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        self.cancel.reset();
        // Single-statement query jobs auto-commit; swallow transaction control
        // from the shared writer (non-atomic writes).
        if super::is_transaction_control(sql) {
            return Ok(0);
        }
        let v = self.run_query(sql, 0)?;
        Ok(v["numDmlAffectedRows"]
            .as_str()
            .and_then(|s| s.parse().ok())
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
        // ponytail: literal-INSERT writer via query jobs; non-atomic. BigQuery
        // standard SQL DDL/DML, so all modes work, but tabs open read-only
        // (no enforced primary keys).
        super::write_table_generic(self, DbEngine::BigQuery, catalog, schema, table, mode, data)
    }

    fn cancel_handle(&self) -> Option<Box<dyn Fn() + Send>> {
        let cancel = self.cancel.clone();
        let in_flight = self.in_flight.clone();
        let client = self.client.clone();
        let bearer = self.bearer.clone();
        let project = self.project.clone();
        Some(Box::new(move || {
            // Stop the client-side wait first: that always works, and the
            // vendor call below is best-effort.
            cancel.cancel();
            let Some(job_id) = in_flight.get() else {
                return;
            };
            let path = bigquery_cancel_path(&project, &job_id);
            // Best effort: the job may already have finished, and a failed
            // cancel must not surface as a query error.
            let _ = client.post_json(&path, &bearer, &serde_json::json!({}));
        }))
    }

    fn dry_run_bytes(&mut self, sql: &str) -> Result<u64> {
        let body = serde_json::json!({
            "query": sql,
            "useLegacySql": false,
            "dryRun": true,
        });
        let v = self
            .client
            .post_json(
                &format!("bigquery/v2/projects/{}/queries", self.project),
                &self.bearer,
                &body,
            )
            .map_err(jobs_create_hint)
            .with_context(|| format!("dry run on '{}'", self.conn_label))?;
        crate::sql::explain::bigquery::bytes_from_dry_run(&v)
    }
}

/// Resolve a Google access token for the connection's auth mode, with the
/// cloud-platform scope, which also covers Firestore.
pub(crate) fn resolve_bearer(conn: &DbConnection) -> Result<String> {
    match &conn.auth {
        DbAuth::GcpAdc => super::auth::gcp_adc_token(),
        DbAuth::GcpServiceAccount { key_path } => {
            let bytes = std::fs::read(key_path)
                .with_context(|| format!("reading the service-account key at {key_path}"))?;
            let key_json: Value =
                serde_json::from_slice(&bytes).context("parsing the service-account key JSON")?;
            super::auth::gcp_sa_token(&key_json, BQ_SCOPE)
        }
        other => bail!(
            "{} needs Application Default Credentials or a service-account \
             key; got {:?}",
            conn.engine.label(),
            other.kind()
        ),
    }
}

/// Map a BigQuery field type to an Arrow type-name string.
fn bq_type_to_arrow(ty: &str) -> &'static str {
    match ty.to_ascii_uppercase().as_str() {
        "INTEGER" | "INT64" => "Int64",
        "FLOAT" | "FLOAT64" => "Float64",
        // Exact, sized from the values by `settle_server_decimals` (a
        // BIGNUMERIC past 38 digits stays its exact text).
        "NUMERIC" | "BIGNUMERIC" | "DECIMAL" | "BIGDECIMAL" => crate::data::decimal::SERVER_DECIMAL,
        "BOOL" | "BOOLEAN" => "Boolean",
        "DATE" => "Date32",
        "TIMESTAMP" | "DATETIME" => "Timestamp(Microsecond, None)",
        "TIME" => "Time64(µs)",
        "INTERVAL" => "Duration(µs)",
        _ => "Utf8", // STRING, BYTES, GEOGRAPHY, RECORD, JSON, ...
    }
}

/// Parse a BigQuery `jobs.query` response (`schema.fields` + `rows[].f[].v`)
/// into a [`DataTable`]. Scalar cells arrive as JSON strings under `v`.
pub(crate) fn parse_bq_result(v: &Value) -> Result<DataTable> {
    let fields = v["schema"]["fields"]
        .as_array()
        .context("BigQuery response missing schema.fields")?;
    let columns: Vec<ColumnInfo> = fields
        .iter()
        .map(|f| ColumnInfo {
            name: f["name"].as_str().unwrap_or("").to_string(),
            data_type: bq_type_to_arrow(f["type"].as_str().unwrap_or("STRING")).to_string(),
        })
        .collect();
    let mut table = DataTable::empty();
    append_bq_rows(&v["rows"], &columns, &mut table.rows);
    table.columns = columns;
    Ok(table)
}

/// Decode one page's `rows` block onto `out`. The first page arrives inside
/// the query response, the rest as their own `getQueryResults` GETs, and both
/// are this same `{"f":[{"v":...}]}` shape.
fn append_bq_rows(v: &Value, columns: &[ColumnInfo], out: &mut Vec<Vec<CellValue>>) {
    let Some(rows) = v.as_array() else {
        return;
    };
    out.reserve(rows.len());
    for row in rows {
        let cells = row["f"].as_array();
        out.push(
            columns
                .iter()
                .enumerate()
                .map(|(i, col)| {
                    let cell = cells
                        .and_then(|c| c.get(i))
                        .map(|o| &o["v"])
                        .unwrap_or(&Value::Null);
                    bq_cell(cell, &col.data_type)
                })
                .collect(),
        );
    }
}

/// The `pageToken` for the page after this one, if there is one.
fn bq_page_token(v: &Value) -> Option<String> {
    v["pageToken"]
        .as_str()
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// The `getQueryResults` path for one further page of a finished job.
fn bq_page_path(project: &str, job_id: &str, max_results: usize, token: &str) -> String {
    format!(
        "bigquery/v2/projects/{project}/queries/{job_id}\
         ?maxResults={max_results}&pageToken={}",
        query_escape(token)
    )
}

/// Percent-encode a query-string value. A page token is opaque, so everything
/// outside the unreserved set is escaped rather than trusted: a `+` in a
/// token would otherwise be read back as a space and the paging would stall
/// or repeat, which is exactly the failure this walk exists to prevent.
fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Convert one BigQuery `v` cell by its Arrow type. Nested RECORD/REPEATED
/// values (JSON objects/arrays) fall back to their JSON text.
fn bq_cell(v: &Value, arrow_type: &str) -> CellValue {
    if v.is_null() {
        return CellValue::Null;
    }
    let Some(s) = v.as_str() else {
        return CellValue::Nested(v.to_string());
    };
    let s = s.to_string();
    match arrow_type {
        crate::data::decimal::SERVER_DECIMAL => crate::data::decimal::server_decimal_cell(&s),
        "Int64" => s
            .parse::<i64>()
            .map(CellValue::Int)
            .unwrap_or(CellValue::String(s)),
        "Float64" => s
            .parse::<f64>()
            .map(CellValue::Float)
            .unwrap_or(CellValue::String(s)),
        "Boolean" => CellValue::Bool(matches!(s.as_str(), "true" | "1" | "TRUE")),
        "Date32" => CellValue::Date(s),
        "Timestamp(Microsecond, None)" => bq_timestamp(&s),
        t => crate::data::times::typed_cell(t, &s).unwrap_or(CellValue::String(s)),
    }
}

/// The REST API sends a TIMESTAMP as float seconds since the epoch
/// (`"1.7036064E9"`) and a DATETIME as ISO text (`"2024-01-02T03:04:05"`);
/// both used to land in the cell verbatim. Rounding to whole microseconds
/// undoes the float's error, which at today's dates is under a quarter of one.
fn bq_timestamp(s: &str) -> CellValue {
    let instant = s.parse::<f64>().ok().and_then(|secs| {
        let micros = (secs * 1_000_000.0).round() as i64;
        let (secs, nanos) = crate::formats::parquet_reader::epoch_split(micros, 1_000_000);
        chrono::DateTime::from_timestamp(secs, nanos)
    });
    CellValue::DateTime(instant.map_or_else(
        || crate::data::canonical_datetime(s),
        |dt| dt.format("%Y-%m-%d %H:%M:%S%.f").to_string(),
    ))
}

#[cfg(test)]
#[path = "bigquery_tests.rs"]
mod tests;
