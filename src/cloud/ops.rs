//! Copy / move / delete over cloud object storage, for one object or a whole
//! prefix ("folder").
//!
//! Object stores have no folders and no rename: a "folder" is a shared key
//! prefix, and moving one means copying every object under it and then deleting
//! the originals. This module is the one place that knows that, so the sidebar,
//! the MCP tools and the CLI all behave identically.
//!
//! Two copy paths, picked by `same_store`:
//!
//! - **Within one store** (same connection and bucket): `CloudProvider::copy`,
//!   which the backend performs server-side. No bytes reach this process, so a
//!   100 GB object costs one API call.
//! - **Across stores** (a different connection, possibly a different provider):
//!   [`provider::copy_across`], which streams the object in 8 MiB blocks
//!   straight into a multipart upload. Memory stays flat regardless of size.
//!
//! Everything here is pure plumbing over [`CloudProvider`]; permission checks
//! (the connection's own `allow_writes`) belong to the
//! callers, which know which connection a provider came from.
//!
//! A folder's objects are worked through `parallel` at a time (the
//! connection's own number, else the Settings one); 1 is the old one-by-one
//! loop exactly. A folder move deletes each object at the source as soon as it
//! has arrived, so a stopped one, run again, has only the rest left to move.
//! A folder copy leaves out what the destination already holds
//! unchanged ([`unchanged`]), so running a stopped one again goes on where it
//! stopped; that is why a folder has no object limit any more (it had 10,000).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use anyhow::{Result, bail};

use super::provider::{self, CloudProvider, ObjectEntry};

/// What a copy / move / delete actually did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransferReport {
    /// Objects successfully copied / moved / deleted.
    pub objects: usize,
    /// Total bytes, as reported by the listing. `0` for a single-object
    /// operation, where no listing is done.
    pub bytes: u64,
    /// True when the backend did the copy itself and no bytes travelled
    /// through this process.
    pub server_side: bool,
    /// Objects of a folder copy the destination already held unchanged, left
    /// out (not counted in `objects`).
    pub skipped: usize,
    /// It was asked to stop and did, with something left to do.
    pub stopped: bool,
}

/// Shared with a running copy, move or delete: how far it is, and the wish to
/// stop it. Both ways of copying report here. A streamed object stops between
/// two blocks and leaves nothing behind; one the provider copies itself is
/// finished first, since its copy is one request.
#[derive(Debug, Default)]
pub struct Watch {
    stop: AtomicBool,
    objects: AtomicUsize,
    bytes: AtomicU64,
}

impl Watch {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    /// Objects finished and bytes copied so far.
    pub fn so_far(&self) -> (usize, u64) {
        let bytes = self.bytes.load(Ordering::Relaxed);
        (self.objects.load(Ordering::Relaxed), bytes)
    }
    pub(crate) fn add_bytes(&self, n: u64) {
        self.bytes.fetch_add(n, Ordering::Relaxed);
    }
}

/// Why a streamed object ended early: [`Watch::stop`], not a failure.
#[derive(Debug)]
pub(crate) struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}
impl std::error::Error for Stopped {}

/// What a copy or move would do, looked up before it starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransferPlan {
    /// Objects to copy, and their size as far as the server gives it.
    pub objects: usize,
    pub bytes: u64,
    /// Left out by a copy, being there unchanged.
    pub skipped: usize,
    /// Different objects at the destination that would be overwritten.
    pub replaced: usize,
    /// The destination could not be looked at, so `replaced` says nothing.
    pub unchecked: bool,
    /// Bytes go through this process. When not, the provider copies, unless
    /// it turns out that the sign-in may not read the source.
    pub streamed: bool,
}

impl TransferPlan {
    /// Several sources of one job, together.
    pub fn add(&mut self, other: &TransferPlan) {
        self.objects += other.objects;
        self.bytes += other.bytes;
        self.skipped += other.skipped;
        self.replaced += other.replaced;
        self.unchecked |= other.unchecked;
        self.streamed |= other.streamed;
    }
}

/// Whether `key` names a prefix (folder) rather than a single object.
pub fn is_prefix(key: &str) -> bool {
    key.is_empty() || key.ends_with('/')
}

