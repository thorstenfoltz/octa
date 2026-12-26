//! Earlier versions of a cloud object: the copies a bucket keeps when
//! versioning is on (S3 versions, Azure blob versions, Google Cloud
//! generations).
//!
//! `object_store` can read one stored version (`GetOptions::version`) but has
//! no call that lists them, so the listing is one request per provider here,
//! signed with the credentials the store itself resolved (`credentials()`),
//! so it reaches exactly what the store reaches. An Azure account key is kept
//! private inside `object_store`, so a connection with one is signed with
//! SharedKey here from the key the builder was given.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use base64::Engine;
use chrono::{DateTime, Utc};
use object_store::aws::{AmazonS3, AmazonS3Builder, AmazonS3ConfigKey};
use object_store::azure::{AzureConfigKey, AzureCredential, MicrosoftAzure, MicrosoftAzureBuilder};
use object_store::gcp::GoogleCloudStorage;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::{CloudProvider, runtime};
use crate::formats::xml_reader::{XmlElement, parse_tree};

/// One stored version of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectVersion {
    /// The provider's id for it: S3 `VersionId`, Azure `VersionId`, Google
    /// Cloud `generation`.
    pub id: String,
    pub modified: Option<DateTime<Utc>>,
    pub size: Option<u64>,
    /// The version a plain read returns today.
    pub is_latest: bool,
}

/// Said when a store keeps no versions at all (SFTP, WebDAV, Hugging Face).
pub const NO_VERSIONS: &str = "This storage keeps no earlier versions of a file.";

/// Write version `id` of `key` in `src` as `to` in `dst`, returning its
/// size. A folder `to` (empty or ending in `/`) gets the file's own name.
/// The same store and key restores it: a versioned bucket keeps what the
/// file held until now as a version of its own, so nothing is lost.
pub fn copy_version(
    src: &dyn CloudProvider,
    key: &str,
    id: &str,
    dst: &dyn CloudProvider,
    to: &str,
) -> Result<u64> {
    if key.is_empty() || key.ends_with('/') {
        bail!("{key:?} is a folder; a version belongs to one file");
    }
    let to = if to.is_empty() || to.ends_with('/') {
        format!("{to}{}", key.rsplit('/').next().unwrap_or(key))
    } else {
        to.to_string()
    };
    let bytes = src.get_version(key, id)?;
    let n = bytes.len() as u64;
    dst.put(&to, bytes)?;
    Ok(n)
}

/// What a version listing needs besides the store: where the bucket lives
/// and, for Azure, the account key when there is one. `store` is `None` on a
/// public (unsigned) connection, which lists without signing.
pub(crate) enum Versioning {
    S3 {
        store: Option<Arc<AmazonS3>>,
        /// `https://bucket.s3.region.amazonaws.com` or the custom endpoint,
        /// with the bucket in the path when addressed path-style.
        base: String,
        region: String,
        /// For a copy over 5 GiB ([`super::s3_copy`]), whose source header
        /// names the bucket.
        bucket: String,
    },
    Azure {
        store: Option<Arc<MicrosoftAzure>>,
        /// `https://account.blob.core.windows.net/container`, or the
        /// emulator's `http://host:port/account/container`.
        base: String,
        account: String,
        key: Option<String>,
    },
    Gcs {
        store: Option<Arc<GoogleCloudStorage>>,
        bucket: String,
    },
}

/// The bucket's address and region the way `object_store` works them out
/// from the same builder, so the listing reaches the bucket the store does.
pub(crate) fn s3_target(b: &AmazonS3Builder) -> (String, String) {
    let get = |k| b.get_config_value(&k).filter(|v: &String| !v.is_empty());
    let region = get(AmazonS3ConfigKey::Region).unwrap_or_else(|| "us-east-1".into());
    let bucket = get(AmazonS3ConfigKey::Bucket).unwrap_or_default();
    let endpoint = get(AmazonS3ConfigKey::S3Endpoint).or_else(|| get(AmazonS3ConfigKey::Endpoint));
    let virtual_hosted =
        get(AmazonS3ConfigKey::VirtualHostedStyleRequest).as_deref() == Some("true");
    let base = s3_base(endpoint.as_deref(), virtual_hosted, &bucket, &region);
    (base, region)
}

