//! Everything a query's library work needs, gathered where the settings are
//! (the window thread, the CLI, the MCP server) and handed to the worker
//! whole: the libraries whose names pass the check, the connections they
//! use, and the secrets of only those connections the query names. Reading a
//! secret is not connecting; nothing here reaches a server.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use super::refs::{self, LibraryRef};
use super::{Library, LibrarySource, LocalKind, Shape};
use crate::cloud::{CloudConnection, ProviderCreds};
use crate::db::DbConnection;
use crate::formats::write_options::ParquetOptions;
use crate::ui::settings::AppSettings;

/// How a library reaches a database it cannot ATTACH; tests put a fake here.
pub type ConnectFn = std::sync::Arc<
    dyn Fn(&DbConnection) -> anyhow::Result<Box<dyn crate::db::DbConnector>> + Send + Sync,
>;

#[derive(Clone)]
pub struct LibraryEnv {
    pub libraries: Vec<Library>,
    pub db: Vec<DbConnection>,
    pub cloud: Vec<CloudConnection>,
    /// Connection id -> (secret, SSH secret), for the connections the query
    /// names.
    pub db_secrets: HashMap<String, (Option<String>, Option<String>)>,
    pub cloud_creds: HashMap<String, ProviderCreds>,
    /// Connection id -> a GCS connection's HMAC key pair (access id,
    /// secret), which only a Delta or Iceberg table there needs.
    pub cloud_hmac: HashMap<String, (String, String)>,
    /// The rows-loaded-on-open setting when the env was made (`usize::MAX`
    /// for Unlimited); a library's Fetch all lifts it.
    pub row_cap: usize,
    /// How long a copy of a table whose source cannot tell whether it
    /// changed is reused; 0 fetches again every query.
    pub reuse_minutes: u32,
    /// How many objects a cloud folder whose library reads subfolders lists
    /// before it stops (`usize::MAX` for Unlimited).
    pub list_cap: usize,
    /// Parquet of at least this many bytes in a cloud library is read in the
    /// bucket when a query needs only a part of it ([`super::direct`]).
    pub direct_from: u64,
    pub parquet: ParquetOptions,
    /// A browser sign-in can be offered (the GUI), instead of an error that
    /// names the command to run (CLI, MCP).
    pub gui: bool,
    /// `None`: [`crate::db::connect`].
    pub connect: Option<ConnectFn>,
}

impl LibraryEnv {
    /// The env for testing `lib` alone (Settings' Test connection,
    /// `--test-library`), with that library's secrets. `lib` may be one the
    /// form has not saved yet. Leaves the copy cache alone: nothing here
    /// fetches, and Settings' unsaved draft must not move or shrink it.
    pub fn for_library(settings: &AppSettings, lib: &Library, gui: bool) -> Self {
        let mut env = Self::build(settings, "", gui, &[]);
        env.libraries = vec![lib.clone()];
        env.gather_secrets(settings, lib);
        env
    }

    /// The env for running `query` with Settings as they are. Libraries whose
    /// names fail the check are left out (the panel shows them as errors),
    /// and so is every library in `exclude`: a name a one-off CLI/MCP table
    /// already uses.
    pub fn for_query(settings: &AppSettings, query: &str, gui: bool, exclude: &[&str]) -> Self {
        if let Some(cfg) = settings.library_cache_config() {
            super::cache::LibraryCache::global().configure(cfg);
        }
        Self::build(settings, query, gui, exclude)
    }

    fn build(settings: &AppSettings, query: &str, gui: bool, exclude: &[&str]) -> Self {
        let (usable, _) = super::usable(&settings.libraries);
        let mut env = LibraryEnv {
            libraries: usable
                .into_iter()
                .filter(|l| !exclude.iter().any(|x| x.eq_ignore_ascii_case(&l.name)))
                .cloned()
                .collect(),
            db: settings.db_connections.clone(),
            cloud: settings.cloud_connections.clone(),
            db_secrets: HashMap::new(),
            cloud_creds: HashMap::new(),
            cloud_hmac: Default::default(),
            row_cap: crate::formats::initial_load_rows(),
            reuse_minutes: settings.library_reuse_minutes,
            list_cap: settings.library_list_cap(),
            direct_from: settings.library_direct_from(),
            parquet: settings.write_options.parquet.clone(),
            gui,
            connect: None,
        };
        for r in env.refs(query) {
            if let Some(lib) = env.library(&r.library).cloned() {
                env.gather_secrets(settings, &lib);
            }
        }
        env
    }

    /// Read the secrets of the connection `lib` uses, once.
    fn gather_secrets(&mut self, settings: &AppSettings, lib: &Library) {
        match &lib.source {
            LibrarySource::Db { connection, .. } => {
                self.db_secrets
                    .entry(connection.clone())
                    .or_insert_with(|| {
                        (
                            crate::ui::settings::db_secrets::get_db_secret(connection, settings),
                            crate::ui::settings::db_secrets::get_ssh_secret(connection, settings),
                        )
                    });
            }
            LibrarySource::Cloud { connection, .. } => {
                if let Some(c) = self.cloud.iter().find(|c| &c.id == connection).cloned() {
                    self.cloud_creds
                        .entry(connection.clone())
                        .or_insert_with(|| {
                            crate::ui::settings::cloud_secrets::resolve_creds(&c, settings)
                        });
                    if c.kind == crate::cloud::CloudKind::Gcs
                        && !self.cloud_hmac.contains_key(connection)
                        && let Some(pair) =
                            crate::ui::settings::cloud_secrets::get_gcs_hmac(connection, settings)
                    {
                        self.cloud_hmac.insert(connection.clone(), pair);
                    }
                }
            }
            LibrarySource::Local { .. } => {}
        }
    }

