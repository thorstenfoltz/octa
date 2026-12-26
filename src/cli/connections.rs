//! `--add-connection` / `--remove-connection`: manage saved cloud and database
//! connections without the Settings dialog.
//!
//! Built for headless use (a container, a CI job, a provisioning script), which
//! shapes three decisions:
//!
//! - **One spec flag, not a flag per field.** A cloud connection has fourteen
//!   fields and a database one more; `--add-connection 'kind=s3,name=prod,...'`
//!   keeps the surface to one flag and lets unknown-to-this-version keys be
//!   reported rather than silently ignored.
//! - **Secrets never in argv.** `--secret-env VAR` names an environment
//!   variable; the value is read from there, so it stays out of `ps` output and
//!   shell history.
//! - **Failures are loud.** [`AppSettings::save_result`] is used rather than
//!   `save()`, because a container with no writable config directory is a
//!   likely outcome, not an exotic one, and "added" without a written file is
//!   the worst possible answer.

use std::collections::BTreeMap;

use anyhow::{Context, Result, anyhow, bail};

use octa::cloud::{CloudConnection, CloudKind, CloudSecret};
use octa::db::bigquery::{settle_billing_project, split_projects};
use octa::db::tls::{self, DbTls, TlsMode};
use octa::db::{DbAuth, DbAuthKind, DbConnection, DbEngine};
use octa::ui::settings::AppSettings;
use octa::ui::settings::named::{Named, SavedEntry, describe_ambiguous, find_named};

/// Parse `key=value,key=value` into a map, lowercasing keys and trimming both
/// sides. Values may not contain a comma; nothing Octa stores does (endpoints,
/// hosts and prefixes are all comma-free), and rejecting is better than a
/// quoting mini-language nobody remembers.
pub fn parse_spec(spec: &str) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (k, v) = part
            .split_once('=')
            .ok_or_else(|| anyhow!("`{part}` is not key=value"))?;
        let k = k.trim().to_ascii_lowercase();
        if k.is_empty() {
            bail!("empty key in `{part}`");
        }
        if out.insert(k.clone(), v.trim().to_string()).is_some() {
            bail!("`{k}` given twice");
        }
    }
    if out.is_empty() {
        bail!("empty spec (expected key=value,key=value)");
    }
    Ok(out)
}

/// Read a `true`/`false`-ish value, defaulting when the key is absent.
pub(super) fn flag(spec: &BTreeMap<String, String>, key: &str, default: bool) -> Result<bool> {
    match spec.get(key) {
        None => Ok(default),
        Some(v) => match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            other => bail!("`{key}={other}` is not a true/false value"),
        },
    }
}

pub(super) fn opt(spec: &BTreeMap<String, String>, key: &str) -> Option<String> {
    spec.get(key).filter(|v| !v.is_empty()).cloned()
}

pub(super) fn required(spec: &BTreeMap<String, String>, key: &str) -> Result<String> {
    opt(spec, key).ok_or_else(|| anyhow!("`{key}=` is required"))
}

/// Reject keys this version does not know, so a typo (`buckett=`) fails loudly
/// instead of creating a connection that silently points nowhere.
pub(super) fn reject_unknown(spec: &BTreeMap<String, String>, known: &[&str]) -> Result<()> {
    let unknown: Vec<&str> = spec
        .keys()
        .map(String::as_str)
        .filter(|k| !known.contains(k))
        .collect();
    if !unknown.is_empty() {
        bail!(
            "unknown key(s): {}. Known keys: {}",
            unknown.join(", "),
            known.join(", ")
        );
    }
    Ok(())
}

/// `kind=` values that mean a cloud connection, and their [`CloudKind`].
fn cloud_kind(name: &str) -> Option<CloudKind> {
    match name.to_ascii_lowercase().as_str() {
        "s3" | "aws" => Some(CloudKind::S3),
        "azure" | "az" | "azureblob" | "abfs" => Some(CloudKind::AzureBlob),
        "gcs" | "gs" | "google" => Some(CloudKind::Gcs),
        "sftp" => Some(CloudKind::Sftp),
        "webdav" | "dav" | "davs" | "nextcloud" => Some(CloudKind::WebDav),
        "hf" | "huggingface" | "hugging-face" => Some(CloudKind::HuggingFace),
        _ => None,
    }
}