/// `object_store`'s own rule: a virtual-hosted endpoint already names the
/// bucket, a path-style one gets it appended.
pub(crate) fn s3_base(
    endpoint: Option<&str>,
    virtual_hosted: bool,
    bucket: &str,
    region: &str,
) -> String {
    match (endpoint, virtual_hosted) {
        (Some(e), true) => e.trim_end_matches('/').to_string(),
        (Some(e), false) => format!("{}/{bucket}", e.trim_end_matches('/')),
        (None, true) => format!("https://{bucket}.s3.{region}.amazonaws.com"),
        (None, false) => format!("https://s3.{region}.amazonaws.com/{bucket}"),
    }
}

/// Azurite's well-known account key, public in Microsoft's documentation.
const EMULATOR_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

/// The container's address, the account and the account key (when the
/// builder was given one, or the emulator's own), worked out as
/// `object_store` does.
pub(crate) fn azure_target(b: &MicrosoftAzureBuilder) -> (String, String, Option<String>) {
    let get = |k| b.get_config_value(&k).filter(|v: &String| !v.is_empty());
    let container = get(AzureConfigKey::ContainerName).unwrap_or_default();
    let key = get(AzureConfigKey::AccessKey);
    if get(AzureConfigKey::UseEmulator).as_deref() == Some("true") {
        let account = get(AzureConfigKey::AccountName).unwrap_or_else(|| "devstoreaccount1".into());
        let url = std::env::var("AZURITE_BLOB_STORAGE_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:10000".into());
        let signed_otherwise =
            get(AzureConfigKey::Token).is_some() || get(AzureConfigKey::SasKey).is_some();
        let key = key.or_else(|| (!signed_otherwise).then(|| EMULATOR_KEY.to_string()));
        let base = format!("{}/{account}/{container}", url.trim_end_matches('/'));
        return (base, account, key);
    }
    let account = get(AzureConfigKey::AccountName).unwrap_or_default();
    let account_url = get(AzureConfigKey::Endpoint)
        .unwrap_or_else(|| format!("https://{account}.blob.core.windows.net"));
    let base = format!("{}/{container}", account_url.trim_end_matches('/'));
    (base, account, key)
}

/// Newest first, so the dialog lists today's copy at the top.
fn newest_first(mut v: Vec<ObjectVersion>) -> Vec<ObjectVersion> {
    v.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then(b.is_latest.cmp(&a.is_latest))
    });
    v
}

pub(super) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

/// The body of a 2xx answer, else an error that carries what the server said.
fn read_ok(mut resp: ureq::http::Response<ureq::Body>, what: &str) -> Result<String> {
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .unwrap_or_default();
    if !(200..300).contains(&status) {
        let said = body.chars().take(600).collect::<String>();
        bail!("the storage answered {status} to listing the versions of {what}\n{said}");
    }
    Ok(body)
}

/// RFC 3986 unreserved characters stay, everything else is encoded: what
/// SigV4's canonical query and Azure's both expect.
const QUERY: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub(super) fn enc(s: &str) -> String {
    utf8_percent_encode(s, QUERY).to_string()
}

