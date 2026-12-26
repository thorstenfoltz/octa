//! Sidebar cloud-storage browser: list folders/files, download-and-open, and
//! per-connection browser sign-in, all on background workers so the egui
//! update thread never blocks on the network or a CLI subprocess.
//!
//! Mirrors the worker idiom in [`super::multi_search`]: shared `Arc<Mutex<_>>`
//! state the worker writes and the panel reads each frame, plus a per-frame
//! drain of finished downloads (`drain_cloud_pending_open`, called from the
//! update loop). Credentials resolve *inside* the worker because the S3 chain
//! can shell out to the AWS CLI (`aws configure export-credentials`), which
//! blocks.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::cloud::{self, ObjectEntry};
use octa::ui::settings::cloud_secrets::resolve_creds;
use octa::ui::tree_filter::{self, SearchSlot, TreeSearch};

use super::file_io::open_order::Open;
use super::state::{CloudOrigin, OctaApp};
use super::tabs::TabId;

/// From a flat cloud object listing, keep only real files (not sub-prefixes)
/// whose lowercased extension is one the reader registry supports. Returns
/// `(key, name)` pairs in listing order. Filtering here avoids downloading
/// obviously-irrelevant blobs before the Union dialog even reads them.
pub(crate) fn data_objects(
    entries: &[ObjectEntry],
    allowed_exts: &HashSet<String>,
) -> Vec<(String, String)> {
    entries
        .iter()
        .filter(|e| !e.is_prefix)
        .filter(|e| {
            std::path::Path::new(&e.name)
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| allowed_exts.contains(&x.to_ascii_lowercase()))
                .unwrap_or(false)
        })
        .map(|e| (e.key.clone(), e.name.clone()))
        .collect()
}

/// (connection id, prefix) key into the listings cache. `prefix == ""` is a
/// connection's bucket root.
pub(crate) type ConnPrefix = (String, String);

/// An upload that is running or just ended.
#[derive(Clone, PartialEq)]
pub(crate) struct Upload {
    /// Connection id and key of the object it writes.
    pub(crate) object: ConnPrefix,
    /// The object's address, the same through every connection that reaches it.
    pub(crate) url: String,
    /// Set for the save of a tab that came from this object: the tab, and
    /// whether its text was written. `None` for a copy, which no tab depends on.
    pub(crate) own_save: Option<(TabId, bool)>,
    pub(crate) started: std::time::Instant,
}

/// What an upload needs to start.
pub(crate) struct UploadJob {
    pub(crate) upload: Upload,
    conn: cloud::CloudConnection,
    local_path: PathBuf,
    /// The temp folder holding the file, removed once the upload is over.
    keep: Option<octa::formats::encrypt::ProtectedTempDir>,
    /// A `LongTasks` token: waiting its turn counts as running.
    task: Arc<()>,
}

/// Map a browser node key to the connection+key to operate on.
///
/// For an account-level connection, node keys are bucket-qualified
/// ("<bucket>/<subkey>"); this returns a clone bound to <bucket> (account_level
/// cleared) and the bucket-relative <subkey>. For a normal connection it is a
/// pass-through.
pub(crate) fn bind_bucket(
    conn: &octa::cloud::CloudConnection,
    key: &str,
) -> (octa::cloud::CloudConnection, String) {
    octa::cloud::bind_bucket(conn, key)
}

/// The folder `key` sits in, as the tree keys it: `a/b/` for `a/b/c.csv`,
/// `""` at the top.
pub(crate) fn parent_folder(key: &str) -> String {
    match key.trim_end_matches('/').rfind('/') {
        Some(i) => key[..=i].to_string(),
        None => String::new(),
    }
}

/// The key a connection's tree roots at: its configured `prefix` (confining
/// browsing to that folder), or "" for a whole-bucket connection.
pub(crate) fn root_prefix(conn: &octa::cloud::CloudConnection) -> String {
    conn.prefix.clone().unwrap_or_default()
}

/// Download one cloud object into a temp file and return its path. Runs on a
/// worker thread (it does network IO and, for S3 SSO, shells out to the AWS
/// CLI), so it takes owned/borrowed data rather than `&OctaApp`.
///
/// The temp file keeps the object's extension so the format registry routes it
/// to the right reader, and the handle is leaked (`tmp.keep()`) so streaming
/// readers can keep reading from disk after this returns. The OS clears /tmp on
/// reboot, the same trick the archive viewer uses.
pub(crate) fn fetch_object_to_temp(
    conn: &octa::cloud::CloudConnection,
    key: &str,
    name: &str,
    settings: &octa::ui::settings::AppSettings,
) -> anyhow::Result<PathBuf> {
    let (provider, real_key) = provider_for_key(conn, key, settings)?;
    cloud::download_to_temp(provider.as_ref(), &real_key, name)
}

/// The provider for `key` as the tree spells it, and the key inside its
/// bucket (an account-level connection binds the bucket from the key).
pub(crate) fn provider_for_key(
    conn: &octa::cloud::CloudConnection,
    key: &str,
    settings: &octa::ui::settings::AppSettings,
) -> anyhow::Result<(Box<dyn cloud::CloudProvider>, String)> {
    let (bconn, real_key) = bind_bucket(conn, key);
    let creds = resolve_creds(&bconn, settings);
    Ok((cloud::build_provider(&bconn, &creds)?, real_key))
}

/// `bytes` in a kept temp file named like `name`, for a reader to open.
pub(crate) fn bytes_to_temp(bytes: &[u8], name: &str) -> anyhow::Result<PathBuf> {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bin");
    let tmp = tempfile::Builder::new()
        .prefix("octa-cloud-")
        .suffix(&format!(".{ext}"))
        .tempfile()?;
    tmp.as_file().write_all(bytes)?;
    let path = tmp.path().to_path_buf();
    let _ = tmp.keep();
    Ok(path)
}

/// Download several cloud objects at once instead of one after another.
///
/// Returns one result per input, **in input order**, so the union still sees
/// the files in the order the folder listed them; a job whose worker died
/// comes back as an error rather than shortening the vec. `done` ticks once
/// per finished object, driving the status-bar progress exactly as the serial
/// loop did.
///
/// Each object resolves its own credentials and builds its own provider, just
/// as the serial version did. That is not redundant: an account-level
/// connection binds its bucket from the key, so two jobs in one batch can
/// legitimately target different buckets and could not share one provider.
fn fetch_objects_parallel(
    jobs: &[(octa::cloud::CloudConnection, String, String)],
    settings: &octa::ui::settings::AppSettings,
    done: &std::sync::atomic::AtomicUsize,
) -> Vec<Result<PathBuf, String>> {
    // How many at once is the user's call: each connection's own number, else
    // Settings -> Performance. A batch spanning several connections goes at
    // the pace of the strictest, so no server gets more than it allows.
    let parallel = jobs
        .iter()
        .map(|(conn, _, _)| conn.parallel_or(settings.cloud_download_concurrency))
        .min()
        .unwrap_or(1);
    let results = octa::cloud::run_in_parallel(jobs, parallel, |(conn, key, name)| {
        let result =
            fetch_object_to_temp(conn, key, name, settings).map_err(|e| format!("{name}: {e:#}"));
        done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        result
    });
    results
        .into_iter()
        .enumerate()
        .map(|(i, slot)| {
            slot.unwrap_or_else(|| {
                Err(octa::i18n::t("gui.download_unfinished")
                    .replace("{name}", &jobs[i].2.to_string()))
            })
        })
        .collect()
}

