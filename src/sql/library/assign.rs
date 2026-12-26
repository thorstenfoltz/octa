//! Making a query's libraries reachable in a workspace, right before the
//! query runs, on the connection that runs it. Only the libraries the query
//! names are touched, and of those only the tables it names are fetched.
//!
//! - Postgres, Redshift and MySQL connections, DuckDB and SQLite files are
//!   ATTACHed READ_ONLY under the library's name (a single table: a view over
//!   a hidden attach), so DuckDB reads them live.
//! - Local Parquet, CSV and JSON files are views that scan the file.
//! - Everything else (other engines, other file formats, cloud objects) is
//!   fetched into the [`LibraryCache`] and read through a view over the copy;
//!   a copy is reused when it covers the query and its source has not
//!   changed.
//!
//! A SELECT that only groups and counts one fetched table runs on its
//! server instead ([`super::aggregate`]): its answer becomes a workspace
//! table, and DuckDB runs the statement rewritten to read it.
//!
//! A library with tables but no ATTACH gets a catalog of its own
//! (`ATTACH ':memory:' AS name`) to hold those views, so `name.table` and
//! `name.schema.table` read as for an attached database.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use duckdb::Connection;

use super::aggregate::{self, Defaults};
use super::cache::{CachedCopy, CopyKey, LibraryCache, Request, now_unix, should_refetch};
use super::env::{LibraryEnv, local_kind_cached};
use super::pushdown::Tree;
use super::refs::LibraryRef;
use super::tree::{self, Plan, Planned, Source, TreeFile};
use super::{Library, LibrarySource, LocalKind, Shape, Subfolders};
use crate::db::{DbConnection, DbConnector, DbEngine};
use crate::formats::FormatRegistry;
use crate::formats::large::ScanKind;
use crate::sql::engine::quote_ident;

/// One table of a library, as the workspace lists it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Member {
    /// The schema, for a three-part library.
    pub schema: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryState {
    Ready,
    Failed(String),
    /// The connection needs a browser sign-in first; a query never opens one.
    NeedsSignIn {
        connection: String,
    },
}

/// What a prepare did for one library.
#[derive(Debug, Clone)]
pub struct LibraryLanded {
    pub name: String,
    pub state: LibraryState,
    /// The library's tables, when this prepare listed them.
    pub members: Option<Vec<Member>>,
    /// The copies its views read now, by view as a query writes it.
    pub held: Vec<(String, CachedCopy)>,
    /// Tables the row cap cut, as a query writes them, with the rows kept.
    pub cut: Vec<(String, usize)>,
    /// Local files its views read in place, which a sealed workspace must
    /// still allow.
    pub scanned: Vec<PathBuf>,
    /// Copies served but not kept, being larger than the cache limit.
    pub not_kept: Vec<String>,
    /// How a query writes its tables.
    pub shape: Option<Shape>,
    /// Tables a SELECT of the query grouped on their server, as a query
    /// writes them.
    pub pushed: Vec<String>,
    /// Files a table of parts left out (not Parquet, CSV or JSON Lines).
    pub skipped: usize,
    /// Delta, Iceberg or Lance tables inside a folder that its Subfolders
    /// choice does not read.
    pub lakes_left_out: usize,
}

/// What a [`Prepare`] did.
pub struct Prepared {
    pub landed: Vec<LibraryLanded>,
    /// The statement DuckDB runs in place of the query, when parts of it ran
    /// on their servers; `None` runs the query as written.
    pub query: Option<String>,
    /// The workspace tables holding those servers' answers, for the caller
    /// to drop once nothing reads them any more.
    pub pushed: Vec<String>,
}

/// Aggregate units on their way: what decides them, and the tables they
/// made.
struct Pushing {
    scalars: HashSet<String>,
    defaults: Defaults,
    tables: RefCell<Vec<String>>,
}

/// A name no other pushed answer of this process has.
fn pushed_table_name() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("__octa_push_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Drop answers nothing reads any more.
pub fn drop_pushed(conn: &Connection, tables: &[String]) {
    for t in tables {
        let _ = conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_ident(t)));
    }
}

/// A query's library work, ready to run on a worker.
pub struct Prepare {
    pub env: LibraryEnv,
    /// The query the libraries are for: what a fetch sends along is read off
    /// it.
    pub query: String,
    pub refs: Vec<LibraryRef>,
    pub stop: Arc<AtomicBool>,
    /// What it is doing now, for the status bar.
    pub progress: Arc<Mutex<String>>,
}

impl Prepare {
    /// `None` when `query` names no library: nothing to do.
    pub fn new(env: LibraryEnv, query: &str) -> Option<Self> {
        let refs = env.refs(query);
        (!refs.is_empty()).then(|| Prepare {
            env,
            query: query.to_string(),
            refs,
            stop: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(String::new())),
        })
    }

    /// Make every named library reachable on `conn`. One library failing does
    /// not stop the others; its query then fails on the name DuckDB cannot
    /// find, and the library's row says why. `Err` only when stopped.
    ///
    /// SELECTs that can run on their servers do first. If the statement
    /// that reads their answers cannot be put back together or prepared, it
    /// all runs again with nothing pushed: slower, the same answer.
    pub fn run(&self, conn: &Connection) -> Result<Prepared> {
        let local = |tree: Option<Tree>| -> Result<Prepared> {
            Ok(Prepared {
                landed: self.run_with(conn, tree.map(RefCell::new).as_ref(), None)?,
                query: None,
                pushed: Vec::new(),
            })
        };
        let Some(tree) = Tree::parse(conn, &self.query) else {
            return local(None);
        };
        let push = Pushing {
            scalars: aggregate::scalar_functions(conn),
            defaults: Defaults::read(conn),
            tables: RefCell::new(Vec::new()),
        };
        let working = RefCell::new(tree.clone());
        let landed = self
            .run_with(conn, Some(&working), Some(&push))
            .inspect_err(|_| drop_pushed(conn, &push.tables.borrow()))?;
        let pushed = push.tables.into_inner();
        if pushed.is_empty() {
            return Ok(Prepared {
                landed,
                query: None,
                pushed,
            });
        }
        let sql = working.into_inner().to_sql(conn);
        if let Some(sql) = sql.filter(|sql| conn.prepare(sql).is_ok()) {
            return Ok(Prepared {
                landed,
                query: Some(sql),
                pushed,
            });
        }
        drop_pushed(conn, &pushed);
        drop(landed);
        local(Some(tree))
    }

    fn run_with(
        &self,
        conn: &Connection,
        tree: Option<&RefCell<Tree>>,
        push: Option<&Pushing>,
    ) -> Result<Vec<LibraryLanded>> {
        let mut by_lib: BTreeMap<String, Vec<&LibraryRef>> = BTreeMap::new();
        let mut order = Vec::new();
        for r in &self.refs {
            if !by_lib.contains_key(&r.library) {
                order.push(r.library.clone());
            }
            by_lib.entry(r.library.clone()).or_default().push(r);
        }
        let mut out = Vec::new();
        for name in order {
            if self.stop.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            let Some(lib) = self.env.library(&name) else {
                continue;
            };
            let refs = by_lib.remove(&name).unwrap_or_default();
            let mut landed = LibraryLanded {
                name: lib.name.clone(),
                state: LibraryState::Ready,
                members: None,
                held: Vec::new(),
                cut: Vec::new(),
                scanned: Vec::new(),
                not_kept: Vec::new(),
                shape: self.env.shape(lib),
                pushed: Vec::new(),
                skipped: 0,
                lakes_left_out: 0,
            };
            let ctx = Ctx {
                conn,
                env: &self.env,
                lib,
                stop: &self.stop,
                progress: &self.progress,
                tree,
                push,
            };
            if let Err(e) = ctx.assign(&refs, &mut landed) {
                if self.stop.load(Ordering::Relaxed) {
                    bail!("stopped");
                }
                landed.state = match e.downcast_ref::<SignInFirst>() {
                    Some(SignInFirst(id)) => LibraryState::NeedsSignIn {
                        connection: id.clone(),
                    },
                    None => LibraryState::Failed(format!("{e:#}")),
                };
            }
            out.push(landed);
        }
        Ok(out)
    }
}

/// A connection that needs a browser sign-in before it can be reached.
#[derive(Debug)]
struct SignInFirst(String);

impl std::fmt::Display for SignInFirst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::i18n::t("library.sign_in_first"))
    }
}

impl std::error::Error for SignInFirst {}

struct Ctx<'a> {
    conn: &'a Connection,
    env: &'a LibraryEnv,
    lib: &'a Library,
    stop: &'a AtomicBool,
    progress: &'a Mutex<String>,
    /// The query's parse tree, for what to send along with a fetch; SELECTs
    /// that ran on their server are already rewritten in it.
    tree: Option<&'a RefCell<Tree>>,
    /// `None`: nothing runs on a server.
    push: Option<&'a Pushing>,
}