/// Destination key for `src_key` when `src_root` is being copied to `dst_root`.
///
/// Pure so the mapping is testable without a backend: this is where a folder
/// move silently flattening or duplicating a path segment would show up.
pub fn map_key(src_root: &str, dst_root: &str, src_key: &str) -> String {
    let rel = src_key.strip_prefix(src_root).unwrap_or(src_key);
    let dst = dst_root.trim_end_matches('/');
    let rel = rel.trim_start_matches('/');
    if dst.is_empty() {
        rel.to_string()
    } else if rel.is_empty() {
        dst.to_string()
    } else {
        format!("{dst}/{rel}")
    }
}

/// Destination key for one source among several being copied into the same
/// target folder: the source keeps its own name under `dst_prefix`.
///
/// Separate from [`map_key`], which re-creates a *tree* under the target. When
/// the user picked five files out of different folders, the thing they meant is
/// five files side by side in the destination, not five rebuilt paths.
pub fn dest_in_folder(dst_prefix: &str, src_key: &str) -> String {
    let name = src_key
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(src_key);
    let dst = dst_prefix.trim_end_matches('/');
    if dst.is_empty() {
        name.to_string()
    } else {
        format!("{dst}/{name}")
    }
}

/// The name each of `src_keys` gets when all go into one folder: its own, with
/// `_2`, `_3`, ... before the ending when an earlier one has it already.
/// `jan/report.csv` and `feb/report.csv` both went to `all/report.csv`, and a
/// move then deleted both sources with one file left.
pub fn names_in_folder<'a>(src_keys: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut used = HashSet::new();
    src_keys
        .map(|key| {
            let name = dest_in_folder("", key);
            // A leading dot is part of the name (`.env`), not an ending.
            let dot = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
            let (stem, ending) = name.split_at(dot);
            crate::data::unique_file_name(stem, ending, &mut used)
        })
        .collect()
}

/// Whether `src` and `dst` reach the same store, so the server can copy
/// between them: the same provider, or two that name the same store
/// ([`CloudProvider::store_name`]). Decided here for every caller: the GUI,
/// CLI and MCP each compared kind and bucket alone, which took two Azure
/// accounts with a container of the same name for one store.
pub fn same_store(src: &dyn CloudProvider, dst: &dyn CloudProvider) -> bool {
    std::ptr::addr_eq(
        src as *const dyn CloudProvider,
        dst as *const dyn CloudProvider,
    ) || matches!((src.store_name(), dst.store_name()), (Some(a), Some(b)) if a == b)
}

/// Refuse a copy/move that would write into its own source. Copying `a/` into
/// `a/b/` would keep discovering the objects it just wrote on a backend that
/// lists lazily, and even where it terminates the result is not what anyone
/// meant.
fn check_not_nested(same_store: bool, src: &str, dst: &str) -> Result<()> {
    if !same_store {
        return Ok(());
    }
    let (s, d) = (src.trim_end_matches('/'), dst.trim_end_matches('/'));
    if s == d {
        bail!("source and destination are the same object");
    }
    if is_prefix(src) && (d == s || d.starts_with(&format!("{s}/"))) {
        bail!("cannot copy a folder into itself ({src} -> {dst})");
    }
    Ok(())
}

/// Refuse a folder whose objects would land on one another: `a/` moved to the
/// top of its bucket puts `a/a/x` where `a/x` still is, so one of the two
/// would be lost, whichever goes first.
fn check_no_overlap(
    same_store: bool,
    objects: &[ObjectEntry],
    src_root: &str,
    dst_root: &str,
) -> Result<()> {
    if !same_store {
        return Ok(());
    }
    let sources: HashSet<&str> = objects.iter().map(|o| o.key.as_str()).collect();
    for o in objects {
        let to = map_key(src_root, dst_root, &o.key);
        if sources.contains(to.as_str()) {
            bail!(
                "{} would overwrite {to}, which is in the same folder",
                o.key
            );
        }
    }
    Ok(())
}

