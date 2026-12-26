//! Delta, Iceberg and Lance tables as library tables, against real DuckDB
//! add-ons. Each test runs only when its variable is set, and otherwise
//! prints "skipped" and passes:
//!
//! ```bash
//! docker run -d -p 127.0.0.1:9190:9090 \
//!     -e COM_ADOBE_TESTING_S3MOCK_STORE_INITIAL_BUCKETS=lake adobe/s3mock
//! export OCTA_TEST_S3_URL='endpoint=http://127.0.0.1:9190;bucket=lake'
//! export OCTA_TEST_LAKEHOUSE=1   # the local tables
//!
//! docker run -d -p 127.0.0.1:10000:10000 mcr.microsoft.com/azure-storage/azurite \
//!     azurite-blob --blobHost 0.0.0.0 --skipApiVersionCheck
//! export AZURE_STORAGE_USE_EMULATOR=true AZURITE_BLOB_STORAGE_URL=http://127.0.0.1:10009
//! export OCTA_TEST_AZURE_DIRECT_URL='container=octa;server=127.0.0.1:10000'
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
        direct_from: u64::MAX,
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

/// Passes bytes on to `to` ("host:port") and counts what comes back, so a
/// test can tell how much of a file really travelled.
fn counting_proxy(on: &str, to: String) -> (String, std::sync::Arc<std::sync::atomic::AtomicU64>) {
    use std::io::{Read as _, Write as _};
    use std::net::{Shutdown, TcpListener, TcpStream};
    let listener = TcpListener::bind(on).unwrap();
    let at = listener.local_addr().unwrap().to_string();
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = count.clone();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let server = TcpStream::connect(&to).unwrap();
            let (mut c, mut s) = (client.try_clone().unwrap(), server.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut c, &mut s);
                let _ = s.shutdown(Shutdown::Write);
            });
            let (mut c, mut s, seen) = (client, server, seen.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 65536];
                while let Ok(n) = s.read(&mut buf) {
                    if n == 0 || c.write_all(&buf[..n]).is_err() {
                        break;
                    }
                    seen.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
                }
                let _ = c.shutdown(Shutdown::Both);
            });
        }
    });
    (at, count)
}