impl Ctx<'_> {
    fn say(&self, text: String) {
        if let Ok(mut p) = self.progress.lock() {
            *p = text;
        }
    }

    fn assign(&self, refs: &[&LibraryRef], landed: &mut LibraryLanded) -> Result<()> {
        let shape = self
            .env
            .shape(self.lib)
            .ok_or_else(|| anyhow!(crate::i18n::t("library.cannot_be_written")))?;
        match &self.lib.source {
            LibrarySource::Db {
                connection,
                catalog,
                schema,
                table,
            } => {
                let db = self
                    .env
                    .db_conn(connection)
                    .ok_or_else(|| anyhow!(crate::i18n::t("library.connection_gone")))?;
                let scope = Scope {
                    catalog: catalog.as_deref(),
                    schema: schema.as_deref(),
                    table: table.as_deref(),
                };
                if db.engine.duckdb_attachable() {
                    self.live_db(db, shape, &scope, landed)
                } else if db.engine.is_file() {
                    let path = crate::db::file_db::file_path(db)?;
                    self.file_db(
                        &path,
                        db.engine == DbEngine::DuckDb,
                        shape,
                        &scope,
                        refs,
                        landed,
                    )
                } else {
                    self.fetched_db(db, shape, &scope, refs, landed)
                }
            }
            LibrarySource::Local { path, table } => {
                let scope = Scope {
                    catalog: None,
                    schema: None,
                    table: table.as_deref(),
                };
                match local_kind_cached(path) {
                    LocalKind::DuckDbFile => self.file_db(path, true, shape, &scope, refs, landed),
                    LocalKind::MultiTable if is_sqlite(path) => {
                        self.file_db(path, false, shape, &scope, refs, landed)
                    }
                    LocalKind::MultiTable => self.workbook(path, table.as_deref(), refs, landed),
                    LocalKind::SingleTable => {
                        let view = quote_ident(&self.lib.name);
                        self.local_view(path, None, &view, &self.lib.name, landed)
                    }
                    LocalKind::Folder => self.folder(path, refs, landed),
                }
            }
            LibrarySource::Cloud { connection, key } => self.cloud(connection, key, refs, landed),
        }
    }

    /// A Postgres, Redshift or MySQL connection, ATTACHed live.
    fn live_db(
        &self,
        db: &DbConnection,
        shape: Shape,
        scope: &Scope,
        landed: &mut LibraryLanded,
    ) -> Result<()> {
        let name = &self.lib.name;
        let alias = match shape {
            Shape::Bare => hidden_alias(self.lib),
            _ => name.clone(),
        };
        if !catalog_exists(self.conn, &alias)? {
            self.sign_in_checked(db)?;
            self.say(crate::i18n::t("library.connecting").replace("{name}", &db.name));
            let (secret, ssh) = self.env.db_secrets.get(&db.id).cloned().unwrap_or_default();
            let schema = scope.schema.or(scope.table.map(|_| default_schema(db)));
            crate::sql::attach_live(
                self.conn,
                db,
                secret.as_deref(),
                ssh.as_deref(),
                &alias,
                schema,
            )?;
            landed.members = Some(list_catalog(self.conn, &alias, shape)?);
        }
        if let (Shape::Bare, Some(table)) = (shape, scope.table) {
            let schema = scope.schema.unwrap_or_else(|| default_schema(db));
            create_view(
                self.conn,
                &quote_ident(name),
                &format!(
                    "{}.{}.{}",
                    quote_ident(&alias),
                    quote_ident(schema),
                    quote_ident(table)
                ),
            )?;
        }
        Ok(())
    }

    /// A DuckDB or SQLite file: ATTACHed, or, for SQLite without DuckDB's
    /// add-on, its tables fetched through Octa's own reader.
    fn file_db(
        &self,
        path: &Path,
        duck: bool,
        shape: Shape,
        scope: &Scope,
        refs: &[&LibraryRef],
        landed: &mut LibraryLanded,
    ) -> Result<()> {
        let name = &self.lib.name;
        // Narrowed to a schema or a table, the file goes under a hidden name
        // and the library's own names are views over it.
        let narrowed = scope.schema.is_some() || scope.table.is_some();
        let alias = if narrowed {
            hidden_alias(self.lib)
        } else {
            name.clone()
        };
        if !catalog_exists(self.conn, &alias)? {
            let quoted = path
                .canonicalize()
                .unwrap_or_else(|_| path.to_path_buf())
                .to_string_lossy()
                .replace('\'', "''");
            let attach = if duck {
                format!("ATTACH '{quoted}' AS {} (READ_ONLY)", quote_ident(&alias))
            } else {
                format!(
                    "ATTACH '{quoted}' AS {} (TYPE SQLITE, READ_ONLY)",
                    quote_ident(&alias)
                )
            };
            let attached = (duck
                || self
                    .conn
                    .execute_batch("INSTALL sqlite; LOAD sqlite;")
                    .is_ok())
                && self.conn.execute(&attach, []).is_ok();
            if !attached {
                if duck {
                    self.conn
                        .execute(&attach, [])
                        .with_context(|| format!("ATTACHing {}", path.display()))?;
                } else {
                    return self.workbook(path, scope.table, refs, landed);
                }
            }
            if !narrowed {
                landed.members = Some(list_catalog(self.conn, &alias, shape)?);
            }
        }
        let schema = scope.schema.unwrap_or("main");
        match shape {
            Shape::Bare => {
                let table = scope.table.unwrap_or_default();
                create_view(
                    self.conn,
                    &quote_ident(name),
                    &format!(
                        "{}.{}.{}",
                        quote_ident(&alias),
                        quote_ident(schema),
                        quote_ident(table)
                    ),
                )?;
            }
            Shape::Two if narrowed => {
                // A schema of a DuckDB file: a catalog of views over it.
                ensure_shell(self.conn, name)?;
                let tables = list_schema(self.conn, &alias, schema)?;
                for r in refs {
                    let Some(part) = r.parts.first() else {
                        continue;
                    };
                    if let Some(t) = tables.iter().find(|t| t.eq_ignore_ascii_case(part)) {
                        create_view(
                            self.conn,
                            &format!("{}.main.{}", quote_ident(name), quote_ident(t)),
                            &format!(
                                "{}.{}.{}",
                                quote_ident(&alias),
                                quote_ident(schema),
                                quote_ident(t)
                            ),
                        )?;
                    }
                }
                landed.members = Some(
                    tables
                        .into_iter()
                        .map(|name| Member { schema: None, name })
                        .collect(),
                );
            }
            _ => {}
        }
        Ok(())
    }

    /// A file of several tables Octa reads itself (a workbook, an Access or
    /// MATLAB file, or a SQLite file without DuckDB's add-on): each named
    /// table is fetched into the cache. With `only`, the library is that one
    /// table under its own name.
    fn workbook(
        &self,
        path: &Path,
        only: Option<&str>,
        refs: &[&LibraryRef],
        landed: &mut LibraryLanded,
    ) -> Result<()> {
        let registry = FormatRegistry::new();
        let reader = registry
            .reader_for_path(path)
            .ok_or_else(|| anyhow!("no reader for {}", path.display()))?;
        let names = reader.table_names(path)?.unwrap_or_default();
        if let Some(table) = only {
            let view = quote_ident(&self.lib.name);
            return self.local_view(path, Some(table), &view, &self.lib.name, landed);
        }
        let members = sql_names(&names);
        ensure_shell(self.conn, &self.lib.name)?;
        for r in refs {
            let Some(part) = r.parts.first() else {
                continue;
            };
            let Some((sql_name, raw)) = members
                .iter()
                .find(|(m, raw)| m.eq_ignore_ascii_case(part) || raw.eq_ignore_ascii_case(part))
            else {
                continue;
            };
            let view = format!(
                "{}.main.{}",
                quote_ident(&self.lib.name),
                quote_ident(sql_name)
            );
            let shown = format!("{}.{sql_name}", self.lib.name);
            self.local_view(path, Some(raw), &view, &shown, landed)?;
        }
        landed.members = Some(
            members
                .into_iter()
                .map(|(name, _)| Member { schema: None, name })
                .collect(),
        );
        Ok(())
    }

    /// A folder: one table per readable file directly inside it, named after
    /// the file.
    fn folder(&self, dir: &Path, refs: &[&LibraryRef], landed: &mut LibraryLanded) -> Result<()> {
        let mode = self.lib.subfolders;
        let files = walk_local(dir, mode, self.stop)?;
        let plan = plan_files(&files, mode);
        for (planned, view, shown) in self.wanted(&plan, refs, landed)? {
            landed.skipped += planned.skipped;
            match &planned.source {
                Source::File(i) => {
                    self.local_view(
                        &local_path(dir, &files[*i].rel),
                        None,
                        &view,
                        &shown,
                        landed,
                    )?;
                }
                Source::Union {
                    files: idx,
                    columns,
                } => {
                    let mut parts = Vec::with_capacity(idx.len());
                    for (n, i) in idx.iter().enumerate() {
                        let path = local_path(dir, &files[*i].rel);
                        parts.push(self.union_part(&path, &shown, columns[n].clone(), landed)?);
                    }
                    let union = union_sql(self.conn, &parts)?;
                    create_view(self.conn, &view, &format!("({union})"))?;
                }
                Source::Lake { kind, folder } => {
                    // On this computer: no secret, read in the private
                    // connection like a cloud table, so the user's session
                    // never loads the add-on.
                    let at = local_path(dir, folder);
                    let location = std::path::absolute(&at)
                        .with_context(|| format!("making {} absolute", at.display()))?
                        .to_string_lossy()
                        .into_owned();
                    let exts = super::lake::extensions(*kind, None, None);
                    let read = LakeRead {
                        kind: *kind,
                        location: &location,
                        secrets: &[],
                        exts: &exts,
                        stamp: tree::lake_stamp(&files, folder, *kind),
                        view: &view,
                        shown: &shown,
                    };
                    self.lake_table(read, landed)?;
                }
            }
        }
        landed.members = Some(tree::members(&plan));
        Ok(())
    }

    /// The planned tables `refs` name, each with the view it becomes and the
    /// name a query writes, the catalog and schemas made ready for them.
    /// A name the query writes for a Delta, Iceberg or Lance table this
    /// choice leaves out is counted in `landed`, so the note says why it is
    /// not there.
    fn wanted<'p>(
        &self,
        plan: &'p Plan,
        refs: &[&LibraryRef],
        landed: &mut LibraryLanded,
    ) -> Result<Vec<(&'p Planned, String, String)>> {
        if let Some(kind) = plan.refused {
            bail!(crate::i18n::t("library.lake_needs_one_table").replace("{format}", kind.name()));
        }
        let name = &self.lib.name;
        let mut out = Vec::new();
        if self.lib.subfolders == Subfolders::OneTable {
            if let Some(t) = plan.tables.first() {
                out.push((t, quote_ident(name), name.clone()));
            }
            return Ok(out);
        }
        ensure_shell(self.conn, name)?;
        for r in refs {
            let found = match r.parts.as_slice() {
                [schema, table] => plan
                    .tables
                    .iter()
                    .find(|t| {
                        t.schema
                            .as_deref()
                            .unwrap_or("main")
                            .eq_ignore_ascii_case(schema)
                            && t.name.eq_ignore_ascii_case(table)
                    })
                    // `lib.table.column`: a table at the top, then a column.
                    .or_else(|| {
                        plan.tables
                            .iter()
                            .find(|t| t.schema.is_none() && t.name.eq_ignore_ascii_case(schema))
                    }),
                [table] => plan
                    .tables
                    .iter()
                    .find(|t| t.schema.is_none() && t.name.eq_ignore_ascii_case(table)),
                _ => None,
            };
            let Some(t) = found else {
                let named = r.parts.last().map(String::as_str).unwrap_or_default();
                if plan
                    .lakes_left_out
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(named))
                {
                    landed.lakes_left_out += 1;
                }
                continue;
            };
            if out
                .iter()
                .any(|(o, _, _): &(&Planned, String, String)| std::ptr::eq(*o, t))
            {
                continue;
            }
            let schema = t.schema.as_deref().unwrap_or("main");
            if t.schema.is_some() {
                self.conn.execute_batch(&format!(
                    "CREATE SCHEMA IF NOT EXISTS {}.{}",
                    quote_ident(name),
                    quote_ident(schema)
                ))?;
            }
            let view = match &t.schema {
                Some(s) => format!(
                    "{}.{}.{}",
                    quote_ident(name),
                    quote_ident(s),
                    quote_ident(&t.name)
                ),
                None => format!("{}.main.{}", quote_ident(name), quote_ident(&t.name)),
            };
            let shown = match &t.schema {
                Some(s) => format!("{name}.{s}.{}", t.name),
                None => format!("{name}.{}", t.name),
            };
            out.push((t, view, shown));
        }
        Ok(out)
    }

    /// Fetch a lake table through a private DuckDB holding its secrets,
    /// exactly as a database table is fetched: what can run there runs
    /// there, the rest is copied (narrowed to what the query needs) and read
    /// through the view.
    fn lake_table(&self, read: LakeRead<'_>, landed: &mut LibraryLanded) -> Result<()> {
        let LakeRead {
            kind,
            location,
            secrets,
            exts,
            stamp,
            view,
            shown,
        } = read;
        self.say(crate::i18n::t("library.connecting").replace("{name}", shown));
        let mut c: Box<dyn DbConnector> = Box::new(super::lake::LakeConnector::open(
            kind, location, secrets, exts,
        )?);
        let written: Vec<String> = shown.split('.').map(str::to_string).collect();
        let qualified = "main.lake";
        let spot = Spot {
            catalog: None,
            schema: "main",
            table: "lake",
            qualified,
            written: &written,
            shown,
        };
        if self.push_units(c.as_mut(), &spot)? {
            landed.pushed.push(shown.to_string());
            let still_read = self
                .tree
                .is_none_or(|t| super::pushdown::need(&t.borrow(), &written).reads);
            if !still_read {
                return Ok(());
            }
        }
        let key = CopyKey {
            library_id: self.lib.id.clone(),
            member: format!("lake\u{1f}{location}"),
        };
        let schema = Some("main".to_string());
        let (request, select) =
            self.narrowed(c.as_mut(), None, &schema, "lake", qualified, &written);
        let fetch = Fetch {
            key: &key,
            stamp: &stamp,
            shown,
            catalog: None,
            schema: "main",
            table: "lake",
        };
        let narrowed = request != Request::default();
        let copy = match self.fetch_db_copy(c.as_mut(), &fetch, request, &select, landed) {
            Ok(copy) => copy,
            Err(_) if narrowed && !self.stop.load(Ordering::Relaxed) => {
                let plain = format!("SELECT * FROM {qualified}");
                self.fetch_db_copy(c.as_mut(), &fetch, Request::default(), &plain, landed)?
            }
            Err(e) => return Err(e),
        };
        create_view(self.conn, view, &read_parquet(&copy.file.path))?;
        landed.held.push((view.to_string(), copy));
        Ok(())
    }

    /// One file of a table read from several, as the union reads it: a
    /// Parquet file as it is, a CSV or JSON file (also `.gz` / `.zst`) by
    /// DuckDB with Octa's exact types, anything else as a cached Parquet copy.
    fn union_part(
        &self,
        path: &Path,
        shown: &str,
        columns: Vec<(String, String)>,
        landed: &mut LibraryLanded,
    ) -> Result<UnionPart> {
        let lit = path.to_string_lossy().replace('\'', "''");
        let read = match scannable(path) {
            Some(ScanKind::Parquet) => {
                landed.scanned.push(path.to_path_buf());
                UnionRead::Parquet(lit)
            }
            Some(kind) => {
                let at = self.scanned_or_utf8_copy(path, shown, landed)?;
                UnionRead::Expr(no_hive(&kind.exact_scan_expr(self.conn, &at)?.0))
            }
            None => {
                let copy = self.local_copy(path, None, shown, landed)?;
                let lit = copy.file.path.to_string_lossy().replace('\'', "''");
                landed.held.push((shown.to_string(), copy));
                UnionRead::Parquet(lit)
            }
        };
        Ok(UnionPart { read, columns })
    }

    /// `view` over a local file: the file itself when DuckDB scans it, else
    /// a cached copy read through Octa's reader (`table` picks a table
    /// inside the file). `shown` is the name a query writes, for the notes.
    fn local_view(
        &self,
        path: &Path,
        table: Option<&str>,
        view: &str,
        shown: &str,
        landed: &mut LibraryLanded,
    ) -> Result<()> {
        if table.is_none()
            && let Some(kind) = scannable(path)
        {
            let at = self.scanned_or_utf8_copy(path, view, landed)?;
            return create_view(self.conn, view, &kind.exact_scan_expr(self.conn, &at)?.0);
        }
        let copy = self.local_copy(path, table, shown, landed)?;
        create_view(self.conn, view, &read_parquet(&copy.file.path))?;
        landed.held.push((view.to_string(), copy));
        Ok(())
    }

    /// The file DuckDB scans for the local CSV or JSON file `path`: the file
    /// itself, noted in `landed.scanned`, or, when it is in another character
    /// set, a cached UTF-8 copy held under `held_as` (DuckDB scans UTF-8
    /// only), reused while the file is unchanged.
    fn scanned_or_utf8_copy(
        &self,
        path: &Path,
        held_as: &str,
        landed: &mut LibraryLanded,
    ) -> Result<PathBuf> {
        let Some(enc) = crate::formats::large::scan_charset(path)? else {
            landed.scanned.push(path.to_path_buf());
            return Ok(path.to_path_buf());
        };
        let want = Want {
            key: CopyKey {
                library_id: self.lib.id.clone(),
                member: format!("{}\u{1f}utf-8", path.display()),
            },
            request: Request::default(),
            stamp: file_stamp(path),
            ext: kept_ext(&path.file_name().unwrap_or_default().to_string_lossy()),
            shown: held_as.to_string(),
        };
        let copy = self.cached(want, landed, |out| {
            crate::data::encoding::transcode_to_utf8(path, out, enc)
                .with_context(|| format!("transcoding {} from {}", path.display(), enc.name()))?;
            Ok(false)
        })?;
        let at = copy.file.path.clone();
        landed.held.push((held_as.to_string(), copy));
        Ok(at)
    }

    /// A cached Parquet copy of a local file read through Octa's reader
    /// (`table` picks a table inside it), reused while the file is unchanged.
    fn local_copy(
        &self,
        path: &Path,
        table: Option<&str>,
        shown: &str,
        landed: &mut LibraryLanded,
    ) -> Result<CachedCopy> {
        let want = Want {
            key: CopyKey {
                library_id: self.lib.id.clone(),
                member: format!("{}\u{1f}{}", path.display(), table.unwrap_or_default()),
            },
            request: Request::default(),
            stamp: file_stamp(path),
            ext: "parquet".into(),
            shown: shown.to_string(),
        };
        let parquet = self.env.parquet.clone();
        self.cached(want, landed, |out| {
            let t = crate::formats::read_table_unpacked(
                path,
                table,
                crate::formats::compression::max_decompressed(),
            )?;
            crate::formats::parquet_reader::write_parquet_with(out, &t, &parquet)?;
            Ok(false)
        })
    }

    /// A table of an engine DuckDB cannot attach, fetched into the cache.
    fn fetched_db(
        &self,
        db: &DbConnection,
        shape: Shape,
        scope: &Scope,
        refs: &[&LibraryRef],
        landed: &mut LibraryLanded,
    ) -> Result<()> {
        self.sign_in_checked(db)?;
        let mut connector: Option<Box<dyn DbConnector>> = None;
        let name = &self.lib.name;
        // (view as SQL, view as shown, server schema, server table)
        let mut wanted: Vec<(String, String, Option<String>, String)> = Vec::new();
        match shape {
            Shape::Bare => {
                let table = scope.table.unwrap_or_default().to_string();
                wanted.push((
                    quote_ident(name),
                    name.clone(),
                    scope.schema.map(str::to_string),
                    table,
                ));
            }
            Shape::Two => {
                let c = self.connected(db, &mut connector)?;
                let schema = scope.schema.map(str::to_string).unwrap_or_default();
                let tables = c.list_tables(scope.catalog, &schema)?;
                ensure_shell(self.conn, name)?;
                for r in refs {
                    let Some(part) = r.parts.first() else {
                        continue;
                    };
                    if let Some(t) = pick(&tables, part) {
                        wanted.push((
                            format!("{}.main.{}", quote_ident(name), quote_ident(&t)),
                            format!("{name}.{t}"),
                            Some(schema.clone()),
                            t,
                        ));
                    }
                }
                landed.members = Some(
                    tables
                        .into_iter()
                        .map(|name| Member { schema: None, name })
                        .collect(),
                );
            }
            Shape::Three => {
                let c = self.connected(db, &mut connector)?;
                let schemas = c.list_schemas(scope.catalog)?;
                ensure_shell(self.conn, name)?;
                let mut listed: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for r in refs {
                    // `lib.table` alone has no schema to look in.
                    let [schema_part, table_part] = r.parts.as_slice() else {
                        continue;
                    };
                    let Some(schema) = pick(&schemas, schema_part) else {
                        continue;
                    };
                    if !listed.contains_key(&schema) {
                        listed.insert(schema.clone(), c.list_tables(scope.catalog, &schema)?);
                    }
                    let Some(t) = pick(&listed[&schema], table_part) else {
                        continue;
                    };
                    self.conn.execute_batch(&format!(
                        "CREATE SCHEMA IF NOT EXISTS {}.{}",
                        quote_ident(name),
                        quote_ident(&schema)
                    ))?;
                    wanted.push((
                        format!(
                            "{}.{}.{}",
                            quote_ident(name),
                            quote_ident(&schema),
                            quote_ident(&t)
                        ),
                        format!("{name}.{schema}.{t}"),
                        Some(schema.clone()),
                        t,
                    ));
                }
                landed.members = Some(
                    listed
                        .into_iter()
                        .flat_map(|(schema, tables)| {
                            tables.into_iter().map(move |name| Member {
                                schema: Some(schema.clone()),
                                name,
                            })
                        })
                        .collect(),
                );
            }
        }
        for (view, shown, schema, table) in wanted {
            if self.stop.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            let c = self.connected(db, &mut connector)?;
            let engine = c.engine();
            let q = |s: &str| engine.quote_ident(s);
            let qualified = match (scope.catalog, schema.as_deref()) {
                (Some(cat), Some(s)) if !s.is_empty() => {
                    format!("{}.{}.{}", q(cat), q(s), q(&table))
                }
                (None, Some(s)) if !s.is_empty() => format!("{}.{}", q(s), q(&table)),
                _ => q(&table),
            };
            let written = match shape {
                Shape::Bare => vec![name.clone()],
                Shape::Two => vec![name.clone(), table.clone()],
                Shape::Three => vec![
                    name.clone(),
                    schema.clone().unwrap_or_default(),
                    table.clone(),
                ],
            };
            let spot = Spot {
                catalog: scope.catalog,
                schema: schema.as_deref().unwrap_or_default(),
                table: &table,
                qualified: &qualified,
                written: &written,
                shown: &shown,
            };
            let pushed = self.push_units(c.as_mut(), &spot)?;
            if pushed {
                landed.pushed.push(shown.clone());
                // Every SELECT that read it ran on the server: no copy.
                let still_read = self
                    .tree
                    .is_none_or(|t| super::pushdown::need(&t.borrow(), &written).reads);
                if !still_read {
                    continue;
                }
            }
            let key = CopyKey {
                library_id: self.lib.id.clone(),
                member: format!("{}\u{1f}{table}", schema.clone().unwrap_or_default()),
            };
            // The stamp is read before the rows, so a change in between makes
            // the next query fetch again rather than miss it.
            let stamp = c.table_stamp(scope.catalog, schema.as_deref().unwrap_or_default(), &table);
            let (request, select) = self.narrowed(
                c.as_mut(),
                scope.catalog,
                &schema,
                &table,
                &qualified,
                &written,
            );
            let fetch = Fetch {
                key: &key,
                stamp: &stamp,
                shown: &shown,
                catalog: scope.catalog,
                schema: schema.as_deref().unwrap_or_default(),
                table: &table,
            };
            let narrowed = request != Request::default();
            let copy = match self.fetch_db_copy(c.as_mut(), &fetch, request, &select, landed) {
                Ok(copy) => copy,
                // A server that cannot take what was sent along gets the
                // plain read: slower, the same answer.
                Err(_) if narrowed && !self.stop.load(Ordering::Relaxed) => {
                    let plain = format!("SELECT * FROM {qualified}");
                    self.fetch_db_copy(c.as_mut(), &fetch, Request::default(), &plain, landed)?
                }
                Err(e) => return Err(e),
            };
            create_view(self.conn, &view, &read_parquet(&copy.file.path))?;
            landed.held.push((view, copy));
        }
        Ok(())
    }

    /// A cloud object, or the objects directly in a cloud folder, fetched
    /// into the cache by their ETag.
    fn cloud(
        &self,
        connection: &str,
        key: &str,
        refs: &[&LibraryRef],
        landed: &mut LibraryLanded,
    ) -> Result<()> {
        let conn = self
            .env
            .cloud_conn(connection)
            .ok_or_else(|| anyhow!(crate::i18n::t("library.connection_gone")))?;
        let creds = self
            .env
            .cloud_creds
            .get(connection)
            .cloned()
            .unwrap_or(crate::cloud::ProviderCreds::Ambient);
        let (bound, key) = crate::cloud::bind_bucket(conn, key);
        self.say(crate::i18n::t("library.connecting").replace("{name}", &conn.name));
        let provider = crate::cloud::build_provider(&bound, &creds)?;
        let folder = key.is_empty() || key.ends_with('/');
        let parent = if folder {
            key.clone()
        } else {
            match key.rfind('/') {
                Some(i) => key[..=i].to_string(),
                None => String::new(),
            }
        };
        // An object in the cache, downloaded as it is when DuckDB scans it,
        // else read through Octa's reader into Parquet.
        let copy_of = |entry: &crate::cloud::ObjectEntry,
                       shown: &str,
                       landed: &mut LibraryLanded|
         -> Result<CachedCopy> {
            let ext = kept_ext(&entry.name);
            let scan = scannable(Path::new(&entry.name));
            let want = Want {
                key: CopyKey {
                    library_id: self.lib.id.clone(),
                    member: entry.key.clone(),
                },
                request: Request::default(),
                stamp: entry_stamp(entry),
                ext: if scan.is_some() {
                    ext
                } else {
                    "parquet".into()
                },
                shown: shown.to_string(),
            };
            let object_key = entry.key.clone();
            let name = entry.name.clone();
            let parquet = self.env.parquet.clone();
            let provider = &provider;
            self.cached(want, landed, |out| {
                if scan.is_some() {
                    download(provider.as_ref(), &object_key, out)?;
                } else {
                    // Octa's reader goes by the extension, so the download
                    // keeps the object's name.
                    let tmp = tempfile::tempdir()?;
                    let local = tmp.path().join(&name);
                    download(provider.as_ref(), &object_key, &local)?;
                    let t = crate::formats::read_table_unpacked(
                        &local,
                        None,
                        crate::formats::compression::max_decompressed(),
                    )?;
                    crate::formats::parquet_reader::write_parquet_with(out, &t, &parquet)?;
                }
                Ok(false)
            })
        };
        let fetch = |entry: &crate::cloud::ObjectEntry,
                     view: &str,
                     shown: &str,
                     landed: &mut LibraryLanded|
         -> Result<()> {
            let copy = copy_of(entry, shown, landed)?;
            let source = match scannable(&copy.file.path) {
                Some(ScanKind::Parquet) => read_parquet(&copy.file.path),
                Some(kind) => {
                    let at = self.scanned_or_utf8_copy(&copy.file.path, view, landed)?;
                    kind.exact_scan_expr(self.conn, &at)?.0
                }
                None => read_parquet(&copy.file.path),
            };
            create_view(self.conn, view, &source)?;
            landed.held.push((view.to_string(), copy));
            Ok(())
        };
        let bucket = Bucket {
            conn: &bound,
            creds: &creds,
            hmac: self.env.cloud_hmac.get(connection),
        };
        if !folder {
            let registry = FormatRegistry::new();
            let objects: Vec<crate::cloud::ObjectEntry> = provider
                .list(&parent)?
                .into_iter()
                .filter(|e| is_member_object(&registry, e))
                .collect();
            let entry = objects
                .iter()
                .find(|e| e.key == key)
                .ok_or_else(|| anyhow!(crate::i18n::t("library.object_gone")))?;
            let (view, shown) = (quote_ident(&self.lib.name), self.lib.name.clone());
            if self.read_in_bucket(
                &bucket,
                &[(entry, [].as_slice())],
                None,
                &view,
                &shown,
                landed,
            )? {
                return Ok(());
            }
            return fetch(entry, &view, &shown, landed);
        }
        let mode = self.lib.subfolders;
        let (listed, files) = cloud_tree(
            provider.as_ref(),
            &parent,
            mode,
            self.stop,
            self.env.list_cap,
        )?;
        let plan = plan_files(&files, mode);
        for (planned, view, shown) in self.wanted(&plan, refs, landed)? {
            if self.stop.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            landed.skipped += planned.skipped;
            match &planned.source {
                Source::File(i) => {
                    let one = [(&listed[*i], [].as_slice())];
                    if !self.read_in_bucket(&bucket, &one, None, &view, &shown, landed)? {
                        fetch(&listed[*i], &view, &shown, landed)?;
                    }
                }
                Source::Union {
                    files: idx,
                    columns,
                } => {
                    let all: Vec<(&crate::cloud::ObjectEntry, &[Literal])> = idx
                        .iter()
                        .zip(columns)
                        .map(|(i, c)| (&listed[*i], c.as_slice()))
                        .collect();
                    if self.read_in_bucket(&bucket, &all, Some(&parent), &view, &shown, landed)? {
                        continue;
                    }
                    let mut parts = Vec::with_capacity(idx.len());
                    for (n, i) in idx.iter().enumerate() {
                        let copy = copy_of(&listed[*i], &shown, landed)?;
                        let path = copy.file.path.clone();
                        landed.held.push((shown.clone(), copy));
                        parts.push(self.union_part(&path, &shown, columns[n].clone(), landed)?);
                    }
                    let union = union_sql(self.conn, &parts)?;
                    create_view(self.conn, &view, &format!("({union})"))?;
                }
                Source::Lake { kind, folder } => {
                    let location =
                        super::lake::lake_url(*kind, &bound, &format!("{parent}{folder}"))?;
                    let hmac = self.env.cloud_hmac.get(connection);
                    let secrets = super::lake::secret_sql(*kind, &bound, &creds, hmac, &location)?;
                    let exts = super::lake::extensions(*kind, Some(&bound), Some(&creds));
                    let read = LakeRead {
                        kind: *kind,
                        location: &location,
                        secrets: &secrets,
                        exts: &exts,
                        stamp: tree::lake_stamp(&files, folder, *kind),
                        view: &view,
                        shown: &shown,
                    };
                    self.lake_table(read, landed)?;
                }
            }
        }
        landed.members = Some(tree::members(&plan));
        Ok(())
    }

    /// Read `files` (one object, or with `union_below` several as one table)
    /// in the bucket, only the part the query needs, and make `view` over the
    /// copy. `false` when they are to be downloaded instead: too small, all
    /// of it needed, already here, a store DuckDB cannot reach, or the read
    /// failed (DuckDB's add-on could not be installed, say).
    fn read_in_bucket(
        &self,
        bucket: &Bucket<'_>,
        files: &[(&crate::cloud::ObjectEntry, &[Literal])],
        union_below: Option<&str>,
        view: &str,
        shown: &str,
        landed: &mut LibraryLanded,
    ) -> Result<bool> {
        let Some(tree) = self.tree else {
            return Ok(false);
        };
        let written: Vec<String> = shown.split('.').map(str::to_string).collect();
        let need = super::pushdown::need(&tree.borrow(), &written);
        let entries: Vec<&crate::cloud::ObjectEntry> = files.iter().map(|(e, _)| *e).collect();
        if !super::direct::wants_part(&need)
            || !super::direct::large_parquet(&entries, self.env.direct_from)
            || entries.iter().all(|e| self.has_whole(e))
        {
            return Ok(false);
        }
        // The storage side is the same as for a Delta table: DuckDB's own
        // Parquet reader over httpfs or azure.
        let url = |key: &str| super::lake::lake_url(tree::Lake::Delta, bucket.conn, key);
        let Ok(scope) = url(union_below.unwrap_or(&entries[0].key)) else {
            return Ok(false);
        };
        let Ok(secrets) = super::lake::secret_sql(
            tree::Lake::Delta,
            bucket.conn,
            bucket.creds,
            bucket.hmac,
            &scope,
        ) else {
            return Ok(false);
        };
        self.say(crate::i18n::t("library.connecting").replace("{name}", shown));
        let mut read = || -> Result<Option<CachedCopy>> {
            let mut parts = Vec::with_capacity(files.len());
            for (e, columns) in files {
                parts.push(UnionPart {
                    read: UnionRead::Parquet(url(&e.key)?.replace('\'', "''")),
                    columns: columns.to_vec(),
                });
            }
            let mut c = super::lake::LakeConnector::open_parquet(
                &secrets,
                &super::lake::storage_extensions(bucket.conn, Some(bucket.creds)),
                |conn| Ok(format!("({})", union_sql(conn, &parts)?)),
            )?;
            let all = c.columns()?;
            let schema = Some("main".to_string());
            let (request, select) =
                self.narrowed(&mut c, None, &schema, "lake", "main.lake", &written);
            let Some((request, select)) = super::direct::request_for(request, select, &need, &all)
            else {
                return Ok(None);
            };
            if super::direct::first_rows_only(&request) {
                c.one_block_at_a_time()?;
            }
            let member = match union_below {
                Some(_) => format!("parts\u{1f}{shown}\u{1f}{scope}"),
                // The key a download has, so either serves the other.
                None => entries[0].key.clone(),
            };
            let stamp = match union_below {
                Some(_) => super::direct::stamp_of(
                    entries.iter().map(|e| (e.key.as_str(), entry_stamp(e))),
                ),
                None => entry_stamp(entries[0]),
            };
            let want = Want {
                key: CopyKey {
                    library_id: self.lib.id.clone(),
                    member,
                },
                request,
                stamp,
                ext: "parquet".into(),
                shown: shown.to_string(),
            };
            // No row cap: a downloaded file has none either.
            let copy = self.cached(want, landed, |out| {
                c.copy_to(&select, out, self.stop)?;
                Ok(false)
            })?;
            Ok(Some(copy))
        };
        let copy = match read() {
            Ok(Some(copy)) => copy,
            Ok(None) => return Ok(false),
            Err(_) if self.stop.load(Ordering::Relaxed) => bail!("stopped"),
            Err(e) => {
                tracing::debug!("library: not read in the bucket, downloading instead: {e:#}");
                return Ok(false);
            }
        };
        create_view(self.conn, view, &read_parquet(&copy.file.path))?;
        landed.held.push((view.to_string(), copy));
        Ok(true)
    }

    /// Whether the cache holds all of `entry` as it is now.
    fn has_whole(&self, entry: &crate::cloud::ObjectEntry) -> bool {
        let key = CopyKey {
            library_id: self.lib.id.clone(),
            member: entry.key.clone(),
        };
        LibraryCache::global()
            .covering(&key, &Request::default())
            .is_some_and(|copy| {
                !should_refetch(
                    copy.stamp.as_deref(),
                    entry_stamp(entry).as_deref(),
                    copy.fetched_at,
                    now_unix(),
                    self.env.reuse_minutes,
                )
            })
    }

    /// The copy `want` describes: reused when one covers it and its source
    /// has not changed, else written by `fetch` (which says whether the row
    /// cap cut it). One fetch of a table at a time across the run.
    fn cached(
        &self,
        want: Want,
        landed: &mut LibraryLanded,
        fetch: impl FnOnce(&Path) -> Result<bool>,
    ) -> Result<CachedCopy> {
        let Want {
            key,
            request,
            stamp,
            ext,
            shown,
        } = want;
        let (key, request, shown) = (&key, &request, shown.as_str());
        let cache = LibraryCache::global();
        let lock = cache.fetch_lock(key);
        let _one_at_a_time = lock.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(copy) = cache.covering(key, request)
            && !should_refetch(
                copy.stamp.as_deref(),
                stamp.as_deref(),
                copy.fetched_at,
                now_unix(),
                self.env.reuse_minutes,
            )
        {
            if copy.cut {
                landed
                    .cut
                    .push((shown.to_string(), self.env.cap_for(self.lib)));
            }
            return Ok(copy);
        }
        self.say(
            crate::i18n::t("library.fetching")
                .replace("{table}", shown)
                .replace("{rows}", "0"),
        );
        let path = cache.new_path(key, &ext)?;
        let cut = match fetch(&path) {
            Ok(cut) => cut,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        let (copy, kept) = cache.insert(key.clone(), request.clone(), cut, stamp, path);
        if cut {
            landed
                .cut
                .push((shown.to_string(), self.env.cap_for(self.lib)));
        }
        if !kept {
            landed.not_kept.push(shown.to_string());
        }
        Ok(copy)
    }

    /// `slot`'s connector, connecting the first time it is asked for.
    fn connected<'c>(
        &self,
        db: &DbConnection,
        slot: &'c mut Option<Box<dyn DbConnector>>,
    ) -> Result<&'c mut Box<dyn DbConnector>> {
        if slot.is_none() {
            self.say(crate::i18n::t("library.connecting").replace("{name}", &db.name));
            let (secret, ssh) = self.env.db_secrets.get(&db.id).cloned().unwrap_or_default();
            *slot = Some(match &self.env.connect {
                Some(connect) => connect(db)?,
                None => crate::db::connect(db, secret.as_deref(), ssh.as_deref())?,
            });
        }
        slot.as_mut().ok_or_else(|| anyhow!("not connected"))
    }

    /// A connection that can only be reached after a browser sign-in is
    /// refused here, before anything connects: a query never opens a
    /// browser. Without a GUI the error names the command to run.
    fn sign_in_checked(&self, db: &DbConnection) -> Result<()> {
        if !crate::db::auth::browser_signin_offered(db) {
            return Ok(());
        }
        let (secret, _) = self.env.db_secrets.get(&db.id).cloned().unwrap_or_default();
        let cached = crate::db::auth::cached_browser_token(&db.id);
        match crate::db::auth::resolve_password_with_cache(
            db,
            secret.as_deref(),
            cached.as_ref(),
            self.env.gui,
        )? {
            crate::db::auth::PasswordResolution::NeedsBrowserSignin => {
                Err(anyhow::Error::new(SignInFirst(db.id.clone())))
            }
            crate::db::auth::PasswordResolution::Ready(_) => Ok(()),
        }
    }
}

