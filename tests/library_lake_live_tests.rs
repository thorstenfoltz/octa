//! Delta, Iceberg and Lance tables as library tables, against real DuckDB
//! add-ons. Each test runs only when its variable is set, and otherwise
//! prints "skipped" and passes:
//!
//! ```bash
//! docker run -d -p 127.0.0.1:9190:9090 \
//!     -e COM_ADOBE_TESTING_S3MOCK_STORE_INITIAL_BUCKETS=lake adobe/s3mock
//! export OCTA_TEST_S3_URL='endpoint=http://127.0.0.1:9190;bucket=lake'
//! export OCTA_TEST_LAKEHOUSE=1   # the local tables
//! ```
//!
//! The add-ons (`delta`, `iceberg`, `lance`, `httpfs`) are installed on first
//! use, so the first run needs the network. The samples come from Git LFS
//! (`git lfs pull`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use octa::cloud::{CloudConnection, ProviderCreds, StaticKeys, build_provider};
use octa::sql::SqlWorkspace;
use octa::sql::library::{Library, LibraryEnv, LibrarySource, Subfolders};

fn spec(var: &str) -> Option<HashMap<String, String>> {
    let raw = std::env::var(var).ok()?;
    Some(
        raw.split(';')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect(),
    )
}

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("samples")
}

fn cache_ready() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    octa::sql::library::cache::LibraryCache::global().configure(
        octa::sql::library::cache::CacheConfig {
            folder: dir.path().to_path_buf(),
            keep: false,
            limit: None,
        },
    );
    dir
}

fn env(lib: Library, cloud: Option<(CloudConnection, ProviderCreds)>) -> LibraryEnv {
    let (conns, creds) = match cloud {
        Some((c, k)) => (vec![c.clone()], [(c.id, k)].into_iter().collect()),
        None => (Vec::new(), HashMap::new()),
    };
    LibraryEnv {
        libraries: vec![lib],
        db: Vec::new(),
        cloud: conns,
        db_secrets: Default::default(),
        cloud_creds: creds,
        cloud_hmac: Default::default(),
        row_cap: usize::MAX,
        reuse_minutes: 0,
        list_cap: usize::MAX,
        parquet: Default::default(),
        gui: false,
        connect: None,
    }
}

/// Run `sql` and return the first cell, after checking Octa put no
/// credential into the session: the secret lives only in the private
/// connection. Persistent secrets from `~/.duckdb/stored_secrets` are the
/// user's own DuckDB setup, which every DuckDB session loads.
fn first(env: LibraryEnv, sql: &str) -> String {
    let mut ws = SqlWorkspace::new().unwrap();
    let used = ws.use_libraries(env, sql).expect("libraries");
    assert!(used.notes.is_empty(), "{:?}", used.notes);
    let t = ws.execute(&used.query).expect("query").table;
    let held = ws
        .execute("SELECT count(*) FROM duckdb_secrets() WHERE NOT persistent")
        .expect("secrets")
        .table;
    assert_eq!(
        held.rows[0][0].to_string(),
        "0",
        "the session holds a secret"
    );
    t.rows[0][0].to_string()
}

fn lib(name: &str, source: LibrarySource, mode: Subfolders) -> Library {
    let mut lib = Library::new(name, source);
    lib.subfolders = mode;
    lib
}

/// Every file below `dir`, as (path below it, bytes).
fn files_under(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let rel = p
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, std::fs::read(&p).unwrap()));
            }
        }
    }
    out
}

#[test]
fn local_delta_iceberg_and_lance_tables_read_as_tables() {
    if std::env::var_os("OCTA_TEST_LAKEHOUSE").is_none() {
        println!("skipped: OCTA_TEST_LAKEHOUSE not set");
        return;
    }
    let _cache = cache_ready();
    let one = |folder: &str| {
        lib(
            "t",
            LibrarySource::Local {
                path: samples().join(folder),
                table: None,
            },
            Subfolders::OneTable,
        )
    };
    assert_eq!(
        first(env(one("delta-table"), None), "SELECT count(*) FROM t"),
        "9"
    );
    assert_eq!(
        first(env(one("iceberg-table"), None), "SELECT count(*) FROM t"),
        "4"
    );
    assert_eq!(
        first(
            env(one("lance-table.lance"), None),
            "SELECT count(*) FROM t"
        ),
        "4"
    );
    // The samples folder, each table format folder in it one table.
    let all = || {
        lib(
            "s",
            LibrarySource::Local {
                path: samples(),
                table: None,
            },
            Subfolders::Folders,
        )
    };
    assert_eq!(
        first(env(all(), None), "SELECT count(*) FROM s.delta_table"),
        "9"
    );
    assert_eq!(
        first(env(all(), None), "SELECT count(*) FROM s.iceberg_table"),
        "4"
    );
    assert_eq!(
        first(env(all(), None), "SELECT count(*) FROM s.lance_table"),
        "4"
    );
}

