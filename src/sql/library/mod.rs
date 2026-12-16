//! Libraries: names the user gives to whole databases, schemas, single tables,
//! local folders and files, and cloud folders and objects, so a query in any
//! SQL editor can reach and combine them (`FROM sales.orders JOIN lake.events`).
//!
//! This file holds the saved model and its rules: what a library maps, how it
//! is written in a query ([`Shape`]) and which names are allowed
//! ([`check_name`]). Nothing here connects anywhere; a library is only reached
//! when a query that uses it runs.

pub mod aggregate;
pub mod assign;
pub mod cache;
pub mod env;
pub mod lake;
pub mod pushdown;
pub mod reach;
pub mod refs;
pub mod same_source;
pub mod tree;

pub use assign::{LibraryLanded, LibraryState, Member, Prepare, Prepared};
pub use env::LibraryEnv;

use std::path::PathBuf;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::db::{DbConnection, DbEngine};

/// One saved library. `id` is frozen at creation, like a connection's, so a
/// rename keeps its cached tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub source: LibrarySource,
    /// Fetch every row of a table that has to be copied, instead of stopping
    /// at the rows-loaded-on-open setting.
    #[serde(default)]
    pub fetch_all: bool,
    /// How files below a folder library's own folder become tables. Means
    /// nothing for any other source.
    #[serde(default, skip_serializing_if = "Subfolders::is_off")]
    pub subfolders: Subfolders,
}

/// How a folder library reads the folders below its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subfolders {
    /// Only the files directly in the folder (`raw.orders`).
    #[default]
    Off,
    /// Every file at any depth, its folder as the schema (`raw.crm.contacts`).
    Files,
    /// Each folder directly below is one table of all files under it.
    Folders,
    /// Files of one name, at any depth, are one table with a folder column.
    Names,
    /// The whole folder is one table: a Delta, Iceberg or Lance table, or a
    /// folder of parts.
    OneTable,
}

impl Subfolders {
    pub const ALL: [Subfolders; 5] = [
        Subfolders::Off,
        Subfolders::Files,
        Subfolders::Folders,
        Subfolders::Names,
        Subfolders::OneTable,
    ];

    /// The word the settings file and the command line use.
    pub fn id(self) -> &'static str {
        match self {
            Subfolders::Off => "off",
            Subfolders::Files => "files",
            Subfolders::Folders => "folders",
            Subfolders::Names => "names",
            Subfolders::OneTable => "one_table",
        }
    }

    /// The command line's word, ignoring case.
    pub fn parse(word: &str) -> Option<Subfolders> {
        Self::ALL
            .into_iter()
            .find(|m| m.id().eq_ignore_ascii_case(word.trim()))
    }

    /// The i18n key of its name; `<key>_hint` explains it.
    pub fn key(self) -> &'static str {
        match self {
            Subfolders::Off => "library.sub_off",
            Subfolders::Files => "library.sub_files",
            Subfolders::Folders => "library.sub_folders",
            Subfolders::Names => "library.sub_names",
            Subfolders::OneTable => "library.sub_one_table",
        }
    }

    fn is_off(&self) -> bool {
        *self == Subfolders::Off
    }

    /// How a folder library in this mode is written.
    fn shape(self) -> Shape {
        match self {
            Subfolders::Files => Shape::Three,
            Subfolders::OneTable => Shape::Bare,
            Subfolders::Off | Subfolders::Folders | Subfolders::Names => Shape::Two,
        }
    }
}

/// What a library maps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibrarySource {
    /// A saved database connection, narrowed to a catalog, a schema or one
    /// table. `connection` is the connection's id.
    Db {
        connection: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        catalog: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        table: Option<String>,
    },
    /// A local folder, a file, or a DuckDB/SQLite file. `table` picks one
    /// table out of a file that holds several (a sheet, a database table).
    Local {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        table: Option<String>,
    },
    /// An object, or a folder when `key` is empty or ends in `/`, of a saved
    /// cloud connection (by id).
    Cloud { connection: String, key: String },
}

/// How a library's tables are written in a query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// One table under the library's own name: `FROM big_orders`.
    Bare,
    /// Tables one level down: `FROM sales.orders`.
    Two,
    /// Schemas, then tables: `FROM shop.sales.orders`.
    Three,
}

/// What a local path is, which the shape depends on. Found by
/// [`local_kind`]; kept apart so [`Library::shape`] stays pure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    Folder,
    /// A DuckDB file: schemas, then tables.
    DuckDbFile,
    /// A file holding several tables (SQLite, Excel, Access, ...).
    MultiTable,
    /// A file holding one table (CSV, Parquet, ...).
    SingleTable,
}