/// Every way a large Parquet table is read in the bucket, against `conn`
/// whose traffic `count` holds.
fn parquet_is_read_in_the_bucket(
    conn: &CloudConnection,
    creds: &ProviderCreds,
    count: &std::sync::atomic::AtomicU64,
) {
    use std::sync::atomic::Ordering::Relaxed;
    let _cache = cache_ready();
    let provider = build_provider(conn, creds).expect("provider");
    let root = format!("octa-direct-{}/", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let duck = duckdb::Connection::open_in_memory().unwrap();
    // `year` is also in the folder name of the single file below, which must
    // not turn into a column there.
    for part in 1..=2 {
        let path = dir.path().join(format!("p{part}.parquet"));
        duck.execute_batch(&format!(
            "COPY (SELECT i AS id, i % 7 AS grp, [i, i + 1] AS tags, \
             md5(i::VARCHAR) || md5((i + 1)::VARCHAR) AS filler \
             FROM range({}, {}) t(i)) TO '{}' (FORMAT parquet, ROW_GROUP_SIZE 20000)",
            (part - 1) * 200_000,
            part * 200_000,
            path.display()
        ))
        .unwrap();
        provider
            .put(
                &format!("{root}orders/year=202{part}/p.parquet"),
                std::fs::read(&path).unwrap(),
            )
            .expect("upload");
    }
    let one_file = std::fs::metadata(dir.path().join("p1.parquet"))
        .unwrap()
        .len();
    let ask = |key: &str, mode, sql: &str, direct_from: u64| {
        let mut lib = lib(
            "t",
            LibrarySource::Cloud {
                connection: conn.id.clone(),
                key: format!("{root}{key}"),
            },
            mode,
        );
        // The same library every time, so its copies are found again.
        lib.id = format!("direct-{key}");
        let mut e = env(lib, Some((conn.clone(), creds.clone())));
        e.direct_from = direct_from;
        let before = count.load(Relaxed);
        let answer = first(e, sql);
        (answer, count.load(Relaxed) - before)
    };
    let file = "orders/year=2021/p.parquet";
    let off = Subfolders::Off;
    let small = one_file / 4;

    let (n, bytes) = ask(file, off, "SELECT count(*) FROM t", 1);
    assert_eq!(n, "200000");
    assert!(bytes < small, "count(*): {bytes} of {one_file}");
    // The copy without columns does not answer a query that reads one.
    let (n, bytes) = ask(file, off, "SELECT sum(grp) FROM t", 1);
    assert_eq!(n, "599994");
    assert!(bytes < small, "one column: {bytes} of {one_file}");
    // A list column stays a list.
    let (n, bytes) = ask(file, off, "SELECT tags[2] FROM t WHERE id = 41", 1);
    assert_eq!(n, "42");
    assert!(bytes < small, "one row: {bytes} of {one_file}");
    let (_, bytes) = ask(file, off, "SELECT * FROM t LIMIT 5", 1);
    assert!(bytes < one_file / 2, "LIMIT: {bytes} of {one_file}");
    // The same again comes from the copy: only the listing and the file's
    // footer (its column names) travel, not the 75 KB of `grp`.
    let (n, bytes) = ask(file, off, "SELECT sum(grp) FROM t", 1);
    assert_eq!(n, "599994");
    assert!(bytes < 60_000, "reused: {bytes}");

    // Several files as one table, the folder name a column.
    let (n, bytes) = ask(
        "orders/",
        Subfolders::OneTable,
        "SELECT count(*) FROM t WHERE year = '2022' AND id >= 0",
        1,
    );
    assert_eq!(n, "200000");
    assert!(bytes < small, "union: {bytes} of {}", 2 * one_file);

    // Below the size it is downloaded whole, which then serves everything.
    let (n, bytes) = ask(file, off, "SELECT max(filler) IS NOT NULL FROM t", u64::MAX);
    assert_eq!(n, "true");
    assert!(bytes >= one_file, "download: {bytes} of {one_file}");
    let (n, bytes) = ask(file, off, "SELECT max(id) FROM t", 1);
    assert_eq!(n, "199999");
    assert!(bytes < 20_000, "the download serves it: {bytes}");
    octa::cloud::ops::delete(provider.as_ref(), &root, 4).expect("clean up");
}

/// `OCTA_TEST_S3_URL`, with `;key=..;secret=..` for a server that checks
/// signatures.
#[test]
fn s3_large_parquet_is_read_in_the_bucket() {
    let Some(s) = spec("OCTA_TEST_S3_URL") else {
        println!("skipped: OCTA_TEST_S3_URL not set");
        return;
    };
    let (at, count) = counting_proxy(
        "127.0.0.1:0",
        s["endpoint"].trim_start_matches("http://").to_string(),
    );
    let mut conn = CloudConnection::ephemeral_s3(s["bucket"].clone());
    conn.id = "live-s3-direct".into();
    conn.endpoint = Some(format!("http://{at}"));
    conn.force_path_style = true;
    conn.allow_http = true;
    conn.region = Some("us-east-1".into());
    let or_test = |k: &str| s.get(k).cloned().unwrap_or_else(|| "test".into());
    let creds = ProviderCreds::S3(StaticKeys {
        access_key_id: or_test("key"),
        secret_access_key: or_test("secret"),
        token: None,
    });
    parquet_is_read_in_the_bucket(&conn, &creds, &count);
}

/// Azurite listens on `server` (`OCTA_TEST_AZURE_DIRECT_URL`), and
/// `AZURITE_BLOB_STORAGE_URL`, where Octa's own client goes, is the address
/// this test counts at, so everything passes it.
#[test]
fn azure_large_parquet_is_read_in_the_bucket() {
    let (Some(s), Ok(at)) = (
        spec("OCTA_TEST_AZURE_DIRECT_URL"),
        std::env::var("AZURITE_BLOB_STORAGE_URL"),
    ) else {
        println!("skipped: OCTA_TEST_AZURE_DIRECT_URL or AZURITE_BLOB_STORAGE_URL not set");
        return;
    };
    assert_eq!(
        std::env::var("AZURE_STORAGE_USE_EMULATOR").as_deref(),
        Ok("true"),
        "this test runs against Azurite only"
    );
    let (_, count) = counting_proxy(at.trim_start_matches("http://"), s["server"].clone());
    let conn = CloudConnection {
        id: "live-azure-direct".into(),
        name: "live azure direct".into(),
        kind: octa::cloud::CloudKind::AzureBlob,
        account: Some("devstoreaccount1".into()),
        bucket: s["container"].clone(),
        endpoint: Some(format!("{at}/devstoreaccount1")),
        allow_http: true,
        ..Default::default()
    };
    let key =
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
    let creds = ProviderCreds::Azure(octa::cloud::AzureCreds::AccessKey(key.into()));
    parquet_is_read_in_the_bucket(&conn, &creds, &count);
}