    pub fn library(&self, name: &str) -> Option<&Library> {
        self.libraries
            .iter()
            .find(|l| l.name.eq_ignore_ascii_case(name))
    }

    pub fn db_conn(&self, id: &str) -> Option<&DbConnection> {
        self.db.iter().find(|c| c.id == id)
    }

    pub fn cloud_conn(&self, id: &str) -> Option<&CloudConnection> {
        self.cloud.iter().find(|c| c.id == id)
    }

    /// How `lib` is written in a query, or `None` when it cannot be.
    pub fn shape(&self, lib: &Library) -> Option<Shape> {
        match &lib.source {
            LibrarySource::Db { connection, .. } => lib.shape(self.db_conn(connection), None),
            LibrarySource::Local { path, .. } => lib.shape(None, Some(local_kind_cached(path))),
            LibrarySource::Cloud { .. } => lib.shape(None, None),
        }
    }

    /// The libraries `query` names, with the parts its shape uses.
    pub fn refs(&self, query: &str) -> Vec<LibraryRef> {
        let shaped: Vec<(String, Shape)> = self
            .libraries
            .iter()
            .filter_map(|l| Some((l.name.clone(), self.shape(l)?)))
            .collect();
        let pairs: Vec<(&str, Shape)> = shaped.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        refs::find(query, &pairs)
    }

    /// The row cap for `lib`'s fetches.
    pub fn cap_for(&self, lib: &Library) -> usize {
        if lib.fetch_all {
            usize::MAX
        } else {
            self.row_cap
        }
    }
}

/// What a path was found to be, by path, with the modified time it had.
type KindMemo = HashMap<PathBuf, (Option<SystemTime>, LocalKind)>;

/// [`super::local_kind`], remembered per path while the file's modified time
/// stays the same: every query asks, and a workbook's sheet list is not
/// free.
pub fn local_kind_cached(path: &Path) -> LocalKind {
    static MEMO: OnceLock<Mutex<KindMemo>> = OnceLock::new();
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let memo = MEMO.get_or_init(Default::default);
    if let Ok(map) = memo.lock()
        && let Some((when, kind)) = map.get(path)
        && *when == modified
    {
        return *kind;
    }
    let kind = super::local_kind(path);
    if let Ok(mut map) = memo.lock() {
        map.insert(path.to_path_buf(), (modified, kind));
    }
    kind
}

/// One saved library as a list shows it: the CLI's `--list-libraries`, the
/// MCP tool `list_libraries` and the GUI rows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LibraryInfo {
    pub name: String,
    /// `database`, `folder`, `file` or `cloud`.
    pub kind: &'static str,
    /// What it maps: `Prod PG sales`, `/data/raw`, `Lake raw/`.
    pub source: String,
    /// How a query writes its tables (`sales.<table>`), or `None` when it
    /// cannot be used.
    pub write_as: Option<String>,
    pub fetch_all: bool,
    /// How a folder library reads its subfolders (`off`, `files`, ...).
    pub subfolders: &'static str,
    /// Why it cannot be used, in English for the CLI and MCP.
    pub problem: Option<String>,
    /// How a query writes its tables, for the workspace tree.
    #[serde(skip)]
    pub shape: Option<Shape>,
}

/// Every saved library, the usable ones and the ones whose name or source
/// stops them, in the saved order. Nothing connects.
pub fn listing(settings: &AppSettings) -> Vec<LibraryInfo> {
    let env = LibraryEnv {
        libraries: settings.libraries.clone(),
        db: settings.db_connections.clone(),
        cloud: settings.cloud_connections.clone(),
        db_secrets: HashMap::new(),
        cloud_creds: HashMap::new(),
        cloud_hmac: Default::default(),
        row_cap: 0,
        reuse_minutes: 0,
        list_cap: 0,
        direct_from: 0,
        parquet: ParquetOptions::default(),
        gui: false,
        connect: None,
    };
    let (_, bad) = super::usable(&settings.libraries);
    settings
        .libraries
        .iter()
        .map(|lib| {
            let (kind, source) = match &lib.source {
                LibrarySource::Db {
                    connection,
                    catalog,
                    schema,
                    table,
                } => {
                    let conn = env
                        .db_conn(connection)
                        .map_or_else(|| connection.clone(), |c| c.name.clone());
                    let path: Vec<&str> = [catalog, schema, table]
                        .into_iter()
                        .filter_map(|p| p.as_deref())
                        .collect();
                    (
                        "database",
                        format!("{conn} {}", path.join(".")).trim().to_string(),
                    )
                }
                LibrarySource::Local { path, table } => {
                    let kind = if path.is_dir() { "folder" } else { "file" };
                    let mut s = path.display().to_string();
                    if let Some(t) = table {
                        s.push_str(&format!(" {t}"));
                    }
                    (kind, s)
                }
                LibrarySource::Cloud { connection, key } => {
                    let conn = env
                        .cloud_conn(connection)
                        .map_or_else(|| connection.clone(), |c| c.name.clone());
                    ("cloud", format!("{conn} {key}").trim().to_string())
                }
            };
            let shape = env.shape(lib);
            let problem = bad
                .iter()
                .find(|(l, _)| l.id == lib.id)
                .map(|(_, p)| crate::i18n::t_english(p.key()))
                .or_else(|| {
                    shape
                        .is_none()
                        .then(|| crate::i18n::t_english("library.cannot_be_written"))
                });
            LibraryInfo {
                name: lib.name.clone(),
                kind,
                source,
                write_as: shape
                    .filter(|_| problem.is_none())
                    .map(|s| lib.example(s, "<schema>", "<table>")),
                fetch_all: lib.fetch_all,
                subfolders: lib.subfolders.id(),
                problem,
                shape,
            }
        })
        .collect()
}