/// One database table a query names: where it is, its name in the server's
/// SQL, and how the query writes and shows it.
#[derive(Clone, Copy)]
struct Spot<'s> {
    catalog: Option<&'s str>,
    schema: &'s str,
    table: &'s str,
    qualified: &'s str,
    written: &'s [String],
    shown: &'s str,
}

/// The parts of one database table's fetch that do not change between a
/// narrowed try and the plain one after it.
struct Fetch<'f> {
    key: &'f CopyKey,
    stamp: &'f Option<String>,
    shown: &'f str,
    catalog: Option<&'f str>,
    schema: &'f str,
    table: &'f str,
}

impl Ctx<'_> {
    /// Run on the server every SELECT of the query that only groups and
    /// counts this table, and rewrite each in the tree to read the answer.
    /// A SELECT that cannot go, or whose server query fails or reaches the
    /// row cap, stays as it is and reads the fetched copy. Whether any went.
    fn push_units(&self, c: &mut dyn DbConnector, at: &Spot<'_>) -> Result<bool> {
        let Spot {
            catalog,
            schema,
            table,
            qualified,
            written,
            shown,
        } = *at;
        let (Some(tree), Some(push)) = (self.tree, self.push) else {
            return Ok(false);
        };
        // MongoDB has no SQL and CQL groups only on key columns.
        if !c.engine().pushes_down() {
            return Ok(false);
        }
        let target: Vec<String> = written.iter().map(|p| p.to_ascii_lowercase()).collect();
        if !aggregate::any_candidate(&tree.borrow(), &target) {
            return Ok(false);
        }
        let Ok(listing) =
            crate::db::relationships::scan_typed(c, catalog, &[schema.to_string()], Some(table))
        else {
            return Ok(false);
        };
        let tables: Vec<String> = listing.iter().map(|((_, t, _), _)| t.clone()).collect();
        let Some(real) = crate::db::relationships::server_name(&tables, table) else {
            return Ok(false);
        };
        let columns: Vec<aggregate::Column> = listing
            .iter()
            .filter(|((_, t, _), _)| t == real)
            .map(|((_, _, name), ty)| aggregate::Column {
                name: name.clone(),
                class: aggregate::class_of(ty),
            })
            .collect();
        let units = aggregate::units(
            &tree.borrow(),
            &target,
            c.engine(),
            qualified,
            &columns,
            &push.scalars,
            &push.defaults,
        );
        let mut any = false;
        for unit in units {
            if self.stop.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            let name = pushed_table_name();
            let Some(node) = unit.rewritten(self.conn, &tree.borrow(), &name) else {
                continue;
            };
            self.say(crate::i18n::t("library.grouping").replace("{table}", shown));
            let Ok(answer) = c.query(&unit.sql) else {
                continue;
            };
            if answer.col_count() != unit.width()
                || answer.row_count() >= crate::formats::initial_load_rows()
            {
                continue;
            }
            let columns: Vec<crate::data::ColumnInfo> = answer
                .columns
                .iter()
                .zip(unit.local_names())
                .map(|(c, name)| crate::data::ColumnInfo {
                    name,
                    data_type: c.data_type.clone(),
                })
                .collect();
            let by_moment = crate::sql::by_moment();
            let made = crate::sql::engine::create_table_for(self.conn, &name, &columns, by_moment)
                .and_then(|()| {
                    crate::sql::engine::append_rows(self.conn, &name, &answer, &columns, by_moment)
                });
            if made.is_err() {
                drop_pushed(self.conn, std::slice::from_ref(&name));
                continue;
            }
            match tree.borrow_mut().value_mut().pointer_mut(&unit.pointer) {
                Some(at) => *at = node,
                None => {
                    drop_pushed(self.conn, std::slice::from_ref(&name));
                    continue;
                }
            }
            push.tables.borrow_mut().push(name);
            any = true;
        }
        Ok(any)
    }

    /// What to ask the server for: only the columns the query mentions and
    /// the conditions it puts on this table alone, in the server's spelling
    /// (one catalog read), plus a limit for a plain read. Anything that does
    /// not map onto the table's real columns is left out, so the request is
    /// never narrower than the query.
    fn narrowed(
        &self,
        c: &mut dyn DbConnector,
        catalog: Option<&str>,
        schema: &Option<String>,
        table: &str,
        qualified: &str,
        written: &[String],
    ) -> (Request, String) {
        let engine = c.engine();
        let plain = || (Request::default(), format!("SELECT * FROM {qualified}"));
        // MongoDB reads only Octa's plain SELECT, and CQL filters only on
        // key columns, so both fetch the whole table and DuckDB narrows it.
        if !engine.pushes_down() {
            return plain();
        }
        let Some(need) = self
            .tree
            .map(|t| super::pushdown::need(&t.borrow(), written))
        else {
            return plain();
        };
        if need.columns.is_none() && need.conditions.is_empty() && need.limit.is_none() {
            return plain();
        }
        let server: Vec<String> = match crate::db::export::catalog_columns(
            c,
            catalog,
            schema.as_deref().unwrap_or_default(),
            table,
        ) {
            Ok(cols) if !cols.is_empty() => cols.into_iter().map(|c| c.name).collect(),
            _ => return plain(),
        };
        let spelled = |name: &str| {
            server
                .iter()
                .find(|s| s.eq_ignore_ascii_case(name))
                .cloned()
        };
        let columns: Option<BTreeSet<String>> = need.columns.as_ref().map(|names| {
            let mut picked: BTreeSet<String> = names.iter().filter_map(|n| spelled(n)).collect();
            // `count(*)` names no column; one is enough to count rows.
            if picked.is_empty() {
                picked.insert(server[0].clone());
            }
            picked
        });
        let conditions: BTreeSet<String> = need
            .conditions
            .iter()
            .filter_map(|cond| Some(cond.sql(engine, &spelled(cond.column())?)))
            .collect();
        // A limit is only right when every condition went along.
        let limit = need
            .limit
            .filter(|_| conditions.len() == need.conditions.len());
        let cols: Option<Vec<String>> = columns.as_ref().map(|c| c.iter().cloned().collect());
        let conds: Vec<String> = conditions.iter().cloned().collect();
        let select = super::pushdown::select_sql(engine, qualified, cols.as_deref(), &conds, limit);
        (
            Request {
                columns,
                conditions,
                limit,
            },
            select,
        )
    }

    /// Fetch one database table into the cache, or reuse a copy that covers
    /// `request`.
    fn fetch_db_copy(
        &self,
        c: &mut dyn DbConnector,
        f: &Fetch<'_>,
        request: Request,
        select: &str,
        landed: &mut LibraryLanded,
    ) -> Result<CachedCopy> {
        let want = Want {
            key: f.key.clone(),
            request,
            stamp: f.stamp.clone(),
            ext: "parquet".into(),
            shown: f.shown.to_string(),
        };
        let cap = self.env.cap_for(self.lib);
        let parquet = crate::formats::write_options::WriteOptions {
            parquet: self.env.parquet.clone(),
            ..Default::default()
        };
        let stop = self.stop;
        let progress = self.progress;
        self.cached(want, landed, |out| {
            let job = crate::db::export::SelectExport {
                select,
                path: out,
                format: crate::db::export::ExportFormat::Parquet,
                options: &parquet,
                max_rows: cap,
            };
            let say = |rows: usize| {
                if let Ok(mut p) = progress.lock() {
                    *p = crate::i18n::t("library.fetching")
                        .replace("{table}", f.shown)
                        .replace("{rows}", &rows.to_string());
                }
            };
            let done = crate::db::export::export_select(c, &job, stop, &say, &mut |c| {
                crate::db::export::catalog_columns(c, f.catalog, f.schema, f.table)
            })?;
            Ok(done.cut)
        })
    }
}