/// Run `one` over every object, `parallel` at a time. The first failure in
/// listing order is the answer, and objects not started by then are left
/// alone, as the one-by-one loop left them. A stop leaves the rest alone too,
/// and is no failure. `one` says whether the provider did it. Returns the
/// count and bytes done, and whether the provider did them all.
fn each_object(
    objects: &[ObjectEntry],
    parallel: usize,
    watch: &Watch,
    one: impl Fn(&str) -> Result<bool> + Sync,
) -> Result<(usize, u64, bool)> {
    let failed = AtomicBool::new(false);
    let results = super::run_in_parallel(objects, parallel, |o| {
        if failed.load(Ordering::Relaxed) || watch.stopping() {
            return None;
        }
        let done = one(&o.key);
        match &done {
            Ok(by_provider) => {
                watch.objects.fetch_add(1, Ordering::Relaxed);
                // Streamed blocks were counted as they went.
                if *by_provider {
                    watch.add_bytes(o.size.unwrap_or(0));
                }
            }
            Err(e) if e.is::<Stopped>() => return None,
            Err(_) => failed.store(true, Ordering::Relaxed),
        }
        Some(done)
    });
    let (mut count, mut bytes, mut all_by_provider) = (0, 0, true);
    for (o, result) in objects.iter().zip(results) {
        match result {
            Some(Some(Ok(by_provider))) => {
                all_by_provider &= by_provider;
                count += 1;
                bytes += o.size.unwrap_or(0);
            }
            Some(Some(Err(e))) => return Err(e),
            // Not started, or not finished, after a failure or a stop.
            Some(None) => {}
            None => bail!("the worker handling {} stopped", o.key),
        }
    }
    Ok((count, bytes, all_by_provider))
}

/// Every object under `prefix`, however many.
fn list_all(provider: &dyn CloudProvider, prefix: &str) -> Result<Vec<ObjectEntry>> {
    let (entries, _) = provider.list_recursive(prefix, usize::MAX)?;
    Ok(entries.into_iter().filter(|e| !e.is_prefix).collect())
}

/// Whether `there` already holds what `from` holds: the same size, written
/// after `from` last changed, as `aws s3 sync` decides. Only a copy asks this,
/// never a move: the guess can be wrong, and a move deletes. Checksums are no
/// help here: an ETag is each store's own (Azure's and Google's say nothing
/// about the bytes, a streamed copy gets a new one).
pub(crate) fn unchanged(from: &ObjectEntry, there: &ObjectEntry) -> bool {
    from.size.is_some()
        && from.size == there.size
        && matches!((from.modified, there.modified), (Some(a), Some(b)) if b >= a)
}

/// What the destination folder already holds, by key. Nothing when it cannot
/// be listed (an SFTP folder that does not exist yet): then every object is
/// copied, as before.
fn already_there(dst: &dyn CloudProvider, dst_key: &str) -> HashMap<String, ObjectEntry> {
    list_there(dst, dst_key).unwrap_or_else(|e| {
        tracing::debug!("could not list {dst_key:?} at the destination, copying all: {e:#}");
        HashMap::new()
    })
}

fn list_there(dst: &dyn CloudProvider, dst_key: &str) -> Result<HashMap<String, ObjectEntry>> {
    let prefix = match dst_key.trim_end_matches('/') {
        "" => String::new(),
        d => format!("{d}/"),
    };
    // ponytail: a copy into the top of a bucket lists the whole bucket once.
    let found = list_all(dst, &prefix)?;
    Ok(found.into_iter().map(|e| (e.key.clone(), e)).collect())
}

/// Whether a lookup failed because there is nothing there: a file server
/// refuses to list a folder that does not exist yet.
fn is_missing(e: &anyhow::Error) -> bool {
    let text = format!("{e:#}").to_lowercase();
    ["no such file", "not found", "notfound", "404"]
        .iter()
        .any(|m| text.contains(m))
}

/// What [`copy`] (or [`move_`], when `moving`) would do now, for a summary
/// before it starts. Lists both sides and copies nothing.
pub fn plan(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    moving: bool,
) -> Result<TransferPlan> {
    let same_store = same_store(src, dst);
    check_not_nested(same_store, src_key, dst_key)?;
    let mut plan = TransferPlan {
        streamed: match same_store {
            // A move inside one store is a rename.
            true => !moving && !src.copies_on_server(),
            false => !super::server_copy::offered(src, dst),
        },
        ..Default::default()
    };
    let (objects, there) = if is_prefix(src_key) {
        let listed = list_all(src, src_key)?;
        check_no_overlap(same_store, &listed, src_key, dst_key)?;
        (listed, list_there(dst, dst_key))
    } else {
        let found = src.find(src_key)?;
        let Some(found) = found else {
            bail!("{src_key} is not there any more");
        };
        let there = dst.find(dst_key);
        let there = there.map(|t| t.into_iter().map(|e| (dst_key.to_string(), e)).collect());
        (vec![found], there)
    };
    let there = there.unwrap_or_else(|e| {
        plan.unchecked = !is_missing(&e);
        HashMap::new()
    });
    for o in &objects {
        let to = match is_prefix(src_key) {
            true => map_key(src_key, dst_key, &o.key),
            false => dst_key.to_string(),
        };
        match there.get(&to) {
            // As `copy` decides: only a folder's copy leaves anything out.
            Some(t) if !moving && is_prefix(src_key) && unchanged(o, t) => {
                plan.skipped += 1;
                continue;
            }
            Some(_) => plan.replaced += 1,
            None => {}
        }
        plan.objects += 1;
        plan.bytes += o.size.unwrap_or(0);
    }
    Ok(plan)
}

