//! Static credentials, the auth-error type, and per-cloud "how to sign in"
//! hint text. The full credential chain (profiles, cached SSO tokens, managed
//! identity) arrives in a later plan; this plan covers static keys and the
//! `AWS_*` environment.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::auth::oauth_browser::{CachedToken, OAuthBrowserConfig, token_still_valid, unix_now};
use crate::platform::tool_command;

use super::{CloudConnection, CloudKind};

/// Process-global cache of cloud browser access tokens, keyed by connection id.
/// Session-only (MVP: not persisted). ponytail: one global lock is fine here.
fn cloud_token_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedToken>>
{
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CachedToken>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Store a browser access token for a cloud connection (GUI sign-in flow).
pub fn cache_cloud_browser_token(conn_id: &str, token: CachedToken) {
    if let Ok(mut c) = cloud_token_cache().lock() {
        c.insert(conn_id.to_string(), token);
    }
}

/// A still-valid cached browser token for the cloud connection, if any.
pub fn cached_cloud_browser_token(conn_id: &str) -> Option<CachedToken> {
    let c = cloud_token_cache().lock().ok()?;
    c.get(conn_id)
        .filter(|t| token_still_valid(t, unix_now()))
        .cloned()
}

/// Whether a valid browser token is cached for the connection.
pub fn has_cloud_browser_token(conn_id: &str) -> bool {
    cached_cloud_browser_token(conn_id).is_some()
}

/// Build the browser sign-in config for a cloud connection, or None when no
/// client id is configured or the kind has no browser flow (S3/AWS). Azure is a
/// public client (no secret, PKCE); Google needs the client secret in the
/// exchange.
pub fn cloud_browser_oauth_config(
    conn: &CloudConnection,
    client_secret: Option<&str>,
) -> Option<OAuthBrowserConfig> {
    let client_id = conn
        .oauth_client_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())?;
    match conn.kind {
        CloudKind::AzureBlob => {
            let tenant = conn
                .oauth_tenant
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("organizations");
            let base = format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0");
            Some(OAuthBrowserConfig {
                authorize_url: format!("{base}/authorize"),
                token_url: format!("{base}/token"),
                client_id: client_id.to_string(),
                client_secret: None,
                scope: "https://storage.azure.com/.default".into(),
                extra_auth_params: vec![],
            })
        }
        CloudKind::Gcs => Some(OAuthBrowserConfig {
            authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            client_id: client_id.to_string(),
            client_secret: client_secret.map(str::to_string),
            scope: "https://www.googleapis.com/auth/cloud-platform".into(),
            extra_auth_params: vec![],
        }),
        // AWS is out of scope for browser OAuth; file servers sign in with
        // their own password, key or agent.
        // Hugging Face takes a token, no sign-in.
        CloudKind::S3 | CloudKind::Sftp | CloudKind::WebDav | CloudKind::HuggingFace => None,
    }
}

/// Static access credentials for an S3 / S3-compatible provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticKeys {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub token: Option<String>,
}

/// Resolve S3 static keys from the standard `AWS_*` environment variables.
pub fn s3_keys_from_env() -> Option<StaticKeys> {
    s3_keys_from(|k| std::env::var(k).ok())
}

/// Testable core: resolve keys from an arbitrary getter.
fn s3_keys_from(get: impl Fn(&str) -> Option<String>) -> Option<StaticKeys> {
    let access_key_id = get("AWS_ACCESS_KEY_ID")?;
    let secret_access_key = get("AWS_SECRET_ACCESS_KEY")?;
    Some(StaticKeys {
        access_key_id,
        secret_access_key,
        token: get("AWS_SESSION_TOKEN"),
    })
}

/// An authentication failure for a cloud, carrying an actionable hint.
#[derive(Debug, Clone)]
pub struct CloudAuthError {
    pub kind: CloudKind,
    pub hint: String,
}

impl fmt::Display for CloudAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not authenticated for {:?}: {}", self.kind, self.hint)
    }
}

impl std::error::Error for CloudAuthError {}

/// The "how to authenticate" hint for a cloud, naming the official CLI command
/// that performs the browser SSO flow.
pub fn auth_hint(kind: CloudKind) -> &'static str {
    match kind {
        CloudKind::S3 => {
            "set AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY, or run: aws sso login --profile <profile>"
        }
        CloudKind::AzureBlob => "run: az login (or set an account key / SAS token in Settings)",
        CloudKind::Gcs => {
            "run: gcloud auth application-default login (or set a service-account JSON path in Settings)"
        }
        CloudKind::Sftp => {
            "check the user name, sign-in method and host key in Settings > Cloud storage (an unknown server needs \"Accept a new host key\" or one ssh login first)"
        }
        CloudKind::WebDav => {
            "check the server address, user name and app password in Settings > Cloud storage"
        }
        CloudKind::HuggingFace => {
            "a private or gated dataset needs a token in Settings > Cloud storage, or set HF_TOKEN"
        }
    }
}