/// A copy a view needs: of which table, made with which request, the
/// source's stamp now, the file extension, and the name a query writes.
struct Want {
    key: CopyKey,
    request: Request,
    stamp: Option<String>,
    ext: String,
    shown: String,
}

struct Scope<'a> {
    catalog: Option<&'a str>,
    schema: Option<&'a str>,
    table: Option<&'a str>,
}

/// The name a single-table library's ATTACH goes under, so the library's
/// own name can be the view.
pub(crate) fn hidden_alias(lib: &Library) -> String {
    let id: String = lib
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("__octa_lib_{id}")
}

/// Where a single table lives when the library names none: `public` on
/// Postgres and Redshift, the database on MySQL, MongoDB and Cosmos DB,
/// `main` on the engines with one level of tables, Firestore's usual database.
fn default_schema(db: &DbConnection) -> &str {
    match db.engine {
        DbEngine::MySql | DbEngine::MongoDb | DbEngine::CosmosDb => db.database.as_str(),
        DbEngine::Elasticsearch | DbEngine::OpenSearch | DbEngine::DynamoDb => "main",
        DbEngine::Firestore => "(default)",
        _ => "public",
    }
}

fn catalog_exists(conn: &Connection, name: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM duckdb_databases() WHERE lower(database_name) = lower(?)",
        [name],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// A catalog of its own for a library's views.
fn ensure_shell(conn: &Connection, name: &str) -> Result<()> {
    conn.execute_batch(&format!(
        "ATTACH IF NOT EXISTS ':memory:' AS {}",
        quote_ident(name)
    ))?;
    Ok(())
}

fn create_view(conn: &Connection, target: &str, source: &str) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE OR REPLACE VIEW {target} AS SELECT * FROM {source}"
    ))
    .with_context(|| format!("making {target} readable"))
}

