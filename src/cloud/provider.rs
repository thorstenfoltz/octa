//! The sync `CloudProvider` trait and an `object_store`-backed implementation.
//!
//! `object_store`'s trait is async; [`ObjectStoreProvider`] runs each call to
//! completion on the shared [`crate::cloud::runtime`] so the rest of octa stays
//! sync. `list` uses `list_with_delimiter` (one directory level: sub-prefixes
//! become folders, objects become files with size + last-modified), which is
//! what the browser needs per node expansion.

use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
// `ObjectStoreExt` provides the `dyn`-compatible `get`/`put` over a trait
// object; the core `ObjectStore` trait's versions are RPITIT and not callable
// through `Arc<dyn ObjectStore>`.
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, path::Path as ObjPath};

use super::runtime;
use super::versions::{NO_VERSIONS, ObjectVersion, Versioning};

/// One entry in a cloud listing: a folder (prefix) or a file (object).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectEntry {
    /// Display name (last path segment), e.g. `file.parquet` or `subdir`.
    pub name: String,
    /// Full key from the bucket root, e.g. `path/to/file.parquet`. For a
    /// folder this ends with `/`.
    pub key: String,
    /// True for a folder (common prefix), false for a file (object).
    pub is_prefix: bool,
    /// Object size in bytes (files only).
    pub size: Option<u64>,
    /// Last-modified timestamp (files only).
    pub modified: Option<DateTime<Utc>>,
    /// Provider ETag (files only, where the backend returns one).
    pub etag: Option<String>,
    /// Object version id (files only; versioned buckets only).
    pub version: Option<String>,
}

/// Sync interface every cloud provider implements. `prefix` and `key` are
/// keys relative to the bucket root (`""` = bucket root).
pub trait CloudProvider: Send + Sync {
    /// List one directory level under `prefix`.
    fn list(&self, prefix: &str) -> Result<Vec<ObjectEntry>>;
    /// List *everything* under `prefix` (recursive, flat: no folder entries),
    /// stopping after `cap` objects. The bool is true when the cap was hit.
    fn list_recursive(&self, prefix: &str, cap: usize) -> Result<(Vec<ObjectEntry>, bool)> {
        let _ = (prefix, cap);
        anyhow::bail!("recursive listing is not supported by this provider")
    }
    /// [`Self::list_recursive`] that also stops, reporting truncated, as soon
    /// as `stop` is raised. The sidebar search's Cancel uses it: a big bucket
    /// is one long stream, and waiting for it to end is not cancelling.
    fn list_recursive_until(
        &self,
        prefix: &str,
        cap: usize,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<(Vec<ObjectEntry>, bool)> {
        let _ = stop;
        self.list_recursive(prefix, cap)
    }
    /// The object `key`, `None` when it is not there. Object stores and SFTP
    /// ask for it alone; the default lists its folder.
    fn find(&self, key: &str) -> Result<Option<ObjectEntry>> {
        let parent = key.rfind('/').map_or("", |i| &key[..=i]);
        Ok(self
            .list(parent)?
            .into_iter()
            .find(|e| !e.is_prefix && e.key == key))
    }
    /// Whether the object `key` is there.
    fn exists(&self, key: &str) -> Result<bool> {
        Ok(self.find(key)?.is_some())
    }
    /// Download an object's full bytes.
    fn get(&self, key: &str) -> Result<Vec<u8>>;
    /// Upload bytes to `key` (overwrites).
    fn put(&self, key: &str, bytes: Vec<u8>) -> Result<()>;
    /// Delete one object. Deleting a key that is not there is **not** an error
    /// on most backends, and we do not make it one.
    fn delete(&self, key: &str) -> Result<()>;
    /// Copy `from` to `to` **inside this store**, server-side where the backend
    /// supports it (S3/Azure/GCS all do), so the bytes never travel through
    /// this process. Overwrites `to`.
    fn copy(&self, from: &str, to: &str) -> Result<()>;

    /// [`Self::copy`] for one object that may be big: a store that copies a
    /// big object in parts runs `parallel` of them at a time (S3 over 5 GiB,
    /// see `s3_copy`). Every other store copies as usual.
    fn copy_in_parts(&self, from: &str, to: &str, parallel: usize) -> Result<()> {
        let _ = parallel;
        self.copy(from, to)
    }

    /// Whether [`Self::copy`] runs on the server. SFTP has no copy, so its
    /// `copy` streams the bytes through Octa and says no here.
    fn copies_on_server(&self) -> bool {
        true
    }

    /// The store this provider reaches, as [`CloudConnection::store_name`]
    /// names it. Two providers with the same name copy between each other on
    /// the server; `None` (a provider built without a connection) is never
    /// taken for another store, so a copy from it streams.
    ///
    /// [`CloudConnection::store_name`]: super::CloudConnection::store_name
    fn store_name(&self) -> Option<&str> {
        None
    }

    /// This provider as an `object_store` one, for a copy between two stores
    /// of one provider that the provider runs (`server_copy`).
    fn as_object_store(&self) -> Option<&ObjectStoreProvider> {
        None
    }

    /// Move `from` to `to` inside this store, overwriting `to`. The default is
    /// the copy + delete every object store needs; SFTP overrides it with the
    /// server's own rename, which moves no bytes.
    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.copy(from, to)?;
        self.delete(from)
    }

