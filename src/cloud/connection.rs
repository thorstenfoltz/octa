//! A saved (or ephemeral) cloud connection: the non-secret config needed to
//! build a provider. Secrets (static keys) are passed separately at build
//! time so this struct can be persisted in settings without holding secrets.

use serde::{Deserialize, Serialize};

use super::CloudKind;

/// Connection config for one cloud target. For S3 an empty `endpoint` means
/// real AWS; a set `endpoint` means an S3-compatible provider (IONOS, MinIO,
/// Cloudflare R2, ...), which uses path-style requests and static keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudConnection {
    /// Stable id used to reference this connection (and its keyring secret).
    pub id: String,
    /// Human-readable name shown in the UI.
    pub name: String,
    pub kind: CloudKind,
    /// S3 bucket / Azure container / GCS bucket.
    pub bucket: String,
    /// S3 region (real AWS). Optional for S3-compatible endpoints.
    #[serde(default)]
    pub region: Option<String>,
    /// S3-compatible endpoint URL. Empty/None = real AWS.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Force path-style addressing (`https://host/bucket/key`). Defaults true
    /// for custom endpoints, which most S3-compatibles require.
    #[serde(default)]
    pub force_path_style: bool,
    /// Allow plain HTTP (non-TLS) endpoints, e.g. a local MinIO.
    #[serde(default)]
    pub allow_http: bool,
    /// Keyring reference for this connection's static key, if any.
    #[serde(default)]
    pub secret_ref: Option<String>,
    /// Azure storage account name (the container is `bucket`). For GCS this
    /// doubles as the optional gcloud identity (`--account` email) to list
    /// buckets as, when you have several logged-in accounts. Unused for S3.
    #[serde(default)]
    pub account: Option<String>,
    /// AWS named profile to resolve via the CLI (real AWS SSO). None = ambient.
    #[serde(default)]
    pub profile: Option<String>,
    /// Public / anonymous access: skip request signing entirely so a
    /// read-only public bucket/container works without any credentials (and
    /// without redirecting to a sign-in). When set, no secret or sign-in is
    /// needed or used.
    #[serde(default)]
    pub anonymous: bool,
    /// Confine this connection to a key prefix inside `bucket` (e.g.
    /// `team-a/`). None = whole bucket. Stored with a trailing `/`.
    #[serde(default)]
    pub prefix: Option<String>,
    /// Account-level: browse every bucket/container in the account rather than
    /// a single `bucket`. When true, `bucket` may be empty.
    #[serde(default)]
    pub account_level: bool,
    /// GCS project id to scope account-level bucket listing to (buckets in GCP
    /// belong to a project; `gcloud storage buckets list` only sees the active
    /// project otherwise). None = the gcloud active project. Ignored elsewhere.
    #[serde(default)]
    pub project: Option<String>,
    /// Write permission for this connection: save-back, upload, and the
    /// copy / move / delete operations. The **only** switch governing cloud
    /// writes; there is deliberately no global one on top of it. Default
    /// false, so every connection is read-only until the user opts it in
    /// (existing saved connections need the tick after upgrading).
    #[serde(default)]
    pub allow_writes: bool,
    /// BYO OAuth client id for native browser sign-in (Azure Blob / GCS
    /// fallback when the vendor CLI is unavailable). None = not configured.
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// Azure tenant for the browser endpoints (Azure only). None = "organizations".
    #[serde(default)]
    pub oauth_tenant: Option<String>,
    /// The account on an SFTP or WebDAV server. Unused for object stores.
    #[serde(default)]
    pub username: Option<String>,
    /// How an SFTP connection signs in (agent, key file, password). The
    /// password or key passphrase lives in the keyring like every other
    /// cloud secret. `None` = agent.
    #[serde(default)]
    pub ssh_auth: Option<crate::ssh::SshAuth>,
    /// Accept and remember an SFTP server's key the first time it is seen
    /// (OpenSSH's `accept-new`). A changed key is refused regardless.
    #[serde(default)]
    pub accept_new_host_key: bool,
    /// How many objects this connection works on at once in a job of many
    /// (union, folder copy / move / delete, folder comparison). `None` = the
    /// Settings number (Performance > Parallel cloud connections). An SFTP
    /// server that allows few sessions wants fewer than a bucket.
    #[serde(default)]
    pub parallel: Option<usize>,
}

impl CloudConnection {
    /// The store this connection reaches: two connections with the same name
    /// address the same objects, so a copy between them runs on the server.
    /// Endpoint, account, user and bucket all take part, since two storage
    /// accounts (or AWS and a MinIO) can hold a bucket of the same name.
    /// Credentials do not: they decide who may, not where.
    pub fn store_name(&self) -> String {
        let s = |o: &Option<String>| o.as_deref().unwrap_or("").trim().to_string();
        // One place written two ways: a slash at the end, capitals, or AWS's
        // own address spelled out instead of left empty.
        let mut endpoint = s(&self.endpoint).trim_end_matches('/').to_lowercase();
        if self.kind == CloudKind::S3 && endpoint.ends_with(".amazonaws.com") {
            endpoint.clear();
        }
        format!(
            "{:?}|{}|{}|{}|{}",
            self.kind,
            endpoint,
            s(&self.account),
            s(&self.username),
            self.bucket.trim()
        )
    }

    /// This connection's [`Self::parallel`], else `default` (the Settings
    /// number); never below 1, so a hand-edited 0 cannot stall a job.
    pub fn parallel_or(&self, default: usize) -> usize {
        self.parallel.unwrap_or(default).max(1)
    }