fn read_parquet(path: &Path) -> String {
    format!(
        "read_parquet('{}')",
        path.to_string_lossy().replace('\'', "''")
    )
}

/// The tables of an attached catalog, as a library of `shape` lists them.
fn list_catalog(conn: &Connection, catalog: &str, shape: Shape) -> Result<Vec<Member>> {
    let mut stmt = conn.prepare(
        "SELECT table_schema, table_name FROM information_schema.tables \
         WHERE table_catalog = ? AND table_schema NOT IN ('information_schema', 'pg_catalog') \
         ORDER BY 1, 2",
    )?;
    let rows = stmt.query_map([catalog], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    Ok(rows
        .flatten()
        .map(|(schema, name)| Member {
            schema: (shape == Shape::Three).then_some(schema),
            name,
        })
        .collect())
}

fn list_schema(conn: &Connection, catalog: &str, schema: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT table_name FROM information_schema.tables \
         WHERE table_catalog = ? AND table_schema = ? ORDER BY 1",
    )?;
    let rows = stmt.query_map([catalog, schema], |r| r.get::<_, String>(0))?;
    Ok(rows.flatten().collect())
}

/// The server's own spelling of `wanted` among `names`: exact first, then
/// the one that matches ignoring case.
fn pick(names: &[String], wanted: &str) -> Option<String> {
    names
        .iter()
        .find(|n| n.as_str() == wanted)
        .or_else(|| names.iter().find(|n| n.eq_ignore_ascii_case(wanted)))
        .cloned()
}

