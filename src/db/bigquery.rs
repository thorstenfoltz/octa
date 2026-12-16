//! BigQuery connector over the REST API (`jobs.query` +
//! datasets/tables listing). A small REST client submits a query, polls via
//! `getQueryResults` when the job is not immediately complete, and maps the
//! response into a [`DataTable`]. Bearer auth is a Google access token from
//! Application Default Credentials or a service-account key.
//!
//! The connection's `database` field carries the **GCP project id** browsed
//! (datasets are this connector's "schemas"); query jobs run in
//! `billing_project`, else that same project. They differ for a public
//! project such as `bigquery-public-data`, where anyone may read and nobody
//! but Google may run a job.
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
    /// The Database field: what the sidebar browses by default.
    data_project: String,
    /// Where every query job runs and is billed: [`job_project`].
    job_project: String,
    conn_label: String,
    /// Seconds to keep asking BigQuery whether the job is done.
    timeout_secs: u32,
    cancel: CancelFlag,
    in_flight: InFlight,
}

impl BigQueryConnector {
    pub fn connect(conn: &DbConnection, _secret: Option<&str>) -> Result<Self> {
        let data_project = conn.database.trim().to_string();
        if data_project.is_empty() {
            bail!("BigQuery needs a GCP project id; put it in the connection's Database field");
        }
        let bearer = resolve_bearer(conn)?;
        Ok(Self {
            client: RestClient::new("https://bigquery.googleapis.com")
                .with_header("Accept", "application/json"),
            bearer,
            data_project,
            job_project: job_project(conn),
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
                &format!("bigquery/v2/projects/{}/queries", self.job_project),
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
            self.job_project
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
    fn read_pages(&self, first: &Value, table: &mut DataTable, cap: usize) -> Result<()> {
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
            if table.rows.len() >= cap {
                return Ok(());
            }
            if self.cancel.is_cancelled() {
                bail!("query cancelled");
            }
            let v = self
                .client
                .get_json(
                    &bq_page_path(&self.job_project, job_id, cap, &t),
                    &self.bearer,
                )
                .with_context(|| {
                    format!("fetching the next result page on '{}'", self.conn_label)
                })?;
            append_bq_rows(&v["rows"], &columns, &mut table.rows);
            token = bq_page_token(&v);
        }
        Ok(())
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
    mut fetch: impl FnMut(Option<&str>) -> Result<Value>,
    array: &str,
    id_ptr: &str,
) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_RESULT_PAGES {
        let v = fetch(token.as_deref())?;
        if let Some(items) = v[array].as_array() {
            ids.extend(
                items
                    .iter()
                    .filter_map(|it| it.pointer(id_ptr).and_then(Value::as_str))
                    .map(str::to_string),
            );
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

/// `path` asking for the page `token` names.
fn with_page_token(path: &str, token: &str) -> String {
    let join = if path.contains('?') { '&' } else { '?' };
    format!("{path}{join}pageToken={}", query_escape(token))
}

/// The project a connection's query jobs run in and are billed to: the
/// billing project when one is set, else the Database project.
pub(crate) fn job_project(conn: &DbConnection) -> String {
    conn.billing_project
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or(conn.database.trim())
        .to_string()
}

/// The catalog list with the Database project in it. Resource Manager lists
/// only projects the account belongs to, so a public project browsed through
/// Database would otherwise be missing from the sidebar.
pub(crate) fn with_project(mut ids: Vec<String>, project: &str) -> Vec<String> {
    if !project.is_empty() && !ids.iter().any(|p| p == project) {
        ids.push(project.to_string());
    }
    ids.sort();
    ids
}

/// Say what to do when Google refuses to start the job: the message names
/// a permission, not the field that decides the project.
pub(crate) fn jobs_create_hint(e: anyhow::Error) -> anyhow::Error {
    if format!("{e:#}").contains("bigquery.jobs.create") {
        e.context(
            "BigQuery runs every query, a SELECT too, as a job billed to a project. Put a \
             project you may run jobs in under Billing project (Settings -> Databases; \
             billing_project= in --add-connection) and keep the project you browse in \
             Database",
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
        Ok(with_project(ids, &self.data_project))
    }

    fn list_schemas(&mut self, catalog: Option<&str>) -> Result<Vec<String>> {
        let project = catalog.unwrap_or(&self.data_project);
        self.list_ids(
            &format!("bigquery/v2/projects/{project}/datasets"),
            "datasets",
            "/datasetReference/datasetId",
        )
    }

    fn list_tables(&mut self, catalog: Option<&str>, schema: &str) -> Result<Vec<String>> {
        let project = catalog.unwrap_or(&self.data_project);
        self.list_ids(
            &format!("bigquery/v2/projects/{project}/datasets/{schema}/tables"),
            "tables",
            "/tableReference/tableId",
        )
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        self.cancel.reset();
        let cap = crate::formats::initial_load_rows();
        let v = self.run_query(sql, cap)?;
        let mut t = parse_bq_result(&v)?;
        self.read_pages(&v, &mut t, cap)?;
        if t.rows.len() > cap {
            t.rows.truncate(cap);
        }
        crate::data::times::settle_interval_columns(&mut t);
        Ok(t)
    }

    fn execute(&mut self, sql: &str) -> Result<u64> {
        self.cancel.reset();
        // Single-statement query jobs auto-commit; swallow transaction control
        // from the shared writer (non-atomic writes).
        let head = sql.trim_start();
        let upper = head[..head.len().min(9)].to_ascii_uppercase();
        if upper.starts_with("BEGIN")
            || upper.starts_with("COMMIT")
            || upper.starts_with("ROLLBACK")
        {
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
        let project = self.job_project.clone();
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
                &format!("bigquery/v2/projects/{}/queries", self.job_project),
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