/// The gcloud Application Default Credentials file inside a gcloud config dir.
/// Pure so it can be tested against a temp dir.
pub fn gcs_adc_path_in(gcloud_config_dir: &Path) -> Option<PathBuf> {
    let p = gcloud_config_dir.join("application_default_credentials.json");
    p.exists().then_some(p)
}

/// The user ADC file written by `gcloud auth application-default login`, if it
/// exists. Looks under `$CLOUDSDK_CONFIG` else the platform gcloud config dir.
pub fn gcs_adc_path() -> Option<PathBuf> {
    let dir = if let Ok(c) = std::env::var("CLOUDSDK_CONFIG") {
        PathBuf::from(c)
    } else {
        dirs_gcloud_config_dir()?
    };
    gcs_adc_path_in(&dir)
}

/// Platform gcloud config dir: `%APPDATA%\gcloud` on Windows, else
/// `~/.config/gcloud`.
fn dirs_gcloud_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("gcloud"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("gcloud"))
    }
}

/// How to authenticate to Azure Blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AzureCreds {
    /// Use the `az login` CLI token (default).
    Cli,
    /// Storage account access key.
    AccessKey(String),
    /// Shared Access Signature token, e.g. `sv=...&sig=...`.
    Sas(String),
    /// OAuth bearer access token from native browser sign-in.
    BearerToken(String),
}

/// Split a SAS token query string into `(key, value)` pairs for
/// object_store's `with_sas_authorization`.
pub fn parse_sas(token: &str) -> Vec<(String, String)> {
    token
        .trim_start_matches('?')
        .split('&')
        .filter(|s| !s.is_empty())
        .filter_map(|pair| {
            pair.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect()
}

/// Parse the JSON `aws configure export-credentials --format process` prints:
/// `{"Version":1,"AccessKeyId":..,"SecretAccessKey":..,"SessionToken":..}`.
pub fn parse_export_credentials_json(json: &str) -> anyhow::Result<StaticKeys> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let access_key_id = v["AccessKeyId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("export-credentials JSON missing AccessKeyId"))?
        .to_string();
    let secret_access_key = v["SecretAccessKey"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("export-credentials JSON missing SecretAccessKey"))?
        .to_string();
    let token = v["SessionToken"].as_str().map(|s| s.to_string());
    Ok(StaticKeys {
        access_key_id,
        secret_access_key,
        token,
    })
}

/// What a cloud's own CLI handed out, kept while it is good for. Every listing
/// and download builds its provider afresh, and the CLI takes a second or more
/// to answer, so without this each click waited for it.
struct CliLogins<T>(Mutex<BTreeMap<String, (T, u64)>>);

static AZ_LOGIN: CliLogins<String> = CliLogins(Mutex::new(BTreeMap::new()));
static AWS_PROFILES: CliLogins<StaticKeys> = CliLogins(Mutex::new(BTreeMap::new()));

impl<T: Clone> CliLogins<T> {
    /// The login kept as `name`, else what `ask` returns: it and the unix time
    /// to stop using it.
    ///
    /// ponytail: the lock is held while the CLI runs, so parallel downloads
    /// ask once between them; two AWS profiles wait for each other too.
    fn get_or_ask(
        &self,
        name: &str,
        now: u64,
        ask: impl FnOnce() -> anyhow::Result<(T, u64)>,
    ) -> anyhow::Result<T> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((login, until)) = kept.get(name)
            && now < *until
        {
            return Ok(login.clone());
        }
        let (login, until) = ask()?;
        kept.insert(name.to_string(), (login.clone(), until));
        Ok(login)
    }

    fn forget(&self) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.clear();
    }
}

/// Ask the cloud CLIs again next time: the user signed in, or may have
/// changed account in a terminal.
pub fn forget_cli_logins() {
    AZ_LOGIN.forget();
    AWS_PROFILES.forget();
}