/// A folder library's tables as a query would name them, for the workspace
/// tree before any query used it. Remembered while the folder's modified
/// time stays the same (a file added or removed changes it), so a tree
/// redrawn every frame reads the folder once.
///
/// ponytail: with subfolders, a change deeper down leaves the top folder's
/// modified time alone, so the tree shows it after the next query or Test.
pub fn folder_members_cached(dir: &Path, mode: Subfolders) -> Vec<Member> {
    type Memo = HashMap<(PathBuf, Subfolders), (Option<std::time::SystemTime>, Vec<Member>)>;
    static MEMO: std::sync::OnceLock<Mutex<Memo>> = std::sync::OnceLock::new();
    let modified = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
    let memo = MEMO.get_or_init(Default::default);
    let key = (dir.to_path_buf(), mode);
    if let Ok(map) = memo.lock()
        && let Some((when, members)) = map.get(&key)
        && *when == modified
    {
        return members.clone();
    }
    let members: Vec<Member> = walk_local(dir, mode, &AtomicBool::new(false))
        .map(|files| tree::members(&plan_files(&files, mode)))
        .unwrap_or_default();
    if let Ok(mut map) = memo.lock() {
        map.insert(key, (modified, members.clone()));
    }
    members
}

/// The planner over a listing, with Octa's readers deciding what a file is.
pub(crate) fn plan_files(files: &[TreeFile], mode: Subfolders) -> Plan {
    let registry = FormatRegistry::new();
    tree::plan(
        files,
        mode,
        &|rel| registry.known_reader_unpacked(Path::new(rel)).is_some(),
        &|rel| {
            let name = rel.rsplit('/').next().unwrap_or(rel);
            crate::formats::lakehouse_reader::PartsFamily::of_file_name(name).is_some()
        },
    )
}