    /// Read `key` in blocks, handing each to `on_chunk`, so a large object
    /// never has to exist in memory in one piece.
    ///
    /// The default implementation is the honest non-streaming one (a single
    /// chunk holding the whole object); [`ObjectStoreProvider`] overrides it.
    fn get_streaming(
        &self,
        key: &str,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        on_chunk(&self.get(key)?)
    }

    /// Begin an upload that accepts the object in blocks. Mirrors
    /// [`Self::get_streaming`] on the write side.
    ///
    /// No default: a buffered fallback would have to hold `&dyn Self`, and
    /// silently reverting to "read it all into memory" is exactly the failure
    /// mode streaming exists to avoid.
    fn put_streaming(&self, key: &str) -> Result<Box<dyn CloudUpload + '_>>;

    /// [`Self::put_streaming`] with up to `parallel` blocks on their way at
    /// once. Only a multipart upload can send parts side by side; a file
    /// server writes its file in order, so the default ignores the number.
    fn put_streaming_parallel(
        &self,
        key: &str,
        parallel: usize,
    ) -> Result<Box<dyn CloudUpload + '_>> {
        let _ = parallel;
        self.put_streaming(key)
    }

    /// The stored versions of `key`, newest first. Only a bucket with
    /// versioning on keeps any; every other store says so.
    fn versions(&self, key: &str) -> Result<Vec<ObjectVersion>> {
        let _ = key;
        anyhow::bail!(NO_VERSIONS)
    }

    /// The bytes of one stored version of `key`, by its id from
    /// [`Self::versions`].
    fn get_version(&self, key: &str, id: &str) -> Result<Vec<u8>> {
        let _ = (key, id);
        anyhow::bail!(NO_VERSIONS)
    }
}

/// An in-progress streaming upload. Dropping one without calling
/// [`CloudUpload::finish`] abandons it, and the parts sent are removed.
pub trait CloudUpload {
    /// Append one block. Blocks should be at least 5 MiB for S3-compatible
    /// stores, which is what [`COPY_CHUNK_BYTES`] is sized for.
    fn write_chunk(&mut self, bytes: Vec<u8>) -> Result<()>;
    /// Finish the upload and make the object visible.
    fn finish(self: Box<Self>) -> Result<()>;
}

/// Block size for streaming copies: 8 MiB, comfortably over the 5 MiB
/// minimum part size S3-compatible stores impose on all but the last part.
pub const COPY_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// Copy one object between two (possibly different) providers without holding
/// it in memory: the source is read in blocks and each block is handed straight
/// to a multipart upload on the destination.
///
/// For a copy *within* one store call [`CloudProvider::copy`] instead; that is
/// server-side and moves no bytes at all. Up to `parallel` blocks are uploaded
/// while the next is read.
pub fn copy_across(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    parallel: usize,
    watch: &super::ops::Watch,
) -> Result<()> {
    let mut upload = dst.put_streaming_parallel(dst_key, parallel)?;
    // Re-block the source stream to COPY_CHUNK_BYTES: a provider may hand us
    // whatever chunk size its transport produced, and S3 rejects non-final
    // parts under 5 MiB.
    let mut pending: Vec<u8> = Vec::with_capacity(COPY_CHUNK_BYTES);
    let mut stopped = false;
    let mut sink = |chunk: &[u8]| -> Result<()> {
        if watch.stopping() {
            // The upload is given up when it is dropped unfinished.
            stopped = true;
            return Err(super::ops::Stopped.into());
        }
        watch.add_bytes(chunk.len() as u64);
        pending.extend_from_slice(chunk);
        while pending.len() >= COPY_CHUNK_BYTES {
            let rest = pending.split_off(COPY_CHUNK_BYTES);
            let part = std::mem::replace(&mut pending, rest);
            upload.write_chunk(part)?;
        }
        Ok(())
    };
    let read = src.get_streaming(src_key, &mut sink);
    if stopped {
        return Err(super::ops::Stopped.into());
    }
    read.with_context(|| format!("copying {src_key} to {dst_key}"))?;
    if !pending.is_empty() {
        upload.write_chunk(pending)?;
    }
    upload.finish()
}

