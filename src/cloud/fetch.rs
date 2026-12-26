//! Resolve a cloud URL to a provider, and download the object it names.
//!
//! One place decides how a bare `s3://` / `az://` / `gs://` URL finds its
//! credentials: a saved connection that `covers` it, else an ephemeral
//! connection on ambient credentials. The CLI cloud actions, the CLI read
//! path and the GUI compare dialog all route through here so they cannot
//! drift apart.
//!
//! The MCP server deliberately keeps its own resolver
//! (`src/mcp/tools/mod.rs::resolve_cloud`): it carries the chat sandbox rule
//! (an unsaved bucket is refused when `restrict_filesystem`), which must not
//! apply to the CLI or the GUI.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};

use crate::cloud::{
    CloudConnection, CloudKind, CloudLocation, CloudProvider, build_provider, covering,
    covering_tie_message, parse_cloud_url, resolve_ambient_creds,
};
use crate::ui::settings::AppSettings;

/// The most specific saved connection covering `url` (see `covering`), if
/// any; an error when two cover it equally well. An account-level connection
/// has no fixed bucket, so the returned copy is bound to the bucket the URL
/// names. Pure: no IO and no credential resolution, so this is the part that
/// is unit-testable.
pub fn conn_for_url(url: &str, settings: &AppSettings) -> Result<Option<CloudConnection>> {
    let Some(loc) = parse_cloud_url(url) else {
        return Ok(None);
    };
    let found = covering(&settings.cloud_connections, &loc)
        .map_err(|tied| anyhow::anyhow!(covering_tie_message(url, &tied)))?;
    let Some(mut conn) = found.cloned() else {
        return Ok(None);
    };
    if conn.account_level {
        conn.bucket = loc.bucket.clone();
    }
    Ok(Some(conn))
}

/// How many objects at once for a job over `urls` (a copy names two): each
/// saved connection's own number, else the Settings one, and the smallest of
/// them, so no server is sent more than its connection allows.
pub fn parallel_for_urls(urls: &[&str], settings: &AppSettings) -> usize {
    let default = settings.cloud_download_concurrency;
    urls.iter()
        // A tie counts as no connection here; it fails where every caller
        // resolves the provider for the same URLs (`provider_for_url`, MCP's
        // `resolve_cloud`).
        .map(|url| {
            conn_for_url(url, settings)
                .ok()
                .flatten()
                .map_or(default, |c| c.parallel_or(default))
        })
        .min()
        .unwrap_or(default)
        .max(1)
}

/// Resolve `url` to a live provider plus its parsed location. A saved
/// connection wins (its endpoint / region / credentials apply); otherwise an
/// ephemeral connection reads the ambient chain (AWS_* env, cached SSO, Azure
/// CLI login, Google ADC).
pub fn provider_for_url(
    url: &str,
    settings: &AppSettings,
) -> Result<(Box<dyn CloudProvider>, CloudLocation)> {
    let loc = parse_cloud_url(url).with_context(|| {
        format!(
            "not a cloud URL: {url} (expected s3://, az://, gs://, sftp://, davs:// or hf://datasets/)"
        )
    })?;
    let (conn, creds) = match conn_for_url(url, settings)? {
        Some(conn) => {
            let creds = crate::ui::settings::cloud_secrets::resolve_creds(&conn, settings);
            (conn, creds)
        }
        None => {
            let conn = ephemeral_for(&loc)?;
            let creds = resolve_ambient_creds(&conn);
            (conn, creds)
        }
    };
    Ok((build_provider(&conn, &creds)?, loc))
}

