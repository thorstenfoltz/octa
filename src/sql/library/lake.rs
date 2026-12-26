//! Delta, Iceberg and Lance tables as library tables, read by DuckDB.
//!
//! A cloud table is read with the saved connection's credentials, handed to
//! DuckDB as a TEMPORARY secret (memory only, never written to disk). That
//! secret lives in a private connection that runs only SQL Octa wrote: a
//! session holding a bucket credential would let any statement write to the
//! bucket (`COPY .. TO 's3://..'`) whatever the connection's Allow writes
//! says, and the SQL panel runs the user's SQL unsealed. The table is
//! therefore fetched like a database table ([`LakeConnector`] is the
//! "server"), and the user's query reads the copy.
//!
//! Large plain Parquet files are read the same way when a query needs only a
//! part of them ([`super::direct`]).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use duckdb::Connection;

use super::tree::Lake;
use crate::cloud::{AzureCreds, CloudConnection, CloudKind, ProviderCreds};
use crate::data::DataTable;
use crate::db::{DbConnector, DbEngine, DbWriteMode, DbWriteReport};
use crate::formats::lakehouse_reader::{self, LakehouseKind};

/// The kind of table as the lakehouse reader knows it.
fn reader_kind(kind: Lake) -> LakehouseKind {
    match kind {
        Lake::Delta => LakehouseKind::Delta,
        Lake::Iceberg => LakehouseKind::Iceberg,
        Lake::Lance => LakehouseKind::Lance,
    }
}

/// A value inside a SQL string literal.
fn lit(v: &str) -> String {
    format!("'{}'", v.replace('\'', "''"))
}

fn refuse(kind: Lake, conn: &CloudConnection) -> anyhow::Error {
    anyhow!(
        crate::i18n::t("library.lake_not_here")
            .replace("{format}", kind.name())
            .replace("{kind}", conn.kind.scheme())
    )
}

/// The address DuckDB reads `key` (below the bucket) of `conn` at:
/// `s3://bucket/key`, `az://container/key`, `gs://bucket/key`.
pub fn lake_url(kind: Lake, conn: &CloudConnection, key: &str) -> Result<String> {
    let key = key.trim_matches('/');
    let scheme = match conn.kind {
        CloudKind::S3 => "s3",
        CloudKind::AzureBlob if kind != Lake::Lance => "az",
        CloudKind::Gcs if kind != Lake::Lance => "gs",
        _ => return Err(refuse(kind, conn)),
    };
    if conn.bucket.is_empty() {
        bail!("no bucket to read {key} from");
    }
    Ok(if key.is_empty() {
        format!("{scheme}://{}", conn.bucket)
    } else {
        format!("{scheme}://{}/{key}", conn.bucket)
    })
}

/// An S3 endpoint as DuckDB's httpfs wants it: no scheme, and whether it is
/// plain HTTP.
fn s3_endpoint(conn: &CloudConnection) -> Option<(String, bool)> {
    let raw = conn.endpoint.as_deref()?.trim().trim_end_matches('/');
    if raw.is_empty() {
        return None;
    }
    let (http, host) = match raw.split_once("://") {
        Some((scheme, host)) => (scheme.eq_ignore_ascii_case("http"), host),
        None => (conn.allow_http, raw),
    };
    Some((host.to_string(), http || conn.allow_http))
}

/// The DuckDB add-ons that reach `conn`'s storage.
pub fn storage_extensions(
    conn: &CloudConnection,
    creds: Option<&ProviderCreds>,
) -> Vec<&'static str> {
    match conn.kind {
        CloudKind::AzureBlob => vec!["azure"],
        CloudKind::S3 if matches!(creds, Some(ProviderCreds::Ambient)) => vec!["httpfs", "aws"],
        _ => vec!["httpfs"],
    }
}