    /// Build an ephemeral S3 connection from a bucket name (used when a CLI
    /// URL names a bucket with no saved connection). Real AWS, path-style off,
    /// credentials resolved from the ambient chain at build time.
    pub fn ephemeral_s3(bucket: impl Into<String>) -> Self {
        let bucket = bucket.into();
        Self {
            id: format!("ephemeral-s3-{bucket}"),
            name: bucket.clone(),
            kind: CloudKind::S3,
            bucket,
            ..Default::default()
        }
    }

    /// Ephemeral Azure connection: needs both the storage `account` and the
    /// `container` (a bare `az://container/...` URL alone cannot name the
    /// account, so callers supply it from env or a saved connection).
    pub fn ephemeral_azure(account: impl Into<String>, container: impl Into<String>) -> Self {
        let account = account.into();
        let container = container.into();
        Self {
            id: format!("ephemeral-az-{account}-{container}"),
            name: format!("{account}/{container}"),
            kind: CloudKind::AzureBlob,
            bucket: container,
            account: Some(account),
            ..Default::default()
        }
    }

    /// Ephemeral GCS connection from a bucket name.
    pub fn ephemeral_gcs(bucket: impl Into<String>) -> Self {
        let bucket = bucket.into();
        Self {
            id: format!("ephemeral-gs-{bucket}"),
            name: bucket.clone(),
            kind: CloudKind::Gcs,
            bucket,
            ..Default::default()
        }
    }

    /// Ephemeral SFTP connection for an `sftp://` URL no saved connection
    /// covers: the SSH agent, the URL's user (else the OS user), strict
    /// host-key checking.
    pub fn ephemeral_sftp(authority: impl Into<String>, user: Option<String>) -> Self {
        let authority = authority.into();
        let user = user.or_else(|| {
            std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .ok()
        });
        Self {
            id: format!("ephemeral-sftp-{authority}"),
            name: authority.clone(),
            kind: CloudKind::Sftp,
            bucket: authority,
            username: user,
            ssh_auth: Some(crate::ssh::SshAuth::Agent),
            ..Default::default()
        }
    }

    /// Ephemeral connection for an `hf://datasets/` address no saved
    /// connection covers: the Hub, anonymous unless `HF_TOKEN` is set.
    pub fn ephemeral_huggingface(dataset: impl Into<String>) -> Self {
        let dataset = dataset.into();
        Self {
            id: format!("ephemeral-hf-{dataset}"),
            name: dataset.clone(),
            kind: CloudKind::HuggingFace,
            bucket: dataset,
            ..Default::default()
        }
    }

    /// Host and port of an SFTP connection, read from `bucket`.
    pub fn sftp_host_port(&self) -> (String, u16) {
        crate::cloud::split_host_port(&self.bucket, 22)
    }

    /// How closely this connection names an address it covers: a bucket
    /// connection over an account-level one, then the longer prefix.
    fn specificity(&self) -> (bool, usize) {
        let prefix = self
            .prefix
            .as_deref()
            .map_or(0, |p| p.trim_end_matches('/').len());
        (!self.account_level, prefix)
    }

    /// Does this connection cover the given parsed URL (kind + bucket + prefix)?
    pub fn covers(&self, loc: &crate::cloud::CloudLocation) -> bool {
        if self.kind != loc.kind {
            return false;
        }
        if self.kind == CloudKind::Sftp
            && let Some(user) = &loc.user
            && self.username.as_deref() != Some(user.as_str())
        {
            return false;
        }
        if self.account_level {
            return true;
        }
        if self.bucket != loc.bucket {
            return false;
        }
        match &self.prefix {
            None => true,
            Some(p) => {
                let p = p.trim_end_matches('/');
                loc.key == p || loc.key.starts_with(&format!("{p}/"))
            }
        }
    }
}

/// The saved connection that handles `loc`: of those that cover it, the most
/// specific. Two or more equally specific ones are refused (`Err` holds
/// them): the user can reorder the list, so the order must never decide
/// which credentials, consent and write setting apply.
pub fn covering<'a>(
    conns: &'a [CloudConnection],
    loc: &crate::cloud::CloudLocation,
) -> Result<Option<&'a CloudConnection>, Vec<&'a CloudConnection>> {
    let covering: Vec<&CloudConnection> = conns.iter().filter(|c| c.covers(loc)).collect();
    let Some(best) = covering.iter().map(|c| c.specificity()).max() else {
        return Ok(None);
    };
    let mut top: Vec<&CloudConnection> = covering
        .into_iter()
        .filter(|c| c.specificity() == best)
        .collect();
    if top.len() == 1 {
        Ok(top.pop())
    } else {
        Err(top)
    }
}

/// The message for a [`covering`] tie, in the user's language.
pub fn covering_tie_message(url: &str, tied: &[&CloudConnection]) -> String {
    let names: Vec<&str> = tied.iter().map(|c| c.name.as_str()).collect();
    crate::i18n::t("cloud.covering_tie")
        .replace("{names}", &names.join(", "))
        .replace("{url}", url)
}

#[cfg(test)]
#[path = "connection_tests.rs"]
mod tests;

/// The connection and bucket-relative key to read `key` through. On an
/// account-level connection keys start with their bucket (`bucket/sub/key`),
/// so this binds a copy of the connection to that bucket; any other
/// connection is passed through.
pub fn bind_bucket(conn: &CloudConnection, key: &str) -> (CloudConnection, String) {
    if conn.account_level {
        let (bucket, sub) = key.split_once('/').unwrap_or((key, ""));
        let mut c = conn.clone();
        c.bucket = bucket.to_string();
        c.account_level = false;
        (c, sub.to_string())
    } else {
        (conn.clone(), key.to_string())
    }
}