/// Ephemeral connection for a URL no saved connection covers.
fn ephemeral_for(loc: &CloudLocation) -> Result<CloudConnection> {
    Ok(match loc.kind {
        CloudKind::S3 => CloudConnection::ephemeral_s3(&loc.bucket),
        CloudKind::Gcs => CloudConnection::ephemeral_gcs(&loc.bucket),
        CloudKind::AzureBlob => {
            let account = std::env::var("AZURE_STORAGE_ACCOUNT").map_err(|_| {
                anyhow::anyhow!(
                    "Azure needs a storage account: set AZURE_STORAGE_ACCOUNT, or save a \
connection (an az:// URL cannot carry the account name)"
                )
            })?;
            CloudConnection::ephemeral_azure(account, &loc.bucket)
        }
        CloudKind::Sftp => CloudConnection::ephemeral_sftp(&loc.bucket, loc.user.clone()),
        CloudKind::HuggingFace => CloudConnection::ephemeral_huggingface(&loc.bucket),
        CloudKind::WebDav => anyhow::bail!(
            "no saved WebDAV connection covers {}; add one in Settings > Cloud storage or with \
--add-connection kind=webdav",
            loc.bucket
        ),
    })
}

/// Download the object `url` names into a temp file and return its path.
///
/// The temp keeps the object's extension so the format registry routes it to
/// the right reader, and the handle is leaked (`tmp.keep()`) so streaming
/// readers can keep reading from disk after this returns. The OS clears the
/// temp directory, the same trick the archive viewer uses.
pub fn fetch_url_to_temp(url: &str, settings: &AppSettings) -> Result<PathBuf> {
    let (provider, loc) = provider_for_url(url, settings)?;
    download_to_temp(provider.as_ref(), &loc.key, &loc.key)
        .with_context(|| format!("downloading {url}"))
}

/// `key` into a kept temp file named like `name` (its extension, so the
/// registry finds the reader), written block by block as it arrives: a big
/// object never sits in memory whole. Kept (`tmp.keep()`) so streaming
/// readers can go on reading after this returns; the OS clears its temp
/// folder.
pub fn download_to_temp(provider: &dyn CloudProvider, key: &str, name: &str) -> Result<PathBuf> {
    let never = AtomicBool::new(false);
    download_until(provider, key, name, &never)?.context("the download was stopped")
}

/// [`download_to_temp`], given up between two blocks once `stop` is set: then
/// `None`, and nothing is left behind.
pub fn download_until(
    provider: &dyn CloudProvider,
    key: &str,
    name: &str,
    stop: &AtomicBool,
) -> Result<Option<PathBuf>> {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bin");
    let tmp = tempfile::Builder::new()
        .prefix("octa-cloud-")
        .suffix(&format!(".{ext}"))
        .tempfile()?;
    let mut file = std::io::BufWriter::new(tmp.as_file());
    let mut stopped = false;
    let read = provider.get_streaming(key, &mut |chunk| {
        stopped = stop.load(Ordering::Relaxed);
        anyhow::ensure!(!stopped, "stopped");
        Ok(file.write_all(chunk)?)
    });
    if stopped {
        return Ok(None);
    }
    read?;
    file.flush()?;
    drop(file);
    let path = tmp.path().to_path_buf();
    let _ = tmp.keep();
    Ok(Some(path))
}

/// True for a plain HTTP(S) URL.
///
/// Cloud schemes (`s3://`, `az://`, `gs://`) are handled by
/// [`parse_cloud_url`] and must not match here: they need credentials and a
/// provider, this needs neither.
pub fn is_http_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Extension of the URL's path component, lowercased, ignoring any query or
/// fragment. `None` when the last path segment has no dot, which leaves the
/// caller to fall back to content sniffing.
fn url_extension(url: &str) -> Option<String> {
    let after_scheme = url.split_once("://")?.1;
    let path = after_scheme.split(['?', '#']).next()?;
    let last = path.rsplit('/').next()?;
    let ext = last.rsplit_once('.')?.1;
    if ext.is_empty() {
        None
    } else {
        Some(ext.to_lowercase())
    }
}

