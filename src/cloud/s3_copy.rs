//! A server-side copy of an S3 object over 5 GiB.
//!
//! `CopyObject`, which `object_store` sends, refuses a source over 5 GiB. The
//! way past it is a multipart upload whose parts are copied by the server
//! (`UploadPartCopy`, each naming a byte range of the source), so the bytes
//! still never leave the store. `object_store` 0.14 cannot send a range, so
//! these requests are our own, signed with [`crate::db::sigv4`] like the
//! version listing in [`super::versions`].

use anyhow::{Context, Result, bail};
use object_store::aws::AmazonS3;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use crate::db::sigv4;

/// The largest object `CopyObject` takes, and the largest part.
pub(crate) const SINGLE_COPY_MAX: u64 = 5 * 1024 * 1024 * 1024;
/// A part's size unless the 10,000-part limit asks for more.
const PART: u64 = 512 * 1024 * 1024;
const MAX_PARTS: u64 = 10_000;

/// Where the bucket is: what [`super::versions::Versioning::S3`] holds.
pub(crate) struct Target<'a> {
    pub store: &'a AmazonS3,
    pub base: &'a str,
    pub region: &'a str,
    pub bucket: &'a str,
}

/// The size of each part for an object of `size` bytes.
pub(crate) fn part_size(size: u64) -> u64 {
    PART.max(size.div_ceil(MAX_PARTS))
}

/// The byte ranges (first, last, both inclusive) parts of `part` bytes cover.
pub(crate) fn part_ranges(size: u64, part: u64) -> Vec<(u64, u64)> {
    (0..size.div_ceil(part))
        .map(|i| (i * part, ((i + 1) * part).min(size) - 1))
        .collect()
}

/// Copy `from` (in `from_bucket`, the target's own or another on the same
/// service) to `to` in the target's bucket, with one `CopyObject` up to
/// 5 GiB and in parts past it.
pub(crate) fn copy_any(
    t: &Target<'_>,
    from_bucket: &str,
    from: &str,
    to: &str,
    size: u64,
    parallel: usize,
) -> Result<()> {
    if size <= SINGLE_COPY_MAX {
        let creds = super::versions::s3_credentials(t.store)?;
        let source = format!("{}/{}", enc(from_bucket), encode_key(from));
        return send(
            t,
            &creds,
            "PUT",
            to,
            "",
            &[("x-amz-copy-source", source)],
            b"",
        )
        .map(drop)
        .with_context(|| format!("copying cloud object {from_bucket}/{from} to {to}"));
    }
    copy(t, from_bucket, from, to, size, part_size(size), parallel)
}

/// Copy `from` (in `from_bucket`) to `to` in the target's bucket in parts of
/// `part` bytes, `parallel` at a time. A failure aborts the upload, so no
/// half-written object and no orphaned parts stay behind.
pub(crate) fn copy(
    t: &Target<'_>,
    from_bucket: &str,
    from: &str,
    to: &str,
    size: u64,
    part: u64,
    parallel: usize,
) -> Result<()> {
    let creds = super::versions::s3_credentials(t.store)?;
    let body = send(t, &creds, "POST", to, "uploads=", &[], b"")?;
    let upload = tag(&body, "UploadId")
        .with_context(|| format!("the storage named no upload id\n{body}"))?;
    let query = |extra: &str| format!("{extra}uploadId={}", enc(upload));
    let source = format!("{}/{}", enc(from_bucket), encode_key(from));
    let ranges = part_ranges(size, part);
    let numbered: Vec<(usize, (u64, u64))> = ranges.into_iter().enumerate().collect();
    let parts = super::run_in_parallel(&numbered, parallel.max(1), |(i, (first, last))| {
        let body = send(
            t,
            &creds,
            "PUT",
            to,
            &query(&format!("partNumber={}&", i + 1)),
            &[
                ("x-amz-copy-source", source.clone()),
                ("x-amz-copy-source-range", format!("bytes={first}-{last}")),
            ],
            b"",
        )?;
        tag(&body, "ETag")
            .map(str::to_string)
            .with_context(|| format!("the storage named no ETag for part {}\n{body}", i + 1))
    });
    let finished = (|| {
        let mut list = String::new();
        for (i, part) in parts.into_iter().enumerate() {
            let etag = part.context("a part copy stopped")??;
            list.push_str(&format!(
                "<Part><PartNumber>{}</PartNumber><ETag>{etag}</ETag></Part>",
                i + 1
            ));
        }
        let xml = format!("<CompleteMultipartUpload>{list}</CompleteMultipartUpload>");
        send(t, &creds, "POST", to, &query(""), &[], xml.as_bytes()).map(drop)
    })();
    if finished.is_err() {
        // Best effort: the error that stopped the copy is the one to report.
        let _ = send(t, &creds, "DELETE", to, &query(""), &[], b"");
    }
    finished.with_context(|| format!("copying cloud object {from} to {to} in parts"))
}

/// Send one signed request for `key` and return the body of its answer. S3
/// can answer 200 and still fail (a copy or completion that broke after it
/// started), so a body that is an `<Error>` fails too.
fn send(
    t: &Target<'_>,
    creds: &sigv4::Credentials,
    method: &str,
    key: &str,
    query: &str,
    extra: &[(&str, String)],
    body: &[u8],
) -> Result<String> {
    let url = url::Url::parse(t.base).with_context(|| format!("reading the address {}", t.base))?;
    let host = match url.port() {
        Some(p) => format!("{}:{p}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_string(),
    };
    let path = format!("{}/{}", url.path().trim_end_matches('/'), encode_key(key));
    let mut headers = vec![("x-amz-content-sha256", sigv4::sha256_hex(body))];
    headers.extend(extra.iter().cloned());
    let signed = sigv4::sign(
        creds,
        t.region,
        "s3",
        &sigv4::Request {
            method,
            path: &path,
            query,
            host: &host,
            headers: &headers,
            payload: body,
        },
        &sigv4::amz_date_now(),
    );
    let mut req = ureq::http::Request::builder()
        .method(method)
        .uri(match query {
            "" => format!("{}://{host}{path}", url.scheme()),
            q => format!("{}://{host}{path}?{q}", url.scheme()),
        });
    for (k, v) in &headers {
        req = req.header(*k, v);
    }
    for (k, v) in &signed {
        req = req.header(k, v);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .run(req.body(body.to_vec())?)
        .with_context(|| format!("{method} {key}"))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) || text.contains("<Error>") {
        let said = text.chars().take(600).collect::<String>();
        bail!("the storage answered {status} to {method} {key}\n{said}");
    }
    Ok(text)
}

/// The text inside the first `<name>` element, as written (an ETag keeps its
/// quotes or `&quot;`, which is how it goes back into the completion).
pub(crate) fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let len = xml[start..].find(&format!("</{name}>"))?;
    Some(xml[start..start + len].trim())
}

/// RFC 3986 unreserved characters stay, everything else is encoded.
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn enc(s: &str) -> String {
    utf8_percent_encode(s, UNRESERVED).to_string()
}

/// A key in a URL path: each segment encoded, the slashes kept.
pub(crate) fn encode_key(key: &str) -> String {
    key.split('/').map(enc).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
#[path = "s3_copy_tests.rs"]
mod tests;