/// `name=value` pairs sorted by name and joined, the canonical form.
fn canonical_query(pairs: &[(&str, String)]) -> String {
    let mut p: Vec<(String, String)> = pairs.iter().map(|(k, v)| (enc(k), enc(v))).collect();
    p.sort();
    p.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

impl Versioning {
    pub(crate) fn list(&self, key: &str) -> Result<Vec<ObjectVersion>> {
        let out = match self {
            Versioning::S3 {
                store,
                base,
                region,
                ..
            } => list_s3(store.as_deref(), base, region, key),
            Versioning::Azure {
                store,
                base,
                account,
                key: account_key,
            } => list_azure(store.as_deref(), base, account, account_key.as_deref(), key),
            Versioning::Gcs { store, bucket } => list_gcs(store.as_deref(), bucket, key),
        }?;
        Ok(newest_first(out))
    }
}

// ---- S3 ------------------------------------------------------------------

/// The keys `store` signs with, for a request of our own.
pub(crate) fn s3_credentials(store: &AmazonS3) -> Result<crate::db::sigv4::Credentials> {
    let c = runtime()
        .block_on(store.credentials().get_credential())
        .context("getting the S3 credentials")?;
    Ok(crate::db::sigv4::Credentials {
        access_key_id: c.key_id.clone(),
        secret_access_key: c.secret_key.clone(),
        session_token: c.token.clone().unwrap_or_default(),
    })
}

fn list_s3(
    store: Option<&AmazonS3>,
    base: &str,
    region: &str,
    key: &str,
) -> Result<Vec<ObjectVersion>> {
    let creds = store.map(s3_credentials).transpose()?;
    let url = url::Url::parse(base).with_context(|| format!("reading the address {base}"))?;
    let host = match url.port() {
        Some(p) => format!("{}:{p}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_string(),
    };
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let empty_hash = crate::db::sigv4::sha256_hex(b"");
    let agent = agent();
    let mut out = Vec::new();
    let mut marker: Option<S3Marker> = None;
    loop {
        let mut pairs = vec![("prefix", key.to_string()), ("versions", String::new())];
        if let Some((k, v)) = &marker {
            pairs.push(("key-marker", k.clone()));
            pairs.push(("version-id-marker", v.clone()));
        }
        let query = canonical_query(&pairs);
        let headers = creds.as_ref().map(|creds| {
            crate::db::sigv4::sign(
                creds,
                region,
                "s3",
                &crate::db::sigv4::Request {
                    method: "GET",
                    path,
                    query: &query,
                    host: &host,
                    headers: &[("x-amz-content-sha256", empty_hash.clone())],
                    payload: b"",
                },
                &crate::db::sigv4::amz_date_now(),
            )
        });
        let mut req = agent
            .get(format!("{}://{host}{path}?{query}", url.scheme()))
            .header("x-amz-content-sha256", &empty_hash);
        for (k, v) in headers.iter().flatten() {
            req = req.header(k, v);
        }
        let body = read_ok(req.call().context("listing S3 versions")?, key)?;
        let (page, next) = parse_s3_versions(&body, key)?;
        out.extend(page);
        match next {
            Some(n) => marker = Some(n),
            None => return Ok(out),
        }
    }
}

fn child<'a>(e: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    e.children.iter().find(|c| local(&c.name) == name)
}

fn child_text<'a>(e: &'a XmlElement, name: &str) -> Option<&'a str> {
    child(e, name).map(|c| c.text.trim())
}

/// An element name without its namespace prefix.
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Where the next page of an S3 version listing starts: key marker and
/// version-id marker.
type S3Marker = (String, String);

/// One page of `ListObjectVersions`: the versions of exactly `key` (delete
/// markers left out: they have no bytes to open), and the markers of the
/// next page when the answer was cut.
pub(crate) fn parse_s3_versions(
    xml: &str,
    key: &str,
) -> Result<(Vec<ObjectVersion>, Option<S3Marker>)> {
    let roots = parse_tree(xml).context("reading the S3 version listing")?;
    // S3-compatible servers do not all name the root as AWS does (Adobe's
    // S3Mock answers `ListBucketResult`); the `Version` children are what count.
    let Some(root) = roots
        .iter()
        .find(|r| matches!(local(&r.name), "ListVersionsResult" | "ListBucketResult"))
    else {
        bail!("the S3 answer was not a version listing");
    };
    let versions = root
        .children
        .iter()
        .filter(|c| local(&c.name) == "Version" && child_text(c, "Key") == Some(key))
        .map(|v| ObjectVersion {
            id: child_text(v, "VersionId").unwrap_or("null").to_string(),
            modified: child_text(v, "LastModified").and_then(|t| t.parse().ok()),
            size: child_text(v, "Size").and_then(|t| t.parse().ok()),
            is_latest: child_text(v, "IsLatest") == Some("true"),
        })
        .collect();
    let truncated = child_text(root, "IsTruncated") == Some("true");
    // Versions of other keys under the same prefix come after ours, so once
    // the next page starts past `key` there is nothing more to read.
    let next = match (
        child_text(root, "NextKeyMarker"),
        child_text(root, "NextVersionIdMarker"),
    ) {
        (Some(k), Some(v)) if truncated && k == key => Some((k.to_string(), v.to_string())),
        _ => None,
    };
    Ok((versions, next))
}

