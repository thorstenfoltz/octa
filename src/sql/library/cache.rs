//! Copies of library tables Octa had to fetch (a SQL Server or warehouse
//! table, an Excel sheet, a cloud object), as files in the cache folder,
//! shared by every SQL editor, the assistant, the CLI and the MCP server of
//! one run.
//!
//! - A copy is reused only when it **covers** what a query needs
//!   ([`covers`]), then only when it is still fresh ([`should_refetch`]).
//! - Every fetch writes a file of its own, so a file a query may be scanning
//!   is never overwritten (Windows refuses that).
//! - Octa deletes only what it wrote: files it lists in its own index, and
//!   run folders it marked. Never a pattern over a folder the user picked.
//! - Without "keep between sessions" a run writes into its own run folder,
//!   locked while the run lives, removed at exit; one a crash left is found
//!   by its free lock and removed at the next start.
//! - The folder holds at most the size limit: least recently used copies
//!   that no query holds go first ([`evict`]).

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// What the cache does, from Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    pub folder: PathBuf,
    /// Keep copies between sessions (Reopen last session and its library
    /// switch both on).
    pub keep: bool,
    /// Bytes the folder may hold; `None` is unlimited.
    pub limit: Option<u64>,
}

/// The rows and columns a fetch asked its server for. Columns and
/// conditions are as sent (server spelling, server SQL), compared exactly:
/// a wrong miss costs a fetch, a wrong hit a wrong answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// `None` = every column.
    pub columns: Option<BTreeSet<String>>,
    /// WHERE parts sent along, each one condition.
    pub conditions: BTreeSet<String>,
    pub limit: Option<u64>,
}

/// Which table of which library a copy is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CopyKey {
    pub library_id: String,
    /// `table`, or `schema.table` for a three-part library.
    pub member: String,
}

/// One copy on disk. Dropping the last handle of a copy the cache let go of
/// deletes its file.
#[derive(Debug)]
pub struct CachedFile {
    pub path: PathBuf,
    doomed: AtomicBool,
}

impl CachedFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            doomed: AtomicBool::new(false),
        }
    }

    fn doom(&self) {
        self.doomed.store(true, Ordering::SeqCst);
    }
}

impl Drop for CachedFile {
    fn drop(&mut self) {
        if self.doomed.load(Ordering::SeqCst)
            && std::fs::remove_file(&self.path).is_err()
            && self.path.exists()
        {
            // Still open somewhere (Windows): tried again at exit and at the
            // next start.
            if let Ok(mut left) = left_behind().lock() {
                left.push(self.path.clone());
            }
        }
    }
}

fn left_behind() -> &'static Mutex<Vec<PathBuf>> {
    static LEFT: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    LEFT.get_or_init(|| Mutex::new(Vec::new()))
}

/// A copy as the cache hands it out.
#[derive(Debug, Clone)]
pub struct CachedCopy {
    /// Which table it is a copy of, so the workspace's Refresh can let go
    /// of it.
    pub key: CopyKey,
    pub file: Arc<CachedFile>,
    pub request: Request,
    pub cut: bool,
    pub stamp: Option<String>,
    pub fetched_at: u64,
}

#[derive(Debug)]
struct Entry {
    key: CopyKey,
    copy: CachedCopy,
    last_used: u64,
    size: u64,
}

/// What a kept cache folder remembers, `index.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    entries: Vec<IndexEntry>,
    /// Files Octa wrote and could not delete yet.
    #[serde(default)]
    trash: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexEntry {
    key: CopyKey,
    request: Request,
    cut: bool,
    stamp: Option<String>,
    fetched_at: u64,
    last_used: u64,
    size: u64,
    /// File name inside the folder.
    file: String,
}

/// A run folder and the lock that says its run is alive.
#[derive(Debug)]
struct RunDir {
    path: PathBuf,
    _lock: File,
}

#[derive(Debug, Default)]
struct State {
    cfg: Option<CacheConfig>,
    entries: Vec<Entry>,
    run: Option<RunDir>,
    /// Run folders of an earlier configuration, removed at exit.
    old_runs: Vec<RunDir>,
    /// The kept folder's index has been read.
    loaded: bool,
}

/// The process-wide cache. Created empty; nothing touches the disk until the
/// first copy is written.
#[derive(Debug, Default)]
pub struct LibraryCache {
    state: Mutex<State>,
    fetching: Mutex<HashMap<CopyKey, Arc<Mutex<()>>>>,
}

