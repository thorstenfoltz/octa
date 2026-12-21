//! Hugging Face datasets as a read-only cloud source.
//!
//! A dataset repository is listed through the Hub's file tree API
//! (`/api/datasets/{repo}/tree/{revision}/{path}`, paged through the `Link`
//! header) and its files are downloaded from `/datasets/{repo}/resolve/...`,
//! which redirects to the CDN. Public datasets need no account; a token
//! (Settings, or the `HF_TOKEN` variable the Hub's own tools read) opens
//! private and gated ones.
//!
//! The address form is the one DuckDB reads, `hf://datasets/{owner}/{name}`,
//! with `@{revision}` after the name when it is not `main`. The connection's
//! `bucket` holds `owner/name[@revision]`, so a saved connection covers
//! exactly the revision it was made for.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::Deserialize;

use super::{CloudProvider, CloudUpload, ObjectEntry};

/// The Hub's address when a connection names no mirror.
pub const DEFAULT_ENDPOINT: &str = "https://huggingface.co";

/// The revision a dataset opens at when none is named.
const MAIN: &str = "main";

const READ_ONLY: &str = "Octa reads Hugging Face datasets but does not change them. Copy the file to another storage first.";

/// Characters escaped inside one path segment (a `/` in a revision such as
/// `refs/convert/parquet` included, which the Hub expects as `%2F`).
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'?')
    .add(b'<')
    .add(b'>')
    .add(b'`')
    .add(b'{')
    .add(b'}');

/// `owner/name[@revision]` from what a user may type or paste: the id itself,
/// the dataset's web address (`https://huggingface.co/datasets/owner/name`,
/// also with `/tree/{revision}/...` after it) or an `hf://datasets/...`
/// address. `@main` is dropped, since it is the default. `None` when no
/// `owner/name` can be read.
pub fn parse_dataset(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    let rest = if let Some(r) = s.strip_prefix("hf://datasets/") {
        r
    } else if let Some((_, r)) = s.split_once("huggingface.co/datasets/") {
        r
    } else {
        s
    };
    let mut parts = rest.split('/');
    let owner = parts.next().filter(|o| !o.is_empty())?;
    let name_rev = parts.next().filter(|n| !n.is_empty())?;
    let (name, mut rev) = match name_rev.split_once('@') {
        Some((n, r)) => (n, Some(r.to_string())),
        None => (name_rev, None),
    };
    if name.is_empty() || owner.contains(':') {
        return None;
    }
    // The web address names its revision as `/tree/{revision}/...`.
    if rev.is_none() && parts.next() == Some("tree") {
        rev = parts.next().map(str::to_string);
    }
    Some(with_revision(&format!("{owner}/{name}"), rev.as_deref()))
}

/// `repo` with `@revision` added when the revision is not the default.
pub fn with_revision(repo: &str, revision: Option<&str>) -> String {
    match revision
        .map(str::trim)
        .filter(|r| !r.is_empty() && *r != MAIN)
    {
        // A `/` in a revision (`refs/convert/parquet`) would read as a path.
        Some(r) => format!("{repo}@{}", r.replace('/', "%2F")),
        None => repo.to_string(),
    }
}

/// `owner/name[@revision]` split into the repository and its revision
/// (`main` when none is named). `~parquet` is the Hub's short name for the
/// Parquet copy it keeps of most datasets.
pub fn split_dataset(bucket: &str) -> (String, String) {
    let (repo, rev) = match bucket.split_once('@') {
        Some((repo, rev)) if !rev.is_empty() => (repo, rev),
        Some((repo, _)) => (repo, MAIN),
        None => (bucket, MAIN),
    };
    let rev = match rev {
        "~parquet" => "refs/convert/parquet",
        other => other,
    };
    let rev = percent_encoding::percent_decode_str(rev)
        .decode_utf8_lossy()
        .to_string();
    (repo.to_string(), rev)
}

/// One entry of the Hub's tree listing.
#[derive(Debug, Deserialize)]
struct TreeItem {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    #[serde(default)]
    size: Option<u64>,
    /// Large files live in LFS (or Xet); their real size is here.
    #[serde(default)]
    lfs: Option<LfsInfo>,
}