/// A path below `dir` from its `/`-separated relative form.
fn local_path(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|s| !s.is_empty())
        .fold(dir.to_path_buf(), |p, seg| p.join(seg))
}

/// Every file under `dir` for `mode`, stamped: with subfolders left out only
/// the top and the logs of a table format kept there (so a Delta folder is
/// still told apart). Files of a level come before its folders, names in
/// order; a folder that is a link is not followed (a loop would never end).
pub fn walk_local(dir: &Path, mode: Subfolders, stop: &AtomicBool) -> Result<Vec<TreeFile>> {
    fn walk(
        base: &Path,
        rel: &str,
        deep: bool,
        stop: &AtomicBool,
        out: &mut Vec<TreeFile>,
    ) -> Result<()> {
        if stop.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        let here = local_path(base, rel);
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for e in std::fs::read_dir(&here)
            .with_context(|| format!("reading {}", here.display()))?
            .flatten()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let link = e.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            if path.is_dir() {
                if !link {
                    dirs.push(name);
                }
            } else if path.is_file() {
                files.push(name);
            }
        }
        files.sort();
        dirs.sort();
        let join = |n: &str| {
            if rel.is_empty() {
                n.to_string()
            } else {
                format!("{rel}/{n}")
            }
        };
        for f in files {
            let child = join(&f);
            let stamp = file_stamp(&local_path(base, &child));
            out.push(TreeFile { rel: child, stamp });
        }
        for d in dirs {
            let log = ["_delta_log", "metadata", "_versions"].contains(&d.as_str());
            if deep || (rel.is_empty() && log) {
                walk(base, &join(&d), deep, stop, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", mode != Subfolders::Off, stop, &mut out)?;
    Ok(out)
}

/// A cloud connection as DuckDB is told about it.
struct Bucket<'a> {
    conn: &'a crate::cloud::CloudConnection,
    creds: &'a crate::cloud::ProviderCreds,
    hmac: Option<&'a (String, String)>,
}

/// A Delta, Iceberg or Lance table to fetch: where it is, how to reach it,
/// and the view it becomes.
struct LakeRead<'a> {
    kind: tree::Lake,
    /// An absolute path, or an address from [`super::lake::lake_url`].
    location: &'a str,
    secrets: &'a [String],
    exts: &'a [&'a str],
    stamp: Option<String>,
    view: &'a str,
    shown: &'a str,
}

/// `expr`, one of Octa's own `read_..(..)` scans, told not to make columns
/// of `key=value` folders: a union adds those itself, from the path below
/// the library, the same way for a local file and a cloud copy.
fn no_hive(expr: &str) -> String {
    match expr.strip_suffix(')') {
        Some(head) => format!("{head}, hive_partitioning = false)"),
        None => expr.to_string(),
    }
}

/// How one file of a union is read.
enum UnionRead {
    /// A Parquet file, by its path literal: files with the same extra
    /// columns are read in one scan.
    Parquet(String),
    /// Any other scan expression, read on its own.
    Expr(String),
}

/// A literal column a file of a union gets: (name, value).
type Literal = (String, String);

struct UnionPart {
    read: UnionRead,
    /// Literal columns this file gets.
    columns: Vec<Literal>,
}

/// One table of `parts`, columns matched by name. Parquet files with the
/// same extra columns share one scan; a literal column named like a real
/// one is renamed (`folder_2`), the same way in every part.
///
/// ponytail: one branch and one DESCRIBE per partition (each distinct set of
/// `key=value` folders) and per CSV or JSON file, so a folder of thousands of
/// partitions plans slowly. The upgrade is one list scan with DuckDB's
/// `hive_partitioning` for local Parquet, if that ever measures as a problem.
fn union_sql(conn: &Connection, parts: &[UnionPart]) -> Result<String> {
    let mut branches: Vec<(String, &[Literal])> = Vec::new();
    let mut grouped: Vec<(&[Literal], Vec<&str>)> = Vec::new();
    for p in parts {
        match &p.read {
            UnionRead::Parquet(lit) => match grouped.iter_mut().find(|(c, _)| *c == p.columns) {
                Some((_, lits)) => lits.push(lit),
                None => grouped.push((&p.columns, vec![lit])),
            },
            UnionRead::Expr(e) => branches.push((e.clone(), &p.columns)),
        }
    }
    for (columns, lits) in grouped {
        let list: Vec<String> = lits.iter().map(|l| format!("'{l}'")).collect();
        branches.insert(
            0,
            (
                format!(
                    "read_parquet([{}], union_by_name = true, hive_partitioning = false)",
                    list.join(", ")
                ),
                columns,
            ),
        );
    }
    if branches.is_empty() {
        bail!("no files to read");
    }
    // Every real column of every branch, so a literal never shadows one.
    let mut real: Vec<String> = Vec::new();
    for (scan, _) in &branches {
        let mut stmt = conn
            .prepare(&format!("DESCRIBE SELECT * FROM {scan}"))
            .with_context(|| format!("reading the columns of {scan}"))?;
        let names = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for n in names.flatten() {
            if !real.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                real.push(n);
            }
        }
    }
    let mut renamed: Vec<(String, String)> = Vec::new();
    let mut final_name = |key: &str| -> String {
        if let Some((_, to)) = renamed.iter().find(|(k, _)| k == key) {
            return to.clone();
        }
        let to = crate::data::unique_name(key, |n| {
            real.iter().any(|x| x.eq_ignore_ascii_case(n))
                || renamed
                    .iter()
                    .any(|(k, to)| k != key && to.eq_ignore_ascii_case(n))
        });
        renamed.push((key.to_string(), to.clone()));
        to
    };
    let selects: Vec<String> = branches
        .iter()
        .map(|(scan, columns)| {
            let extra: String = columns
                .iter()
                .map(|(k, v)| {
                    format!(
                        ", '{}' AS {}",
                        v.replace('\'', "''"),
                        quote_ident(&final_name(k))
                    )
                })
                .collect();
            format!("SELECT *{extra} FROM {scan}")
        })
        .collect();
    Ok(selects.join(" UNION ALL BY NAME "))
}

