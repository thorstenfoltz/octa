//! A copy between two stores of one provider, run by the provider: S3
//! `CopyObject` (in parts over 5 GiB) between buckets, Google Cloud
//! `rewrite` between buckets, Azure `Copy Blob` between containers of one
//! account. The bytes never pass through Octa, which costs nothing for the
//! download and upload and is often many times faster. The destination's
//! sign-in asks for the copy, so it must be allowed to read the source; when
//! it is not, the caller streams instead.

use anyhow::{Context, Result, bail};
use object_store::ObjectStoreExt;
use object_store::gcp::GoogleCloudStorage;

use super::provider::{CloudProvider, obj_path};
use super::versions::{AZURE_VERSION, Versioning, agent, enc, sign_azure};
use crate::db::runtime;

/// Whether [`copy_on_provider`] would ask the provider for this pair. It may
/// still be refused, when the destination's sign-in may not read the source.
pub(crate) fn offered(src: &dyn CloudProvider, dst: &dyn CloudProvider) -> bool {
    let (Some(s), Some(d)) = (src.as_object_store(), dst.as_object_store()) else {
        return false;
    };
    let fields = match (&s.versioning, &d.versioning) {
        (Some(Versioning::S3 { store: Some(_), .. }), Some(Versioning::S3 { .. }))
            if d.s3_target().is_some() =>
        {
            2
        }
        (
            Some(Versioning::Gcs { store: Some(_), .. }),
            Some(Versioning::Gcs { store: Some(_), .. }),
        ) => 2,
        (Some(Versioning::Azure { .. }), Some(Versioning::Azure { key: Some(_), .. })) => 3,
        _ => return false,
    };
    matches!((src.store_name(), dst.store_name()),
        (Some(a), Some(b)) if service(a, fields) == service(b, fields))
}

/// Copy `src_key` of `src` to `dst_key` of `dst` on the provider's side.
/// `None` when this pair cannot: two providers or two services (AWS and a
/// MinIO), a connection without a sign-in, an Azure pair outside one account
/// or signed in without the account key.
pub(crate) fn copy_on_provider(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    parallel: usize,
) -> Option<Result<()>> {
    if !offered(src, dst) {
        return None;
    }
    let (s, d) = (src.as_object_store()?, dst.as_object_store()?);
    match (s.versioning.as_ref()?, d.versioning.as_ref()?) {
        (
            Versioning::S3 {
                store: Some(_),
                bucket: from_bucket,
                ..
            },
            Versioning::S3 { .. },
        ) => {
            let target = d.s3_target()?;
            Some((|| {
                let size = runtime()
                    .block_on(s.store.head(&obj_path(src_key)))
                    .with_context(|| format!("reading the size of {src_key}"))?
                    .size;
                super::s3_copy::copy_any(&target, from_bucket, src_key, dst_key, size, parallel)
            })())
        }
        (
            Versioning::Gcs {
                store: Some(_),
                bucket: from_bucket,
            },
            Versioning::Gcs {
                store: Some(store),
                bucket: to_bucket,
            },
        ) => Some(gcs_rewrite(store, from_bucket, src_key, to_bucket, dst_key)),
        (
            Versioning::Azure { base: from, .. },
            Versioning::Azure {
                base: to,
                account,
                key: Some(key),
                ..
            },
        ) => Some(azure_copy(account, key, from, src_key, to, dst_key)),
        _ => None,
    }
}

/// The first `fields` parts of a store name (see `CloudConnection::store_name`):
/// kind and endpoint name the service, the account comes third.
fn service(name: &str, fields: usize) -> Vec<&str> {
    name.split('|').take(fields).collect()
}

/// The `rewriteTo` address, with the token of an unfinished rewrite.
pub(crate) fn gcs_rewrite_url(
    from_bucket: &str,
    from: &str,
    to_bucket: &str,
    to: &str,
    token: Option<&str>,
) -> String {
    let mut url = format!(
        "https://storage.googleapis.com/storage/v1/b/{}/o/{}/rewriteTo/b/{}/o/{}",
        enc(from_bucket),
        enc(from),
        enc(to_bucket),
        enc(to)
    );
    if let Some(t) = token {
        url.push_str(&format!("?rewriteToken={}", enc(t)));
    }
    url
}