/// Upload the local file at `path` to `key`, in [`COPY_CHUNK_BYTES`] blocks,
/// so a file as big as the table it holds never has to fit in memory, up to
/// `parallel` blocks at once. Returns the bytes sent.
pub fn upload_file(
    dst: &dyn CloudProvider,
    path: &std::path::Path,
    key: &str,
    parallel: usize,
) -> Result<u64> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut upload = dst.put_streaming_parallel(key, parallel)?;
    let mut sent = 0u64;
    loop {
        let mut block = Vec::with_capacity(COPY_CHUNK_BYTES);
        (&mut file)
            .take(COPY_CHUNK_BYTES as u64)
            .read_to_end(&mut block)
            .with_context(|| format!("reading {}", path.display()))?;
        if block.is_empty() {
            break;
        }
        sent += block.len() as u64;
        upload.write_chunk(block)?;
    }
    upload.finish()?;
    Ok(sent)
}

/// Recursive listing for stores that can only list one folder at a time
/// (SFTP, and WebDAV, whose servers often refuse `Depth: infinity`). Walks
/// folders depth-first, keeps files only, stops at `cap` or when `stop` rises.
///
/// ponytail: folder symlinks are followed, so a link back up the tree would
/// loop; the depth limit stops it. Track visited real paths if that ever
/// hides files.
pub(crate) fn walk_recursive(
    list: &dyn Fn(&str) -> Result<Vec<ObjectEntry>>,
    prefix: &str,
    cap: usize,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<(Vec<ObjectEntry>, bool)> {
    const MAX_DEPTH: usize = 64;
    let mut out = Vec::new();
    let mut folders = vec![prefix.to_string()];
    while let Some(folder) = folders.pop() {
        for entry in list(&folder)? {
            if out.len() >= cap || stop.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok((out, true));
            }
            if entry.is_prefix {
                if entry.key.matches('/').count() <= MAX_DEPTH {
                    folders.push(entry.key);
                }
            } else {
                out.push(entry);
            }
        }
    }
    Ok((out, false))
}

/// A [`CloudProvider`] backed by any `object_store` implementation
/// (S3/Azure/GCS in production, InMemory/LocalFileSystem in tests).
pub struct ObjectStoreProvider {
    pub(super) store: Arc<dyn ObjectStore>,
    /// How to list versions; `None` for stores that keep none.
    pub(super) versioning: Option<Versioning>,
    /// See [`CloudProvider::store_name`].
    store_name: Option<String>,
}

impl ObjectStoreProvider {
    pub fn new(store: Arc<dyn ObjectStore>) -> Self {
        Self {
            store,
            versioning: None,
            store_name: None,
        }
    }

    pub(crate) fn with_versioning(mut self, v: Versioning) -> Self {
        self.versioning = Some(v);
        self
    }

    /// Where a signed S3 bucket is, for a copy over 5 GiB. `None` for every
    /// other store and for a public (unsigned) S3 connection.
    pub(crate) fn s3_target(&self) -> Option<super::s3_copy::Target<'_>> {
        match &self.versioning {
            Some(Versioning::S3 {
                store: Some(store),
                base,
                region,
                bucket,
            }) => Some(super::s3_copy::Target {
                store,
                base,
                region,
                bucket,
            }),
            _ => None,
        }
    }

    /// Name the store this provider reaches, see [`CloudProvider::store_name`].
    pub fn with_store_name(mut self, name: String) -> Self {
        self.store_name = Some(name);
        self
    }
}

/// A key as `object_store` addresses it. `ObjPath::from` percent-encodes
/// every byte outside ASCII and characters such as `%` or `{`, so an upload
/// of `Übersicht.csv` became an object named `%C3%9Cbersicht.csv` and an
/// object listed as `dst ä.bin` could not be read (both seen against a real
/// S3 server). `ObjPath::parse` takes the key as written; only a key it
/// refuses (an empty segment, `.` or `..`, a control character) is encoded.
pub(crate) fn obj_path(key: &str) -> ObjPath {
    ObjPath::parse(key).unwrap_or_else(|_| ObjPath::from(key))
}