/// The DuckDB add-ons a read of `kind` needs, in load order: the table
/// format's own, then what reaches `conn`'s storage (none for a local table).
pub fn extensions(
    kind: Lake,
    conn: Option<&CloudConnection>,
    creds: Option<&ProviderCreds>,
) -> Vec<&'static str> {
    let mut out = match conn {
        // Lance reaches S3 through its own store and its own secret.
        Some(conn) if kind != Lake::Lance => storage_extensions(conn, creds),
        _ => Vec::new(),
    };
    out.push(match kind {
        Lake::Delta => "delta",
        Lake::Iceberg => "iceberg",
        Lake::Lance => "lance",
    });
    out
}

/// `CREATE TEMPORARY SECRET` statements that let DuckDB read `conn`'s
/// storage, scoped to `scope`. `hmac` is a GCS connection's HMAC key pair.
pub fn secret_sql(
    kind: Lake,
    conn: &CloudConnection,
    creds: &ProviderCreds,
    hmac: Option<&(String, String)>,
    scope: &str,
) -> Result<Vec<String>> {
    if let ProviderCreds::Unavailable(why) = creds {
        bail!("{why}");
    }
    let mut opts: Vec<String> = Vec::new();
    let put = |opts: &mut Vec<String>, k: &str, v: &str| opts.push(format!("{k} {}", lit(v)));
    let ty = match (conn.kind, kind) {
        (CloudKind::S3, Lake::Lance) => {
            match creds {
                ProviderCreds::S3(keys) => {
                    put(&mut opts, "PROVIDER", "config");
                    put(&mut opts, "ACCESS_KEY_ID", &keys.access_key_id);
                    put(&mut opts, "SECRET_ACCESS_KEY", &keys.secret_access_key);
                    if let Some(t) = &keys.token {
                        put(&mut opts, "SESSION_TOKEN", t);
                    }
                }
                _ => put(&mut opts, "PROVIDER", "credential_chain"),
            }
            if let Some(region) = conn.region.as_deref().filter(|r| !r.is_empty()) {
                put(&mut opts, "REGION", region);
            }
            if let Some((host, http)) = s3_endpoint(conn) {
                put(
                    &mut opts,
                    "ENDPOINT",
                    &format!("{}://{host}", if http { "http" } else { "https" }),
                );
                if http {
                    opts.push("ALLOW_HTTP true".into());
                }
            }
            "lance"
        }
        (CloudKind::S3, _) => {
            match creds {
                ProviderCreds::S3(keys) => {
                    put(&mut opts, "KEY_ID", &keys.access_key_id);
                    put(&mut opts, "SECRET", &keys.secret_access_key);
                    if let Some(t) = &keys.token {
                        put(&mut opts, "SESSION_TOKEN", t);
                    }
                }
                _ if conn.anonymous => {}
                _ => {
                    put(&mut opts, "PROVIDER", "credential_chain");
                    if let Some(p) = conn.profile.as_deref().filter(|p| !p.is_empty()) {
                        put(&mut opts, "PROFILE", p);
                    }
                }
            }
            if let Some(region) = conn.region.as_deref().filter(|r| !r.is_empty()) {
                put(&mut opts, "REGION", region);
            }
            if let Some((host, http)) = s3_endpoint(conn) {
                put(&mut opts, "ENDPOINT", &host);
                if http {
                    opts.push("USE_SSL false".into());
                }
            }
            if conn.force_path_style {
                put(&mut opts, "URL_STYLE", "path");
            }
            "s3"
        }
        (CloudKind::AzureBlob, Lake::Delta | Lake::Iceberg) => {
            let account = conn
                .account
                .as_deref()
                .filter(|a| !a.is_empty())
                .ok_or_else(|| anyhow!("the Azure connection names no storage account"))?;
            let blob = conn
                .endpoint
                .as_deref()
                .filter(|e| !e.trim().is_empty())
                .map(|e| e.trim().trim_end_matches('/').to_string())
                .unwrap_or_else(|| format!("https://{account}.blob.core.windows.net"));
            match creds {
                ProviderCreds::Azure(AzureCreds::AccessKey(key)) => put(
                    &mut opts,
                    "CONNECTION_STRING",
                    &format!("AccountName={account};AccountKey={key};BlobEndpoint={blob}"),
                ),
                ProviderCreds::Azure(AzureCreds::Sas(sas)) => put(
                    &mut opts,
                    "CONNECTION_STRING",
                    &format!(
                        "BlobEndpoint={blob};SharedAccessSignature={}",
                        sas.trim_start_matches('?')
                    ),
                ),
                ProviderCreds::BrowserToken(token)
                | ProviderCreds::Azure(AzureCreds::BearerToken(token)) => {
                    put(&mut opts, "PROVIDER", "access_token");
                    put(&mut opts, "ACCESS_TOKEN", token);
                    put(&mut opts, "ACCOUNT_NAME", account);
                }
                _ => {
                    put(&mut opts, "PROVIDER", "credential_chain");
                    put(&mut opts, "CHAIN", "cli");
                    put(&mut opts, "ACCOUNT_NAME", account);
                }
            }
            "azure"
        }
        (CloudKind::Gcs, Lake::Delta | Lake::Iceberg) => {
            let Some((id, secret)) = hmac else {
                bail!(crate::i18n::t("library.gcs_needs_hmac"));
            };
            put(&mut opts, "KEY_ID", id);
            put(&mut opts, "SECRET", secret);
            "gcs"
        }
        _ => return Err(refuse(kind, conn)),
    };
    opts.push(format!("SCOPE {}", lit(scope)));
    Ok(vec![format!(
        "CREATE OR REPLACE TEMPORARY SECRET octa_lake (TYPE {ty}, {})",
        opts.join(", ")
    )])
}

