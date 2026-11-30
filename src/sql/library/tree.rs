//! How a folder library's files become tables, for every [`Subfolders`]
//! choice. Pure: the caller lists the folder (a walk of the disk, a cloud
//! listing) and gets back each table's name and what it reads, so a local
//! and a cloud folder cannot name the same files differently.
//!
//! A Delta, Iceberg or Lance table inside the folder is one table, never the
//! part files it is made of: those include rows that were deleted or
//! replaced.

use std::collections::BTreeMap;

use super::Subfolders;
use super::assign::Member;
use crate::sql::sanitize_sql_name;

/// One file under a library's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    /// Its path below the library's folder, `/`-separated.
    pub rel: String,
    /// What changes when the file does (ETag, or modified time and size).
    pub stamp: Option<String>,
}

impl TreeFile {
    pub fn new(rel: impl Into<String>) -> Self {
        Self {
            rel: rel.into(),
            stamp: None,
        }
    }
}

/// A table format that is a folder of files plus a log of which count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lake {
    Delta,
    Iceberg,
    Lance,
}

impl Lake {
    pub fn name(self) -> &'static str {
        match self {
            Lake::Delta => "Delta",
            Lake::Iceberg => "Iceberg",
            Lake::Lance => "Lance",
        }
    }

    /// The folder its log lives in.
    pub fn marker(self) -> &'static str {
        match self {
            Lake::Delta => "_delta_log",
            Lake::Iceberg => "metadata",
            Lake::Lance => "_versions",
        }
    }
}

/// What one planned table reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// One file, by its index in the listing.
    File(usize),
    /// Files read as one table, by index, each with the literal columns it
    /// gets (`key=value` folder names, the folder of a file of one name).
    Union {
        files: Vec<usize>,
        columns: Vec<Vec<(String, String)>>,
    },
    /// A table format rooted at `folder` (below the library's folder, ""
    /// for the folder itself).
    Lake { kind: Lake, folder: String },
}

/// One table of a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// The schema a query writes, in "Each file is a table" for a file in a
    /// subfolder; `None` is the library's default schema.
    pub schema: Option<String>,
    /// The table a query writes; empty for the one table of
    /// [`Subfolders::OneTable`], which is the library's own name.
    pub name: String,
    pub source: Source,
    /// Files below this table's folder it left out: not Parquet, CSV or
    /// JSON Lines.
    pub skipped: usize,
}

/// A library folder's tables.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    pub tables: Vec<Planned>,
    /// Delta, Iceberg or Lance tables inside the folder that this choice
    /// does not read (each is one table, never its files), by the name a
    /// query would write for them.
    pub lakes_left_out: Vec<String>,
    /// The folder itself is such a table, and only
    /// [`Subfolders::OneTable`] reads it.
    pub refused: Option<Lake>,
}

/// The table format whose log `rel` is a file of, and the folder it is the
/// table of.
fn marker_of(rel: &str) -> Option<(String, Lake)> {
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, seg) in parts.iter().enumerate() {
        let rest = &parts[i + 1..];
        let kind = match *seg {
            "_delta_log" if !rest.is_empty() => Some(Lake::Delta),
            "metadata"
                if rest.len() == 1
                    && (rest[0].ends_with(".metadata.json") || rest[0] == "version-hint.text") =>
            {
                Some(Lake::Iceberg)
            }
            "_versions" if rest.len() == 1 && rest[0].ends_with(".manifest") => Some(Lake::Lance),
            _ => None,
        };
        if let Some(kind) = kind {
            return Some((parts[..i].join("/"), kind));
        }
    }
    None
}

/// Every table format folder in the listing, outermost only.
fn lakes(files: &[TreeFile]) -> BTreeMap<String, Lake> {
    let mut found: BTreeMap<String, Lake> = BTreeMap::new();
    for f in files {
        if let Some((folder, kind)) = marker_of(&f.rel) {
            found.entry(folder).or_insert(kind);
        }
    }
    let folders: Vec<String> = found.keys().cloned().collect();
    found.retain(|folder, _| {
        !folders
            .iter()
            .any(|outer| outer != folder && within(folder, outer))
    });
    found
}

/// Whether `rel` lies inside `folder` ("" holds everything).
fn within(rel: &str, folder: &str) -> bool {
    folder.is_empty() || rel.strip_prefix(folder).is_some_and(|r| r.starts_with('/'))
}