/// `kind=` values that mean a database connection.
fn db_engine(name: &str) -> Option<DbEngine> {
    match name.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" | "pg" => Some(DbEngine::Postgres),
        "mysql" | "mariadb" => Some(DbEngine::MySql),
        "mssql" | "sqlserver" => Some(DbEngine::Mssql),
        "oracle" => Some(DbEngine::Oracle),
        "redshift" => Some(DbEngine::Redshift),
        "cockroachdb" | "cockroach" | "crdb" => Some(DbEngine::CockroachDb),
        "yugabytedb" | "yugabyte" | "yb" => Some(DbEngine::YugabyteDb),
        "hana" | "saphana" | "sap-hana" => Some(DbEngine::Hana),
        "mongodb" | "mongo" => Some(DbEngine::MongoDb),
        "cassandra" | "scylladb" | "scylla" => Some(DbEngine::Cassandra),
        "elasticsearch" | "elastic" | "es" => Some(DbEngine::Elasticsearch),
        "opensearch" => Some(DbEngine::OpenSearch),
        "dynamodb" | "dynamo" => Some(DbEngine::DynamoDb),
        "cosmosdb" | "cosmos" => Some(DbEngine::CosmosDb),
        "firestore" => Some(DbEngine::Firestore),
        "clickhouse" => Some(DbEngine::ClickHouse),
        "exasol" => Some(DbEngine::Exasol),
        "trino" => Some(DbEngine::Trino),
        "athena" => Some(DbEngine::Athena),
        "snowflake" => Some(DbEngine::Snowflake),
        "databricks" => Some(DbEngine::Databricks),
        "bigquery" | "bq" => Some(DbEngine::BigQuery),
        "duckdb" => Some(DbEngine::DuckDb),
        "sqlite" | "sqlite3" => Some(DbEngine::Sqlite),
        _ => None,
    }
}

const CLOUD_KEYS: &[&str] = &[
    "kind",
    "name",
    "bucket",
    "region",
    "endpoint",
    "prefix",
    "account",
    "profile",
    "account_level",
    "anonymous",
    "allow_writes",
    "force_path_style",
    "allow_http",
    "url",
    "host",
    "port",
    "user",
    "auth",
    "key",
    "accept_new_host_key",
    "parallel",
    "dataset",
    "revision",
];

/// A DuckDB or SQLite file has a path and the write switch, nothing else:
/// a server key there would be saved and never read.
const FILE_DB_KEYS: &[&str] = &["kind", "name", "file", "allow_writes"];

const DB_KEYS: &[&str] = &[
    "kind",
    "name",
    "host",
    "port",
    "database",
    "user",
    "allow_writes",
    "query_timeout",
    "sslmode",
    "sslrootcert",
    "hostaddr",
    "srv",
    "authsource",
    "also_show",
    "billing_project",
    "password_over_http",
];

/// Turn the value of `--secret-env`'s variable into a [`CloudSecret`].
///
/// Accepts the JSON form Octa itself stores (for anything exotic), else a
/// per-kind shorthand: `ACCESS_KEY:SECRET_KEY[:TOKEN]` for S3, and for Azure
/// either an account key or a SAS token (recognised by its `sig=` parameter).
pub fn parse_cloud_secret(kind: CloudKind, raw: &str) -> Result<CloudSecret> {
    let raw = raw.trim();
    if raw.is_empty() {
        bail!("the secret environment variable is empty");
    }
    if let Ok(parsed) = serde_json::from_str::<CloudSecret>(raw) {
        return Ok(parsed);
    }
    match kind {
        CloudKind::S3 => {
            let mut parts = raw.splitn(3, ':');
            let access_key_id = parts.next().unwrap_or_default().trim().to_string();
            let secret_access_key = parts
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    anyhow!("S3 secret must be ACCESS_KEY_ID:SECRET_ACCESS_KEY[:TOKEN]")
                })?;
            if access_key_id.is_empty() {
                bail!("S3 secret must be ACCESS_KEY_ID:SECRET_ACCESS_KEY[:TOKEN]");
            }
            Ok(CloudSecret::S3 {
                access_key_id,
                secret_access_key,
                token: parts
                    .next()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            })
        }
        CloudKind::AzureBlob => {
            if raw.contains("sig=") || raw.starts_with('?') {
                Ok(CloudSecret::AzureSas(
                    raw.trim_start_matches('?').to_string(),
                ))
            } else {
                Ok(CloudSecret::AzureKey(raw.to_string()))
            }
        }
        CloudKind::Gcs => bail!(
            "GCS connections use application-default credentials or browser sign-in, not a \
             stored secret. Run `gcloud auth application-default login`, or add the connection \
             without --secret-env."
        ),
        // A Hugging Face access token is stored like a password.
        CloudKind::Sftp | CloudKind::WebDav | CloudKind::HuggingFace => {
            Ok(CloudSecret::Password(raw.to_string()))
        }
    }
}