/// Cached state of one expanded node's listing.
pub(crate) enum ListState {
    Loading,
    Ready(Vec<ObjectEntry>),
    Error(String),
}

/// How the browser orders files within a folder. Folders are always listed
/// first, by name; this only affects the file entries. Session-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum CloudSort {
    #[default]
    NameAsc,
    NameDesc,
    ModifiedNewest,
    ModifiedOldest,
    SizeLargest,
    SizeSmallest,
}

/// Order a folder's entries for display: folders first (by name), then files
/// by the chosen key. Returns references (no clone of the cached entries).
pub(crate) fn sorted_entries(entries: &[ObjectEntry], sort: CloudSort) -> Vec<&ObjectEntry> {
    use std::cmp::Ordering;
    let mut v: Vec<&ObjectEntry> = entries.iter().collect();
    v.sort_by(|a, b| match (a.is_prefix, b.is_prefix) {
        (true, true) => a.name.cmp(&b.name),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        // Option<T> orders None < Some, so files missing a size/date sort to
        // the "smallest/oldest" end, which is the sensible place for them.
        (false, false) => match sort {
            CloudSort::NameAsc => a.name.cmp(&b.name),
            CloudSort::NameDesc => b.name.cmp(&a.name),
            CloudSort::ModifiedNewest => b.modified.cmp(&a.modified),
            CloudSort::ModifiedOldest => a.modified.cmp(&b.modified),
            CloudSort::SizeLargest => b.size.cmp(&a.size),
            CloudSort::SizeSmallest => a.size.cmp(&b.size),
        },
    });
    v
}

/// Per-connection sign-in progress, surfaced next to the connection row.
#[derive(Clone)]
pub(crate) enum SignInState {
    InProgress,
    Done,
    Failed(String),
}

/// A finished download waiting to be opened on the main thread (workers must
/// not touch tabs/egui), or a download that failed.
pub(crate) enum CloudOpenResult {
    Ready {
        /// Temp file the object bytes were written to (leaked; OS cleans /tmp).
        path: PathBuf,
        /// Display label for the new tab (`name @ scheme://bucket/key`).
        label: String,
        conn_id: String,
        key: String,
        open: Open,
    },
    /// Several objects were downloaded for a Union (the sidebar's "Union
    /// selected files..."). `skipped` counts the ones that could not be read.
    UnionReady {
        files: Vec<(PathBuf, String)>,
        skipped: usize,
    },
    /// A finished recursive inventory listing ("List contents as table...").
    InventoryReady {
        /// Boxed: a `DataTable` inline would dwarf the other variants.
        table: Box<octa::data::DataTable>,
        label: String,
        truncated: bool,
        open: Open,
    },
    /// Both copies of a file from a folder comparison, ready to open in the
    /// Compare view ("Compare these files..."). Local copies pass through.
    PairReady {
        left: PathBuf,
        right: PathBuf,
        label: String,
    },
    /// A copy that belongs to no object (an earlier version): a tab of its
    /// own, which a save never writes back to the storage.
    CopyReady {
        path: PathBuf,
        label: String,
        open: Open,
    },
    /// An earlier version was put back as the file: tabs on it read it again.
    Restored {
        conn_id: String,
        key: String,
        message: String,
    },
    Failed(String),
}

/// Recursive-inventory object cap: a data-lake bucket can hold millions of
/// keys; past this the listing stops and the tab shows a truncation notice.
pub(crate) const INVENTORY_CAP: usize = 100_000;

/// How many objects one deep search lists before it stops, across every
/// connection it walks. A data lake can hold millions of keys.
const SEARCH_MAX_OBJECTS: usize = 10_000;

/// One object a deep search found.
#[derive(Debug, Clone)]
pub(crate) struct CloudHit {
    pub(crate) conn_id: String,
    pub(crate) conn_name: String,
    /// Full key, bucket-qualified for an account-level connection (the same
    /// shape the tree's node keys have, so `open_cloud_object` takes it).
    pub(crate) key: String,
    pub(crate) name: String,
    /// A folder hit: its key ends with `/`, and clicking it reveals it in
    /// the tree instead of opening it.
    pub(crate) is_folder: bool,
}

/// Whether a deep-search entry matches: by its name, or by its whole path
/// once the query holds a `/` (`2024/sales`).
fn search_matches(name: &str, key: &str, needle: &str) -> bool {
    tree_filter::matches(if needle.contains('/') { key } else { name }, needle)
}

/// Every folder key (ending in `/`) strictly below `start` that the object
/// `keys` sit in, sorted and without repeats.
fn folders_below<'a>(start: &str, keys: impl Iterator<Item = &'a str>) -> Vec<String> {
    let floor = start.trim_end_matches('/').len();
    let mut out = std::collections::BTreeSet::new();
    for key in keys {
        for (i, _) in key.match_indices('/') {
            if i > floor {
                out.insert(key[..=i].to_string());
            }
        }
    }
    out.into_iter().collect()
}

/// The tree nodes to expand so the folder `key` shows opened: the root, then
/// every folder from the top down to `key` itself.
pub(crate) fn reveal_path(root: &str, key: &str) -> Vec<String> {
    let mut out = vec![root.to_string()];
    let floor = root.trim_end_matches('/').len();
    out.extend(
        key.match_indices('/')
            .filter(|(i, _)| *i > floor)
            .map(|(i, _)| key[..=i].to_string()),
    );
    out
}

/// One cloud object the user has ticked in the sidebar for a batch action.
/// Carries the name as well as the key because the download needs the file
/// extension to route the temp file to the right reader.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct CloudSelection {
    pub(crate) conn_id: String,
    pub(crate) key: String,
    pub(crate) name: String,
}