const RUN_PREFIX: &str = "octa-run-";
const RUN_MARKER: &str = ".octa-run";
const INDEX: &str = "index.json";
const INDEX_LOCK: &str = "index.lock";

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl LibraryCache {
    pub fn global() -> &'static LibraryCache {
        static CACHE: OnceLock<LibraryCache> = OnceLock::new();
        CACHE.get_or_init(LibraryCache::default)
    }

    /// Take Settings' word on folder, keeping and limit. A changed folder or
    /// keep switch lets go of every copy: they live in the old place, and
    /// each file goes once no query holds it.
    pub fn configure(&self, cfg: CacheConfig) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        if st.cfg.as_ref() == Some(&cfg) {
            return;
        }
        let moved = st
            .cfg
            .as_ref()
            .is_some_and(|old| old.folder != cfg.folder || old.keep != cfg.keep);
        if moved {
            let was_kept = st.cfg.as_ref().is_some_and(|c| c.keep);
            let old_folder = st.cfg.as_ref().map(|c| c.folder.clone());
            let gone: Vec<Entry> = std::mem::take(&mut st.entries);
            if was_kept && let Some(folder) = old_folder {
                let names: Vec<String> = gone
                    .iter()
                    .filter_map(|e| file_name(&e.copy.file.path))
                    .collect();
                let _ = with_index(&folder, |idx| {
                    idx.entries.retain(|e| !names.contains(&e.file));
                });
            }
            for e in gone {
                e.copy.file.doom();
            }
            if let Some(run) = st.run.take() {
                st.old_runs.push(run);
            }
            st.loaded = false;
        }
        st.cfg = Some(cfg);
        evict_now(&mut st);
    }

    /// A copy of `key` that covers `want`, if the cache has one. Freshness is
    /// the caller's question ([`should_refetch`]). A copy whose file has gone
    /// (another Octa evicted it) is dropped and not offered.
    pub fn covering(&self, key: &CopyKey, want: &Request) -> Option<CachedCopy> {
        let mut st = self.state.lock().ok()?;
        load_kept(&mut st);
        st.entries
            .retain(|e| &e.key != key || e.copy.file.path.exists());
        let now = now_unix();
        // A full copy first: it serves any later query of the table.
        let entry = st
            .entries
            .iter_mut()
            .filter(|e| &e.key == key && covers(&e.copy.request, e.copy.cut, want))
            .max_by_key(|e| (e.copy.request.columns.is_none(), e.copy.fetched_at))?;
        entry.last_used = now;
        Some(entry.copy.clone())
    }

    /// One fetch of `key` at a time across every editor of this run: the
    /// second tab waits and then finds the first one's copy.
    pub fn fetch_lock(&self, key: &CopyKey) -> Arc<Mutex<()>> {
        let mut map = self.fetching.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(key.clone()).or_default().clone()
    }

    /// A new, unused path for a copy of `key` with extension `ext`, in the
    /// run folder or the kept folder. Creates the folder on first use.
    pub fn new_path(&self, key: &CopyKey, ext: &str) -> anyhow::Result<PathBuf> {
        let mut st = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("the library cache stopped"))?;
        let dir = write_dir(&mut st)?;
        let slug: String = format!("{}-{}", key.library_id, key.member)
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(80)
            .collect();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Ok(dir.join(format!("octa-{slug}-{}-{nanos}.{ext}", std::process::id())))
    }

    /// Take a freshly written copy in. Older copies of `key` made for the
    /// same request are let go of. Returns the copy and whether it is kept:
    /// one larger than the whole limit serves its query and goes after.
    pub fn insert(
        &self,
        key: CopyKey,
        request: Request,
        cut: bool,
        stamp: Option<String>,
        path: PathBuf,
    ) -> (CachedCopy, bool) {
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let now = now_unix();
        let copy = CachedCopy {
            key: key.clone(),
            file: Arc::new(CachedFile::new(path)),
            request,
            cut,
            stamp,
            fetched_at: now,
        };
        let Ok(mut st) = self.state.lock() else {
            copy.file.doom();
            return (copy, false);
        };
        let limit = st.cfg.as_ref().and_then(|c| c.limit);
        let mut superseded = Vec::new();
        st.entries.retain(|e| {
            let same = e.key == key && e.copy.request == copy.request;
            if same {
                superseded.push(e.copy.file.clone());
            }
            !same
        });
        for f in &superseded {
            f.doom();
        }
        let kept = limit.is_none_or(|l| size <= l);
        if kept {
            st.entries.push(Entry {
                key,
                copy: copy.clone(),
                last_used: now,
                size,
            });
        } else {
            copy.file.doom();
        }
        persist(&mut st, &superseded);
        evict_now(&mut st);
        (copy, kept)
    }

    /// Let go of every copy of library `id`: it was changed or removed.
    pub fn forget_library(&self, id: &str) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let mut gone = Vec::new();
        st.entries.retain(|e| {
            let hit = e.key.library_id == id;
            if hit {
                gone.push(e.copy.file.clone());
            }
            !hit
        });
        for f in &gone {
            f.doom();
        }
        persist(&mut st, &gone);
    }

    /// Let go of the copies of one table, for the workspace's Refresh.
    pub fn forget(&self, key: &CopyKey) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let mut gone = Vec::new();
        st.entries.retain(|e| {
            let hit = &e.key == key;
            if hit {
                gone.push(e.copy.file.clone());
            }
            !hit
        });
        for f in &gone {
            f.doom();
        }
        persist(&mut st, &gone);
    }

    /// At exit: a run that keeps nothing removes its run folders; a kept
    /// folder writes its index. Files a query still had open are retried at
    /// the next start.
    pub fn shutdown(&self) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let keep = st.cfg.as_ref().is_some_and(|c| c.keep);
        if keep {
            persist(&mut st, &[]);
        } else {
            for e in std::mem::take(&mut st.entries) {
                e.copy.file.doom();
            }
        }
        let mut runs: Vec<RunDir> = std::mem::take(&mut st.old_runs);
        if !keep && let Some(run) = st.run.take() {
            runs.push(run);
        }
        for run in runs {
            let path = run.path.clone();
            drop(run);
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Whether a copy made for `copy` (cut by the row cap or not) serves a query
/// that needs `want`: every column it uses, no condition the query does not
/// have (DuckDB applies the query's own WHERE again, so a copy filtered by A
/// serves A AND B), and no limit or cut unless the query is the same.
pub fn covers(copy: &Request, cut: bool, want: &Request) -> bool {
    if cut || copy.limit.is_some() {
        return copy == want;
    }
    let columns = match (&copy.columns, &want.columns) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(have), Some(need)) => need.is_subset(have),
    };
    columns && copy.conditions.is_subset(&want.conditions)
}