/// Google Cloud's rewrite: it may answer before it is done, with a token to
/// ask again with (large objects, other locations or storage classes).
fn gcs_rewrite(
    store: &GoogleCloudStorage,
    from_bucket: &str,
    from: &str,
    to_bucket: &str,
    to: &str,
) -> Result<()> {
    let bearer = runtime()
        .block_on(store.credentials().get_credential())
        .context("getting the Google Cloud credentials")?
        .bearer
        .clone();
    let mut token: Option<String> = None;
    // Bounded: a server that never says done must not hold the worker.
    for _ in 0..10_000 {
        let url = gcs_rewrite_url(from_bucket, from, to_bucket, to, token.as_deref());
        let resp = agent()
            .post(&url)
            .header("Authorization", format!("Bearer {bearer}"))
            .send_empty()
            .with_context(|| format!("copying {from_bucket}/{from} to {to_bucket}/{to}"))?;
        let (_, body) = answer(resp, "rewrite")?;
        let v: serde_json::Value = serde_json::from_str(&body).context("reading the rewrite")?;
        if v["done"].as_bool() == Some(true) {
            return Ok(());
        }
        token = v["rewriteToken"].as_str().map(str::to_string);
        if token.is_none() {
            bail!("Google Cloud answered a rewrite neither done nor with a token\n{body}");
        }
    }
    bail!("Google Cloud did not finish copying {from_bucket}/{from}")
}

/// Azure's `Copy Blob` from a container of this account. It answers at
/// once, the copy maybe still `pending`; then the blob is asked until it is
/// not.
fn azure_copy(
    account: &str,
    key: &str,
    from_base: &str,
    from: &str,
    to_base: &str,
    to: &str,
) -> Result<()> {
    let source = format!("{from_base}/{}", super::s3_copy::encode_key(from));
    let target = format!("{to_base}/{}", super::s3_copy::encode_key(to));
    let what = format!("copying {from} to {to}");
    let headers = azure_send(
        account,
        key,
        "PUT",
        &target,
        &[("x-ms-copy-source", &source)],
    )
    .with_context(|| what.clone())?;
    let mut status = header(&headers, "x-ms-copy-status");
    let mut asked = 0;
    while status == "pending" {
        asked += 1;
        if asked > 3_600 {
            bail!("Azure was still copying {from} after an hour");
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        status = header(
            &azure_send(account, key, "HEAD", &target, &[]).with_context(|| what.clone())?,
            "x-ms-copy-status",
        );
    }
    match status.as_str() {
        // An answer without a status is a copy that was done at once.
        "success" | "" => Ok(()),
        other => bail!("Azure says the copy of {from} is {other}"),
    }
}

fn header(headers: &ureq::http::HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

/// One request signed with the account key; the answer's headers.
fn azure_send(
    account: &str,
    key: &str,
    method: &str,
    url: &str,
    ms_headers: &[(&str, &str)],
) -> Result<ureq::http::HeaderMap> {
    let date = chrono::Utc::now()
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    let mut all: Vec<(&str, &str)> = ms_headers.to_vec();
    all.push(("x-ms-date", &date));
    all.push(("x-ms-version", AZURE_VERSION));
    all.sort();
    let path = url::Url::parse(url)
        .with_context(|| format!("reading the address {url}"))?
        .path()
        .to_string();
    let signature = sign_azure(key, &shared_key_text(method, account, &path, &all))?;
    let mut req = ureq::http::Request::builder().method(method).uri(url);
    for (k, v) in &all {
        req = req.header(*k, *v);
    }
    req = req.header("Authorization", format!("SharedKey {account}:{signature}"));
    if method == "PUT" {
        req = req.header("Content-Length", "0");
    }
    let resp = agent()
        .run(req.body(())?)
        .with_context(|| format!("{method} {url}"))?;
    Ok(answer(resp, method)?.0)
}

/// What SharedKey signs for a request without a body or standard headers:
/// the verb, eleven empty header lines, the `x-ms-` headers sorted, and the
/// resource `/account/path`.
pub(crate) fn shared_key_text(
    method: &str,
    account: &str,
    path: &str,
    ms_headers: &[(&str, &str)],
) -> String {
    let mut text = format!("{method}\n\n\n\n\n\n\n\n\n\n\n\n");
    for (k, v) in ms_headers {
        text.push_str(&format!("{k}:{v}\n"));
    }
    text.push_str(&format!("/{account}{path}"));
    text
}

/// The headers and body of a 2xx answer, else an error carrying what the
/// storage said.
fn answer(
    mut resp: ureq::http::Response<ureq::Body>,
    what: &str,
) -> Result<(ureq::http::HeaderMap, String)> {
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let body = resp.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) {
        let said = body.chars().take(600).collect::<String>();
        bail!("the storage answered {status} to the {what}\n{said}");
    }
    Ok((headers, body))
}

#[cfg(test)]
#[path = "server_copy_tests.rs"]
mod tests;