/// Last path segment of a `/`-delimited key (folder or file name).
fn last_segment(key: &str) -> String {
    key.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

impl CloudProvider for ObjectStoreProvider {
    fn store_name(&self) -> Option<&str> {
        self.store_name.as_deref()
    }

    fn list(&self, prefix: &str) -> Result<Vec<ObjectEntry>> {
        let p = if prefix.is_empty() {
            None
        } else {
            Some(obj_path(prefix))
        };
        let result = runtime()
            .block_on(self.store.list_with_delimiter(p.as_ref()))
            .with_context(|| format!("listing cloud prefix {prefix:?}"))?;

        let mut entries = Vec::new();
        for cp in result.common_prefixes {
            let key = format!("{}/", cp.as_ref().trim_end_matches('/'));
            entries.push(ObjectEntry {
                name: last_segment(cp.as_ref()),
                key,
                is_prefix: true,
                size: None,
                modified: None,
                etag: None,
                version: None,
            });
        }
        for meta in result.objects {
            let key = meta.location.as_ref().to_string();
            entries.push(ObjectEntry {
                name: last_segment(&key),
                key,
                is_prefix: false,
                size: Some(meta.size),
                modified: Some(meta.last_modified),
                etag: meta.e_tag.clone(),
                version: meta.version.clone(),
            });
        }
        Ok(entries)
    }

    fn list_recursive(&self, prefix: &str, cap: usize) -> Result<(Vec<ObjectEntry>, bool)> {
        self.list_recursive_until(prefix, cap, &std::sync::atomic::AtomicBool::new(false))
    }

    fn list_recursive_until(
        &self,
        prefix: &str,
        cap: usize,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<(Vec<ObjectEntry>, bool)> {
        use futures_util::TryStreamExt;
        let p = if prefix.is_empty() {
            None
        } else {
            Some(obj_path(prefix))
        };
        runtime()
            .block_on(async {
                let mut stream = self.store.list(p.as_ref());
                let mut out: Vec<ObjectEntry> = Vec::new();
                while let Some(meta) = stream.try_next().await.map_err(anyhow::Error::from)? {
                    if out.len() >= cap || stop.load(std::sync::atomic::Ordering::Relaxed) {
                        return Ok((out, true));
                    }
                    let key = meta.location.as_ref().to_string();
                    out.push(ObjectEntry {
                        name: last_segment(&key),
                        key,
                        is_prefix: false,
                        size: Some(meta.size),
                        modified: Some(meta.last_modified),
                        etag: meta.e_tag.clone(),
                        version: meta.version.clone(),
                    });
                }
                anyhow::Ok((out, false))
            })
            .with_context(|| format!("recursively listing cloud prefix {prefix:?}"))
    }

    fn get(&self, key: &str) -> Result<Vec<u8>> {
        let path = obj_path(key);
        let bytes = runtime()
            .block_on(async {
                let res = self.store.get(&path).await?;
                res.bytes().await
            })
            .with_context(|| format!("downloading cloud object {key}"))?;
        Ok(bytes.to_vec())
    }

    fn find(&self, key: &str) -> Result<Option<ObjectEntry>> {
        match runtime().block_on(self.store.head(&obj_path(key))) {
            Ok(meta) => Ok(Some(ObjectEntry {
                name: last_segment(key),
                key: key.to_string(),
                is_prefix: false,
                size: Some(meta.size),
                modified: Some(meta.last_modified),
                etag: meta.e_tag,
                version: meta.version,
            })),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(e).with_context(|| format!("looking up cloud object {key}")),
        }
    }

    fn put(&self, key: &str, bytes: Vec<u8>) -> Result<()> {
        let path = obj_path(key);
        runtime()
            .block_on(self.store.put(&path, PutPayload::from(bytes)))
            .with_context(|| format!("uploading cloud object {key}"))?;
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<()> {
        let path = obj_path(key);
        match runtime().block_on(self.store.delete(&path)) {
            // The trait's promise: a missing key is not an error. S3 already
            // answers so; WebDAV says 404.
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(e).with_context(|| format!("deleting cloud object {key}")),
        }
    }

    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.copy_in_parts(from, to, 1)
    }

    /// The plain copy first: it is one request, and S3 refuses it only for a
    /// source over 5 GiB, so only a failure costs the extra HEAD that tells.
    fn copy_in_parts(&self, from: &str, to: &str, parallel: usize) -> Result<()> {
        let (from_p, to_p) = (obj_path(from), obj_path(to));
        let plain = runtime()
            .block_on(self.store.copy(&from_p, &to_p))
            .with_context(|| format!("copying cloud object {from} to {to}"));
        let Err(refused) = plain else {
            return Ok(());
        };
        let Some(target) = self.s3_target() else {
            return Err(refused);
        };
        let size = match runtime().block_on(self.store.head(&from_p)) {
            Ok(meta) if meta.size > super::s3_copy::SINGLE_COPY_MAX => meta.size,
            _ => return Err(refused),
        };
        let part = super::s3_copy::part_size(size);
        super::s3_copy::copy(&target, target.bucket, from, to, size, part, parallel)
    }

    fn as_object_store(&self) -> Option<&ObjectStoreProvider> {
        Some(self)
    }

    fn get_streaming(
        &self,
        key: &str,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        use futures_util::TryStreamExt;
        let path = obj_path(key);
        let rt = runtime();
        // One `block_on` per await, never one around the whole loop: `on_chunk`
        // is free to block on the runtime itself (a cross-cloud copy writes
        // each block with a multipart upload), and a `block_on` nested inside
        // another one panics with "Cannot start a runtime from within a
        // runtime". Entering and leaving per chunk keeps the callback outside
        // any runtime context.
        let mut stream = rt
            .block_on(async { self.store.get(&path).await })
            .with_context(|| format!("opening cloud object {key}"))?
            .into_stream();
        loop {
            let next = rt
                .block_on(stream.try_next())
                .with_context(|| format!("streaming cloud object {key}"))?;
            match next {
                Some(bytes) => on_chunk(&bytes)?,
                None => return Ok(()),
            }
        }
    }

    fn versions(&self, key: &str) -> Result<Vec<ObjectVersion>> {
        match &self.versioning {
            Some(v) => v.list(key),
            None => anyhow::bail!(NO_VERSIONS),
        }
    }

    fn get_version(&self, key: &str, id: &str) -> Result<Vec<u8>> {
        if self.versioning.is_none() {
            anyhow::bail!(NO_VERSIONS);
        }
        let path = obj_path(key);
        let opts = object_store::GetOptions {
            version: Some(id.to_string()),
            ..Default::default()
        };
        let bytes = runtime()
            .block_on(async { self.store.get_opts(&path, opts).await?.bytes().await })
            .with_context(|| format!("downloading version {id} of cloud object {key}"))?;
        Ok(bytes.to_vec())
    }

    fn put_streaming(&self, key: &str) -> Result<Box<dyn CloudUpload + '_>> {
        self.put_streaming_parallel(key, 1)
    }

    fn put_streaming_parallel(
        &self,
        key: &str,
        parallel: usize,
    ) -> Result<Box<dyn CloudUpload + '_>> {
        let path = obj_path(key);
        let upload = runtime()
            .block_on(self.store.put_multipart(&path))
            .with_context(|| format!("starting a multipart upload to {key}"))?;
        Ok(Box::new(MultipartCloudUpload {
            upload,
            key: key.to_string(),
            parallel: parallel.max(1),
            parts: std::collections::VecDeque::new(),
            finished: false,
        }))
    }
}