/// Who chose the URL, and therefore what it may point at.
///
/// A person typing an address has authorised that request; an agent choosing
/// one from data it just read has not. The distinction matters because the
/// interesting targets are all reachable only from this machine: a cloud
/// metadata endpoint (169.254.169.254) hands out credentials, and an intranet
/// service is reachable here and nowhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlTrust {
    /// A human typed or pasted it (CLI argument, GUI dialog). No restriction:
    /// reading from `localhost:8000` is a normal thing to ask for.
    UserSupplied,
    /// An agent or tool argument chose it (MCP, chat). Confined to globally
    /// routable addresses.
    AgentSupplied,
}

/// Whether an address is globally routable, i.e. not something only this
/// machine or this network can reach.
///
/// `Ipv6Addr::is_unique_local` and friends are still unstable, so the ranges
/// are spelled out.
fn is_global_address(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                // 100.64.0.0/10, carrier-grade NAT
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64)
                // 0.0.0.0/8 and 240.0.0.0/4
                || v4.octets()[0] == 0
                || v4.octets()[0] >= 240)
        }
        IpAddr::V6(v6) => {
            let o = v6.octets();
            !(v6.is_loopback()
                || v6.is_unspecified()
                // fc00::/7 unique local
                || (o[0] & 0xfe) == 0xfc
                // fe80::/10 link local
                || (o[0] == 0xfe && (o[1] & 0xc0) == 0x80)
                // ::ffff:0:0/96 IPv4-mapped: judge the mapped address instead
                || v6.to_ipv4_mapped().is_some_and(|v4| !is_global_address(IpAddr::V4(v4))))
        }
    }
}

/// Refuse a URL an agent should not be able to reach.
///
/// Resolves the host and rejects the request if *any* resolved address is
/// non-global, so a name that resolves to both a public and a private address
/// does not slip through.
///
/// Ceiling, stated rather than pretended away: this resolves and then lets
/// ureq resolve again, so a name that changes answers between the two calls
/// (DNS rebinding) is not covered. Closing that needs connecting to the
/// address we validated, which ureq does not expose.
fn ensure_agent_may_fetch(url: &str) -> Result<()> {
    use std::net::ToSocketAddrs;

    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    // Strip userinfo, then split host and optional port (IPv6 in brackets).
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(rest) = hostport.strip_prefix('[') {
        let (h, tail) = rest
            .split_once(']')
            .ok_or_else(|| anyhow::anyhow!("malformed IPv6 host in {url}"))?;
        (
            h.to_string(),
            tail.strip_prefix(':').unwrap_or("").to_string(),
        )
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h.to_string(), p.to_string()),
            None => (hostport.to_string(), String::new()),
        }
    };
    if host.is_empty() {
        anyhow::bail!("no host in {url}");
    }
    let port: u16 = port
        .parse()
        .unwrap_or(if url.starts_with("https://") { 443 } else { 80 });

    let addrs: Vec<std::net::SocketAddr> = (host.as_str(), port)
        .to_socket_addrs()
        .with_context(|| format!("resolving {host}"))?
        .collect();
    if addrs.is_empty() {
        anyhow::bail!("{host} did not resolve");
    }
    for addr in &addrs {
        if !is_global_address(addr.ip()) {
            anyhow::bail!(
                "refusing to fetch {url}: {host} resolves to {}, which is not a public address. \
                 Tool-supplied URLs are limited to public hosts so that a document cannot \
                 talk this server into reading a cloud metadata endpoint or an internal \
                 service. Open it yourself from the command line or File > Open URL if you \
                 meant to.",
                addr.ip()
            );
        }
    }
    Ok(())
}

/// What a download produced.
pub struct FetchOutcome {
    pub path: PathBuf,
    /// The address actually fetched, when redirects took it somewhere other
    /// than the one asked for. `None` when it went straight there.
    pub redirected_to: Option<String>,
}

/// How many redirects to follow before calling it a loop.
const MAX_REDIRECTS: usize = 10;