// ---- Azure ---------------------------------------------------------------

/// The REST version the listing speaks; versions need 2019-12-12 or later.
pub(super) const AZURE_VERSION: &str = "2021-08-06";

fn list_azure(
    store: Option<&MicrosoftAzure>,
    base: &str,
    account: &str,
    account_key: Option<&str>,
    key: &str,
) -> Result<Vec<ObjectVersion>> {
    let agent = agent();
    let mut out = Vec::new();
    let mut marker: Option<String> = None;
    // Without a key of our own, the store's credential decides: a SAS goes
    // into the query, a token into the header. No store = a public
    // container, asked without signing.
    let credential = match (account_key, store) {
        (None, Some(store)) => Some(
            runtime()
                .block_on(store.credentials().get_credential())
                .context("getting the Azure credentials")?,
        ),
        _ => None,
    };
    loop {
        let mut pairs: Vec<(&str, String)> = vec![
            ("restype", "container".into()),
            ("comp", "list".into()),
            ("include", "versions".into()),
            ("prefix", key.to_string()),
        ];
        if let Some(m) = &marker {
            pairs.push(("marker", m.clone()));
        }
        let mut query = canonical_query(&pairs);
        let date = chrono::Utc::now()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        let mut auth: Option<String> = None;
        match (account_key, credential.as_deref()) {
            (Some(k), _) => {
                let url = url::Url::parse(base)?;
                auth = Some(format!(
                    "SharedKey {account}:{}",
                    azure_shared_key(k, account, url.path(), &pairs, &date)?
                ));
            }
            (None, Some(AzureCredential::SASToken(sas))) => {
                for (k, v) in sas {
                    query.push_str(&format!("&{}={}", enc(k), enc(v)));
                }
            }
            (None, Some(AzureCredential::BearerToken(t))) => auth = Some(format!("Bearer {t}")),
            (None, None) => {}
            (None, Some(AzureCredential::AccessKey(_))) => bail!(
                "Octa cannot list Azure versions with this sign-in. Save the account key, a SAS token or sign in with the browser."
            ),
        }
        let mut req = agent
            .get(format!("{base}?{query}"))
            .header("x-ms-date", &date)
            .header("x-ms-version", AZURE_VERSION);
        if let Some(a) = &auth {
            req = req.header("Authorization", a);
        }
        let body = read_ok(req.call().context("listing Azure blob versions")?, key)?;
        let (page, next) = parse_azure_versions(&body, key)?;
        out.extend(page);
        match next {
            Some(n) => marker = Some(n),
            None => return Ok(out),
        }
    }
}

/// The SharedKey signature of a GET with no body: the twelve standard header
/// lines (all empty but the verb, since `x-ms-date` carries the date), the
/// `x-ms-` headers, then the resource as `/account/path` followed by the
/// query parameters, sorted, one `name:value` per line.
pub(crate) fn azure_shared_key(
    key_b64: &str,
    account: &str,
    url_path: &str,
    pairs: &[(&str, String)],
    date: &str,
) -> Result<String> {
    let mut params: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect();
    params.sort();
    let mut resource = format!("/{account}{url_path}");
    for (k, v) in &params {
        resource.push_str(&format!("\n{k}:{v}"));
    }
    let to_sign = format!(
        "GET\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{AZURE_VERSION}\n{resource}"
    );
    sign_azure(key_b64, &to_sign)
}