/// Whether a covering copy must be fetched again. A source that can tell
/// (`now_stamp` is `Some`) decides by its stamp; one that cannot falls back
/// to the copy's age against `minutes` (0: always fetch again).
pub fn should_refetch(
    copy_stamp: Option<&str>,
    now_stamp: Option<&str>,
    fetched_at: u64,
    now: u64,
    minutes: u32,
) -> bool {
    match (copy_stamp, now_stamp) {
        (Some(old), Some(new)) => old != new,
        // The copy was made when the source could not tell; nothing to
        // compare with.
        (None, Some(_)) => true,
        (_, None) => minutes == 0 || now.saturating_sub(fetched_at) >= u64::from(minutes) * 60,
    }
}

/// A copy as [`evict`] sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub size: u64,
    pub last_used: u64,
    /// A query holds it, so it stays.
    pub held: bool,
}

/// Which copies (by index) to delete to get under `limit` bytes: least
/// recently used first, never one a query holds.
pub fn evict(copies: &[Candidate], limit: u64) -> Vec<usize> {
    let mut total: u64 = copies.iter().map(|c| c.size).sum();
    let mut order: Vec<usize> = (0..copies.len()).collect();
    order.sort_by_key(|&i| copies[i].last_used);
    let mut out = Vec::new();
    for i in order {
        if total <= limit {
            break;
        }
        if !copies[i].held {
            total -= copies[i].size;
            out.push(i);
        }
    }
    out.sort_unstable();
    out
}