/// The table format whose folder `folder` is, if the listing says so.
pub fn lake_at(files: &[TreeFile], folder: &str) -> Option<Lake> {
    files
        .iter()
        .filter_map(|f| marker_of(&f.rel))
        .find(|(at, _)| at == folder)
        .map(|(_, kind)| kind)
}

/// A table format's version stamp from its log files: a new commit adds a
/// file, so the stamp changes. `None` when the listing carries no stamps.
pub fn lake_stamp(files: &[TreeFile], folder: &str, kind: Lake) -> Option<String> {
    let marker = if folder.is_empty() {
        format!("{}/", kind.marker())
    } else {
        format!("{folder}/{}/", kind.marker())
    };
    let log: Vec<&TreeFile> = files
        .iter()
        .filter(|f| f.rel.starts_with(&marker))
        .collect();
    let newest = log.iter().filter_map(|f| f.stamp.as_deref()).max()?;
    let last = log.iter().map(|f| f.rel.as_str()).max().unwrap_or_default();
    Some(format!("{}-{newest}-{last}", log.len()))
}

fn folder_of(rel: &str) -> &str {
    rel.rfind('/').map_or("", |i| &rel[..i])
}

fn file_name(rel: &str) -> &str {
    rel.rfind('/').map_or(rel, |i| &rel[i + 1..])
}

pub(crate) fn stem(rel: &str) -> &str {
    let name = file_name(rel);
    // `orders.csv.gz` is `orders`, as the format registry reads it.
    let name = name
        .strip_suffix(".gz")
        .or_else(|| name.strip_suffix(".zst"))
        .unwrap_or(name);
    name.rfind('.')
        .filter(|&i| i > 0)
        .map_or(name, |i| &name[..i])
}