#[derive(Debug, Deserialize)]
struct LfsInfo {
    #[serde(default)]
    size: Option<u64>,
}

impl TreeItem {
    fn entry(self) -> ObjectEntry {
        let is_prefix = self.kind == "directory";
        let name = self
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&self.path)
            .to_string();
        let size = if is_prefix {
            None
        } else {
            self.lfs.and_then(|l| l.size).or(self.size)
        };
        ObjectEntry {
            name,
            key: if is_prefix {
                format!("{}/", self.path)
            } else {
                self.path
            },
            is_prefix,
            size,
            modified: None,
            etag: None,
            version: None,
        }
    }
}

/// The next page's address from a `Link` header, if the listing has one.
fn next_page(link: Option<&str>) -> Option<String> {
    link?.split(',').find_map(|part| {
        let (url, params) = part.split_once(';')?;
        params.contains("rel=\"next\"").then(|| {
            url.trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_string()
        })
    })
}

/// A [`CloudProvider`] over one dataset repository at one revision.
pub struct HuggingFaceProvider {
    endpoint: String,
    repo: String,
    revision: String,
    token: Option<String>,
    agent: ureq::Agent,
}

/// The provider for a connection: `bucket` names the dataset, `endpoint` a
/// mirror (else `HF_ENDPOINT`, else the Hub), `token` is optional.
pub fn build_huggingface_provider(
    conn: &super::CloudConnection,
    creds: &super::ProviderCreds,
) -> Result<HuggingFaceProvider> {
    let (repo, revision) = split_dataset(conn.bucket.trim());
    if !repo.contains('/') {
        bail!("a Hugging Face dataset is named owner/name, not '{repo}'");
    }
    let endpoint = conn
        .endpoint
        .clone()
        .filter(|e| !e.trim().is_empty())
        .or_else(|| std::env::var("HF_ENDPOINT").ok())
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string())
        .trim()
        .trim_end_matches('/')
        .to_string();
    let token = match creds {
        super::ProviderCreds::Password(t) if !t.trim().is_empty() => Some(t.trim().to_string()),
        _ => None,
    };
    Ok(HuggingFaceProvider {
        endpoint,
        repo,
        revision,
        token,
        agent: ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(concat!("octa/", env!("CARGO_PKG_VERSION")))
            .build()
            .into(),
    })
}