/// The `az login` token for Azure storage.
pub(crate) fn az_storage_token() -> anyhow::Result<String> {
    AZ_LOGIN.get_or_ask("", unix_now(), || {
        let args = ["account", "get-access-token", "--output", "json", "--scope"];
        let out = tool_command("az")
            .args(args)
            .arg("https://storage.azure.com/.default")
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => anyhow::anyhow!(
                    "The Azure CLI (az) is not installed or not on your PATH.\n\nInstall it \
with:\n    {}\n\nThen {}",
                    crate::db::auth::cli_install_command("az"),
                    auth_hint(CloudKind::AzureBlob)
                ),
                _ => anyhow::anyhow!("running `az account get-access-token`: {e}"),
            })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            anyhow::bail!("az account get-access-token failed: {}", stderr.trim());
        }
        parse_az_token(&String::from_utf8_lossy(&out.stdout))
    })
}

/// The token `az account get-access-token` prints and when to stop using it:
/// five minutes before it ends, which is when `az` mints a new one.
fn parse_az_token(json: &str) -> anyhow::Result<(String, u64)> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let token = v["accessToken"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("az account get-access-token printed no accessToken"))?;
    // `expires_on` came with az 2.54; older ones print local time alone.
    let local = || {
        let text = v["expiresOn"].as_str()?;
        let at = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").ok()?;
        let at = at.and_local_timezone(chrono::Local).earliest()?;
        u64::try_from(at.timestamp()).ok()
    };
    let expires = v["expires_on"].as_u64().or_else(local).unwrap_or(0);
    Ok((token.to_string(), expires.saturating_sub(5 * 60)))
}

/// When to stop using the keys in `aws configure export-credentials` output.
/// The CLI renews a session's keys in their last 15 minutes. Keys that never
/// end are asked for again after 10, in case the profile was edited.
fn aws_keys_until(json: &str, now: u64) -> u64 {
    let expires = serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(v["Expiration"].as_str()?).ok())
        .and_then(|t| u64::try_from(t.timestamp()).ok());
    expires.map_or(now + 10 * 60, |e| e.saturating_sub(15 * 60))
}

/// Resolve AWS credentials for a profile by shelling out to the AWS CLI. This
/// reads the SSO/profile cache populated by `aws sso login`; it is
/// non-interactive (errors if not logged in, never opens a browser).
pub fn aws_export_credentials(profile: &str) -> anyhow::Result<StaticKeys> {
    let now = unix_now();
    AWS_PROFILES.get_or_ask(profile, now, || {
        let json = run_aws_export_credentials(profile)?;
        let until = aws_keys_until(&json, now);
        Ok((parse_export_credentials_json(&json)?, until))
    })
}

fn run_aws_export_credentials(profile: &str) -> anyhow::Result<String> {
    let out = tool_command("aws")
        .args([
            "configure",
            "export-credentials",
            "--profile",
            profile,
            "--format",
            "process",
        ])
        .output()
        .map_err(|e| anyhow::anyhow!("running `aws configure export-credentials`: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("aws export-credentials failed: {}", stderr.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Resolve static S3 keys for a connection: a named profile goes through the
/// AWS CLI (SSO-aware); otherwise the `AWS_*` environment.
pub fn resolve_s3_keys(conn: &super::CloudConnection) -> Option<StaticKeys> {
    if let Some(profile) = &conn.profile {
        return aws_export_credentials(profile).ok();
    }
    s3_keys_from_env()
}

/// Why an S3 connection that names an AWS profile cannot get credentials, when
/// the reason is that the AWS CLI is not there to ask. `None` when there is no
/// such problem.
///
/// Narrow on purpose: a profile whose sign-in has merely expired, or a machine
/// with keys in the environment, keeps going as before and fails (or works)
/// further down. Only the case with no way forward is named here, because
/// without this the missing program surfaced as an anonymous-access error from
/// the first request, which says nothing about a program.
pub fn missing_cli_for_profile(
    profile: Option<&str>,
    has_env_keys: bool,
    cli_found: bool,
) -> Option<String> {
    let profile = profile.map(str::trim).filter(|p| !p.is_empty())?;
    if has_env_keys || cli_found {
        return None;
    }
    Some(format!(
        "The AWS CLI (aws) is not installed or not on your PATH. This connection uses the AWS \
profile '{profile}', and Octa reads a profile through that program.\n\nInstall it with:\n    \
{}\n\nThen run: aws sso login --profile {profile}\n\nOr save an access key and secret in the \
connection instead, which needs no command-line tool.",
        crate::db::auth::cli_install_command("aws")
    ))
}

#[cfg(test)]
#[path = "credentials_tests.rs"]
mod tests;