/// The `key=value` folder names between `from` and the file.
fn hive_columns(rel: &str, from: &str) -> Vec<(String, String)> {
    let below = if from.is_empty() {
        rel
    } else {
        rel.strip_prefix(from)
            .and_then(|r| r.strip_prefix('/'))
            .unwrap_or(rel)
    };
    folder_of(below)
        .split('/')
        .filter_map(|seg| {
            let (k, v) = seg.split_once('=')?;
            (!k.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

/// A SQL name not in `taken`, which then holds it.
fn unique(raw: &str, taken: &mut Vec<String>) -> String {
    let base = sanitize_sql_name(raw);
    let name = crate::data::unique_name(&base, |n| taken.iter().any(|t| t == n));
    taken.push(name.clone());
    name
}

/// The tables of a folder listed as `files` in `mode`. `readable` says Octa
/// has a reader for a file, `part` that it is a Parquet, CSV or JSON Lines
/// file a table of parts can scan. Tables come in listing order, except that
/// in "Each folder is a table" the folders come before the loose files, so a
/// clash leaves the folder its own name.
pub fn plan(
    files: &[TreeFile],
    mode: Subfolders,
    readable: &dyn Fn(&str) -> bool,
    part: &dyn Fn(&str) -> bool,
) -> Plan {
    let lakes = lakes(files);
    let mut out = Plan::default();
    if let Some(kind) = lakes.get("") {
        if mode == Subfolders::OneTable {
            out.tables.push(Planned {
                schema: None,
                name: String::new(),
                source: Source::Lake {
                    kind: *kind,
                    folder: String::new(),
                },
                skipped: 0,
            });
        } else {
            out.refused = Some(*kind);
        }
        return out;
    }
    // Files outside every table format folder, by index.
    let loose: Vec<usize> = (0..files.len())
        .filter(|&i| !lakes.keys().any(|l| within(&files[i].rel, l)))
        .collect();
    let mut taken = Vec::new();
    match mode {
        Subfolders::Off => {
            for &i in &loose {
                let rel = &files[i].rel;
                if !rel.contains('/') && readable(rel) {
                    out.tables.push(Planned {
                        schema: None,
                        name: unique(stem(rel), &mut taken),
                        source: Source::File(i),
                        skipped: 0,
                    });
                }
            }
            out.lakes_left_out = left_out(lakes.keys());
        }
        Subfolders::Files => {
            let mut taken_in: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
            let mut schemas: BTreeMap<String, String> = BTreeMap::new();
            // `main` is where the files at the top are: a folder of that name
            // gets `main_2`.
            let mut schema_names = vec!["main".to_string()];
            for &i in &loose {
                let rel = &files[i].rel;
                if !readable(rel) {
                    continue;
                }
                let folder = folder_of(rel);
                let schema = (!folder.is_empty()).then(|| {
                    schemas
                        .entry(folder.to_string())
                        .or_insert_with(|| unique(&folder.replace('/', "_"), &mut schema_names))
                        .clone()
                });
                let name = unique(stem(rel), taken_in.entry(schema.clone()).or_default());
                out.tables.push(Planned {
                    schema,
                    name,
                    source: Source::File(i),
                    skipped: 0,
                });
            }
            out.lakes_left_out = left_out(lakes.keys());
        }
        Subfolders::Folders => {
            // A table per top folder, then the loose files at the top.
            let mut by_folder: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
            let mut top_files = Vec::new();
            for &i in &loose {
                match files[i].rel.split_once('/') {
                    Some((top, _)) => by_folder.entry(top).or_default().push(i),
                    None => top_files.push(i),
                }
            }
            let mut tops: Vec<&str> = by_folder.keys().copied().collect();
            for l in lakes.keys() {
                if !l.contains('/') && !tops.contains(&l.as_str()) {
                    tops.push(l);
                }
            }
            tops.sort_unstable();
            for top in tops {
                if let Some(kind) = lakes.get(top) {
                    out.tables.push(Planned {
                        schema: None,
                        name: unique(lake_name(top), &mut taken),
                        source: Source::Lake {
                            kind: *kind,
                            folder: top.to_string(),
                        },
                        skipped: 0,
                    });
                    continue;
                }
                let members = by_folder.remove(top).unwrap_or_default();
                let (parts, other): (Vec<usize>, Vec<usize>) =
                    members.into_iter().partition(|&i| part(&files[i].rel));
                if parts.is_empty() {
                    continue;
                }
                let columns = parts
                    .iter()
                    .map(|&i| hive_columns(&files[i].rel, top))
                    .collect();
                out.tables.push(Planned {
                    schema: None,
                    name: unique(top, &mut taken),
                    source: Source::Union {
                        files: parts,
                        columns,
                    },
                    skipped: other.len(),
                });
            }
            out.lakes_left_out = left_out(lakes.keys().filter(|l| l.contains('/')));
            for i in top_files {
                let rel = &files[i].rel;
                if readable(rel) {
                    out.tables.push(Planned {
                        schema: None,
                        name: unique(stem(rel), &mut taken),
                        source: Source::File(i),
                        skipped: 0,
                    });
                }
            }
        }
        Subfolders::Names => {
            // Grouped by the name a query writes, in the order first seen.
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            for &i in &loose {
                let rel = &files[i].rel;
                if !readable(rel) {
                    continue;
                }
                let key = sanitize_sql_name(stem(rel));
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, g)) => g.push(i),
                    None => groups.push((key, vec![i])),
                }
            }
            for (key, group) in groups {
                let columns = group
                    .iter()
                    .map(|&i| vec![("folder".to_string(), folder_of(&files[i].rel).to_string())])
                    .collect();
                out.tables.push(Planned {
                    schema: None,
                    name: unique(&key, &mut taken),
                    source: Source::Union {
                        files: group,
                        columns,
                    },
                    skipped: 0,
                });
            }
            out.lakes_left_out = left_out(lakes.keys());
        }
        Subfolders::OneTable => {
            let (parts, other): (Vec<usize>, Vec<usize>) =
                loose.into_iter().partition(|&i| part(&files[i].rel));
            out.lakes_left_out = left_out(lakes.keys());
            if !parts.is_empty() {
                let columns = parts
                    .iter()
                    .map(|&i| hive_columns(&files[i].rel, ""))
                    .collect();
                out.tables.push(Planned {
                    schema: None,
                    name: String::new(),
                    source: Source::Union {
                        files: parts,
                        columns,
                    },
                    skipped: other.len(),
                });
            }
        }
    }
    out
}

/// The names a query would write for table format folders left out: the
/// folder's own name.
fn left_out<'a>(folders: impl Iterator<Item = &'a String>) -> Vec<String> {
    folders
        .map(|f| sanitize_sql_name(lake_name(f.rsplit('/').next().unwrap_or(f))))
        .collect()
}

/// A table format folder's table name: `events.lance` is `events`.
fn lake_name(folder: &str) -> &str {
    folder.strip_suffix(".lance").unwrap_or(folder)
}

/// The tables as the workspace tree and a query's notes list them.
pub fn members(plan: &Plan) -> Vec<Member> {
    plan.tables
        .iter()
        .filter(|t| !t.name.is_empty())
        .map(|t| Member {
            schema: t.schema.clone(),
            name: t.name.clone(),
        })
        .collect()
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
