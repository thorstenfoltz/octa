//! Libraries of one query that read from one source: the same database
//! connection, the same cloud connection, or local paths where one holds the
//! other. Each table is copied into DuckDB and joined there, which running
//! the query on that server would do faster, so Run asks first (user,
//! 2026-11-27).

use std::path::PathBuf;

use super::env::LibraryEnv;
use super::refs::LibraryRef;
use super::{Library, LibrarySource};

/// One source that two or more of a query's libraries read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameSource {
    /// The connection's name, or the outer local path.
    pub source: String,
    /// The libraries' names, in the order the query first names them.
    pub libraries: Vec<String>,
}

enum Key {
    Db(String),
    Cloud(String),
    Local(PathBuf),
}

fn key(lib: &Library) -> Key {
    match &lib.source {
        LibrarySource::Db { connection, .. } => Key::Db(connection.clone()),
        LibrarySource::Cloud { connection, .. } => Key::Cloud(connection.clone()),
        LibrarySource::Local { path, .. } => {
            Key::Local(path.canonicalize().unwrap_or_else(|_| path.clone()))
        }
    }
}

fn same(a: &Key, b: &Key) -> bool {
    match (a, b) {
        (Key::Db(x), Key::Db(y)) | (Key::Cloud(x), Key::Cloud(y)) => x == y,
        (Key::Local(x), Key::Local(y)) => x.starts_with(y) || y.starts_with(x),
        _ => false,
    }
}

/// The sources that two or more different libraries of `refs` share.
pub fn same_source_groups(env: &LibraryEnv, refs: &[LibraryRef]) -> Vec<SameSource> {
    let mut libs: Vec<&Library> = Vec::new();
    for r in refs {
        if let Some(lib) = env.library(&r.library)
            && !libs.iter().any(|l| l.id == lib.id)
        {
            libs.push(lib);
        }
    }
    // ponytail: first match wins over a query's handful of libraries; a
    // library bridging two groups (a folder and two of its subfolders) joins
    // the first, which is enough to ask.
    let mut groups: Vec<(Key, Vec<&Library>)> = Vec::new();
    for lib in libs {
        let k = key(lib);
        match groups.iter_mut().find(|(g, _)| same(g, &k)) {
            Some((g, members)) => {
                // Keep the outer path: it is the one the question names.
                if matches!((&*g, &k), (Key::Local(o), Key::Local(p)) if o.starts_with(p)) {
                    *g = k;
                }
                members.push(lib);
            }
            None => groups.push((k, vec![lib])),
        }
    }
    groups
        .into_iter()
        .filter(|(_, members)| members.len() > 1)
        .map(|(k, members)| SameSource {
            source: label(env, &k),
            libraries: members.iter().map(|l| l.name.clone()).collect(),
        })
        .collect()
}

fn label(env: &LibraryEnv, key: &Key) -> String {
    match key {
        Key::Db(id) => env
            .db_conn(id)
            .map_or_else(|| id.clone(), |c| c.name.clone()),
        Key::Cloud(id) => env
            .cloud_conn(id)
            .map_or_else(|| id.clone(), |c| c.name.clone()),
        Key::Local(p) => p.display().to_string(),
    }
}

#[cfg(test)]
#[path = "same_source_tests.rs"]
mod tests;
