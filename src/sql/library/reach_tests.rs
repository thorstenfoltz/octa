use super::*;

fn env(libraries: Vec<Library>) -> LibraryEnv {
    LibraryEnv {
        libraries,
        db: Vec::new(),
        cloud: Vec::new(),
        db_secrets: Default::default(),
        cloud_creds: Default::default(),
        cloud_hmac: Default::default(),
        row_cap: usize::MAX,
        reuse_minutes: 0,
        list_cap: usize::MAX,
        direct_from: u64::MAX,
        parquet: Default::default(),
        gui: false,
        connect: None,
    }
}

fn local(path: &Path, table: Option<&str>) -> Library {
    Library::new(
        "lib",
        LibrarySource::Local {
            path: path.to_path_buf(),
            table: table.map(str::to_string),
        },
    )
}

#[test]
fn a_folder_counts_its_readable_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.csv"), "x\n1\n").unwrap();
    std::fs::write(dir.path().join("b.parquet.part"), "junk").unwrap();
    let lib = local(dir.path(), None);
    assert_eq!(reach(&lib, &env(vec![])).unwrap(), Reached::Tables(1));
}

#[test]
fn a_missing_path_or_table_says_so() {
    let lib = local(Path::new("/no/such/folder"), None);
    assert!(reach(&lib, &env(vec![])).is_err());
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("w.duckdb");
    duckdb::Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE t(a INT)")
        .unwrap();
    assert_eq!(
        reach(&local(&db, None), &env(vec![])).unwrap(),
        Reached::Tables(1)
    );
    assert_eq!(
        reach(&local(&db, Some("T")), &env(vec![])).unwrap(),
        Reached::Table
    );
    assert!(reach(&local(&db, Some("nope")), &env(vec![])).is_err());
}

#[test]
fn the_message_names_the_library_and_the_count() {
    let text = Reached::Tables(42).message("sales", true);
    assert!(text.contains("sales") && text.contains("42"), "{text}");
    // One table is a sentence of its own, never "1 tables".
    assert_eq!(
        Reached::Tables(1).message("raw", true),
        "Reached raw, 1 table."
    );
}

/// A server that takes the login and answers `SELECT 1`, and fails anything
/// else, so a test that lists schemas or tables fails.
struct LoginOnly;

impl crate::db::DbConnector for LoginOnly {
    fn list_schemas(&mut self, _: Option<&str>) -> Result<Vec<String>> {
        bail!("listed the schemas")
    }
    fn list_tables(&mut self, _: Option<&str>, _: &str) -> Result<Vec<String>> {
        bail!("listed the tables")
    }
    fn query(&mut self, sql: &str) -> Result<crate::data::DataTable> {
        anyhow::ensure!(sql == "SELECT 1", "ran {sql}");
        Ok(crate::data::DataTable::empty())
    }
    fn engine(&self) -> crate::db::DbEngine {
        crate::db::DbEngine::Exasol
    }
    fn execute(&mut self, sql: &str) -> Result<u64> {
        bail!("ran {sql}")
    }
    fn write_table(
        &mut self,
        _: Option<&str>,
        _: &str,
        _: &str,
        _: crate::db::DbWriteMode,
        _: &crate::data::DataTable,
    ) -> Result<crate::db::DbWriteReport> {
        bail!("wrote")
    }
}

/// The user's rule (2026-11-27): a database library's test only reaches the
/// server, whether it maps the whole database, a schema or one table.
#[test]
fn a_database_is_logged_in_to_and_nothing_is_listed() {
    let mut conn = crate::db::DbConnection::file(
        "db-x".into(),
        "Warehouse",
        crate::db::DbEngine::Exasol,
        "",
        false,
    );
    conn.host = "exa.example".into();
    for (schema, table) in [
        (None, None),
        (Some("sales"), None),
        (Some("sales"), Some("orders")),
    ] {
        let lib = Library::new(
            "wh",
            LibrarySource::Db {
                connection: "db-x".into(),
                catalog: None,
                schema: schema.map(str::to_string),
                table: table.map(str::to_string),
            },
        );
        let mut e = env(vec![lib.clone()]);
        e.db = vec![conn.clone()];
        e.connect = Some(std::sync::Arc::new(|_| {
            Ok(Box::new(LoginOnly) as Box<dyn crate::db::DbConnector>)
        }));
        assert_eq!(
            reach(&lib, &e).unwrap(),
            Reached::Connected,
            "{schema:?} {table:?}"
        );
    }
}

use crate::cloud::testing::Watched;

#[test]
fn a_cloud_folder_is_tested_with_one_short_listing() {
    // NOAA's bucket holds millions of objects: the test must not list them.
    let bucket = Watched::with(&["raw/a/1.csv", "raw/b/2.csv", "raw/c.csv"]);
    assert_eq!(reach_cloud(&bucket, "raw/").unwrap(), Reached::Connected);
    assert_eq!(*bucket.caps.lock().unwrap(), [1]);
    assert_eq!(*bucket.levels.lock().unwrap(), 0);
    // An empty or missing folder maps nothing.
    assert_eq!(reach_cloud(&bucket, "none/").unwrap(), Reached::Tables(0));
}

#[test]
fn a_cloud_object_is_looked_up_without_listing_its_folder() {
    let bucket = Watched::with(&["raw/c.csv", "raw/s.csv.gz", "raw/notes.unknownext"]);
    assert_eq!(reach_cloud(&bucket, "raw/c.csv").unwrap(), Reached::Table);
    assert_eq!(
        reach_cloud(&bucket, "raw/s.csv.gz").unwrap(),
        Reached::Table
    );
    let gone = reach_cloud(&bucket, "raw/gone.csv")
        .unwrap_err()
        .to_string();
    assert_eq!(gone, crate::i18n::t("library.object_gone"));
    // An object no reader opens is no table either.
    assert!(reach_cloud(&bucket, "raw/notes.unknownext").is_err());
    assert_eq!(*bucket.levels.lock().unwrap(), 0);
    assert!(bucket.caps.lock().unwrap().is_empty());
}