/// HMAC-SHA256 of `to_sign` with the account key, as SharedKey wants it.
pub(super) fn sign_azure(key_b64: &str, to_sign: &str) -> Result<String> {
    use hmac::{Hmac, KeyInit, Mac};
    let key = base64::engine::general_purpose::STANDARD
        .decode(key_b64.trim())
        .context("the Azure account key is not base64")?;
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&key).context("the Azure account key")?;
    mac.update(to_sign.as_bytes());
    Ok(base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes()))
}

/// One page of `List Blobs` with versions: the versions of exactly `key`,
/// and the marker of the next page.
pub(crate) fn parse_azure_versions(
    xml: &str,
    key: &str,
) -> Result<(Vec<ObjectVersion>, Option<String>)> {
    let roots = parse_tree(xml).context("reading the Azure version listing")?;
    let Some(root) = roots
        .iter()
        .find(|r| local(&r.name) == "EnumerationResults")
    else {
        bail!("the Azure answer was not a blob listing");
    };
    let versions = child(root, "Blobs")
        .map(|b| b.children.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|c| local(&c.name) == "Blob" && child_text(c, "Name") == Some(key))
        .filter_map(|b| {
            let props = child(b, "Properties");
            let prop = |n: &str| props.and_then(|p| child_text(p, n));
            Some(ObjectVersion {
                // A blob in an account without versioning has no version id.
                id: child_text(b, "VersionId")?.to_string(),
                modified: prop("Last-Modified")
                    .and_then(|t| DateTime::parse_from_rfc2822(t).ok())
                    .map(|t| t.with_timezone(&Utc)),
                size: prop("Content-Length").and_then(|t| t.parse().ok()),
                is_latest: child_text(b, "IsCurrentVersion") == Some("true"),
            })
        })
        .collect();
    let next = child_text(root, "NextMarker")
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    Ok((versions, next))
}

// ---- Google Cloud --------------------------------------------------------

fn list_gcs(
    store: Option<&GoogleCloudStorage>,
    bucket: &str,
    key: &str,
) -> Result<Vec<ObjectVersion>> {
    let bearer = match store {
        Some(store) => runtime()
            .block_on(store.credentials().get_credential())
            .context("getting the Google Cloud credentials")?
            .bearer
            .clone(),
        None => String::new(),
    };
    let agent = agent();
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut url = format!(
            "https://storage.googleapis.com/storage/v1/b/{}/o?versions=true&prefix={}&fields=items(name,generation,size,updated,timeDeleted),nextPageToken",
            enc(bucket),
            enc(key)
        );
        if let Some(t) = &token {
            url.push_str(&format!("&pageToken={}", enc(t)));
        }
        let mut req = agent.get(&url);
        if !bearer.is_empty() {
            req = req.header("Authorization", format!("Bearer {bearer}"));
        }
        let body = read_ok(req.call().context("listing Google Cloud generations")?, key)?;
        let (page, next) = parse_gcs_versions(&body, key)?;
        out.extend(page);
        match next {
            Some(n) => token = Some(n),
            None => return Ok(out),
        }
    }
}

/// One page of a `versions=true` object listing: the generations of exactly
/// `key`. The live one has no `timeDeleted`.
pub(crate) fn parse_gcs_versions(
    json: &str,
    key: &str,
) -> Result<(Vec<ObjectVersion>, Option<String>)> {
    let v: serde_json::Value =
        serde_json::from_str(json).context("reading the Google Cloud listing")?;
    let versions = v["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|i| i["name"].as_str() == Some(key))
        .filter_map(|i| {
            Some(ObjectVersion {
                id: i["generation"].as_str()?.to_string(),
                modified: i["updated"].as_str().and_then(|t| t.parse().ok()),
                size: i["size"].as_str().and_then(|s| s.parse().ok()),
                is_latest: i.get("timeDeleted").is_none(),
            })
        })
        .collect();
    Ok((versions, v["nextPageToken"].as_str().map(str::to_string)))
}

#[cfg(test)]
#[path = "versions_tests.rs"]
mod tests;