/// The private connection a lake table is read in: the computer's stored
/// DuckDB secrets stay out, so only the connection's own credentials apply
/// (a stored secret scoped closer to the table would otherwise win).
fn private_connection() -> Result<Connection> {
    let conn = Connection::open_in_memory().context("opening an in-memory DuckDB")?;
    crate::sql::forbid_stored_secrets(&conn)?;
    crate::formats::duckdb_reader::warm_session_timezone(&conn);
    Ok(conn)
}

/// A read-only "server" over a private in-memory DuckDB holding one view,
/// `main.lake`, over the table.
pub struct LakeConnector {
    conn: Connection,
}

impl LakeConnector {
    /// The private connection with `exts` loaded and `secrets` handed over.
    fn session(secrets: &[String], exts: &[&str]) -> Result<Connection> {
        let conn = private_connection()?;
        for ext in exts {
            conn.execute_batch(&format!("INSTALL {ext}; LOAD {ext};"))
                .with_context(|| {
                    format!(
                        "loading the DuckDB '{ext}' add-on (first use needs network access to install it)"
                    )
                })?;
        }
        for s in secrets {
            // The statement holds the secret, so it never goes into a message.
            conn.execute_batch(s)
                .map_err(|e| anyhow!("handing the connection's credentials to DuckDB: {e}"))?;
        }
        Ok(conn)
    }

    /// Open the private connection over plain Parquet files: `source` makes
    /// the SQL that `main.lake` reads, with the connection to describe them.
    pub fn open_parquet(
        secrets: &[String],
        exts: &[&str],
        source: impl FnOnce(&Connection) -> Result<String>,
    ) -> Result<Self> {
        let conn = Self::session(secrets, exts)?;
        let source = source(&conn)?;
        conn.execute_batch(&format!("CREATE VIEW main.lake AS SELECT * FROM {source}"))?;
        Ok(Self { conn })
    }

    /// The columns of `main.lake`.
    pub fn columns(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("DESCRIBE main.lake")?;
        let names = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(names.collect::<std::result::Result<_, _>>()?)
    }