/// Copy one object or a whole prefix from `src` to `dst`.
///
/// Within one store ([`same_store`]) the server copies and the nesting check
/// applies. Between two stores of one provider the provider copies when the
/// destination's sign-in may read the source ([`server_copy`]); otherwise the
/// bytes are streamed.
///
/// [`server_copy`]: super::server_copy
pub fn copy(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    parallel: usize,
) -> Result<TransferReport> {
    copy_watched(src, src_key, dst, dst_key, parallel, &Watch::default())
}

/// [`copy`], reporting to `watch` and stopping when it says so.
pub fn copy_watched(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    parallel: usize,
    watch: &Watch,
) -> Result<TransferReport> {
    let same_store = same_store(src, dst);
    check_not_nested(same_store, src_key, dst_key)?;

    if !is_prefix(src_key) {
        return single(watch, || {
            copy_one(src, src_key, dst, dst_key, same_store, parallel, watch)
        });
    }

    let listed = list_all(src, src_key)?;
    check_no_overlap(same_store, &listed, src_key, dst_key)?;
    let there = already_there(dst, dst_key);
    let (skipped, objects): (Vec<_>, Vec<_>) = listed.into_iter().partition(|o| {
        there
            .get(&map_key(src_key, dst_key, &o.key))
            .is_some_and(|t| unchanged(o, t))
    });
    let wanted = objects.len();
    let (objects, bytes, by_provider) = each_object(&objects, parallel, watch, |key| {
        // ponytail: the objects already run `parallel` at a time, so each
        // copies its parts one by one; a folder holding one huge object
        // waits on that one. Share the number out if that ever matters.
        copy_one(
            src,
            key,
            dst,
            &map_key(src_key, dst_key, key),
            same_store,
            1,
            watch,
        )
    })?;
    let server_side = match objects {
        0 => same_store && src.copies_on_server(),
        _ => by_provider,
    };
    Ok(TransferReport {
        objects,
        bytes,
        server_side,
        skipped: skipped.len(),
        stopped: objects < wanted,
    })
}

/// The report on one object, done by `one` (which says whether the provider
/// did it).
fn single(watch: &Watch, one: impl FnOnce() -> Result<bool>) -> Result<TransferReport> {
    let outcome = match watch.stopping() {
        true => Err(Stopped.into()),
        false => one(),
    };
    let server_side = match outcome {
        Err(e) if e.is::<Stopped>() => {
            return Ok(TransferReport {
                stopped: true,
                ..Default::default()
            });
        }
        outcome => outcome?,
    };
    watch.objects.fetch_add(1, Ordering::Relaxed);
    Ok(TransferReport {
        objects: 1,
        server_side,
        ..Default::default()
    })
}

fn copy_one(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    same_store: bool,
    parallel: usize,
    watch: &Watch,
) -> Result<bool> {
    // SFTP has no copy of its own, so there the bytes are streamed.
    if same_store && src.copies_on_server() {
        src.copy_in_parts(src_key, dst_key, parallel)?;
        return Ok(true);
    }
    match super::server_copy::copy_on_provider(src, src_key, dst, dst_key, parallel) {
        Some(Ok(())) => return Ok(true),
        // Most often the destination's sign-in may not read the source; the
        // bytes then go through Octa, as between two providers.
        Some(Err(e)) => tracing::debug!("the provider did not copy {src_key}, streaming it: {e:#}"),
        None => {}
    }
    provider::copy_across(src, src_key, dst, dst_key, parallel, watch)?;
    Ok(false)
}