/// A token from the environment, as the Hub's own tools read it.
pub fn token_from_env() -> Option<String> {
    std::env::var("HF_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())
}

impl HuggingFaceProvider {
    fn path_part(path: &str) -> String {
        path.trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .map(|s| format!("/{}", utf8_percent_encode(s, SEGMENT)))
            .collect()
    }

    fn repo_part(&self) -> String {
        Self::path_part(&self.repo)
    }

    fn tree_url(&self, prefix: &str, recursive: bool) -> String {
        format!(
            "{}/api/datasets{}/tree/{}{}?recursive={recursive}&expand=false",
            self.endpoint,
            self.repo_part(),
            utf8_percent_encode(&self.revision, SEGMENT),
            Self::path_part(prefix),
        )
    }

    fn file_url(&self, key: &str) -> String {
        format!(
            "{}/datasets{}/resolve/{}{}",
            self.endpoint,
            self.repo_part(),
            utf8_percent_encode(&self.revision, SEGMENT),
            Self::path_part(key),
        )
    }

    fn request(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>> {
        // A name of `..` in a listing would climb out of the dataset.
        let path = url.split(['?', '#']).next().unwrap_or(url);
        if path.split('/').any(|s| s == "." || s == "..") {
            bail!("Octa does not open {path}. A part of a path cannot be named . or ..");
        }
        let mut req = self.agent.get(url);
        // The token is for this endpoint only, wherever a listing's link to
        // its next page leads.
        let own = url
            .strip_prefix(&self.endpoint)
            .is_some_and(|rest| rest.starts_with('/'));
        if let Some(t) = self.token.as_ref().filter(|_| own) {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        let mut resp = req
            .call()
            .with_context(|| format!("Octa could not reach Hugging Face at {}", self.endpoint))?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(resp);
        }
        let said = resp
            .body_mut()
            .read_to_string()
            .ok()
            .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
            .and_then(|v| v["error"].as_str().map(str::to_string));
        let why = match (status, self.token.is_some()) {
            (401 | 403, false) => format!(
                "Hugging Face did not let Octa read {}. A private or gated dataset needs a token in the connection.",
                self.repo
            ),
            (401 | 403, true) => format!(
                "Hugging Face refused the token for {}. Check that it may read this dataset, and accept a gated dataset's terms on its page.",
                self.repo
            ),
            (404, _) => format!(
                "Hugging Face has no dataset {} at revision {}, or no such file in it.",
                self.repo, self.revision
            ),
            _ => format!("Hugging Face answered {status} for {}.", self.repo),
        };
        match said {
            Some(said) => bail!("{why}\n{said}"),
            None => bail!("{why}"),
        }
    }

    /// Every page of a tree listing, handed to `each` as it arrives; `each`
    /// returns false to stop early.
    fn tree_pages(
        &self,
        prefix: &str,
        recursive: bool,
        each: &mut dyn FnMut(Vec<TreeItem>) -> bool,
    ) -> Result<()> {
        let mut url = Some(self.tree_url(prefix, recursive));
        while let Some(current) = url.take() {
            let mut resp = self.request(&current)?;
            url = next_page(resp.headers().get("link").and_then(|v| v.to_str().ok()));
            let items: Vec<TreeItem> = resp
                .body_mut()
                .with_config()
                .limit(256 * 1024 * 1024)
                .read_json()
                .context("reading the Hugging Face file listing")?;
            if !each(items) {
                break;
            }
        }
        Ok(())
    }
}

impl CloudProvider for HuggingFaceProvider {
    fn list(&self, prefix: &str) -> Result<Vec<ObjectEntry>> {
        let mut out = Vec::new();
        self.tree_pages(prefix, false, &mut |items| {
            out.extend(items.into_iter().map(TreeItem::entry));
            true
        })?;
        Ok(out)
    }

    fn list_recursive(&self, prefix: &str, cap: usize) -> Result<(Vec<ObjectEntry>, bool)> {
        self.list_recursive_until(prefix, cap, &AtomicBool::new(false))
    }

    fn list_recursive_until(
        &self,
        prefix: &str,
        cap: usize,
        stop: &AtomicBool,
    ) -> Result<(Vec<ObjectEntry>, bool)> {
        let mut out = Vec::new();
        let mut truncated = false;
        self.tree_pages(prefix, true, &mut |items| {
            for e in items.into_iter().map(TreeItem::entry) {
                if e.is_prefix {
                    continue;
                }
                if out.len() >= cap {
                    truncated = true;
                    return false;
                }
                out.push(e);
            }
            if stop.load(Ordering::Relaxed) {
                truncated = true;
                return false;
            }
            true
        })?;
        Ok((out, truncated))
    }

    fn get(&self, key: &str) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.get_streaming(key, &mut |chunk| {
            out.extend_from_slice(chunk);
            Ok(())
        })?;
        Ok(out)
    }

    fn get_streaming(
        &self,
        key: &str,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut resp = self.request(&self.file_url(key))?;
        let mut reader = resp.body_mut().as_reader();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = reader
                .read(&mut buf)
                .with_context(|| format!("downloading {key} from Hugging Face"))?;
            if n == 0 {
                return Ok(());
            }
            on_chunk(&buf[..n])?;
        }
    }

    fn put(&self, _key: &str, _bytes: Vec<u8>) -> Result<()> {
        bail!("{READ_ONLY}")
    }

    fn delete(&self, _key: &str) -> Result<()> {
        bail!("{READ_ONLY}")
    }

    fn copy(&self, _from: &str, _to: &str) -> Result<()> {
        bail!("{READ_ONLY}")
    }

    fn copies_on_server(&self) -> bool {
        false
    }

    fn put_streaming(&self, _key: &str) -> Result<Box<dyn CloudUpload + '_>> {
        bail!("{READ_ONLY}")
    }
}

#[cfg(test)]
#[path = "huggingface_tests.rs"]
mod tests;