/// A GCS HMAC key pair from `ACCESS_ID:SECRET`.
pub fn parse_hmac(raw: &str) -> Result<(String, String)> {
    let (id, secret) = raw
        .trim()
        .split_once(':')
        .map(|(a, b)| (a.trim(), b.trim()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .ok_or_else(|| anyhow!("the HMAC keys must be ACCESS_ID:SECRET"))?;
    Ok((id.to_string(), secret.to_string()))
}

/// The secret string named by `--secret-env`, if given.
fn secret_value(secret_env: Option<&str>) -> Result<Option<String>> {
    let Some(var) = secret_env else {
        return Ok(None);
    };
    let value = std::env::var(var).with_context(|| {
        format!("environment variable {var} is not set (named by --secret-env)")
    })?;
    Ok(Some(value))
}

/// `--add-connection SPEC`. Adds or replaces by name and prints what it did.
pub fn add(spec: String, secret_env: Option<String>, hmac_env: Option<String>) -> Result<()> {
    let spec = parse_spec(&spec)?;
    let kind = required(&spec, "kind")?;
    let name = required(&spec, "name")?;
    let secret = secret_value(secret_env.as_deref())?;
    let hmac = match hmac_env.as_deref() {
        None => None,
        Some(var) => Some(parse_hmac(&std::env::var(var).with_context(|| {
            format!("environment variable {var} is not set (named by --hmac-env)")
        })?)?),
    };
    let mut settings = AppSettings::load();

    let target = if let Some(cloud) = cloud_kind(&kind) {
        reject_unknown(&spec, CLOUD_KEYS)?;
        if hmac.is_some() && cloud != CloudKind::Gcs {
            bail!("--hmac-env is for a GCS connection (kind=gcs)");
        }
        let mut note = add_cloud(&mut settings, cloud, &name, &spec, secret.as_deref())?;
        if let Some((access_id, secret)) = &hmac {
            let id = settings
                .cloud_connections
                .iter()
                .find(|c| c.name == name)
                .map(|c| c.id.clone())
                .ok_or_else(|| anyhow!("the connection `{name}` was not saved"))?;
            match octa::ui::settings::cloud_secrets::set_gcs_hmac(
                &id,
                access_id,
                secret,
                &mut settings,
            ) {
                Ok(true) => note.push_str("\nHMAC keys stored in the OS keyring"),
                Ok(false) => note.push_str(
                    "\nHMAC keys stored in settings.toml as plain text (no OS keyring available)",
                ),
                Err(e) => bail!("storing the HMAC keys: {e}"),
            }
        }
        note
    } else if let Some(engine) = db_engine(&kind) {
        if hmac.is_some() {
            bail!("--hmac-env is for a GCS connection (kind=gcs)");
        }
        reject_unknown(
            &spec,
            if engine.is_file() {
                FILE_DB_KEYS
            } else {
                DB_KEYS
            },
        )?;
        add_db(&mut settings, engine, &name, &spec, secret.as_deref())?
    } else {
        bail!(
            "unknown kind `{kind}`. Cloud: s3, azure, gcs, sftp, webdav, hf. Database: postgres, mysql, mssql, \
             oracle, redshift, cockroachdb, yugabytedb, hana, mongodb, cassandra, elasticsearch, \
             opensearch, dynamodb, cosmosdb, firestore, clickhouse, exasol, trino, athena, \
             snowflake, databricks, bigquery, duckdb, sqlite."
        );
    };

    let path = settings.save_result().map_err(|e| anyhow!(e))?;
    eprintln!("{target}\nsaved to {}", path.display());
    Ok(())
}

fn add_cloud(
    settings: &mut AppSettings,
    kind: CloudKind,
    name: &str,
    spec: &BTreeMap<String, String>,
    secret: Option<&str>,
) -> Result<String> {
    let account_level = flag(spec, "account_level", false)?;
    let allow_http = flag(spec, "allow_http", false)?;
    // Same shape the Settings form stores: no slash at either end, one
    // trailing `/` added back. Keys never start with `/`, so a prefix that
    // did (an SFTP user writes `/home/anna`) would never cover a URL.
    let mut prefix = opt(spec, "prefix")
        .map(|p| p.trim_matches('/').to_string())
        .filter(|p| !p.is_empty())
        .map(|p| format!("{p}/"));
    let mut endpoint = opt(spec, "endpoint");
    let mut username = None;
    let mut ssh_auth = None;
    let bucket = match kind {
        CloudKind::Sftp => {
            let host = required(spec, "host")?;
            let port = match opt(spec, "port") {
                Some(p) => p
                    .parse::<u16>()
                    .with_context(|| format!("`port={p}` is not a port number"))?,
                None => 22,
            };
            username = Some(required(spec, "user")?);
            ssh_auth = Some(match opt(spec, "auth").as_deref() {
                None | Some("agent") => octa::ssh::SshAuth::Agent,
                Some("password") => octa::ssh::SshAuth::Password,
                Some("key") => octa::ssh::SshAuth::PrivateKey {
                    path: required(spec, "key")?,
                },
                Some(other) => bail!("`auth={other}` is not one of agent, password, key"),
            });
            octa::cloud::sftp_authority(&host, port)
        }
        CloudKind::HuggingFace => {
            let raw = required(spec, "dataset")?;
            let dataset = octa::cloud::huggingface::parse_dataset(&raw)
                .ok_or_else(|| anyhow!("`dataset={raw}` is not a dataset id like owner/name"))?;
            if flag(spec, "allow_writes", false)? {
                bail!("Hugging Face datasets are read-only in Octa; drop `allow_writes`");
            }
            let (repo, pasted) = octa::cloud::huggingface::split_dataset(&dataset);
            let rev = opt(spec, "revision").unwrap_or(pasted);
            octa::cloud::huggingface::with_revision(&repo, Some(&rev))
        }
        CloudKind::WebDav => {
            let url = required(spec, "url")?;
            let (_, authority, path) = octa::cloud::split_server_url(&url, allow_http)?;
            prefix = (!path.is_empty()).then_some(path);
            endpoint = Some(url);
            username = opt(spec, "user");
            authority
        }
        _ => {
            let bucket = opt(spec, "bucket").unwrap_or_default();
            if bucket.is_empty() && !account_level {
                bail!("`bucket=` is required unless `account_level=true`");
            }
            if kind == CloudKind::AzureBlob && opt(spec, "account").is_none() {
                bail!("Azure needs `account=` (the storage account name)");
            }
            bucket
        }
    };
    // Custom S3-compatible endpoints almost always need path-style addressing;
    // real AWS does not. Same default the Settings form applies.
    let force_path_style = flag(
        spec,
        "force_path_style",
        kind == CloudKind::S3 && endpoint.is_some(),
    )?;

    // Replacing by name keeps the id (and therefore the keyring entry) stable,
    // so re-running a provisioning script is idempotent rather than additive.
    let existing = existing_by_name(&settings.cloud_connections, name, "cloud connection")?;
    // Same id scheme the Settings form uses, so a connection added here and
    // one added in the GUI are indistinguishable afterwards.
    let id = existing
        .map(|i| settings.cloud_connections[i].id.clone())
        .unwrap_or_else(|| format!("cloud-{name}"));

    let conn = CloudConnection {
        id: id.clone(),
        name: name.to_string(),
        kind,
        bucket,
        region: opt(spec, "region"),
        endpoint,
        force_path_style,
        allow_http,
        secret_ref: None,
        account: opt(spec, "account"),
        profile: opt(spec, "profile"),
        anonymous: !kind.is_file_server() && flag(spec, "anonymous", false)?,
        project: None,
        oauth_client_id: None,
        oauth_tenant: None,
        prefix,
        username,
        ssh_auth,
        accept_new_host_key: flag(spec, "accept_new_host_key", false)?,
        account_level,
        allow_writes: flag(spec, "allow_writes", false)?,
        parallel: opt(spec, "parallel")
            .map(|v| {
                v.parse::<usize>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or_else(|| anyhow!("`parallel={v}` takes a whole number from 1 up"))
            })
            .transpose()?,
    };
    let verb = if existing.is_some() {
        "updated"
    } else {
        "added"
    };
    match existing {
        Some(i) => settings.cloud_connections[i] = conn,
        None => settings.cloud_connections.push(conn),
    }

    let mut note = format!("{verb} cloud connection `{name}` (id {id})");
    if let Some(raw) = secret {
        let parsed = parse_cloud_secret(kind, raw)?;
        match octa::ui::settings::cloud_secrets::set_cloud_secret(&id, &parsed, settings) {
            Ok(true) => note.push_str("\nsecret stored in the OS keyring"),
            Ok(false) => note.push_str(
                "\nsecret stored in settings.toml as plain text (no OS keyring available)",
            ),
            Err(e) => bail!("storing the secret: {e}"),
        }
    }
    Ok(note)
}

fn add_db(
    settings: &mut AppSettings,
    engine: DbEngine,
    name: &str,
    spec: &BTreeMap<String, String>,
    secret: Option<&str>,
) -> Result<String> {
    if engine.is_file() {
        if secret.is_some() {
            bail!("a {} file connection takes no secret", engine.label());
        }
        let existing = existing_by_name(&settings.db_connections, name, "database connection")?;
        let id = existing
            .map(|i| settings.db_connections[i].id.clone())
            .unwrap_or_else(DbConnection::fresh_id);
        let conn = DbConnection::file(
            id.clone(),
            name,
            engine,
            &required(spec, "file")?,
            flag(spec, "allow_writes", false)?,
        );
        // Refuse a path that is not there now rather than at first use.
        octa::db::file_db::file_path(&conn)?;
        let verb = if existing.is_some() {
            "updated"
        } else {
            "added"
        };
        match existing {
            Some(i) => settings.db_connections[i] = conn,
            None => settings.db_connections.push(conn),
        }
        return Ok(format!("{verb} database connection `{name}` (id {id})"));
    }
    let port = match opt(spec, "port") {
        Some(p) => p
            .parse::<u16>()
            .with_context(|| format!("`port={p}` is not a port number"))?,
        None => engine.default_port(),
    };
    let mut tls = db_tls(engine, spec)?;
    tls.password_over_http = password_over_http_key(engine, spec)?;
    let (srv, auth_database) = mongo_keys(engine, spec)?;
    let (database, also_show) = bigquery_keys(engine, spec)?;
    let existing = existing_by_name(&settings.db_connections, name, "database connection")?;
    let id = existing
        .map(|i| settings.db_connections[i].id.clone())
        .unwrap_or_else(DbConnection::fresh_id);

    let conn =
        DbConnection {
            id: id.clone(),
            name: name.to_string(),
            engine,
            host: if engine.needs_host() {
                required(spec, "host")?
            } else {
                opt(spec, "host").unwrap_or_default()
            },
            port,
            database,
            username: opt(spec, "user").unwrap_or_default(),
            // Password is the only auth a spec can express: every other method
            // (AWS IAM, Azure AD, key-pair JWT, browser sign-in) needs fields and
            // interactive steps that do not belong in a one-line flag.
            auth: spec_auth(engine),
            allow_writes: flag(spec, "allow_writes", false)?,
            oauth_client_id: None,
            oauth_tenant: None,
            // Same reasoning as `auth`: a jump host needs a host, a user, a key
            // path and possibly a passphrase in the keyring. Configure it in
            // Settings -> Databases; the CLI then uses it like any other surface.
            athena_workgroup: None,
            athena_output_location: None,
            datetimeoffset_as_timestamp: false,
            also_show,
            srv,
            auth_database,
            query_timeout_secs: match opt(spec, "query_timeout") {
                Some(v) => v.parse::<u32>().ok().filter(|n| *n >= 1).with_context(|| {
                    format!("`query_timeout={v}` is not a whole number of seconds")
                })?,
                None => octa::db::DEFAULT_QUERY_TIMEOUT_SECS,
            },
            ssh: None,
            tls,
            tunnel_port: None,
        };
    let verb = if existing.is_some() {
        "updated"
    } else {
        "added"
    };
    match existing {
        Some(i) => settings.db_connections[i] = conn,
        None => settings.db_connections.push(conn),
    }

    let mut note = format!("{verb} database connection `{name}` (id {id})");
    if let Some(raw) = secret {
        match octa::ui::settings::db_secrets::set_db_secret(&id, raw, settings) {
            Ok(true) => note.push_str("\nsecret stored in the OS keyring"),
            Ok(false) => note.push_str(
                "\nsecret stored in settings.toml as plain text (no OS keyring available)",
            ),
            Err(e) => bail!("storing the secret: {e}"),
        }
    }
    Ok(note)
}

/// `sslmode=` / `sslrootcert=` / `hostaddr=`: libpq's key names, and either
/// engine's word for the mode (`verify-full` or `verify_identity`, in any case). Refused
/// for the engines that do not read them, rather than saved and ignored.
fn db_tls(engine: DbEngine, spec: &BTreeMap<String, String>) -> Result<DbTls> {
    let given: Vec<&str> = ["sslmode", "sslrootcert", "hostaddr"]
        .into_iter()
        .filter(|k| spec.contains_key(*k))
        .collect();
    if !tls::applies_to(engine) {
        if !given.is_empty() {
            bail!(
                "{} only applies to postgres, redshift, cockroachdb, yugabytedb, mysql, \
                 hana, mongodb and cassandra connections",
                given.join(", ")
            );
        }
        return Ok(DbTls::default());
    }
    let mode = match opt(spec, "sslmode") {
        Some(v) => TlsMode::parse(&v)
            .filter(|m| TlsMode::offered(engine).contains(m))
            .with_context(|| {
                let words: Vec<&str> = TlsMode::offered(engine)
                    .iter()
                    .map(|m| m.label(engine))
                    .collect();
                format!(
                    "`sslmode={v}` is not an SSL mode for {}; use one of {}",
                    engine.label(),
                    words.join(", ")
                )
            })?,
        None => TlsMode::default(),
    };
    let connect_via = opt(spec, "hostaddr");
    if let Some(v) = &connect_via {
        v.parse::<std::net::IpAddr>()
            .with_context(|| format!("`hostaddr={v}` is not an IP address (such as 127.0.0.1)"))?;
    }
    Ok(DbTls {
        mode,
        ca_file: opt(spec, "sslrootcert"),
        connect_via,
        password_over_http: false,
    })
}

/// The sign-in a one-line spec can give: a password, or for the Google
/// engines, which take none, Application Default Credentials. A BigQuery or
/// Firestore connection saved with Password could never connect.
fn spec_auth(engine: DbEngine) -> DbAuth {
    let offers = engine.supported_auth();
    if !offers.contains(&DbAuthKind::Password) && offers.contains(&DbAuthKind::GcpAdc) {
        DbAuth::GcpAdc
    } else {
        DbAuth::Password
    }
}

/// `password_over_http=` (send the password or API key over plain http:// to
/// another computer). Elasticsearch, OpenSearch and ClickHouse only, refused
/// elsewhere.
fn password_over_http_key(engine: DbEngine, spec: &BTreeMap<String, String>) -> Result<bool> {
    if !tls::guards_secret_over_http(engine) && spec.contains_key("password_over_http") {
        bail!(
            "password_over_http only applies to elasticsearch, opensearch and clickhouse \
             connections"
        );
    }
    flag(spec, "password_over_http", false)
}

/// `database=` and BigQuery's `also_show=` (more projects for the tree,
/// several separated by `;`). `billing_project=`, the key before 0.23.2, is
/// still read and turned into today's shape, as a saved connection is
/// ([`settle_billing_project`]). Both BigQuery only, refused elsewhere like
/// the MongoDB keys.
fn bigquery_keys(
    engine: DbEngine,
    spec: &BTreeMap<String, String>,
) -> Result<(String, Vec<String>)> {
    let database = opt(spec, "database").unwrap_or_default();
    if engine != DbEngine::BigQuery {
        for key in ["also_show", "billing_project"] {
            if spec.contains_key(key) {
                bail!("{key} only applies to bigquery connections");
            }
        }
        return Ok((database, Vec::new()));
    }
    let also_show = split_projects(&opt(spec, "also_show").unwrap_or_default());
    let billing = opt(spec, "billing_project").unwrap_or_default();
    Ok(settle_billing_project(&database, &billing, &also_show))
}

/// `srv=` (the Atlas `mongodb+srv` seed list) and `authsource=` (MongoDB's own
/// name for the auth database). MongoDB only; refused elsewhere rather than
/// saved and ignored.
fn mongo_keys(engine: DbEngine, spec: &BTreeMap<String, String>) -> Result<(bool, Option<String>)> {
    if engine != DbEngine::MongoDb {
        let given: Vec<&str> = ["srv", "authsource"]
            .into_iter()
            .filter(|k| spec.contains_key(*k))
            .collect();
        if !given.is_empty() {
            bail!("{} only applies to mongodb connections", given.join(", "));
        }
        return Ok((false, None));
    }
    Ok((flag(spec, "srv", false)?, opt(spec, "authsource")))
}

/// Index of the saved entry named `name` (ignoring case), if any. Two entries
/// sharing the name (an old settings file) are refused, never resolved by order.
fn existing_by_name<T: SavedEntry>(items: &[T], name: &str, what: &str) -> Result<Option<usize>> {
    let hits: Vec<usize> = (0..items.len())
        .filter(|&i| {
            items[i]
                .entry_name()
                .trim()
                .eq_ignore_ascii_case(name.trim())
        })
        .collect();
    if hits.len() > 1 {
        let found: Vec<&T> = hits.iter().map(|&i| &items[i]).collect();
        bail!("{}", describe_ambiguous(what, name, &found));
    }
    Ok(hits.first().copied())
}

/// Ids a `--remove-connection` key selects: (cloud, database). Refuses a
/// shared name in either list before anything is removed.
fn removal_targets(settings: &AppSettings, key: &str) -> Result<(Option<String>, Option<String>)> {
    fn pick<T: SavedEntry>(r: Named<'_, T>, what: &str, key: &str) -> Result<Option<String>> {
        Ok(match r {
            Named::Found(c) => Some(c.entry_id().to_string()),
            Named::Missing => None,
            Named::Ambiguous(f) => bail!("{}", describe_ambiguous(what, key, &f)),
        })
    }
    let cloud = pick(
        find_named(&settings.cloud_connections, key),
        "cloud connection",
        key,
    )?;
    let db = pick(
        find_named(&settings.db_connections, key),
        "database connection",
        key,
    )?;
    Ok((cloud, db))
}

/// `--remove-connection NAME` (or id). Removes from both lists and drops the
/// stored secret, so nothing is orphaned in the keyring.
pub fn remove(name_or_id: String) -> Result<()> {
    let mut settings = AppSettings::load();
    let mut removed = Vec::new();
    let (cloud_id, db_id) = removal_targets(&settings, &name_or_id)?;

    if let Some(id) = cloud_id
        && let Some(i) = settings.cloud_connections.iter().position(|c| c.id == id)
    {
        let c = settings.cloud_connections.remove(i);
        octa::ui::settings::cloud_secrets::delete_cloud_secret(&c.id, &mut settings);
        removed.push(format!("cloud connection `{}` (id {})", c.name, c.id));
    }
    if let Some(id) = db_id
        && let Some(i) = settings.db_connections.iter().position(|c| c.id == id)
    {
        let c = settings.db_connections.remove(i);
        octa::ui::settings::db_secrets::delete_db_secret(&c.id, &mut settings);
        removed.push(format!("database connection `{}` (id {})", c.name, c.id));
    }
    if removed.is_empty() {
        bail!("no saved connection called `{name_or_id}` (try --list-connections)");
    }
    let path = settings.save_result().map_err(|e| anyhow!(e))?;
    eprintln!(
        "removed {}\nsaved to {}",
        removed.join(", "),
        path.display()
    );
    Ok(())
}

#[cfg(test)]
#[path = "connections_tests.rs"]
mod tests;
