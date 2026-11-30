//! Test connection for one library: reach its source without fetching a
//! single row. A database is only logged in to and a cloud source asked one
//! short question; a file or folder on this computer says what it maps. The
//! Settings button and `--test-library` run it; it is the only thing besides
//! a query that connects.

use std::path::Path;

use anyhow::{Result, anyhow, bail};

use super::env::{LibraryEnv, local_kind_cached};
use super::{Library, LibrarySource, LocalKind};
use crate::formats::FormatRegistry;

/// What a test reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reached {
    /// A library of several tables, and how many it maps.
    Tables(usize),
    /// A single-table library whose table is there.
    Table,
    /// The server or bucket answered: a database took the login, a cloud
    /// folder holds something. Nothing was counted.
    Connected,
}

impl Reached {
    /// The sentence the button and the CLI show.
    pub fn message(&self, name: &str, english: bool) -> String {
        let t = |k: &str| {
            if english {
                crate::i18n::t_english(k)
            } else {
                crate::i18n::t(k)
            }
        };
        match self {
            // One table is its own sentence: "1 tables" reads wrong in most
            // languages, and the plural key is phrased for any other count.
            Reached::Tables(1) => t("library.reached_one_table").replace("{name}", name),
            Reached::Tables(n) => t("library.reached_tables")
                .replace("{name}", name)
                .replace("{count}", &n.to_string()),
            Reached::Table => t("library.reached_table").replace("{name}", name),
            // The database form's own words, already in every locale.
            Reached::Connected => t("db.test_ok"),
        }
    }
}

/// Reach `lib`'s source and count what it maps. An error says what stopped it.
pub fn reach(lib: &Library, env: &LibraryEnv) -> Result<Reached> {
    match &lib.source {
        LibrarySource::Db { connection, .. } => {
            let db = env
                .db_conn(connection)
                .ok_or_else(|| anyhow!(crate::i18n::t("library.connection_gone")))?;
            if env.shape(lib).is_none() {
                bail!(crate::i18n::t("library.cannot_be_written"));
            }
            let (secret, ssh) = env.db_secrets.get(&db.id).cloned().unwrap_or_default();
            let mut c = match &env.connect {
                Some(connect) => connect(db)?,
                None => crate::db::connect(db, secret.as_deref(), ssh.as_deref())?,
            };
            // The database form's own test: the login and one round trip.
            // Nothing is listed (user, 2026-11-27: listing every schema's
            // tables one query at a time made the test slow).
            c.query("SELECT 1")?;
            Ok(Reached::Connected)
        }
        LibrarySource::Local { path, table } => {
            if !path.exists() {
                bail!(
                    crate::i18n::t("library.path_gone")
                        .replace("{path}", &path.display().to_string())
                );
            }
            let registry = FormatRegistry::new();
            match (local_kind_cached(path), table) {
                (LocalKind::Folder, _) => {
                    let stop = std::sync::atomic::AtomicBool::new(false);
                    let files = super::assign::walk_local(path, lib.subfolders, &stop)?;
                    counted(lib, &super::assign::plan_files(&files, lib.subfolders))
                }
                (LocalKind::SingleTable, _) => {
                    std::fs::File::open(path)?;
                    readable(&registry, path)?;
                    Ok(Reached::Table)
                }
                (_, table) => {
                    let names = if local_kind_cached(path) == LocalKind::DuckDbFile {
                        duckdb_tables(path)?
                    } else {
                        readable(&registry, path)?
                            .table_names(path)?
                            .unwrap_or_default()
                    };
                    match table {
                        Some(t) => found(&names, t),
                        None => Ok(Reached::Tables(names.len())),
                    }
                }
            }
        }
        LibrarySource::Cloud { connection, key } => {
            let conn = env
                .cloud_conn(connection)
                .ok_or_else(|| anyhow!(crate::i18n::t("library.connection_gone")))?;
            let creds = env
                .cloud_creds
                .get(connection)
                .cloned()
                .unwrap_or(crate::cloud::ProviderCreds::Ambient);
            let (bound, key) = crate::cloud::bind_bucket(conn, key);
            let provider = crate::cloud::build_provider(&bound, &creds)?;
            reach_cloud(provider.as_ref(), &key)
        }
    }
}

/// One request, like the database's `SELECT 1` (user, 2026-11-29: a test
/// says the connection works, fast). Counting tables meant listing the whole
/// folder, which on NOAA's public bucket is millions of objects and took many
/// minutes; a query still lists it, up to the Settings limit.
fn reach_cloud(provider: &dyn crate::cloud::CloudProvider, key: &str) -> Result<Reached> {
    if key.is_empty() || key.ends_with('/') {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (first, _) = provider.list_recursive_until(key, 1, &stop)?;
        return Ok(if first.is_empty() {
            Reached::Tables(0)
        } else {
            Reached::Connected
        });
    }
    let readable = FormatRegistry::new()
        .known_reader_unpacked(Path::new(key))
        .is_some();
    if readable && provider.exists(key)? {
        Ok(Reached::Table)
    } else {
        bail!(crate::i18n::t("library.object_gone"))
    }
}

/// What a folder library's plan maps, as Test connection says it.
fn counted(lib: &Library, plan: &super::tree::Plan) -> Result<Reached> {
    if let Some(kind) = plan.refused {
        bail!(crate::i18n::t("library.lake_needs_one_table").replace("{format}", kind.name()));
    }
    Ok(match lib.subfolders {
        super::Subfolders::OneTable if !plan.tables.is_empty() => Reached::Table,
        _ => Reached::Tables(plan.tables.len()),
    })
}

fn found(tables: &[String], table: &str) -> Result<Reached> {
    if tables.iter().any(|t| t.eq_ignore_ascii_case(table)) {
        Ok(Reached::Table)
    } else {
        bail!(crate::i18n::t("library.table_missing").replace("{table}", table))
    }
}

fn readable<'r>(
    registry: &'r FormatRegistry,
    path: &Path,
) -> Result<&'r dyn crate::formats::FormatReader> {
    registry
        .reader_for_path(path)
        .ok_or_else(|| anyhow!("no reader for {}", path.display()))
}

fn duckdb_tables(path: &Path) -> Result<Vec<String>> {
    let conn = duckdb::Connection::open_with_flags(
        path,
        duckdb::Config::default().access_mode(duckdb::AccessMode::ReadOnly)?,
    )?;
    let mut stmt = conn.prepare("SELECT table_name FROM information_schema.tables")?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .flatten()
        .collect();
    Ok(names)
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