/// Look at `path` without reading more than its table list.
pub fn local_kind(path: &std::path::Path) -> LocalKind {
    if path.is_dir() {
        return LocalKind::Folder;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(ext.as_str(), "duckdb" | "ddb") {
        return LocalKind::DuckDbFile;
    }
    let registry = crate::formats::FormatRegistry::new();
    match registry.reader_for_path(path).map(|r| r.list_tables(path)) {
        Some(Ok(Some(_))) => LocalKind::MultiTable,
        _ => LocalKind::SingleTable,
    }
}

impl Library {
    /// A new library with a fresh id.
    pub fn new(name: impl Into<String>, source: LibrarySource) -> Self {
        Self {
            id: fresh_id(),
            name: name.into(),
            source,
            fetch_all: false,
            subfolders: Subfolders::Off,
        }
    }

    /// How this library is written in a query. `conn` is the saved
    /// connection of a database library, `local` what a local path is; `None`
    /// when the library cannot be written at all (a catalog engine with no
    /// catalog picked, since DuckDB has no four-part names, or a connection
    /// that is gone).
    pub fn shape(&self, conn: Option<&DbConnection>, local: Option<LocalKind>) -> Option<Shape> {
        match &self.source {
            LibrarySource::Db {
                catalog,
                schema,
                table,
                ..
            } => {
                let conn = conn?;
                let engine = conn.engine;
                if table.is_some() {
                    return Some(Shape::Bare);
                }
                if schema.is_some() {
                    return Some(Shape::Two);
                }
                if engine.has_catalogs() {
                    return catalog.as_ref().map(|_| Shape::Three);
                }
                match engine {
                    // A SQLite file has one schema, and so do the engines
                    // with one level of tables.
                    DbEngine::Sqlite
                    | DbEngine::Elasticsearch
                    | DbEngine::OpenSearch
                    | DbEngine::DynamoDb => Some(Shape::Two),
                    // MySQL's database is its schema; a connection with none
                    // set reaches every database on the server.
                    DbEngine::MySql if !conn.database.trim().is_empty() => Some(Shape::Two),
                    _ => Some(Shape::Three),
                }
            }
            LibrarySource::Local { table, .. } => {
                if table.is_some() {
                    return Some(Shape::Bare);
                }
                Some(match local? {
                    LocalKind::Folder => self.subfolders.shape(),
                    LocalKind::MultiTable => Shape::Two,
                    LocalKind::DuckDbFile => Shape::Three,
                    LocalKind::SingleTable => Shape::Bare,
                })
            }
            LibrarySource::Cloud { key, .. } => Some(if key.is_empty() || key.ends_with('/') {
                self.subfolders.shape()
            } else {
                Shape::Bare
            }),
        }
    }

    /// How a query names one of this library's tables, for the "write it as"
    /// preview: `big_orders`, `sales.orders`, `shop.public.orders`.
    pub fn example(&self, shape: Shape, schema: &str, table: &str) -> String {
        match shape {
            Shape::Bare => self.name.clone(),
            Shape::Two => format!("{}.{table}", self.name),
            Shape::Three => format!("{}.{schema}.{table}", self.name),
        }
    }
}

pub fn fresh_id() -> String {
    format!(
        "lib-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    )
}

/// Why a name cannot be a library's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    /// Only letters, digits and `_`, not starting with a digit.
    NotPlain,
    /// A name DuckDB or Octa already uses for something else.
    Reserved,
    /// Another library has it (case does not count, as in SQL).
    Taken,
}

impl NameProblem {
    /// The i18n key of the sentence that explains it.
    pub fn key(&self) -> &'static str {
        match self {
            NameProblem::Empty => "library.name_empty",
            NameProblem::NotPlain => "library.name_not_plain",
            NameProblem::Reserved => "library.name_reserved",
            NameProblem::Taken => "library.name_taken",
        }
    }
}

/// Names a library can never have: the active table, DuckDB's own catalogs
/// and schemas, and Octa's internal prefix.
const RESERVED: &[&str] = &[
    "data",
    "main",
    "temp",
    "system",
    "memory",
    "information_schema",
    "pg_catalog",
];

/// Whether `name` may name the library with id `id`, among `all` saved
/// libraries. The name check every SQL editor runs at start; it never
/// connects.
pub fn check_name(name: &str, id: &str, all: &[Library]) -> Result<(), NameProblem> {
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if !first_ok || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(NameProblem::NotPlain);
    }
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("__octa")
        || RESERVED.contains(&lower.as_str())
        || reserved_keywords().contains(&lower)
    {
        return Err(NameProblem::Reserved);
    }
    if all
        .iter()
        .any(|l| l.id != id && l.name.eq_ignore_ascii_case(name))
    {
        return Err(NameProblem::Taken);
    }
    Ok(())
}

/// The saved libraries whose names pass [`check_name`], and the others with
/// their problem: a hand-edited `settings.toml` can hold a duplicate, and
/// the first of two equal names wins so the other's tables never shadow it.
pub fn usable(all: &[Library]) -> (Vec<&Library>, Vec<(&Library, NameProblem)>) {
    let mut ok: Vec<&Library> = Vec::new();
    let mut bad = Vec::new();
    for lib in all {
        // Checked against the ones already accepted, so the first of a pair
        // of equal names is kept rather than both refused.
        let accepted: Vec<Library> = ok.iter().map(|l| (*l).clone()).collect();
        match check_name(&lib.name, &lib.id, &accepted) {
            Ok(()) => ok.push(lib),
            Err(p) => bad.push((lib, p)),
        }
    }
    (ok, bad)
}

/// DuckDB's reserved keywords, lower case: `FROM select.t` cannot parse.
/// Read once from DuckDB itself, so a new version's list comes along.
fn reserved_keywords() -> &'static Vec<String> {
    static WORDS: OnceLock<Vec<String>> = OnceLock::new();
    WORDS.get_or_init(|| {
        let read = || -> duckdb::Result<Vec<String>> {
            let conn = duckdb::Connection::open_in_memory()?;
            let mut stmt = conn.prepare(
                "SELECT lower(keyword_name) FROM duckdb_keywords() \
                 WHERE keyword_category = 'reserved'",
            )?;
            stmt.query_map([], |r| r.get::<_, String>(0))?.collect()
        };
        read().unwrap_or_default()
    })
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