fn evict_now(st: &mut State) {
    let Some(limit) = st.cfg.as_ref().and_then(|c| c.limit) else {
        return;
    };
    let candidates: Vec<Candidate> = st
        .entries
        .iter()
        .map(|e| Candidate {
            size: e.size,
            last_used: e.last_used,
            held: Arc::strong_count(&e.copy.file) > 1,
        })
        .collect();
    let out = evict(&candidates, limit);
    if out.is_empty() {
        return;
    }
    let mut gone = Vec::new();
    for i in out.into_iter().rev() {
        let e = st.entries.remove(i);
        e.copy.file.doom();
        gone.push(e.copy.file.clone());
    }
    persist(st, &gone);
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Where new copies go: the kept folder, or this run's own folder.
fn write_dir(st: &mut State) -> anyhow::Result<PathBuf> {
    let cfg = st
        .cfg
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the library cache has no folder"))?;
    std::fs::create_dir_all(&cfg.folder)?;
    if cfg.keep {
        load_kept(st);
        return Ok(cfg.folder);
    }
    if st.run.is_none() {
        sweep_dead_runs(&cfg.folder);
        // Unique within the process too: two caches (a test, or a folder
        // changed twice in one second) must never share a run folder, or the
        // second waits on the first one's lock for ever.
        static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = cfg.folder.join(format!(
            "{RUN_PREFIX}{}-{nanos}-{}",
            std::process::id(),
            RUNS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path)?;
        owner_only(&path);
        let lock = File::create(path.join(RUN_MARKER))?;
        lock.try_lock()
            .map_err(|e| anyhow::anyhow!("locking the run folder {}: {e}", path.display()))?;
        st.run = Some(RunDir { path, _lock: lock });
    }
    Ok(st
        .run
        .as_ref()
        .map(|r| r.path.clone())
        .unwrap_or(cfg.folder))
}

#[cfg(unix)]
fn owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn owner_only(_path: &Path) {}

/// Remove run folders whose run has ended: marked by Octa and their lock
/// free. Anything else in the folder is left alone.
fn sweep_dead_runs(folder: &Path) {
    let Ok(dir) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        let ours = entry.file_name().to_string_lossy().starts_with(RUN_PREFIX)
            && path.join(RUN_MARKER).is_file();
        if !ours {
            continue;
        }
        let free = File::options()
            .write(true)
            .open(path.join(RUN_MARKER))
            .is_ok_and(|f| f.try_lock().is_ok());
        if free {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Read the kept folder's index once: its copies are this run's too.
fn load_kept(st: &mut State) {
    if st.loaded {
        return;
    }
    let Some(cfg) = st.cfg.clone() else {
        return;
    };
    st.loaded = true;
    if !cfg.keep || !cfg.folder.join(INDEX).is_file() {
        return;
    }
    let mut known = Vec::new();
    let _ = with_index(&cfg.folder, |idx| {
        retry_trash(&cfg.folder, idx);
        idx.entries.retain(|e| cfg.folder.join(&e.file).is_file());
        known = idx.entries.clone();
    });
    for e in known {
        if st
            .entries
            .iter()
            .any(|x| file_name(&x.copy.file.path).as_deref() == Some(&e.file))
        {
            continue;
        }
        st.entries.push(Entry {
            key: e.key.clone(),
            copy: CachedCopy {
                key: e.key,
                file: Arc::new(CachedFile::new(cfg.folder.join(&e.file))),
                request: e.request,
                cut: e.cut,
                stamp: e.stamp,
                fetched_at: e.fetched_at,
            },
            last_used: e.last_used,
            size: e.size,
        });
    }
}

/// Write a kept folder's index from this run's copies, minus `gone`, under
/// the index lock (another Octa may share the folder).
fn persist(st: &mut State, gone: &[Arc<CachedFile>]) {
    let Some(cfg) = st.cfg.clone() else {
        return;
    };
    if !cfg.keep {
        return;
    }
    let gone: Vec<String> = gone.iter().filter_map(|f| file_name(&f.path)).collect();
    let ours: Vec<IndexEntry> = st
        .entries
        .iter()
        .filter_map(|e| {
            Some(IndexEntry {
                key: e.key.clone(),
                request: e.copy.request.clone(),
                cut: e.copy.cut,
                stamp: e.copy.stamp.clone(),
                fetched_at: e.copy.fetched_at,
                last_used: e.last_used,
                size: e.size,
                file: file_name(&e.copy.file.path)?,
            })
        })
        .collect();
    let _ = with_index(&cfg.folder, |idx| {
        idx.entries
            .retain(|e| !gone.contains(&e.file) && !ours.iter().any(|o| o.file == e.file));
        idx.entries.extend(ours.iter().cloned());
        // A doomed file still open elsewhere is in the trash until it goes.
        if let Ok(mut left) = left_behind().lock() {
            for path in left.drain(..) {
                if let Some(name) = file_name(&path)
                    && path.parent() == Some(cfg.folder.as_path())
                    && !idx.trash.contains(&name)
                {
                    idx.trash.push(name);
                }
            }
        }
        retry_trash(&cfg.folder, idx);
    });
}

fn retry_trash(folder: &Path, idx: &mut Index) {
    idx.trash.retain(|name| {
        let path = folder.join(name);
        path.exists() && std::fs::remove_file(&path).is_err()
    });
}

/// Run `f` on the folder's index under its lock, then write it back.
fn with_index(folder: &Path, f: impl FnOnce(&mut Index)) -> anyhow::Result<()> {
    std::fs::create_dir_all(folder)?;
    let lock = File::create(folder.join(INDEX_LOCK))?;
    lock.lock()?;
    let path = folder.join(INDEX);
    let mut idx: Index = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    f(&mut idx);
    let text = serde_json::to_string_pretty(&idx)?;
    crate::formats::write_atomically(&path, |tmp| Ok(std::fs::write(tmp, &text)?))?;
    Ok(())
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