/// Streaming upload backed by `object_store`'s multipart API. Each
/// `write_chunk` is one part, sent in the background with at most `parallel`
/// on their way (each part's number is fixed when it is handed over, so the
/// order they arrive in does not matter); `finish` waits for them and
/// completes the upload. Dropped before that worked (a part failed, the source
/// broke off, the completion was refused), it gives the upload up: S3 would
/// otherwise keep the parts sent, and bill them, until a lifecycle rule
/// removes them.
struct MultipartCloudUpload {
    upload: Box<dyn object_store::MultipartUpload>,
    key: String,
    parallel: usize,
    parts: std::collections::VecDeque<tokio::task::JoinHandle<object_store::Result<()>>>,
    finished: bool,
}

impl MultipartCloudUpload {
    /// Wait for the oldest part on its way.
    fn wait_one(&mut self) -> Result<()> {
        let Some(part) = self.parts.pop_front() else {
            return Ok(());
        };
        runtime()
            .block_on(part)
            .context("a part upload stopped")?
            .with_context(|| format!("uploading a part of {}", self.key))
    }
}

impl Drop for MultipartCloudUpload {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        for part in self.parts.drain(..) {
            part.abort();
        }
        let _ = runtime().block_on(self.upload.abort());
    }
}

impl CloudUpload for MultipartCloudUpload {
    fn write_chunk(&mut self, bytes: Vec<u8>) -> Result<()> {
        while self.parts.len() >= self.parallel {
            self.wait_one()?;
        }
        let part = self.upload.put_part(PutPayload::from(bytes));
        self.parts.push_back(runtime().spawn(part));
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<()> {
        while !self.parts.is_empty() {
            self.wait_one()?;
        }
        runtime()
            .block_on(self.upload.complete())
            .with_context(|| format!("completing the upload of {}", self.key))?;
        self.finished = true;
        Ok(())
    }
}

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