    /// Read one block of rows after the other. DuckDB otherwise starts one per
    /// processor thread, so the first ten rows of a file fetch many blocks.
    pub fn one_block_at_a_time(&self) -> Result<()> {
        Ok(self.conn.execute_batch("SET threads = 1")?)
    }

    /// Write the answer of `select` to the Parquet file `out`. DuckDB writes
    /// it itself, so every column keeps the type it has in the bucket (lists,
    /// structs, nanoseconds), as a downloaded file does. `stop` ends it.
    pub fn copy_to(&self, select: &str, out: &Path, stop: &AtomicBool) -> Result<()> {
        let handle = self.conn.interrupt_handle();
        let done = AtomicBool::new(false);
        let ran = std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if stop.load(Ordering::Relaxed) {
                        handle.interrupt();
                    }
                    std::thread::park_timeout(std::time::Duration::from_millis(50));
                }
            });
            let ran = self.conn.execute_batch(&format!(
                "COPY ({select}) TO {} (FORMAT parquet)",
                lit(&out.to_string_lossy())
            ));
            done.store(true, Ordering::Relaxed);
            ran
        });
        ran.context("reading the Parquet files in the bucket")
    }

    /// Open the private connection: load `exts`, run `secrets`, and make
    /// `main.lake` read the table at `location` (an absolute path or an
    /// address from [`lake_url`]).
    pub fn open(kind: Lake, location: &str, secrets: &[String], exts: &[&str]) -> Result<Self> {
        let conn = Self::session(secrets, exts)?;
        let rk = reader_kind(kind);
        let scan = lakehouse_reader::table_scan(&location.replace('\'', "''"), rk, None)?;
        let columns = lakehouse_reader::describe_columns(&conn, &scan, rk)
            .with_context(|| format!("reading the {} table at {location}", kind.name()))?;
        if columns.is_empty() {
            bail!("the {} table at {location} has no columns", kind.name());
        }
        conn.execute_batch(&format!(
            "CREATE VIEW main.lake AS SELECT {} FROM {scan}",
            lakehouse_reader::select_list(&columns)
        ))?;
        Ok(Self { conn })
    }

    /// Whether this connection holds any secret; for the test that the
    /// user's own session never does.
    pub fn secrets(conn: &Connection) -> i64 {
        conn.query_row("SELECT count(*) FROM duckdb_secrets()", [], |r| r.get(0))
            .unwrap_or(0)
    }
}

impl DbConnector for LakeConnector {
    fn list_schemas(&mut self, _catalog: Option<&str>) -> Result<Vec<String>> {
        Ok(vec!["main".into()])
    }

    fn list_tables(&mut self, _catalog: Option<&str>, _schema: &str) -> Result<Vec<String>> {
        Ok(vec!["lake".into()])
    }

    fn query(&mut self, sql: &str) -> Result<DataTable> {
        crate::sql::engine::query_table(&self.conn, sql, true)
    }

    fn engine(&self) -> DbEngine {
        DbEngine::DuckDb
    }

    fn execute(&mut self, _sql: &str) -> Result<u64> {
        bail!("a library table is read only")
    }

    fn write_table(
        &mut self,
        _catalog: Option<&str>,
        _schema: &str,
        _table: &str,
        _mode: DbWriteMode,
        _data: &DataTable,
    ) -> Result<DbWriteReport> {
        bail!("a library table is read only")
    }

    fn cancel_handle(&self) -> Option<Box<dyn Fn() + Send>> {
        let handle = self.conn.interrupt_handle();
        Some(Box::new(move || handle.interrupt()))
    }

    fn table_stamp(
        &mut self,
        _catalog: Option<&str>,
        _schema: &str,
        _table: &str,
    ) -> Option<String> {
        // The caller stamps the table from its log files.
        None
    }
}

#[cfg(test)]
#[path = "lake_tests.rs"]
mod tests;