/// An object a cloud folder library maps: a file Octa can read, not a
/// sub-folder.
pub fn is_member_object(registry: &FormatRegistry, e: &crate::cloud::ObjectEntry) -> bool {
    !e.is_prefix && registry.known_reader_unpacked(Path::new(&e.name)).is_some()
}

/// The SQL names of a cloud folder's member objects, in listing order:
/// stems made plain and unique, `(sql name, stem)`.
pub fn object_names(objects: &[crate::cloud::ObjectEntry]) -> Vec<(String, String)> {
    let stems: Vec<String> = objects
        .iter()
        .map(|e| tree::stem(&e.name).to_string())
        .collect();
    sql_names(&stems)
}

/// The key a cloud library folder's recursive listing is kept under in the
/// Cloud sidebar's listing cache, beside the folder's own one-level listing.
pub fn tree_listing_key(key: &str) -> String {
    format!("{key}\u{1f}tree")
}

/// A cloud folder library's tables in `mode`, from a recursive listing of
/// `parent`: named as a query names them.
pub fn cloud_tree_members(
    entries: &[crate::cloud::ObjectEntry],
    parent: &str,
    mode: Subfolders,
) -> Vec<Member> {
    let files: Vec<TreeFile> = entries
        .iter()
        .filter(|e| !e.is_prefix && !e.key.ends_with('/'))
        .map(|e| TreeFile {
            rel: e.key.strip_prefix(parent).unwrap_or(&e.key).to_string(),
            stamp: None,
        })
        .collect();
    tree::members(&plan_files(&files, mode))
}

/// A cloud folder's tables for the workspace tree, from the Cloud sidebar's
/// listing of it: named as a query names them.
pub fn object_members(entries: &[crate::cloud::ObjectEntry]) -> Vec<Member> {
    let registry = FormatRegistry::new();
    let objects: Vec<crate::cloud::ObjectEntry> = entries
        .iter()
        .filter(|e| is_member_object(&registry, e))
        .cloned()
        .collect();
    object_names(&objects)
        .into_iter()
        .map(|(name, _)| Member { schema: None, name })
        .collect()
}

/// A DuckDB, SQLite or workbook file's tables for the workspace tree, read
/// from disk and remembered while the file's modified time stays the same.
/// A DuckDB file names each table's schema.
pub fn file_members_cached(path: &Path) -> std::result::Result<Vec<Member>, String> {
    type Memo = HashMap<PathBuf, (std::time::SystemTime, Vec<Member>)>;
    static MEMO: std::sync::OnceLock<Mutex<Memo>> = std::sync::OnceLock::new();
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let memo = MEMO.get_or_init(Default::default);
    if let Ok(map) = memo.lock()
        && let Some((when, members)) = map.get(path)
        && *when == modified
    {
        return Ok(members.clone());
    }
    let members = file_members(path).map_err(|e| format!("{e:#}"))?;
    if let Ok(mut map) = memo.lock() {
        map.insert(path.to_path_buf(), (modified, members.clone()));
    }
    Ok(members)
}

fn file_members(path: &Path) -> Result<Vec<Member>> {
    if local_kind_cached(path) == LocalKind::DuckDbFile {
        let conn = Connection::open_with_flags(
            path,
            duckdb::Config::default().access_mode(duckdb::AccessMode::ReadOnly)?,
        )?;
        let mut stmt = conn.prepare(
            "SELECT table_schema, table_name FROM information_schema.tables \
             WHERE table_catalog = current_database() ORDER BY 1, 2",
        )?;
        let members = stmt
            .query_map([], |r| {
                Ok(Member {
                    schema: Some(r.get::<_, String>(0)?),
                    name: r.get::<_, String>(1)?,
                })
            })?
            .flatten()
            .collect();
        return Ok(members);
    }
    let registry = FormatRegistry::new();
    let reader = registry
        .reader_for_path(path)
        .ok_or_else(|| anyhow!("no reader for {}", path.display()))?;
    let names = reader.table_names(path)?.unwrap_or_default();
    // A SQLite file is attached, so a query writes its tables as they are; a
    // workbook's sheets are made SQL names.
    let names: Vec<String> = if is_sqlite(path) {
        names
    } else {
        sql_names(&names).into_iter().map(|(n, _)| n).collect()
    };
    Ok(names
        .into_iter()
        .map(|name| Member { schema: None, name })
        .collect())
}

/// SQL names for file and sheet names (`Sales 2024.csv` is `sales_2024`), each
/// once, paired with the name they came from.
fn sql_names(raw: &[String]) -> Vec<(String, String)> {
    let mut taken = std::collections::HashSet::new();
    raw.iter()
        .map(|r| {
            let base = crate::sql::sanitize_sql_name(r);
            let name = crate::sql::dedupe_sql_name(&base, |n| taken.contains(n));
            taken.insert(name.clone());
            (name, r.clone())
        })
        .collect()
}

/// The formats a library reads in place. A `.txt` is text to Octa, not CSV.
fn scannable(path: &Path) -> Option<ScanKind> {
    use crate::formats::compression::{detect_codec, inner_file_name};
    // DuckDB reads one `.gz` / `.zst` layer of a CSV or JSON file itself,
    // knowing it by the name; a packed Parquet file it cannot read.
    let inner = detect_codec(path).and_then(|_| inner_file_name(path));
    let named = inner.as_deref().map_or(path, Path::new);
    let ext = named
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    (ext != "txt")
        .then(|| ScanKind::for_path(named))
        .flatten()
        .filter(|kind| inner.is_none() || *kind != ScanKind::Parquet)
}

/// Whether an object of this name is a Parquet file as DuckDB reads it.
pub(super) fn is_plain_parquet(name: &str) -> bool {
    matches!(scannable(Path::new(name)), Some(ScanKind::Parquet))
}

/// The extension a downloaded copy keeps, so DuckDB and Octa still know what
/// it holds: `csv` for `a.csv`, `csv.gz` for `a.csv.gz`.
fn kept_ext(name: &str) -> String {
    use crate::formats::compression::{detect_codec, inner_file_name};
    let ext = |p: &Path| {
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let outer = ext(Path::new(name));
    match detect_codec(Path::new(name)).and_then(|_| inner_file_name(Path::new(name))) {
        Some(inner) if !ext(Path::new(&inner)).is_empty() => {
            format!("{}.{outer}", ext(Path::new(&inner)))
        }
        _ => outer,
    }
}

fn is_sqlite(path: &Path) -> bool {
    FormatRegistry::new()
        .reader_for_path(path)
        .is_some_and(|r| r.name() == "SQLite")
}

/// A local file's stamp: its modified time and size.
fn file_stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(format!("{modified}-{}", meta.len()))
}

/// The objects of a cloud library folder `parent` for `mode`, and the same
/// as the planner's listing (paths below `parent`). With subfolders left out,
/// the top and the log of a table format kept there, so a Delta folder is
/// told apart from a folder of Parquet files.
pub(crate) fn cloud_tree(
    provider: &dyn crate::cloud::CloudProvider,
    parent: &str,
    mode: Subfolders,
    stop: &AtomicBool,
    cap: usize,
) -> Result<(Vec<crate::cloud::ObjectEntry>, Vec<TreeFile>)> {
    let listed: Vec<crate::cloud::ObjectEntry> = if mode == Subfolders::Off {
        let top = provider.list(parent)?;
        let mut all: Vec<_> = top.iter().filter(|e| !e.is_prefix).cloned().collect();
        for e in top.iter().filter(|e| {
            e.is_prefix
                && ["_delta_log", "metadata", "_versions"].contains(&e.name.trim_end_matches('/'))
        }) {
            all.extend(provider.list(&e.key)?.into_iter().filter(|x| !x.is_prefix));
        }
        all
    } else {
        let (all, cut) = provider.list_recursive_until(parent, cap, stop)?;
        if stop.load(Ordering::Relaxed) {
            bail!("stopped");
        }
        if cut {
            bail!(too_many_objects(cap));
        }
        all.into_iter()
            .filter(|e| !e.is_prefix && !e.key.ends_with('/'))
            .collect()
    };
    let files = listed
        .iter()
        .map(|e| TreeFile {
            rel: e.key.strip_prefix(parent).unwrap_or(&e.key).to_string(),
            stamp: entry_stamp(e),
        })
        .collect();
    Ok((listed, files))
}

/// Why a cloud folder was not read: it holds more objects than the
/// Settings limit lets a library list.
pub fn too_many_objects(cap: usize) -> String {
    crate::i18n::t("library.too_many_objects")
        .replace("{count}", &crate::ui::status_bar::format_number(cap))
}

/// What changes when a cloud object does: its ETag, else its modified time
/// and size.
fn entry_stamp(entry: &crate::cloud::ObjectEntry) -> Option<String> {
    entry.etag.clone().or_else(|| {
        entry
            .modified
            .map(|m| format!("{}-{}", m.timestamp_millis(), entry.size.unwrap_or(0)))
    })
}

fn download(provider: &dyn crate::cloud::CloudProvider, key: &str, out: &Path) -> Result<()> {
    use std::io::Write;
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    provider.get_streaming(key, &mut |chunk| Ok(file.write_all(chunk)?))?;
    file.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "assign_tests.rs"]
mod tests;