#[test]
fn s3_delta_iceberg_and_lance_tables_read_with_the_connection_credentials() {
    let Some(s) = spec("OCTA_TEST_S3_URL") else {
        println!("skipped: OCTA_TEST_S3_URL not set");
        return;
    };
    let _cache = cache_ready();
    let mut conn = CloudConnection::ephemeral_s3(s["bucket"].clone());
    conn.id = "live-s3-lake".into();
    conn.endpoint = Some(s["endpoint"].clone());
    conn.force_path_style = true;
    conn.allow_http = s["endpoint"].starts_with("http://");
    conn.region = Some("us-east-1".into());
    let creds = ProviderCreds::S3(StaticKeys {
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        token: None,
    });
    let provider = build_provider(&conn, &creds).expect("provider");
    let root = format!("octa-lake-{}/", std::process::id());
    for folder in ["delta-table", "iceberg-table", "lance-table.lance"] {
        for (rel, bytes) in files_under(&samples().join(folder)) {
            provider
                .put(&format!("{root}{folder}/{rel}"), bytes)
                .expect("upload");
        }
    }
    let cloud = || Some((conn.clone(), creds.clone()));
    let one = |folder: &str| {
        lib(
            "t",
            LibrarySource::Cloud {
                connection: conn.id.clone(),
                key: format!("{root}{folder}/"),
            },
            Subfolders::OneTable,
        )
    };
    assert_eq!(
        first(env(one("delta-table"), cloud()), "SELECT count(*) FROM t"),
        "9"
    );
    assert_eq!(
        first(env(one("iceberg-table"), cloud()), "SELECT count(*) FROM t"),
        "4"
    );
    assert_eq!(
        first(
            env(one("lance-table.lance"), cloud()),
            "SELECT count(*) FROM t"
        ),
        "4"
    );
    let all = || {
        lib(
            "s",
            LibrarySource::Cloud {
                connection: conn.id.clone(),
                key: root.clone(),
            },
            Subfolders::Folders,
        )
    };
    assert_eq!(
        first(env(all(), cloud()), "SELECT count(*) FROM s.delta_table"),
        "9"
    );
    assert_eq!(
        first(env(all(), cloud()), "SELECT count(*) FROM s.lance_table"),
        "4"
    );
    // A condition narrows what is fetched and still answers the same.
    let narrowed = first(
        env(one("delta-table"), cloud()),
        "SELECT count(*) FROM t WHERE 1 = 1",
    );
    assert_eq!(narrowed, "9");
    octa::cloud::ops::delete(provider.as_ref(), &root, 4).expect("clean up");
}

#[test]
fn s3_gzipped_objects_read_as_their_tables() {
    let Some(s) = spec("OCTA_TEST_S3_URL") else {
        println!("skipped: OCTA_TEST_S3_URL not set");
        return;
    };
    use std::io::Write as _;
    let _cache = cache_ready();
    let mut conn = CloudConnection::ephemeral_s3(s["bucket"].clone());
    conn.id = "live-s3-gz".into();
    conn.endpoint = Some(s["endpoint"].clone());
    conn.force_path_style = true;
    conn.allow_http = s["endpoint"].starts_with("http://");
    conn.region = Some("us-east-1".into());
    let creds = ProviderCreds::S3(StaticKeys {
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        token: None,
    });
    let provider = build_provider(&conn, &creds).expect("provider");
    let root = format!("octa-gz-{}/", std::process::id());
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(b"id,name\n1,a\n2,b\n").unwrap();
    provider
        .put(&format!("{root}orders.csv.gz"), packed.finish().unwrap())
        .expect("upload");
    let cloud = || Some((conn.clone(), creds.clone()));
    let folder = lib(
        "raw",
        LibrarySource::Cloud {
            connection: conn.id.clone(),
            key: root.clone(),
        },
        Subfolders::Off,
    );
    assert_eq!(
        first(env(folder, cloud()), "SELECT count(*) FROM raw.orders"),
        "2"
    );
    let file = lib(
        "orders",
        LibrarySource::Cloud {
            connection: conn.id.clone(),
            key: format!("{root}orders.csv.gz"),
        },
        Subfolders::Off,
    );
    assert_eq!(
        first(env(file, cloud()), "SELECT max(name) FROM orders"),
        "b"
    );
    octa::cloud::ops::delete(provider.as_ref(), &root, 4).expect("clean up");
}