pub(crate) struct CloudBrowserState {
    /// Whether the sidebar's cloud section is shown.
    pub(crate) visible: bool,
    /// Objects Ctrl-clicked for a batch action (Union). Mirrors the directory
    /// tree's `selected`: a plain click still just opens the file.
    pub(crate) selected: HashSet<CloudSelection>,
    /// Cached per-node listings, written by list workers.
    pub(crate) listings: Arc<Mutex<HashMap<ConnPrefix, ListState>>>,
    /// Which nodes the user has expanded (connection roots + sub-prefixes).
    pub(crate) expanded: HashSet<ConnPrefix>,
    /// Finished/failed downloads, drained on the main thread per frame.
    pub(crate) pending_open: Arc<Mutex<Vec<CloudOpenResult>>>,
    /// Per-connection sign-in status.
    pub(crate) sign_in_status: Arc<Mutex<HashMap<String, SignInState>>>,
    /// One-shot status message from a background upload (save-back), drained
    /// into the status bar per frame.
    pub(crate) status: Arc<Mutex<Option<String>>>,
    /// Folders (connection id, tree key) an upload just wrote into, re-listed
    /// on the next frame when they are open in the tree.
    pub(crate) uploaded: Arc<Mutex<Vec<ConnPrefix>>>,
    /// Uploads running or waiting their turn. Closing their tab or Octa waits
    /// for them (`dialogs::upload_wait`).
    pub(crate) uploads: Vec<Upload>,
    /// Those of `uploads` that wait for an earlier one to the same address.
    pub(crate) upload_queue: Vec<UploadJob>,
    /// Uploads that ended, with whether the file arrived, drained per frame.
    pub(crate) uploads_over: Arc<Mutex<Vec<(Upload, bool)>>>,
    /// A cloned egui context, stamped on the first frame, so a worker can wake
    /// the UI. The upload worker has no context of its own (`save_tab`, three
    /// calls up, never had one to pass), and without a repaint its result sat
    /// invisible until the user happened to move the mouse.
    pub(crate) repaint: Option<egui::Context>,
    /// Memoised "is this cloud's CLI on PATH" per kind. `cli_available` shells
    /// out to `which`/`where`, so we compute it once per session instead of
    /// every repaint. (Install a CLI mid-session -> reopen Octa to pick it up.)
    pub(crate) cli_cache: HashMap<octa::cloud::CloudKind, bool>,
    /// Memoised "does this connection have a stored secret" per connection id.
    /// The lookup reads the OS keyring, so it is computed once and refreshed
    /// when the cloud section is (re)opened or after a sign-out. Drives the
    /// Sign in vs Sign out control + the status chip.
    pub(crate) secret_cache: HashMap<String, bool>,
    /// Connection id whose "Sign out (clear saved keys)" is armed for an
    /// explicit confirm click. Mirrors the Settings Clear-secret guard.
    pub(crate) sign_out_confirm: Option<String>,
    /// How files are ordered in every folder listing (session-only).
    pub(crate) sort: CloudSort,
    /// The search box's text.
    pub(crate) search_query: String,
    /// The deep search, written by its worker.
    pub(crate) search: Arc<Mutex<SearchSlot<CloudHit>>>,
}

impl Default for CloudBrowserState {
    fn default() -> Self {
        Self {
            visible: false,
            selected: HashSet::new(),
            listings: Arc::new(Mutex::new(HashMap::new())),
            expanded: HashSet::new(),
            pending_open: Arc::new(Mutex::new(Vec::new())),
            sign_in_status: Arc::new(Mutex::new(HashMap::new())),
            status: Arc::new(Mutex::new(None)),
            uploaded: Arc::new(Mutex::new(Vec::new())),
            uploads: Vec::new(),
            upload_queue: Vec::new(),
            uploads_over: Arc::new(Mutex::new(Vec::new())),
            repaint: None,
            cli_cache: HashMap::new(),
            secret_cache: HashMap::new(),
            sign_out_confirm: None,
            sort: CloudSort::default(),
            search_query: String::new(),
            search: Arc::new(Mutex::new(SearchSlot::default())),
        }
    }
}

impl OctaApp {
    /// Toggle the sidebar cloud-browser section. Opening it drops the
    /// secret-presence cache so any credential added/removed in Settings since
    /// last time is reflected.
    pub(crate) fn toggle_cloud_browser(&mut self) {
        self.cloud_browser.visible = !self.cloud_browser.visible;
        if self.cloud_browser.visible {
            self.cloud_browser.secret_cache.clear();
            self.cloud_browser.sign_out_confirm = None;
        }
    }

    /// Arm / disarm the "Sign out (clear saved keys)" confirm for a connection.
    pub(crate) fn arm_cloud_sign_out(&mut self, conn_id: Option<String>) {
        self.cloud_browser.sign_out_confirm = conn_id;
    }

    /// Clear a connection's saved secret (the sidebar "Sign out"). Local only:
    /// removes the keyring / plaintext secret, refreshes the cache, and drops
    /// the connection's cached listings so the next expand re-checks access.
    pub(crate) fn cloud_sign_out(&mut self, conn_id: String) {
        octa::ui::settings::cloud_secrets::delete_cloud_secret(&conn_id, &mut self.settings);
        self.settings.save();
        self.cloud_browser
            .secret_cache
            .insert(conn_id.clone(), false);
        if let Ok(mut m) = self.cloud_browser.listings.lock() {
            m.retain(|(c, _), _| c != &conn_id);
        }
        self.cloud_browser.sign_out_confirm = None;
        self.status_message = Some((octa::i18n::t("cloud.signed_out"), std::time::Instant::now()));
    }

    pub(crate) fn find_cloud_conn(&self, conn_id: &str) -> Option<octa::cloud::CloudConnection> {
        self.settings
            .cloud_connections
            .iter()
            .find(|c| c.id == conn_id)
            .cloned()
    }

    /// Expand (and lazily list) or collapse a cloud node.
    pub(crate) fn toggle_cloud_node(
        &mut self,
        ctx: &egui::Context,
        conn_id: String,
        prefix: String,
    ) {
        let key = (conn_id.clone(), prefix.clone());
        if self.cloud_browser.expanded.contains(&key) {
            self.cloud_browser.expanded.remove(&key);
            return;
        }
        self.cloud_browser.expanded.insert(key.clone());
        let cached = self
            .cloud_browser
            .listings
            .lock()
            .map(|m| m.contains_key(&key))
            .unwrap_or(false);
        if !cached {
            self.start_cloud_list(ctx, conn_id, prefix);
        }
    }

    /// Populate a node's listing if nobody has yet, without touching the
    /// sidebar's expansion state: the SQL workspace's cloud libraries read
    /// the same cache.
    pub(crate) fn ensure_cloud_listing(
        &mut self,
        ctx: &egui::Context,
        conn_id: String,
        prefix: String,
    ) {
        let key = (conn_id.clone(), prefix.clone());
        let cached = self
            .cloud_browser
            .listings
            .lock()
            .map(|m| m.contains_key(&key))
            .unwrap_or(false);
        if !cached {
            self.start_cloud_list(ctx, conn_id, prefix);
        }
    }

