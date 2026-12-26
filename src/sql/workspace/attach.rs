//! Attaching databases to the workspace: DuckDB and SQLite files, and live
//! connections (natively through DuckDB's `postgres` / `mysql` extensions, or
//! by importing the picked tables for every other engine).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};

use super::{RegisteredTable, SqlWorkspace, TableOrigin, dedupe_sql_name};
use crate::formats::FormatRegistry;
use crate::sql::engine::quote_ident;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachKind {
    DuckDb,
    Sqlite,
    /// Live PostgreSQL server via the DuckDB `postgres` extension.
    Postgres,
    /// Live MySQL / MariaDB server via the DuckDB `mysql` extension.
    MySql,
    /// Live SQL Server; no DuckDB extension exists, so its tables are
    /// imported as workspace tables (never a native ATTACH).
    Mssql,
}

impl AttachKind {
    pub fn from_path(path: &Path) -> AttachKind {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "duckdb" | "ddb" => AttachKind::DuckDb,
            _ => AttachKind::Sqlite,
        }
    }
}

/// How a live-database connection is attached to the workspace.
pub(super) enum AttachStrategy {
    /// A native DuckDB `ATTACH` via the named extension.
    Native { ext: &'static str },
    /// No DuckDB extension: import the tables as workspace tables.
    Import,
    /// A saved DuckDB or SQLite file: the same attach as **Attach
    /// database...** with a picked file.
    File,
}

/// Pick the attach strategy for an engine. Mirrors
/// [`crate::db::DbEngine::duckdb_attachable`]: Postgres/Redshift/MySQL attach
/// natively, everything else (SQL Server + the warehouses) is imported.
pub(super) fn attach_kind_for(engine: crate::db::DbEngine) -> AttachStrategy {
    use crate::db::DbEngine;
    match engine {
        DbEngine::Postgres | DbEngine::Redshift | DbEngine::YugabyteDb => {
            AttachStrategy::Native { ext: "postgres" }
        }
        DbEngine::MySql => AttachStrategy::Native { ext: "mysql" },
        DbEngine::DuckDb | DbEngine::Sqlite => AttachStrategy::File,
        _ => AttachStrategy::Import,
    }
}

#[derive(Debug, Clone)]
pub struct Attachment {
    pub alias: String,
    pub path: PathBuf,
    pub kind: AttachKind,
    /// `true` when the attachment is a real DuckDB `ATTACH`; `false` when the
    /// workspace fell back to per-table loading for a SQLite file because the
    /// DuckDB `sqlite` extension wasn't available.
    pub native: bool,
    /// Tables that per-table loading could not copy, with the reason
    /// (`{e:#}`), so the caller can name them: a query on one fails with
    /// only DuckDB's "does not exist". Empty for a native attach.
    pub left_out: Vec<(String, String)>,
}

impl Attachment {
    /// Each table in [`Self::left_out`] as a sentence, for a warning or an
    /// error.
    pub fn left_out_notes(&self) -> Vec<String> {
        self.left_out
            .iter()
            .map(|(table, why)| {
                format!(
                    "table '{table}' of '{}' was left out, because it could not be read: {why}",
                    self.alias
                )
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct AttachedTable {
    pub schema: String,
    pub table: String,
    pub row_count: Option<usize>,
}

impl SqlWorkspace {
    /// ATTACH a DuckDB or SQLite database under `alias` so its tables are
    /// addressable as `alias.schema.table`. For SQLite the workspace tries
    /// the DuckDB `sqlite` extension first; if `INSTALL sqlite; LOAD sqlite;`
    /// fails the workspace falls back to enumerating the file's tables via
    /// `rusqlite` and registering each as a normal workspace table under the
    /// name `alias__table`. The boolean `native` field on the returned
    /// [`Attachment`] tells the caller which path was taken.
    pub fn attach(&mut self, path: &Path, alias: &str, kind: AttachKind) -> Result<Attachment> {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let done = self.file_attach_job(path, alias, kind)?(&stop)?;
        Ok(self.note_file_attach(done))
    }

    /// [`Self::attach`] as a job for a worker, on the runner connection
    /// (DuckDB keeps an ATTACH per database, so the window's connection sees
    /// it). A SQLite file whose extension cannot be loaded is copied table by
    /// table instead, as `alias__table`; raising `stop` ends that between
    /// tables and takes back what it made. Once it worked, the caller calls
    /// [`Self::note_file_attach`].
    pub fn file_attach_job(
        &self,
        path: &Path,
        alias: &str,
        kind: AttachKind,
    ) -> Result<impl FnOnce(&std::sync::atomic::AtomicBool) -> Result<FileAttached> + Send + 'static>
    {
        if self.attachments.contains_key(alias) {
            bail!("alias '{alias}' is already attached");
        }
        if matches!(
            kind,
            AttachKind::Postgres | AttachKind::MySql | AttachKind::Mssql
        ) {
            bail!("a live database connection is reached through a library, not a file path");
        }
        let path = path.to_path_buf();
        let alias = alias.to_string();
        let runner = self.runner.clone();
        let mut sink = self.import_sink();
        let sqlite_extension = self.sqlite_extension;
        Ok(move |stop: &std::sync::atomic::AtomicBool| {
            let path_str = path
                .canonicalize()
                .unwrap_or_else(|_| path.clone())
                .to_string_lossy()
                .replace('\'', "''");
            let attachment = |native| Attachment {
                alias: alias.clone(),
                path: path.clone(),
                kind,
                native,
                left_out: Vec::new(),
            };
            let conn = runner
                .lock()
                .map_err(|_| anyhow!("the SQL worker stopped"))?;
            if kind == AttachKind::DuckDb {
                conn.execute(
                    &format!("ATTACH '{path_str}' AS {} (READ_ONLY)", quote_ident(&alias)),
                    [],
                )
                .with_context(|| format!("ATTACHing DuckDB at {}", path.display()))?;
                return Ok(FileAttached {
                    attachment: attachment(true),
                    imported: Vec::new(),
                    sqlite_extension,
                });
            }
            // SQLite: the extension once, remembered by the workspace.
            let loaded = sqlite_extension
                .unwrap_or_else(|| conn.execute_batch("INSTALL sqlite; LOAD sqlite;").is_ok());
            if loaded
                && conn
                    .execute(
                        &format!(
                            "ATTACH '{path_str}' AS {} (TYPE SQLITE, READ_ONLY)",
                            quote_ident(&alias)
                        ),
                        [],
                    )
                    .is_ok()
            {
                return Ok(FileAttached {
                    attachment: attachment(true),
                    imported: Vec::new(),
                    sqlite_extension: Some(true),
                });
            }
            drop(conn);
            // Fallback: read each table through rusqlite and register it as a
            // workspace table under `alias__table`. The user loses the
            // schema-qualified addressing but gets the same JOIN capability
            // on every install.
            let registry = FormatRegistry::new();
            let reader = registry
                .reader_for_path(&path)
                .ok_or_else(|| anyhow!("no SQLite reader available"))?;
            let listing = reader.list_tables(&path)?.unwrap_or_default();
            let mut imported = Vec::new();
            let mut left_out = Vec::new();
            for info in &listing {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    sink.roll_back();
                    bail!(
                        "attaching {} was stopped; nothing was attached",
                        path.display()
                    );
                }
                // A table that fails to load is left out rather than failing
                // the whole attach, and named in `left_out`.
                let copied = reader.read_table(&path, &info.name).and_then(|t| {
                    let name = sink.add(&format!("{alias}__{}", info.name), &t)?;
                    Ok((name, t.row_count()))
                });
                match copied {
                    Ok((name, rows)) => imported.push(ImportedTable {
                        name,
                        origin: TableOrigin::File {
                            path: path.clone(),
                            inner_table: Some(info.name.clone()),
                        },
                        rows,
                    }),
                    Err(e) => left_out.push((info.name.clone(), format!("{e:#}"))),
                }
            }
            Ok(FileAttached {
                attachment: Attachment {
                    left_out,
                    ..attachment(false)
                },
                imported,
                sqlite_extension: Some(loaded),
            })
        })
    }

    /// List what a [`Self::file_attach_job`] attached; returns the attachment.
    pub fn note_file_attach(&mut self, done: FileAttached) -> Attachment {
        if done.sqlite_extension.is_some() {
            self.sqlite_extension = done.sqlite_extension;
        }
        self.note_imported(done.imported);
        self.note_attachment(done.attachment.clone());
        done.attachment
    }

    /// List an attachment a file attach ([`Self::note_file_attach`]) made.
    pub fn note_attachment(&mut self, attachment: Attachment) {
        self.attachments
            .insert(attachment.alias.clone(), attachment);
    }

    /// Where a worker registers imported tables: the runner connection, so
    /// the window keeps the workspace's own. Names are deduped against the
    /// tables the workspace has now.
    pub fn import_sink(&self) -> ImportSink {
        ImportSink {
            runner: self.runner.clone(),
            taken: self.tables.keys().cloned().collect(),
            made: Vec::new(),
            by_moment: self.by_moment,
        }
    }

    /// List the tables a SQLite fallback ([`Self::file_attach_job`]) copied,
    /// after it finished.
    /// Returns their names.
    pub fn note_imported(&mut self, imported: Vec<ImportedTable>) -> Vec<String> {
        imported
            .into_iter()
            .map(|t| {
                self.tables.insert(
                    t.name.clone(),
                    RegisteredTable {
                        sql_name: t.name.clone(),
                        origin: t.origin,
                        row_count: t.rows,
                    },
                );
                t.name
            })
            .collect()
    }

    pub fn detach(&mut self, alias: &str) -> Result<()> {
        self.attached_tables_cache.borrow_mut().remove(alias);
        let attachment = self
            .attachments
            .remove(alias)
            .ok_or_else(|| anyhow!("no attachment '{alias}'"))?;
        if attachment.native {
            self.conn
                .execute(&format!("DETACH {}", quote_ident(alias)), [])
                .with_context(|| format!("DETACHing {alias}"))?;
        } else {
            // The copied tables carry the alias prefix and the file they came
            // from; another table may have such a name too.
            let prefix = format!("{alias}__");
            let copied = |t: &RegisteredTable| {
                t.sql_name.starts_with(&prefix)
                    && matches!(&t.origin, TableOrigin::File { path, .. } if *path == attachment.path)
            };
            let keys: Vec<String> = self
                .tables
                .values()
                .filter(|t| copied(t))
                .map(|t| t.sql_name.clone())
                .collect();
            for k in keys {
                let _ = self.remove_table(&k);
            }
        }
        Ok(())
    }

    /// Enumerate tables inside an attached database via the live DuckDB
    /// connection's `information_schema`. Returns an empty Vec for fallback
    /// attachments (the user already sees those tables as regular workspace
    /// entries).
    ///
    /// **Cached per alias**: the SQL panel rebuilds its workspace snapshot
    /// every frame, and for a Postgres/MySQL attachment this listing is a
    /// network round trip - uncached, two attached servers made the whole
    /// editor unusable. The cache is dropped on detach and by
    /// [`Self::invalidate_attached_cache`] (the panel's refresh button).
    pub fn list_attached_tables(&self, alias: &str) -> Result<Vec<AttachedTable>> {
        if let Some(cached) = self.attached_tables_cache.borrow().get(alias) {
            return Ok(cached.clone());
        }
        let attachment = self
            .attachments
            .get(alias)
            .ok_or_else(|| anyhow!("no attachment '{alias}'"))?;
        if !attachment.native {
            return Ok(Vec::new());
        }
        // Row counts only for local file attachments: on a remote server
        // COUNT(*) is a per-table scan (InnoDB counts by walking the rows),
        // so listing a big database would hammer it just to draw the tree.
        let count_rows = matches!(attachment.kind, AttachKind::DuckDb | AttachKind::Sqlite);
        let mut stmt = self.conn.prepare(
            "SELECT table_schema, table_name FROM information_schema.tables \
             WHERE table_catalog = ? AND table_type IN ('BASE TABLE', 'VIEW') \
             ORDER BY table_schema, table_name",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map([alias], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (schema, table) in rows {
            let row_count: Option<usize> = if count_rows {
                let count_sql = format!(
                    "SELECT COUNT(*) FROM {}.{}.{}",
                    quote_ident(alias),
                    quote_ident(&schema),
                    quote_ident(&table)
                );
                self.conn
                    .query_row(&count_sql, [], |r| r.get::<_, i64>(0))
                    .ok()
                    .map(|n| n as usize)
            } else {
                None
            };
            out.push(AttachedTable {
                schema,
                table,
                row_count,
            });
        }
        self.attached_tables_cache
            .borrow_mut()
            .insert(alias.to_string(), out.clone());
        Ok(out)
    }

    /// Drop the cached attached-table listings so the next
    /// [`Self::list_attached_tables`] re-queries the servers (the panel's
    /// refresh action calls this; remote table lists can drift).
    pub fn invalidate_attached_cache(&self) {
        self.attached_tables_cache.borrow_mut().clear();
    }
}

/// One connection-string value as `engine`'s extension reads it. libpq
/// quotes with `'` and backslash escapes; DuckDB's MySQL extension knows only
/// `"` with `\"` and `\\`, and ends an unquoted value at `=` (a password with
/// a space or `=` failed to attach, 2026-10-21).
fn conn_value(engine: crate::db::DbEngine, v: &str) -> String {
    let (quote, special): (char, &[char]) = if engine == crate::db::DbEngine::MySql {
        ('"', &['"', '\\', '='])
    } else {
        ('\'', &['\'', '\\'])
    };
    if v.is_empty() || v.contains(|c: char| c.is_whitespace() || special.contains(&c)) {
        let escaped = v
            .replace('\\', "\\\\")
            .replace(quote, &format!("\\{quote}"));
        format!("{quote}{escaped}{quote}")
    } else {
        v.to_string()
    }
}

/// Run [`duckdb_attach_sql`] on `conn`. Both extensions repeat the whole
/// connection string in a failed ATTACH's error, password included (seen
/// against servers, 2026-10-21), so it is masked before the error goes
/// anywhere.
pub fn duckdb_attach(
    conn: &duckdb::Connection,
    db_conn: &crate::db::DbConnection,
    password: &str,
    alias: &str,
    read_only: bool,
    app_name: Option<&str>,
) -> Result<()> {
    let mut sql = duckdb_attach_sql(db_conn, password, alias, read_only)?;
    if let Some(name) = app_name {
        sql = sql.replacen("ATTACH '", &format!("ATTACH 'application_name={name} "), 1);
    }
    // YugabyteDB has no `ctid`, which the extension's parallel scans of a big
    // table read. The setting is the connection's: other Postgres attachments
    // on it then scan in one stream (slower on a huge table, same rows).
    if db_conn.engine == crate::db::DbEngine::YugabyteDb {
        conn.execute_batch("SET pg_use_ctid_scan = false")
            .map_err(|e| anyhow!("{e}"))?;
    }
    conn.execute(&sql, [])
        .map(drop)
        .map_err(|e| anyhow!(mask_password(&e.to_string(), db_conn.engine, password)))
}

/// ATTACH a PostgreSQL, Redshift or MySQL connection READ_ONLY as `alias`
/// on `conn`: through its jump host when it has one, with the token an
/// IAM/AD connection mints, after installing the extension (network on first
/// use). `schema` narrows the attach to one schema (a MySQL database), so
/// `alias.table` reads it.
pub fn attach_live(
    conn: &duckdb::Connection,
    db_conn: &crate::db::DbConnection,
    secret: Option<&str>,
    ssh_secret: Option<&str>,
    alias: &str,
    schema: Option<&str>,
) -> Result<()> {
    let AttachStrategy::Native { ext, .. } = attach_kind_for(db_conn.engine) else {
        bail!("{} has no native ATTACH", db_conn.engine.label());
    };
    // Behind a jump host the ATTACH string has to name the loopback forward.
    let db_conn = crate::db::ssh_tunnel::with_tunnel(db_conn, ssh_secret)?;
    let display = format!("{}:{}/{}", db_conn.host, db_conn.port, db_conn.database);
    let password = crate::db::auth::resolve_password(&db_conn, secret)?;
    conn.execute_batch(&format!("INSTALL {ext}; LOAD {ext};"))
        .with_context(|| format!("installing the DuckDB {ext} extension (network on first use)"))?;
    let scoped;
    let target = match (db_conn.engine, schema) {
        // MySQL's database is the schema.
        (crate::db::DbEngine::MySql, Some(s)) => {
            let mut c = db_conn.clone();
            c.database = s.to_string();
            scoped = c;
            &scoped
        }
        _ => &db_conn,
    };
    let mut sql = duckdb_attach_sql(target, &password, alias, true)?;
    if let Some(s) = schema
        && target.engine != crate::db::DbEngine::MySql
        && let Some(open) = sql.rfind(')')
    {
        sql.insert_str(open, &format!(", SCHEMA '{}'", s.replace('\'', "''")));
    }
    conn.execute(&sql, [])
        .map(drop)
        .map_err(|e| anyhow!(mask_password(&e.to_string(), target.engine, &password)))
        .with_context(|| format!("ATTACHing {ext} server {display}"))
}

/// `password=<value>` as [`duckdb_attach_sql`] wrote it, either as the
/// extension saw it or still `''`-doubled inside the statement.
pub(super) fn mask_password(msg: &str, engine: crate::db::DbEngine, password: &str) -> String {
    let inner = format!("password={}", conn_value(engine, password));
    msg.replace(&inner.replace('\'', "''"), "password=***")
        .replace(&inner, "password=***")
}

/// Build the full `ATTACH ... (TYPE postgres|mysql[, READ_ONLY])` statement
/// for a live connection. Pure so the escaping is unit-testable. Only
/// meaningful for Postgres/MySQL (SQL Server has no DuckDB extension).
/// `read_only: false` attaches writable (the server-to-server copy's target);
/// everything else attaches READ_ONLY.
///
/// The inner connection string is `key=value` pairs, each value quoted the
/// way its extension reads it ([`conn_value`]); the assembled string is then
/// embedded in the SQL literal with `''` doubling.
///
/// The connection's SSL mode goes along, so Attach and the fast copy encrypt
/// and check exactly as the connection's own connector does. Refused where
/// the extension cannot honour it rather than attached with a weaker check:
/// libpq's verify-ca needs a CA file (`sslrootcert=system` is verify-full
/// only), and DuckDB's MySQL extension checks a certificate only against a
/// CA file and never its name (both verified against servers, 2026-10-20).
pub fn duckdb_attach_sql(
    db_conn: &crate::db::DbConnection,
    password: &str,
    alias: &str,
    read_only: bool,
) -> Result<String> {
    use crate::db::tls::TlsMode;
    let val = |v: &str| conn_value(db_conn.engine, v);
    let mode = crate::db::tls::effective_mode(db_conn);
    // libpq and the MySQL client take the path literally, so `~/` is
    // expanded here as for the native connectors.
    let ca = db_conn
        .tls
        .ca_path()
        .map(|p| p.to_string_lossy().into_owned());
    let ca = ca.as_deref();
    // Through a jump host or Connect via this is not the database's own
    // address.
    let (dial_host, dial_port) = db_conn.dial_target();
    let inner = match db_conn.engine {
        crate::db::DbEngine::MySql => {
            let mut s = format!(
                "host={} port={} database={} user={} password={} ssl_mode={}",
                val(&dial_host),
                dial_port,
                val(&db_conn.database),
                val(&db_conn.username),
                val(password),
                mode.label(crate::db::DbEngine::MySql)
            );
            if mode.checks_certificate() {
                let Some(ca) = ca else {
                    bail!(
                        "Attach cannot check this MySQL server's certificate without a CA file: \
                         DuckDB's MySQL extension checks only against one. Add the CA file to \
                         the connection, or choose required"
                    );
                };
                s.push_str(&format!(" ssl_ca={}", val(ca)));
            }
            s
        }
        _ => {
            // libpq checks the certificate against `host` and dials
            // `hostaddr`, the same split the native connector makes.
            let host = if dial_host == db_conn.host {
                val(&dial_host)
            } else {
                format!("{} hostaddr={}", val(&db_conn.host), val(&dial_host))
            };
            let mut s = format!(
                "host={host} port={} dbname={} user={} password={} sslmode={}",
                dial_port,
                val(&db_conn.database),
                val(&db_conn.username),
                val(password),
                mode.label(crate::db::DbEngine::Postgres)
            );
            // Only for the verify modes: libpq treats `require` plus a root
            // file as verify-ca.
            match (mode, ca) {
                (TlsMode::VerifyCa | TlsMode::VerifyFull, Some(ca)) => {
                    s.push_str(&format!(" sslrootcert={}", val(ca)));
                }
                (TlsMode::VerifyFull, None) => s.push_str(" sslrootcert=system"),
                (TlsMode::VerifyCa, None) => bail!(
                    "Attach cannot use verify-ca without a CA file: libpq checks the system's \
                     roots only under verify-full. Add the CA file to the connection, or \
                     choose verify-full"
                ),
                _ => {}
            }
            s
        }
    };
    let ty = match db_conn.engine {
        crate::db::DbEngine::MySql => "mysql",
        _ => "postgres",
    };
    let ro = if read_only { ", READ_ONLY" } else { "" };
    Ok(format!(
        "ATTACH '{}' AS {} (TYPE {ty}{ro})",
        inner.replace('\'', "''"),
        quote_ident(alias)
    ))
}

/// One table an import registered: its workspace name, where it came from,
/// and the rows it holds.
pub struct ImportedTable {
    pub name: String,
    pub origin: TableOrigin,
    pub rows: usize,
}

/// Registers imported tables on a workspace's runner connection (see
/// [`SqlWorkspace::import_sink`]). Remembers what it made, so a failed or
/// cancelled import can take every table back out.
pub struct ImportSink {
    runner: std::sync::Arc<std::sync::Mutex<duckdb::Connection>>,
    taken: std::collections::HashSet<String>,
    made: Vec<String>,
    by_moment: bool,
}

impl ImportSink {
    /// Register `table` under `base` (deduped, `_2` and on) and return the
    /// name it got.
    pub fn add(&mut self, base: &str, table: &crate::data::DataTable) -> Result<String> {
        let name = dedupe_sql_name(base, |s| self.taken.contains(s));
        let conn = self
            .runner
            .lock()
            .map_err(|_| anyhow!("the SQL worker stopped"))?;
        super::Session(&conn).drop_relation(&name)?;
        crate::sql::engine::register_table_into(&conn, &name, table, self.by_moment)?;
        self.taken.insert(name.clone());
        self.made.push(name.clone());
        Ok(name)
    }

    /// Drop every table this sink made: a stopped or failed import leaves
    /// nothing behind.
    pub fn roll_back(&mut self) {
        if let Ok(conn) = self.runner.lock() {
            for name in self.made.drain(..) {
                let _ = super::Session(&conn).drop_relation(&name);
            }
        }
    }
}

/// What a [`SqlWorkspace::file_attach_job`] did: the attachment, the tables
/// a SQLite fallback copied, and whether the sqlite extension loaded (so the
/// next attach does not try the network again).
pub struct FileAttached {
    pub attachment: Attachment,
    pub imported: Vec<ImportedTable>,
    pub sqlite_extension: Option<bool>,
}