/// Resolve a `Location` header against the URL it came from.
///
/// Servers are allowed to send a relative location, so `/b.csv` from
/// `http://h/a/x.csv` has to become `http://h/b.csv` rather than being
/// treated as a path on disk.
fn resolve_location(base: &str, location: &str) -> Option<String> {
    if is_http_url(location) {
        return Some(location.to_string());
    }
    let (scheme, rest) = base.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if let Some(abs) = location.strip_prefix('/') {
        return Some(format!("{scheme}://{authority}/{abs}"));
    }
    // Relative to the current directory.
    let path = &rest[authority.len()..];
    let dir = match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    };
    Some(format!("{scheme}://{authority}{dir}{location}"))
}

/// Download an HTTP(S) URL to a temp file.
///
/// Redirects are followed by hand rather than by the HTTP library, for two
/// reasons: every hop is checked in its own right (a check on only the first
/// address is exactly what a redirect defeats), and the caller learns where it
/// actually ended up, so it can ask the user before opening something from an
/// address they did not name.
///
/// The temp keeps the URL's extension so the registry routes it to the right
/// reader; without one the caller sniffs the content. Leaked with `keep()` for
/// the same reason as [`fetch_url_to_temp`]: streaming readers keep reading
/// after this returns.
///
/// Read-only and unauthenticated by design. Anything needing credentials is
/// what the cloud connections are for.
pub fn fetch_http_to_temp(url: &str, trust: UrlTrust) -> Result<FetchOutcome> {
    // No automatic redirects: the loop below owns them so each hop is checked.
    let agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .build()
        .new_agent();

    let mut current = url.to_string();
    let mut hops = 0usize;
    // Did the address the user actually named point at the public internet?
    // If so, a redirect inward is a surprise worth refusing even on the
    // user-supplied path: they asked for a public host and something tried to
    // send them into their own network. If they named a private address to
    // begin with (a local dev server), redirects within it are their business.
    let started_public = trust == UrlTrust::AgentSupplied || ensure_agent_may_fetch(url).is_ok();
    let mut resp = loop {
        if trust == UrlTrust::AgentSupplied || (started_public && hops > 0) {
            ensure_agent_may_fetch(&current).with_context(|| {
                if hops > 0 {
                    format!("{url} redirected out of the public internet")
                } else {
                    String::new()
                }
            })?;
        }
        // A 404 HTML page parsed as a one-column table is the failure mode
        // this guards against, so a non-2xx status is an error naming the
        // code, never a file. The message has to stand alone: the CLI prints
        // `{e}` without the cause chain.
        let resp = match agent.get(&current).call() {
            Ok(r) => r,
            Err(ureq::Error::StatusCode(code)) => {
                anyhow::bail!("{current} returned HTTP {code}");
            }
            Err(e) => {
                return Err(anyhow::Error::new(e).context(format!("downloading {current}")));
            }
        };

        if !resp.status().is_redirection() {
            break resp;
        }
        let Some(location) = resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
        else {
            anyhow::bail!(
                "{current} returned HTTP {} with no Location",
                resp.status().as_u16()
            );
        };
        let next = resolve_location(&current, &location).ok_or_else(|| {
            anyhow::anyhow!("{current} redirected to an address Octa cannot read: {location}")
        })?;
        // Only http(s): a redirect to another scheme is never something to
        // follow.
        if !is_http_url(&next) {
            anyhow::bail!("{current} redirected to a non-web address: {next}");
        }
        hops += 1;
        if hops > MAX_REDIRECTS {
            anyhow::bail!("{url} redirected more than {MAX_REDIRECTS} times; giving up");
        }
        current = next;
    };

    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("{current} returned HTTP {}", status.as_u16());
    }

    let ext = url_extension(&current)
        .or_else(|| url_extension(url))
        .unwrap_or_else(|| "bin".to_string());
    let mut tmp = tempfile::Builder::new()
        .prefix("octa-http-")
        .suffix(&format!(".{ext}"))
        .tempfile()?;
    std::io::copy(&mut resp.body_mut().as_reader(), &mut tmp)
        .with_context(|| format!("saving {current}"))?;
    let path = tmp.path().to_path_buf();
    let _ = tmp.keep();
    Ok(FetchOutcome {
        path,
        redirected_to: (current != url).then_some(current),
    })
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