/// Whether two lookups found the same content, as far as a server tells: times
/// to the second, and an ETag where it has them.
fn same_content(a: &ObjectEntry, b: &ObjectEntry) -> bool {
    let second = |e: &ObjectEntry| e.modified.map(|m| m.timestamp());
    a.size == b.size && a.etag == b.etag && second(a) == second(b)
}

/// Move one object or a whole prefix: copy, then delete the source, object by
/// object. Each is deleted only after its own copy succeeded, so at every
/// moment an object is whole in at least one of the two places, and a move
/// that stopped goes on with the rest when run again. Deleting the folder at
/// the end instead listed it anew, and took files along that had arrived
/// meanwhile and were never copied. Nothing is left out as [`unchanged`].
///
/// Inside one store each goes through [`CloudProvider::rename`], which moves
/// no bytes on SFTP.
///
/// Two connections can reach one place without [`same_store`] seeing it
/// (`localhost` and `127.0.0.1`, two users of one SFTP server). The copy then
/// lands on its own source, and the delete would take the only file there is.
/// So the source is looked up before and after each copy, however it was made,
/// and one that is no longer the same stays. That also keeps a file somebody
/// wrote while it was being copied.
pub fn move_(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    parallel: usize,
) -> Result<TransferReport> {
    move_watched(src, src_key, dst, dst_key, parallel, &Watch::default())
}

/// [`move_`], reporting to `watch` and stopping when it says so. A source is
/// deleted only once its own copy is whole, so a stop loses nothing.
pub fn move_watched(
    src: &dyn CloudProvider,
    src_key: &str,
    dst: &dyn CloudProvider,
    dst_key: &str,
    parallel: usize,
    watch: &Watch,
) -> Result<TransferReport> {
    let same_store = same_store(src, dst);
    check_not_nested(same_store, src_key, dst_key)?;
    // Whether the provider did it, no bytes through Octa.
    let move_one = |key: &str, to: &str, parallel: usize| -> Result<bool> {
        if same_store {
            src.rename(key, to)?;
            return Ok(true);
        }
        let mut waited = false;
        let server_side = loop {
            let before = src.find(key)?;
            let server_side = copy_one(src, key, dst, to, false, parallel, watch)?;
            let (Some(before), Some(after)) = (before, src.find(key)?) else {
                break server_side;
            };
            if !same_content(&before, &after) {
                bail!(
                    "{key} changed while it was being moved, so it was not deleted. If both \
                     connections reach the same place, it already is where it should go"
                );
            }
            // Servers keep times in whole seconds. A source written in the
            // second of its copy cannot show that the copy was onto itself;
            // the arrived file then looks the same as it. Once that second is
            // over, another copy tells.
            let arrived = dst.find(to).ok().flatten();
            if waited || !arrived.is_some_and(|there| same_content(&after, &there)) {
                break server_side;
            }
            waited = true;
            std::thread::sleep(std::time::Duration::from_millis(1_100));
        };
        src.delete(key)?;
        Ok(server_side)
    };
    if !is_prefix(src_key) {
        return single(watch, || move_one(src_key, dst_key, parallel));
    }
    let listed = list_all(src, src_key)?;
    check_no_overlap(same_store, &listed, src_key, dst_key)?;
    let (objects, bytes, by_provider) = each_object(&listed, parallel, watch, |key| {
        move_one(key, &map_key(src_key, dst_key, key), 1)
    })?;
    Ok(TransferReport {
        objects,
        bytes,
        server_side: by_provider && (same_store || objects > 0),
        skipped: 0,
        stopped: objects < listed.len(),
    })
}

/// Delete one object, or every object under a prefix.
pub fn delete(provider: &dyn CloudProvider, key: &str, parallel: usize) -> Result<TransferReport> {
    delete_watched(provider, key, parallel, &Watch::default())
}

/// [`delete`], reporting to `watch` and stopping when it says so.
pub fn delete_watched(
    provider: &dyn CloudProvider,
    key: &str,
    parallel: usize,
    watch: &Watch,
) -> Result<TransferReport> {
    if !is_prefix(key) {
        return single(watch, || provider.delete(key).map(|()| false));
    }
    let listed = list_all(provider, key)?;
    let (objects, bytes, _) = each_object(&listed, parallel, watch, |k| {
        provider.delete(k).map(|()| false)
    })?;
    Ok(TransferReport {
        objects,
        bytes,
        stopped: objects < listed.len(),
        ..Default::default()
    })
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