    /// Start, once, the recursive listing of `prefix` a cloud library with
    /// subfolders shows in the SQL workspace tree. Kept in the listing cache
    /// under [`octa::sql::library::assign::tree_listing_key`], keys as the
    /// one-level listing writes them (an account-level connection's start
    /// with the bucket).
    pub(crate) fn ensure_cloud_tree_listing(
        &mut self,
        ctx: &egui::Context,
        conn_id: String,
        prefix: String,
    ) {
        let key = (
            conn_id.clone(),
            octa::sql::library::assign::tree_listing_key(&prefix),
        );
        let listings = self.cloud_browser.listings.clone();
        if listings
            .lock()
            .map(|m| m.contains_key(&key))
            .unwrap_or(true)
        {
            return;
        }
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        if let Ok(mut m) = listings.lock() {
            m.insert(key.clone(), ListState::Loading);
        }
        let settings = self.settings.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<Vec<ObjectEntry>> {
                let (bconn, sub) = bind_bucket(&conn, &prefix);
                let creds = resolve_creds(&bconn, &settings);
                let provider = cloud::build_provider(&bconn, &creds)?;
                let cap = settings.library_list_cap();
                let (entries, cut) = provider.list_recursive(&sub, cap)?;
                if cut {
                    anyhow::bail!(octa::sql::library::assign::too_many_objects(cap));
                }
                Ok(if conn.account_level {
                    entries
                        .into_iter()
                        .map(|mut e| {
                            e.key = format!("{}/{}", bconn.bucket, e.key);
                            e
                        })
                        .collect()
                } else {
                    entries
                })
            })();
            let state = match result {
                Ok(entries) => ListState::Ready(entries),
                Err(e) => ListState::Error(format!("{e:#}")),
            };
            if let Ok(mut m) = listings.lock() {
                m.insert(key, state);
            }
            ctx.request_repaint();
        });
    }

    /// Expand the tree down to the folder `key` (a folder search hit),
    /// listing each level not listed yet. Never collapses anything.
    pub(crate) fn reveal_cloud_folder(
        &mut self,
        ctx: &egui::Context,
        conn_id: String,
        key: String,
    ) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        for prefix in reveal_path(&root_prefix(&conn), &key) {
            if !self
                .cloud_browser
                .expanded
                .contains(&(conn_id.clone(), prefix.clone()))
            {
                self.toggle_cloud_node(ctx, conn_id.clone(), prefix);
            }
        }
    }

    /// Drop a connection's cached listings, collapse its sub-folders, and
    /// re-list its root (Refresh button). Used after a sign-in or when the
    /// bucket has changed under us.
    pub(crate) fn refresh_cloud_conn(&mut self, ctx: &egui::Context, conn_id: String) {
        cloud::forget_cli_logins();
        if let Ok(mut m) = self.cloud_browser.listings.lock() {
            m.retain(|(c, _), _| c != &conn_id);
        }
        self.cloud_browser
            .expanded
            .retain(|(c, p)| c != &conn_id || p.is_empty());
        let root = self
            .find_cloud_conn(&conn_id)
            .map(|c| root_prefix(&c))
            .unwrap_or_default();
        self.cloud_browser
            .expanded
            .insert((conn_id.clone(), root.clone()));
        self.start_cloud_list(ctx, conn_id, root);
    }

    /// Search every object under the expanded connections for names that
    /// contain the search box's text, on a worker. An account-level
    /// connection is searched inside the buckets the user has opened: walking
    /// every bucket of an account is not a search, it is an inventory.
    pub(crate) fn start_cloud_search(&mut self, ctx: &egui::Context) {
        let query = self.cloud_browser.search_query.clone();
        let Some(needle) = tree_filter::needle(&query) else {
            return;
        };
        // (connection, bucket-qualified start key) pairs to walk.
        let mut roots: Vec<(cloud::CloudConnection, String)> = Vec::new();
        for conn in &self.settings.cloud_connections {
            let root = root_prefix(conn);
            // Not drawn, so not searched either.
            let hidden = self
                .settings
                .hidden_in_sidebar
                .contains(&super::sidebar_hidden::key(
                    super::sidebar_hidden::Kind::Cloud,
                    &conn.id,
                ));
            if hidden
                || !self
                    .cloud_browser
                    .expanded
                    .contains(&(conn.id.clone(), root.clone()))
            {
                continue;
            }
            if conn.account_level {
                // Expanded bucket nodes are the one-segment keys "<bucket>/".
                roots.extend(
                    self.cloud_browser
                        .expanded
                        .iter()
                        .filter(|(c, k)| {
                            c == &conn.id && k.ends_with('/') && k.matches('/').count() == 1
                        })
                        .map(|(_, k)| (conn.clone(), k.clone())),
                );
            } else {
                roots.push((conn.clone(), root));
            }
        }
        let slot = self.cloud_browser.search.clone();
        let Ok(mut s) = slot.lock() else {
            return;
        };
        let stop = s.start(&query);
        if roots.is_empty() {
            s.state = TreeSearch::Failed(octa::i18n::t("treesearch.need_expand"));
            return;
        }
        drop(s);
        let settings = self.settings.clone();
        let ctx = ctx.clone();
        let task = self
            .long_tasks
            .start(octa::i18n::t("notify.task_cloud_search"));
        std::thread::spawn(move || {
            let _task = task;
            let mut hits = Vec::new();
            let mut errors = Vec::new();
            let mut listed = 0usize;
            let mut stopped_at = None;
            for (conn, start) in &roots {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let room = SEARCH_MAX_OBJECTS.saturating_sub(listed);
                if room == 0 {
                    stopped_at = Some(listed);
                    break;
                }
                let walked = (|| -> anyhow::Result<(Vec<ObjectEntry>, bool)> {
                    let (bconn, sub) = bind_bucket(conn, start);
                    let creds = resolve_creds(&bconn, &settings);
                    let provider = cloud::build_provider(&bconn, &creds)?;
                    let (mut entries, truncated) =
                        provider.list_recursive_until(&sub, room, &stop)?;
                    // Keys under an account-level connection carry their
                    // bucket, like the tree's node keys do.
                    if conn.account_level {
                        for e in &mut entries {
                            e.key = format!("{}/{}", bconn.bucket, e.key);
                        }
                    }
                    Ok((entries, truncated))
                })();
                match walked {
                    Ok((entries, truncated)) => {
                        listed += entries.len();
                        let hit = |key: String, is_folder: bool| {
                            let name = key.trim_end_matches('/').rsplit('/').next()?.to_string();
                            search_matches(&name, &key, &needle).then(|| CloudHit {
                                conn_id: conn.id.clone(),
                                conn_name: conn.name.clone(),
                                key,
                                name,
                                is_folder,
                            })
                        };
                        // A recursive listing has no folder entries: the
                        // folders are the key prefixes below the start.
                        let folders = folders_below(start, entries.iter().map(|e| e.key.as_str()));
                        hits.extend(folders.into_iter().filter_map(|k| hit(k, true)));
                        hits.extend(
                            entries
                                .into_iter()
                                .filter(|e| !e.key.ends_with('/'))
                                .filter_map(|e| hit(e.key, false)),
                        );
                        if truncated {
                            stopped_at = Some(listed);
                            break;
                        }
                    }
                    Err(e) => errors.push(format!("{}: {e:#}", conn.name)),
                }
            }
            // A connection that failed does not hide what the others found.
            let state = if hits.is_empty() && !errors.is_empty() {
                TreeSearch::Failed(
                    octa::i18n::t("treesearch.failed").replace("{error}", &errors.join("; ")),
                )
            } else {
                TreeSearch::Done { hits, stopped_at }
            };
            if let Ok(mut s) = slot.lock() {
                s.finish(&stop, state);
            }
            ctx.request_repaint();
        });
    }

    fn start_cloud_list(&mut self, ctx: &egui::Context, conn_id: String, prefix: String) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        let settings = self.settings.clone();
        let key = (conn_id, prefix.clone());
        let listings = self.cloud_browser.listings.clone();
        if let Ok(mut m) = listings.lock() {
            m.insert(key.clone(), ListState::Loading);
        }
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<Vec<ObjectEntry>> {
                if conn.account_level {
                    if prefix.is_empty() {
                        // Root of an account-level connection: list buckets.
                        let buckets = cloud::list_account_buckets(&conn)?;
                        return Ok(buckets
                            .into_iter()
                            .map(|b| ObjectEntry {
                                name: b.clone(),
                                key: format!("{b}/"),
                                is_prefix: true,
                                size: None,
                                modified: None,
                                etag: None,
                                version: None,
                            })
                            .collect());
                    }
                    // Inside a bucket: bind a provider to it, list the relative
                    // subkey, then re-qualify keys with the bucket so the tree's
                    // child node keys remain "<bucket>/<subkey>".
                    let (bconn, sub) = bind_bucket(&conn, &prefix);
                    let bucket = bconn.bucket.clone();
                    let creds = resolve_creds(&bconn, &settings);
                    let provider = cloud::build_provider(&bconn, &creds)?;
                    let entries = provider.list(&sub)?;
                    return Ok(entries
                        .into_iter()
                        .map(|mut e| {
                            e.key = format!("{bucket}/{}", e.key);
                            e
                        })
                        .collect());
                }
                // ponytail: account-level browse degrades to an error message when the CLI can't enumerate; bucket-scoped connections cover the no-CLI case.
                let creds = resolve_creds(&conn, &settings);
                let provider = cloud::build_provider(&conn, &creds)?;
                provider.list(&prefix)
            })();
            let state = match result {
                Ok(entries) => ListState::Ready(entries),
                Err(e) => ListState::Error(format!("{e:#}")),
            };
            if let Ok(mut m) = listings.lock() {
                m.insert(key, state);
            }
            ctx.request_repaint();
        });
    }

    /// Download a cloud object to a temp file and queue it for opening.
    pub(crate) fn open_cloud_object(
        &mut self,
        ctx: &egui::Context,
        conn_id: String,
        key: String,
        name: String,
    ) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        // Account-level connections have an empty `bucket`; the `key` already
        // carries the bucket as its first segment, so don't double it up.
        let label = if conn.account_level {
            format!("{name} @ {}://{}", conn.kind.scheme(), key)
        } else {
            format!("{name} @ {}://{}/{}", conn.kind.scheme(), conn.bucket, key)
        };
        let settings = self.settings.clone();
        let pending = self.cloud_browser.pending_open.clone();
        let ctx = ctx.clone();
        self.status_message = Some((
            format!("{} {name}", octa::i18n::t("cloud.opening")),
            std::time::Instant::now(),
        ));
        let task = self
            .long_tasks
            .start(octa::i18n::t("notify.task_cloud_download"));
        let open = self.begin_open(&super::refresh::cloud_source(&conn_id, &key));
        std::thread::spawn(move || {
            let _task = task;
            let result = fetch_object_to_temp(&conn, &key, &name, &settings);
            let item = match result {
                Ok(path) => CloudOpenResult::Ready {
                    path,
                    label,
                    conn_id,
                    key,
                    open,
                },
                Err(e) => CloudOpenResult::Failed(format!(
                    "{} {name}: {e:#}",
                    octa::i18n::t("cloud.open_failed")
                )),
            };
            if let Ok(mut p) = pending.lock() {
                p.push(item);
            }
            ctx.request_repaint();
        });
    }

    /// Recursively list everything under (conn, prefix) into a detached
    /// inventory tab. The listing (network, possibly a CLI shell-out for
    /// credentials) runs on a worker thread; `drain_cloud_pending_open`
    /// opens the tab on the main thread.
    pub(crate) fn cloud_inventory(&mut self, ctx: &egui::Context, conn_id: String, prefix: String) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        // An account-level root has no bucket to list yet; ask the user to
        // run the inventory on a bucket (or deeper) instead.
        if conn.account_level && prefix.is_empty() {
            self.status_message = Some((
                octa::i18n::t("inventory.account_root"),
                std::time::Instant::now(),
            ));
            return;
        }
        let label = if conn.account_level {
            format!("{}://{}", conn.kind.scheme(), prefix.trim_end_matches('/'))
        } else if prefix.is_empty() {
            format!("{}://{}", conn.kind.scheme(), conn.bucket)
        } else {
            format!(
                "{}://{}/{}",
                conn.kind.scheme(),
                conn.bucket,
                prefix.trim_end_matches('/')
            )
        };
        let settings = self.settings.clone();
        let pending = self.cloud_browser.pending_open.clone();
        let ctx = ctx.clone();
        self.status_message = Some((
            format!("{} {label}", octa::i18n::t("inventory.listing")),
            std::time::Instant::now(),
        ));
        let task = self
            .long_tasks
            .start(octa::i18n::t("notify.task_cloud_inventory"));
        let open = self.begin_open("");
        std::thread::spawn(move || {
            let _task = task;
            let result = (|| -> anyhow::Result<(Vec<ObjectEntry>, bool)> {
                if conn.account_level {
                    // Bind the bucket named by the prefix's first segment and
                    // re-qualify keys so paths read "<bucket>/<key>".
                    let (bconn, sub) = bind_bucket(&conn, &prefix);
                    let bucket = bconn.bucket.clone();
                    let creds = resolve_creds(&bconn, &settings);
                    let provider = cloud::build_provider(&bconn, &creds)?;
                    let (entries, truncated) = provider.list_recursive(&sub, INVENTORY_CAP)?;
                    return Ok((
                        entries
                            .into_iter()
                            .map(|mut e| {
                                e.key = format!("{bucket}/{}", e.key);
                                e
                            })
                            .collect(),
                        truncated,
                    ));
                }
                let creds = resolve_creds(&conn, &settings);
                let provider = cloud::build_provider(&conn, &creds)?;
                provider.list_recursive(&prefix, INVENTORY_CAP)
            })();
            let item = match result {
                Ok((entries, truncated)) => CloudOpenResult::InventoryReady {
                    table: Box::new(octa::data::inventory::build_inventory_table(&entries)),
                    label,
                    truncated,
                    open,
                },
                Err(e) => CloudOpenResult::Failed(format!(
                    "{} {label}: {e:#}",
                    octa::i18n::t("cloud.open_failed")
                )),
            };
            if let Ok(mut p) = pending.lock() {
                p.push(item);
            }
            ctx.request_repaint();
        });
    }

    /// Union every readable table under a cloud folder into one table, the same
    /// way the sidebar's "Union selected files..." does, but without the user
    /// ticking each file. `recursive` also descends into subfolders.
    ///
    /// Listing + downloading run on one worker thread; the main thread picks up
    /// the temp paths in `drain_cloud_pending_open` and hands them to
    /// `open_union_for_files` (`CloudOpenResult::UnionReady`).
    pub(crate) fn cloud_union_folder(
        &mut self,
        ctx: &egui::Context,
        conn_id: String,
        prefix: String,
        recursive: bool,
    ) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        if conn.account_level && prefix.is_empty() {
            // No bucket chosen yet: same guard as the inventory action.
            self.status_message = Some((
                octa::i18n::t("inventory.account_root"),
                std::time::Instant::now(),
            ));
            return;
        }
        // Extension allowlist, computed on the main thread (the registry lives
        // on `self`; the worker cannot borrow it).
        let allowed_exts: HashSet<String> = self
            .registry
            .all_extensions()
            .into_iter()
            .map(|e| e.to_ascii_lowercase())
            .collect();
        let settings = self.settings.clone();
        let pending = self.cloud_browser.pending_open.clone();
        let ctx = ctx.clone();
        // Total is unknown until the listing returns, so start at 0 (= no
        // counter yet) and let the worker fill it in.
        let progress =
            super::state::UnionProgress::new(&octa::i18n::t("union_tree.folder_listing"), 0);
        let (label, done, total) = (
            progress.label.clone(),
            progress.done.clone(),
            progress.total.clone(),
        );
        self.union_progress = Some(progress);
        std::thread::spawn(move || {
            let item = (|| -> CloudOpenResult {
                // 1. List the folder (recursive or one level), then filter to
                //    readable files.
                let list_result = (|| -> anyhow::Result<Vec<ObjectEntry>> {
                    if conn.account_level {
                        let (bconn, sub) = bind_bucket(&conn, &prefix);
                        let bucket = bconn.bucket.clone();
                        let creds = resolve_creds(&bconn, &settings);
                        let provider = cloud::build_provider(&bconn, &creds)?;
                        let entries = if recursive {
                            provider.list_recursive(&sub, INVENTORY_CAP)?.0
                        } else {
                            provider.list(&sub)?
                        };
                        Ok(entries
                            .into_iter()
                            .map(|mut e| {
                                e.key = format!("{bucket}/{}", e.key);
                                e
                            })
                            .collect())
                    } else {
                        let creds = resolve_creds(&conn, &settings);
                        let provider = cloud::build_provider(&conn, &creds)?;
                        if recursive {
                            Ok(provider.list_recursive(&prefix, INVENTORY_CAP)?.0)
                        } else {
                            provider.list(&prefix)
                        }
                    }
                })();
                let entries = match list_result {
                    Ok(e) => e,
                    Err(e) => {
                        return CloudOpenResult::Failed(format!(
                            "{} {e:#}",
                            octa::i18n::t("cloud.open_failed")
                        ));
                    }
                };
                let mut files = data_objects(&entries, &allowed_exts);
                if files.len() < 2 {
                    return CloudOpenResult::Failed(octa::i18n::t("union.need_two"));
                }
                // 2. Cap, then download each to a temp. The Union dialog reads
                //    every one of them fully into memory, so an uncapped data
                //    lake would OOM. "Unlimited" resolves to `usize::MAX`,
                //    i.e. no truncation at all.
                let cap = settings.folder_union_cap();
                let mut skipped = files.len().saturating_sub(cap);
                files.truncate(cap);
                // Listing done: switch the status-bar spinner over to the
                // download phase, now that the count is known.
                if let Ok(mut l) = label.lock() {
                    *l = octa::i18n::t("cloud.union_downloading");
                }
                total.store(files.len(), std::sync::atomic::Ordering::Relaxed);
                let jobs: Vec<_> = files
                    .iter()
                    .map(|(key, name)| (conn.clone(), key.clone(), name.clone()))
                    .collect();
                let mut paths = Vec::new();
                for (job, result) in jobs
                    .iter()
                    .zip(fetch_objects_parallel(&jobs, &settings, &done))
                {
                    match result {
                        Ok(p) => paths.push((p, job.2.clone())),
                        Err(_) => skipped += 1,
                    }
                }
                if paths.len() < 2 {
                    CloudOpenResult::Failed(octa::i18n::t("union.need_two"))
                } else {
                    CloudOpenResult::UnionReady {
                        files: paths,
                        skipped,
                    }
                }
            })();
            if let Ok(mut p) = pending.lock() {
                p.push(item);
            }
            ctx.request_repaint();
        });
    }

    /// Download every cloud object the user has selected in the sidebar and open
    /// the Union dialog over them, the same way "Union selected files..." works
    /// in the local directory tree.
    ///
    /// The downloads run on one worker thread (the network calls must not block
    /// the UI); the main thread picks the temp paths up in
    /// `drain_cloud_pending_open` and hands them to `open_union_for_files`.
    pub(crate) fn union_cloud_selection(&mut self, ctx: &egui::Context) {
        let selection: Vec<CloudSelection> = self.cloud_browser.selected.iter().cloned().collect();
        if selection.len() < 2 {
            self.status_message =
                Some((octa::i18n::t("union.need_two"), std::time::Instant::now()));
            return;
        }
        // Resolve each selection against its connection here, on the main
        // thread: `find_cloud_conn` borrows self, and the worker cannot.
        let mut jobs: Vec<(octa::cloud::CloudConnection, CloudSelection)> = Vec::new();
        for sel in selection {
            if let Some(conn) = self.find_cloud_conn(&sel.conn_id) {
                jobs.push((conn, sel));
            }
        }
        if jobs.len() < 2 {
            self.status_message =
                Some((octa::i18n::t("union.need_two"), std::time::Instant::now()));
            return;
        }

        let settings = self.settings.clone();
        let pending = self.cloud_browser.pending_open.clone();
        let ctx = ctx.clone();
        let progress =
            super::state::UnionProgress::new(&octa::i18n::t("cloud.union_downloading"), jobs.len());
        let done = progress.done.clone();
        self.union_progress = Some(progress);
        std::thread::spawn(move || {
            let fetches: Vec<_> = jobs
                .iter()
                .map(|(conn, sel)| (conn.clone(), sel.key.clone(), sel.name.clone()))
                .collect();
            let mut paths = Vec::new();
            let mut failed = Vec::new();
            for (fetch, result) in fetches
                .iter()
                .zip(fetch_objects_parallel(&fetches, &settings, &done))
            {
                match result {
                    Ok(p) => paths.push((p, fetch.2.clone())),
                    Err(e) => failed.push(e),
                }
            }
            let item = if paths.len() < 2 {
                CloudOpenResult::Failed(format!(
                    "{} {}",
                    octa::i18n::t("cloud.union_failed"),
                    failed.join("; ")
                ))
            } else {
                CloudOpenResult::UnionReady {
                    files: paths,
                    skipped: failed.len(),
                }
            };
            if let Ok(mut p) = pending.lock() {
                p.push(item);
            }
            ctx.request_repaint();
        });
    }

    /// Run browser sign-in for a connection (shells out to its cloud CLI). On
    /// success the worker only records `Done`; the main thread
    /// (`drain_cloud_sign_ins`) re-lists with the fresh token, since re-listing
    /// needs `&mut self`.
    pub(crate) fn cloud_sign_in(&mut self, ctx: &egui::Context, conn_id: String) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        let kind = conn.kind;
        let profile = conn.profile.clone();
        let status = self.cloud_browser.sign_in_status.clone();
        let ctx = ctx.clone();
        if let Ok(mut m) = status.lock() {
            m.insert(conn_id.clone(), SignInState::InProgress);
        }
        std::thread::spawn(move || {
            let result = cloud::interactive_login(kind, profile.as_deref());
            let state = match result {
                Ok(()) => SignInState::Done,
                Err(e) => SignInState::Failed(format!("{e:#}")),
            };
            if let Ok(mut m) = status.lock() {
                m.insert(conn_id, state);
            }
            ctx.request_repaint();
        });
    }

    /// Finish any just-completed sign-ins on the main thread: drop the
    /// connection's cached listings (clearing a stale auth error) and re-list
    /// its root if it is open, so the freshly-authenticated content appears
    /// without the user clicking Refresh. Called once per frame.
    pub(crate) fn drain_cloud_sign_ins(&mut self, ctx: &egui::Context) {
        let done: Vec<String> = {
            let Ok(mut m) = self.cloud_browser.sign_in_status.lock() else {
                return;
            };
            let done: Vec<String> = m
                .iter()
                .filter(|(_, s)| matches!(s, SignInState::Done))
                .map(|(k, _)| k.clone())
                .collect();
            for k in &done {
                m.remove(k);
            }
            done
        };
        for id in done {
            if let Ok(mut l) = self.cloud_browser.listings.lock() {
                l.retain(|(c, _), _| c != &id);
            }
            // A successful sign-in usually means new credentials work, so the
            // saved-secret picture may have changed too; recompute on next open.
            self.cloud_browser.secret_cache.remove(&id);
            let root = self
                .find_cloud_conn(&id)
                .map(|c| root_prefix(&c))
                .unwrap_or_default();
            let root_open = self
                .cloud_browser
                .expanded
                .contains(&(id.clone(), root.clone()));
            if root_open {
                self.start_cloud_list(ctx, id.clone(), root);
            }
            self.status_message =
                Some((octa::i18n::t("cloud.signed_in"), std::time::Instant::now()));
        }
    }

    /// Upload a cloud-opened tab's freshly-saved temp file back to its object.
    /// Caller (`save_tab`) gates on the connection's `allow_writes` and on the local
    /// save having completed.
    /// `wrote_text` says the save wrote the tab's text rather than its table.
    pub(crate) fn upload_cloud_tab(
        &mut self,
        tab_idx: usize,
        local_path: std::path::PathBuf,
        wrote_text: bool,
    ) {
        let Some(origin) = self.tabs[tab_idx].cloud_origin.clone() else {
            return;
        };
        let own_save = Some((self.tabs[tab_idx].id, wrote_text));
        self.start_cloud_upload(origin.conn_id, origin.key, local_path, None, own_save);
    }

    /// Upload the file at `local_path` to `key` (as the tree spells it) on
    /// connection `conn_id`, on a worker, in blocks. `keep` is a temp folder
    /// holding the file, removed once the upload is over. Reports via
    /// `status`; the folder the file lands in is re-listed if it is open.
    /// `own_save` is set for the save of a tab that came from this object (see
    /// [`Self::upload_cloud_tab`]). Callers check the connection's
    /// `allow_writes`.
    pub(crate) fn start_cloud_upload(
        &mut self,
        conn_id: String,
        key: String,
        local_path: std::path::PathBuf,
        keep: Option<octa::formats::encrypt::ProtectedTempDir>,
        own_save: Option<(TabId, bool)>,
    ) {
        let Some(conn) = self.find_cloud_conn(&conn_id) else {
            return;
        };
        let url = if conn.account_level {
            format!("{}://{}", conn.kind.scheme(), key)
        } else {
            format!("{}://{}/{}", conn.kind.scheme(), conn.bucket, key)
        };
        self.status_message = Some((
            format!("{} {url}", octa::i18n::t("cloud.uploading")),
            std::time::Instant::now(),
        ));
        // One at a time per address: side by side the older of two saves could
        // arrive last, and over SFTP both write the same temporary file.
        let busy = self.cloud_browser.uploads.iter().any(|u| u.url == url);
        let upload = Upload {
            object: (conn.id.clone(), key),
            url,
            own_save,
            started: std::time::Instant::now(),
        };
        self.cloud_browser.uploads.push(upload.clone());
        let task = self
            .long_tasks
            .start(octa::i18n::t("notify.task_cloud_upload"));
        let job = UploadJob {
            upload,
            conn,
            local_path,
            keep,
            task,
        };
        if busy {
            self.cloud_browser.upload_queue.push(job);
        } else {
            self.run_upload(job);
        }
    }

    pub(crate) fn run_upload(&mut self, job: UploadJob) {
        let UploadJob {
            upload,
            conn,
            local_path,
            keep,
            task,
        } = job;
        let settings = self.settings.clone();
        let status = self.cloud_browser.status.clone();
        let uploaded = self.cloud_browser.uploaded.clone();
        let uploads_over = self.cloud_browser.uploads_over.clone();
        let repaint = self.cloud_browser.repaint.clone();
        std::thread::spawn(move || {
            let (key, url) = (&upload.object.1, &upload.url);
            let _task = task;
            // The file is read here, block by block, not on the UI thread: a
            // saved table is exactly as big as the table.
            // A crash in there has to be reported too, or closing the tab
            // would wait for it forever.
            let result = octa::diagnostics::crash::caught(|| -> anyhow::Result<u64> {
                let (bconn, real_key) = bind_bucket(&conn, key);
                let creds = resolve_creds(&bconn, &settings);
                let provider = cloud::build_provider(&bconn, &creds)?;
                let parallel = conn.parallel_or(settings.cloud_download_concurrency);
                cloud::upload_file(provider.as_ref(), &local_path, &real_key, parallel)
            })
            .unwrap_or_else(|e| Err(anyhow::Error::msg(e)));
            drop(keep);
            let arrived = result.is_ok();
            let msg = match result {
                Ok(_) => {
                    if let Ok(mut u) = uploaded.lock() {
                        u.push((conn.id.clone(), parent_folder(key)));
                    }
                    format!("{} {url}", octa::i18n::t("cloud.uploaded"))
                }
                Err(e) => format!("{} {url}: {e:#}", octa::i18n::t("cloud.upload_failed")),
            };
            if let Ok(mut s) = status.lock() {
                *s = Some(msg);
            }
            if let Ok(mut o) = uploads_over.lock() {
                o.push((upload, arrived));
            }
            // Every other worker in this file wakes the UI; this one did not,
            // so its result waited for an unrelated repaint.
            if let Some(ctx) = repaint {
                ctx.request_repaint();
            }
        });
    }

    /// Open any downloads that finished since last frame, and surface any
    /// upload status. Runs on the main thread (touches tabs/egui); called
    /// from the update loop.
    pub(crate) fn drain_cloud_pending_open(&mut self, ctx: &egui::Context) {
        if let Ok(mut s) = self.cloud_browser.status.lock()
            && let Some(msg) = s.take()
        {
            self.status_message = Some((msg, std::time::Instant::now()));
        }
        let uploads_over = self
            .cloud_browser
            .uploads_over
            .lock()
            .map(|mut o| std::mem::take(&mut *o))
            .unwrap_or_default();
        for (upload, arrived) in uploads_over {
            self.upload_over(upload, arrived, ctx);
        }
        let uploaded = self
            .cloud_browser
            .uploaded
            .lock()
            .map(|mut u| std::mem::take(&mut *u))
            .unwrap_or_default();
        for node in uploaded {
            if self.cloud_browser.expanded.contains(&node) {
                self.start_cloud_list(ctx, node.0, node.1);
            }
        }
        let drained: Vec<CloudOpenResult> = {
            let Ok(mut p) = self.cloud_browser.pending_open.lock() else {
                return;
            };
            if p.is_empty() {
                return;
            }
            std::mem::take(&mut *p)
        };
        for item in drained {
            match item {
                CloudOpenResult::Ready {
                    path,
                    label,
                    conn_id,
                    key,
                    open,
                } => self.place_open(open, |app| {
                    app.retarget_cloud_hit(&conn_id, &key, &path);
                    let file = path.clone();
                    // A refresh lands in the tab it came from; anything
                    // else gets a tab of its own.
                    match app.take_reload_slot(&super::refresh::cloud_source(&conn_id, &key)) {
                        super::refresh::ReloadSlot::Dropped => {
                            let _ = std::fs::remove_file(&path);
                            return;
                        }
                        super::refresh::ReloadSlot::Replaced => app.load_file(path),
                        super::refresh::ReloadSlot::NotClaimed => app.load_file_in_new_tab(path),
                    }
                    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                        tab.cloud_origin = Some(CloudOrigin { conn_id, key });
                        tab.cloud_file = Some(file);
                        tab.custom_tab_label = Some(label);
                    }
                }),
                CloudOpenResult::UnionReady { files, skipped } => {
                    // Download phase over; `open_union_for_files` installs its
                    // own read-phase progress right after, so the spinner runs
                    // continuously from download to dialog.
                    self.union_progress = None;
                    if skipped > 0 {
                        self.status_message = Some((
                            format!("{} {skipped}", octa::i18n::t("union_tree.skipped")),
                            std::time::Instant::now(),
                        ));
                    }
                    // Same dialog, same reconciliation plan as the local
                    // directory tree: the files just came from a bucket.
                    self.open_union_for_files(files);
                }
                CloudOpenResult::InventoryReady {
                    table,
                    label,
                    truncated,
                    open,
                } => {
                    let rows = table.row_count();
                    let mut new_tab =
                        super::state::TabState::new(self.settings.default_search_mode);
                    new_tab.table = *table;
                    new_tab.custom_tab_label = Some(format!(
                        "{} - {label}",
                        octa::i18n::t("inventory.tab_label")
                    ));
                    if truncated {
                        new_tab.parse_error_banner =
                            Some(octa::i18n::t("inventory.truncated").replace(
                                "{n}",
                                &octa::ui::status_bar::format_number(INVENTORY_CAP),
                            ));
                    }
                    self.place_open(open, |app| app.push_result_tab(new_tab));
                    self.status_message = Some((
                        format!("{} {rows} ({label})", octa::i18n::t("inventory.done")),
                        std::time::Instant::now(),
                    ));
                }
                CloudOpenResult::PairReady { left, right, label } => {
                    self.start_pair_compare(left, right, label);
                }
                CloudOpenResult::CopyReady { path, label, open } => self.place_open(open, |app| {
                    app.load_file_in_new_tab(path);
                    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                        tab.custom_tab_label = Some(label);
                    }
                }),
                CloudOpenResult::Restored {
                    conn_id,
                    key,
                    message,
                } => {
                    self.after_cloud_restore(&conn_id, &key, ctx);
                    self.status_message = Some((message, std::time::Instant::now()));
                }
                CloudOpenResult::Failed(msg) => {
                    // Covers a failed union listing/download too, so the
                    // spinner never outlives its job.
                    self.union_progress = None;
                    self.fail_reload("cloud:");
                    self.status_message = Some((msg, std::time::Instant::now()));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "cloud_browser_union_folder_tests.rs"]
mod union_folder_tests;

#[cfg(test)]
#[path = "cloud_browser_sort_tests.rs"]
mod sort_tests;

#[cfg(test)]
#[path = "cloud_browser_bind_bucket_tests.rs"]
mod bind_bucket_tests;

#[cfg(test)]
#[path = "cloud_browser_search_tests.rs"]
mod search_tests;
